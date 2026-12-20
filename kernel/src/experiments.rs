//! The two experiments that go beyond a single shared lock.
//! CPU budgets use completed U-mode quanta. UART formatting is outside the run.
use crate::{
    task::{Scenario, State, Task},
    Kernel,
};
use abi::{role, sys};

const CLIENT: usize = 0;
const SERVICE: usize = 2;

impl Kernel {
    pub(super) fn rpc(&mut self, id: usize, op: usize, value: usize) {
        let w = &mut self.live;
        match op {
            sys::CALL => {
                // Keep the outstanding word until a reply commits. A fresh server
                // may receive that same word after the previous one faults.
                w.request = Some(value);
                w.tasks[id].state = State::Blocked(SERVICE);
                w.tasks[id].since = self.trace.ticks;
                self.trace.record("call", id, value);
                if w.tasks[SERVICE].state == State::Receiving {
                    w.tasks[SERVICE].frame.x[10] = value;
                    w.tasks[SERVICE].state = State::Ready;
                    self.trace.record("receive", SERVICE, value);
                }
            }
            sys::RECEIVE => {
                if let Some(word) = w.request {
                    w.tasks[id].frame.x[10] = word;
                    self.trace.record("receive", id, word);
                } else if w.tasks[CLIENT].state == State::Done {
                    w.tasks[id].frame.x[10] = usize::MAX;
                } else {
                    w.tasks[id].state = State::Receiving;
                }
            }
            sys::REPLY => {
                w.request = None;
                w.replies += 1;
                let client = &mut w.tasks[CLIENT];
                client.frame.x[10] = value;
                client.waited += self.trace.ticks - client.since;
                client.state = State::Ready;
                self.trace.record("reply", id, value);
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn fault(&mut self, id: usize, cause: usize, addr: usize) {
        self.trace.record("fault", id, cause);
        self.trace.record("pc", id, self.live.tasks[id].frame.pc);
        self.trace.record("address", id, addr);
        if self.live.scenario == Scenario::Service && id == SERVICE && self.live.restarts == 0 {
            let mut fresh = Task::create(&mut self.pool, id, [role::WORKER, 0, 0], 2);
            let old = &mut self.live.tasks[id];
            fresh.cpu = old.cpu;
            fresh.baseline = old.cpu;
            self.trace.record("old_root", id, old.space.root);
            old.space.free(&mut self.pool);
            *old = fresh;
            self.live.restarts += 1;
            self.trace.record("restart", id, fresh.space.root);
            if let Some(word) = self.live.request {
                self.trace.record("retry", id, word);
            }
        } else {
            self.live.tasks[id].state = State::Done;
        }
    }

    // An implicit-deadline periodic task has an activation every P slots and
    // is suspended once it has received its Q slots. Backlogged jobs keep
    // their original absolute deadlines, even when overload spans periods.
    pub(super) fn periodic_tick(&mut self, id: usize) {
        let t = &mut self.live.tasks[id];
        let job = &mut t.job;
        if t.cpu != (job.done + 1) * job.budget {
            return;
        }
        job.done += 1;
        let late = self.trace.ticks.saturating_sub(t.deadline);
        if late > 0 {
            job.misses += 1;
        }
        job.worst = job.worst.max(late);
        self.trace.record("job", id, t.deadline);
        if job.done == job.count {
            // The U program will now run a final exit syscall, without a new job.
            t.deadline = 0;
            return;
        }
        job.release = t.deadline;
        t.deadline += job.period;
        if job.release > self.trace.ticks {
            t.state = State::Sleeping;
        }
    }

    pub(super) fn wake_jobs(&mut self) {
        for t in &mut self.live.tasks {
            if t.state == State::Sleeping && t.job.release <= self.trace.ticks {
                t.state = State::Ready;
            }
        }
    }
}
