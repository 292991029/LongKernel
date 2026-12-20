//! A snapshot holds a reference to each allocated private and shared frame.
//! Dependencies are directed happens-before edges: waiters and RPC peers
//! follow causal order, and acquiring a lock depends on prior releasers.
use crate::{
    group::{bit, vc_join, Clock, Group, Output, LOCKS, OUT},
    memory::{Pool, Vm},
    trace::Record,
    Core, N,
};
use lk::{err, event, state, Reply, SHARED_PAGES};

pub const MARKS: usize = 8;

#[derive(Clone, Copy)]
struct Relations {
    out: [usize; N + 1],
    releasers: [usize; LOCKS],
    // Only the latest release by each task can survive a task-level restore.
    releases: [[Clock; N + 1]; LOCKS],
    sh_writers: [usize; SHARED_PAGES],
}
impl Relations {
    const EMPTY: Self = Self {
        out: [0; N + 1],
        releasers: [0; LOCKS],
        releases: [[[0; N + 1]; N + 1]; LOCKS],
        sh_writers: [0; SHARED_PAGES],
    };
    fn edge(&mut self, from: usize, to: usize) {
        if from != 0 && to != 0 && from != to {
            self.out[from] |= bit(to);
        }
    }
    fn lock_release(&mut self, lock: usize, tid: usize, clock: &Clock) {
        self.releasers[lock] |= bit(tid);
        self.releases[lock][tid] = *clock;
    }
    fn lock_acquire(&mut self, lock: usize, tid: usize) {
        let mut prior = self.releasers[lock] & !bit(tid);
        while prior != 0 {
            let src = prior.trailing_zeros() as usize + 1;
            self.out[src] |= bit(tid);
            prior &= prior - 1;
        }
    }
    fn shared_read(&mut self, page: usize, tid: usize) {
        let mut prior = self.sh_writers[page] & !bit(tid);
        while prior != 0 {
            let src = prior.trailing_zeros() as usize + 1;
            self.out[src] |= bit(tid);
            prior &= prior - 1;
        }
    }
    fn shared_write(&mut self, page: usize, tid: usize) {
        self.shared_read(page, tid);
        self.sh_writers[page] |= bit(tid);
    }
    fn observe_snapshot(&mut self, m: &Group) {
        for id in 1..=m.count {
            self.edge(id, m.waiting_for(id));
        }
    }
    fn closure(&self, m: &Group, g: &Group, mut set: usize) -> usize {
        loop {
            let prev = set;
            // A mark has one preimage per page, not per store. Rewinding
            // any writer also rewinds all co-writers and their successors.
            for &writers in &self.sh_writers {
                if writers & set != 0 {
                    set |= writers;
                }
            }
            for (id, &edges) in self.out.iter().enumerate().skip(1) {
                if set & bit(id) != 0 {
                    set |= edges;
                }
            }
            for j in 1..=g.count {
                if set & bit(j) != 0 {
                    continue;
                }
                let t = &g.tasks[j];
                let coupled = match t.state {
                    state::REPLY => set & bit(t.object) != 0,
                    state::SEND => {
                        set & bit(t.object) != 0 && m.tasks[t.object].state == state::RECV
                    }
                    state::BLOCKED => {
                        let owner = g.owners[t.object];
                        owner != 0 && (set & bit(owner) != 0)
                    }
                    _ => false,
                };
                if coupled {
                    set |= bit(j);
                }
            }
            if prev == set {
                return set;
            }
        }
    }
    fn scrub(&mut self, set: usize, m: &Group) {
        for (id, slot) in self.out.iter_mut().enumerate().take(N + 1).skip(1) {
            if set & bit(id) != 0 {
                *slot = 0;
            } else {
                *slot &= !set;
            }
        }
        for r in &mut self.releasers {
            *r &= !set;
        }
        for w in &mut self.sh_writers {
            *w &= !set;
        }
        self.observe_snapshot(m);
    }
}

#[derive(Clone, Copy)]
struct Mark {
    id: usize,
    group: Group,
    local: bool,
    relations: Relations,
}
impl Mark {
    const EMPTY: Self = Self {
        id: 0,
        group: Group::EMPTY,
        local: false,
        relations: Relations::EMPTY,
    };
    fn arm(&mut self) {
        self.local = true;
        self.relations = Relations::EMPTY;
        self.relations.observe_snapshot(&self.group);
    }
}
pub struct Versions {
    slots: [Mark; MARKS],
    last: usize,
    pub len: usize,
}

impl Versions {
    pub const EMPTY: Self = Self {
        slots: [Mark::EMPTY; MARKS],
        last: 0,
        len: 0,
    };
    pub fn edge(&mut self, from: usize, to: usize) {
        for mark in &mut self.slots {
            if mark.local {
                mark.relations.edge(from, to)
            }
        }
    }
    pub fn lock_release(&mut self, lock: usize, tid: usize, clock: &Clock) {
        for mark in &mut self.slots {
            if mark.local {
                mark.relations.lock_release(lock, tid, clock)
            }
        }
    }
    pub fn lock_acquire(&mut self, lock: usize, tid: usize) {
        for mark in &mut self.slots {
            if mark.local {
                mark.relations.lock_acquire(lock, tid)
            }
        }
    }
    pub fn shared_read(&mut self, page: usize, tid: usize) {
        for mark in &mut self.slots {
            if mark.local {
                mark.relations.shared_read(page, tid)
            }
        }
    }
    pub fn shared_write(&mut self, page: usize, tid: usize) {
        for mark in &mut self.slots {
            if mark.local {
                mark.relations.shared_write(page, tid)
            }
        }
    }
    pub fn save(&mut self, g: &Group, vm: &mut Vm) -> Reply {
        let Some(m) = self.slots.iter_mut().find(|m| m.id == 0) else {
            return Reply::error(err::FULL);
        };
        self.last += 1;
        self.len += 1;
        m.id = self.last;
        m.group = *g;
        m.group.retain(&mut vm.pool);
        m.arm();
        Reply::data(m.id, g.head, g.mask(), g.elapsed, vm.pool.used, self.len)
    }
    fn slot(&self, id: usize) -> Result<usize, isize> {
        if id == 0 || id > self.last {
            return Err(err::NOENT);
        }
        self.slots.iter().position(|m| m.id == id).ok_or(err::STALE)
    }
    pub fn discard(&mut self, id: usize, pool: &mut Pool) -> Reply {
        match self.slot(id) {
            Err(e) => Reply::error(e),
            Ok(i) => {
                let m = &mut self.slots[i];
                m.group.clear(pool);
                m.local = false;
                m.id = 0;
                self.len -= 1;
                Reply::one(self.len)
            }
        }
    }
    pub fn clear(&mut self, pool: &mut Pool) {
        for m in &mut self.slots {
            if m.id != 0 {
                m.group.clear(pool);
                m.local = false;
                m.id = 0;
            }
        }
        self.len = 0;
    }
    fn plan(&self, g: &Group, id: usize, mask: usize) -> Result<(usize, usize), isize> {
        let idx = self.slot(id)?;
        let m = &self.slots[idx];
        if mask == 0 {
            return Ok((idx, m.group.mask()));
        }
        if !m.local {
            return Err(err::STALE);
        }
        if mask & !m.group.mask() != 0 {
            return Err(err::ARG);
        }
        Ok((idx, m.relations.closure(&m.group, g, mask)))
    }
    pub fn affected(&self, g: &Group, id: usize, mask: usize) -> Reply {
        match self.plan(g, id, mask) {
            Ok((_, closure)) => Reply::one(closure),
            Err(e) => Reply::error(e),
        }
    }
    pub fn invalidate_local(&mut self) {
        for m in &mut self.slots {
            m.local = false
        }
    }
}

// Output is a set of reversible per-task records. Only COMMIT releases
// them. An old program state may never publish the same record twice.
#[derive(Copy, Clone)]
struct Posted {
    from: usize,
    item: Output,
}
pub struct Mail {
    items: [Posted; N * OUT],
    read: usize,
    len: usize,
    epoch: usize,
}
impl Mail {
    pub const EMPTY: Self = Self {
        items: [Posted {
            from: 0,
            item: Output::EMPTY,
        }; N * OUT],
        read: 0,
        len: 0,
        epoch: 0,
    };
    fn publish(&mut self, g: &mut Group) -> Result<usize, isize> {
        if self.read != self.len {
            return Err(err::BUSY);
        }
        self.read = 0;
        self.len = 0;
        self.epoch += 1;
        for id in 1..=g.count {
            let t = &mut g.tasks[id];
            for &item in &t.pending[..t.nout] {
                self.items[self.len] = Posted { from: id, item };
                self.len += 1;
            }
            t.nout = 0;
        }
        self.items[..self.len].sort_unstable_by_key(|p| p.item.serial);
        Ok(self.len)
    }
    pub fn take(&mut self) -> Reply {
        if self.read == self.len {
            return Reply::error(err::NOENT);
        }
        let p = self.items[self.read];
        self.read += 1;
        Reply::data(
            p.from,
            p.item.value,
            p.item.tag,
            self.epoch,
            self.len - self.read,
            p.item.serial,
        )
    }
}

impl Core {
    pub fn commit(&mut self) -> Reply {
        match self.mail.publish(&mut self.group) {
            Err(e) => Reply::error(e),
            Ok(n) => {
                self.versions.clear(&mut self.vm.pool);
                Reply::data(n, self.mail.epoch, self.group.head, 0, 0, 0)
            }
        }
    }

    pub fn restore(&mut self, id: usize, mask: usize) -> Reply {
        let (idx, set) = match self.versions.plan(&self.group, id, mask) {
            Ok(p) => p,
            Err(e) => return Reply::error(e),
        };
        // Other branches remain restorable in full. Their intervening
        // dependencies would no longer describe the current path.
        self.versions.invalidate_local();
        let m = &mut self.versions.slots[idx];
        let g = &mut self.group;
        if mask == 0 {
            g.clear(&mut self.vm.pool);
            *g = m.group;
            g.retain(&mut self.vm.pool);
            m.arm();
        } else {
            // Keep the global domain clock and round-robin position. Only
            // causally affected tasks and their lock ownership roll back.
            for tid in 1..=g.count {
                if set & bit(tid) != 0 {
                    let t = &mut g.tasks[tid];
                    t.pages.release(&mut self.vm.pool);
                    *t = m.group.tasks[tid];
                    t.pages.retain(&mut self.vm.pool);
                    g.vc[tid] = m.group.vc[tid];
                }
            }
            for s in 0..SHARED_PAGES {
                if (m.relations.sh_writers[s] & set) != 0 {
                    if g.shared.frames[s] != 0 {
                        self.vm.pool.release(g.shared.frames[s]);
                    }
                    g.shared.frames[s] = m.group.shared.frames[s];
                    if g.shared.frames[s] != 0 {
                        self.vm.pool.retain(g.shared.frames[s]);
                    }
                }
                for tid in 1..=g.count {
                    if set & bit(tid) != 0 {
                        g.sh_write_epoch[s][tid] = m.group.sh_write_epoch[s][tid];
                        g.sh_read_epoch[s][tid] = m.group.sh_read_epoch[s][tid];
                    }
                }
            }
            for k in 0..LOCKS {
                let snap_owner = m.group.owners[k];
                let cur_owner = g.owners[k];
                if snap_owner != 0 && (set & bit(snap_owner) != 0) {
                    g.owners[k] = snap_owner;
                } else if cur_owner != 0 && (set & bit(cur_owner) != 0) {
                    g.owners[k] = 0;
                }
                // A lock may be free both at the mark and now. Rebuild its
                // clock from the mark and precisely the releases that survive.
                let released = m.relations.releasers[k];
                if released & set != 0 {
                    g.lock_vc[k] = m.group.lock_vc[k];
                    let mut kept = released & !set;
                    while kept != 0 {
                        let tid = kept.trailing_zeros() as usize + 1;
                        vc_join(&mut g.lock_vc[k], &m.relations.releases[k][tid]);
                        kept &= kept - 1;
                    }
                }
            }
            m.relations.scrub(set, &m.group);
            m.local = true;
            let r = Record {
                parent: g.head,
                event: event::ROLLBACK,
                object: id,
                peer: m.group.head,
                chain: set,
                after: g.ready(),
                start: g.elapsed,
                end: g.elapsed,
                ..Record::EMPTY
            };
            g.head = self.trace.add(r);
        }
        Reply::data(set, g.head, g.elapsed, g.ready(), m.group.head, 0)
    }
}
