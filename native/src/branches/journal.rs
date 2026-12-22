//! Access summaries belong to sets of observers, not trace slots. A bit in
//! Entry.seen means that a live branch, the main line or a full mark already
//! incorporates these effects. Fork copies a bit, merge takes their union.
//! Pressure coalesces older indistinguishable sets. This retains common
//! prefixes even after all of their owners and trace records disappear.
use super::{
    images::{Image, Store},
    Table,
};
use crate::{group::Group, memory::Pool};
use crate::{
    group::{bit, DIRTY_WORDS, LOCKS, SHARED_WORDS},
    history::Access,
    trace::Record,
    versions::MARKS,
};
use lk::{branch::CAPACITY, event, history as h, op};

pub(super) const MAIN: usize = 1 << CAPACITY;
pub(super) const ENTRIES: usize = 512;
const SUMMARIES: usize = 64;
const _: () = assert!(CAPACITY + 1 + MARKS < SUMMARIES && SUMMARIES < ENTRIES);
const _: () = assert!(CAPACITY + MARKS < usize::BITS as usize);
const _: () = assert!(SHARED_WORDS == DIRTY_WORDS * 64);

// A prior SERIAL join may have placed an old observation before a writer.
// Another live tip can still hold that writer alone. Re-importing the
// reader there would silently reverse the edge, even if the write is now
// common to both inputs. A partial import can likewise preserve a blind
// overwrite without its earlier writer. Do not reinsert the earlier store
// after that overwrite. Keep one byte witness per kind plus exact sectors.
pub(super) const TIPS: usize = CAPACITY + 1 + MARKS;
pub(super) const HISTORIES: usize = ((1 << h::CAPACITY) - 1) << TIPS;
const _: () = assert!(TIPS + h::CAPACITY <= usize::BITS as usize);
const _: () = assert!(h::MAX_ROWS * 2 + SUMMARIES < ENTRIES);
#[derive(Clone, Copy)]
pub(super) struct Later {
    offset_plus_one: u16,
    overwritten_plus_one: u16,
    pub sectors: u16,
    pub replaced: u16,
}
impl Later {
    const EMPTY: Self = Self {
        offset_plus_one: 0,
        overwritten_plus_one: 0,
        sectors: 0,
        replaced: 0,
    };
    pub fn address(self) -> usize {
        if self.offset_plus_one == 0 {
            0
        } else {
            lk::SHARED + self.offset_plus_one as usize - 1
        }
    }
    pub fn overwritten(self) -> usize {
        if self.overwritten_plus_one == 0 {
            0
        } else {
            lk::SHARED + self.overwritten_plus_one as usize - 1
        }
    }
    fn empty(self) -> bool {
        self.offset_plus_one | self.overwritten_plus_one | self.sectors | self.replaced == 0
    }
    fn include(&mut self, other: Self) {
        if other.overwritten_plus_one != 0
            && (self.overwritten_plus_one == 0
                || other.overwritten_plus_one < self.overwritten_plus_one)
        {
            self.overwritten_plus_one = other.overwritten_plus_one;
        }
        self.replaced |= other.replaced;
        if other.offset_plus_one != 0
            && (self.offset_plus_one == 0 || other.offset_plus_one < self.offset_plus_one)
        {
            self.offset_plus_one = other.offset_plus_one;
        }
        self.sectors |= other.sectors;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bytes {
    pub read: u8,
    pub write: u8,
}

#[derive(Clone, Copy)]
pub(crate) struct Delta {
    pub tasks: usize,
    pub contacts: usize,
    pub ranks: usize,
    pub locks: usize,
    pub disk_read: u16,
    pub disk_write: u16,
    pub queue_seq: usize,
    pub inherited_queue: bool,
    pub queue_full: bool,
    pub observed: bool,
    pub ran: bool,
    pub gap: bool,
    pub ticks: usize,
    pub outputs: usize,
    later: [Later; TIPS],
    pub touched: [u64; DIRTY_WORDS],
    pub(super) bytes: [Bytes; SHARED_WORDS],
}

impl Delta {
    pub(super) const ZERO: Self = Self {
        tasks: 0,
        contacts: 0,
        ranks: 0,
        locks: 0,
        disk_read: 0,
        disk_write: 0,
        queue_seq: 0,
        inherited_queue: false,
        queue_full: false,
        observed: false,
        ran: false,
        gap: false,
        ticks: 0,
        outputs: 0,
        later: [Later::EMPTY; TIPS],
        touched: [0; DIRTY_WORDS],
        bytes: [Bytes { read: 0, write: 0 }; SHARED_WORDS],
    };

    pub fn clear(&mut self) {
        for (block, mask) in self.touched.iter_mut().enumerate() {
            let mut bits = *mask;
            while bits != 0 {
                let w = block * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                self.bytes[w] = Bytes { read: 0, write: 0 };
            }
            *mask = 0;
        }
        self.tasks = 0;
        self.contacts = 0;
        self.ranks = 0;
        self.locks = 0;
        self.disk_read = 0;
        self.disk_write = 0;
        self.queue_seq = 0;
        self.inherited_queue = false;
        self.queue_full = false;
        self.observed = false;
        self.ran = false;
        self.gap = false;
        self.ticks = 0;
        self.outputs = 0;
        self.later.fill(Later::EMPTY);
    }

    pub(super) fn words(&self) -> impl Iterator<Item = usize> + '_ {
        self.touched.iter().enumerate().flat_map(|(block, &mask)| {
            let mut bits = mask;
            core::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let w = block * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some(w)
            })
        })
    }

    pub(super) fn before(&self, write: &Self) -> Later {
        let mut later = Later {
            sectors: self.disk_read & write.disk_write,
            replaced: self.disk_write & write.disk_write,
            ..Later::EMPTY
        };
        for index in self.words() {
            let overlap = self.bytes[index].read & write.bytes[index].write;
            if overlap != 0 && later.offset_plus_one == 0 {
                later.offset_plus_one = (index * 8 + overlap.trailing_zeros() as usize + 1) as u16;
            }
            let ww = self.bytes[index].write & write.bytes[index].write;
            if ww != 0 && later.overwritten_plus_one == 0 {
                later.overwritten_plus_one = (index * 8 + ww.trailing_zeros() as usize + 1) as u16;
            }
            if later.offset_plus_one != 0 && later.overwritten_plus_one != 0 {
                break;
            }
        }
        later
    }

    pub(super) fn later(&self, owner: usize) -> Later {
        self.later[owner.trailing_zeros() as usize]
    }

    fn project(&mut self, mut sources: usize, add: usize) {
        if add == 0 {
            return;
        }
        let mut latest = Later::EMPTY;
        while sources != 0 {
            latest.include(self.later(sources));
            sources &= sources - 1;
        }
        self.later[add.trailing_zeros() as usize] = latest;
    }

    pub(super) fn include(&mut self, d: &Self) {
        for (a, &b) in self.later.iter_mut().zip(&d.later) {
            a.include(b);
        }
        self.tasks |= d.tasks;
        self.contacts |= d.contacts;
        self.ranks |= d.ranks;
        self.locks |= d.locks;
        self.disk_read |= d.disk_read;
        self.disk_write |= d.disk_write;
        if d.queue_seq != 0 && (self.queue_seq == 0 || d.queue_seq < self.queue_seq) {
            self.queue_seq = d.queue_seq;
            self.inherited_queue = d.inherited_queue;
        }
        self.queue_full |= d.queue_full;
        self.observed |= d.observed;
        self.ran |= d.ran;
        self.gap |= d.gap;
        self.ticks = self.ticks.saturating_add(d.ticks);
        self.outputs += d.outputs;
        for w in d.words() {
            self.bytes[w].read |= d.bytes[w].read;
            self.bytes[w].write |= d.bytes[w].write;
        }
        for (a, b) in self.touched.iter_mut().zip(&d.touched) {
            *a |= *b;
        }
    }

    // Record the *access*, even when a repeated epoch needs no COW change,
    // or when a later store restores the same value.
    pub fn shared(&mut self, a: Access) {
        let end = a.offset + a.width;
        for w in a.offset / 8..=(end - 1) / 8 {
            let lo = a.offset.saturating_sub(w * 8);
            let hi = (end - w * 8).min(8);
            let mask = ((1u16 << hi) - (1u16 << lo)) as u8;
            self.touched[w / 64] |= 1 << (w % 64);
            if a.read {
                self.bytes[w].read |= mask;
            }
            if a.write {
                self.bytes[w].write |= mask;
            }
        }
    }
    pub fn queue(&mut self, seq: usize, pending: &[u8], flush: bool) {
        if self.queue_seq == 0 {
            self.queue_seq = seq;
            self.inherited_queue = !pending.is_empty();
        }
        if flush {
            for &sector in pending {
                self.disk_write |= 1 << sector;
            }
        }
    }
    pub fn call(&mut self, code: usize, obj: usize, actor: usize, count: usize) {
        match code {
            op::WHO => self.observed = true,
            op::LOCK | op::UNLOCK if obj < LOCKS => self.locks |= 1 << obj,
            op::CALL | op::REPLY if (1..=count).contains(&obj) => {
                self.contacts |= bit(actor) | bit(obj)
            }
            op::RECV => self.contacts |= bit(actor),
            _ => {}
        }
    }
    // The release decision depends on *all* competing waiters. Include
    // indirect donors: a new lock or RPC wait elsewhere can change their
    // relative order without touching the lock being handed off.
    pub fn handoff(&mut self, g: &crate::group::Group, lock: usize) {
        let mut competing = 0usize;
        for (id, t) in g.tasks.iter().enumerate().take(g.count + 1).skip(1) {
            if t.state == lk::state::BLOCKED && t.object == lock {
                competing |= bit(id);
            }
        }
        if competing.count_ones() < 2 {
            return;
        }
        loop {
            let before = competing;
            for id in 1..=g.count {
                let peer = g.waiting_for(id);
                if peer != 0 && competing & bit(peer) != 0 {
                    competing |= bit(id);
                }
            }
            if before == competing {
                break;
            }
        }
        self.ranks |= competing;
    }

    pub fn dispatch(&mut self, r: &Record) {
        self.ran = true;
        self.tasks |= bit(r.actor) | r.wake;
        match r.event {
            event::EMIT => self.outputs += 1,
            event::RECV if r.peer != 0 => self.tasks |= bit(r.peer),
            event::WAIT => self.contacts |= bit(r.peer),
            event::BLK_READ => self.disk_read |= 1 << r.object,
            event::BLK_WRITE => self.disk_write |= 1 << r.object,
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub seen: usize,
    pub delta: Delta,
}
impl Entry {
    const EMPTY: Self = Self {
        seen: 0,
        delta: Delta::ZERO,
    };
}

// Entries before 'base' have full aggregate evidence for the original
// whole-branch ABI, but no longer have dispatch post-images. Positions are
// per observer: independent merges may import the very same events in a
// different order. A bit is reassigned only after rewriting all positions.
pub(super) struct Journal {
    pub entries: [Entry; ENTRIES],
    pub images: [Image; ENTRIES],
    pub data: Store,
    pub len: usize,
    pub base: usize,
    others: usize,
    next: u64,
    target: usize,
    recording: usize,
    last: usize,
    assigned: usize,
}

pub(super) struct List {
    ids: [u16; ENTRIES],
    len: usize,
}
impl List {
    pub fn items(&self) -> impl DoubleEndedIterator<Item = usize> + ExactSizeIterator + '_ {
        self.ids[..self.len].iter().map(|&i| i as usize)
    }
}

impl Journal {
    pub(super) const EMPTY: Self = Self {
        entries: [Entry::EMPTY; ENTRIES],
        images: [Image::EMPTY; ENTRIES],
        data: Store::EMPTY,
        len: 0,
        base: 0,
        others: 0,
        next: 0,
        target: 0,
        recording: 0,
        last: 0,
        assigned: 0,
    };
    fn rank(&self, i: usize, role: usize) -> u64 {
        if role < TIPS {
            self.images[i].at[role]
        } else {
            self.images[i].frozen[role - TIPS] as u64
        }
    }
    pub fn order(&self, tip: usize, exclude: usize) -> List {
        let role = tip.trailing_zeros() as usize;
        let mut list = List {
            ids: [0; ENTRIES],
            len: 0,
        };
        for (i, e) in self.entries[..self.len].iter().enumerate().skip(self.base) {
            let seen = e.seen;
            if seen & tip != 0 && seen & exclude == 0 {
                list.ids[list.len] = i as u16;
                list.len += 1;
            }
        }
        list.ids[..list.len].sort_unstable_by_key(|&i| self.rank(i as usize, role));
        list
    }
    pub fn pin(&mut self, source: usize, slot: usize) {
        let tip = 1 << (TIPS + slot);
        debug_assert_eq!(self.others & tip, 0);
        self.others |= tip;
        for (n, i) in self.order(source, 0).items().enumerate() {
            self.entries[i].seen |= tip;
            self.images[i].frozen[slot] = n as u16;
        }
    }
    pub fn commit(&mut self, published: usize) {
        self.rewrite(0, !(MAIN | HISTORIES), 0);
        // Publishing drains these mailboxes. No surviving mark can undo it.
        // An older continuation of those tasks must not replay past it.
        if published != 0 && self.others != 0 {
            let i = self.slot(MAIN);
            self.entries[i].delta.tasks = published;
        }
    }
    pub fn append_order(&mut self, earlier: usize, tip: usize) {
        for i in self.order(tip, earlier).items() {
            self.position(i, MAIN);
        }
    }
    fn position(&mut self, i: usize, tip: usize) {
        self.next += 1;
        self.images[i].at[tip.trailing_zeros() as usize] = self.next;
    }
    pub(super) fn rewrite(&mut self, sources: usize, remove: usize, add: usize) {
        debug_assert_eq!(self.recording, 0);
        self.others = (self.others & !remove) | (add & !MAIN);
        let all = self.others | MAIN;
        for i in 0..self.len {
            let e = &mut self.entries[i];
            let before = e.seen;
            if before == 0 {
                continue;
            }
            let mut after = before & !remove;
            if before & sources != 0 {
                after |= add;
            }
            if after == 0 || (after == all && after & HISTORIES == 0) {
                e.seen = 0;
                if i >= self.base {
                    self.data.release(&mut self.images[i]);
                }
                continue;
            }
            if add != 0 && sources.is_power_of_two() && i >= self.base {
                let at = &mut self.images[i].at;
                at[add.trailing_zeros() as usize] = at[sources.trailing_zeros() as usize];
            }
            e.delta.project(sources, add);
            e.seen = after;
        }
        while self.len != 0 && self.entries[self.len - 1].seen == 0 {
            self.len -= 1;
        }
        self.base = self.base.min(self.len);
    }
    // A single long-running branch must not routinely erase the precise
    // history of a small independent one. Coalesce the largest exclusively
    // owned run first. Shared groups retain all their observer positions.
    fn compact_one(&mut self) -> bool {
        let mut sizes = [0usize; TIPS];
        for e in &self.entries[self.base..self.len] {
            if e.seen & HISTORIES == 0 && e.seen.is_power_of_two() {
                sizes[e.seen.trailing_zeros() as usize] += 1;
            }
        }
        let (role, &n) = sizes.iter().enumerate().max_by_key(|&(_, n)| n).unwrap();
        if n < 2 {
            return false;
        }
        let tip = 1 << role;
        let dest = self.entries[..self.base]
            .iter()
            .position(|e| e.seen == tip)
            .or_else(|| self.entries[..self.base].iter().position(|e| e.seen == 0))
            .unwrap_or(self.base);
        if dest >= SUMMARIES {
            return false;
        }
        let mut aggregate = if dest < self.base && self.entries[dest].seen == tip {
            self.entries[dest]
        } else {
            Entry {
                seen: tip,
                ..Entry::EMPTY
            }
        };
        let mut hole = self.base;
        for i in self.base..self.len {
            if self.entries[i].seen == tip {
                aggregate.delta.include(&self.entries[i].delta);
                self.entries[i].seen = 0;
                self.data.release(&mut self.images[i]);
                hole = i;
            }
        }
        if dest == self.base {
            self.entries.swap(dest, hole);
            self.images.swap(dest, hole);
            self.base += 1;
        }
        self.entries[dest] = aggregate;
        self.last = 0;
        while self.len > self.base && self.entries[self.len - 1].seen == 0 {
            self.len -= 1;
        }
        true
    }
    fn compact(&mut self) {
        if self.compact_one() {
            return;
        }
        // Partition complete pinned images away from the summary pass.
        // Their keys may change, but frozen ranks and attached chains move
        // with them. No caller may hold a borrowed row during compaction.
        let mut end = self.len;
        for i in (self.base..self.len).rev() {
            if self.entries[i].seen & HISTORIES != 0 {
                end -= 1;
                self.entries.swap(i, end);
                self.images.swap(i, end);
            }
        }
        let mut next = 0;
        for i in 0..end {
            if i >= self.base {
                self.data.release(&mut self.images[i]);
            }
            let seen = self.entries[i].seen;
            if seen == 0 {
                continue;
            }
            let (past, rest) = self.entries.split_at_mut(i);
            if let Some(e) = past[..next].iter_mut().find(|e| e.seen == seen) {
                e.delta.include(&rest[0].delta);
            } else {
                if next != i {
                    past[next] = rest[0];
                }
                next += 1;
            }
        }
        if next > SUMMARIES {
            // Never infer a common past from missing evidence.
            next = 0;
            let mut live = MAIN | (self.others & !HISTORIES);
            while live != 0 {
                let seen = live.isolate_lowest_one();
                live &= live - 1;
                self.entries[next] = Entry {
                    seen,
                    delta: Delta {
                        gap: true,
                        ..Delta::ZERO
                    },
                };
                next += 1;
            }
        }
        self.base = next;
        for i in end..self.len {
            self.entries.swap(next, i);
            self.images.swap(next, i);
            next += 1;
        }
        self.len = next;
        self.last = 0;
    }
    pub fn reserve_replay(&mut self, rows: usize) {
        debug_assert!(rows <= h::MAX_ROWS);
        while self.room() < rows {
            self.compact();
        }
    }
    fn slot(&mut self, tip: usize) -> usize {
        if self.len == ENTRIES && self.entries[self.base..].iter().all(|e| e.seen != 0) {
            self.compact();
        }
        let i = if self.len < ENTRIES {
            self.len += 1;
            self.len - 1
        } else {
            self.base
                + self.entries[self.base..]
                    .iter()
                    .position(|e| e.seen == 0)
                    .unwrap()
        };
        self.entries[i] = Entry {
            seen: tip,
            ..Entry::EMPTY
        };
        self.images[i] = Image::EMPTY;
        self.position(i, tip);
        i
    }
    // A derivation pins its input keys until the last real or replayed
    // dispatch. Never compact the journal under those borrowed indices.
    pub fn room(&self) -> usize {
        ENTRIES - self.len
            + self.entries[self.base..self.len]
                .iter()
                .filter(|e| e.seen == 0)
                .count()
    }
    pub fn last_key(&self) -> Option<usize> {
        self.last.checked_sub(1)
    }
    pub fn begin_reuse(&mut self, key: usize) {
        let i = self.slot(self.target);
        self.recording = i + 1;
        let [old, new] = self.images.get_disjoint_mut([key, i]).unwrap();
        self.data.share_user(old, new, &mut self.entries[i].delta);
    }
    // Preserve reader-before-writer constraints for every surviving copy
    // of the later write. Every fork and full restore also copies this
    // information. No reference to a consumed slot remains after rewrite.
    pub(super) fn remember_order(&mut self, earlier: usize, current: usize) {
        for i in 0..self.len {
            let seen = self.entries[i].seen;
            if seen & earlier == 0 || seen & current != 0 {
                continue;
            }
            for j in 0..self.len {
                let w = &self.entries[j];
                if w.seen & earlier != 0 || w.seen & current == 0 {
                    continue;
                }
                let mut holders = w.seen & !seen & !current & !HISTORIES;
                if holders == 0 {
                    continue;
                }
                let later = self.entries[i].delta.before(&w.delta);
                if later.empty() {
                    continue;
                }
                while holders != 0 {
                    let index = holders.trailing_zeros() as usize;
                    holders &= holders - 1;
                    self.entries[i].delta.later[index].include(later);
                }
            }
        }
    }

    pub fn summary_difference_into(&self, include: usize, exclude: usize, out: &mut Delta) {
        Self::difference_in_into(&self.entries[..self.base], include, exclude, out);
    }
    pub(super) fn difference_into(&self, include: usize, exclude: usize, out: &mut Delta) {
        Self::difference_in_into(&self.entries[..self.len], include, exclude, out);
    }
    fn difference_in_into(entries: &[Entry], include: usize, exclude: usize, out: &mut Delta) {
        out.clear();
        for e in entries {
            if e.seen & include != 0 && e.seen & exclude == 0 {
                out.include(&e.delta);
            }
        }
    }

    // When only part of a source is imported we cannot project the source
    // bit wholesale. Keep witnesses specifically for the accepted write.
    // A surviving reader can be on either side of this cut.
    pub fn accept(&mut self, id: usize) {
        let w = self.entries[id].seen;
        debug_assert!(w & MAIN == 0);
        for i in 0..self.len {
            let s = self.entries[i].seen;
            if i == id || s == 0 {
                continue;
            }
            let mut holders = if s & MAIN != 0 {
                w & !s & !HISTORIES
            } else {
                let mut both = w & s;
                let mut earlier = false;
                while both != 0 {
                    let k = both.trailing_zeros() as usize;
                    both &= both - 1;
                    if i < self.base || self.rank(i, k) < self.rank(id, k) {
                        earlier = true;
                        break;
                    }
                }
                if earlier {
                    MAIN
                } else {
                    0
                }
            };
            if holders == 0 {
                continue;
            }
            let later = self.entries[i].delta.before(&self.entries[id].delta);
            if later.empty() {
                continue;
            }
            while holders != 0 {
                let k = holders.trailing_zeros() as usize;
                holders &= holders - 1;
                self.entries[i].delta.later[k].include(later);
            }
        }
        self.entries[id].seen |= MAIN;
        self.position(id, MAIN);
    }
    pub fn summarized(&self, tip: usize) -> bool {
        self.entries[..self.base]
            .iter()
            .any(|e| e.seen & tip != 0 && e.seen & MAIN == 0)
    }
}

impl Table {
    pub(super) fn book(&mut self) -> &mut Journal {
        self.journal.as_deref_mut().unwrap()
    }
    pub fn record(&mut self) -> Option<&mut Delta> {
        let j = self.journal.as_deref_mut()?;
        let i = j.recording.checked_sub(1)?;
        Some(&mut j.entries[i].delta)
    }
    pub(super) fn tracking(&mut self, tip: usize) {
        let j = self.book();
        if j.others != 0 {
            j.target = tip;
            j.last = 0;
            j.assigned = 0;
        }
    }
    // A compressed YIELD or an uninterrupted timer prefix can take
    // many real dispatches to rebuild. Keep the preceding private row
    // available to combine(), but charge each run's elapsed ticks once.
    pub(super) fn continue_action(&mut self, tip: usize) {
        let j = self.book();
        debug_assert!(j.last != 0 && j.entries[j.last - 1].seen == tip);
        j.target = tip;
        j.assigned = 0;
    }
    pub fn track_main(&mut self) {
        self.tracking(MAIN);
    }
    pub fn begin_dispatch(&mut self, g: &Group, pool: &Pool, id: usize) {
        let Some(j) = self.journal.as_deref_mut() else {
            return;
        };
        if j.target == 0 {
            return;
        }
        j.recording = j.slot(j.target) + 1;
        j.data.begin(g, pool, id);
    }
    pub fn call_args(&mut self, args: [usize; 3]) {
        if let Some(j) = self.journal.as_deref_mut() {
            if let Some(i) = j.recording.checked_sub(1) {
                j.images[i].args = args;
            }
        }
    }
    pub fn record_access(&mut self, g: &Group, a: Access, input: [u8; 8]) {
        let Some(j) = self.journal.as_deref_mut() else {
            return;
        };
        let Some(i) = j.recording.checked_sub(1) else {
            return;
        };
        j.entries[i].delta.shared(a);
        j.data.shared(&mut j.images[i], g, a, input);
    }
    pub fn finish_dispatch(&mut self, g: &Group, r: &Record, seq: usize) {
        let Some(j) = self.journal.as_deref_mut() else {
            return;
        };
        let Some(i) = j.recording.checked_sub(1) else {
            return;
        };
        let d = &mut j.entries[i].delta;
        d.dispatch(r);
        d.ticks = r.end - g.elapsed;
        j.assigned += d.ticks;
        j.data.end(&mut j.images[i], g, r, d, seq);
        debug_assert!(j.images[i].dispatches > 0);
        let same_task = j.last != 0 && j.images[i].actor == j.images[j.last - 1].actor;
        if same_task && j.images[j.last - 1].event == event::TIMER {
            // This preemption was transparent to the controller and no
            // other task ran before this one resumed. A returned PICK or
            // an intervening dispatch leaves the timer as a real boundary.
            j.images[j.last - 1].continued = true;
        }
        if same_task
            && j.images[i].quiet()
            && j.images[j.last - 1].quiet()
            && j.images[i].event == j.images[j.last - 1].event
        {
            let prior = j.last - 1;
            let image = core::mem::replace(&mut j.images[i], Image::EMPTY);
            j.data.combine(&mut j.images[prior], image);
            j.entries[prior].delta.ticks += j.entries[i].delta.ticks;
            j.entries[i].seen = 0;
            if i + 1 == j.len {
                j.len -= 1;
            }
        } else {
            j.last = j.recording;
        }
        j.recording = 0;
    }
    pub fn end_tracking(&mut self, ticks: usize) {
        let Some(j) = self.journal.as_deref_mut() else {
            return;
        };
        if j.target == 0 {
            return;
        }
        // No guest instruction ran if the timer budget was already gone
        // when dispatch tried to switch. Attribute trailing kernel time once.
        if j.recording != 0 {
            let i = j.recording - 1;
            j.entries[i].seen = 0;
            j.data.release(&mut j.images[i]);
            j.recording = 0;
        }
        let left = ticks.saturating_sub(j.assigned);
        if left != 0 {
            let i = if j.last != 0 {
                j.last - 1
            } else {
                j.slot(j.target)
            };
            j.entries[i].delta.ticks += left;
        }
        j.target = 0;
        // The incremental runner checks this completed row before the
        // next tracking() resets the cursor. No dispatch is live here.
    }
    pub(super) fn mark_task(&mut self, tip: usize, tid: usize) {
        let j = self.book();
        if j.others != 0 {
            let i = j.slot(tip);
            j.entries[i].delta.tasks = bit(tid);
            j.images[i].actor = tid;
        }
    }
    pub fn main_started(&mut self, tid: usize) {
        self.mark_task(MAIN, tid);
    }
    pub fn fence_main(&mut self) {
        let j = self.book();
        if j.others != 0 {
            let i = j.slot(MAIN);
            j.entries[i].delta.gap = true;
        }
    }
    pub fn mark_saved(&mut self, i: usize) {
        self.book().rewrite(MAIN, 0, MAIN << (1 + i));
    }
    pub fn mark_dropped(&mut self, i: usize) {
        self.book().rewrite(0, MAIN << (1 + i), 0);
    }
    pub fn mark_restored(&mut self, i: usize) {
        self.book().rewrite(MAIN << (1 + i), MAIN, MAIN);
    }
}
