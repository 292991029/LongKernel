//! One bounded transaction initiated by the controller. Failed paths remain
//! in TRACE. Their task pages, pending outputs, disk writes and dependency
//! changes are discarded. Only the controller can subsequently COMMIT.
use crate::{arch, execute::Request, group::bit, hints::Lookup, trace::Record, Core, HARTS};
use lk::{err, event, graph, guard as g, hint, op, policy, rule, state, stop, Reply, ANY};

// A failed prediction must not take away any of the normal search slots.
// INFER also reserves one post-selection diagnostic. The total
// dispatch bound still leaves room for a RECOVER record.
const TRIES: usize = lk::condition::MAX_TRIES;
const _: () = assert!(TRIES == graph::MAX_TRIES + 1);
const _: () = assert!(TRIES * lk::condition::MAX_STEPS < crate::trace::CAP);
const _: () = assert!((g::PLANS + 1) * hint::MAX_STEPS < crate::trace::CAP);
const _: () = assert!((g::PLANS + 2) * rule::MAX_STEPS < crate::trace::CAP);
const _: () = assert!(graph::MAX_TRIES * graph::MAX_STEPS < crate::trace::CAP);
const _: () = assert!(hint::MAX_STEPS <= g::MAX_STEPS);

pub(crate) fn valid_plan(plan: usize, count: usize) -> bool {
    if !(policy::FIXED..=policy::EDF).contains(&(plan & 255)) {
        return false;
    }
    let mut prefix = plan >> 8;
    while prefix != 0 {
        if !(1..=count).contains(&(prefix & 15)) {
            return false;
        }
        prefix >>= 4;
    }
    true
}

const _: () = assert!(g::PLANS * g::MAX_STEPS < crate::trace::CAP);
const _: () = assert!(g::MAX_STEPS <= crate::parallel::TRIAL_STEPS);

#[derive(Clone, Copy)]
struct Attempt {
    // Outcome follows RUN. Detail indexes the global trace, even for rejected lanes.
    outcome: Reply,
    detail: Reply,
}
impl Attempt {
    const EMPTY: Self = Self {
        outcome: Reply::OK,
        detail: Reply::OK,
    };
}

pub(crate) fn accepted(why: usize) -> bool {
    matches!(why, stop::FINISHED | stop::REACHED)
}

pub struct Guard {
    slot: usize,
    serial: usize,
    started: usize,
    lookup: Option<Lookup>,
    primary: usize,
    infer: bool,
    pub graph: bool,
    probe_winner: usize,
    plans: [usize; TRIES],
    n: usize,
    done: usize,
    steps: usize,
    budget: usize,
    watch: usize,
    expected: usize,
    log: [Attempt; TRIES],
}

impl Guard {
    pub const EMPTY: Self = Self {
        slot: 0,
        serial: 0,
        started: 0,
        lookup: None,
        primary: 0,
        infer: false,
        graph: false,
        probe_winner: 0,
        plans: [0; TRIES],
        n: 0,
        done: 0,
        steps: 0,
        budget: 0,
        watch: 0,
        expected: 0,
        log: [Attempt::EMPTY; TRIES],
    };
    pub fn read(&self, index: usize, part: usize) -> Reply {
        if index == 0 || index > self.done {
            return Reply::error(err::NOENT);
        }
        let a = &self.log[index - 1];
        match part {
            0 => a.outcome,
            1 => a.detail,
            2 if self.infer => Reply::one(if index == 1 && self.primary == 1 {
                rule::CONSTRAINED
            } else if self.probe_winner != 0 && index == self.done {
                rule::PROBE
            } else {
                rule::NORMAL
            }),
            _ => Reply::error(err::ARG),
        }
    }
    fn request(&self, index: usize) -> Request {
        let mut request = Request::guarded(
            self.plans[index],
            self.steps,
            self.budget,
            self.watch,
            self.expected,
        );
        request.infer = self.infer;
        if self.infer && index < self.primary {
            request.trial = rule::CONSTRAINED;
        }
        request
    }
    fn record(
        &mut self,
        outcome: Reply,
        tail: usize,
        hart: usize,
        ready: usize,
        unfinished: usize,
    ) {
        let (first, last) = if outcome.e == 0 {
            (0, 0)
        } else {
            (tail + 1 - outcome.e, tail)
        };
        self.log[self.done] = Attempt {
            outcome,
            detail: Reply::data(self.plans[self.done], first, last, hart, ready, unfinished),
        };
        self.done += 1;
    }
    fn add(&mut self, plan: usize) {
        if plan != 0 && self.n < g::PLANS + self.primary && !self.plans[..self.n].contains(&plan) {
            self.plans[self.n] = plan;
            self.n += 1;
        }
    }
    // An explicit list bypasses this bounded default. Vary the first
    // runnable choice when there are several possible initialisers. With
    // only two actors, change a late choice as well as an early one.
    fn alternatives(&mut self, trace: &crate::trace::Trace) {
        let base = self.plans[self.primary] & 255;
        let mut prefix = base;
        let mut shift = 8;
        let mut first = 0;
        let mut second = 0;
        let mut last = 0;
        let info = self.log[self.primary].detail;
        if info.b != 0 {
            for seq in info.b..=info.c {
                if shift >= usize::BITS {
                    break;
                }
                let rec = trace.read(seq, 0);
                let other = rec.e & !bit(rec.c);
                if other != 0 {
                    let alt = prefix | (((other.trailing_zeros() + 1) as usize) << shift);
                    if first == 0 {
                        first = alt;
                        let remaining = other & (other - 1);
                        if remaining != 0 {
                            second =
                                prefix | (((remaining.trailing_zeros() + 1) as usize) << shift);
                        }
                    }
                    last = alt;
                }
                if rec.f != event::TIMER {
                    prefix |= rec.c << shift;
                    shift += 4;
                }
            }
        }
        // Removing a caller-supplied prefix is itself a different order.
        self.add(base);
        if first == 0 {
            return;
        }
        // Repeating the same alternate actor late and early can spend the
        // entire search on a bystander. Cover distinct choices first.
        if second != 0 {
            self.add(first);
            self.add(second);
        } else {
            // For a value dependency the last choice may be after the
            // offending load (or even after acquiring its lock). Always
            // reserve an early alternative in the inference search.
            if self.infer {
                self.add(first);
            }
            self.add(last);
        }
        self.add(if base == policy::FIXED {
            policy::RR
        } else {
            policy::FIXED
        });
        self.add(first);
        self.add(last);
        self.add(policy::EDF);
        self.add(policy::PI);
    }
}

impl Core {
    pub fn guard_begin(&mut self, x: [usize; 6], op: usize) -> Reply {
        let adaptive = op == op::ADAPT;
        let infer = op == op::INFER;
        let conditional = op == op::CONTEXT;
        let graph = op == op::GRAPH || conditional;
        let [ptr, count, steps, budget, watch, expected] = x;
        let mut n = if adaptive || infer || graph { 1 } else { count };
        if (adaptive && count & !hint::SIMILAR == 0) || ((infer || graph) && count == 0) {
            return Reply::error(err::ARG);
        }
        if !(1..=g::PLANS).contains(&n)
            || !(1..=g::MAX_STEPS).contains(&steps)
            || (adaptive && steps > hint::MAX_STEPS)
            || (infer && steps > rule::MAX_STEPS)
            || (graph && steps > graph::MAX_STEPS)
            || (conditional && steps > lk::condition::MAX_STEPS)
            || budget > 60_000_000
        {
            return Reply::error(err::RANGE);
        }
        let group = &self.group;
        if group.ready() == 0
            || (1..=group.count).any(|tid| group.path(tid) == Err(err::CYCLE))
            || group.tasks[1..=group.count]
                .iter()
                .any(|t| t.state == state::FAULT)
        {
            return Reply::error(err::STATE);
        }
        if watch == 0 && expected != 0 {
            return Reply::error(err::ARG);
        }
        if watch != 0 && watch != ANY {
            let tid = watch & !g::UNTIL_EMIT;
            if !group.valid(tid) {
                return Reply::error(err::NOENT);
            }
            if group.unfinished() & bit(tid) == 0 {
                return Reply::error(err::STATE);
            }
        }
        let mut plans = [0; TRIES];
        if adaptive || infer || graph {
            if !valid_plan(ptr, group.count) {
                return Reply::error(err::ARG);
            }
            plans[0] = ptr;
        } else {
            let mut data = [0u8; g::PLANS * 8];
            if self.vm.read_root(ptr, &mut data[..n * 8]).is_none() {
                return Reply::error(err::RANGE);
            }
            for (i, bytes) in data[..n * 8].as_chunks::<8>().0.iter().enumerate() {
                let plan = usize::from_le_bytes(*bytes);
                if !valid_plan(plan, group.count) || plans[..i].contains(&plan) {
                    return Reply::error(err::ARG);
                }
                plans[i] = plan;
            }
        }
        let started = arch::now();
        let slot = match self
            .versions
            .checkpoint(group, &self.history, &mut self.vm.pool)
        {
            Ok(slot) => slot,
            Err(code) => return Reply::error(code),
        };
        let lookup = adaptive.then(|| self.lookup(x));
        let mut primary = 0;
        if let Some(look) = lookup {
            if look.predicted != 0 {
                plans[1] = look.original;
                plans[0] = look.predicted;
                primary = 1;
                n = 2;
            }
        }
        if infer && self.infer_begin(x) {
            // The constrained trial and the ordinary baseline use the
            // same policy and prefix. Only the dynamic dependency differs.
            plans[1] = ptr;
            primary = 1;
            n = 2;
        }
        self.guard = Guard {
            infer,
            graph,
            primary,
            lookup,
            started,
            slot,
            serial: self.output_serial,
            plans,
            n,
            steps,
            budget: budget * arch::TICKS_PER_US,
            watch,
            expected,
            ..Guard::EMPTY
        };
        if graph {
            self.build_graph(x, conditional);
            self.begin_graph_trial();
        } else {
            self.begin_run(self.guard.request(0));
        }
        Reply::OK
    }

    fn begin_graph_trial(&mut self) {
        let mut req = self.guard.request(0);
        req.trial = self.graph.current();
        req.infer = req.trial != graph::PLAIN;
        self.guard.plans[self.guard.done] = self.guard.plans[0];
        self.begin_run(req);
    }
    // Keep each experimental arm on hart 0 so that old local snapshots,
    // timing budgets and controller-visible hart IDs have the same basis.
    fn next_graph_trial(&mut self) -> bool {
        let more = self.graph_step();
        let passed = accepted(self.run.outcome.a);
        self.guard.record(
            self.run.outcome,
            self.group.head,
            0,
            self.group.ready(),
            self.group.unfinished(),
        );
        if more || !passed {
            self.rewind_guard();
        }
        if more {
            self.begin_graph_trial();
            return true;
        }
        self.guard_end(if passed { self.guard.done } else { 0 });
        false
    }
    /// True resumes a serial alternative. False returns the final status
    /// through the original controller ecall, without any intervening call.
    pub fn guard_next(&mut self) -> bool {
        if self.guard.graph {
            return self.next_graph_trial();
        }
        if self.run.cfg.trial == rule::CONSTRAINED {
            let first = self.group.head + 1 - self.run.outcome.e;
            if accepted(self.run.outcome.a) && !self.rules.validate(&self.samples, first) {
                self.run.outcome.a = stop::UNAVAILABLE;
            }
            self.rules.prediction(accepted(self.run.outcome.a));
        }
        self.guard.record(
            self.run.outcome,
            self.group.head,
            0,
            self.group.ready(),
            self.group.unfinished(),
        );
        if self.run.cfg.trial == rule::PROBE {
            let g = &self.guard;
            let winner = g.probe_winner;
            let bad = g.log[g.primary];
            let trial = g.log[g.done - 1];
            self.rules.confirm(
                &self.trace,
                bad.detail.c,
                g.log[winner - 1].detail.b,
                trial.detail,
                &self.samples,
                bad.outcome.a == trial.outcome.a,
            );
            self.swap_diagnostic();
            self.guard_end(winner);
            return false;
        }
        if accepted(self.run.outcome.a) {
            return self.guard_win(self.guard.done);
        }
        if self.guard.infer && self.guard.done == self.guard.primary + 1 {
            self.rules.failed = self.samples;
        }
        if self.guard.done == self.guard.primary + 1 && self.guard.done == self.guard.n {
            self.guard.alternatives(&self.trace);
        }
        self.rewind_guard();
        if self.guard.done == self.guard.n {
            self.guard_end(0);
            return false;
        }
        // A worker's private trial cannot extend an older local rollback
        // graph. Preserve that graph by executing its retries on hart 0.
        // On a rejected prediction first execute the caller's original
        // plan on hart zero, so the normal search sees its real trace.
        if self.guard.done == self.guard.primary || self.harts == 1 || self.versions.has_local() {
            self.begin_run(self.guard.request(self.guard.done));
            return true;
        }
        let winner = self.guard_parallel();
        self.guard_win(winner)
    }

    fn rewind_guard(&mut self) {
        self.versions.rewind(
            self.guard.slot,
            &mut self.group,
            &mut self.history,
            &mut self.vm.pool,
        );
        self.output_serial = self.guard.serial;
    }
    fn guard_parallel(&mut self) -> usize {
        while self.guard.done < self.guard.n {
            let count = (self.harts - 1).min(self.guard.n - self.guard.done);
            let mut jobs = [Request::EMPTY; HARTS - 1];
            for (i, req) in jobs[..count].iter_mut().enumerate() {
                *req = self.guard.request(self.guard.done + i);
            }
            self.launch(&jobs[..count], false, false);
            let mut chosen = 0;
            for hart in 1..=count {
                let (result, tail, ready, unfinished) = self.log_trial(hart);
                self.guard.record(result, tail, hart, ready, unfinished);
                if chosen == 0 && accepted(result.a) {
                    chosen = self.guard.done;
                }
            }
            if chosen != 0 {
                self.install_trial(self.guard.log[chosen - 1].detail.d);
                self.group.head = self.guard.log[chosen - 1].detail.c;
                return chosen;
            }
        }
        0
    }

    // After choosing a real winner, optionally replay its plan in a
    // disposable copy of the entry state. The accepted group, output
    // sequence and earlier dependency graphs are suspended in the slot.
    fn guard_win(&mut self, winner: usize) -> bool {
        let g = &self.guard;
        if g.infer && winner > g.primary + 1 {
            let bad = g.log[g.primary];
            let good = g.log[winner - 1];
            if self
                .rules
                .propose(bad.outcome, bad.detail.b, &self.samples, good.detail.b)
            {
                let mut req = g.request(winner - 1);
                req.trial = rule::PROBE;
                self.guard.probe_winner = winner;
                self.guard.plans[self.guard.done] = good.detail.a;
                self.guard.n += 1;
                self.swap_diagnostic();
                self.begin_run(req);
                return true;
            }
        }
        self.guard_end(winner);
        false
    }
    fn swap_diagnostic(&mut self) {
        self.versions
            .swap_trial(self.guard.slot, &mut self.group, &mut self.history);
        core::mem::swap(&mut self.output_serial, &mut self.guard.serial);
    }
    fn guard_end(&mut self, winner: usize) {
        self.lanes = 0;
        self.versions
            .release_checkpoint(self.guard.slot, &mut self.vm.pool);
        let g = &self.guard;
        if let Some(look) = g.lookup {
            let base_stop = if g.done > g.primary {
                g.log[g.primary].outcome.a
            } else {
                0
            };
            let selected = if winner == 0 { 0 } else { g.plans[winner - 1] };
            self.hints.finish(look, base_stop, selected);
        }
        if g.infer {
            self.rules.finish(
                if g.done > g.primary { g.primary + 1 } else { 0 },
                if g.probe_winner != 0 { g.done } else { 0 },
            );
        }
        let status = match winner {
            0 => g::EXHAUSTED,
            1 => g::CLEAN,
            _ => {
                let time = self.group.elapsed;
                self.group.head = self.trace.add(Record {
                    event: event::RECOVER,
                    object: winner,
                    peer: g.log[0].detail.c,
                    parent: self.group.head,
                    hart: g.log[winner - 1].detail.d,
                    start: time,
                    end: time,
                    after: self.group.ready(),
                    ..Record::EMPTY
                });
                g::RECOVERED
            }
        };
        let total = g.log[..g.done].iter().map(|r| r.outcome.e).sum();
        self.run.outcome = Reply::data(
            status,
            winner,
            g.done,
            g.log[0].outcome.a,
            total,
            arch::now().wrapping_sub(g.started),
        );
    }
}
