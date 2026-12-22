//! A derivation is a bounded, stopped fork of MAIN, guided by another
//! branch's timeline. Never publish it or advance the source implicitly.
//! No borrowed references survive an sret into a guest.
mod plan;
mod replay;
mod view;

use super::{
    journal::{Journal, ENTRIES, HISTORIES, MAIN},
    Meter, Table,
};
use crate::{arch, execute::Request, group::bit, memory::PAGE, Core};
use lk::{branch as b, derive as d, err, event, merge as m, state, Reply, SHARED, SHARED_PAGES};

const BYTES: usize = PAGE * SHARED_PAGES;
const ROOT: u16 = u16::MAX;
const _: () = assert!(ENTRIES < ROOT as usize);
type Outcome<T> = Result<T, usize>;

// Resolved once while the only controller is suspended. A frozen source
// never looks up a branch, even when a rerun discovers a different path.
#[derive(Clone, Copy)]
pub(super) struct Source {
    pub tip: usize,
    pub head: usize,
    pub count: usize,
    pub limited: bool,
    pub remaining: usize,
}

#[derive(Clone, Copy)]
struct Goal {
    source: usize,
    kind: usize,
    key: usize,
    detail: usize,
    steps: usize,
    us: usize,
}
impl Goal {
    const EMPTY: Self = Self {
        source: 0,
        kind: 0,
        key: 0,
        detail: 0,
        steps: 0,
        us: 0,
    };
    fn parse(args: [usize; 6], count: usize) -> Result<Self, isize> {
        let [source, kind, key, detail, steps, us] = args;
        if kind & d::PLAN != 0 {
            if steps != 0 || us != 0 {
                return Err(err::ARG);
            }
        } else if steps > d::MAX_STEPS || !(1..=b::MAX_US).contains(&us) {
            return Err(err::RANGE);
        }
        match kind & !d::PLAN {
            d::ALL if key == 0 && detail == 0 => {}
            d::EMIT if detail <= crate::group::OUT => {}
            d::TASK if detail == 0 => {}
            d::MEMORY => {
                if !(SHARED..SHARED + BYTES).contains(&key)
                    || detail == 0
                    || detail > SHARED + BYTES - key
                {
                    return Err(err::RANGE);
                }
            }
            d::REPLY if detail <= count => {}
            d::SECTOR if detail == 0 => {
                if key >= crate::disk::DISK_BLOCKS {
                    return Err(err::RANGE);
                }
            }
            d::VALUE => {}
            _ => return Err(err::ARG),
        }
        if matches!(kind & !d::PLAN, d::TASK | d::EMIT | d::REPLY) && !(1..=count).contains(&key) {
            return Err(err::NOENT);
        }
        Ok(Self {
            source,
            kind,
            key,
            detail,
            steps,
            us,
        })
    }
    fn mode(self) -> usize {
        self.kind & !d::PLAN
    }
}

#[derive(Clone, Copy)]
struct Row {
    key: u16,
    actor: u8,
    event: u8,
    tasks: u8,
    action: u8,
    seq: usize,
    // One witness pointing forward to the consumer. All input edges
    // participate in the backward pass, even when they share this row.
    next: u16,
    via: u8,
    resource: usize,
    reason: u8,
    address: usize,
    old: u8,
    new: u8,
    produced: usize,
    steps: u32,
    dispatches: u32,
}
impl Row {
    const EMPTY: Self = Self {
        key: 0,
        actor: 0,
        event: 0,
        tasks: 0,
        action: 0,
        seq: 0,
        next: 0,
        via: 0,
        resource: 0,
        reason: 0,
        address: 0,
        old: 0,
        new: 0,
        produced: 0,
        steps: 0,
        dispatches: 0,
    };
    fn select(&mut self, next: u16, via: usize, resource: usize) {
        if next != 0 && (self.next == 0 || next == ROOT) {
            self.next = next;
            self.via = via as u8;
            self.resource = resource;
            self.action = d::NEEDED as u8;
        }
    }
    fn is_start(self) -> bool {
        self.event == 0 && self.actor != 0
    }
    fn timer(self) -> bool {
        matches!(self.event as usize, event::TIMER | event::LIMIT)
    }
}

pub(super) struct Engine {
    goal: Goal,
    source: Source,
    main_head: usize,
    rows: [Row; ENTRIES],
    len: usize,
    selected: usize,
    tasks: usize,
    target: usize,
    status: usize,
    reason: usize,
    cursor: usize,
    reused: usize,
    redone: usize,
    dirty: usize,
    outputs: usize,
    pages: usize,
    ticks: usize,
    steps: usize,
    started: usize,
    slot: usize,
    // A fresh run may hit different timer boundaries on its way to
    // the same application event. These fields are kernel-owned.
    end: usize,
    remaining: usize,
    expected: replay::Footprint,
    actual: replay::Footprint,
    needs: plan::Needs,
    changes: [replay::Revision; d::MAX_REPLANS],
    replans: usize,
}

impl Engine {
    pub(super) const EMPTY: Self = Self {
        goal: Goal::EMPTY,
        source: Source {
            tip: 0,
            head: 0,
            count: 0,
            limited: false,
            remaining: 0,
        },
        main_head: 0,
        rows: [Row::EMPTY; ENTRIES],
        len: 0,
        selected: 0,
        tasks: 0,
        target: 0,
        status: 0,
        reason: 0,
        cursor: 0,
        reused: 0,
        redone: 0,
        dirty: 0,
        outputs: 0,
        pages: 0,
        ticks: 0,
        steps: 0,
        started: 0,
        slot: 0,
        end: 0,
        remaining: 0,
        expected: replay::Footprint::EMPTY,
        actual: replay::Footprint::EMPTY,
        needs: plan::Needs::EMPTY,
        changes: [const { replay::Revision::EMPTY }; d::MAX_REPLANS],
        replans: 0,
    };
    pub(in crate::branches) fn forget(&mut self) {
        self.status = 0;
    }
    fn reset(&mut self, goal: Goal, source: Source, main_head: usize) {
        self.goal = goal;
        self.source = source;
        self.main_head = main_head;
        self.pages = 0;
        self.ticks = 0;
        self.steps = 0;
        self.replans = 0;
        self.started = arch::now();
        self.begin_pass();
    }
    fn begin_pass(&mut self) {
        self.len = 0;
        self.selected = 0;
        self.tasks = 0;
        self.target = 0;
        self.status = 0;
        self.reason = 0;
        self.cursor = 0;
        self.reused = 0;
        self.redone = 0;
        self.dirty = 0;
        self.outputs = 0;
        self.remaining = 0;
    }
    fn time_left(&self) -> Outcome<usize> {
        let left = (self.goal.us * arch::TICKS_PER_US)
            .saturating_sub(arch::now().wrapping_sub(self.started));
        if left == 0 {
            Err(d::TIME)
        } else {
            Ok(left)
        }
    }
    fn create(&mut self, k: &mut Core) -> Outcome<()> {
        self.time_left()?;
        // No more than one new row per replay or START. Check again
        // before every real dispatch (preemptions are not predictable).
        if k.branches.book().room() < self.selected {
            return Err(d::SPACE);
        }
        let fork = k.branch_create([
            0,
            self.goal.steps.max(1),
            self.goal.us,
            b::MAX_PAGES,
            b::MAX_OUTPUTS,
            b::SUSPEND,
        ]);
        if fork.code != 0 {
            return Err(d::SPACE);
        }
        self.target = fork.a;
        self.slot = k.branches.get(fork.a).unwrap();
        k.branches.meter = Meter {
            id: self.target,
            claims: k.vm.pool.claims,
            pages: b::MAX_PAGES,
            serial: k.output_serial,
            outputs: b::MAX_OUTPUTS,
            ..Meter::OFF
        };
        k.swap_branch(self.slot);
        Ok(())
    }
    fn start(&mut self, k: &mut Core) -> Outcome<bool> {
        let result = self.plan(k);
        if self.replans != 0 {
            self.changes[self.replans - 1].after = self.tasks;
        }
        result?;
        if self.selected == 0 {
            self.status = d::EMPTY;
            return Ok(false);
        }
        if self.goal.kind & d::PLAN != 0 {
            self.status = d::PLANNED;
            return Ok(false);
        }
        if self.source.tip & HISTORIES != 0 && k.branches.book().room() < self.selected {
            // No borrowed key survives this pass. Re-resolve positions and
            // recheck MAIN's evidence after making space for the candidate.
            self.time_left()?;
            k.branches.book().reserve_replay(self.selected);
            self.begin_pass();
            let result = self.plan(k);
            if self.replans != 0 {
                self.changes[self.replans - 1].after = self.tasks;
            }
            result?;
        }
        self.create(k)?;
        self.drive(k)
    }
    // true means the controller stays suspended until the next worker trap.
    fn drive(&mut self, k: &mut Core) -> Outcome<bool> {
        while self.cursor < self.len {
            let r = self.rows[self.cursor];
            if r.next == 0 {
                self.cursor += 1;
                continue;
            }
            self.time_left()?;
            let actor = r.actor as usize;
            if k.branches.book().room() == 0 {
                return Err(d::SPACE);
            }
            if r.is_start() {
                if k.group.start(actor).code != 0 {
                    return Err(d::COLLISION);
                }
                k.branches.mark_task(1 << self.slot, actor);
                self.rows[self.cursor].action = d::STARTED as u8;
                self.cursor += 1;
                continue;
            }
            if k.group.tasks[actor].state != state::READY {
                return Err(d::DIVERGED);
            }
            if self.remaining == 0 {
                if self.can_reuse(k) {
                    self.reuse(k)?;
                    self.reused += 1;
                    self.cursor += 1;
                    continue;
                }
                self.prepare_redo(k.branches.book())?;
            }
            if self.steps >= self.goal.steps {
                return Err(d::STEPS);
            }
            let policy = k.branches.book().images[self.rows[self.end].key as usize].policy as usize;
            let left = self.time_left()?;
            if r.steps == 0 {
                k.branches.tracking(1 << self.slot);
            } else {
                k.branches.continue_action(1 << self.slot);
            }
            k.begin_run(Request::derive(actor, policy, left));
            return Ok(true);
        }
        if k.group.deadlocked() {
            return Err(d::STATE);
        }
        self.time_left()?;
        self.status = d::BUILT;
        Ok(false)
    }

    fn leave(&mut self, k: &mut Core) {
        if self.target != 0 {
            let meter = core::mem::replace(&mut k.branches.meter, Meter::OFF);
            self.outputs = k.output_serial - meter.serial;
            self.pages += k.vm.pool.claims - meter.claims;
            k.swap_branch(self.slot);
            if self.status != d::BUILT {
                // All newly logged effects belong only to the discarded
                // branch. Keep the diagnostic rows and monotonically issued IDs.
                k.branch_ctl([self.target, b::DROP, 0, 0, 0, 0]);
                self.target = 0;
            }
        }
    }
    fn complete(&mut self, k: &mut Core, outcome: Outcome<bool>) -> Reply {
        if matches!(outcome, Ok(true)) {
            return Reply::OK;
        }
        if let Err(reason) = outcome {
            self.status = d::REFUSED;
            self.reason = reason;
        }
        self.leave(k);
        self.ticks = arch::now().wrapping_sub(self.started);
        if self.source.tip & HISTORIES != 0 && self.goal.kind & d::PLAN == 0 {
            k.branches.archive.as_deref_mut().unwrap().charge(
                self.source.tip,
                self.steps,
                self.ticks,
                self.status == d::BUILT,
            );
        }
        self.summary()
    }
}

impl Core {
    pub fn branch_derive(&mut self, args: [usize; 6]) -> Reply {
        let src = match self.branches.get(args[0]) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let s = &self.branches.slots()[src];
        let source = Source {
            tip: 1 << src,
            head: s.group.head,
            count: s.group.count,
            limited: s.state() == b::LIMITED,
            remaining: d::MAX_STEPS,
        };
        self.derive_from(args, source)
    }
    pub fn history_derive(&mut self, args: [usize; 6]) -> Reply {
        let archive = self.branches.archive.as_deref().unwrap();
        match archive.source(args[0], args[1] & d::PLAN != 0) {
            Ok(source) => self.derive_from(args, source),
            Err(e) => Reply::error(e),
        }
    }
    fn derive_from(&mut self, args: [usize; 6], source: Source) -> Reply {
        let mut goal = match Goal::parse(args, source.count) {
            Ok(g) => g,
            Err(e) => return Reply::error(e),
        };
        goal.steps = goal.steps.min(source.remaining);
        let engine = self.branches.derive.take().unwrap();
        engine.reset(goal, source, self.group.head);
        let outcome = engine.start(self);
        let reply = engine.complete(self, outcome);
        self.branches.derive = Some(engine);
        reply
    }
    pub fn derive_next(&mut self) -> Reply {
        let engine = self.branches.derive.take().unwrap();
        let outcome = engine.after_dispatch(self).and_then(|replan| {
            if !replan {
                return engine.drive(self);
            }
            engine.leave(self);
            engine.begin_pass();
            engine.start(self)
        });
        let reply = engine.complete(self, outcome);
        self.branches.derive = Some(engine);
        reply
    }
}
