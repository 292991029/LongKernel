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
    };
    pub fn parse(op: usize, x: [usize; 6]) -> Result<Self, isize> {
        let mut cfg = Self::EMPTY;
        match op {
            op::RUN => {
                if !(policy::FIXED..=policy::EDF).contains(&x[0])
                    || (x[1] > event::OTHER && x[1] != event::RACE)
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
    pub fn prepare(&mut self, num: usize, x: [usize; 6]) -> Reply {
        let cfg = match Request::parse(num, x) {
            Ok(c) => c,
            Err(e) => return Reply::error(e),
        };
        if (cfg.actor != 0 || num != op::RUN) && !self.group.valid(cfg.actor) {
            return Reply::error(err::NOENT);
        }
        if num == op::PICK && self.group.tasks[cfg.actor].state != state::READY {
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
        let (id, donor, chain, rec_policy) = if self.run.steps == 0 && c.seed != 0 {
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
        let g = &mut self.group;
        let t = &mut g.tasks[id];
        self.vm.bind(id, t.image, &t.pages);
        self.vm.clock(id, t.quanta, t.cpu);
        t.frame.x[0] = self.id;
        let mut r = Record {
            actor: id,
            policy: rec_policy,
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
        self.run.dispatch_start = now;
        self.run.short_timer = left < t.remaining;
        let until = now + t.remaining.min(left);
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
        if cause == 13 || cause == 15 {
            let write = cause == 15;
            if let Some(page) = self
                .vm
                .resolve_shared(id, &mut self.group.shared, addr, write)
            {
                let peers = self
                    .group
                    .observe_shared(id, page, write, &mut self.versions);
                let frame = &self.group.tasks[id].frame;
                self.run
                    .current
                    .shared_fault(page, write, frame.pc, addr, peers);
                return core::ptr::addr_of!(*frame);
            }
        }
        let t = &mut self.group.tasks[id];
        if cause == 15 && self.vm.resolve_write(id, t.image, &mut t.pages, addr) {
            // Resume the exact faulting instruction under the SAME timer.
            self.run.current.cow += 1;
            return core::ptr::addr_of!(t.frame);
        }
        self.vm.invalidate_writable(id, t.image, &t.pages);
        for s in 0..SHARED_PAGES {
            if (r.sh_write & (1 << s)) != 0 {
                self.vm.pool.invalidate_hash(self.group.shared.frames[s]);
            }
        }
        r.at = t.frame.pc;
        r.cause = cause;
        r.addr = addr;
        r.end = self.run.prefix + now.wrapping_sub(self.run.start);
        r.cpu = now.wrapping_sub(self.run.dispatch_start);
        r.charged = t.charge(r.cpu) as usize;
        r.quanta = t.quanta;
        self.group.cursor = id % crate::N + 1;
        match cause {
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
        r.after = self.group.ready();
        self.group.head = self.trace.add(r);
        self.group.elapsed = r.end;
        self.run.current = r;
        self.run.steps += 1;
        if r.event == event::CANCELLED {
            return self.stop_run(stop::CANCELLED);
        }
        if r.event == event::FAULT {
            return self.stop_run(stop::FAULT);
        }
        if self.run.stops_on_race(self.id != 0) {
            return self.stop_run(stop::RACE);
        }
        if self.run.matches() {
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
