//! No page ownership changes until the entire plan passes validation.
//! A common prefix contributes messages, CPU time and writes only once.
use super::{Delta, Plan, Report, MAIN};
use crate::{
    group::{bit, Group, LOCKS, OUT},
    memory::Vm,
    trace::Record,
    Core, N,
};
use lk::{event, merge as m};

fn locks(dst: &mut Group, source: &Group, mask: usize) {
    for i in 0..LOCKS {
        if mask & (1 << i) != 0 {
            dst.owners[i] = source.owners[i];
            dst.lock_vc[i] = source.lock_vc[i];
        }
    }
}

impl Report {
    // This is a borrowed view of task states, never a retained Group.
    // Check the merged wait graph, output prefixes and all counter arithmetic
    // before mutating either the main line or a single input handle.
    pub(super) fn validate(
        &self,
        k: &Core,
        p: &mut Plan,
        g: &mut Group,
        d: &mut Delta,
    ) -> Result<(), usize> {
        let tab = &k.branches;
        let journal = tab.journal.as_deref().unwrap();
        *g = k.group;
        let mut seen = MAIN;
        for step in &mut p.steps[..p.count] {
            let row = self.sources[step.index];
            journal.difference_into(row.tip(), seen, d);
            let other = &tab.slots()[row.slot].group;
            seen |= row.tip();
            step.tasks = d.tasks;
            step.ticks = d.ticks;
            p.tasks |= d.tasks;
            p.ticks = p.ticks.checked_add(d.ticks).ok_or(m::OVERFLOW)?;
            for tid in 1..=g.count {
                if d.tasks & bit(tid) == 0 {
                    continue;
                }
                let old = &g.tasks[tid];
                let t = &other.tasks[tid];
                if t.nout < old.nout || t.image != old.image || t.launch != old.launch {
                    return Err(m::LINEAGE);
                }
                for (a, b) in old.pending[..old.nout].iter().zip(&t.pending) {
                    if (a.value, a.tag) != (b.value, b.tag) {
                        return Err(m::LINEAGE);
                    }
                }
                step.outputs += t.nout - old.nout;
                g.tasks[tid] = *t;
            }
            if d.outputs != step.outputs {
                return Err(m::LINEAGE);
            }
            p.outputs += step.outputs;
            locks(g, other, d.locks);
        }
        k.output_serial.checked_add(p.outputs).ok_or(m::OVERFLOW)?;
        k.group.elapsed.checked_add(p.ticks).ok_or(m::OVERFLOW)?;
        k.trace.sequence.checked_add(p.count).ok_or(m::OVERFLOW)?;
        if g.deadlocked() {
            return Err(m::DEADLOCK);
        }
        Ok(())
    }

    pub(super) fn install(&mut self, k: &mut Core, d: &mut Delta) {
        let mut seen = MAIN;
        for step in &mut self.plan.steps[..self.plan.count] {
            let row = self.sources[step.index];
            k.branches
                .journal
                .as_deref()
                .unwrap()
                .difference_into(row.tip(), seen, d);
            k.branches.book().append_order(seen, row.tip());
            seen |= row.tip();
            if self.flags & m::SERIAL != 0 {
                k.branches
                    .book()
                    .remember_order(seen & !row.tip(), row.tip());
            }
            let start = k.group.elapsed;
            k.import_changes(row.slot, d);
            let g = &mut k.group;
            g.head = k.trace.add(Record {
                parent: g.head,
                branch: row.id,
                object: row.id,
                peer: row.head,
                event: event::BRANCH_MERGE,
                chain: step.tasks,
                after: g.ready(),
                start,
                end: g.elapsed,
                ..Record::EMPTY
            });
            step.head = g.head;
        }
        let tab = &mut k.branches;
        tab.book().rewrite(seen, seen & !MAIN, MAIN);
        for step in &self.plan.steps[..self.plan.count] {
            tab.slots_mut()[self.sources[step.index].slot].release(&mut k.vm.pool);
            tab.len -= 1;
        }
        // A single-path local rollback log cannot describe a joined DAG.
        // Full marks are still valid, including their ancestry membership.
        k.versions.invalidate_local();
        k.lanes = 0;
        self.status = m::APPLIED;
        self.head = k.group.head;
    }
}

impl Core {
    fn import_changes(&mut self, slot: usize, d: &Delta) {
        let src = &self.branches.slots()[slot];
        let other = &src.group;
        let dst = &mut self.group;
        // Retain inherited serials, then rebase only new records, preserving
        // the source's order across different producers.
        let mut order = [(0usize, 0usize, 0usize); N * OUT];
        let mut len = 0;
        for tid in 1..=dst.count {
            if d.tasks & bit(tid) == 0 {
                continue;
            }
            let old = &mut dst.tasks[tid];
            let mut t = other.tasks[tid];
            for i in 0..old.nout {
                t.pending[i].serial = old.pending[i].serial;
            }
            for (i, item) in t.pending[..t.nout].iter().enumerate().skip(old.nout) {
                order[len] = (item.serial, tid, i);
                len += 1;
            }
            t.pages.retain(&mut self.vm.pool);
            old.pages.release(&mut self.vm.pool);
            *old = t;
            dst.vc[tid] = other.vc[tid];
        }
        order[..len].sort_unstable_by_key(|o| o.0);
        for &(_, tid, i) in &order[..len] {
            self.output_serial += 1;
            dst.tasks[tid].pending[i].serial = self.output_serial;
        }
        locks(dst, other, d.locks);
        for w in d.words() {
            let mask = d.bytes[w].write;
            if mask != 0 {
                let mut bytes = [0u8; 8];
                Vm::read_shared_bytes(&other.shared, w * 8, &mut bytes);
                if mask != u8::MAX {
                    let mut keep = [0u8; 8];
                    Vm::read_shared_bytes(&dst.shared, w * 8, &mut keep);
                    for i in 0..8 {
                        if mask & (1 << i) == 0 {
                            bytes[i] = keep[i];
                        }
                    }
                }
                self.vm.write_shared_bytes(&mut dst.shared, w * 8, &bytes);
            }
            self.history
                .restore_word(&mut self.vm.pool, &src.history, w, d.tasks, mask);
        }
        dst.disk.merge_from(
            &mut self.vm.pool,
            &other.disk,
            d.disk_write,
            d.queue_seq != 0,
        );
        if d.ran {
            dst.cursor = other.cursor;
        }
        dst.lr_owner = 0;
        dst.elapsed += d.ticks;
    }
}
