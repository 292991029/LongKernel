//! The same directed graph answers CAUSE, AFFECTED and RESTORE.
//! An edge means rollback coupling. Some edges are conservative resource
//! dependencies, not a proof that one instruction caused another.
use super::{bit, Clock, Group, DIRTY_WORDS, LOCKS, N, SHARED_WORDS};
use lk::{reason, state, Reply, SHARED};

#[derive(Clone, Copy)]
struct Edge {
    kinds: u16,
    locks: u8,
    word_plus_one: u16,
    first: usize,
}
impl Edge {
    const EMPTY: Self = Self {
        kinds: 0,
        locks: 0,
        word_plus_one: 0,
        first: 0,
    };
    fn note(&mut self, kinds: usize, locks: usize, seq: usize) {
        self.kinds |= kinds as u16;
        self.locks |= locks as u8;
        if self.first == 0 {
            self.first = seq;
        }
    }
    fn word(&mut self, kind: usize, w: usize, seq: usize) {
        self.note(kind, 0, seq);
        if self.word_plus_one == 0 {
            self.word_plus_one = (w + 1) as u16;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Relations {
    edges: [[Edge; N + 1]; N + 1],
    pub(super) releasers: [usize; LOCKS],
    // Only the latest release by each task can survive a task-level restore.
    pub(super) releases: [[Clock; N + 1]; LOCKS],
    pub(super) sh_word_writers: [u8; SHARED_WORDS],
    pub(super) sh_word_touched: [u64; DIRTY_WORDS],
    pub(super) disk_writers: u8,
    disk_users: u8,
    sectors: [u16; N + 1],
}

impl Relations {
    pub(super) const EMPTY: Self = Self {
        edges: [[Edge::EMPTY; N + 1]; N + 1],
        releasers: [0; LOCKS],
        releases: [[[0; N + 1]; N + 1]; LOCKS],
        sh_word_writers: [0; SHARED_WORDS],
        sh_word_touched: [0; DIRTY_WORDS],
        disk_writers: 0,
        disk_users: 0,
        sectors: [0; N + 1],
    };

    pub(super) fn edge(&mut self, from: usize, to: usize, kinds: usize, locks: usize, seq: usize) {
        if from != 0 && to != 0 && from != to {
            self.edges[from][to].note(kinds, locks, seq);
        }
    }

    pub(super) fn lock_release(&mut self, lock: usize, tid: usize, clock: &Clock) {
        self.releasers[lock] |= bit(tid);
        self.releases[lock][tid] = *clock;
    }

    pub(super) fn lock_acquire(&mut self, lock: usize, tid: usize, seq: usize) {
        let mut prior = self.releasers[lock] & !bit(tid);
        while prior != 0 {
            let src = prior.trailing_zeros() as usize + 1;
            self.edge(src, tid, reason::LOCK, 1 << lock, seq);
            prior &= prior - 1;
        }
    }

    pub(super) fn shared(&mut self, word: usize, tid: usize, write: bool, seq: usize) {
        let mut prior = (self.sh_word_writers[word] as usize) & !bit(tid);
        while prior != 0 {
            let src = prior.trailing_zeros() as usize + 1;
            self.edges[src][tid].word(reason::SHARED, word, seq);
            // A mark holds one preimage per word. Restoring the later
            // writer necessarily rewinds the earlier one as well.
            if write {
                self.edges[src][tid].word(reason::COWRITE, word, seq);
                self.edges[tid][src].word(reason::COWRITE, word, seq);
            }
            prior &= prior - 1;
        }
        self.sh_word_touched[word / 64] |= 1u64 << (word % 64);
        if write {
            self.sh_word_writers[word] |= bit(tid) as u8;
        }
    }

    pub(super) fn disk(&mut self, tid: usize, write: bool, sectors: u16, seq: usize) {
        // A single pending queue spans all sectors. A writer/flush rolls
        // back every user of that queue, including earlier readers.
        let mut others = self.disk_users as usize & !bit(tid);
        while others != 0 {
            let other = others.trailing_zeros() as usize + 1;
            if self.disk_writers as usize & bit(other) != 0 {
                self.edge(other, tid, reason::DISK, 0, seq);
            }
            if write {
                self.edge(tid, other, reason::DISK, 0, seq);
            }
            others &= others - 1;
        }
        self.disk_users |= bit(tid) as u8;
        if write {
            self.disk_writers |= bit(tid) as u8;
        }
        self.sectors[tid] |= sectors;
    }

    pub(super) fn observe_snapshot(&mut self, m: &Group) {
        for id in 1..=m.count {
            let t = &m.tasks[id];
            let locks = if t.state == state::BLOCKED {
                1 << t.object
            } else {
                0
            };
            self.edge(id, m.waiting_for(id), reason::AT_MARK, locks, 0);
        }
    }

    fn direct(&self, m: &Group, g: &Group, from: usize, to: usize) -> Edge {
        let mut edge = self.edges[from][to];
        if from != to {
            let t = &g.tasks[to];
            match t.state {
                state::REPLY if t.object == from => edge.note(reason::PENDING, 0, 0),
                state::SEND if t.object == from && m.tasks[from].state == state::RECV => {
                    edge.note(reason::PENDING, 0, 0)
                }
                state::BLOCKED if g.owners[t.object] == from => {
                    edge.note(reason::PENDING, 1 << t.object, 0)
                }
                _ => {}
            }
        }
        edge
    }

    fn successors(&self, m: &Group, g: &Group, from: usize) -> usize {
        let mut mask = 0;
        for to in 1..=g.count {
            if self.direct(m, g, from, to).kinds != 0 {
                mask |= bit(to);
            }
        }
        mask
    }

    pub(super) fn cause(&self, m: &Group, g: &Group, from: usize, to: usize) -> Reply {
        if to == 0 {
            return Reply::one(self.successors(m, g, from));
        }
        let e = self.direct(m, g, from, to);
        let address = if e.word_plus_one == 0 {
            0
        } else {
            SHARED + 8 * (e.word_plus_one as usize - 1)
        };
        let (a, b) = if e.kinds as usize & reason::DISK != 0 {
            (self.sectors[from] as usize, self.sectors[to] as usize)
        } else {
            (0, 0)
        };
        Reply::data(e.kinds as usize, e.locks as usize, address, a, b, e.first)
    }

    pub(super) fn closure(&self, m: &Group, g: &Group, mut set: usize) -> usize {
        let mut queue = set;
        while queue != 0 {
            let id = queue.trailing_zeros() as usize + 1;
            queue &= queue - 1;
            let add = self.successors(m, g, id) & !set;
            queue |= add;
            set |= add;
        }
        set
    }

    pub(super) fn scrub(&mut self, set: usize, m: &Group) {
        for id in 1..=m.count {
            if set & bit(id) == 0 {
                continue;
            }
            self.edges[id].fill(Edge::EMPTY);
            for row in &mut self.edges {
                row[id] = Edge::EMPTY;
            }
            self.sectors[id] = 0;
        }
        for r in &mut self.releasers {
            *r &= !set;
        }
        for (chunk_idx, &bits) in self.sh_word_touched.iter().enumerate() {
            let mut b = bits;
            while b != 0 {
                let w = chunk_idx * 64 + b.trailing_zeros() as usize;
                self.sh_word_writers[w] &= !(set as u8);
                b &= b - 1;
            }
        }
        self.disk_writers &= !(set as u8);
        self.disk_users &= !(set as u8);
        self.observe_snapshot(m);
    }
}
