//! A scheduling domain, its user contexts and its synchronization resources.
//! A task ID is one-based. Zero is the external controller, never a worker.
use crate::{
    arch::{self, Frame},
    memory::{Pages, Pool, Shared, Vm},
    N,
};
use lk::{err, policy, state, Reply};

pub const LOCKS: usize = 8;
pub const OUT: usize = 8;
pub const SHARED_WORDS: usize = crate::memory::SHARED_WORDS;
pub const DIRTY_WORDS: usize = SHARED_WORDS / 64;

// A group can survive arbitrarily many RUN calls. Its epochs must not
// saturate at the 16-bit limit on the number of dispatches in one call.
pub type Clock = [u64; N + 1];

#[derive(Clone, Copy, Default)]
pub struct Output {
    pub serial: usize,
    pub value: usize,
    pub tag: usize,
}
impl Output {
    pub const EMPTY: Self = Self {
        serial: 0,
        value: 0,
        tag: 0,
    };
}

#[derive(Clone, Copy)]
pub struct Task {
    pub frame: Frame,
    pub image: usize,
    pub launch: [usize; 2],
    pub pages: Pages,
    pub state: usize,
    pub priority: usize,
    pub deadline: usize,
    pub cpu: usize,
    pub quanta: usize,
    pub remaining: usize,
    pub object: usize,
    pub value: usize,
    pub tag: usize,
    pub pending: [Output; OUT],
    pub nout: usize,
}

impl Task {
    pub const EMPTY: Self = Self {
        frame: Frame::EMPTY,
        image: 0,
        launch: [0; 2],
        pages: Pages::EMPTY,
        state: state::EMPTY,
        priority: 0,
        deadline: 0,
        cpu: 0,
        quanta: 0,
        remaining: 0,
        object: 0,
        value: 0,
        tag: 0,
        pending: [Output::EMPTY; OUT],
        nout: 0,
    };
    pub fn charge(&mut self, ticks: usize) -> bool {
        self.cpu += ticks;
        if ticks >= self.remaining {
            // A late timer still ends a single dispatch quantum. Track the
            // complete elapsed duration separately, including any overshoot.
            self.quanta += 1;
            self.remaining = arch::QUANTUM;
            true
        } else {
            self.remaining -= ticks;
            false
        }
    }
}

#[derive(Clone, Copy)]
pub struct Group {
    pub tasks: [Task; N + 1],
    pub count: usize,
    pub owners: [usize; LOCKS],
    pub shared: Shared,
    pub vc: [Clock; N + 1],
    pub lock_vc: [Clock; LOCKS],
    pub disk: crate::disk::DiskState,
    pub lr_owner: u8,
    pub lr_width: u8,
    pub lr_offset: u16,
    pub cursor: usize,
    pub elapsed: usize,
    pub head: usize,
}

pub fn vc_join(dst: &mut Clock, src: &Clock) {
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        if s > *d {
            *d = s;
        }
    }
}

pub const fn bit(id: usize) -> usize {
    1 << (id - 1)
}

impl Group {
    pub const EMPTY: Self = Self {
        tasks: [Task::EMPTY; N + 1],
        count: 0,
        owners: [0; LOCKS],
        shared: Shared::EMPTY,
        vc: [[0; N + 1]; N + 1],
        lock_vc: [[0; N + 1]; LOCKS],
        disk: crate::disk::DiskState::EMPTY,
        lr_owner: 0,
        lr_width: 0,
        lr_offset: 0,
        cursor: 0,
        elapsed: 0,
        head: 0,
    };

    pub fn spawn(&mut self, vm: &mut Vm, x: [usize; 6]) -> Reply {
        let [pc, arg, priority, deadline, parked, image] = x;
        let Some(program) = vm.program(image) else {
            return Reply::error(err::NOENT);
        };
        let pc = if pc == 0 { program.entry } else { pc };
        if !program.executable(pc) || parked > 1 {
            return Reply::error(err::ARG);
        }
        if self.count == N {
            return Reply::error(err::FULL);
        }
        self.count += 1;
        let id = self.count;
        let mut frame = Frame::new(0, [arg, id, 0, 0]);
        frame.satp = vm.satp(id);
        frame.pc = pc;
        self.tasks[id] = Task {
            frame,
            image,
            pages: vm.fresh(image),
            launch: [pc, arg],
            priority,
            deadline,
            state: if parked == 1 {
                state::PARKED
            } else {
                state::READY
            },
            remaining: arch::QUANTUM,
            ..Task::EMPTY
        };
        self.vc[id] = [0; N + 1];
        self.vc[id][id] = 1;
        Reply::one(id)
    }
    pub fn retain(&self, pool: &mut Pool) {
        self.shared.retain(pool);
        self.disk.retain(pool);
        for t in &self.tasks[1..=self.count] {
            t.pages.retain(pool)
        }
    }
    pub fn clear(&mut self, pool: &mut Pool) {
        self.shared.release(pool);
        self.disk.clear(pool);
        for t in &mut self.tasks[1..=self.count] {
            t.pages.release(pool)
        }
        *self = Self::EMPTY;
        self.cursor = 1;
    }
    pub fn valid(&self, id: usize) -> bool {
        id > 0 && id <= self.count
    }
    pub fn import(&mut self, vm: &mut Vm, source: &Self) {
        self.clear(&mut vm.pool);
        *self = *source;
        self.disk = source.disk.imported(&mut vm.pool);
        let src_shared = self.shared;
        self.shared = Shared::EMPTY;
        self.shared.import(&mut vm.pool, src_shared);
        for id in 1..=self.count {
            let t = &mut self.tasks[id];
            let shared = t.pages;
            t.pages = Pages::EMPTY;
            t.pages.import(&mut vm.pool, shared);
            t.frame.satp = vm.satp(id);
        }
    }
    pub fn sync_lock_release(&mut self, lock: usize, tid: usize) {
        vc_join(&mut self.lock_vc[lock], &self.vc[tid]);
        self.vc[tid][tid] += 1;
    }
    pub fn sync_lock_acquire(&mut self, lock: usize, tid: usize) {
        vc_join(&mut self.vc[tid], &self.lock_vc[lock]);
    }
    pub fn sync_edge(&mut self, from: usize, to: usize) {
        let src = self.vc[from];
        vc_join(&mut self.vc[to], &src);
        self.vc[from][from] += 1;
    }
    pub fn mask(&self) -> usize {
        (1 << self.count) - 1
    }
    pub fn ready(&self) -> usize {
        self.state_mask(state::READY)
    }
    pub fn unfinished(&self) -> usize {
        self.mask() & !(self.state_mask(state::DONE) | self.parked())
    }
    pub fn parked(&self) -> usize {
        self.state_mask(state::PARKED)
    }
    fn state_mask(&self, state: usize) -> usize {
        (1..=self.count)
            .filter(|&i| self.tasks[i].state == state)
            .fold(0, |s, i| s | bit(i))
    }
    /// A quiescent group can still make progress via START. A closed wait
    /// cycle, however, cannot be broken by starting an unrelated parked task.
    pub fn deadlocked(&self) -> bool {
        if self.ready() != 0 || self.finished() {
            return false;
        }
        self.parked() == 0 || (1..=self.count).any(|id| self.path(id) == Err(err::CYCLE))
    }
    pub fn finished(&self) -> bool {
        (1..=self.count).all(|i| matches!(self.tasks[i].state, state::DONE | state::FAULT))
    }
    pub fn waiting_for(&self, id: usize) -> usize {
        let t = &self.tasks[id];
        match t.state {
            state::BLOCKED => self.owners[t.object],
            state::SEND | state::REPLY => t.object,
            _ => 0,
        }
    }
    pub fn start(&mut self, id: usize) -> Reply {
        if !self.valid(id) {
            return Reply::error(err::NOENT);
        }
        let t = &mut self.tasks[id];
        if t.state != state::PARKED {
            return Reply::error(err::STATE);
        }
        t.state = state::READY;
        Reply::one(id)
    }
    pub fn task_info(&self, id: usize) -> Reply {
        if !self.valid(id) {
            return Reply::error(err::NOENT);
        }
        let t = &self.tasks[id];
        Reply::data(
            t.state,
            self.waiting_for(id),
            t.value,
            t.cpu,
            t.quanta,
            t.object,
        )
    }
    pub fn reg(&self, id: usize, reg: usize) -> Reply {
        if !self.valid(id) {
            return Reply::error(err::NOENT);
        }
        let t = &self.tasks[id];
        let x = match reg {
            0 => 0,
            1..=31 => t.frame.x[reg],
            32 => t.frame.pc,
            _ => return Reply::error(err::ARG),
        };
        Reply::data(
            x,
            t.frame.pc,
            t.frame.x[2],
            t.priority,
            t.deadline,
            t.remaining,
        )
    }
    pub fn ranks(&self, p: usize) -> [(usize, usize); N + 1] {
        let mut ranks = core::array::from_fn(|i| {
            let t = &self.tasks[i];
            let cost = match p {
                policy::RR => (i + N - self.cursor) % N,
                policy::EDF if t.deadline == 0 => usize::MAX,
                policy::EDF => t.deadline,
                _ => usize::MAX - t.priority,
            };
            (cost, i)
        });
        if matches!(p, policy::PI | policy::EDF) {
            for _ in 0..self.count {
                let mut changed = false;
                for i in 1..=self.count {
                    let to = self.waiting_for(i);
                    if to != 0 && ranks[i].0 < ranks[to].0 {
                        ranks[to] = ranks[i];
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        ranks
    }
    pub fn choose(&self, p: usize) -> Option<(usize, usize)> {
        let ranks = self.ranks(p);
        (1..=self.count)
            .filter(|&i| self.tasks[i].state == state::READY)
            .min_by_key(|&i| (ranks[i].0, i))
            .map(|i| (i, ranks[i].1))
    }
    /// Use the dispatcher's own choice function without running any task.
    pub fn plan(&self, p: usize) -> Reply {
        if !(policy::FIXED..=policy::EDF).contains(&p) {
            return Reply::error(err::ARG);
        }
        let Some((id, donor)) = self.choose(p) else {
            return Reply::OK;
        };
        let chain = self.path(donor).map_or(bit(id), |(_, mask)| mask);
        let t = &self.tasks[donor];
        Reply::data(id, donor, chain, self.ready(), t.priority, t.deadline)
    }
    pub fn links(&self, id: usize) -> Reply {
        if !self.valid(id) {
            return Reply::error(err::NOENT);
        }
        let blocked = (1..=self.count)
            .filter(|&i| self.waiting_for(i) == id)
            .fold(0, |mask, i| mask | bit(i));
        let held = (0..LOCKS)
            .filter(|&k| self.owners[k] == id)
            .fold(0, |mask, k| mask | (1 << k));
        let t = &self.tasks[id];
        Reply::data(
            t.image,
            held,
            blocked,
            self.waiting_for(id),
            t.nout,
            t.state,
        )
    }
    /// Follow actual lock and RPC waits. No unrelated task is dispatched.
    pub fn path(&self, mut id: usize) -> Result<(usize, usize), isize> {
        let mut seen = 0;
        while id != 0 {
            if seen & bit(id) != 0 {
                return Err(err::CYCLE);
            }
            seen |= bit(id);
            if self.tasks[id].state == state::READY {
                return Ok((id, seen));
            }
            id = self.waiting_for(id);
        }
        Err(err::STATE)
    }
    /// Compute a 128-bit state fingerprint, reusing cached hashes for COW pages.
    /// mode 0 hashes canonical logical state; mode 1 includes scheduling counters.
    pub fn digest(&self, pool: &mut Pool, history: &crate::history::History, mode: usize) -> Reply {
        if mode > 1 {
            return Reply::error(err::ARG);
        }
        #[inline]
        fn mix(hi: &mut u64, lo: &mut u64, v: u64) {
            let x = crate::memory::splitmix64(v ^ *hi);
            *hi = (*hi).rotate_left(13).wrapping_add(x);
            *lo = crate::memory::splitmix64(*lo ^ v.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        }
        let mut hi: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut lo: u64 = 0xbf58_476d_1ce4_e5b9;
        let mut hashed = 0usize;
        let mut hits = 0usize;
        let mut total = 0usize;
        mix(&mut hi, &mut lo, self.count as u64);
        for &owner in &self.owners {
            mix(&mut hi, &mut lo, owner as u64);
        }
        // Equal page contents do not imply equal outcomes of the next
        // access. Include synchronization and per-word access epochs
        // even in the time-independent logical state.
        for clock in self.vc[1..=self.count].iter().chain(&self.lock_vc) {
            for &epoch in &clock[1..=self.count] {
                mix(&mut hi, &mut lo, epoch);
            }
        }
        history.digest(self.count, |v| mix(&mut hi, &mut lo, v));
        // RESET and a successful COMMIT can leave identical empty overlays
        // backed by different disk contents. Reads still observe the base.
        mix(&mut hi, &mut lo, crate::virtio::online() as u64);
        if crate::virtio::online() {
            for lba in 0..crate::disk::DISK_BLOCKS {
                for bytes in crate::virtio::base_sector(lba).as_chunks::<8>().0 {
                    mix(&mut hi, &mut lo, u64::from_le_bytes(*bytes));
                }
            }
        }
        mix(&mut hi, &mut lo, self.disk.persisted_mask as u64);
        mix(&mut hi, &mut lo, self.disk.pending_len as u64);
        if self.disk.persisted_mask != 0 {
            for lba in 0..crate::disk::DISK_BLOCKS {
                if (self.disk.persisted_mask & (1u16 << lba)) != 0 {
                    mix(&mut hi, &mut lo, lba as u64);
                    for chunk in self.disk.persisted_data(lba).as_chunks::<8>().0 {
                        mix(&mut hi, &mut lo, u64::from_le_bytes(*chunk));
                    }
                }
            }
        }
        for (i, &lba) in self.disk.pending[..self.disk.pending_len as usize]
            .iter()
            .enumerate()
        {
            mix(&mut hi, &mut lo, lba as u64);
            for chunk in self.disk.pending_data(i).as_chunks::<8>().0 {
                mix(&mut hi, &mut lo, u64::from_le_bytes(*chunk));
            }
        }
        for pa in self.shared.frames {
            if pa != 0 {
                total += 1;
                let (ph, hit) = pool.page_hash(pa);
                if hit {
                    hits += 1;
                } else {
                    hashed += 1;
                }
                mix(&mut hi, &mut lo, ph);
            } else {
                mix(&mut hi, &mut lo, 0);
            }
        }
        if mode == 1 {
            mix(&mut hi, &mut lo, self.cursor as u64);
            mix(&mut hi, &mut lo, self.elapsed as u64);
        }
        for t in &self.tasks[1..=self.count] {
            mix(&mut hi, &mut lo, t.state as u64);
            mix(&mut hi, &mut lo, t.image as u64);
            mix(&mut hi, &mut lo, t.priority as u64);
            mix(&mut hi, &mut lo, t.deadline as u64);
            mix(&mut hi, &mut lo, t.object as u64);
            mix(&mut hi, &mut lo, t.value as u64);
            mix(&mut hi, &mut lo, t.tag as u64);
            mix(&mut hi, &mut lo, t.nout as u64);
            for o in &t.pending[..t.nout] {
                mix(&mut hi, &mut lo, o.value as u64);
                mix(&mut hi, &mut lo, o.tag as u64);
                if mode == 1 {
                    mix(&mut hi, &mut lo, o.serial as u64);
                }
            }
            if mode == 1 {
                mix(&mut hi, &mut lo, t.quanta as u64);
                mix(&mut hi, &mut lo, t.remaining as u64);
                // The second word of the user clock is observable even if
                // the remaining budget has just reset at a timer boundary.
                mix(&mut hi, &mut lo, t.cpu as u64);
            }
            mix(&mut hi, &mut lo, t.frame.pc as u64);
            for &reg in &t.frame.x[1..] {
                mix(&mut hi, &mut lo, reg as u64);
            }
            for pa in t.pages.frames() {
                if pa != 0 {
                    total += 1;
                    let (ph, hit) = pool.page_hash(pa);
                    if hit {
                        hits += 1;
                    } else {
                        hashed += 1;
                    }
                    mix(&mut hi, &mut lo, ph);
                }
            }
        }
        Reply::data(hi as usize, lo as usize, hashed, hits, total, self.count)
    }
}
