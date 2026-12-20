#![no_std]
#![no_main]

const _: &str = include_str!("../link.ld");

mod experiments;
mod monitor;
mod planner;
mod trace;

use abi::sys;
use arch::Frame;
use core::cell::UnsafeCell;
use longkernel::{arch, desk, fdt, log, memory, out, task, uart};
use memory::Pool;
use task::{name, Policy, Scenario, State, Workload, IDLE, N};
use trace::Trace;

const COMPARE: [Policy; 4] = [
    Policy::Fixed,
    Policy::Inherit,
    Policy::Round,
    Policy::Deadline,
];

struct Kernel {
    pool: Pool,
    desk: desk::Desk,
    live: Workload,
    saved: Workload,
    trace: Trace,
    mark: Workload,
    history: Trace,
    mark_policy: Policy,
    consultation: Option<usize>,
    paused: bool,
    stop_at: Option<usize>,
    policy: Policy,
    compare: usize,
    active: bool,
    seq: usize,
}

// Exactly one hart, no S-mode reentry. No Rust references cross the return
// to user mode. The trap stub swaps sscratch before accessing this storage.
struct Local(UnsafeCell<Kernel>);
unsafe impl Sync for Local {}
static LOCAL: Local = Local(UnsafeCell::new(Kernel {
    desk: desk::Desk::EMPTY,
    pool: Pool::EMPTY,
    live: Workload::EMPTY,
    saved: Workload::EMPTY,
    trace: Trace::EMPTY,
    policy: Policy::Round,
    compare: 0,
    active: false,
    seq: 0,
    mark: Workload::EMPTY,
    history: Trace::EMPTY,
    mark_policy: Policy::Fixed,
    consultation: None,
    paused: false,
    stop_at: None,
}));

#[no_mangle]
extern "C" fn supervisor(hart: usize, dtb: usize) -> ! {
    arch::init();
    uart::init();
    log!("LongKernel 0.1 | M -> S | hart={} fdt={:#x}", hart, dtb);
    let kernel = unsafe { &mut *LOCAL.0.get() };
    let info = unsafe { fdt::board(dtb) };
    kernel.pool.init(
        dtb,
        info.application,
        include_bytes!(env!("LONG_USER_IMAGE")),
    );
    log!(
        "BOARD ram={} timebase={} app_pages={}",
        info.bytes,
        info.timebase,
        info.application.pages
    );
    log!(
        "BOOT arch=rv64imac mmu=sv39 irq=sstc quantum_us=1000 frames={}",
        kernel.pool.capacity
    );
    log!("Type help for experiments.");
    out!("lk> ");
    let frame = kernel.dispatch();
    unsafe { arch::enter_task(frame) }
}

#[no_mangle]
extern "C" fn handle_trap(cause: usize, addr: usize) -> *const Frame {
    let k = unsafe { &mut *LOCAL.0.get() };
    if k.desk.running {
        k.desk.trap(&mut k.pool, cause, addr);
        if !k.desk.running {
            out!("lk> ");
        }
        return k.dispatch();
    }
    if let Some(start) = k.consultation.take() {
        return k.receive_choice(cause, addr, start);
    }
    let id = k.trace.current;
    match cause {
        arch::TIMER => {
            let task = &mut k.live.tasks[id];
            task.cpu += 1;
            task.space.charge(task.cpu - task.baseline);
            k.live.cursor = (id + 1) % N;
            k.trace.charge(id);
            if matches!(k.live.scenario, Scenario::Mix | Scenario::Pilot) {
                k.periodic_tick(id);
            }
        }
        arch::ECALL => {
            let frame = &mut k.live.tasks[id].frame;
            let op = frame.x[17];
            let arg = frame.x[10];
            frame.pc += 4;
            frame.x[10] = 0;
            k.syscall(id, op, arg);
        }
        _ => {
            k.fault(id, cause, addr);
        }
    }
    k.dispatch()
}

impl Kernel {
    fn start(&mut self, policy: Policy) {
        self.policy = policy;
        self.active = true;
        self.seq += 1;
        if matches!(policy, Policy::Guest | Policy::Crash | Policy::Stall) {
            self.install_planner();
        }
        self.trace.reset(policy);
        self.paused = false;
        self.stop_at = None;
    }

    fn syscall(&mut self, id: usize, op: usize, arg: usize) {
        match op {
            sys::EXIT => {
                let t = &mut self.live.tasks[id];
                t.state = State::Done;
                t.done = self.trace.ticks;
                t.result = arg;
                if id == 0 {
                    self.trace.a_us = self.trace.elapsed();
                }
                self.trace.record("exit", id, arg);
                if id == 0
                    && self.live.scenario == Scenario::Service
                    && self.live.tasks[2].state == State::Receiving
                {
                    self.live.tasks[2].frame.x[10] = usize::MAX;
                    self.live.tasks[2].state = State::Ready;
                }
            }
            sys::LOCK => {
                let owner = self.live.owners[arg];
                if owner == IDLE {
                    self.live.owners[arg] = id;
                    self.trace.record("lock", id, arg);
                } else {
                    let t = &mut self.live.tasks[id];
                    t.state = State::Blocked(arg);
                    t.since = self.trace.ticks;
                    self.trace.record("wait", id, owner);
                    if matches!(self.policy, Policy::Inherit | Policy::Deadline) {
                        let ranks = self.live.ranks(self.policy);
                        if ranks[id] == ranks[owner] {
                            self.trace.record("donate", owner, id);
                        }
                    }
                }
            }
            sys::UNLOCK => {
                let woken = self.live.unlock(arg, self.policy, self.trace.ticks);
                self.trace.record("unlock", id, arg);
                if woken != IDLE {
                    self.trace.record("wake", woken, id);
                }
            }
            sys::START => {
                if arg == 1 {
                    self.live.tasks[2].state = State::Ready;
                } else {
                    for t in &mut self.live.tasks {
                        if t.state == State::Gated {
                            t.state = State::Ready;
                        }
                    }
                    self.live.duplicate_into(&mut self.saved, &mut self.pool);
                    self.trace.reset(self.policy);
                    self.trace.record("fork", id, self.live.owners[0]);
                }
            }
            sys::CALL | sys::RECEIVE | sys::REPLY => self.rpc(id, op, arg),
            _ => panic!("unimplemented ecall {}", op),
        }
    }

    fn dispatch(&mut self) -> *const Frame {
        loop {
            if self.desk.running {
                return self.desk.dispatch();
            }
            if self.active {
                if matches!(self.live.scenario, Scenario::Mix | Scenario::Pilot) {
                    self.wake_jobs();
                }
                if self.live.complete() || self.trace.ticks >= self.trace.slots.len() {
                    self.finish();
                    continue;
                }
                if self.stop_at.is_some_and(|n| self.trace.ticks >= n)
                    && self.live.tasks[0].state != State::Gated
                {
                    self.pause();
                    out!("lk> ");
                    continue;
                }
                if self.planner_ready() {
                    return self.consult();
                }
                if let Some(id) = self.live.choose(self.policy) {
                    return self.launch_selected(id);
                }
                if self.live.tasks.iter().any(|t| t.state == State::Sleeping) {
                    self.trace.select(IDLE, 0);
                    arch::idle_tick();
                    self.trace.charge(IDLE);
                    continue;
                }
                self.trace.record("stalled", IDLE, 0);
                self.finish();
                continue;
            }
            let mut line = [0; 192];
            self.command(uart::read_line(&mut line));
            if !self.active && !self.desk.running {
                out!("lk> ");
            }
        }
    }

    fn show(&self) {
        let tr = &self.trace;
        let w = &self.live;
        let a = &w.tasks[0];
        log!(
            "BEGIN id={} case={} policy={} bg={} lock={} due={} render={} rounds={} initial={} cut={}",
            self.seq,
            w.scenario.label(),
            self.policy.label(),
            w.background,
            w.holder,
            w.due,
            w.render,
            w.rounds,
            tr.initial.label(),
            w.cut
        );
        tr.emit();
        for (id, t) in w.tasks.iter().enumerate() {
            if t.state != State::Off {
                let (owner, pending) = if let State::Blocked(m) = t.state {
                    (name(w.owners[m]), tr.ticks - t.since)
                } else {
                    ('-', 0)
                };
                log!("TASK id={} cpu={} wait={} end={} value={} root={:#x} period={} budget={} jobs={} late={} worst={} state={} owner={} pc={:#x} sp={:#x} base={} due={}",
                    name(id),t.cpu,t.waited+pending,t.done,t.result,t.space.root,
                    t.job.period,t.job.budget,t.job.done,t.job.misses,t.job.worst,t.state.label(),owner,t.frame.pc,t.frame.x[2],t.base,t.deadline);
            }
        }
        let next = w.choose(self.policy).unwrap_or(IDLE);
        let wait = a.waited
            + if matches!(a.state, State::Blocked(_)) {
                tr.ticks - a.since
            } else {
                0
            };
        log!("RESULT ticks={} us={} a_end={} a_us={} wait={} switches={} complete={} dropped={} restarts={} replies={} paused={} next={} mark={} calls={} scheduler_us={} takeover={}",
            tr.ticks,tr.finish_us,a.done,tr.a_us,wait,tr.switches,w.complete() as u8,tr.dropped,w.restarts,w.replies,
            self.paused as u8,name(next),(self.mark.tasks[0].state!=State::Off) as u8,
            w.calls,w.scheduler_time/arch::TICKS_PER_US,w.takeover);
        log!("END id={}", self.seq);
    }

    fn finish(&mut self) {
        self.trace.finish_us = self.trace.elapsed();
        self.show();
        self.active = false;
        if self.compare != 0 && self.compare < COMPARE.len() {
            let next = if self.live.scenario == Scenario::Pilot {
                planner::TRIALS[self.compare]
            } else {
                COMPARE[self.compare]
            };
            self.compare += 1;
            self.replay(next);
        } else {
            self.compare = 0;
            out!("lk> ");
        }
    }

    fn replay(&mut self, policy: Policy) {
        self.saved.duplicate_into(&mut self.live, &mut self.pool);
        self.start(policy);
        self.trace
            .record("restore", self.live.owners[0], self.live.owners[0]);
    }
}
