//! Infer a *conditional* store-before-load preference, never a task order.
//! All samples belong to one trial. No addresses in this module are host
//! pointers. Only the controller may exchange or install a rule.
mod conditions;
pub mod graph;
use crate::{group::Group, memory::splitmix64, trace::Trace, Core, N};
use lk::{err, event, guard, rule as r, state, stop, Reply, ANY, IMAGE, SHARED, SHARED_PAGES};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Access {
    value: usize,
    pc: u32,
    offset: u16,
    width: u8,
    task: u8,
    step: u16,
    write: bool,
}
impl Access {
    const EMPTY: Self = Self {
        value: 0,
        pc: 0,
        offset: 0,
        width: 0,
        task: 0,
        step: 0,
        write: false,
    };
    fn site(self) -> usize {
        ((self.offset as usize) << 8) | self.width as usize
    }
    fn overlaps(self, other: Self) -> bool {
        self.offset < other.offset + other.width as u16
            && other.offset < self.offset + self.width as u16
    }
    fn same(self, other: Self) -> bool {
        // Timer cuts need not match between two executions.
        Self {
            step: other.step,
            ..self
        } == other
    }
}

#[derive(Clone, Copy)]
pub struct Samples {
    data: [Access; r::ACCESSES],
    len: usize,
    pub overflow: bool,
}
impl Samples {
    pub const EMPTY: Self = Self {
        data: [Access::EMPTY; r::ACCESSES],
        len: 0,
        overflow: false,
    };
    pub fn reset(&mut self) {
        self.len = 0;
        self.overflow = false;
    }
    fn push(&mut self, item: Access) {
        if self.len == self.data.len() {
            self.overflow = true;
            return;
        }
        self.data[self.len] = item;
        self.len += 1;
    }
    fn all(&self) -> &[Access] {
        &self.data[..self.len]
    }
    // Require one exact, unambiguous load of this range by that task,
    // and the most recent overlapping write must be an exact store.
    fn source(&self, reader: usize, index: usize) -> Option<Access> {
        let read = self.data[index];
        if self
            .all()
            .iter()
            .filter(|a| !a.write && a.task as usize == reader && a.overlaps(read))
            .count()
            != 1
        {
            return None;
        }
        let write = self.data[..index]
            .iter()
            .rev()
            .find(|a| a.write && a.overlaps(read))?;
        (write.site() == read.site() && write.task != read.task && write.value == read.value)
            .then_some(*write)
    }
}

// Five public words. PCs in this ABI are below 4 GiB. Never persist a task
// number, priority, trace sequence, old value, or winning schedule.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Entry {
    domain: usize,
    writer: usize,
    reader: usize,
    site: usize,
    pcs: usize,
}
impl Entry {
    const EMPTY: Self = Self {
        domain: 0,
        writer: 0,
        reader: 0,
        site: 0,
        pcs: 0,
    };
    fn valid(self) -> bool {
        let width = self.site & 255;
        let code = |pc| (IMAGE..lk::STACK_END).contains(&pc) && pc & 1 == 0;
        self.domain != 0
            && self.writer != 0
            && self.reader != 0
            && self.writer != self.reader
            && matches!(width, 1 | 2 | 4 | 8)
            && (self.site >> 8) + width <= 4096 * SHARED_PAGES
            && code(self.pcs >> 32)
            && code(self.pcs & 0xffff_ffff)
    }
    fn read(self) -> Reply {
        Reply::data(
            self.domain,
            self.writer,
            self.reader,
            self.site,
            self.pcs,
            0,
        )
    }
}

#[derive(Clone, Copy)]
struct Binding {
    entry: Entry,
    writer: usize,
    reader: usize,
}
impl Binding {
    const EMPTY: Self = Self {
        entry: Entry::EMPTY,
        writer: 0,
        reader: 0,
    };
    fn sites(self) -> Reply {
        let e = self.entry;
        if self.writer == 0 {
            return Reply::error(err::NOENT);
        }
        Reply::data(
            self.writer,
            self.reader,
            SHARED + (e.site >> 8),
            e.site & 255,
            e.pcs >> 32,
            e.pcs & 0xffff_ffff,
        )
    }
    fn matches_store(self, a: Access) -> bool {
        a.write
            && a.task as usize == self.writer
            && a.site() == self.entry.site
            && a.pc as usize == self.entry.pcs >> 32
    }
}

fn mix(seed: usize, value: usize) -> usize {
    splitmix64((seed as u64).rotate_left(17) ^ value as u64) as usize
}

pub struct Rules {
    entries: [Entry; r::CAPACITY],
    conditions: conditions::Table,
    len: usize,
    queries: usize,
    hits: usize,
    rejected: usize,
    learned: usize,
    roles: [usize; N + 1],
    domain: usize,
    bound: Binding,
    status: usize,
    redirects: usize,
    rejected_now: bool,
    pub predicted: bool,
    pub released: bool,
    pub failed: Samples,
    control: Samples,
    index: usize,
    evidence: Reply,
    edited: bool,
    last: Reply,
}
fn unique(roles: &[usize; N + 1], role: usize) -> Option<usize> {
    let mut found = roles.iter().enumerate().filter(|(_, v)| **v == role);
    let (id, _) = found.next()?;
    found.next().is_none().then_some(id)
}

impl Rules {
    pub const EMPTY: Self = Self {
        entries: [Entry::EMPTY; r::CAPACITY],
        conditions: conditions::Table::EMPTY,
        len: 0,
        queries: 0,
        hits: 0,
        rejected: 0,
        learned: 0,
        roles: [0; N + 1],
        domain: 0,
        bound: Binding::EMPTY,
        status: 0,
        redirects: 0,
        rejected_now: false,
        predicted: false,
        released: false,
        failed: Samples::EMPTY,
        control: Samples::EMPTY,
        index: 0,
        evidence: Reply::OK,
        edited: false,
        last: Reply::OK,
    };
    fn remove(&mut self, i: usize) {
        self.conditions.forget_edge(self.entries[i]);
        self.unlink(i);
    }
    fn unlink(&mut self, i: usize) {
        self.entries.copy_within(i + 1..self.len, i);
        self.len -= 1;
        self.entries[self.len] = Entry::EMPTY;
    }
    fn merge(&mut self, e: Entry) {
        if let Some(i) = self.entries[..self.len]
            .iter()
            .position(|old| old.domain == e.domain && old.reader == e.reader && old.site == e.site)
        {
            if self.entries[i] == e {
                self.unlink(i);
            } else {
                self.remove(i);
            }
        } else if self.len == r::CAPACITY {
            self.remove(self.len - 1);
        }
        self.len += 1;
        self.entries.copy_within(0..self.len - 1, 1);
        self.entries[0] = e;
    }
    fn begin(&mut self, group: &Group, roles: [usize; N + 1], domain: usize) -> bool {
        self.roles = roles;
        self.domain = domain;
        self.bound = Binding::EMPTY;
        self.failed.reset();
        self.evidence = Reply::OK;
        self.edited = false;
        self.redirects = 0;
        self.rejected_now = false;
        self.released = false;
        self.status = r::NONE;
        self.predicted = false;
        for &e in &self.entries[..self.len] {
            if e.domain != domain {
                continue;
            }
            let (Some(writer), Some(reader)) =
                (unique(&self.roles, e.writer), unique(&self.roles, e.reader))
            else {
                continue;
            };
            if group.tasks[writer].state != state::READY
                || group.tasks[reader].state != state::READY
            {
                continue;
            }
            // Do not silently choose an edge when more than one matches.
            if self.bound.writer != 0 {
                self.status = r::AMBIGUOUS;
                self.bound = Binding::EMPTY;
                return false;
            }
            self.bound = Binding {
                entry: e,
                writer,
                reader,
            };
        }
        self.predicted = self.bound.writer != 0;
        self.predicted
    }
    pub fn redirect(&mut self, selected: usize) -> usize {
        if !self.released && selected == self.bound.reader {
            self.redirects += 1;
            self.bound.writer
        } else {
            selected
        }
    }
    pub fn validate(&mut self, samples: &Samples, first: usize) -> bool {
        let b = self.bound;
        if !samples.overflow && self.released {
            for (i, read) in samples.all().iter().enumerate() {
                if !read.write
                    && read.task as usize == b.reader
                    && read.pc == b.entry.pcs as u32
                    && read.site() == b.entry.site
                {
                    if let Some(w) = samples.source(b.reader, i).filter(|w| b.matches_store(*w)) {
                        self.evidence = Reply::data(
                            0,
                            read.value,
                            0,
                            first + w.step as usize,
                            first + read.step as usize,
                            0,
                        );
                        return true;
                    }
                }
            }
        }
        false
    }
    pub fn prediction(&mut self, ok: bool) {
        if ok {
            self.hits += 1;
            self.status = r::HIT;
            self.merge(self.bound.entry);
        } else {
            self.status = r::REJECTED;
            self.rejected += 1;
            self.rejected_now = true;
            if let Some(i) = self.entries[..self.len]
                .iter()
                .position(|e| *e == self.bound.entry)
            {
                self.remove(i);
            }
        }
    }
    pub fn finish(&mut self, primary: usize, probe: usize) {
        self.queries += 1;
        self.last = Reply::data(
            self.status,
            primary,
            self.predicted as usize,
            self.redirects,
            probe,
            self.rejected_now as usize,
        );
    }
    // One changed input at the failing instruction's task. Multiple
    // plausible inputs, partial stores and repeated reads are inconclusive.
    pub fn propose(
        &mut self,
        bad: Reply,
        bad_first: usize,
        good: &Samples,
        good_first: usize,
    ) -> bool {
        if !matches!(bad.a, stop::FAULT | stop::MISMATCH) {
            return false;
        }
        if self.failed.overflow || good.overflow {
            self.status = r::OVERFLOW;
            return false;
        }
        let reader = bad.b;
        let mut found = None;
        for (i, read) in good.all().iter().copied().enumerate() {
            if read.write || read.task as usize != reader {
                continue;
            }
            let mut before = self
                .failed
                .all()
                .iter()
                .filter(|a| a.overlaps(read) && (a.write || a.task == read.task));
            let Some(old) = before.next() else {
                continue;
            };
            if before.next().is_some()
                || old.write
                || old.pc != read.pc
                || old.site() != read.site()
                || old.value == read.value
            {
                continue;
            }
            let Some(store) = good.source(reader, i) else {
                continue;
            };
            let writer = store.task as usize;
            if found.is_some()
                || unique(&self.roles, self.roles[writer]) != Some(writer)
                || unique(&self.roles, self.roles[reader]) != Some(reader)
            {
                self.status = r::AMBIGUOUS;
                return false;
            }
            let entry = Entry {
                domain: self.domain,
                writer: self.roles[writer],
                reader: self.roles[reader],
                site: read.site(),
                pcs: ((store.pc as usize) << 32) | read.pc as usize,
            };
            found = Some((
                Binding {
                    entry,
                    writer,
                    reader,
                },
                i,
                Reply::data(
                    old.value,
                    read.value,
                    bad_first + old.step as usize,
                    good_first + store.step as usize,
                    good_first + read.step as usize,
                    0,
                ),
            ));
        }
        let Some((binding, i, evidence)) = found else {
            return false;
        };
        self.bound = binding;
        self.index = i;
        self.control = *good;
        self.evidence = evidence;
        true
    }
    // A replay must reach the SAME load through the same preceding
    // shared accesses. Change only the value delivered to its destination
    // register, never shared memory or an instruction in the program.
    fn substitute(&mut self, s: &Samples) -> Option<usize> {
        if self.edited || s.overflow || s.len != self.index + 1 {
            return None;
        }
        if s.all()
            .iter()
            .zip(self.control.all())
            .all(|(a, b)| a.same(*b))
        {
            self.edited = true;
            Some(self.evidence.a)
        } else {
            None
        }
    }
    pub fn confirm(
        &mut self,
        trace: &Trace,
        bad_last: usize,
        good_first: usize,
        trial: Reply,
        samples: &Samples,
        same_stop: bool,
    ) {
        if !self.edited || samples.overflow {
            self.status = r::DIVERGED;
            return;
        }
        let seq = trial.b + samples.data[self.index].step as usize;
        self.evidence.f = seq;
        if !same_prefix(trace, good_first, self.evidence.e, trial.b, seq) {
            self.status = r::DIVERGED;
            return;
        }
        if same_stop && same_failure(trace, bad_last, trial.c) {
            self.status = r::LEARNED;
            self.learned += 1;
            self.merge(self.bound.entry);
        } else {
            self.status = r::REFUTED;
        }
    }
}

fn same_prefix(trace: &Trace, start: usize, read: usize, other: usize, other_read: usize) -> bool {
    let prefix = |first, end| {
        (first..end).filter_map(|s| {
            let a = trace.read(s, 0);
            if a.f == event::TIMER {
                return None;
            }
            let b = trace.read(s, 1);
            Some((a.c, a.f, b.a, b.b, b.d, trace.read(s, 2).b))
        })
    };

    prefix(start, read).eq(prefix(other, other_read))
}
fn same_failure(trace: &Trace, last: usize, other: usize) -> bool {
    let failure = |seq| {
        let a = trace.read(seq, 0);
        let b = trace.read(seq, 2);
        (a.c, a.f, trace.read(seq, 1).a, b.b, b.c, b.d)
    };

    failure(last) == failure(other)
}

impl Core {
    fn role(&mut self, id: usize) -> usize {
        let t = &self.group.tasks[id];
        let mut value = self.vm.program_signature(t.image) as usize;
        for word in [t.launch[0], t.launch[1], t.frame.pc] {
            value = mix(value, word);
        }
        value | 1
    }
    fn rule_context(&mut self, x: [usize; 6]) -> ([usize; N + 1], usize) {
        let mut roles = [0; N + 1];
        for (id, role) in roles
            .iter_mut()
            .enumerate()
            .take(self.group.count + 1)
            .skip(1)
        {
            *role = self.role(id);
        }
        let watch = x[4];
        let (kind, owner) = match watch {
            0 => (0, 0),
            ANY => (1, 0),
            v if v & guard::UNTIL_EMIT != 0 => (2, roles[v & !guard::UNTIL_EMIT]),
            v => (3, roles[v]),
        };
        let mut domain = 0x4c4b52554c450001;
        for word in [lk::ABI_MAJOR, lk::ABI_MINOR, x[1], kind, owner, x[5]] {
            domain = mix(domain, word);
        }
        (roles, domain | 1)
    }
    pub fn infer_begin(&mut self, x: [usize; 6]) -> bool {
        let (roles, domain) = self.rule_context(x);
        self.rules.begin(&self.group, roles, domain)
    }
    pub fn observe_value(&mut self, offset: usize, width: usize, raw: usize, write: bool) -> usize {
        let actor = self.run.current.actor;
        let item = Access {
            value: raw & (usize::MAX >> (64 - width * 8)),
            pc: self.group.tasks[actor].frame.pc as u32,
            offset: offset as u16,
            width: width as u8,
            task: actor as u8,
            step: self.run.steps as u16,
            write,
        };
        self.samples.push(item);
        if self.run.cfg.trial >= lk::graph::DIRECT {
            return self.graph.observe(item, &self.samples).unwrap_or(raw);
        }
        if self.run.cfg.trial == r::CONSTRAINED && self.rules.bound.matches_store(item) {
            self.rules.released = true;
        }
        if self.run.cfg.trial == r::PROBE && !write {
            if let Some(val) = self.rules.substitute(&self.samples) {
                return val;
            }
        }
        raw
    }
    pub fn rule_command(&mut self, x: [usize; 6]) -> Reply {
        let [action, a, b, c, d, e] = x;
        let rules = &mut self.rules;
        match action {
            r::STATS => Reply::data(
                rules.len,
                r::CAPACITY,
                rules.queries,
                rules.hits,
                rules.rejected,
                rules.learned,
            ),
            r::LAST if rules.queries != 0 => rules.last,
            r::SITES => rules.bound.sites(),
            r::EVIDENCE if rules.evidence.e != 0 => rules.evidence,
            r::ROLE if self.group.valid(a) => Reply::one(self.role(a)),
            r::READ if a < rules.len => rules.entries[a].read(),
            r::PUT | r::MERGE => {
                let entry = Entry {
                    domain: a,
                    writer: b,
                    reader: c,
                    site: d,
                    pcs: e,
                };
                if !entry.valid() {
                    return Reply::error(err::ARG);
                }
                // Preserve 1.8 PUT semantics. MERGE and new observations
                // keep independent byte ranges of the same reader.
                if action == r::PUT {
                    for i in (0..rules.len).rev() {
                        let old = rules.entries[i];
                        if old.domain == a && old.reader == c {
                            rules.remove(i);
                        }
                    }
                }
                rules.merge(entry);
                Reply::one(rules.len)
            }
            r::FORGET if a < rules.len => {
                rules.remove(a);
                Reply::one(rules.len)
            }
            r::CLEAR => {
                let old = rules.len;
                *rules = Rules::EMPTY;
                Reply::one(old)
            }
            r::READ | r::FORGET | r::LAST | r::EVIDENCE | r::ROLE => Reply::error(err::NOENT),
            _ => Reply::error(err::ARG),
        }
    }
}
