//! Entry predicates for learned read dependencies. Only a witnessed
//! early load may generate an example. Never look at post-trial RAM
//! to decide what held at entry.
use super::{Binding, Entry, Samples};
use crate::{
    memory::{Shared, Vm},
    Core,
};
use lk::{condition as c, err, Reply, SHARED, SHARED_PAGES};

// The target is implicit in the rule. Additional byte ranges are encoded
// in ascending order, two 24-bit sites above the low-byte verdict.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Pattern {
    pub tag: usize,
    pub values: [usize; c::MAX_FIELDS],
}
impl Pattern {
    pub const NONE: Self = Self {
        tag: 0,
        values: [0; 3],
    };
    pub fn kind(self) -> usize {
        self.tag & 255
    }
    fn site(self, e: Entry, i: usize) -> usize {
        if i == 0 {
            e.site
        } else {
            (self.tag >> (8 + 24 * (i - 1))) & 0xffffff
        }
    }
    fn valid(self, e: Entry) -> bool {
        if !matches!(self.kind(), c::REQUIRED | c::OPTIONAL) || self.tag >> 56 != 0 {
            return false;
        }
        for i in 0..3 {
            let site = self.site(e, i);
            if site == 0 {
                if self.values[i] != 0 {
                    return false;
                }
                continue;
            }
            let n = site & 255;
            if !matches!(n, 1 | 2 | 4 | 8)
                || (site >> 8) + n > 4096 * SHARED_PAGES
                || self.values[i] > usize::MAX >> (64 - 8 * n)
            {
                return false;
            }
            if i == 2 && (self.site(e, 1) == 0 || self.site(e, 1) >= site) {
                return false;
            }
            for j in 0..i {
                let other = self.site(e, j);
                if (other >> 8) < (site >> 8) + n && (site >> 8) < (other >> 8) + (other & 255) {
                    return false;
                }
            }
        }
        true
    }
    fn matches(self, e: Entry, shared: &Shared) -> bool {
        for i in 0..3 {
            let site = self.site(e, i);
            if site == 0 {
                break;
            }
            let mut raw = [0u8; 8];
            Vm::read_shared_bytes(shared, site >> 8, &mut raw[..site & 255]);
            if usize::from_le_bytes(raw) != self.values[i] {
                return false;
            }
        }
        true
    }
    // Other cold loads by THIS consumer are possible gates (e.g. ready
    // flags). Ignore all other tasks' reads and unwitnessed memory. If
    // inputs cannot fit, don't silently drop a term and over-generalize.
    pub fn capture(b: Binding, s: &Samples, index: usize, kind: usize) -> Self {
        let mut key = Self {
            tag: kind,
            values: [s.all()[index].value, 0, 0],
        };
        let mut sites = [0; 2];
        for (i, a) in s.all().iter().enumerate() {
            if i == index || a.write || a.task as usize != b.reader {
                continue;
            }
            if s.all()[..i].iter().any(|w| w.write && w.overlaps(*a)) {
                // An intermediate computed by another participant is not
                // a stable entry field.
                return Self::NONE;
            }
            let site = a.site();
            if sites.contains(&site) {
                continue;
            }
            if sites[1] != 0 {
                return Self::NONE;
            }
            if sites[0] == 0 || site < sites[0] {
                sites[1] = sites[0];
                key.values[2] = key.values[1];
                sites[0] = site;
                key.values[1] = a.value;
            } else {
                sites[1] = site;
                key.values[2] = a.value;
            }
        }
        key.tag |= sites[0] << 8 | sites[1] << 32;
        if key.valid(b.entry) {
            key
        } else {
            Self::NONE
        }
    }
    pub(super) fn same_inputs(self, b: Self) -> bool {
        self.tag >> 8 == b.tag >> 8 && self.values == b.values
    }
    pub fn read(self, index: usize) -> Reply {
        let [x, y, z] = self.values;
        Reply::data(index, self.tag, x, y, z, 0)
    }
}

#[derive(Clone, Copy)]
struct Row {
    edge: Entry,
    pattern: Pattern,
}
impl Row {
    const EMPTY: Self = Self {
        edge: Entry::EMPTY,
        pattern: Pattern::NONE,
    };
}
pub(super) struct Table {
    rows: [Row; c::CAPACITY],
    len: usize,
    pub calls: usize,
    pub hits: usize,
    pub retries: usize,
    learned: usize,
}
impl Table {
    pub const EMPTY: Self = Self {
        rows: [Row::EMPTY; c::CAPACITY],
        len: 0,
        calls: 0,
        hits: 0,
        retries: 0,
        learned: 0,
    };
    fn remove(&mut self, i: usize) {
        self.rows.copy_within(i + 1..self.len, i);
        self.len -= 1;
        self.rows[self.len] = Row::EMPTY;
    }
    pub fn forget_edge(&mut self, edge: Entry) {
        for i in (0..self.len).rev() {
            if self.rows[i].edge == edge {
                self.remove(i);
            }
        }
    }
    pub fn forget_pattern(&mut self, edge: Entry, pattern: Pattern) {
        for i in (0..self.len).rev() {
            if self.rows[i].edge == edge && self.rows[i].pattern == pattern {
                self.remove(i);
            }
        }
    }
    pub fn lookup(&self, edge: Entry, shared: &Shared) -> Pattern {
        let mut hit = Pattern::NONE;
        for r in &self.rows[..self.len] {
            if edge == r.edge && r.pattern.matches(edge, shared) {
                if hit != Pattern::NONE && hit.kind() != r.pattern.kind() {
                    return Pattern::NONE;
                }
                hit = r.pattern;
            }
        }
        hit
    }
    fn put(&mut self, edge: Entry, pattern: Pattern) {
        if let Some(i) = self.rows[..self.len]
            .iter()
            .position(|r| r.edge == edge && r.pattern.same_inputs(pattern))
        {
            self.remove(i);
        } else if self.len == c::CAPACITY {
            self.remove(self.len - 1);
        }
        self.rows.copy_within(0..self.len, 1);
        self.rows[0] = Row { edge, pattern };
        self.len += 1;
    }
    pub fn learn(&mut self, edge: Entry, pattern: Pattern) {
        self.put(edge, pattern);
        self.learned += 1;
    }
}
impl Core {
    pub fn condition_command(&mut self, x: [usize; 6]) -> Reply {
        let [action, index, tag, v0, v1, v2] = x;
        let rules = &mut self.rules;
        let table = &mut rules.conditions;
        match action {
            c::STATS => Reply::data(
                table.len,
                c::CAPACITY,
                table.calls,
                table.hits,
                table.retries,
                table.learned,
            ),
            c::LAST | c::MATCH if self.guard.graph => self.graph.condition(action, index),
            c::READ if index < table.len => {
                let row = table.rows[index];
                let Some(i) = rules.entries[..rules.len]
                    .iter()
                    .position(|e| *e == row.edge)
                else {
                    return Reply::error(err::STALE);
                };
                row.pattern.read(i)
            }
            c::FIELD if index < table.len && tag < c::MAX_FIELDS => {
                let row = table.rows[index];
                let site = row.pattern.site(row.edge, tag);
                if site == 0 {
                    return Reply::error(err::NOENT);
                }
                Reply::data(
                    SHARED + (site >> 8),
                    site & 255,
                    row.pattern.values[tag],
                    row.pattern.kind(),
                    0,
                    0,
                )
            }
            c::PUT if index < rules.len => {
                let pattern = Pattern {
                    tag,
                    values: [v0, v1, v2],
                };
                let e = rules.entries[index];
                if !pattern.valid(e) {
                    return Reply::error(err::ARG);
                }
                table.put(e, pattern);
                Reply::one(table.len)
            }
            c::FORGET if index < table.len => {
                table.remove(index);
                Reply::one(table.len)
            }
            c::CLEAR => {
                let n = table.len;
                *table = Table::EMPTY;
                Reply::one(n)
            }
            c::LAST | c::MATCH | c::READ | c::FORGET | c::PUT | c::FIELD => {
                Reply::error(err::NOENT)
            }
            _ => Reply::error(err::ARG),
        }
    }
}
