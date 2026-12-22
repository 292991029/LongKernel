//! Reuse the user instruction interval, not the effects of an old kernel
//! decision. Reissue the trap against current waiters, clocks, virtual
//! disk and pending mail. New dispatches get their own journal entries.
use super::{bit, d, event, Core, Engine, Journal, Outcome, Row, BYTES, SHARED};
use crate::{
    branches::images::{Effect, Image},
    group::Task,
    memory::{Vm, PAGE},
    respond,
    trace::Record,
    virtio::SECTOR,
};
use lk::stop;

// An input-dependent address can move the slice to an entirely different
// producer. Retain only the newly observed external read mask. No frame,
// dispatch slot or output from a rejected pass survives into another pass.
pub(super) struct Revision {
    pub start: usize,
    pub end: usize,
    pub before: usize,
    pub after: usize,
    pub steps: usize,
    pub removed: usize,
    pub added: usize,
    pub reads: [u8; BYTES / 8],
}
impl Revision {
    pub const EMPTY: Self = Self {
        start: 0,
        end: 0,
        before: 0,
        after: 0,
        steps: 0,
        removed: 0,
        added: 0,
        reads: [0; BYTES / 8],
    };
}
fn difference(a: &[u8], b: &[u8]) -> usize {
    for (i, (&x, &y)) in a.iter().zip(b).enumerate() {
        if x & !y != 0 {
            return SHARED + 8 * i + (x & !y).trailing_zeros() as usize;
        }
    }
    0
}

#[derive(PartialEq, Eq)]
pub(super) struct Footprint {
    reads: [u8; BYTES / 8],
    writes: [u8; BYTES / 8],
}
impl Footprint {
    pub(super) const EMPTY: Self = Self {
        reads: [0; BYTES / 8],
        writes: [0; BYTES / 8],
    };
    fn observe(&mut self, j: &Journal, im: &Image) {
        for op in j.data.accesses(im) {
            let a = op.access();
            for i in a.offset..a.offset + a.width {
                let m = 1 << (i % 8);
                if a.read && self.writes[i / 8] & m == 0 {
                    self.reads[i / 8] |= m;
                }
                if a.write {
                    self.writes[i / 8] |= m;
                }
            }
        }
    }
}

impl Row {
    fn miss(&mut self, why: usize, addr: usize, old: u8, new: u8) -> bool {
        self.reason = why as u8;
        self.address = addr;
        self.old = old;
        self.new = new;
        false
    }
}

// A wake or delivery can change a different task without running a
// single user instruction on that task. Private pages then stay equal.
fn unchanged(a: &Task, b: &Task) -> bool {
    a.state == b.state
        && a.object == b.object
        && a.value == b.value
        && a.tag == b.tag
        && a.frame.pc == b.frame.pc
        && a.frame.x[1..] == b.frame.x[1..]
        && a.nout == b.nout
        && a.cpu == b.cpu
        && a.quanta == b.quanta
        && a.remaining == b.remaining
        && a.pending[..a.nout]
            .iter()
            .zip(&b.pending)
            .all(|(x, y)| (x.value, x.tag) == (y.value, y.tag))
}

impl Engine {
    pub(super) fn can_reuse(&mut self, k: &Core) -> bool {
        let row = &mut self.rows[self.cursor];
        let j = k.branches.journal.as_deref().unwrap();
        let key = row.key as usize;
        let im = &j.images[key];
        if self.changes[..self.replans]
            .iter()
            .any(|c| c.start == self.cursor)
        {
            return row.miss(d::PATH, 0, 0, 0);
        }
        if self.dirty & bit(im.actor) != 0 {
            return row.miss(d::CONTINUATION, 0, 0, 0);
        }
        if j.entries[key].delta.observed {
            return row.miss(d::OBSERVED, 0, 0, 0);
        }
        if let Effect::Read(old) = &im.effect {
            let mut current = [0u8; SECTOR];
            k.group.disk.read(im.object, &mut current);
            if let Some(i) = current.iter().zip(old).position(|(a, b)| a != b) {
                return row.miss(d::DISK, im.object * SECTOR + i, old[i], current[i]);
            }
        }
        // Reuse the now idle backward map for a byte-exact private
        // overlay. Never modify the candidate on a failed comparison.
        let local = &mut self.needs.memory;
        for op in j.data.accesses(im) {
            let a = op.access();
            local[a.offset..a.offset + a.width].fill(0);
        }
        let mut amo = j.data.amo_inputs(im);
        for op in j.data.accesses(im) {
            let a = op.access();
            let original = if a.write && a.read {
                let Some(old) = amo.next() else {
                    return row.miss(d::PROOF, SHARED + a.offset, 0, 0);
                };
                old
            } else {
                &op.value
            };
            let mut input = [0; 8];
            if a.read {
                Vm::read_shared_bytes(&k.group.shared, a.offset, &mut input[..a.width]);
            }
            for (i, &raw) in input[..a.width].iter().enumerate() {
                let pos = a.offset + i;
                let current = if local[pos] == 0 {
                    raw
                } else {
                    (local[pos] - 1) as u8
                };
                if a.read && original[i] != current {
                    return row.miss(d::CHANGED, SHARED + pos, original[i], current);
                }
                if a.write {
                    local[pos] = op.value[i] as u16 + 1;
                }
            }
        }
        true
    }

    // Replay only the side effects actually produced by U-mode. The old
    // trap's response registers will be replaced by worker_call below.
    fn restore_user(k: &mut Core, key: usize, r: &mut Record) {
        let j = k.branches.journal.as_deref().unwrap();
        let im = &j.images[key];
        let tid = im.actor;
        let g = &mut k.group;
        g.lr_owner = 0;
        let t = &mut g.tasks[tid];
        let saved = j
            .data
            .contexts(im)
            .find(|s| s.tid == tid)
            .unwrap()
            .task
            .into_task(t.pages);
        j.data.write_private(im, &mut k.vm.pool, &mut t.pages);
        t.frame = saved.frame;
        t.cpu = saved.cpu;
        t.quanta = saved.quanta;
        t.remaining = saved.remaining;
        k.vm.clock(tid, t.quanta, t.cpu);
        k.vm.bind(tid, t.image, &t.pages);
        if !matches!(im.event, event::TIMER | event::LIMIT) {
            t.frame.pc -= 4;
            t.frame.x[10..13].copy_from_slice(&im.args);
        }
        r.at = t.frame.pc;
        r.quanta = t.quanta;
        g.cursor = tid % crate::N + 1;
        for op in j.data.accesses(im) {
            let a = op.access();
            if a.write {
                k.vm.write_shared_bytes(&mut g.shared, a.offset, &op.value[..a.width]);
            }
            // A reused load can race with a new writer even when the
            // byte value is unchanged. Recompute the witnesses, leaving
            // trap cause and access PCs zero (no new hardware trap).
            for page in a.offset / PAGE..=(a.offset + a.width - 1) / PAGE {
                let start = a.offset.max(page * PAGE);
                let end = (a.offset + a.width).min((page + 1) * PAGE);
                let mut peers = 0;
                for w in start / 8..=(end - 1) / 8 {
                    peers |= k
                        .history
                        .observe(&mut k.vm.pool, g, &mut k.versions, tid, w, a);
                }
                if a.read {
                    r.shared_fault(
                        page,
                        false,
                        0,
                        SHARED + a.offset,
                        if a.write { 0 } else { peers },
                    );
                }
                if a.write {
                    r.shared_fault(page, true, 0, SHARED + a.offset, peers);
                }
            }
        }
    }

    pub(super) fn reuse(&mut self, k: &mut Core) -> Outcome<()> {
        let row = self.rows[self.cursor];
        let key = row.key as usize;
        let tid = row.actor as usize;
        let g = &k.group;
        let j = k.branches.journal.as_deref().unwrap();
        let mut r = Record {
            parent: g.head,
            actor: tid,
            branch: self.target,
            pc: g.tasks[tid].frame.pc,
            policy: j.images[key].policy as usize,
            start: g.elapsed,
            end: g
                .elapsed
                .checked_add(j.entries[key].delta.ticks)
                .ok_or(d::OVERFLOW)?,
            ready: g.ready(),
            event: row.event as usize,
            ..Record::EMPTY
        };
        k.branches.tracking(1 << self.slot);
        k.branches.book().begin_reuse(key);
        k.versions.next_seq = k.trace.sequence + 1;
        Self::restore_user(k, key, &mut r);
        if !row.timer() {
            let reply = k.worker_call(tid, &mut r);
            r.code = reply.code;
            respond(&mut k.group.tasks[tid].frame, reply);
        }
        r.after = k.group.ready();
        k.branches
            .finish_dispatch(&k.group, &r, k.trace.sequence + 1);
        k.branches.end_tracking(r.end - r.start);
        k.group.elapsed = r.end;
        k.group.head = k.trace.add(Record {
            event: event::REUSE,
            object: row.seq,
            peer: r.event,
            chain: row.tasks as usize,
            ..r
        });
        self.rows[self.cursor].produced = k.group.head;
        self.check_event(k, key)?;
        self.rows[self.cursor].action = d::REUSED as u8;
        Ok(())
    }

    fn check_event(&mut self, k: &Core, old: usize) -> Outcome<()> {
        let j = k.branches.journal.as_deref().unwrap();
        let new = j.last_key().ok_or(d::DIVERGED)?;
        let (a, b) = (&j.images[old], &j.images[new]);
        let (x, y) = (&j.entries[old].delta, &j.entries[new].delta);
        if b.lost {
            return Err(d::SPACE);
        }
        if a.event != b.event
            || a.actor != b.actor
            || (a.object != b.object && a.event != event::EXIT)
            || x.tasks != y.tasks
            || x.locks != y.locks
            || x.contacts != y.contacts
            || x.ranks != y.ranks
            || x.queue_full != y.queue_full
            || x.disk_read != y.disk_read
            || x.disk_write != y.disk_write
            || x.observed != y.observed
        {
            return Err(d::DIVERGED);
        }
        // CPU-clock pages, arbitrary private writes and registers are all
        // observable. A rerun taints that task until the end of this pass.
        // An unchanged passive peer is still eligible, including RPC replies.
        for saved in j.data.contexts(a) {
            let current = &k.group.tasks[saved.tid];
            if !unchanged(current, &saved.task.into_task(current.pages)) {
                self.dirty |= bit(saved.tid);
            }
        }
        Ok(())
    }

    pub(super) fn prepare_redo(&mut self, j: &Journal) -> Outcome<()> {
        let start = self.cursor;
        self.end = start;
        self.expected = Footprint::EMPTY;
        self.actual = Footprint::EMPTY;
        // Preemption is not a user event. Absorb adjacent preemptions
        // until the same task reaches its saved syscall. Never guess a
        // new instruction boundary across another actor's work.
        loop {
            let row = self.rows[self.end];
            self.expected.observe(j, &j.images[row.key as usize]);
            if !row.timer() {
                break;
            }
            self.end += 1;
            if self.end >= self.len
                || self.rows[self.end].actor != row.actor
                || self.rows[self.end].next == 0
            {
                return Err(d::DIVERGED);
            }
        }
        let last = self.rows[self.end];
        if let Some(change) = self.changes[..self.replans]
            .iter()
            .rev()
            .find(|c| c.start <= self.end && c.end >= start)
        {
            if change.start != start || change.end != self.end {
                return Err(d::DIVERGED);
            }
            self.expected.reads = change.reads;
        }
        self.remaining = if last.event as usize == event::YIELD {
            last.dispatches as usize
        } else {
            1
        };
        Ok(())
    }

    pub(super) fn after_dispatch(&mut self, k: &Core) -> Outcome<bool> {
        let r = k.run.outcome;
        self.steps += r.e;
        let row = &mut self.rows[self.cursor];
        row.steps += r.e as u32;
        row.produced = k.group.head;
        if r.a == stop::FAULT {
            return Err(d::FAULT);
        }
        if r.a == stop::BUDGET || r.c == event::LIMIT {
            return Err(d::TIME);
        }
        if r.e != 1 || r.b != row.actor as usize {
            return Err(d::DIVERGED);
        }
        self.dirty |= bit(r.b);
        let j = k.branches.journal.as_deref().unwrap();
        let last = j.last_key().ok_or(d::DIVERGED)?;
        let actual = &j.images[last];
        if actual.lost {
            return Err(d::SPACE);
        }
        self.actual.observe(j, actual);
        if r.c == event::TIMER {
            return Ok(false);
        }
        let key = self.rows[self.end].key as usize;
        self.check_event(k, key)?;
        self.remaining -= 1;
        if self.remaining == 0 {
            if self.expected.writes != self.actual.writes {
                return Err(d::DIVERGED);
            }
            if self.goal.mode() != d::ALL && self.expected.reads != self.actual.reads {
                if self.replans == d::MAX_REPLANS {
                    return Err(d::DIVERGED);
                }
                self.changes[self.replans] = Revision {
                    start: self.cursor,
                    end: self.end,
                    before: self.tasks,
                    after: 0,
                    steps: self.steps,
                    removed: difference(&self.expected.reads, &self.actual.reads),
                    added: difference(&self.actual.reads, &self.expected.reads),
                    reads: self.actual.reads,
                };
                self.replans += 1;
                return Ok(true);
            }
            if self.goal.mode() == d::VALUE
                && self.rows[self.end].next == super::ROOT
                && !self.matches(j, last)
            {
                return Err(d::MISSED);
            }
            self.rows[self.cursor].action = d::REDONE as u8;
            self.redone += 1;
            for i in self.cursor + 1..=self.end {
                self.rows[i].action = d::COVERED as u8;
                self.rows[i].produced = k.group.head;
            }
            self.cursor = self.end + 1;
        }
        Ok(false)
    }
}
