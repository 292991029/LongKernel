//! Modern VirtIO-MMIO v2 block driver + PLIC interrupt controller (Hart 0 only).
//! DMA structures reside in static `.bss`, consuming zero frames from `Pool`.
use crate::arch;
use core::{
    arch::asm,
    cell::UnsafeCell,
    ptr::{addr_of_mut, read_volatile, write_volatile},
};

pub const SECTOR: usize = 512;
pub const DISK_BLOCKS: usize = 16;

const QSIZE: usize = 8;
const VIRTIO_MAGIC: u32 = 0x7472_6976;
const VIRTIO_VERSION_2: u32 = 2;
const VIRTIO_DEV_BLK: u32 = 2;

const OFF_MAGIC: usize = 0x000;
const OFF_VERSION: usize = 0x004;
const OFF_DEVICE_ID: usize = 0x008;
const OFF_DEV_FEAT: usize = 0x010;
const OFF_DEV_FEAT_SEL: usize = 0x014;
const OFF_DRV_FEAT: usize = 0x020;
const OFF_DRV_FEAT_SEL: usize = 0x024;
const OFF_QUEUE_SEL: usize = 0x030;
const OFF_QUEUE_NUM_MAX: usize = 0x034;
const OFF_QUEUE_NUM: usize = 0x038;
const OFF_QUEUE_READY: usize = 0x044;
const OFF_QUEUE_NOTIFY: usize = 0x050;
const OFF_INT_STATUS: usize = 0x060;
const OFF_INT_ACK: usize = 0x064;
const OFF_STATUS: usize = 0x070;
const OFF_DESC_LO: usize = 0x080;
const OFF_DESC_HI: usize = 0x084;
const OFF_DRV_LO: usize = 0x090;
const OFF_DRV_HI: usize = 0x094;
const OFF_DEV_LO: usize = 0x0a0;
const OFF_DEV_HI: usize = 0x0a4;
const OFF_CAPACITY: usize = 0x100;

const ST_ACK: u32 = 1;
const ST_DRIVER: u32 = 2;
const ST_DRIVER_OK: u32 = 4;
const ST_FEATURES_OK: u32 = 8;
const ST_NEEDS_RESET: u32 = 64;
const ST_FAILED: u32 = 128;

const VIRTIO_BLK_F_FLUSH: u32 = 1 << 9;
const VIRTIO_F_VERSION_1_WORD1: u32 = 1 << 0;

const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;

const REQ_IN: u32 = 0;
const REQ_OUT: u32 = 1;
const REQ_FLUSH: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct VirtqDesc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[repr(C)]
struct VirtqAvail {
    flags: u16,
    idx: u16,
    ring: [u16; QSIZE],
    used_event: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VirtqUsedElem {
    id: u32,
    len: u32,
}

#[repr(C)]
struct VirtqUsed {
    flags: u16,
    idx: u16,
    ring: [VirtqUsedElem; QSIZE],
    avail_event: u16,
}

#[repr(C)]
struct BlkReqHdr {
    kind: u32,
    reserved: u32,
    sector: u64,
}

#[repr(C, align(4096))]
struct RingPage<T>(T);

#[repr(C, align(4096))]
struct DmaBuf {
    hdr: BlkReqHdr,
    data: [u8; SECTOR],
    status: u8,
}

struct SyncCell<T>(UnsafeCell<T>);
// Exclusively accessed by Hart 0 (outside secondary-hart RACE).
unsafe impl<T> Sync for SyncCell<T> {}

static DESC: SyncCell<RingPage<[VirtqDesc; QSIZE]>> = SyncCell(UnsafeCell::new(RingPage(
    [VirtqDesc {
        addr: 0,
        len: 0,
        flags: 0,
        next: 0,
    }; QSIZE],
)));
static AVAIL: SyncCell<RingPage<VirtqAvail>> = SyncCell(UnsafeCell::new(RingPage(VirtqAvail {
    flags: 0,
    idx: 0,
    ring: [0; QSIZE],
    used_event: 0,
})));
static USED: SyncCell<RingPage<VirtqUsed>> = SyncCell(UnsafeCell::new(RingPage(VirtqUsed {
    flags: 0,
    idx: 0,
    ring: [VirtqUsedElem { id: 0, len: 0 }; QSIZE],
    avail_event: 0,
})));
static DMA: SyncCell<DmaBuf> = SyncCell(UnsafeCell::new(DmaBuf {
    hdr: BlkReqHdr {
        kind: 0,
        reserved: 0,
        sector: 0,
    },
    data: [0; SECTOR],
    status: 0,
}));

// Baseline sectors populated before LK_RELEASED and updated only by Hart 0 on COMMIT.
static BASE_DISK: SyncCell<[[u8; SECTOR]; DISK_BLOCKS]> =
    SyncCell(UnsafeCell::new([[0; SECTOR]; DISK_BLOCKS]));

struct State {
    online: bool,
    mmio: usize,
    plic: usize,
    irq: u32,
    has_flush: bool,
    avail_idx: u16,
    used_idx: u16,
    plic_irqs: usize,
    hw_flushes: usize,
}

static DEV: SyncCell<State> = SyncCell(UnsafeCell::new(State {
    online: false,
    mmio: 0,
    plic: 0,
    irq: 0,
    has_flush: false,
    avail_idx: 0,
    used_idx: 0,
    plic_irqs: 0,
    hw_flushes: 0,
}));

#[inline]
unsafe fn r32(base: usize, off: usize) -> u32 {
    read_volatile((base + off) as *const u32)
}

#[inline]
unsafe fn w32(base: usize, off: usize, val: u32) {
    write_volatile((base + off) as *mut u32, val)
}

fn plic_init(base: usize, irq: u32) {
    unsafe {
        // Priority 1 for our IRQ.
        write_volatile((base + (irq as usize) * 4) as *mut u32, 1);
        // Enable in Hart 0 S-mode context (context 1).
        let en = (base + 0x2080 + ((irq as usize) / 32) * 4) as *mut u32;
        let cur = read_volatile(en);
        write_volatile(en, cur | (1u32 << (irq % 32)));
        // Threshold 0 for Hart 0 S-mode context.
        write_volatile((base + 0x20_1000) as *mut u32, 0);
    }
}

fn plic_claim(base: usize) -> u32 {
    unsafe { read_volatile((base + 0x20_1004) as *const u32) }
}

fn plic_complete(base: usize, irq: u32) {
    unsafe { write_volatile((base + 0x20_1004) as *mut u32, irq) }
}

fn set_pair(mmio: usize, lo: usize, hi: usize, addr: usize) {
    unsafe {
        w32(mmio, lo, addr as u32);
        w32(mmio, hi, (addr >> 32) as u32);
    }
}

fn ack_irq(st: &mut State) {
    let c = plic_claim(st.plic);
    if c != 0 {
        if c == st.irq {
            let ist = unsafe { r32(st.mmio, OFF_INT_STATUS) };
            if ist != 0 {
                unsafe { w32(st.mmio, OFF_INT_ACK, ist) };
            }
            st.plic_irqs += 1;
        }
        plic_complete(st.plic, c);
        return;
    }
    let ist = unsafe { r32(st.mmio, OFF_INT_STATUS) };
    if ist != 0 {
        unsafe { w32(st.mmio, OFF_INT_ACK, ist) };
        let c = plic_claim(st.plic);
        if c != 0 {
            plic_complete(st.plic, c);
            if c == st.irq {
                st.plic_irqs += 1;
            }
        }
    }
}

fn submit(kind: u32, sector: u64, write_data: Option<&[u8; SECTOR]>) -> bool {
    let st = unsafe { &mut *DEV.0.get() };
    if !st.online {
        return false;
    }
    let desc = unsafe { &mut (*DESC.0.get()).0 };
    let avail = unsafe { &mut (*AVAIL.0.get()).0 };
    let used = unsafe { &(*USED.0.get()).0 };
    let dma = unsafe { &mut *DMA.0.get() };

    dma.hdr.kind = kind;
    dma.hdr.reserved = 0;
    dma.hdr.sector = sector;
    dma.status = 0xff;
    if let Some(src) = write_data {
        dma.data.copy_from_slice(src);
    }

    let hdr_addr = addr_of_mut!(dma.hdr) as u64;
    let data_addr = addr_of_mut!(dma.data) as u64;
    let status_addr = addr_of_mut!(dma.status) as u64;

    if kind == REQ_FLUSH {
        desc[0] = VirtqDesc {
            addr: hdr_addr,
            len: core::mem::size_of::<BlkReqHdr>() as u32,
            flags: DESC_NEXT,
            next: 1,
        };
        desc[1] = VirtqDesc {
            addr: status_addr,
            len: 1,
            flags: DESC_WRITE,
            next: 0,
        };
    } else {
        let data_flags = if kind == REQ_IN {
            DESC_WRITE | DESC_NEXT
        } else {
            DESC_NEXT
        };
        desc[0] = VirtqDesc {
            addr: hdr_addr,
            len: core::mem::size_of::<BlkReqHdr>() as u32,
            flags: DESC_NEXT,
            next: 1,
        };
        desc[1] = VirtqDesc {
            addr: data_addr,
            len: SECTOR as u32,
            flags: data_flags,
            next: 2,
        };
        desc[2] = VirtqDesc {
            addr: status_addr,
            len: 1,
            flags: DESC_WRITE,
            next: 0,
        };
    }

    unsafe { asm!("fence rw, w", options(nostack)) };
    let idx = st.avail_idx;
    avail.ring[(idx as usize) % QSIZE] = 0;
    unsafe { asm!("fence w, w", options(nostack)) };
    let next_idx = idx.wrapping_add(1);
    unsafe { write_volatile(addr_of_mut!(avail.idx), next_idx) };
    st.avail_idx = next_idx;
    unsafe { asm!("fence w, o", options(nostack)) };
    unsafe { w32(st.mmio, OFF_QUEUE_NOTIFY, 0) };

    // In icount mode WFI can fast-forward thousands of guest timer ticks
    // during one host flush. Only a completion or a device state change
    // settles this request. The launcher bounds wall time for a stuck VM.
    while unsafe { read_volatile(&used.idx) } == st.used_idx {
        arch::wait_plic();
        let status = unsafe { r32(st.mmio, OFF_STATUS) };
        if status & (ST_DRIVER_OK | ST_FAILED | ST_NEEDS_RESET) != ST_DRIVER_OK {
            // The device might still own the descriptors. Do not reuse
            // their buffer for a retry or a compensating write.
            st.online = false;
            return false;
        }
        if unsafe { read_volatile(&used.idx) } == st.used_idx {
            ack_irq(st);
        }
    }
    unsafe { asm!("fence ir, rw", options(nostack)) };
    let used_id = unsafe { read_volatile(&used.ring[(st.used_idx as usize) % QSIZE].id) };
    if used_id != 0 {
        crate::log!("LK VIRTIO unexpected used desc id={}", used_id);
        st.online = false;
        return false;
    }
    st.used_idx = st.used_idx.wrapping_add(1);
    ack_irq(st);
    let status = unsafe { read_volatile(&dma.status) };
    if status != 0 {
        crate::log!(
            "LK VIRTIO completion kind={} lba={} status={} idx={}",
            kind,
            sector,
            status,
            st.used_idx
        );
    }
    status == 0
}

pub fn init(plic_base: usize, slots: &[(usize, usize)]) -> bool {
    let mut found = None;
    for &(mmio, irq) in slots {
        if mmio == 0 || irq == 0 {
            continue;
        }
        let magic = unsafe { r32(mmio, OFF_MAGIC) };
        let ver = unsafe { r32(mmio, OFF_VERSION) };
        let dev = unsafe { r32(mmio, OFF_DEVICE_ID) };
        if magic == VIRTIO_MAGIC && dev == VIRTIO_DEV_BLK && ver == VIRTIO_VERSION_2 {
            found = Some((mmio, irq as u32));
            break;
        }
    }
    let Some((mmio, irq)) = found else {
        return false;
    };

    unsafe {
        w32(mmio, OFF_STATUS, 0);
        let mut spins = 0u32;
        while r32(mmio, OFF_STATUS) != 0 && spins < 1024 {
            core::hint::spin_loop();
            spins += 1;
        }
        w32(mmio, OFF_STATUS, ST_ACK | ST_DRIVER);

        w32(mmio, OFF_DEV_FEAT_SEL, 0);
        let feat0 = r32(mmio, OFF_DEV_FEAT);
        w32(mmio, OFF_DEV_FEAT_SEL, 1);
        let feat1 = r32(mmio, OFF_DEV_FEAT);
        if (feat1 & VIRTIO_F_VERSION_1_WORD1) == 0 {
            crate::log!("LK VIRTIO missing VERSION_1 feat1={:#x}", feat1);
            w32(mmio, OFF_STATUS, ST_FAILED);
            return false;
        }
        let has_flush = (feat0 & VIRTIO_BLK_F_FLUSH) != 0;

        w32(mmio, OFF_DRV_FEAT_SEL, 0);
        w32(
            mmio,
            OFF_DRV_FEAT,
            if has_flush { VIRTIO_BLK_F_FLUSH } else { 0 },
        );
        w32(mmio, OFF_DRV_FEAT_SEL, 1);
        w32(mmio, OFF_DRV_FEAT, VIRTIO_F_VERSION_1_WORD1);

        w32(mmio, OFF_STATUS, ST_ACK | ST_DRIVER | ST_FEATURES_OK);
        if (r32(mmio, OFF_STATUS) & ST_FEATURES_OK) == 0 {
            crate::log!("LK VIRTIO FEATURES_OK rejected");
            w32(mmio, OFF_STATUS, ST_FAILED);
            return false;
        }

        let cap_lo = r32(mmio, OFF_CAPACITY) as u64;
        let cap_hi = r32(mmio, OFF_CAPACITY + 4) as u64;
        let capacity = (cap_lo | (cap_hi << 32)) as usize;
        if capacity < DISK_BLOCKS {
            crate::log!("LK VIRTIO capacity={} < {}", capacity, DISK_BLOCKS);
            w32(mmio, OFF_STATUS, ST_FAILED);
            return false;
        }

        w32(mmio, OFF_QUEUE_SEL, 0);
        let qmax = r32(mmio, OFF_QUEUE_NUM_MAX);
        if qmax < QSIZE as u32 {
            crate::log!("LK VIRTIO qmax={}", qmax);
            w32(mmio, OFF_STATUS, ST_FAILED);
            return false;
        }
        w32(mmio, OFF_QUEUE_NUM, QSIZE as u32);
        set_pair(mmio, OFF_DESC_LO, OFF_DESC_HI, DESC.0.get() as usize);
        set_pair(mmio, OFF_DRV_LO, OFF_DRV_HI, AVAIL.0.get() as usize);
        set_pair(mmio, OFF_DEV_LO, OFF_DEV_HI, USED.0.get() as usize);
        w32(mmio, OFF_QUEUE_READY, 1);
        w32(
            mmio,
            OFF_STATUS,
            ST_ACK | ST_DRIVER | ST_FEATURES_OK | ST_DRIVER_OK,
        );

        plic_init(plic_base, irq);

        let st = &mut *DEV.0.get();
        st.online = true;
        st.mmio = mmio;
        st.plic = plic_base;
        st.irq = irq;
        st.has_flush = has_flush;
        st.avail_idx = 0;
        st.used_idx = 0;
        st.plic_irqs = 0;
        st.hw_flushes = 0;
    }

    // Load baseline sectors through real virtio-blk + PLIC before secondary harts wake.
    let base = unsafe { &mut *BASE_DISK.0.get() };
    for (lba, sector) in base.iter_mut().enumerate() {
        if !read_sector(lba, sector) {
            crate::log!("LK VIRTIO initial read failed lba={}", lba);
            unsafe { (*DEV.0.get()).online = false };
            return false;
        }
    }
    true
}

pub fn disable() {
    // Only the controller issues hardware requests, with all lanes stopped.
    unsafe { (*DEV.0.get()).online = false };
}

pub fn online() -> bool {
    unsafe { (*DEV.0.get()).online }
}

pub fn plic_irqs() -> usize {
    unsafe { (*DEV.0.get()).plic_irqs }
}

pub fn hw_flushes() -> usize {
    unsafe { (*DEV.0.get()).hw_flushes }
}

pub fn base_sector(lba: usize) -> &'static [u8; SECTOR] {
    unsafe { &(*BASE_DISK.0.get())[lba] }
}

pub fn update_base_sector(lba: usize, src: &[u8; SECTOR]) {
    unsafe { (*BASE_DISK.0.get())[lba].copy_from_slice(src) };
}

pub fn read_sector(lba: usize, dst: &mut [u8; SECTOR]) -> bool {
    if !submit(REQ_IN, lba as u64, None) {
        return false;
    }
    let dma = unsafe { &*DMA.0.get() };
    dst.copy_from_slice(&dma.data);
    true
}

pub fn write_sector(lba: usize, src: &[u8; SECTOR]) -> bool {
    submit(REQ_OUT, lba as u64, Some(src))
}

pub fn flush() -> bool {
    let st = unsafe { &mut *DEV.0.get() };
    if !st.online {
        return false;
    }
    if !st.has_flush {
        return true;
    }
    if !submit(REQ_FLUSH, 0, None) {
        return false;
    }
    let st = unsafe { &mut *DEV.0.get() };
    st.hw_flushes += 1;
    true
}
