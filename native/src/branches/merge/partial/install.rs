//! Dry-run all metadata and queue transitions on borrowed values. The
//! commit pass consumes only already validated post-images. No guest code,
//! device I/O, system calls or speculative task scheduling in this path.
use super::super::{Report, Step};
use super::{Cut, Draft, Slices};
use crate::{
    branches::{
        images::Effect,
        journal::{Journal, MAIN},
    },
    disk::MAX_PENDING,
    group::Group,
    trace::Record,
    versions::Versions,
    Core,
};
use lk::{event, merge as m};

fn metadata(g: &mut Group, serial: &mut usize, j: &Journal, id: usize) -> Result<(), usize> {
    let image = &j.images[id];
    let d = &j.entries[id].delta;
    g.elapsed = g.elapsed.checked_add(d.ticks).ok_or(m::OVERFLOW)?;
    if !d.ran {
        if image.actor != 0 && g.start(image.actor).code != 0 {
            return Err(m::LINEAGE);
        }
        return Ok(());
    }
    let mut added = 0;
    let mut mask = 0;
    for saved in j.data.contexts(image) {
        let tid = saved.tid;
        let old = &mut g.tasks[tid];
        let mut t = saved.task.into_task(old.pages);
        if t.image != old.image || t.launch != old.launch || t.nout < old.nout {
            return Err(m::LINEAGE);
        }
        for i in 0..old.nout {
            let r = old.pending[i];
            if (r.tag, r.value) != (t.pending[i].tag, t.pending[i].value) {
                return Err(m::LINEAGE);
            }
            t.pending[i].serial = r.serial;
        }
        for item in &mut t.pending[old.nout..t.nout] {
            *serial = serial.checked_add(1).ok_or(m::OVERFLOW)?;
            item.serial = *serial;
            added += 1;
        }
        mask |= crate::group::bit(tid);
        *old = t;
        g.vc[tid] = saved.vc;
    }
    if added != d.outputs || mask != d.tasks {
        return Err(m::LINEAGE);
    }
    if d.locks != 0 {
        let Effect::Locks { owners, clocks } = &image.effect else {
            return Err(m::LINEAGE);
        };
        let mut locks = d.locks;
        while locks != 0 {
            let i = locks.trailing_zeros() as usize;
            locks &= locks - 1;
            g.owners[i] = owners[i] as usize;
            g.lock_vc[i] = clocks[i];
        }
    }
    g.cursor = image.actor % crate::N + 1;
    g.lr_owner = 0;
    Ok(())
}

impl Draft {
    pub(super) fn append(&mut self, j: &Journal, cut: &Cut, index: usize) -> Result<(), usize> {
        let mut step = Step {
            index,
            ..Step::EMPTY
        };
        let mut any = false;
        for p in &cut.pieces[..cut.len] {
            if p.status as usize != m::KEPT {
                continue;
            }
            let id = p.key as usize;
            let d = &j.entries[id].delta;
            let im = &j.images[id];
            let pending = &mut self.group.disk.pending_len;
            if d.queue_full && *pending as usize != MAX_PENDING {
                return Err(m::QUEUE);
            }
            match im.event {
                event::BLK_WRITE => {
                    if !matches!(im.effect, Effect::Write(_)) {
                        return Err(m::LINEAGE);
                    }
                    if *pending as usize >= MAX_PENDING || *pending + 1 != im.pending {
                        return Err(m::QUEUE);
                    }
                    *pending += 1;
                }
                event::BLK_FLUSH => {
                    if *pending as usize != im.object {
                        return Err(m::QUEUE);
                    }
                    *pending = 0;
                }
                _ => {}
            }
            metadata(&mut self.group, &mut self.serial, j, id)?;
            step.ticks = step.ticks.checked_add(d.ticks).ok_or(m::OVERFLOW)?;
            step.outputs += d.outputs;
            step.tasks |= d.tasks;
            self.n += 1;
            self.accepted[id] = self.n;
            any |= d.tasks != 0;
            if d.ran && !matches!(im.event, event::TIMER | event::LIMIT) {
                self.advance += 1;
            }
        }
        if !any {
            return Ok(());
        }
        let plan = &mut self.plan;
        plan.mask |= 1 << index;
        plan.tasks |= step.tasks;
        plan.outputs += step.outputs;
        plan.ticks = plan.ticks.checked_add(step.ticks).ok_or(m::OVERFLOW)?;
        plan.steps[plan.count] = step;
        plan.count += 1;
        Ok(())
    }
}

impl Core {
    fn materialize(&mut self, key: usize) {
        let j = self.branches.journal.as_deref().unwrap();
        let im = &j.images[key];
        let d = &j.entries[key].delta;
        if d.ran {
            let g = &mut self.group;
            j.data
                .write_private(im, &mut self.vm.pool, &mut g.tasks[im.actor].pages);
            // Rebuild the ordinary race history and acquire/release clocks
            // for just these accesses. They may share one 64-bit shadow word
            // with both discarded and already committed operations.
            let mut scratch = Versions::EMPTY;
            for op in j.data.accesses(im) {
                let a = op.access();
                if a.write {
                    self.vm
                        .write_shared_bytes(&mut g.shared, a.offset, &op.value[..a.width]);
                }
                for w in a.offset / 8..=(a.offset + a.width - 1) / 8 {
                    self.history
                        .observe(&mut self.vm.pool, g, &mut scratch, im.actor, w, a);
                }
            }
            if let Effect::Write(sector) = &im.effect {
                g.disk.write(&mut self.vm.pool, im.object, sector).unwrap();
            } else if im.event == event::BLK_FLUSH {
                g.disk.flush(&mut self.vm.pool);
            }
        }
        metadata(&mut self.group, &mut self.output_serial, j, key).unwrap();
        self.branches.book().accept(key);
    }
}

impl Slices {
    pub(in crate::branches::merge) fn install(&self, report: &mut Report, k: &mut Core) {
        let mut used = 0;
        for step in &mut report.plan.steps[..report.plan.count] {
            let row = report.sources[step.index];
            let cut = &self.cuts[step.index];
            let start = k.group.elapsed;
            for p in &cut.pieces[..cut.len] {
                if p.status as usize == m::KEPT {
                    k.materialize(p.key as usize);
                }
            }
            used |= row.tip();
            let g = &mut k.group;
            g.lr_owner = 0;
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
        // Only the accepted entries acquired the MAIN bit. In particular,
        // a surviving child must not mistake a discarded write for shared work.
        let tab = &mut k.branches;
        tab.book().rewrite(MAIN, used, MAIN);
        for step in &report.plan.steps[..report.plan.count] {
            tab.slots_mut()[report.sources[step.index].slot].release(&mut k.vm.pool);
            tab.len -= 1;
        }
        k.versions.invalidate_local();
        k.lanes = 0;
        report.status = m::APPLIED;
        report.head = k.group.head;
    }
}
