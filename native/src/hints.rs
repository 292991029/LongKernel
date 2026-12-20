//! A controller-only, bounded cache of scheduling preferences. A hit is
//! still a speculative execution from a fresh checkpoint. No task memory,
//! successful result, or ability to publish an output is cached here.
use crate::{guard::valid_plan, memory::splitmix64, Core, N};
use lk::{err, hint, policy, stop, Reply};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key(usize, usize);
impl Key {
    fn mix(&mut self, word: usize) {
        self.0 = splitmix64((self.0 ^ word) as u64) as usize;
        self.1 = splitmix64(self.1.wrapping_add(word).rotate_left(17) as u64) as usize;
    }
}

#[derive(Clone, Copy)]
struct Entry {
    key: Key,
    plan: usize,
}
impl Entry {
    const EMPTY: Self = Self {
        key: Key(0, 0),
        plan: 0,
    };
}

#[derive(Clone, Copy)]
pub struct Lookup {
    key: Key,
    pub original: usize,
    pub predicted: usize,
}

pub struct Hints {
    // Most recently useful entries first. No clock or host time involved.
    entries: [Entry; hint::CAPACITY],
    len: usize,
    queries: usize,
    hits: usize,
    rejected: usize,
    learned: usize,
    last: Reply,
}
impl Hints {
    pub const EMPTY: Self = Self {
        entries: [Entry::EMPTY; hint::CAPACITY],
        len: 0,
        queries: 0,
        hits: 0,
        rejected: 0,
        learned: 0,
        last: Reply::OK,
    };

    fn find(&self, key: Key) -> Option<usize> {
        self.entries[..self.len].iter().position(|e| e.key == key)
    }
    fn remove(&mut self, key: Key) -> bool {
        let Some(i) = self.find(key) else {
            return false;
        };
        self.entries.copy_within(i + 1..self.len, i);
        self.len -= 1;
        self.entries[self.len] = Entry::EMPTY;
        true
    }
    fn insert(&mut self, key: Key, plan: usize) {
        self.remove(key);
        self.len = (self.len + 1).min(hint::CAPACITY);
        self.entries.copy_within(..self.len - 1, 1);
        self.entries[0] = Entry { key, plan };
    }
    pub fn command(&mut self, x: [usize; 6]) -> Reply {
        let [action, a, b, plan, _, _] = x;
        match action {
            hint::STATS => Reply::data(
                self.len,
                hint::CAPACITY,
                self.queries,
                self.hits,
                self.rejected,
                self.learned,
            ),
            hint::LAST if self.last.c != 0 => self.last,
            hint::LAST => Reply::error(err::NOENT),
            hint::READ if a < self.len => {
                let entry = self.entries[a];
                Reply::data(entry.key.0, entry.key.1, entry.plan, 0, 0, 0)
            }
            hint::READ => Reply::error(err::NOENT),
            hint::PUT => {
                if !valid_plan(plan, N) {
                    return Reply::error(err::ARG);
                }
                self.insert(Key(a, b), plan);
                Reply::one(self.len)
            }
            hint::FORGET => {
                if self.remove(Key(a, b)) {
                    Reply::one(self.len)
                } else {
                    Reply::error(err::NOENT)
                }
            }
            hint::CLEAR => {
                let n = self.len;
                *self = Self::EMPTY;
                Reply::one(n)
            }
            _ => Reply::error(err::ARG),
        }
    }

    /// Called once after selection, never by a lane. Only learn from an
    /// actual failure of the original order followed by a successful retry.
    pub fn finish(&mut self, look: Lookup, base_stop: usize, winner: usize) {
        let Lookup {
            key,
            original,
            predicted,
        } = look;
        self.queries += 1;
        let mut saved = 0;
        if predicted != 0 {
            if base_stop == 0 {
                self.hits += 1;
                self.insert(key, predicted);
            } else {
                self.rejected += 1;
                self.remove(key);
            }
        }
        if winner != 0
            && winner != original
            && matches!(
                base_stop,
                stop::DEADLOCK | stop::RACE | stop::FAULT | stop::MISMATCH
            )
        {
            self.insert(key, winner);
            self.learned += 1;
            saved = winner;
        }
        self.last = Reply::data(key.0, key.1, original, predicted, saved, base_stop);
    }
}

impl Core {
    pub fn lookup(&mut self, x: [usize; 6]) -> Lookup {
        let [original, scope, _, _, watch, expected] = x;
        let similar = scope & hint::SIMILAR != 0;
        let g = &self.group;
        let mut key = Key(0x4c4b48494e540001, 0x6a09e667f3bcc909);
        for v in [
            lk::ABI_MAJOR,
            lk::ABI_MINOR,
            scope,
            original,
            x[2],
            x[3],
            watch,
            g.count,
        ] {
            key.mix(v);
        }
        // In a sequence of live markers the requested value may be new
        // each round. It is always checked by the actual execution.
        if !similar || watch == lk::ANY || watch & lk::guard::UNTIL_EMIT == 0 {
            key.mix(expected);
        }
        if !similar || (original & 255) == policy::RR {
            key.mix(g.cursor);
        }
        for t in &g.tasks[1..=g.count] {
            for v in [
                t.image,
                self.vm.program_signature(t.image) as usize,
                t.launch[0],
                t.launch[1],
                t.frame.pc,
                t.state,
                t.priority,
                t.deadline,
                t.object,
                t.nout,
            ] {
                key.mix(v);
            }
        }
        for owner in g.owners {
            key.mix(owner);
        }
        if similar {
            key.mix(crate::virtio::online() as usize);
            key.mix(g.disk.persisted_mask as usize);
            key.mix(g.disk.pending_len as usize);
        } else {
            let state = g.digest(&mut self.vm.pool, &self.history, 0);
            key.mix(state.a);
            key.mix(state.b);
        }
        let mut predicted = 0;
        if let Some(i) = self.hints.find(key) {
            let plan = self.hints.entries[i].plan;
            if plan != original && valid_plan(plan, g.count) {
                predicted = plan;
            } else {
                self.hints.remove(key);
            }
        }
        Lookup {
            key,
            original,
            predicted,
        }
    }
}
