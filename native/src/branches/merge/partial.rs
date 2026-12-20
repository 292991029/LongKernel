//! Dispatch-level merge. The candidate's timeline supplies causality.
//! Only external work is in the conflict set, so operations in a source
//! are never mistaken for competing edits by two independent branches.
mod flow;
mod install;
mod search;
mod view;

use super::{
    compare::{Pair, Side},
    Delta, Plan, Report, Source, CAP, MAIN,
};
use crate::{
    branches::journal::{Journal, ENTRIES},
    group::Group,
    Core, N,
};
use flow::Flow;
use lk::{branch as b, event, merge as m, state};

#[derive(Clone, Copy)]
struct Piece {
    key: u16,
    actor: u8,
    event: u8,
    seq: usize,
    tasks: u8,
    status: u8,
    reasons: u32,
    previous: u16,
    cause: u8,
    object: usize,
    root: u16,
    address: usize,
    peers: u8,
    locks: u8,
    sectors: u16,
    ticks: usize,
    outputs: u8,
}
struct Cut {
    len: usize,
    refusal: usize,
    pieces: [Piece; ENTRIES],
}
pub(in crate::branches) struct Slices {
    cuts: [Cut; CAP],
    flow: Flow,
    tails: usize,
    blocked: [bool; ENTRIES],
    draft: Draft,
    a: Delta,
    b: Delta,
    seen: [[u8; CAP]; search::MAX],
}
struct Draft {
    group: Group,
    serial: usize,
    plan: Plan,
    accepted: [u16; ENTRIES],
    n: u16,
    advance: usize,
    reasons: usize,
    cuts: usize,
}

impl Draft {
    const EMPTY: Self = Self {
        group: Group::EMPTY,
        serial: 0,
        plan: Plan::EMPTY,
        accepted: [0; ENTRIES],
        n: 0,
        advance: 0,
        reasons: 0,
        cuts: 0,
    };
    fn reset(&mut self, k: &Core) {
        self.group = k.group;
        self.serial = k.output_serial;
        self.plan = Plan::EMPTY;
        self.accepted.fill(0);
        self.n = 0;
        self.advance = 0;
        self.reasons = 0;
        self.cuts = 0;
    }
    fn position(&self, j: &Journal, id: usize) -> u64 {
        if j.entries[id].seen & MAIN != 0 {
            j.images[id].at[m::MAIN]
        } else if self.accepted[id] != 0 {
            (1u64 << 63) | self.accepted[id] as u64
        } else {
            0
        }
    }
    fn outside_into(&self, j: &Journal, tip: usize, d: &mut Delta, summary: &mut Delta) {
        // An earlier, unshared store can be hidden by a later *shared*
        // overwrite. A reader after that common version sees no competing
        // store. Use publication order, not arena slot or trace order.
        d.clear();
        let mut staged = [0u16; ENTRIES];
        for (key, &pos) in self.accepted[..j.len].iter().enumerate() {
            if pos != 0 {
                staged[pos as usize - 1] = key as u16;
            }
        }
        let extra = staged[..self.n as usize].iter().map(|&key| key as usize);
        for key in j.order(MAIN, 0).items().chain(extra) {
            let e = &j.entries[key];
            if e.seen & tip == 0 {
                d.include(&e.delta);
            } else {
                for w in e.delta.words() {
                    d.bytes[w].write &= !e.delta.bytes[w].write;
                }
                if j.images[key].event == event::BLK_WRITE {
                    d.disk_write &= !e.delta.disk_write;
                }
            }
        }
        // Summaries lack a precise publication position. Never hide an
        // unshared summarized store behind a possibly older blind store.
        j.summary_difference_into(MAIN, tip, summary);
        d.include(summary);
    }
    fn score(&self) -> (u32, usize, usize, usize, core::cmp::Reverse<usize>) {
        let (tasks, outputs, count, mask) = self.plan.score();
        (tasks, outputs, self.advance, count, mask)
    }
}

impl Cut {
    fn init(&mut self, j: &Journal, tip: usize, staged: &Draft) {
        self.len = 0;
        self.refusal = 0;
        for key in j.order(tip, MAIN).items() {
            let d = &j.entries[key].delta;
            let im = &j.images[key];
            let status = if staged.accepted[key] != 0 {
                m::SHARED_WORK
            } else {
                m::KEPT
            };
            self.pieces[self.len] = Piece {
                key: key as u16,
                actor: im.actor as u8,
                event: im.event as u8,
                seq: im.seq,
                tasks: d.tasks as u8,
                status: status as u8,
                ticks: d.ticks,
                outputs: d.outputs as u8,
                root: self.len as u16,
                ..Piece::EMPTY
            };
            self.len += 1;
        }
    }

    // Work already on the main line is not in the external delta if the
    // source contains it too. Preserve its position relative to older reads
    // and emissions. This also covers a writer imported by an earlier cut.
    fn common_order(
        &mut self,
        j: &Journal,
        tip: usize,
        staged: &Draft,
        later: &mut Delta,
    ) -> Result<(), usize> {
        later.clear();
        let mut output = u64::MAX;
        let mut row = self.len;
        for key in j.order(tip, 0).items().rev() {
            let e = &j.entries[key];
            if e.seen & MAIN == 0 {
                row -= 1;
            }
            let pos = staged.position(j, key);
            if pos != 0 {
                if e.delta.outputs != 0 {
                    if pos >= output {
                        return Err(m::OUTPUT_ORDER);
                    }
                    output = pos;
                }
                later.include(&e.delta);
                continue;
            }
            let p = &mut self.pieces[row];
            if e.delta.outputs != 0 && output != u64::MAX {
                p.direct(m::OUTPUT_ORDER);
            }
            let late = e.delta.before(later);
            if late.address() != 0 || late.sectors != 0 {
                p.direct(m::STALE_READ);
                p.address = late.address();
                p.sectors = late.sectors;
            }
            if late.overwritten() != 0 {
                p.direct(m::WRITE_WRITE);
                if p.address == 0 || late.overwritten() < p.address {
                    p.address = late.overwritten();
                }
            }
            if late.replaced != 0 {
                p.direct(m::DISK_WRITE);
                p.sectors |= late.replaced;
            }
        }
        Ok(())
    }

    fn classify(
        &mut self,
        k: &Core,
        s: Source,
        staged: &Draft,
        serial: bool,
        other: &mut Delta,
        scratch: &mut Delta,
    ) -> Result<(), usize> {
        let j = k.branches.journal.as_deref().unwrap();
        let tip = s.tip();
        let slot = &k.branches.slots()[s.slot];
        let g = &slot.group;
        if slot.state() == b::LIMITED
            || k.group.deadlocked()
            || k.group.tasks[1..=k.group.count]
                .iter()
                .any(|t| t.state == state::FAULT)
        {
            return Err(m::STATE);
        }
        if s.reasons & m::LINEAGE != 0 {
            return Err(m::LINEAGE);
        }
        if j.summarized(tip) {
            return Err(m::HISTORY);
        }
        self.common_order(j, tip, staged, other)?;
        staged.outside_into(j, tip, other, scratch);
        if other.gap {
            return Err(m::LINEAGE);
        }
        let mut first = true;
        let mut queue = false;
        for p in &mut self.pieces[..self.len] {
            if p.status as usize == m::SHARED_WORK {
                continue;
            }
            let d = &j.entries[p.key as usize].delta;
            if d.gap {
                return Err(m::LINEAGE);
            }
            // A single missing post-image is local. Its complete access
            // masks can still propagate the cut to its consumers.
            if j.images[p.key as usize].lost {
                p.direct(m::HISTORY);
            }
            if matches!(p.event as usize, event::FAULT | event::QUOTA) {
                p.direct(m::STATE);
            }
            let pair = Pair::resources(
                &Side {
                    tip,
                    group: g,
                    change: d,
                },
                &Side {
                    tip: MAIN,
                    group: &staged.group,
                    change: other,
                },
                serial,
                false,
            );
            if pair.reasons != 0 {
                let r = pair.info(false);
                p.direct(r.a);
                if r.c != 0 && (p.address == 0 || r.c < p.address) {
                    p.address = r.c;
                }
                p.peers = r.d as u8;
                p.locks = r.e as u8;
                p.sectors |= r.f as u16;
            }
            // Test the batch as a whole: the second WRITE can inherit a
            // request from the first even when both started from empty.
            if d.queue_seq != 0 && other.queue_seq != 0 {
                if first {
                    queue = other.inherited_queue
                        || d.inherited_queue
                        || staged.group.disk.pending_len != 0
                        || g.disk.pending_len != 0;
                    first = false;
                }
                if queue {
                    p.direct(m::QUEUE);
                }
            }
        }
        Ok(())
    }

    // START is bookkeeping, not independent progress if none of this
    // task's continuations have survived. A standalone START remains valid.
    fn trim_starts(&mut self, j: &Journal) {
        let mut next = [None; N];
        for i in (0..self.len).rev() {
            let p = self.pieces[i];
            if p.actor == 0 {
                continue;
            }
            let t = p.actor as usize - 1;
            if p.event == 0 && p.status as usize == m::KEPT {
                if let Some(child) = next[t] {
                    self.depend(i, child, m::FLOW_START, p.actor as usize);
                }
            }
            if p.event as usize == event::TIMER && p.status as usize == m::KEPT {
                let id = p.key as usize;
                let d = &j.entries[id].delta;
                // Keep independently visible shared writes. Do not turn
                // an uninterrupted, read-only fragment of a rejected
                // operation into a separate task just due to host timing.
                if j.images[id].continued && !d.words().any(|w| d.bytes[w].write != 0) {
                    if let Some(child) = next[t] {
                        self.depend(i, child, m::FLOW_ADVANCE, p.actor as usize);
                    }
                }
            }
            if p.event != 0 {
                next[t] = if self.pieces[i].blocked() {
                    Some(i)
                } else {
                    None
                };
            }
        }
        if !self.pieces[..self.len]
            .iter()
            .any(|p| p.status as usize == m::KEPT && p.tasks != 0)
        {
            for p in &mut self.pieces[..self.len] {
                if p.status as usize == m::KEPT {
                    p.status = m::OMITTED as u8;
                }
            }
        }
    }
}

impl Slices {
    pub(in crate::branches) const EMPTY: Self = Self {
        cuts: [const { Cut::EMPTY }; CAP],
        flow: Flow::EMPTY,
        tails: 0,
        blocked: [false; ENTRIES],
        draft: Draft::EMPTY,
        a: Delta::ZERO,
        b: Delta::ZERO,
        seen: [[0u8; CAP]; search::MAX],
    };
    pub(super) fn scratch(&mut self) -> (&mut Delta, &mut Delta, &mut Group) {
        (&mut self.a, &mut self.b, &mut self.draft.group)
    }

    fn add(&mut self, k: &Core, source: Source, index: usize, serial: bool) -> Result<(), usize> {
        let cut = &mut self.cuts[index];
        let staged = &mut self.draft;
        let j = k.branches.journal.as_deref().unwrap();
        cut.init(j, source.tip(), staged);
        if let Err(reason) = cut.classify(k, source, staged, serial, &mut self.a, &mut self.b) {
            cut.reject(reason);
            staged.reasons |= reason;
            staged.cuts += 1;
            return Ok(());
        }
        self.flow.reset(staged.group.disk.pending_len);
        // Walk the source timeline, including work already credited.
        // A blind overwrite shared with MAIN or with a previous source
        // still supersedes an earlier rejected producer in this timeline.
        let mut row = 0;
        for key in j.order(source.tip(), 0).items() {
            if j.entries[key].seen & MAIN != 0 {
                self.flow.included(j, key);
                continue;
            }
            let i = row;
            row += 1;
            let p = &mut cut.pieces[i];
            if p.status as usize == m::SHARED_WORK {
                self.flow.included(j, key);
                continue;
            }
            if self.blocked[p.key as usize] {
                p.direct(m::DEADLOCK);
            }
            self.flow.visit(j, cut, i);
        }
        cut.trim_starts(j);
        for p in &cut.pieces[..cut.len] {
            if p.blocked() {
                staged.reasons |= p.reasons as usize;
                staged.cuts += 1;
            }
        }
        staged.append(j, cut, index)
    }

    fn trial(&mut self, k: &Core, r: &Report, order: search::Order) -> Result<(), usize> {
        let serial = r.flags & m::SERIAL != 0;
        self.draft.reset(k);
        for &index in &order[..r.count] {
            let i = index as usize;
            self.add(k, r.sources[i], i, serial)?;
        }
        k.trace
            .sequence
            .checked_add(self.draft.plan.count)
            .ok_or(m::OVERFLOW)?;
        Ok(())
    }

    fn evaluate(&mut self, k: &Core, r: &Report, order: search::Order) -> Result<(), usize> {
        self.blocked.fill(false);
        for _ in 0..=N {
            self.trial(k, r, order)?;
            if !self.draft.group.deadlocked() {
                return Ok(());
            }
            // Prefer an edge of the actual wait cycle, then a passive
            // waiter. Undoing the EXIT of a healthy job would merely leave
            // it ready to exit again, masking the same deadlock.
            let g = &self.draft.group;
            let mut passive = None;
            let mut start = None;
            let mut cycle = None;
            for step in self.draft.plan.steps[..self.draft.plan.count].iter().rev() {
                let cut = &self.cuts[step.index];
                for p in cut.pieces[..cut.len].iter().rev() {
                    if p.status as usize != m::KEPT || p.actor == 0 {
                        continue;
                    }
                    let tid = p.actor as usize;
                    let key = p.key as usize;
                    let current = g.tasks[tid].state;
                    match (p.event as usize, current) {
                        (0, _) => {
                            start.get_or_insert(key);
                            continue;
                        }
                        (event::RECV, state::RECV)
                        | (event::WAIT, state::BLOCKED)
                        | (event::CALL, state::SEND | state::REPLY) => {}
                        _ => continue,
                    }
                    passive.get_or_insert(key);
                    let mut peer = tid;
                    for _ in 0..g.count {
                        peer = g.waiting_for(peer);
                        if peer == 0 {
                            break;
                        }
                        if peer == tid {
                            cycle.get_or_insert(key);
                            break;
                        }
                    }
                }
            }
            let key = cycle.or(passive).or(start).ok_or(m::DEADLOCK)?;
            self.blocked[key] = true;
        }
        Err(m::DEADLOCK)
    }

    pub(super) fn choose(&mut self, k: &Core, r: &mut Report) {
        self.tails = 0;
        for c in &mut self.cuts[..r.count] {
            c.len = 0;
            c.refusal = 0;
        }
        if r.count == 0 {
            r.status = m::EMPTY;
            return;
        }
        let mut n = 0;
        let mut best = None;
        let mut final_order = None;
        let mut failed = 0;
        let mut winning_reasons = 0;
        for attempt in 0..search::trials(k, r) {
            let (order, cycle) = search::order(r, attempt);
            if attempt == 0 {
                r.reasons |= cycle;
            }
            if self.seen[..n].contains(&order) {
                continue;
            }
            self.seen[n] = order;
            n += 1;
            match self.evaluate(k, r, order) {
                Ok(()) => {
                    let score = self.draft.score();
                    let cuts = self.draft.cuts;
                    if best.is_none_or(|(_, s)| score > s) {
                        best = Some((order, score));
                        r.plan = self.draft.plan;
                        winning_reasons = self.draft.reasons;
                    }
                    final_order = Some(order);
                    if cuts == 0 {
                        break;
                    }
                }
                Err(bits) => {
                    failed |= bits;
                    final_order = None;
                }
            }
        }
        let Some((order, _)) = best else {
            r.status = m::CONFLICT;
            r.reasons |= failed;
            self.draft.reset(k);
            for (s, cut) in r.sources[..r.count].iter_mut().zip(&mut self.cuts) {
                cut.init(k.branches.journal.as_deref().unwrap(), s.tip(), &self.draft);
                cut.reject(failed);
                s.reasons |= failed;
            }
            return;
        };
        // Search uses one bounded scratch ledger. Reproduce the winning
        // ledger once for querying and for the no-fail materialization pass.
        if final_order != Some(order) {
            self.evaluate(k, r, order).unwrap();
            r.plan = self.draft.plan;
        }
        r.reasons |= winning_reasons;
        for (s, c) in r.sources[..r.count].iter_mut().zip(&self.cuts) {
            s.reasons |= c.refusal;
            let mut kept = 0;
            let mut rejected = 0;
            for p in &c.pieces[..c.len] {
                if p.status as usize == m::KEPT {
                    kept |= p.tasks as usize;
                } else if p.blocked() {
                    rejected |= p.tasks as usize;
                    s.reasons |= p.reasons as usize;
                }
            }
            self.tails |= kept & rejected;
        }
        r.status = if r.plan.mask != 0 {
            m::READY
        } else if r.reasons & !m::NO_WORK == 0 {
            m::EMPTY
        } else {
            m::CONFLICT
        };
    }
}
