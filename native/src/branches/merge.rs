//! Merge planning and the public diagnostic interface. A successful plan
//! describes one atomic operation on the stopped main line. It holds no
//! frame references, and an APPLY always evaluates current inputs afresh.
mod compare;
mod install;
mod partial;
use super::{
    journal::{Delta, MAIN},
    Table,
};
use crate::{group::Group, Core};
use compare::{Pair, Side};
use lk::{branch as b, err, merge as m, state, Reply};
pub(super) use partial::Slices;

const CAP: usize = b::CAPACITY;
const _: () = assert!(m::MAIN == CAP && CAP == 8);

#[derive(Clone, Copy)]
struct Source {
    id: usize,
    slot: usize,
    head: usize,
    tasks: usize,
    reasons: usize,
    conflicts: usize,
    prior: usize,
    effects: Reply,
}
impl Source {
    const EMPTY: Self = Self {
        id: 0,
        slot: 0,
        head: 0,
        tasks: 0,
        reasons: 0,
        conflicts: 0,
        prior: 0,
        effects: Reply::OK,
    };
    fn tip(self) -> usize {
        1 << self.slot
    }
    fn inspect(&mut self, d: &Delta) {
        let mut read = 0;
        let mut write = 0;
        for w in d.words() {
            read += d.bytes[w].read.count_ones() as usize;
            write += d.bytes[w].write.count_ones() as usize;
        }
        self.tasks = d.tasks;
        self.effects = Reply::data(
            read,
            write,
            d.locks,
            d.contacts,
            d.disk_read as usize,
            d.disk_write as usize,
        );
    }
}

#[derive(Clone, Copy)]
struct Step {
    index: usize,
    tasks: usize,
    outputs: usize,
    ticks: usize,
    head: usize,
}
impl Step {
    const EMPTY: Self = Self {
        index: 0,
        tasks: 0,
        outputs: 0,
        ticks: 0,
        head: 0,
    };
}

#[derive(Clone, Copy)]
struct Plan {
    mask: usize,
    tasks: usize,
    outputs: usize,
    ticks: usize,
    steps: [Step; CAP],
    count: usize,
}
impl Plan {
    const EMPTY: Self = Self {
        mask: 0,
        tasks: 0,
        outputs: 0,
        ticks: 0,
        steps: [Step::EMPTY; CAP],
        count: 0,
    };
    fn score(&self) -> (u32, usize, usize, core::cmp::Reverse<usize>) {
        (
            self.tasks.count_ones(),
            self.outputs,
            self.count,
            core::cmp::Reverse(self.mask),
        )
    }
}

pub(super) struct Report {
    status: usize,
    flags: usize,
    before: usize,
    head: usize,
    reasons: usize,
    count: usize,
    sources: [Source; CAP],
    pairs: [[Pair; CAP + 1]; CAP + 1],
    plan: Plan,
}
impl Report {
    pub(super) const EMPTY: Self = Self {
        status: 0,
        flags: 0,
        before: 0,
        head: 0,
        reasons: 0,
        count: 0,
        sources: [Source::EMPTY; CAP],
        pairs: [[Pair::EMPTY; CAP + 1]; CAP + 1],
        plan: Plan::EMPTY,
    };
    fn summary(&self) -> Reply {
        let p = &self.plan;
        Reply::data(
            self.status,
            p.mask,
            p.tasks,
            p.outputs,
            self.reasons,
            self.head,
        )
    }
    fn read(&self, part: usize, i: usize, j: usize) -> Reply {
        if self.status == 0 {
            return Reply::error(err::NOENT);
        }
        let p = &self.plan;
        match part {
            m::SUMMARY => self.summary(),
            m::PLAN => Reply::data(
                self.count,
                self.flags,
                self.before,
                p.count,
                p.ticks,
                self.count - p.count,
            ),
            m::SOURCE | m::EFFECTS => {
                if i >= self.count {
                    return Reply::error(err::NOENT);
                }
                let s = self.sources[i];
                if part == m::EFFECTS {
                    s.effects
                } else {
                    Reply::data(s.id, s.head, s.tasks, s.reasons, s.conflicts, s.prior)
                }
            }
            m::PAIR | m::EVIDENCE => {
                if i == j {
                    return Reply::error(err::ARG);
                }
                if (i >= self.count && i != m::MAIN) || (j >= self.count && j != m::MAIN) {
                    return Reply::error(err::NOENT);
                }
                self.pairs[i][j].info(part == m::EVIDENCE)
            }
            m::ORDER => {
                if i >= p.count {
                    return Reply::error(err::NOENT);
                }
                let s = p.steps[i];
                Reply::data(
                    self.sources[s.index].id,
                    s.index,
                    s.tasks,
                    s.outputs,
                    s.ticks,
                    s.head,
                )
            }
            _ => Reply::error(err::ARG),
        }
    }

    fn reset(&mut self, before: usize, flags: usize) {
        self.status = 0;
        self.flags = flags;
        self.before = before;
        self.head = before;
        self.reasons = 0;
        self.count = 0;
        self.sources.fill(Source::EMPTY);
        for row in &mut self.pairs {
            row.fill(Pair::EMPTY);
        }
        self.plan = Plan::EMPTY;
    }

    fn collect_slots(
        k: &Core,
        first: usize,
        second: usize,
        flags: usize,
    ) -> Result<([usize; CAP], usize), isize> {
        let tab = &k.branches;
        let list = flags & m::LIST != 0;
        if !list && ((first == 0 && second != 0) || (first != 0 && first == second)) {
            return Err(err::ARG);
        }
        let mut slots = [0usize; CAP];
        let mut count = 0usize;
        if list {
            if !(1..=CAP).contains(&second) {
                return Err(err::RANGE);
            }
            let mut buf = [0u8; 8 * CAP];
            let data = &mut buf[..8 * second];
            k.vm.read_root(first, data).ok_or(err::RANGE)?;
            let mut seen = 0usize;
            for word in data.as_chunks::<8>().0 {
                let id = usize::from_le_bytes(*word);
                let slot = tab.get(id)?;
                if seen & (1 << slot) != 0 {
                    return Err(err::ARG);
                }
                seen |= 1 << slot;
                slots[count] = slot;
                count += 1;
            }
        } else if first == 0 {
            for (i, s) in tab.slots().iter().enumerate() {
                if s.id != 0 {
                    slots[count] = i;
                    count += 1;
                }
            }
        } else {
            slots[0] = tab.get(first)?;
            count = 1;
            if second != 0 {
                slots[1] = tab.get(second)?;
                count = 2;
            }
        }
        Ok((slots, count))
    }

    fn fill_sources(&mut self, tab: &Table, slots: &[usize]) {
        for &i in slots {
            let s = &tab.slots()[i];
            let reasons = if matches!(s.state(), b::FAULT | b::DEADLOCK | b::LIMITED) {
                m::STATE
            } else {
                0
            };
            self.sources[self.count] = Source {
                id: s.id,
                slot: i,
                head: s.group.head,
                reasons,
                ..Source::EMPTY
            };
            self.count += 1;
        }
        self.sources[..self.count].sort_unstable_by_key(|s| s.id);
    }

    fn compare(&mut self, tab: &Table, main: &Group, left: &mut Delta, right: &mut Delta) {
        let journal = tab.journal.as_deref().unwrap();
        let serial = self.flags & m::SERIAL != 0;
        let failed = main.tasks[1..=main.count]
            .iter()
            .any(|t| t.state == state::FAULT)
            || main.deadlocked();
        for i in 0..self.count {
            let row = &mut self.sources[i];
            let g = &tab.slots()[row.slot].group;
            journal.difference_into(row.tip(), MAIN, left);
            journal.difference_into(MAIN, row.tip(), right);
            row.inspect(left);
            let pair = Pair::check(
                Side {
                    tip: row.tip(),
                    group: g,
                    change: left,
                },
                Side {
                    tip: MAIN,
                    group: main,
                    change: right,
                },
                serial,
            );
            self.pairs[i][m::MAIN] = pair;
            self.pairs[m::MAIN][i] = pair.inverse();
            row.reasons |= pair.reasons;
            if failed {
                row.reasons |= m::STATE;
            }
            if g.count != main.count {
                row.reasons |= m::LINEAGE;
            }
            if row.tasks == 0 && row.reasons == 0 {
                row.reasons |= m::NO_WORK;
            }
            self.reasons |= row.reasons;
        }
        for i in 0..self.count {
            for j in i + 1..self.count {
                let a = self.sources[i];
                let b = self.sources[j];
                journal.difference_into(a.tip(), b.tip() | MAIN, left);
                journal.difference_into(b.tip(), a.tip() | MAIN, right);
                let pair = Pair::check(
                    Side {
                        tip: a.tip(),
                        group: &tab.slots()[a.slot].group,
                        change: left,
                    },
                    Side {
                        tip: b.tip(),
                        group: &tab.slots()[b.slot].group,
                        change: right,
                    },
                    serial,
                );
                self.pairs[i][j] = pair;
                self.pairs[j][i] = pair.inverse();
                if pair.reasons != 0 {
                    self.sources[i].conflicts |= 1 << j;
                    self.sources[j].conflicts |= 1 << i;
                    self.reasons |= pair.reasons;
                }
                if pair.direction & m::BEFORE != 0 {
                    self.sources[j].prior |= 1 << i;
                }
                if pair.direction & m::AFTER != 0 {
                    self.sources[i].prior |= 1 << j;
                }
            }
        }
    }

    // Stable topological order. A conflict is local to the requested subset.
    fn schedule(&self, mask: usize) -> Result<Plan, usize> {
        let mut p = Plan {
            mask,
            ..Plan::EMPTY
        };
        let mut left = mask;
        for (i, row) in self.sources[..self.count].iter().enumerate() {
            if mask & (1 << i) != 0 && (row.reasons != 0 || row.conflicts & mask != 0) {
                // Already included in the report.
                return Err(0);
            }
        }
        while left != 0 {
            let i = (0..self.count)
                .find(|&i| left & (1 << i) != 0 && self.sources[i].prior & left == 0)
                .ok_or(m::CYCLE)?;
            p.steps[p.count].index = i;
            p.count += 1;
            left &= !(1 << i);
        }
        Ok(p)
    }

    fn choose(&mut self, k: &Core, scratch_group: &mut Group, scratch_delta: &mut Delta) {
        let all = (1 << self.count) - 1;
        let first = if self.flags & m::BEST != 0 { 1 } else { all };
        for mask in (first..=all).rev() {
            if mask == 0 {
                continue;
            }
            let trial = self.schedule(mask).and_then(|mut p| {
                self.validate(k, &mut p, scratch_group, scratch_delta)?;
                Ok(p)
            });
            match trial {
                // A compatible full set dominates every proper subset.
                Ok(p) if mask == all => {
                    self.plan = p;
                    break;
                }
                Ok(p) if p.score() > self.plan.score() => self.plan = p,
                Err(bits) => self.reasons |= bits,
                _ => {}
            }
        }
        self.status = if self.plan.mask != 0 {
            m::READY
        } else if self.reasons & !m::NO_WORK == 0 {
            m::EMPTY
        } else {
            m::CONFLICT
        };
    }
}

impl Table {
    pub fn merge_info(&self, args: [usize; 6]) -> Reply {
        let [part, i, j, _, _, _] = args;
        if part == m::PARTIAL_LIMITS {
            return Slices::limits();
        }
        let r = self.report.as_deref().unwrap();
        if (m::CUT..=m::TOTAL).contains(&part) {
            if r.status == 0 || r.flags & m::PARTIAL == 0 {
                return Reply::error(err::NOENT);
            }
            return self.slices.as_deref().unwrap().read(part, i, j, r.count);
        }
        r.read(part, i, j)
    }
    pub fn forget_report(&mut self) {
        self.report.as_deref_mut().unwrap().status = 0;
        self.derive.as_deref_mut().unwrap().forget();
    }
}
impl Core {
    pub fn branch_merge(&mut self, x: [usize; 6]) -> Reply {
        let [first, second, flags, _, _, _] = x;
        if flags & !(m::APPLY | m::SERIAL | m::BEST | m::LIST | m::PARTIAL) != 0 {
            return Reply::error(err::ARG);
        }
        let (slots, count) = match Report::collect_slots(self, first, second, flags) {
            Ok(v) => v,
            Err(e) => return Reply::error(e),
        };
        let report = self.branches.report.take().unwrap();
        let slices = self.branches.slices.take().unwrap();
        report.reset(self.group.head, flags);
        report.fill_sources(&self.branches, &slots[..count]);
        let (left, right, scratch_group) = slices.scratch();
        report.compare(&self.branches, &self.group, left, right);
        if flags & m::PARTIAL != 0 {
            slices.choose(self, report);
            if flags & m::APPLY != 0 && report.status == m::READY {
                slices.install(report, self);
            }
        } else {
            report.choose(self, scratch_group, left);
            if flags & m::APPLY != 0 && report.status == m::READY {
                report.install(self, left);
            }
        }
        let result = report.summary();
        self.branches.slices = Some(slices);
        self.branches.report = Some(report);
        result
    }
}
