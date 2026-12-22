//! Exact, bounded shadow memory for the two shared pages.
//! Demand-paged blocks use the same per-hart pool as task snapshots.
use crate::{
    group::{bit, vc_join, Clock, Group, SHARED_WORDS},
    memory::{Backing, MetaPage, Pool, PAGE},
    versions::Versions,
    N,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Word {
    // Keep both histories: an atomic access cannot hide a prior plain access.
    readers: [Clock; 2],
    writers: [Clock; 2],
    // Independent 32-bit flags may share an eight-byte tracking word.
    releases: [Clock; 2],
}

impl Word {
    const EMPTY: Self = Self {
        readers: [[0; N + 1]; 2],
        writers: [[0; N + 1]; 2],
        releases: [[0; N + 1]; 2],
    };
}

#[derive(Clone, Copy)]
pub struct Access {
    pub offset: usize,
    pub width: usize,
    pub read: bool,
    pub write: bool,
    pub atomic: bool,
    pub aq: bool,
    pub rl: bool,
}

impl Access {
    fn halves(&self, index: usize) -> (usize, usize) {
        (
            (self.offset / 4).max(index * 2) - index * 2,
            ((self.offset + self.width - 1) / 4).min(index * 2 + 1) - index * 2,
        )
    }
    fn changes(&self, word: &Word, id: usize, epoch: u64, first: usize, last: usize) -> bool {
        let k = self.atomic as usize;
        (self.read && word.readers[k][id] != epoch)
            || (self.write
                && (self.atomic
                    || word.writers[k][id] != epoch
                    || word.releases[first..=last]
                        .iter()
                        .flatten()
                        .any(|&v| v != 0)))
    }
}

// Live histories own one reference per nonempty block. Snapshots share those
// references locally. A lane's exchange carries only a borrowed directory
// while its owner is stopped, just as for the group's writable pages.
const WORDS: usize = (PAGE - size_of::<usize>()) / size_of::<Word>();
pub const BLOCKS: usize = SHARED_WORDS.div_ceil(WORDS);
const _: () = assert!(WORDS > 0 && WORDS <= usize::BITS as usize);
const _: () = assert!(size_of::<Block>() <= PAGE);

#[repr(C)]
struct Block {
    live: usize,
    words: [Word; WORDS],
}

impl Block {
    fn matches_except(&self, other: &Self, off: usize) -> bool {
        let mut live = self.live & !(1 << off);
        if live != other.live & !(1 << off) {
            return false;
        }
        while live != 0 {
            let i = live.trailing_zeros() as usize;
            if self.words[i] != other.words[i] {
                return false;
            }
            live &= live - 1;
        }
        true
    }
}

#[derive(Clone, Copy)]
pub struct History {
    frames: [MetaPage; BLOCKS],
    active: [u64; BLOCKS.div_ceil(64)],
}

impl History {
    pub const EMPTY: Self = Self {
        frames: [MetaPage::EMPTY; BLOCKS],
        active: [0; BLOCKS.div_ceil(64)],
    };

    fn blocks(&self) -> impl Iterator<Item = usize> + '_ {
        self.active.iter().enumerate().flat_map(|(chunk, &mask)| {
            let mut bits = mask;
            core::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let idx = chunk * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some(idx)
            })
        })
    }

    pub fn stats(&self, pool: &Pool, part: usize) -> lk::Reply {
        match part {
            0 => pool.stats(Backing::History, WORDS),
            1 => {
                let mut blocks = 0;
                let mut shared = 0;
                let mut words = 0;
                for b in self.blocks() {
                    blocks += 1;
                    shared += (pool.refs(self.frames[b].addr()) > 1) as usize;
                    words += self.block(b).live.count_ones() as usize;
                }
                lk::Reply::data(blocks, shared, words, size_of::<Self>(), PAGE, SHARED_WORDS)
            }
            _ => lk::Reply::error(lk::err::ARG),
        }
    }

    pub fn clear(&mut self, pool: &mut Pool) {
        for b in self.blocks() {
            pool.release_meta(Backing::History, self.frames[b]);
        }
        *self = Self::EMPTY;
    }

    pub fn fork(&self, pool: &mut Pool) -> Self {
        for b in self.blocks() {
            pool.retain_meta(Backing::History, self.frames[b]);
        }
        *self
    }

    /// Only transfer ownership where the two directories differ. An
    /// unchanged restore needs no page reference updates or directory write.
    pub fn restore(&mut self, pool: &mut Pool, source: &Self) {
        if self.frames == source.frames {
            return;
        }
        for b in self.blocks() {
            if self.frames[b] != source.frames[b] {
                pool.release_meta(Backing::History, self.frames[b]);
            }
        }
        for b in source.blocks() {
            if self.frames[b] != source.frames[b] {
                pool.retain_meta(Backing::History, source.frames[b]);
            }
        }
        *self = *source;
    }

    pub fn import(&mut self, pool: &mut Pool, source: &Self) {
        self.clear(pool);
        for b in source.blocks() {
            self.frames[b] = pool.import_meta(Backing::History, source.frames[b]);
        }
        self.active = source.active;
    }

    fn block(&self, b: usize) -> &Block {
        // Only active blocks have a frame. Pool pages are page-aligned,
        // zero-initialized and live at least as long as this borrow.
        unsafe { &*(self.frames[b].addr() as *const Block) }
    }

    fn get(&self, index: usize) -> &Word {
        let (b, off) = (index / WORDS, index % WORDS);
        if !self.frames[b].present() {
            return &Word::EMPTY;
        }
        let block = self.block(b);
        if block.live & (1 << off) == 0 {
            &Word::EMPTY
        } else {
            &block.words[off]
        }
    }

    fn writable(&mut self, pool: &mut Pool, b: usize) -> &mut Block {
        if !self.frames[b].present() {
            self.active[b / 64] |= 1 << (b % 64);
        }
        let pa = pool.writable_meta(Backing::History, &mut self.frames[b]);
        // The owning hart now has the only writable reference.
        unsafe { &mut *(pa as *mut Block) }
    }

    fn touch(&mut self, pool: &mut Pool, index: usize) -> &mut Word {
        let (b, off) = (index / WORDS, index % WORDS);
        let block = self.writable(pool, b);
        block.live |= 1 << off;
        &mut block.words[off]
    }

    pub fn restore_word(
        &mut self,
        pool: &mut Pool,
        source: &Self,
        index: usize,
        set: usize,
        written_bytes: u8,
    ) {
        let before = source.get(index);
        let mut next = *self.get(index);
        // Rollback replaces both release clocks. A merge may replace only
        // one 32-bit flag while preserving the other half of this word.
        for half in 0..2 {
            if written_bytes & (0xf << (4 * half)) != 0 {
                next.releases[half] = before.releases[half];
            }
        }
        for tid in 1..=N {
            if set & bit(tid) != 0 {
                for kind in 0..2 {
                    next.readers[kind][tid] = before.readers[kind][tid];
                    next.writers[kind][tid] = before.writers[kind][tid];
                }
            }
        }
        // A different task may own this word or the affected bits may
        // already be at the mark. Do not COW a block for such a no-op.
        if &next == self.get(index) {
            return;
        }
        let (b, off) = (index / WORDS, index % WORDS);
        // Rewinding the last changed word can make an entire history page
        // identical again. Share the existing frame before requesting COW.
        if &next == before
            && self.frames[b].present()
            && source.frames[b].present()
            && self.block(b).matches_except(source.block(b), off)
        {
            pool.retain_meta(Backing::History, source.frames[b]);
            pool.release_meta(Backing::History, self.frames[b]);
            self.frames[b] = source.frames[b];
        } else if next == Word::EMPTY {
            if self.block(b).live == 1 << off {
                pool.release_meta(Backing::History, self.frames[b]);
                self.frames[b] = MetaPage::EMPTY;
                self.active[b / 64] &= !(1 << (b % 64));
            } else {
                let block = self.writable(pool, b);
                block.live &= !(1 << off);
                block.words[off] = Word::EMPTY;
            }
        } else {
            *self.touch(pool, index) = next;
        }
    }

    // A wide store can touch two shadow blocks. Count each destination
    // at most once and reserve it before any part of the access executes.
    pub fn reserve_cost(&self, pool: &Pool, g: &Group, id: usize, access: Access) -> usize {
        let mut charged = None;
        let mut n = 0;
        for index in access.offset / 8..=(access.offset + access.width - 1) / 8 {
            let b = index / WORDS;
            if charged == Some(b) || pool.meta_cost(self.frames[b]) == 0 {
                continue;
            }
            let word = self.get(index);
            let (first, last) = access.halves(index);
            let mut epoch = g.vc[id][id];
            if access.atomic && access.aq && access.read {
                for release in &word.releases[first..=last] {
                    epoch = epoch.max(release[id]);
                }
            }
            if access.changes(word, id, epoch, first, last) {
                n += 1;
                charged = Some(b);
            }
        }
        n
    }
    pub fn observe(
        &mut self,
        pool: &mut Pool,
        group: &mut Group,
        versions: &mut Versions,
        id: usize,
        index: usize,
        access: Access,
    ) -> usize {
        let word = self.get(index);
        let (first, last) = access.halves(index);
        let clock = &mut group.vc[id];
        if access.atomic && access.aq && access.read {
            for published in &word.releases[first..=last] {
                vc_join(clock, published);
            }
        }
        let mut peers = 0;
        for (other, &known) in clock.iter().enumerate().take(group.count + 1).skip(1) {
            if other == id {
                continue;
            }
            let conflicts = |epochs: &[Clock; 2]| {
                epochs[0][other] > known || (!access.atomic && epochs[1][other] > known)
            };
            if conflicts(&word.writers) || (access.write && conflicts(&word.readers)) {
                peers |= bit(other);
            }
        }
        let kind = access.atomic as usize;
        if access.write {
            versions.shared_access(index, id, true);
            if group.lr_owner != 0 {
                let lr_start = group.lr_offset as usize;
                let lr_end = lr_start + group.lr_width as usize;
                if access.offset < lr_end && lr_start < access.offset + access.width {
                    group.lr_owner = 0;
                }
            }
        } else if access.read {
            versions.shared_access(index, id, false);
        }
        // The mark still needs the causal access above even when revisiting
        // a word in the same epoch produces no change to its history.
        if !access.changes(word, id, clock[id], first, last) {
            return peers;
        }
        let word = self.touch(pool, index);
        if access.read {
            word.readers[kind][id] = clock[id];
        }
        if access.write {
            word.writers[kind][id] = clock[id];
            for published in &mut word.releases[first..=last] {
                // A read-modify-write can carry a release sequence forward.
                // A replacement store breaks the old publication.
                if !access.atomic || !access.read {
                    published.fill(0);
                }
                if access.atomic && access.rl {
                    vc_join(published, clock);
                }
            }
            if access.atomic && access.rl {
                clock[id] += 1;
            }
        }
        peers
    }

    pub fn digest(&self, count: usize, mut feed: impl FnMut(u64)) {
        for b in self.blocks() {
            let block = self.block(b);
            let mut live = block.live;
            while live != 0 {
                let off = live.trailing_zeros() as usize;
                live &= live - 1;
                feed((b * WORDS + off) as u64);
                let w = &block.words[off];
                for epochs in w.readers.iter().chain(&w.writers).chain(&w.releases) {
                    for &v in &epochs[1..=count] {
                        feed(v);
                    }
                }
            }
        }
        feed(u64::MAX);
    }
}
