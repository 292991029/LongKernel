//! Compare only observations on opposite sides of a fork. An anti-dependency
//! points from the reader of the common version to its prospective writer.
use super::super::journal::{Delta, MAIN};
use crate::{
    group::{Group, OUT},
    N,
};

pub(super) struct Side<'a> {
    pub tip: usize,
    pub group: &'a Group,
    pub change: &'a Delta,
}

// A message's identity is its task and position, not its branch-local
// serial. Common messages must have the same relative order. Any earlier
// unique messages have to arrive before the tip containing that prefix.
fn output_order(left: &Group, right: &Group) -> (usize, bool) {
    let mut common = [(0usize, 0usize); N * OUT];
    let mut n = 0;
    let mut first = (usize::MAX, usize::MAX);
    let mut last = (0, 0);
    for tid in 1..=left.count.min(right.count) {
        let a = &left.tasks[tid];
        let b = &right.tasks[tid];
        let shared = a.nout.min(b.nout);
        for i in 0..shared {
            let x = a.pending[i];
            let y = b.pending[i];
            if (x.value, x.tag) != (y.value, y.tag) {
                return (0, true);
            }
            common[n] = (x.serial, y.serial);
            last.0 = last.0.max(x.serial);
            last.1 = last.1.max(y.serial);
            n += 1;
        }
        if a.nout > shared {
            first.0 = first.0.min(a.pending[shared].serial);
        }
        if b.nout > shared {
            first.1 = first.1.min(b.pending[shared].serial);
        }
    }
    common[..n].sort_unstable_by_key(|c| c.0);
    let reversed = common[..n].windows(2).any(|p| p[0].1 >= p[1].1);
    let mut order = 0;
    if first.0 < last.0 {
        order |= m::BEFORE;
    }
    if first.1 < last.1 {
        order |= m::AFTER;
    }
    (order, reversed)
}

use lk::{merge as m, Reply, SHARED};

#[derive(Clone, Copy)]
pub(super) struct Pair {
    pub reasons: usize,
    pub direction: usize,
    tasks: usize,
    locks: usize,
    ww: usize,
    rw: usize,
    wr: usize,
    disk_ww: u16,
    disk_rw: u16,
    disk_wr: u16,
}

fn first(old: &mut usize, w: usize, mask: u8) {
    if mask != 0 {
        let addr = SHARED + w * 8 + mask.trailing_zeros() as usize;
        if *old == 0 || addr < *old {
            *old = addr;
        }
    }
}

impl Pair {
    pub const EMPTY: Self = Self {
        reasons: 0,
        direction: 0,
        tasks: 0,
        locks: 0,
        ww: 0,
        rw: 0,
        wr: 0,
        disk_ww: 0,
        disk_rw: 0,
        disk_wr: 0,
    };
    pub fn check(a: Side<'_>, b: Side<'_>, serial: bool) -> Self {
        let against_main = b.tip == MAIN;
        let mut out = Self::resources(&a, &b, serial, true);
        if out.reasons & m::LINEAGE != 0 {
            return out;
        }
        if out.reasons & (m::TASK | m::IPC) == 0 {
            let (order, reversed) = output_order(a.group, b.group);
            out.direction |= order;
            if reversed
                || (against_main && order & m::BEFORE != 0)
                || (order != 0 && out.direction == m::BEFORE | m::AFTER)
            {
                out.reasons |= m::OUTPUT_ORDER;
            }
        }
        if out.direction == m::BEFORE | m::AFTER {
            out.reasons |= m::CYCLE;
        }
        out
    }

    pub fn resources(a: &Side<'_>, b: &Side<'_>, serial: bool, whole: bool) -> Self {
        let against_main = b.tip == MAIN;
        let open_queue = a.group.disk.pending_len | b.group.disk.pending_len != 0;
        let (left, right) = (a.change, b.change);
        let mut out = Self::EMPTY;
        if left.gap || right.gap {
            out.reasons = m::LINEAGE;
            return out;
        }
        out.tasks = left.tasks & right.tasks;
        if out.tasks != 0 {
            out.reasons |= m::TASK;
        }
        let contacts =
            (left.contacts & (right.tasks | right.contacts)) | (right.contacts & left.tasks);
        if contacts != 0 {
            out.reasons |= m::IPC;
            out.tasks |= contacts;
        }
        let affected = (left.ranks & (right.tasks | right.contacts))
            | (right.ranks & (left.tasks | left.contacts));
        if affected != 0 {
            out.reasons |= m::RANK;
            out.tasks |= affected;
        }
        out.locks = left.locks & right.locks;
        if out.locks != 0 {
            out.reasons |= m::LOCK;
        }
        if (left.observed && (right.tasks != 0 || right.ticks != 0))
            || (whole && right.observed && left.tasks != 0)
        {
            out.reasons |= m::OBSERVED;
        }
        // A queue is visible through the return value of every WRITE and
        // FLUSH. Independent closed batches from an empty queue can join.
        // A read-only FULL observation can share an inherited full queue
        // with other observers. It cannot follow a divergent flush that
        // made space. A completed main-line observation precedes new work.
        let conflict = match (left.queue_seq != 0, right.queue_seq != 0) {
            (true, true) => open_queue || left.inherited_queue || right.inherited_queue,
            (false, true) => {
                left.queue_full && b.group.disk.pending_len as usize != crate::disk::MAX_PENDING
            }
            (true, false) => {
                !against_main
                    && right.queue_full
                    && a.group.disk.pending_len as usize != crate::disk::MAX_PENDING
            }
            (false, false) => false,
        };
        if whole && conflict {
            out.reasons |= m::QUEUE;
        }
        // A whole-side projection is not evidence about every one of
        // its pieces. Dispatch-level joins check common_order directly.
        if whole {
            let left_late = left.later(b.tip);
            let right_late = right.later(a.tip);
            if against_main {
                out.ww = left_late.overwritten();
                out.disk_ww = left_late.replaced;
            } else {
                // An earlier writer can precede a tip containing only
                // the replacement. The reverse would resurrect old data.
                if left_late.overwritten() != 0 || left_late.replaced != 0 {
                    out.direction |= m::BEFORE;
                }
                if right_late.overwritten() != 0 || right_late.replaced != 0 {
                    out.direction |= m::AFTER;
                }
            }
            out.rw = left_late.address();
            out.wr = right_late.address();
            out.disk_rw = left_late.sectors;
            out.disk_wr = right_late.sectors;
        }
        for w in left.words() {
            let a = left.bytes[w];
            let b = right.bytes[w];
            first(&mut out.ww, w, a.write & b.write);
            first(&mut out.rw, w, a.read & b.write);
            first(&mut out.wr, w, a.write & b.read);
        }
        out.disk_ww |= left.disk_write & right.disk_write;
        out.disk_rw |= left.disk_read & right.disk_write;
        out.disk_wr |= left.disk_write & right.disk_read;
        if out.ww != 0 {
            out.reasons |= m::WRITE_WRITE;
        }
        if out.disk_ww != 0 {
            out.reasons |= m::DISK_WRITE;
        }
        if out.rw != 0 || out.disk_rw != 0 {
            out.direction |= m::BEFORE;
        }
        if out.wr != 0 || out.disk_wr != 0 {
            out.direction |= m::AFTER;
        }
        if !serial {
            if out.rw != 0 || out.wr != 0 {
                out.reasons |= m::READ_WRITE;
            }
            if out.disk_rw | out.disk_wr != 0 {
                out.reasons |= m::DISK_READ;
            }
        }
        // Never put an old observation ahead of already executed main work.
        if against_main && out.direction & m::BEFORE != 0 {
            out.reasons |= m::STALE_READ;
        }
        out
    }
    pub fn inverse(self) -> Self {
        Self {
            direction: ((self.direction & m::BEFORE) << 1) | ((self.direction & m::AFTER) >> 1),
            rw: self.wr,
            wr: self.rw,
            disk_rw: self.disk_wr,
            disk_wr: self.disk_rw,
            ..self
        }
    }
    pub fn info(self, evidence: bool) -> Reply {
        if evidence {
            Reply::data(
                self.ww,
                self.rw,
                self.wr,
                self.disk_ww as usize,
                self.disk_rw as usize,
                self.disk_wr as usize,
            )
        } else {
            let first = [self.ww, self.rw, self.wr]
                .into_iter()
                .filter(|&a| a != 0)
                .min()
                .unwrap_or(0);
            Reply::data(
                self.reasons,
                self.direction,
                first,
                self.tasks,
                self.locks,
                (self.disk_ww | self.disk_rw | self.disk_wr) as usize,
            )
        }
    }
}
