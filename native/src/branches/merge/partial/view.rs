//! Snapshot diagnostics use local row numbers. A consumed branch, trace
//! eviction and later reuse of a journal slot cannot change a saved reply.
use super::{Cut, Piece, Slices};
use crate::branches::{
    images::{CONTEXTS, OPERATIONS, PATCHES},
    journal::ENTRIES,
};
use lk::{err, merge as m, Reply};

impl Piece {
    pub(super) const EMPTY: Self = Self {
        key: 0,
        actor: 0,
        event: 0,
        seq: 0,
        tasks: 0,
        status: 0,
        reasons: 0,
        previous: 0,
        cause: 0,
        object: 0,
        root: 0,
        address: 0,
        peers: 0,
        locks: 0,
        sectors: 0,
        ticks: 0,
        outputs: 0,
    };
    pub(super) fn direct(&mut self, why: usize) {
        self.status = m::DIRECT as u8;
        self.reasons |= why as u32;
    }
    pub(super) fn blocked(self) -> bool {
        matches!(self.status as usize, m::DIRECT | m::DEPENDENT)
    }
}

impl Cut {
    pub(super) const EMPTY: Self = Self {
        len: 0,
        refusal: 0,
        pieces: [Piece::EMPTY; ENTRIES],
    };
    pub(super) fn reject(&mut self, why: usize) {
        self.refusal = why;
        for p in &mut self.pieces[..self.len] {
            if p.status as usize != m::SHARED_WORK {
                p.direct(why);
            }
        }
    }
    pub(super) fn depend(&mut self, index: usize, prev: usize, cause: usize, object: usize) {
        let parent = self.pieces[prev];
        let p = &mut self.pieces[index];
        // A real missing producer explains a read better than incidental
        // overlap with the same byte on another tip. Keep both reason bits.
        if p.status as usize == m::DEPENDENT {
            return;
        }
        p.status = m::DEPENDENT as u8;
        p.reasons |= m::DOWNSTREAM as u32;
        p.previous = prev as u16;
        p.cause = cause as u8;
        p.object = object;
        p.root = parent.root;
    }
    fn summary(&self) -> Reply {
        let mut tasks = [0usize; 6];
        let mut kept = 0;
        for p in &self.pieces[..self.len] {
            tasks[p.status as usize] |= p.tasks as usize;
            kept += usize::from(p.status as usize == m::KEPT);
        }
        Reply::data(
            self.len,
            tasks[m::KEPT],
            tasks[m::DIRECT],
            tasks[m::DEPENDENT],
            tasks[m::SHARED_WORK],
            kept,
        )
    }
    fn read(&self, part: usize, j: usize) -> Reply {
        if part == m::CUT {
            return self.summary();
        }
        if j >= self.len {
            return Reply::error(err::NOENT);
        }
        let p = self.pieces[j];
        match part {
            m::PIECE => Reply::data(
                p.status as usize,
                p.actor as usize,
                p.event as usize,
                p.seq,
                p.tasks as usize,
                p.reasons as usize,
            ),
            m::LINK => {
                if !p.blocked() {
                    return Reply::data(m::NO_PARENT, 0, 0, m::NO_PARENT, 0, 0);
                }
                let root = self.pieces[p.root as usize];
                Reply::data(
                    if p.cause == 0 {
                        m::NO_PARENT
                    } else {
                        p.previous as usize
                    },
                    p.cause as usize,
                    p.object,
                    p.root as usize,
                    root.reasons as usize,
                    root.seq,
                )
            }
            m::DETAIL => Reply::data(
                p.address,
                p.peers as usize,
                p.locks as usize,
                p.sectors as usize,
                p.ticks,
                p.outputs as usize,
            ),
            _ => Reply::error(err::ARG),
        }
    }
}

impl Slices {
    pub(in crate::branches::merge) fn read(
        &self,
        part: usize,
        i: usize,
        j: usize,
        n: usize,
    ) -> Reply {
        if part == m::TOTAL {
            let mut totals = [0; 6];
            for cut in &self.cuts[..n] {
                for p in &cut.pieces[..cut.len] {
                    totals[p.status as usize] += 1;
                }
            }
            return Reply::data(
                totals[m::KEPT],
                totals[m::DIRECT],
                totals[m::DEPENDENT],
                totals[m::SHARED_WORK],
                totals[m::OMITTED],
                self.tails,
            );
        }
        if !matches!(part, m::CUT | m::PIECE | m::LINK | m::DETAIL) {
            return Reply::error(err::ARG);
        }
        if i >= n {
            return Reply::error(err::NOENT);
        }
        self.cuts[i].read(part, j)
    }
    pub(in crate::branches::merge) fn limits() -> Reply {
        Reply::data(ENTRIES, OPERATIONS, PATCHES, CONTEXTS, 64, super::CAP)
    }
}
