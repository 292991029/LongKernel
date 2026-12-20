//! Borrow the CPU for a scheduling decision. The adviser is ordinary U code.
//! Its own timer interrupt is handled here, without consulting it recursively.
use crate::{
    arch,
    task::{Policy, State, Task},
    Kernel,
};
use abi::{role, sys, Ballot};

const ADVISER: usize = 3;
pub const TRIALS: [Policy; 4] = [Policy::Fixed, Policy::Guest, Policy::Crash, Policy::Stall];

impl Kernel {
    pub(super) fn install_planner(&mut self) {
        let mut task = Task::create(&mut self.pool, ADVISER, [role::PLANNER, 0, 0], 0);
        task.state = State::Advising;
        self.live.tasks[ADVISER] = task;
    }

    pub(super) fn planner_ready(&self) -> bool {
        self.live.tasks[ADVISER].state == State::Advising && self.live.ready_mask() != 0
    }

    pub(super) fn launch_selected(&mut self, id: usize) -> *const arch::Frame {
        self.trace.select(id, self.live.ready_mask());
        arch::arm(arch::QUANTUM);
        core::ptr::addr_of!(self.live.tasks[id].frame)
    }

    pub(super) fn consult(&mut self) -> *const arch::Frame {
        let tasks = &self.live.tasks;
        let data = Ballot {
            mask: self.live.ready_mask() as usize,
            tick: self.trace.ticks,
            deadline: core::array::from_fn(|i| tasks[i].deadline),
            work: core::array::from_fn(|i| {
                let t = &tasks[i];
                if t.job.done == t.job.count {
                    0
                } else {
                    (t.job.done + 1) * t.job.budget - t.cpu
                }
            }),
            trigger: self.live.cut,
            experiment: match self.policy {
                Policy::Crash => 1,
                Policy::Stall => 2,
                _ => 0,
            },
        };
        tasks[ADVISER].space.ballot(data);
        self.live.calls += 1;
        self.consultation = Some(arch::now());
        arch::arm(arch::QUANTUM);
        core::ptr::addr_of!(tasks[ADVISER].frame)
    }

    pub(super) fn receive_choice(
        &mut self,
        cause: usize,
        addr: usize,
        start: usize,
    ) -> *const arch::Frame {
        self.live.scheduler_time += arch::now().wrapping_sub(start);
        let mask = self.live.ready_mask();
        let agent = &mut self.live.tasks[ADVISER];
        let pick = agent.frame.x[10];
        if cause == arch::ECALL
            && agent.frame.x[17] == sys::CHOOSE
            && pick < 3
            && mask & (1 << pick) != 0
        {
            agent.frame.pc += 4;
            self.trace
                .record("choice", pick, self.live.tasks[pick].deadline);
            return self.launch_selected(pick);
        }
        if cause == arch::TIMER {
            self.trace.select(ADVISER, mask | (1 << ADVISER));
            self.trace.charge(ADVISER);
            agent.cpu += 1;
            self.trace.record("timeout", ADVISER, agent.frame.pc);
        } else {
            self.trace.record("fault", ADVISER, cause);
            self.trace.record("address", ADVISER, addr);
        }
        agent.state = State::Retired;
        agent.done = self.trace.ticks;
        self.live.takeover = 1;
        self.trace.record("fallback", ADVISER, 0);
        self.dispatch()
    }
}
