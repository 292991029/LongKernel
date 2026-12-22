//! A snapshot holds a reference to each allocated private and shared frame.
//! Rollback coupling includes synchronization and resource dependencies.
mod relations;
use crate::{
    group::{bit, vc_join, Clock, Group, Output, DIRTY_WORDS, LOCKS, OUT, SHARED_WORDS},
    history::History,
    memory::{Pool, Vm, PAGE},
    trace::Record,
    Core, N,
};
use lk::{err, event, Reply};
use relations::Relations;

pub const MARKS: usize = 8;

#[derive(Clone, Copy)]
struct Mark {
    id: usize,
    group: Group,
    history: History,
    local: bool,
    relations: Relations,
}
impl Mark {
    const EMPTY: Self = Self {
        id: 0,
        group: Group::EMPTY,
        history: History::EMPTY,
        local: false,
        relations: Relations::EMPTY,
    };
    fn arm(&mut self) {
        self.local = true;
        self.relations = Relations::EMPTY;
        self.relations.observe_snapshot(&self.group);
    }
}
// Worker harts have no archive. Their slice is empty, so an access in
// a trial never scans the controller's marks or updates their relations.
struct Slots<T: 'static>(Option<&'static mut [T]>);
impl<T> core::ops::Deref for Slots<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.0.as_deref().unwrap_or_default()
    }
}
impl<T> core::ops::DerefMut for Slots<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.0.as_deref_mut().unwrap_or_default()
    }
}
pub struct Versions {
    slots: Slots<Mark>,
    undo: Slots<Relations>,
    pub next_seq: usize,
    last: usize,
    pub len: usize,
}

impl Versions {
    pub const EMPTY: Self = Self {
        slots: Slots(None),
        undo: Slots(None),
        next_seq: 0,
        last: 0,
        len: 0,
    };
    /// Hart zero calls this exactly once before releasing the worker harts.
    pub unsafe fn init_controller(&mut self) {
        static mut ARCHIVE: [Mark; MARKS] = [Mark::EMPTY; MARKS];
        static mut UNDO: [Relations; MARKS] = [Relations::EMPTY; MARKS];
        self.slots = Slots(Some(&mut *core::ptr::addr_of_mut!(ARCHIVE)));
        self.undo = Slots(Some(&mut *core::ptr::addr_of_mut!(UNDO)));
    }
    pub fn edge(&mut self, from: usize, to: usize, reasons: usize, locks: usize) {
        for mark in self.slots.iter_mut() {
            if mark.local {
                mark.relations.edge(from, to, reasons, locks, self.next_seq)
            }
        }
    }
    pub fn lock_release(&mut self, lock: usize, tid: usize, clock: &Clock) {
        for mark in self.slots.iter_mut() {
            if mark.local {
                mark.relations.lock_release(lock, tid, clock)
            }
        }
    }
    pub fn lock_acquire(&mut self, lock: usize, tid: usize) {
        for mark in self.slots.iter_mut() {
            if mark.local {
                mark.relations.lock_acquire(lock, tid, self.next_seq)
            }
        }
    }
    pub fn shared_access(&mut self, word: usize, tid: usize, write: bool) {
        for mark in self.slots.iter_mut().filter(|m| m.local) {
            mark.relations.shared(word, tid, write, self.next_seq);
        }
    }
    pub fn disk_access(&mut self, tid: usize, write: bool, sectors: u16) {
        for mark in self.slots.iter_mut().filter(|m| m.local) {
            mark.relations.disk(tid, write, sectors, self.next_seq);
        }
    }
    pub fn cause(&self, g: &Group, mark: usize, from: usize, to: usize) -> Reply {
        let idx = match self.slot(mark) {
            Ok(i) => i,
            Err(e) => return Reply::error(e),
        };
        let m = &self.slots[idx];
        if !m.local {
            return Reply::error(err::STALE);
        }
        if !m.group.valid(from) || (to != 0 && !m.group.valid(to)) {
            return Reply::error(err::NOENT);
        }
        m.relations.cause(&m.group, g, from, to)
    }
    /// A single external command owns an otherwise free mark. It has no
    /// public id and never competes with a SAVE (only the controller can
    /// call either). Its pages count against the existing eight-mark bound.
    pub fn checkpoint(
        &mut self,
        g: &Group,
        history: &History,
        pool: &mut Pool,
    ) -> Result<usize, isize> {
        let idx = self.slots.iter().position(|m| m.id == 0).ok_or(err::FULL)?;
        // Speculative dispatches update any older local marks too. Keep
        // their exact input graphs so a losing path leaves no dependency.
        for (i, m) in self.slots.iter().enumerate() {
            if m.local {
                self.undo[i] = m.relations;
            }
        }
        let entry = &mut self.slots[idx];
        entry.group = *g;
        entry.group.retain(pool);
        entry.history = history.fork(pool);
        Ok(idx)
    }
    pub fn has_local(&self) -> bool {
        self.slots.iter().any(|m| m.local)
    }
    pub fn rewind(&mut self, idx: usize, g: &mut Group, history: &mut History, pool: &mut Pool) {
        let entry = &self.slots[idx];
        g.clear(pool);
        *g = entry.group;
        g.retain(pool);
        history.restore(pool, &entry.history);
        for (i, m) in self.slots.iter_mut().enumerate() {
            if m.local {
                m.relations = self.undo[i];
            }
        }
    }
    // The winning group keeps ownership of its pages, history and local
    // dependency graphs in the checkpoint until the diagnostic run ends.
    // Swapping a second time discards *all* effects of the diagnostic.
    pub fn swap_trial(&mut self, idx: usize, g: &mut Group, history: &mut History) {
        let entry = &mut self.slots[idx];
        core::mem::swap(g, &mut entry.group);
        core::mem::swap(history, &mut entry.history);
        for (i, m) in self.slots.iter_mut().enumerate() {
            if m.local {
                core::mem::swap(&mut m.relations, &mut self.undo[i]);
            }
        }
    }
    pub fn release_checkpoint(&mut self, idx: usize, pool: &mut Pool) {
        let entry = &mut self.slots[idx];
        entry.group.clear(pool);
        entry.history.clear(pool);
    }
    pub fn save(&mut self, g: &Group, history: &History, vm: &mut Vm) -> Reply {
        let Some(m) = self.slots.iter_mut().find(|m| m.id == 0) else {
            return Reply::error(err::FULL);
        };
        m.history = history.fork(&mut vm.pool);
        self.last += 1;
        self.len += 1;
        m.id = self.last;
        m.group = *g;
        m.group.retain(&mut vm.pool);
        m.arm();
        Reply::data(m.id, g.head, g.mask(), g.elapsed, vm.pool.used, self.len)
    }
    pub(crate) fn slot(&self, id: usize) -> Result<usize, isize> {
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
                m.history.clear(pool);
                m.local = false;
                m.id = 0;
                self.len -= 1;
                Reply::one(self.len)
            }
        }
    }
    pub fn clear(&mut self, pool: &mut Pool) {
        for m in self.slots.iter_mut() {
            if m.id != 0 {
                m.group.clear(pool);
                m.history.clear(pool);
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
        for m in self.slots.iter_mut() {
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
    fn publish(&mut self, g: &mut Group) -> (usize, usize) {
        let mut published = 0;
        self.read = 0;
        self.len = 0;
        self.epoch += 1;
        for id in 1..=g.count {
            let t = &mut g.tasks[id];
            if t.nout != 0 {
                published |= bit(id);
            }
            for &item in &t.pending[..t.nout] {
                self.items[self.len] = Posted { from: id, item };
                self.len += 1;
            }
            t.nout = 0;
        }
        self.items[..self.len].sort_unstable_by_key(|p| p.item.serial);
        (self.len, published)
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
        // Do all fallible work before advancing the batch number, draining
        // reversible output or invalidating marks. No other hart owns Mail.
        if self.mail.read != self.mail.len {
            return Reply::error(err::BUSY);
        }
        let written = match self.group.disk.commit_to_hardware(&mut self.vm.pool) {
            Ok(w) => w,
            Err(e) => return Reply::error(e),
        };
        let (n, published) = self.mail.publish(&mut self.group);
        self.branches.committed(&mut self.vm.pool, published);
        self.versions.clear(&mut self.vm.pool);
        Reply::data(n, self.mail.epoch, self.group.head, written, 0, 0)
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
        let saved = &m.history;
        let g = &mut self.group;
        if mask == 0 {
            g.clear(&mut self.vm.pool);
            *g = m.group;
            self.history.restore(&mut self.vm.pool, saved);
            g.retain(&mut self.vm.pool);
            m.arm();
            self.branches.mark_restored(idx);
        } else {
            self.branches.fence_main();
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
            g.lr_owner = 0;
            // A zero store still allocates its page and changes DIGEST.
            // Restore the frame itself only if every writer since the mark
            // is being rewound. This also avoids COW just to undo a page.
            const WORDS: usize = PAGE / 8;
            for (page, current) in g.shared.frames.iter_mut().enumerate() {
                let before = m.group.shared.frames[page];
                if *current == before {
                    continue;
                }
                let writers = &m.relations.sh_word_writers[page * WORDS..(page + 1) * WORDS];
                if writers.iter().any(|&ids| ids as usize & !set != 0) {
                    continue;
                }
                if *current != 0 {
                    self.vm.pool.release(*current);
                }
                if before != 0 {
                    self.vm.pool.retain(before);
                }
                *current = before;
            }
            for (chunk_idx, &bits) in m.relations.sh_word_touched.iter().enumerate() {
                let mut b = bits;
                while b != 0 {
                    let off = b.trailing_zeros() as usize;
                    let w = chunk_idx * 64 + off;
                    let rollback_write = m.relations.sh_word_writers[w] as usize & set != 0;
                    let page = w / WORDS;
                    let old_pa = m.group.shared.frames[page];
                    if rollback_write && g.shared.frames[page] != old_pa {
                        let byte_off = (w % WORDS) * 8;
                        let old_val = if old_pa == 0 {
                            0u64
                        } else {
                            unsafe { core::ptr::read((old_pa + byte_off) as *const u64) }
                        };
                        let pa = self.vm.ensure_shared_writable(&mut g.shared, page);
                        unsafe { core::ptr::write((pa + byte_off) as *mut u64, old_val) };
                    }
                    self.history.restore_word(
                        &mut self.vm.pool,
                        saved,
                        w,
                        set,
                        if rollback_write { u8::MAX } else { 0 },
                    );
                    b &= b - 1;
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
            if (m.relations.disk_writers as usize & set) != 0 {
                g.disk.clear(&mut self.vm.pool);
                g.disk = m.group.disk;
                g.disk.retain(&mut self.vm.pool);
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
