//! Bounded scheduler for learned store-before-load edges. All experiments
//! run on the owning hart from one checkpoint. Only DIRECT, CONFIRM and
//! PLAIN are eligible to become the next live state.
use super::{conditions::Pattern, same_failure, same_prefix, Access, Binding, Rules, Samples};
use crate::{
    group::{bit, Group},
    guard::accepted,
    trace::Trace,
    Core, N,
};
use lk::{condition as c, err, graph as g, rule, state, stop, Reply};

const EDGES: usize = rule::CAPACITY;
const _: () = assert!(g::MAX_CUTS * 2 < g::MAX_TRIES);
type Links = [usize; N + 1];

#[derive(Clone, Copy)]
struct Context {
    enabled: bool,
    // The original graph remains inspectable, even after a bad prediction.
    predicted: [Pattern; EDGES],
    learned: [Pattern; EDGES],
    required: usize,
    optional: usize,
    route: usize,
    offset: usize,
    skipped: usize,
    probe: usize,
    flexible: usize,
    reverse: usize,
}
impl Context {
    const EMPTY: Self = Self {
        enabled: false,
        predicted: [Pattern::NONE; EDGES],
        learned: [Pattern::NONE; EDGES],
        required: 0,
        optional: 0,
        route: c::DISCOVER,
        offset: 0,
        skipped: 0,
        probe: 0,
        flexible: 0,
        reverse: 0,
    };
    fn mask(&self, kind: usize) -> usize {
        self.learned
            .iter()
            .enumerate()
            .fold(0, |m, (i, p)| m | (((p.kind() == kind) as usize) << i))
    }
}

#[derive(Clone, Copy)]
struct Trial {
    gate: Pattern,
    kind: usize,
    cut: usize,
    verified: usize,
    reversed: usize,
    target: usize,
    redirects: usize,
    first: usize,
    last: usize,
    stop: usize,
    value: usize,
    expected: usize,
    seq: usize,
    source: usize,
    proved: bool,
}
impl Trial {
    const EMPTY: Self = Self {
        gate: Pattern::NONE,
        kind: 0,
        cut: 0,
        verified: 0,
        reversed: 0,
        target: 0,
        redirects: 0,
        first: 0,
        last: 0,
        stop: 0,
        value: 0,
        expected: 0,
        seq: 0,
        source: 0,
        proved: false,
    };
}

pub struct Graph {
    context: Context,
    count: usize,
    edges: [Binding; EDGES],
    len: usize,
    parents: Links,
    ancestors: Links,
    cycles: usize,
    status: usize,
    retired: usize,
    // List all smallest acyclic exclusions of size one or two, never
    // a partial list. A large search must not silently favor an edge.
    cuts: [usize; g::MAX_CUTS],
    cuts_len: usize,
    trials: [Trial; c::MAX_TRIES],
    n: usize,
    released: usize,
    passes: usize,
    winner: usize,
    control_at: usize,
    edit: usize,
    edited: bool,
    reference: Samples,
    digest: [usize; 2],
}
impl Graph {
    pub const EMPTY: Self = Self {
        context: Context::EMPTY,
        count: 0,
        edges: [Binding::EMPTY; EDGES],
        len: 0,
        parents: [0; N + 1],
        ancestors: [0; N + 1],
        cycles: 0,
        status: 0,
        retired: 0,
        cuts: [0; g::MAX_CUTS],
        cuts_len: 0,
        trials: [Trial::EMPTY; c::MAX_TRIES],
        n: 0,
        released: 0,
        passes: 0,
        winner: 0,
        control_at: 0,
        edit: 0,
        edited: false,
        reference: Samples::EMPTY,
        digest: [0; 2],
    };
    fn all(&self) -> usize {
        (1 << self.len) - 1
    }
    fn edges(&self) -> impl Iterator<Item = (usize, Binding)> + '_ {
        self.edges[..self.len]
            .iter()
            .copied()
            .enumerate()
            .map(|(i, b)| (1 << i, b))
    }
    fn links(&self, cut: usize) -> Links {
        let mut parents = [0; N + 1];
        for (mask, b) in self.edges() {
            if mask & cut == 0 {
                parents[b.reader] |= bit(b.writer);
            }
        }
        parents
    }
    fn closure(mut rows: Links) -> Links {
        for k in 1..=N {
            for i in 1..=N {
                if rows[i] & bit(k) != 0 {
                    rows[i] |= rows[k];
                }
            }
        }
        rows
    }
    fn acyclic(&self, cut: usize) -> bool {
        let rows = Self::closure(self.links(cut));
        (1..=self.count).all(|i| rows[i] & bit(i) == 0)
    }
    fn plan_cuts(&mut self) -> bool {
        for size in 1..=2 {
            for i in 0..self.len {
                if self.cycles & (1 << i) == 0 {
                    continue;
                }
                for j in i..self.len {
                    let cut = (1 << i) | (1 << j);
                    if (i == j) != (size == 1) || cut & !self.cycles != 0 || !self.acyclic(cut) {
                        continue;
                    }
                    if self.cuts_len == g::MAX_CUTS {
                        self.cuts_len = 0;
                        return false;
                    }
                    self.cuts[self.cuts_len] = cut;
                    self.cuts_len += 1;
                }
            }
            if self.cuts_len > 0 {
                return true;
            }
        }
        false
    }
    fn build(
        &mut self,
        group: &Group,
        rules: &Rules,
        roles: Links,
        domain: usize,
        conditional: bool,
    ) {
        *self = Self::EMPTY;
        self.count = group.count;
        for &entry in &rules.entries[..rules.len] {
            if entry.domain != domain {
                continue;
            }
            let (Some(writer), Some(reader)) = (
                super::unique(&roles, entry.writer),
                super::unique(&roles, entry.reader),
            ) else {
                continue;
            };
            if group.tasks[writer].state != state::READY
                || group.tasks[reader].state != state::READY
            {
                continue;
            }
            self.edges[self.len] = Binding {
                entry,
                writer,
                reader,
            };
            self.len += 1;
        }
        self.parents = self.links(0);
        self.ancestors = Self::closure(self.parents);
        self.cycles = self.edges().fold(0, |acc, (mask, b)| {
            if self.ancestors[b.writer] & bit(b.reader) != 0 {
                acc | mask
            } else {
                acc
            }
        });
        self.context.enabled = conditional;
        if conditional && self.len != 0 {
            for i in 0..self.len {
                let p = rules.conditions.lookup(self.edges[i].entry, &group.shared);
                self.context.predicted[i] = p;
                match p.kind() {
                    c::REQUIRED => self.context.required |= 1 << i,
                    c::OPTIONAL => self.context.optional |= 1 << i,
                    _ => {}
                }
            }
            if self.context.required | self.context.optional == self.all()
                && self.acyclic(self.context.optional)
            {
                self.context.route = c::HIT;
                self.start(g::DIRECT, self.context.optional);
                return;
            }
        }
        self.discover();
    }
    fn discover(&mut self) {
        let unknown = self.all() & !(self.context.required | self.context.optional);
        // Reuse already resolved inputs while testing a novel one. Never
        // assume a failed prediction still holds when planning the retry.
        let partial = self.context.enabled
            && self.context.route != c::RETRY
            && unknown != 0
            && self.context.optional != 0
            && self.acyclic(self.context.optional);
        if self.len == 0 {
            self.start(g::PLAIN, 0);
        } else if self.context.enabled && (self.cycles == 0 || partial) {
            // Without a cycle there are no alternative cuts. Compare one
            // unclassified edge in both directions with all siblings held.
            let ctx = &self.context;
            let flexible = if partial { ctx.optional } else { 0 };
            let choices = if unknown != 0 {
                unknown
            } else if ctx.optional != 0 {
                ctx.optional
            } else {
                self.all()
            };
            let probe = choices.isolate_lowest_one();
            self.context.probe = probe;
            self.context.flexible = flexible;
            self.cuts[0] = probe | flexible;
            self.cuts[1] = flexible;
            self.cuts_len = 2;
            self.start(g::EXPERIMENT, self.cuts[0]);
        } else if self.cycles == 0 {
            self.start(g::DIRECT, 0);
        } else if self.plan_cuts() {
            self.start(g::EXPERIMENT, self.cuts[0]);
        } else {
            self.status = g::LIMIT;
            self.start(g::PLAIN, 0);
        }
    }
    fn start(&mut self, kind: usize, cut: usize) {
        self.released = cut;
        self.context.reverse = self.context.probe & cut;
        self.edited = false;
        self.trials[self.n] = Trial {
            kind,
            cut,
            ..Trial::EMPTY
        };
        self.n += 1;
    }
    pub fn current(&self) -> usize {
        self.trials[self.n - 1].kind
    }
    pub fn kind(&self, index: usize) -> Reply {
        if index == 0 || index > self.n {
            return Reply::error(err::NOENT);
        }
        Reply::one(self.trials[index - 1].kind)
    }
    // Follow pending dependencies backwards from the policy's actual
    // choice. When a writer is blocked, follow the real lock/RPC owner.
    // Preserve unrelated choices and the caller's explicit prefix.
    pub fn select(&mut self, group: &Group, selected: usize) -> Option<usize> {
        let mut id = selected;
        let mut seen = 0;
        loop {
            if seen & bit(id) != 0 {
                return None;
            }
            seen |= bit(id);
            let mut next = None;
            for (mask, b) in self.edges() {
                if mask & self.context.reverse != 0 && b.writer == id {
                    next = Some(group.path(b.reader).ok()?.0);
                    break;
                }
                if mask & self.released == 0 && b.reader == id {
                    next = Some(group.path(b.writer).ok()?.0);
                    break;
                }
            }
            let Some(parent) = next else {
                break;
            };
            id = parent;
        }
        if id != selected {
            self.trials[self.n - 1].redirects += 1;
        }
        Some(id)
    }
    pub(super) fn observe(&mut self, item: Access, samples: &Samples) -> Option<usize> {
        if !item.write && self.context.reverse != 0 {
            let b = self.edges[self.context.reverse.trailing_zeros() as usize];
            if b.matches_load(item) {
                self.context.reverse = 0;
            }
        }
        if item.write {
            for i in 0..self.len {
                if self.edges[i].matches_store(item) {
                    self.released |= 1 << i;
                }
            }
        } else if self.current() == g::CONTROL
            && !self.edited
            && !samples.overflow
            && samples.len == self.edit + 1
            && samples
                .all()
                .iter()
                .zip(self.reference.all())
                .all(|(a, b)| a.same(*b))
        {
            self.edited = true;
            return Some(self.trials[self.n - 1].value);
        }
        None
    }
    fn winning_cut(&self) -> usize {
        if self.winner == 0 {
            0
        } else {
            self.trials[self.winner - 1].cut
        }
    }
    pub fn condition(&self, action: usize, i: usize) -> Reply {
        let ctx = &self.context;
        if !ctx.enabled {
            return Reply::error(err::NOENT);
        }
        match action {
            c::LAST if i == 0 => Reply::data(
                ctx.route,
                ctx.required,
                ctx.optional,
                ctx.skipped,
                ctx.mask(c::REQUIRED),
                ctx.mask(c::OPTIONAL),
            ),
            c::MATCH if (1..=self.len).contains(&i) => {
                let prev = ctx.predicted[i - 1];
                let new = ctx.learned[i - 1];
                let p = if new.kind() != 0 { new } else { prev };
                let [x, y, z] = p.values;
                Reply::data(prev.kind(), new.kind(), p.tag, x, y, z)
            }
            _ => Reply::error(err::NOENT),
        }
    }
    // Reversed, successful reads show when an order can be relaxed. The
    // other direction requires both a failed early read and a matched
    // one-value control. Publish only after the clean confirmation.
    fn classify(&mut self, trial: Trial, samples: &Samples) {
        self.context.skipped = trial.cut;
        for i in 0..self.len {
            if self.context.flexible & (1 << i) != 0 {
                continue;
            }
            let b = self.edges[i];
            if trial.reversed & (1 << i) != 0 {
                if let Some((j, _)) = b.load(samples) {
                    self.context.learned[i] = Pattern::capture(b, samples, j, c::OPTIONAL);
                }
            } else {
                for t in &self.trials[..self.n] {
                    if t.kind == g::CONTROL && t.proved && t.target == i + 1 {
                        self.context.learned[i] = self.trials[t.source - 1].gate;
                    }
                }
            }
        }
        self.status = if self.context.mask(c::REQUIRED) | self.context.mask(c::OPTIONAL) != 0 {
            g::CLASSIFIED
        } else {
            g::INCONCLUSIVE
        };
    }
    pub fn read(&self, action: usize, i: usize) -> Reply {
        match action {
            g::LAST => Reply::data(
                self.status,
                self.len,
                self.cycles,
                self.cuts_len,
                self.winning_cut(),
                self.retired,
            ),
            g::NODE if (1..=self.count).contains(&i) => {
                let mut children = 0;
                let mut downstream = 0;
                for j in 1..=self.count {
                    if self.parents[j] & bit(i) != 0 {
                        children |= bit(j);
                    }
                    if self.ancestors[j] & bit(i) != 0 {
                        downstream |= bit(j);
                    }
                }
                let after = self.links(self.retired | self.context.skipped);
                Reply::data(
                    self.parents[i],
                    self.ancestors[i],
                    children,
                    downstream,
                    after[i],
                    Self::closure(after)[i],
                )
            }
            g::EDGE if (1..=self.len).contains(&i) => self.edges[i - 1].sites(),
            g::ENTRY if (1..=self.len).contains(&i) => self.edges[i - 1].entry.read(),
            g::TRIAL if (1..=self.n).contains(&i) => {
                let t = self.trials[i - 1];
                Reply::data(t.kind, t.cut, t.verified, t.reversed, t.target, t.redirects)
            }
            g::DETAIL if (1..=self.n).contains(&i) => {
                let t = self.trials[i - 1];
                Reply::data(
                    t.source,
                    t.value,
                    t.expected,
                    t.seq,
                    t.proved as usize,
                    t.stop,
                )
            }
            g::EDGE | g::ENTRY | g::TRIAL | g::DETAIL | g::NODE => Reply::error(err::NOENT),
            _ => Reply::error(err::ARG),
        }
    }
    // A retained edge needs an exact read-from witness. A removed one
    // needs the opposite witness: the read actually preceded that store.
    // A failed reader can stop before its writer has run at all.
    fn inspect(&self, trial: &mut Trial, outcome: Reply, samples: &Samples) {
        if samples.overflow {
            return;
        }
        let mut failures = 0;
        for (mask, b) in self.edges() {
            let Some((index, load)) = b.load(samples) else {
                continue;
            };
            if let Some(write) = samples.source(b.reader, index) {
                if b.matches_store(write) {
                    trial.verified |= mask;
                }
            } else if !samples.data[..index]
                .iter()
                .any(|a| a.write && a.overlaps(load))
            {
                let later = samples.all()[index + 1..]
                    .iter()
                    .find(|a| a.write && a.overlaps(load));
                if later.is_some_and(|w| b.matches_store(*w)) {
                    trial.reversed |= mask;
                }
                if trial.cut & !self.context.flexible & mask != 0
                    && outcome.b == b.reader
                    && matches!(outcome.a, stop::FAULT | stop::MISMATCH)
                    && (later.is_none() || trial.reversed & mask != 0)
                {
                    failures += 1;
                    if self.context.enabled {
                        trial.gate = Pattern::capture(b, samples, index, c::REQUIRED);
                    }
                    trial.target = mask.trailing_zeros() as usize + 1;
                    trial.value = load.value;
                    trial.seq = trial.first + load.step as usize;
                }
            }
        }
        if failures != 1 {
            trial.target = 0;
            trial.value = 0;
            trial.seq = 0;
        }
    }
    fn full(&self, t: Trial) -> bool {
        if t.kind == g::DIRECT && self.context.enabled {
            // An optional edge is free, never an enforced reverse order.
            return t.verified | t.reversed == self.all() && t.reversed & !t.cut == 0;
        }
        let enforced = self.all() ^ t.cut;
        let flexible = self.context.flexible;
        // Only the edge being tested must reverse. Previously optional
        // inputs can still be written before use under the caller's policy.
        (t.verified | t.reversed) == self.all()
            && t.verified & !flexible == enforced
            && t.reversed & !flexible == t.cut & !flexible
    }
    // Every retired edge needs a paired alternative that differs by
    // exactly one exclusion. A timer, missing witness or untested rival
    // means we cannot identify a unique obsolete rule.
    fn has_contrasts(&self) -> bool {
        let cut = self.winning_cut();
        let mut covered = 0;
        for t in &self.trials[self.context.offset..self.context.offset + self.cuts_len] {
            if t.cut == cut {
                continue;
            }
            if t.target == 0 || bit(t.target) & cut != 0 {
                return false;
            }
            let Some((_, load)) = self.edges[t.target - 1].load(&self.reference) else {
                return false;
            };
            if load.value == t.value {
                return false;
            }
            if (cut ^ t.cut).count_ones() == 2 {
                covered |= cut & !t.cut;
            }
        }
        covered == cut & !self.context.flexible
    }
    // Isolate the value hypothesis for each losing exclusion. In an
    // otherwise successful execution substitute only that failed load.
    fn next_control(&mut self) {
        while self.control_at < self.context.offset + self.cuts_len {
            self.control_at += 1;
            if self.control_at == self.winner {
                continue;
            }
            let fail = self.trials[self.control_at - 1];
            let (i, load) = self.edges[fail.target - 1].load(&self.reference).unwrap();
            self.edit = i;
            self.start(g::CONTROL, self.winning_cut());
            let trial = &mut self.trials[self.n - 1];
            trial.source = self.control_at;
            trial.target = fail.target;
            trial.value = fail.value;
            trial.expected = load.value;
            return;
        }
        self.start(g::CONFIRM, self.winning_cut());
    }
    fn confirm_control(&self, t: &mut Trial, samples: &Samples, trace: &Trace) {
        if !self.edited || samples.overflow {
            return;
        }
        let bad = self.trials[t.source - 1];
        let good = self.trials[self.winner - 1];
        t.seq = t.first + samples.data[self.edit].step as usize;
        t.proved = t.stop == bad.stop
            && same_failure(trace, bad.last, t.last)
            && same_prefix(
                trace,
                good.first,
                good.first + self.reference.data[self.edit].step as usize,
                t.first,
                t.seq,
            );
    }
    fn same_run(&self, samples: &Samples, trace: &Trace, t: Trial, digest: [usize; 2]) -> bool {
        let good = self.trials[self.winner - 1];
        digest == self.digest
            && good.stop == t.stop
            && !samples.overflow
            && samples.len == self.reference.len
            && samples
                .all()
                .iter()
                .zip(self.reference.all())
                .all(|(a, b)| a.same(*b))
            && same_prefix(trace, good.first, good.last + 1, t.first, t.last + 1)
    }
    // True requests a rewind and a new trial. Only the final, ordinary
    // unmodified execution can be installed. No diagnostic is committed.
    fn step(
        &mut self,
        out: &mut Reply,
        last: usize,
        samples: &Samples,
        trace: &Trace,
        digest: [usize; 2],
    ) -> bool {
        let mut t = self.trials[self.n - 1];
        if out.e != 0 {
            t.first = last + 1 - out.e;
            t.last = last;
        }
        t.stop = out.a;
        if t.kind == g::CONTROL {
            self.confirm_control(&mut t, samples, trace);
        } else if t.kind != g::PLAIN {
            self.inspect(&mut t, *out, samples);
            if accepted(out.a)
                && (!self.full(t)
                    || (t.kind == g::CONFIRM && !self.same_run(samples, trace, t, digest)))
            {
                out.a = stop::UNAVAILABLE;
            }
            t.stop = out.a;
        }
        self.trials[self.n - 1] = t;
        match t.kind {
            g::DIRECT if accepted(out.a) => {
                self.context.skipped = t.cut;
                self.status = g::APPLIED;
                return false;
            }
            g::DIRECT if self.context.enabled => {
                self.context.route = c::RETRY;
                self.context.offset = self.n;
                self.control_at = self.n;
                self.discover();
            }
            g::DIRECT => {
                self.status = g::REJECTED;
                self.start(g::PLAIN, 0);
            }
            g::EXPERIMENT => {
                if accepted(out.a) {
                    self.passes += 1;
                    if self.winner == 0 {
                        self.winner = self.n;
                        self.reference = *samples;
                        self.digest = digest;
                    }
                }
                let done = self.n - self.context.offset;
                if done < self.cuts_len {
                    self.start(g::EXPERIMENT, self.cuts[done]);
                } else if self.passes == 0 {
                    self.status = g::INCONCLUSIVE;
                    self.start(g::PLAIN, 0);
                } else if self.passes == 2 && self.context.probe != 0 {
                    // The two orders both work. Confirm the real reverse
                    // witness before classifying this dependency optional.
                    self.start(g::CONFIRM, self.winning_cut());
                } else if self.passes > 1 {
                    self.status = g::AMBIGUOUS;
                    self.start(g::CONFIRM, self.winning_cut());
                } else if !self.has_contrasts() {
                    self.status = g::INCONCLUSIVE;
                    self.start(g::CONFIRM, self.winning_cut());
                } else {
                    self.next_control();
                }
            }
            g::CONTROL => {
                if !t.proved {
                    self.status = g::INCONCLUSIVE;
                }
                self.next_control();
            }
            g::CONFIRM if accepted(out.a) => {
                if self.context.enabled {
                    self.context.skipped = t.cut;
                    if self.status == g::EMPTY {
                        self.classify(t, samples);
                    }
                } else if self.status == g::EMPTY {
                    self.retired = t.cut;
                    self.status = g::RETIRED;
                }
                return false;
            }
            g::CONFIRM => {
                self.status = g::INCONCLUSIVE;
                self.start(g::PLAIN, 0);
            }
            _ => return false,
        }
        true
    }
}

impl Binding {
    fn matches_load(self, a: Access) -> bool {
        !a.write
            && a.task as usize == self.reader
            && a.pc == self.entry.pcs as u32
            && a.site() == self.entry.site
    }
    fn load(self, s: &Samples) -> Option<(usize, Access)> {
        let (i, a) = s
            .all()
            .iter()
            .copied()
            .enumerate()
            .find(|(_, a)| self.matches_load(*a))?;
        let repeats = s
            .all()
            .iter()
            .filter(|b| !b.write && a.task == b.task && b.overlaps(a))
            .count();
        (repeats == 1).then_some((i, a))
    }
}

impl Core {
    pub fn build_graph(&mut self, x: [usize; 6], conditional: bool) {
        let (roles, domain) = self.rule_context(x);
        self.graph
            .build(&self.group, &self.rules, roles, domain, conditional);
    }
    pub fn graph_step(&mut self) -> bool {
        let mut digest = [0; 2];
        if accepted(self.run.outcome.a)
            && matches!(self.graph.current(), g::EXPERIMENT | g::CONFIRM)
        {
            let d = self.group.digest(&mut self.vm.pool, &self.history, 0);
            digest = [d.a, d.b];
        }
        let more = self.graph.step(
            &mut self.run.outcome,
            self.group.head,
            &self.samples,
            &self.trace,
            digest,
        );
        let ctx = &self.graph.context;
        if !more && ctx.enabled {
            let table = &mut self.rules.conditions;
            table.calls += 1;
            table.hits += usize::from(ctx.route == c::HIT);
            table.retries += usize::from(ctx.route == c::RETRY);
            for i in 0..self.graph.len {
                if ctx.route == c::RETRY
                    && ctx.predicted[i].kind() != 0
                    && (ctx.learned[i].kind() == 0 || !ctx.learned[i].same_inputs(ctx.predicted[i]))
                {
                    table.forget_pattern(self.graph.edges[i].entry, ctx.predicted[i]);
                }
                if ctx.learned[i].kind() != 0 {
                    table.learn(self.graph.edges[i].entry, ctx.learned[i]);
                }
            }
        }
        if !more && self.graph.retired != 0 {
            for (mask, b) in self.graph.edges() {
                if self.graph.retired & mask != 0 {
                    if let Some(i) = self.rules.entries[..self.rules.len]
                        .iter()
                        .position(|e| *e == b.entry)
                    {
                        self.rules.remove(i);
                    }
                }
            }
        }
        more
    }
}
