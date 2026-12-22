//! Forward dependency propagation in a source's actual execution order.
//! Each nonzero tag is one plus the row that removed the current producer.
//! A blind store replaces the tag. A read before a later store never sees it.
use super::Cut;
use crate::{branches::journal::Journal, disk::DISK_BLOCKS, group::LOCKS, memory::PAGE, N};
use lk::{event, merge as m, SHARED, SHARED_PAGES};

const BYTES: usize = PAGE * SHARED_PAGES;

pub(super) struct Flow {
    tasks: [u16; N],
    locks: [u16; LOCKS],
    contacts: [u16; N],
    shared: [u16; BYTES],
    shared_gen: [u16; BYTES],
    gen: u16,
    disk: [u16; DISK_BLOCKS],
    queue: u16,
    prior: u16,
    pending: u8,
}

impl Flow {
    pub const EMPTY: Self = Self {
        tasks: [0; N],
        locks: [0; LOCKS],
        contacts: [0; N],
        shared: [0; BYTES],
        shared_gen: [0; BYTES],
        gen: 0,
        disk: [0; DISK_BLOCKS],
        queue: 0,
        prior: 0,
        pending: 0,
    };
    #[inline]
    fn shared_tag(&self, byte: usize) -> u16 {
        if self.shared_gen[byte] == self.gen {
            self.shared[byte]
        } else {
            0
        }
    }
    #[inline]
    fn set_shared(&mut self, byte: usize, tag: u16) {
        self.shared_gen[byte] = self.gen;
        self.shared[byte] = tag;
    }
    pub fn reset(&mut self, pending: u8) {
        self.tasks.fill(0);
        self.locks.fill(0);
        self.contacts.fill(0);
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            self.shared_gen.fill(0);
            self.gen = 1;
        }
        self.disk.fill(0);
        self.queue = 0;
        self.prior = 0;
        self.pending = pending;
    }
    fn witness(&self, tag: u16, cut: &mut Cut, i: usize, cause: usize, object: usize) {
        if tag != 0 {
            cut.depend(i, tag as usize - 1, cause, object);
        }
    }
    fn check(
        &self,
        cut: &mut Cut,
        i: usize,
        tags: &[u16],
        mut mask: usize,
        kind: usize,
        base: usize,
    ) {
        while mask != 0 {
            let n = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if tags[n] != 0 {
                self.witness(tags[n], cut, i, kind, n + base);
                break;
            }
        }
    }
    fn mark(tags: &mut [u16], mut mask: usize, tag: u16) {
        while mask != 0 {
            let n = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            tags[n] = tag;
        }
    }
    pub fn included(&mut self, j: &Journal, key: usize) {
        let d = &j.entries[key].delta;
        let im = &j.images[key];
        for w in d.words() {
            let mut mask = d.bytes[w].write;
            while mask != 0 {
                let b = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                self.set_shared(w * 8 + b, 0);
            }
        }
        if im.event == event::BLK_WRITE {
            self.disk[im.object] = 0;
        }
    }
    pub fn visit(&mut self, j: &Journal, cut: &mut Cut, i: usize) {
        let p = cut.pieces[i];
        let key = p.key as usize;
        let d = &j.entries[key].delta;
        let im = &j.images[key];
        // The actor needs its own prior continuation. The state of a
        // *different* affected task arrived through a lock or an RPC.
        let actor = if im.actor == 0 {
            0
        } else {
            crate::group::bit(im.actor)
        };
        self.check(cut, i, &self.tasks, d.tasks & actor, m::FLOW_TASK, 1);
        self.check(cut, i, &self.locks, d.locks, m::FLOW_LOCK, 0);
        self.check(cut, i, &self.tasks, d.tasks & !actor, m::FLOW_IPC, 1);
        self.check(cut, i, &self.tasks, d.contacts, m::FLOW_IPC, 1);
        // Two callers can target the same server before either is
        // delivered. Only a selected sender, a wake, or an actual state
        // dependency transfers the cut. Pending senders still affect PI.
        self.check(cut, i, &self.tasks, d.ranks, m::FLOW_RANK, 1);
        self.check(cut, i, &self.contacts, d.ranks, m::FLOW_RANK, 1);
        self.check(cut, i, &self.disk, d.disk_read as usize, m::FLOW_DISK, 0);
        if d.observed {
            self.witness(self.prior, cut, i, m::FLOW_CLOCK, 0);
        }
        if d.queue_seq != 0 || d.queue_full {
            self.witness(self.queue, cut, i, m::FLOW_QUEUE, im.object);
            if d.queue_full && self.queue == 0 && self.pending as usize != crate::disk::MAX_PENDING
            {
                cut.pieces[i].direct(m::QUEUE);
            }
        }
        for op in j.data.accesses(im) {
            let a = op.access();
            for byte in a.offset..a.offset + a.width {
                if a.read {
                    self.witness(self.shared_tag(byte), cut, i, m::FLOW_MEMORY, SHARED + byte);
                }
                // Subsequent reads in this dispatch can see its own store.
                if a.write {
                    self.set_shared(byte, 0);
                }
            }
        }
        let rejected = cut.pieces[i].blocked();
        let tag = if rejected { i as u16 + 1 } else { 0 };
        if rejected {
            self.prior = tag;
            Self::mark(&mut self.tasks, d.tasks, tag);
            Self::mark(&mut self.locks, d.locks, tag);
            Self::mark(&mut self.contacts, d.contacts, tag);
            for w in d.words() {
                let mut mask = d.bytes[w].write;
                while mask != 0 {
                    let b = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    self.set_shared(w * 8 + b, tag);
                }
            }
        }
        if im.event == event::BLK_WRITE {
            self.disk[im.object] = tag;
        }
        if d.queue_seq != 0 {
            if rejected {
                self.queue = tag;
            } else {
                self.pending = im.pending;
            }
            // FLUSH ends a batch. If none of the rejected requests have
            // left an unmatched prefix, a fresh batch is independent.
            if im.event == event::BLK_FLUSH && self.pending == 0 {
                self.queue = 0;
            }
        }
    }
}
