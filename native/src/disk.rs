//! Branch-private transactional block overlay for crash-consistency checking.
//! Writes stay in `pending` until `BLK_FLUSH` (in-branch barrier) or `CRASH`
//! (subset injection). Only controller `COMMIT` writes persisted sectors to hardware.
use crate::memory::{Backing, MetaPage, Pool, PAGE};
use crate::virtio::{self, SECTOR};
use lk::err;

pub const DISK_BLOCKS: usize = virtio::DISK_BLOCKS;
pub const MAX_PENDING: usize = 8;

const PER_PAGE: usize = PAGE / SECTOR;
const OVERLAY: usize = DISK_BLOCKS.div_ceil(PER_PAGE);
pub const PAGES: usize = OVERLAY + 1;
const _: () = assert!(MAX_PENDING <= PER_PAGE && PAGE.is_multiple_of(SECTOR));

#[derive(Clone, Copy)]
pub struct DiskState {
    // Each overlay page backs eight logical sectors. The last page backs
    // the pending queue. A mask distinguishes actual overlay data from holes.
    frames: [MetaPage; PAGES],
    pub persisted_mask: u16,
    pub pending: [u8; MAX_PENDING],
    pub pending_len: u8,
}

impl DiskState {
    pub const EMPTY: Self = Self {
        frames: [MetaPage::EMPTY; PAGES],
        persisted_mask: 0,
        pending: [0; MAX_PENDING],
        pending_len: 0,
    };

    pub fn retain(&self, pool: &mut Pool) {
        for pa in self.frames {
            if pa.present() {
                pool.retain_meta(Backing::Overlay, pa);
            }
        }
    }
    fn release_frame(&mut self, pool: &mut Pool, idx: usize) {
        let pa = core::mem::take(&mut self.frames[idx]);
        if pa.present() {
            pool.release_meta(Backing::Overlay, pa);
        }
    }
    pub fn clear(&mut self, pool: &mut Pool) {
        for i in 0..PAGES {
            self.release_frame(pool, i);
        }
        *self = Self::EMPTY;
    }
    pub fn imported(&self, pool: &mut Pool) -> Self {
        let mut copy = *self;
        for pa in &mut copy.frames {
            if pa.present() {
                *pa = pool.import_meta(Backing::Overlay, *pa);
            }
        }
        copy
    }
    pub fn stats(&self, pool: &Pool) -> lk::Reply {
        pool.stats(Backing::Overlay, PER_PAGE)
    }
    fn sector(&self, page: usize, index: usize) -> &[u8; SECTOR] {
        let pa = self.frames[page].addr();
        debug_assert!(index < PER_PAGE);
        // Slots are only read through pending_len or persisted_mask.
        unsafe { &*((pa + index * SECTOR) as *const [u8; SECTOR]) }
    }
    pub fn persisted_data(&self, lba: usize) -> &[u8; SECTOR] {
        self.sector(lba / PER_PAGE, lba % PER_PAGE)
    }
    pub fn pending_data(&self, i: usize) -> &[u8; SECTOR] {
        self.sector(OVERLAY, i)
    }
    pub fn read(&self, lba: usize, dst: &mut [u8; SECTOR]) {
        let data = if let Some(i) = self.pending[..self.pending_len as usize]
            .iter()
            .rposition(|&v| v as usize == lba)
        {
            self.pending_data(i)
        } else if self.persisted_mask & (1 << lba) != 0 {
            self.persisted_data(lba)
        } else {
            virtio::base_sector(lba)
        };
        dst.copy_from_slice(data);
    }
    // The planner checked queue ownership and every LBA first. Two
    // independent sectors may live in the same physical overlay page.
    pub fn merge_from(&mut self, pool: &mut Pool, source: &Self, sectors: u16, queue: bool) {
        let mut mask = source.persisted_mask & sectors;
        while mask != 0 {
            let n = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let pa = pool.writable_meta(Backing::Overlay, &mut self.frames[n / PER_PAGE]);
            let dst = (pa + n % PER_PAGE * SECTOR) as *mut [u8; SECTOR];
            unsafe {
                core::ptr::write(dst, *source.persisted_data(n));
            }
            self.persisted_mask |= 1 << n;
        }
        if queue {
            self.release_frame(pool, OVERLAY);
            self.frames[OVERLAY] = source.frames[OVERLAY];
            if self.frames[OVERLAY].present() {
                pool.retain_meta(Backing::Overlay, self.frames[OVERLAY]);
            }
            self.pending_len = source.pending_len;
            self.pending = source.pending;
        }
    }

    pub fn write_cost(&self, pool: &Pool) -> usize {
        if self.pending_len as usize == MAX_PENDING {
            return 0;
        }
        pool.meta_cost(self.frames[OVERLAY])
    }
    pub fn flush_cost(&self, pool: &Pool) -> usize {
        (0..OVERLAY)
            .filter(|&i| {
                self.pending[..self.pending_len as usize]
                    .iter()
                    .any(|&n| n as usize / PER_PAGE == i)
            })
            .map(|i| pool.meta_cost(self.frames[i]))
            .sum()
    }
    pub fn write(
        &mut self,
        pool: &mut Pool,
        lba: usize,
        src: &[u8; SECTOR],
    ) -> Result<usize, isize> {
        if lba >= DISK_BLOCKS {
            return Err(err::RANGE);
        }
        let n = self.pending_len as usize;
        if n >= MAX_PENDING {
            return Err(err::FULL);
        }
        let pa = pool.writable_meta(Backing::Overlay, &mut self.frames[OVERLAY]);
        unsafe {
            core::ptr::write((pa + n * SECTOR) as *mut [u8; SECTOR], *src);
        }
        self.pending[n] = lba as u8;
        self.pending_len += 1;
        Ok(n + 1)
    }
    fn merge(&mut self, pool: &mut Pool, subset: usize) -> usize {
        for i in 0..self.pending_len as usize {
            if subset & (1 << i) == 0 {
                continue;
            }
            let lba = self.pending[i] as usize;
            let pa = pool.writable_meta(Backing::Overlay, &mut self.frames[lba / PER_PAGE]);
            // The pending block and the destination overlay never alias.
            let dst = (pa + (lba % PER_PAGE) * SECTOR) as *mut u8;
            unsafe {
                core::ptr::copy_nonoverlapping(self.pending_data(i).as_ptr(), dst, SECTOR);
            }
            self.persisted_mask |= 1 << lba;
        }
        self.pending_len = 0;
        self.release_frame(pool, OVERLAY);
        subset.count_ones() as usize
    }
    pub fn flush(&mut self, pool: &mut Pool) -> usize {
        self.merge(pool, (1 << self.pending_len) - 1)
    }
    pub fn crash(&mut self, pool: &mut Pool, subset: usize) -> Result<(usize, usize), isize> {
        let n = self.pending_len as usize;
        if subset >= 1 << n {
            return Err(err::ARG);
        }
        let applied = self.merge(pool, subset);
        Ok((applied, n - applied))
    }

    pub fn commit_to_hardware(&mut self, pool: &mut Pool) -> Result<usize, isize> {
        if self.persisted_mask == 0 {
            return Ok(0);
        }
        if !virtio::online() {
            return Err(err::OFFLINE);
        }
        // Keep the old base immutable until the device has acknowledged
        // the entire batch. A failed trial must still be restorable.
        let mut issued = 0u16;
        for lba in 0..DISK_BLOCKS {
            if self.persisted_mask & (1 << lba) != 0 {
                issued |= 1 << lba;
                if !virtio::write_sector(lba, self.persisted_data(lba)) {
                    return Self::undo_io(issued);
                }
            }
        }
        if !virtio::flush() {
            return Self::undo_io(issued);
        }
        for lba in 0..DISK_BLOCKS {
            if issued & (1 << lba) != 0 {
                virtio::update_base_sector(lba, self.persisted_data(lba));
            }
        }
        for i in 0..OVERLAY {
            self.release_frame(pool, i);
        }
        self.persisted_mask = 0;
        Ok(issued.count_ones() as usize)
    }

    // Best-effort compensation for a reported I/O error. A real power loss
    // during this sequence still requires an on-disk recovery protocol.
    fn undo_io(issued: u16) -> Result<usize, isize> {
        let mut restored = true;
        for lba in 0..DISK_BLOCKS {
            if issued & (1 << lba) != 0 {
                restored &= virtio::write_sector(lba, virtio::base_sector(lba));
            }
        }
        if !virtio::flush() || !restored {
            virtio::disable();
        }
        Err(err::STATE)
    }
}
