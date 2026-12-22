//! Named, stopped execution groups. Only hart zero owns the table. There is
//! exactly one controller, and it cannot run while a branch is dispatched.
mod archive;
mod derive;
mod images;
mod journal;
mod merge;
use crate::{
    arch,
    execute::Request,
    group::{Group, OUT},
    history::History,
    memory::Pool,
    trace::Record,
    versions::Versions,
    Core, N,
};
use journal::{Journal, MAIN};
use lk::{branch as b, err, event, op, policy, state, stop, Reply};

const _: () = assert!(b::MAX_OUTPUTS == N * OUT);

#[derive(Clone, Copy)]
struct Budget {
    steps: usize,
    ticks: usize,
    pages: usize,
    outputs: usize,
}
impl Budget {
    const EMPTY: Self = Self {
        steps: 0,
        ticks: 0,
        pages: 0,
        outputs: 0,
    };
    fn parse(steps: usize, us: usize, pages: usize, outputs: usize) -> Option<Self> {
        if !(1..=b::MAX_STEPS).contains(&steps)
            || !(1..=b::MAX_US).contains(&us)
            || pages > b::MAX_PAGES
            || outputs > b::MAX_OUTPUTS
        {
            return None;
        }
        Some(Self {
            steps,
            ticks: us * arch::TICKS_PER_US,
            pages,
            outputs,
        })
    }
}

struct Branch {
    id: usize,
    parent: usize,
    origin: usize,
    group: Group,
    history: History,
    serial: usize,
    paused: bool,
    limit: Budget,
    used: Budget,
    need_pages: usize,
    need_output: bool,
    runs: usize,
    last: Reply,
}
impl Branch {
    const EMPTY: Self = Self {
        id: 0,
        parent: 0,
        origin: 0,
        group: Group::EMPTY,
        history: History::EMPTY,
        serial: 0,
        paused: false,
        limit: Budget::EMPTY,
        used: Budget::EMPTY,
        need_pages: 0,
        need_output: false,
        runs: 0,
        last: Reply::OK,
    };
    fn release(&mut self, pool: &mut Pool) {
        self.group.clear(pool);
        self.history.clear(pool);
        self.id = 0;
    }
    fn quota(&self) -> usize {
        let mut mask = 0;
        if self.used.steps >= self.limit.steps {
            mask |= b::STEPS;
        }
        if self.used.ticks >= self.limit.ticks {
            mask |= b::TIME;
        }
        if self.need_pages > self.limit.pages - self.used.pages {
            mask |= b::PAGES;
        }
        if self.need_output && self.used.outputs >= self.limit.outputs {
            mask |= b::OUTPUTS;
        }
        mask
    }
    fn state(&self) -> usize {
        let g = &self.group;
        if g.tasks[1..=g.count].iter().any(|t| t.state == state::FAULT) {
            b::FAULT
        } else if g.finished() {
            b::FINISHED
        } else if g.deadlocked() {
            b::DEADLOCK
        } else if self.quota() != 0 {
            b::LIMITED
        } else if self.paused {
            b::PAUSED
        } else if g.ready() == 0 {
            b::WAITING
        } else {
            b::READY
        }
    }
    fn status(&self) -> Reply {
        Reply::data(
            self.id,
            self.parent,
            self.state(),
            self.group.ready(),
            self.paused as usize,
            self.quota(),
        )
    }
}

// Inherited frames and inherited pending outputs belong to the fork
// image. Only new allocations and successful emissions consume credits.
pub struct Meter {
    pub id: usize,
    claims: usize,
    pages: usize,
    serial: usize,
    outputs: usize,
    need_pages: usize,
    need_output: bool,
}
impl Meter {
    const OFF: Self = Self {
        id: 0,
        claims: 0,
        pages: 0,
        serial: 0,
        outputs: 0,
        need_pages: 0,
        need_output: false,
    };
    pub fn allows(&mut self, pool: &Pool, n: usize) -> bool {
        if self.id != 0 && pool.claims - self.claims + n > self.pages {
            self.need_pages = n;
            false
        } else {
            true
        }
    }
    pub fn denied(&self) -> usize {
        if self.need_pages > 0 {
            b::PAGES
        } else if self.need_output {
            b::OUTPUTS
        } else {
            0
        }
    }
}

pub struct Table {
    slots: Option<&'static mut [Branch; b::CAPACITY]>,
    last: usize,
    len: usize,
    saved: Versions,
    journal: Option<&'static mut Journal>,
    report: Option<&'static mut merge::Report>,
    slices: Option<&'static mut merge::Slices>,
    derive: Option<&'static mut derive::Engine>,
    archive: Option<&'static mut archive::Archive>,
    pub meter: Meter,
}
impl Table {
    pub const EMPTY: Self = Self {
        slots: None,
        last: 0,
        len: 0,
        saved: Versions::EMPTY,
        journal: None,
        report: None,
        slices: None,
        derive: None,
        archive: None,
        meter: Meter::OFF,
    };
    pub unsafe fn init_controller(&mut self) {
        static mut SLOTS: [Branch; b::CAPACITY] = [const { Branch::EMPTY }; b::CAPACITY];
        static mut JOURNAL: Journal = Journal::EMPTY;
        static mut REPORT: merge::Report = merge::Report::EMPTY;
        static mut SLICES: merge::Slices = merge::Slices::EMPTY;
        static mut DERIVE: derive::Engine = derive::Engine::EMPTY;
        static mut ARCHIVE: archive::Archive = archive::Archive::EMPTY;
        self.slots = Some(&mut *core::ptr::addr_of_mut!(SLOTS));
        self.journal = Some(&mut *core::ptr::addr_of_mut!(JOURNAL));
        self.report = Some(&mut *core::ptr::addr_of_mut!(REPORT));
        self.slices = Some(&mut *core::ptr::addr_of_mut!(SLICES));
        self.derive = Some(&mut *core::ptr::addr_of_mut!(DERIVE));
        self.archive = Some(&mut *core::ptr::addr_of_mut!(ARCHIVE));
    }
    fn slots(&self) -> &[Branch] {
        self.slots.as_deref().unwrap()
    }
    fn slots_mut(&mut self) -> &mut [Branch] {
        self.slots.as_deref_mut().unwrap()
    }
    fn get(&self, id: usize) -> Result<usize, isize> {
        if id == 0 || id > self.last {
            return Err(err::NOENT);
        }
        self.slots()
            .iter()
            .position(|s| s.id == id)
            .ok_or(err::STALE)
    }
    fn release_branches(&mut self, pool: &mut Pool) {
        for slot in self.slots_mut().iter_mut().filter(|s| s.id != 0) {
            slot.release(pool);
        }
        self.len = 0;
    }
    pub fn clear(&mut self, pool: &mut Pool) {
        self.release_branches(pool);
        self.archive.as_deref_mut().unwrap().clear();
        self.book().rewrite(0, !0, 0);
    }
    pub fn committed(&mut self, pool: &mut Pool, published: usize) {
        self.release_branches(pool);
        self.book().commit(published);
    }
}

impl Core {
    pub fn branch_create(&mut self, x: [usize; 6]) -> Reply {
        let [parent, steps, us, pages, outputs, flags] = x;
        if flags & !b::SUSPEND != 0 {
            return Reply::error(err::ARG);
        }
        let Some(limit) = Budget::parse(steps, us, pages, outputs) else {
            return Reply::error(err::RANGE);
        };
        let tab = &mut self.branches;
        let source = if parent == 0 {
            None
        } else {
            match tab.get(parent) {
                Ok(i) => Some(i),
                Err(e) => return Reply::error(e),
            }
        };
        let Some(index) = tab.slots().iter().position(|s| s.id == 0) else {
            return Reply::error(err::FULL);
        };
        let Some(id) = tab
            .last
            .checked_add(1)
            .filter(|&id| id < lk::history::ID_BIT)
        else {
            return Reply::error(err::FULL);
        };
        let (group, history, serial) = if let Some(i) = source {
            let p = &tab.slots()[i];
            (&p.group, &p.history, p.serial)
        } else {
            (&self.group, &self.history, self.output_serial)
        };
        if group.count == 0 {
            return Reply::error(err::STATE);
        }
        let mut image = *group;
        let origin = image.head;
        image.retain(&mut self.vm.pool);
        let history = history.fork(&mut self.vm.pool);
        image.head = self.trace.add(Record {
            parent: origin,
            branch: id,
            object: id,
            peer: parent,
            event: event::BRANCH_CREATE,
            after: image.ready(),
            start: image.elapsed,
            end: image.elapsed,
            ..Record::EMPTY
        });
        let from = source.map_or(MAIN, |i| 1 << i);
        tab.book().rewrite(from, 0, 1 << index);
        tab.last = id;
        tab.len += 1;
        let slot = &mut tab.slots_mut()[index];
        *slot = Branch {
            id,
            parent,
            origin,
            group: image,
            history,
            serial,
            limit,
            paused: flags != 0,
            ..Branch::EMPTY
        };
        slot.status()
    }

    pub fn branch_info(&mut self, x: [usize; 6]) -> Reply {
        let [id, part, arg, detail, _, _] = x;
        let tab = &self.branches;
        if id == 0 {
            return match part {
                b::STATS => Reply::data(
                    tab.len,
                    b::CAPACITY,
                    tab.last,
                    arch::TICKS_PER_US,
                    b::MAX_STEPS,
                    b::MAX_US,
                ),
                b::LIST => tab
                    .slots()
                    .iter()
                    .filter(|s| s.id != 0)
                    .nth(arg)
                    .map_or(Reply::error(err::NOENT), Branch::status),
                b::OWNER => self.trace.owner(arg),
                _ => Reply::error(err::NOENT),
            };
        }
        let idx = match tab.get(id) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let s = &tab.slots()[idx];
        let g = &s.group;
        match part {
            b::STATUS => s.status(),
            b::LIMITS => Reply::data(
                s.limit.steps,
                s.limit.ticks / arch::TICKS_PER_US,
                s.limit.pages,
                s.limit.outputs,
                s.need_pages,
                s.need_output as usize,
            ),
            b::USAGE => Reply::data(
                s.used.steps,
                s.used.ticks,
                s.used.pages,
                s.used.outputs,
                s.runs,
                g.tasks[1..=g.count].iter().map(|t| t.nout).sum(),
            ),
            b::HEAD => Reply::data(g.head, s.origin, g.elapsed, g.mask(), g.parked(), g.cursor),
            b::TASK => g.task_info(arg),
            b::REG => g.reg(arg, detail),
            b::LINKS => g.links(arg),
            b::DIGEST => g.digest(&mut self.vm.pool, &s.history, arg),
            b::DISK => Reply::data(
                g.disk.persisted_mask as usize,
                g.disk.pending_len as usize,
                0,
                0,
                0,
                0,
            ),
            b::LAST if s.runs != 0 => s.last,
            b::LAST => Reply::error(err::NOENT),
            b::COMPARE => {
                if detail > 1 {
                    return Reply::error(err::ARG);
                }
                let (other, h) = if arg == 0 {
                    (&self.group, &self.history)
                } else {
                    let j = match tab.get(arg) {
                        Ok(j) => j,
                        Err(e) => return Reply::error(e),
                    };
                    let o = &tab.slots()[j];
                    (&o.group, &o.history)
                };
                let left = g.digest(&mut self.vm.pool, &s.history, detail);
                let right = other.digest(&mut self.vm.pool, h, detail);
                Reply::data(
                    usize::from((left.a, left.b) == (right.a, right.b)),
                    left.a,
                    left.b,
                    right.a,
                    right.b,
                    g.ready() ^ other.ready(),
                )
            }
            _ => Reply::error(err::ARG),
        }
    }

    pub fn branch_ctl(&mut self, x: [usize; 6]) -> Reply {
        let [id, action, a, u, p, o] = x;
        let tab = &mut self.branches;
        let index = match tab.get(id) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let s = &mut tab.slots_mut()[index];
        let status = s.state();
        let terminal = matches!(status, b::FAULT | b::FINISHED | b::DEADLOCK);
        match action {
            b::DROP => {
                s.release(&mut self.vm.pool);
                tab.len -= 1;
                tab.book().rewrite(0, 1 << index, 0);
                return Reply::one(tab.len);
            }
            b::ADOPT => {
                if matches!(status, b::FAULT | b::DEADLOCK | b::LIMITED) {
                    return Reply::error(err::STATE);
                }
                let old = self.group.head;
                // Move the references, then release the abandoned main image.
                let parent = s.group.head;
                core::mem::swap(&mut self.group, &mut s.group);
                core::mem::swap(&mut self.history, &mut s.history);
                self.output_serial = s.serial;
                s.release(&mut self.vm.pool);
                tab.len -= 1;
                tab.book().rewrite(1 << index, MAIN | (1 << index), MAIN);
                self.versions.invalidate_local();
                self.lanes = 0;
                let g = &mut self.group;
                g.head = self.trace.add(Record {
                    parent,
                    object: id,
                    branch: id,
                    event: event::BRANCH_ADOPT,
                    peer: old,
                    after: g.ready(),
                    start: g.elapsed,
                    end: g.elapsed,
                    ..Record::EMPTY
                });
                return Reply::data(id, g.head, parent, old, tab.len, g.ready());
            }
            b::PAUSE | b::RESUME => {
                if terminal || s.paused == (action == b::PAUSE) {
                    return Reply::error(err::STATE);
                }
                s.paused = action == b::PAUSE;
            }
            b::START => {
                if terminal {
                    return Reply::error(err::STATE);
                }
                let result = s.group.start(a);
                if result.code != 0 {
                    return result;
                }
            }
            b::SET_LIMITS => {
                if terminal {
                    return Reply::error(err::STATE);
                }
                let Some(limit) = Budget::parse(a, u, p, o) else {
                    return Reply::error(err::RANGE);
                };
                if limit.steps < s.used.steps
                    || limit.ticks < s.used.ticks.min(s.limit.ticks)
                    || limit.pages < s.used.pages
                    || limit.outputs < s.used.outputs
                {
                    return Reply::error(err::RANGE);
                }
                s.limit = limit;
            }
            _ => return Reply::error(err::ARG),
        }
        let reply = s.status();
        if action == b::START {
            tab.mark_task(1 << index, a);
        }
        reply
    }

    // Suspend the controller's entire work group, including its local
    // snapshot relations. No task page, pending output or wait edge from
    // this dispatch belongs to the suspended main line.
    fn swap_branch(&mut self, i: usize) {
        let slot = &mut self.branches.slots_mut()[i];
        core::mem::swap(&mut self.group, &mut slot.group);
        core::mem::swap(&mut self.history, &mut slot.history);
        core::mem::swap(&mut self.output_serial, &mut slot.serial);
        core::mem::swap(&mut self.versions, &mut self.branches.saved);
    }

    pub fn branch_run(&mut self, x: [usize; 6]) -> Reply {
        let [id, strategy, kind, actor, object, slice] = x;
        let i = match self.branches.get(id) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let s = &self.branches.slots()[i];
        if s.state() != b::READY {
            return Reply::error(err::STATE);
        }
        let (num, args) = match strategy {
            policy::ONCE if kind == 0 => (op::ADVANCE, [actor, slice, 0, 0, 0, 0]),
            policy::FOLLOW if kind == 0 => (op::FOLLOW, [actor, slice, 0, 0, 0, 0]),
            _ => (op::RUN, [strategy, kind, actor, object, slice, 0]),
        };
        let mut req = match Request::parse(num, args) {
            Ok(r) => r,
            Err(e) => return Reply::error(e),
        };
        if (actor != 0 || num != op::RUN) && !s.group.valid(actor) {
            return Reply::error(err::NOENT);
        }
        if num == op::ADVANCE && s.group.tasks[actor].state != state::READY {
            return Reply::error(err::STATE);
        }
        if num == op::FOLLOW {
            if let Err(code) = s.group.path(actor) {
                return Reply::error(code);
            }
        }
        req.steps = req.steps.min(s.limit.steps - s.used.steps);
        req.budget = s.limit.ticks - s.used.ticks;
        self.branches.meter = Meter {
            id,
            claims: self.vm.pool.claims,
            pages: s.limit.pages - s.used.pages,
            serial: s.serial,
            outputs: s.limit.outputs - s.used.outputs,
            ..Meter::OFF
        };
        self.branches.tracking(1 << i);
        self.swap_branch(i);
        self.begin_run(req);
        Reply::OK
    }

    pub fn branch_stop(&mut self) {
        let m = core::mem::replace(&mut self.branches.meter, Meter::OFF);
        let i = self.branches.get(m.id).unwrap();
        self.swap_branch(i);
        let s = &mut self.branches.slots_mut()[i];
        let result = &mut self.run.outcome;
        s.runs += 1;
        s.used.steps += result.e;
        s.used.ticks += result.f;
        s.used.pages += self.vm.pool.claims - m.claims;
        s.used.outputs += s.serial - m.serial;
        s.need_pages = m.need_pages;
        s.need_output = m.need_output;
        // A last permitted dispatch can finish the group. Report this
        // ahead of fuel exhaustion; explicit event stops retain their event.
        if matches!(result.a, stop::STEPS | stop::BUDGET | stop::BLOCKED) {
            result.a = match s.state() {
                b::FINISHED => stop::FINISHED,
                b::DEADLOCK => stop::DEADLOCK,
                b::WAITING => stop::BLOCKED,
                b::LIMITED => stop::QUOTA,
                _ => result.a,
            };
        }
        s.last = *result;
    }

    // Check a complete instruction before changing its PC, registers,
    // memory or output queue. The normal trap path still charges time.
    pub fn branch_preflight(&mut self, id: usize, cause: usize, addr: usize) {
        let m = &mut self.branches.meter;
        let task = &self.group.tasks[id];
        let pool = &self.vm.pool;
        if cause == 15 {
            if let Some(n) = self.vm.private_cost(task.image, &task.pages, addr, 1) {
                m.allows(pool, n);
            }
            return;
        }
        if cause != arch::ECALL {
            return;
        }
        let op = task.frame.x[17];
        if op == op::EMIT && task.nout < OUT && self.output_serial - m.serial >= m.outputs {
            m.need_output = true;
        }
        if !matches!(op, op::BLK_FLUSH | op::BLK_READ | op::BLK_WRITE) || !crate::virtio::online() {
            return;
        }
        let sector = task.frame.x[10];
        let va = task.frame.x[11];
        if op == op::BLK_FLUSH {
            m.allows(pool, self.group.disk.flush_cost(pool));
        } else if sector < crate::disk::DISK_BLOCKS {
            if op == op::BLK_READ {
                if let Some(n) =
                    self.vm
                        .private_cost(task.image, &task.pages, va, crate::virtio::SECTOR)
                {
                    m.allows(pool, n);
                }
            } else {
                let mut bytes = [0u8; crate::virtio::SECTOR];
                if self.vm.read_task(id, va, &mut bytes).is_some() {
                    m.allows(pool, self.group.disk.write_cost(pool));
                }
            }
        }
    }
}
