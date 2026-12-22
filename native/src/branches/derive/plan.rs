//! Walk consumers back to the last producer of each needed version.
//! This is a backward slice, not a prefix and not the forward cut's
//! single conflict witness. All incoming dependencies contribute.
use super::{d, event, m, state, Core, Engine, Journal, Outcome, Row, BYTES, MAIN, ROOT, SHARED};
use crate::{
    branches::journal::Delta,
    disk::DISK_BLOCKS,
    group::{bit, LOCKS},
    N,
};

pub(super) struct Needs {
    tasks: [u16; N],
    peers: [u16; N],
    ranks: [u16; N],
    locks: [u16; LOCKS],
    sectors: [u16; DISK_BLOCKS],
    pub(super) memory: [u16; BYTES],
    queue: u16,
    whole_queue: bool,
    clock: u16,
}

fn bits(mut mask: usize) -> impl Iterator<Item = usize> {
    core::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let n = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(n)
    })
}

fn stores(change: &Delta) -> impl Iterator<Item = usize> + '_ {
    change
        .words()
        .flat_map(|w| bits(change.bytes[w].write as usize).map(move |i| w * 8 + i))
}

impl Needs {
    pub(super) const EMPTY: Self = Self {
        tasks: [0; N],
        peers: [0; N],
        ranks: [0; N],
        locks: [0; LOCKS],
        sectors: [0; DISK_BLOCKS],
        memory: [0; BYTES],
        queue: 0,
        whole_queue: false,
        clock: 0,
    };
    fn inspect(&self, r: &mut Row, change: &Delta) {
        for t in bits(change.tasks) {
            r.select(self.tasks[t], m::FLOW_TASK, t + 1);
            r.select(self.peers[t], m::FLOW_IPC, t + 1);
        }
        for t in bits(change.contacts | change.tasks) {
            r.select(self.ranks[t], m::FLOW_RANK, t + 1);
        }
        for lock in bits(change.locks) {
            r.select(self.locks[lock], m::FLOW_LOCK, lock);
        }
        for lba in bits(change.disk_write as usize) {
            r.select(self.sectors[lba], m::FLOW_DISK, lba);
        }
        if change.queue_seq != 0 {
            r.select(self.queue, m::FLOW_QUEUE, 0);
        }
        for byte in stores(change) {
            r.select(self.memory[byte], m::FLOW_MEMORY, SHARED + byte);
        }
        r.select(self.clock, m::FLOW_CLOCK, 0);
    }
    // Already shared effects satisfy demand too. In particular a shared
    // blind overwrite hides an older, unshared producer completely.
    fn satisfy(&mut self, change: &Delta) {
        for t in bits(change.tasks) {
            self.tasks[t] = 0;
            self.peers[t] = 0;
        }
        for lock in bits(change.locks) {
            self.locks[lock] = 0;
        }
        for byte in stores(change) {
            self.memory[byte] = 0;
        }
        for lba in bits(change.disk_write as usize) {
            self.sectors[lba] = 0;
        }
        if change.queue_seq != 0 {
            self.queue = 0;
        }
    }
    fn inputs(
        &mut self,
        j: &Journal,
        key: usize,
        child: u16,
        revision: Option<&super::replay::Revision>,
    ) {
        let im = &j.images[key];
        let change = &j.entries[key].delta;
        for t in bits(change.tasks) {
            if t + 1 == im.actor {
                self.tasks[t] = child;
            } else {
                self.peers[t] = child;
            }
        }
        for t in bits(change.contacts & !bit(im.actor)) {
            self.peers[t] = child;
        }
        for t in bits(change.ranks) {
            self.ranks[t] = child;
        }
        for lock in bits(change.locks) {
            self.locks[lock] = child;
        }
        for lba in bits(change.disk_read as usize) {
            self.sectors[lba] = child;
        }
        if change.queue_seq != 0 && (change.inherited_queue || self.whole_queue)
            || change.queue_full
        {
            self.queue = child;
        }
        if change.observed {
            self.clock = child;
        }
        if let Some(c) = revision {
            if c.start + 1 == child as usize {
                for (w, &mask) in c.reads.iter().enumerate() {
                    for i in bits(mask as usize) {
                        self.memory[w * 8 + i] = child;
                    }
                }
            }
            return;
        }
        // Only reads that precede the first store to the same byte in
        // this dispatch consume another dispatch's version. RMW reads first.
        let mut local = [0u8; BYTES / 8];
        for op in j.data.accesses(im) {
            let a = op.access();
            for addr in a.offset..a.offset + a.width {
                let word = &mut local[addr / 8];
                let mask = 1 << (addr % 8);
                if a.read && *word & mask == 0 {
                    self.memory[addr] = child;
                }
                if a.write {
                    *word |= mask;
                }
            }
        }
    }
}

impl Engine {
    // EMIT uses the task-local one-based position, independent of serial
    // renumbering. VALUE pins the actual payload, not just a delivery slot.
    pub(super) fn matches(&self, j: &Journal, key: usize) -> bool {
        let g = self.goal;
        let im = &j.images[key];
        match g.mode() {
            d::TASK => im.actor == g.key && im.event == event::EXIT,
            d::REPLY => {
                im.event == event::REPLY
                    && im.object == g.key
                    && (g.detail == 0 || im.actor == g.detail)
            }
            d::EMIT => {
                im.event == event::EMIT
                    && im.actor == g.key
                    && (g.detail == 0
                        || j.data.contexts(im).any(|s| {
                            s.tid == im.actor
                                && s.task.into_task(crate::memory::Pages::EMPTY).nout == g.detail
                        }))
            }
            d::VALUE => {
                im.event == event::EMIT
                    && im.args[0] == g.key
                    && (g.detail == lk::ANY || im.args[1] == g.detail)
            }
            _ => false,
        }
    }
    pub(super) fn plan(&mut self, k: &Core) -> Outcome<()> {
        let tip = self.source.tip;
        let main = &k.group;
        if main.count != self.source.count {
            return Err(d::LINEAGE);
        }
        if self.source.limited
            || main.deadlocked()
            || main.tasks[1..=main.count]
                .iter()
                .any(|t| t.state == state::FAULT)
        {
            return Err(d::STATE);
        }
        let j = k.branches.journal.as_deref().unwrap();
        if j.summarized(tip) {
            return Err(d::HISTORY);
        }
        let mut changed = 0;
        for entry in &j.entries[..j.len] {
            let side = entry.seen & (MAIN | tip);
            if side == MAIN {
                changed |= entry.delta.tasks;
            }
            if (side == MAIN || side == tip) && entry.delta.gap {
                return Err(d::LINEAGE);
            }
        }
        let order = j.order(tip, 0);
        self.backward(j, &order, changed, false)?;
        // A closed independent batch can usually disappear. When a
        // retained task prefix left a request in the queue, or MAIN has
        // an inherited batch, keep the intervening barriers as well.
        let mut pending = main.disk.pending_len as usize;
        for row in &self.rows[..self.len] {
            if row.next == 0 {
                continue;
            }
            let key = row.key as usize;
            let im = &j.images[key];
            if (im.event == event::BLK_WRITE && pending + 1 != im.pending as usize)
                || (im.event == event::BLK_FLUSH && pending != im.object)
                || (j.entries[key].delta.queue_full && pending != crate::disk::MAX_PENDING)
            {
                return self.backward(j, &order, changed, true);
            }
            if j.entries[key].delta.queue_seq != 0 {
                pending = im.pending as usize;
            }
        }
        Ok(())
    }
    fn backward(
        &mut self,
        j: &Journal,
        order: &super::super::journal::List,
        changed: usize,
        whole_queue: bool,
    ) -> Outcome<()> {
        self.len = 0;
        self.selected = 0;
        self.tasks = 0;
        for key in order.items() {
            if j.entries[key].seen & MAIN != 0 {
                continue;
            }
            let im = &j.images[key];
            self.rows[self.len] = Row {
                key: key as u16,
                actor: im.actor as u8,
                event: im.event as u8,
                tasks: j.entries[key].delta.tasks as u8,
                seq: im.seq,
                dispatches: im.dispatches,
                ..Row::EMPTY
            };
            self.len += 1;
        }
        let g = self.goal;
        self.needs = Needs::EMPTY;
        self.needs.whole_queue = whole_queue;
        match g.mode() {
            d::MEMORY => self.needs.memory[g.key - SHARED..g.key - SHARED + g.detail].fill(ROOT),
            d::SECTOR => self.needs.sectors[g.key] = ROOT,
            d::ALL => {}
            _ => {
                for i in (0..self.len).rev() {
                    let key = self.rows[i].key as usize;
                    if self.matches(j, key) {
                        self.rows[i].select(ROOT, d::GOAL, g.key);
                        break;
                    }
                    if g.mode() == d::EMIT
                        && j.images[key].lost
                        && j.images[key].event == event::EMIT
                        && j.images[key].actor == g.key
                    {
                        return Err(d::HISTORY);
                    }
                }
            }
        }
        let mut left = self.len;
        let mut rejection = None;
        for key in order.items().rev() {
            let entry = &j.entries[key];
            let change = &entry.delta;
            if entry.seen & MAIN != 0 {
                self.needs.satisfy(change);
                continue;
            }
            left -= 1;
            let (past, current) = self.rows.split_at_mut(left);
            let r = &mut current[0];
            if r.actor == 0 {
                continue;
            }
            if g.mode() == d::ALL {
                r.select(ROOT, d::GOAL, 0);
            }
            self.needs.inspect(r, change);
            // If a producer stopped at a transparent preemption and
            // immediately continued, keep the enclosing action together.
            if r.next == 0 && !r.timer() && !r.is_start() {
                for p in past.iter().rev() {
                    if !p.timer() || p.actor != r.actor || !j.images[p.key as usize].continued {
                        break;
                    }
                    self.needs.inspect(r, &j.entries[p.key as usize].delta);
                    if r.next != 0 {
                        r.via = m::FLOW_ADVANCE as u8;
                        r.resource = r.actor as usize;
                        break;
                    }
                }
            }
            if r.next == 0 {
                continue;
            }
            self.selected += 1;
            self.tasks |= change.tasks;
            let later = change.later(MAIN);
            let why = if j.images[key].lost {
                d::HISTORY
            } else if matches!(
                r.event as usize,
                event::FAULT | event::QUOTA | event::CANCELLED
            ) {
                d::STATE
            } else if changed & change.tasks != 0
                || later.overwritten() != 0
                || later.replaced != 0
                || later.address() != 0
                || later.sectors != 0
            {
                // Re-inserting an old dispatch after its own successor is
                // not the same operation as rebasing onto an independent edit.
                d::COLLISION
            } else {
                0
            };
            if why != 0 {
                rejection = Some((left, why));
                r.reason = why as u8;
            }
            self.needs.satisfy(change);
            let revision = self.changes[..self.replans]
                .iter()
                .rev()
                .find(|c| c.start <= left && left <= c.end);
            self.needs.inputs(j, key, left as u16 + 1, revision);
        }
        if let Some((i, why)) = rejection {
            self.cursor = i;
            return Err(why);
        }
        Ok(())
    }
}
