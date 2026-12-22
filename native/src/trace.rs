//! The trace is outside the versioned group. A restored head creates a
//! second path from the same parent, with monotonically increasing identifiers.
use lk::{err, Reply, SHARED_PAGES};
pub const CAP: usize = 1024;

#[derive(Clone, Copy)]
pub(crate) struct Conflict {
    pc: usize,
    address: usize,
    write: bool,
    peers: usize,
}
impl Conflict {
    const NONE: Self = Self {
        pc: 0,
        address: 0,
        write: false,
        peers: 0,
    };
    fn part(&self, page: usize) -> Reply {
        if self.peers == 0 {
            return Reply::OK;
        }
        Reply::data(
            self.pc,
            self.address,
            page,
            self.write as usize,
            self.peers,
            0,
        )
    }
}

#[derive(Clone, Copy)]
pub struct Record {
    pub branch: usize,
    pub seq: usize,
    pub parent: usize,
    pub actor: usize,
    pub policy: usize,
    pub ready: usize,
    pub event: usize,
    pub object: usize,
    pub peer: usize,
    pub wake: usize,
    pub code: isize,
    pub charged: usize,
    pub cow: usize,
    pub pc: usize,
    pub at: usize,
    pub cause: usize,
    pub addr: usize,
    pub start: usize,
    pub end: usize,
    pub cpu: usize,
    pub quanta: usize,
    pub after: usize,
    pub donor: usize,
    pub chain: usize,
    pub hart: usize,
    pub sh_read: usize,
    pub sh_write: usize,
    pub sh_read_pc: usize,
    pub sh_write_pc: usize,
    pub race_peers: usize,
    pub race_pages: usize,
    pub(crate) first_race: usize,
    pub(crate) conflicts: [Conflict; SHARED_PAGES],
}
impl Record {
    pub const EMPTY: Self = Self {
        branch: 0,
        seq: 0,
        parent: 0,
        actor: 0,
        policy: 0,
        ready: 0,
        event: 0,
        object: 0,
        peer: 0,
        wake: 0,
        code: 0,
        charged: 0,
        cow: 0,
        pc: 0,
        at: 0,
        cause: 0,
        addr: 0,
        start: 0,
        end: 0,
        cpu: 0,
        quanta: 0,
        after: 0,
        donor: 0,
        chain: 0,
        hart: 0,
        sh_read: 0,
        sh_write: 0,
        sh_read_pc: 0,
        sh_write_pc: 0,
        race_peers: 0,
        race_pages: 0,
        first_race: 0,
        conflicts: [Conflict::NONE; SHARED_PAGES],
    };
    pub fn shared_fault(
        &mut self,
        page: usize,
        write: bool,
        pc: usize,
        address: usize,
        peers: usize,
    ) {
        if write {
            self.sh_write |= 1 << page;
            if self.sh_write_pc == 0 {
                self.sh_write_pc = pc;
            }
        } else {
            self.sh_read |= 1 << page;
            if self.sh_read_pc == 0 {
                self.sh_read_pc = pc;
            }
        }
        if peers != 0 {
            if self.race_pages == 0 {
                self.first_race = page;
            }
            if self.conflicts[page].peers == 0 {
                self.conflicts[page] = Conflict {
                    pc,
                    address,
                    write,
                    peers,
                };
            }
            self.race_peers |= peers;
            self.race_pages |= 1 << page;
        }
    }

    pub fn part(&self, n: usize) -> Reply {
        match n {
            0 => Reply::data(
                self.seq,
                self.parent,
                self.actor,
                self.policy,
                self.ready,
                self.event,
            ),
            1 => Reply::data(
                self.object,
                self.peer,
                self.wake,
                self.code as usize,
                self.charged,
                self.cow,
            ),
            2 => Reply::data(
                self.pc, self.at, self.cause, self.addr, self.start, self.end,
            ),
            3 => Reply::data(
                self.cpu,
                self.quanta,
                self.after,
                self.donor,
                self.chain,
                self.hart,
            ),
            4 => Reply::data(
                self.sh_read,
                self.sh_write,
                self.sh_read_pc,
                self.sh_write_pc,
                self.race_peers,
                self.race_pages,
            ),
            5 => self.conflicts[self.first_race].part(self.first_race),
            n if (6..6 + SHARED_PAGES).contains(&n) => self.conflicts[n - 6].part(n - 6),
            _ => Reply::error(err::ARG),
        }
    }
}
pub struct Trace {
    ring: Option<&'static mut [Record]>,
    pub sequence: usize,
}
impl Trace {
    pub const EMPTY: Self = Self {
        ring: None,
        sequence: 0,
    };
    pub unsafe fn init(&mut self, hart: usize) {
        static mut MAIN_RING: [Record; CAP] = [Record::EMPTY; CAP];
        static mut WORKER_RINGS: [[Record; crate::parallel::TRIAL_STEPS]; crate::HARTS - 1] =
            [[Record::EMPTY; crate::parallel::TRIAL_STEPS]; crate::HARTS - 1];
        self.ring = Some(if hart == 0 {
            &mut *core::ptr::addr_of_mut!(MAIN_RING)
        } else {
            &mut (*core::ptr::addr_of_mut!(WORKER_RINGS))[hart - 1]
        });
    }
    pub fn first(&self) -> usize {
        self.sequence
            .saturating_sub(self.ring.as_deref().unwrap().len())
            + 1
    }
    pub fn add(&mut self, mut record: Record) -> usize {
        self.sequence += 1;
        record.seq = self.sequence;
        let ring = self.ring.as_deref_mut().unwrap();
        let cap = ring.len();
        ring[(record.seq - 1) % cap] = record;
        self.sequence
    }
    fn record(&self, seq: usize) -> Result<&Record, isize> {
        if seq == 0 || seq > self.sequence {
            return Err(err::NOENT);
        }
        let ring = self.ring.as_deref().unwrap();
        let r = &ring[(seq - 1) % ring.len()];
        if r.seq != seq {
            return Err(err::STALE);
        }
        Ok(r)
    }
    pub fn read(&self, seq: usize, part: usize) -> Reply {
        self.record(seq).map_or_else(Reply::error, |r| r.part(part))
    }
    pub fn owner(&self, seq: usize) -> Reply {
        self.record(seq)
            .map_or_else(Reply::error, |r| Reply::one(r.branch))
    }
    pub fn begin_trial(&mut self, previous: &mut Self) {
        // The first trial uses the ring assigned at boot. Thereafter the
        // completed exchange holds the only reference until PREPARE.
        debug_assert_ne!(self.ring.is_some(), previous.ring.is_some());
        if self.ring.is_none() {
            core::mem::swap(self, previous);
        }
        self.sequence = 0;
    }
    pub fn trial_records(&self) -> &[Record] {
        // Only the controller ring can wrap. Worker capacity equals the
        // per-trial dispatch limit, including the final partial dispatch.
        &self.ring.as_deref().unwrap()[..self.sequence]
    }
}
