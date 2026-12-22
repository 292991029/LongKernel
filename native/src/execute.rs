//! Dispatch until a requested boundary. A time slice, a dispatch and an
//! application event are distinct. User calls do not mint fresh quanta.
use crate::{
    arch::{self, Frame},
    group::bit,
    respond,
    trace::Record,
    Core,
};
use lk::{err, event, op, policy, state, stop, Reply, ANY, SHARED_PAGES};

#[derive(Copy, Clone)]
pub struct Request {
    pub policy: usize,
    pub seed: usize,
    pub kind: usize,
    pub actor: usize,
    pub object: usize,
    pub steps: usize,
    pub budget: usize,
    until_event: bool,
    pub guarded: bool,
    pub infer: bool,
    pub trial: usize,
    pub order: usize,
    // A derivation forces one actor, preserving the source handoff policy.
    pub derive_policy: usize,
}
impl Request {
    pub const EMPTY: Self = Self {
        policy: 0,
        seed: 0,
        kind: 0,
        actor: 0,
        object: 0,
        steps: 0,
        budget: 0,
        until_event: false,
        guarded: false,
        infer: false,
        trial: 0,
        order: 0,
        derive_policy: 0,
    };
    pub fn derive(tid: usize, policy: usize, budget: usize) -> Self {
        Self {
            policy: policy::ONCE,
            actor: tid,
            steps: 1,
            budget,
            derive_policy: policy,
            ..Self::EMPTY
        }
    }
    pub fn guarded(
        plan: usize,
        steps: usize,
        budget: usize,
        watch: usize,
        expected: usize,
    ) -> Self {
        Self {
            policy: plan & 255,
            order: plan >> 8,
            steps,
            budget,
            actor: watch,
            object: expected,
            guarded: true,
            ..Self::EMPTY
        }
    }
    pub fn parse(op: usize, x: [usize; 6]) -> Result<Self, isize> {
        let mut cfg = Self::EMPTY;
        match op {
            op::RUN => {
                if !(policy::FIXED..=policy::EDF).contains(&x[0])
                    || (x[1] > event::OTHER
                        && !matches!(
                            x[1],
                            event::RACE | event::BLK_READ | event::BLK_WRITE | event::BLK_FLUSH
                        ))
                {
                    return Err(err::ARG);
                }
                cfg.policy = x[0];
                cfg.kind = x[1];
                cfg.actor = x[2];
                cfg.object = x[3];
                cfg.steps = x[4];
                cfg.budget = x[5];
            }
            op::PICK => {
                cfg.policy = policy::ONCE;
                cfg.actor = x[0];
                cfg.steps = 1;
                cfg.budget = x[1]
            }
            op::ADVANCE => {
                if x[1] > 256 {
                    return Err(err::RANGE);
                }
                cfg.policy = policy::ONCE;
                cfg.actor = x[0];
                cfg.steps = x[1];
                cfg.until_event = true;
            }
            op::FOLLOW => {
                cfg.policy = policy::FOLLOW;
                cfg.actor = x[0];
                cfg.steps = x[1];
                cfg.budget = x[2]
            }
            _ => return Err(err::NOSYS),
        }
        if cfg.steps == 0 || cfg.steps > 65535 || cfg.budget > 60_000_000 {
            return Err(err::RANGE);
        }
        cfg.budget *= arch::TICKS_PER_US;
        Ok(cfg)
    }
}

pub struct Run {
    pub active: bool,
    pub cfg: Request,
    start: usize,
    prefix: usize,
    pub steps: usize,
    dispatch_start: usize,
    short_timer: bool,
    redirected: bool,
    pub current: Record,
    pub outcome: Reply,
}

impl Run {
    pub const EMPTY: Self = Self {
        active: false,
        cfg: Request::EMPTY,
        start: 0,
        prefix: 0,
        steps: 0,
        dispatch_start: 0,
        short_timer: false,
        redirected: false,
        current: Record::EMPTY,
        outcome: Reply::OK,
    };
    pub fn begin(&mut self, cfg: Request, elapsed: usize) {
        *self = Self {
            cfg,
            prefix: elapsed,
            start: arch::now(),
            active: true,
            ..Self::EMPTY
        };
    }
    fn matches(&self) -> bool {
        let c = self.cfg;
        let r = &self.current;
        c.kind != event::NONE
            && c.kind == r.event
            && (c.actor == 0 || c.actor == r.actor)
            && (c.object == ANY || c.object == r.object)
    }
    fn stops_on_race(&self, secondary: bool) -> bool {
        let c = self.cfg;
        let r = &self.current;
        if r.race_pages == 0 {
            return false;
        }
        if c.guarded {
            return true;
        }
        // BUG also watches for races during other searches. An explicit
        // RACE request always retains its actor and page restrictions.
        if c.kind != event::RACE {
            return secondary && crate::parallel::bug_mode();
        }
        (c.actor == 0 || c.actor == r.actor)
            && (c.object == ANY || (c.object < SHARED_PAGES && r.race_pages & (1 << c.object) != 0))
    }
    fn elapsed(&self) -> usize {
        arch::now().wrapping_sub(self.start)
    }
}

impl Core {
    pub fn begin_run(&mut self, cfg: Request) {
        if cfg.infer {
            self.samples.reset();
        }
        self.run.begin(cfg, self.group.elapsed);
    }
    pub fn prepare(&mut self, num: usize, x: [usize; 6]) -> Reply {
        let cfg = match Request::parse(num, x) {
            Ok(c) => c,
            Err(e) => return Reply::error(e),
        };
        if (cfg.actor != 0 || num != op::RUN) && !self.group.valid(cfg.actor) {
            return Reply::error(err::NOENT);
        }
        if matches!(num, op::PICK | op::ADVANCE)
            && self.group.tasks[cfg.actor].state != state::READY
        {
            return Reply::error(err::STATE);
        }
        if num == op::FOLLOW {
            if let Err(e) = self.group.path(cfg.actor) {
                return Reply::error(e);
            }
        }
        self.run.begin(cfg, self.group.elapsed);
        Reply::OK
    }
    fn stop_run(&mut self, why: usize) -> *const Frame {
        let elapsed = self.run.elapsed();
        self.group.elapsed = self.run.prefix + elapsed;
        self.run.active = false;
        let r = &self.run.current;
        self.run.outcome = Reply::data(why, r.actor, r.event, r.object, self.run.steps, elapsed);
        self.branches.end_tracking(elapsed);
        if self.run.cfg.derive_policy != 0 {
            let reply = self.derive_next();
            if self.run.active {
                return self.dispatch();
            }
            self.run.outcome = reply;
            return self.return_to_control();
        }
        if self.branches.meter.id != 0 {
            self.branch_stop();
        }
        if self.id == 0 && self.run.cfg.guarded && self.guard_next() {
            return self.dispatch();
        }
        self.return_to_control()
    }
    fn return_to_control(&mut self) -> *const Frame {
        if self.id != 0 {
            crate::parallel::complete(self);
            return core::ptr::null();
        }
        respond(&mut self.root, self.run.outcome);
        arch::arm(arch::QUANTUM * 100);
        core::ptr::addr_of!(self.root)
    }
    pub fn dispatch(&mut self) -> *const Frame {
        if self.id != 0 && crate::parallel::cancelled() {
            return self.stop_run(stop::CANCELLED);
        }
        let c = self.run.cfg;
        if c.policy == policy::FOLLOW && self.group.tasks[c.actor].state == state::READY {
            return self.stop_run(stop::READY);
        }
        let ready = self.group.ready();
        if ready == 0 {
            return self.stop_run(if self.group.finished() {
                stop::FINISHED
            } else {
                stop::BLOCKED
            });
        }
        // A graph decision spans an event, as in ADVANCE. Re-evaluating
        // after a timer between STORE and ECALL can insert a new WAIT
        // before the writer's EMIT in just one of the matched arms.
        // Keep charging each preemption to the step/time budget.
        let graph = c.trial >= lk::graph::DIRECT && c.trial != lk::graph::PLAIN;
        let resume = graph && self.run.current.event == event::TIMER;
        let (id, donor, chain, rec_policy) = if resume {
            let r = &self.run.current;
            (r.actor, r.donor, r.chain, r.policy)
        } else if c.order != 0 {
            let id = c.order & 15;
            if ready & bit(id) == 0 {
                return self.stop_run(stop::UNAVAILABLE);
            }
            (id, id, bit(id), policy::ONCE)
        } else if self.run.steps == 0 && c.seed != 0 {
            if self.group.tasks[c.seed].state != state::READY {
                return self.stop_run(stop::BLOCKED);
            }
            (c.seed, c.seed, bit(c.seed), policy::ONCE)
        } else {
            match c.policy {
                policy::ONCE => (c.actor, c.actor, bit(c.actor), policy::ONCE),
                policy::FOLLOW => match self.group.path(c.actor) {
                    Ok((id, mask)) => (id, c.actor, mask, policy::FOLLOW),
                    Err(_) => return self.stop_run(stop::BLOCKED),
                },
                p => {
                    let (id, donor) = self.group.choose(p).unwrap();
                    let path = self.group.path(donor).map_or(bit(id), |(_, mask)| mask);
                    (id, donor, path, p)
                }
            }
        };
        // Only divert an actual choice of the reader. A third task keeps
        // its usual rank. An explicit prefix is consumed by its owner only.
        let selected = if resume {
            id
        } else if c.trial == lk::rule::CONSTRAINED {
            self.rules.redirect(id)
        } else if graph {
            let Some(next) = self.graph.select(&self.group, id) else {
                return self.stop_run(stop::UNAVAILABLE);
            };
            next
        } else {
            id
        };
        if !resume {
            self.run.redirected = selected != id;
        }
        let (id, donor, chain, rec_policy) = if self.run.redirected {
            if ready & bit(selected) == 0 {
                return self.stop_run(stop::UNAVAILABLE);
            }
            (selected, selected, bit(selected), policy::ONCE)
        } else {
            (id, donor, chain, rec_policy)
        };
        self.branches.begin_dispatch(&self.group, &self.vm.pool, id);
        let g = &mut self.group;
        g.lr_owner = 0;
        let t = &mut g.tasks[id];
        self.vm.bind(id, t.image, &t.pages);
        self.vm.clock(id, t.quanta, t.cpu);
        t.frame.x[0] = self.id;
        let mut r = Record {
            branch: self.branches.meter.id,
            actor: id,
            policy: if c.derive_policy != 0 {
                c.derive_policy
            } else {
                rec_policy
            },
            ready,
            pc: t.frame.pc,
            donor,
            chain,
            hart: self.id,
            parent: g.head,
            ..Record::EMPTY
        };
        let now = arch::now();
        let elapsed = now.wrapping_sub(self.run.start);
        let left = if c.budget == 0 {
            usize::MAX
        } else {
            c.budget.saturating_sub(elapsed)
        };
        if left == 0 {
            return self.stop_run(stop::BUDGET);
        }
        r.start = self.run.prefix + elapsed;
        self.run.current = r;
        self.versions.next_seq = self.trace.sequence + 1;
        self.run.dispatch_start = now;
        self.run.short_timer = left < t.remaining;
        let until = now.wrapping_add(t.remaining.min(left));
        unsafe { core::arch::asm!("csrw 0x14d, {}",in(reg)until,options(nostack)) }
        core::ptr::addr_of!(t.frame)
    }
    pub fn worker_trap(&mut self, cause: usize, addr: usize, now: usize) -> *const Frame {
        if cause == arch::SOFT {
            arch::clear_ipi();
            let actor = self.run.current.actor;
            if self.id == 0 || !crate::parallel::cancelled() {
                return core::ptr::addr_of!(self.group.tasks[actor].frame);
            }
            // The interrupted task already ran. Account and trace the
            // partial dispatch through the same path as all other traps.
        }
        let mut r = self.run.current;
        let id = r.actor;
        if (cause == 13 || cause == 15)
            && crate::memory::shared_slot(addr).is_some()
            && self.emulate_shared(id, cause, addr)
        {
            return core::ptr::addr_of!(self.group.tasks[id].frame);
        }
        if self.branches.meter.id != 0 && self.branches.meter.denied() == 0 {
            self.branch_preflight(id, cause, addr);
        }
        let denied = self.branches.meter.denied();
        let t = &mut self.group.tasks[id];
        if denied == 0 && cause == 15 && self.vm.resolve_write(id, t.image, &mut t.pages, addr) {
            // Resume the exact faulting instruction under the SAME timer.
            self.run.current.cow += 1;
            return core::ptr::addr_of!(t.frame);
        }
        self.vm.invalidate_writable(id, t.image, &t.pages);
        r.at = t.frame.pc;
        r.cause = cause;
        r.addr = addr;
        r.end = self.run.prefix + now.wrapping_sub(self.run.start);
        r.cpu = now.wrapping_sub(self.run.dispatch_start);
        r.charged = t.charge(r.cpu) as usize;
        r.quanta = t.quanta;
        self.group.cursor = id % crate::N + 1;
        match cause {
            _ if denied != 0 => {
                r.event = event::QUOTA;
                r.object = denied;
            }
            arch::SOFT => r.event = event::CANCELLED,
            arch::TIMER => {
                r.event = if self.run.short_timer {
                    event::LIMIT
                } else {
                    event::TIMER
                };
            }
            arch::ECALL => {
                let reply = self.worker_call(id, &mut r);
                r.code = reply.code;
                respond(&mut self.group.tasks[id].frame, reply);
            }
            _ => {
                r.event = event::FAULT;
                r.object = cause;
                self.finish_task(id, state::FAULT, cause, &mut r);
            }
        }
        self.branches
            .finish_dispatch(&self.group, &r, self.trace.sequence + 1);
        r.after = self.group.ready();
        self.group.head = self.trace.add(r);
        self.group.elapsed = r.end;
        self.run.current = r;
        self.run.steps += 1;
        if r.event == event::QUOTA {
            return self.stop_run(stop::QUOTA);
        }
        if r.event == event::CANCELLED {
            return self.stop_run(stop::CANCELLED);
        }
        if r.event == event::FAULT {
            return self.stop_run(stop::FAULT);
        }
        if self.run.stops_on_race(self.id != 0) {
            return self.stop_run(stop::RACE);
        }
        if self.run.cfg.guarded {
            // Check the newly blocked task immediately. A closed wait cycle
            // cannot be rescued by unrelated ready or parked tasks.
            if matches!(r.event, event::WAIT | event::CALL)
                && self.group.path(id) == Err(err::CYCLE)
            {
                return self.stop_run(stop::DEADLOCK);
            }
            // A prescribed action spans timer preemptions, like ADVANCE.
            if r.event != event::TIMER && !self.run.redirected {
                self.run.cfg.order >>= 4;
            }
            let cfg = self.run.cfg;
            let marker = cfg.actor == (lk::guard::UNTIL_EMIT | id);
            if r.event == event::EXIT
                && (marker || ((cfg.actor == id || cfg.actor == ANY) && r.object != cfg.object))
            {
                return self.stop_run(stop::MISMATCH);
            }
            if cfg.budget != 0 && self.run.elapsed() >= cfg.budget {
                return self.stop_run(stop::BUDGET);
            }
            // A live task may signal a bounded milestone using a normal
            // reversible output. Only an EMIT from this dispatch qualifies.
            if marker && r.event == event::EMIT {
                let task = &self.group.tasks[id];
                if task.pending[task.nout - 1].value == cfg.object {
                    return self.stop_run(if cfg.order == 0 {
                        stop::REACHED
                    } else {
                        stop::UNAVAILABLE
                    });
                }
            }
            // Finishing on exactly the last permitted dispatch is a success.
            // A parked task alone neither requires a START nor implies a cycle.
            if r.after == 0 {
                let why = if self.group.unfinished() == 0 {
                    if cfg.order == 0 {
                        stop::FINISHED
                    } else {
                        stop::UNAVAILABLE
                    }
                } else if self.group.deadlocked() {
                    stop::DEADLOCK
                } else {
                    stop::BLOCKED
                };
                return self.stop_run(why);
            }
        }
        // ADVANCE always charges and traces timer preemptions. Re-dispatch
        // this task only, up to the caller's explicit limit.
        if self.run.matches() || (self.run.cfg.until_event && r.event != event::TIMER) {
            return self.stop_run(stop::EVENT);
        }
        let cfg = self.run.cfg;
        if cfg.policy == policy::FOLLOW && self.group.tasks[cfg.actor].state == state::READY {
            return self.stop_run(stop::READY);
        }
        if cfg.budget != 0 && self.run.elapsed() >= cfg.budget {
            return self.stop_run(stop::BUDGET);
        }
        if self.run.steps >= cfg.steps {
            return self.stop_run(stop::STEPS);
        }
        self.dispatch()
    }
}
