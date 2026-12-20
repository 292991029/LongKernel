//! Physical page ownership per hart. Page tables stay with the hart; only
//! writable application frames participate in a version of a task.
use crate::N;
use core::ptr;
use lk::{err, Reply, CLOCK, IMAGE, SHARED, SHARED_PAGES, STACK_END};

pub const PAGE: usize = 4096;
pub const SHARED_WORDS: usize = SHARED_PAGES * (PAGE / 8);
// The 48 MiB arena is unchanged. Only hart 0 owns marks and extra ELFs.
// The other harts borrow immutable programs and own one trial at a time.
// Reserve space for eight additional independent branch images. The
// controller and workers still share the original fixed 48 MiB arena.
const COUNT: usize = 6400;
const WORKER_COUNT: usize = (48 * 1024 * 1024 / PAGE - COUNT) / (crate::HARTS - 1);
const ARENA: usize = 0x8100_0000;
const STACK: usize = 4;
pub const PRIVATE: usize = 16;
pub const SLOTS: usize = PRIVATE + STACK;
const R: usize = 2;
const W: usize = 4;
const X: usize = 8;
const U: usize = 16;
const G: usize = 32;
const AD: usize = 0xc0;
const COW: usize = 0x100;
const MASK: usize = PAGE - 1;

#[derive(Clone, Copy)]
pub struct Image {
    pub base: usize,
    pub pages: usize,
}

// Metadata pages share the per-hart allocator, but are never mapped to U.
// Keep their COW charges separate from task page faults in MEMORY.
#[derive(Clone, Copy)]
pub enum Backing {
    History,
    Overlay,
}

/// One-based page index in the common physical arena. Unlike a per-pool
/// index it also names a frozen worker's page during import. Zero is absent.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct MetaPage(u16);

impl MetaPage {
    pub const EMPTY: Self = Self(0);
    fn new(pa: usize) -> Self {
        debug_assert!((ARENA..0x8400_0000).contains(&pa) && pa.is_multiple_of(PAGE));
        Self(((pa - ARENA) / PAGE + 1) as u16)
    }
    pub fn present(self) -> bool {
        self.0 != 0
    }
    pub fn addr(self) -> usize {
        debug_assert!(self.present());
        (ARENA - PAGE) + self.0 as usize * PAGE
    }
}
const _: () = assert!((0x8400_0000 - ARENA) / PAGE <= u16::MAX as usize);

struct Counters {
    live: usize,
    peak: usize,
    retained: usize,
    cow: usize,
    imported: usize,
}
impl Counters {
    pub const EMPTY: Self = Self {
        live: 0,
        peak: 0,
        retained: 0,
        cow: 0,
        imported: 0,
    };
}

pub struct Pool {
    meta: [Counters; 2],
    base: usize,
    next: usize,
    free: usize,
    refs: Option<&'static mut [u16]>,
    hashes: Option<&'static mut [u64]>,
    pub used: usize,
    pub peak: usize,
    pub copied: usize,
    pub claims: usize,
    pub faults: usize,
}

impl Pool {
    const EMPTY: Self = Self {
        meta: [const { Counters::EMPTY }; 2],
        base: 0,
        next: 0,
        free: 0,
        refs: None,
        hashes: None,
        used: 0,
        peak: 0,
        copied: 0,
        claims: 0,
        faults: 0,
    };

    unsafe fn init(&mut self, hart: usize) {
        static mut MAIN_REFS: [u16; COUNT] = [0; COUNT];
        static mut MAIN_HASHES: [u64; COUNT] = [0; COUNT];
        static mut WORKER_REFS: [[u16; WORKER_COUNT]; crate::HARTS - 1] =
            [[0; WORKER_COUNT]; crate::HARTS - 1];
        if hart == 0 {
            self.refs = Some(&mut *core::ptr::addr_of_mut!(MAIN_REFS));
            self.hashes = Some(&mut *core::ptr::addr_of_mut!(MAIN_HASHES));
        } else {
            self.refs = Some(&mut (*core::ptr::addr_of_mut!(WORKER_REFS))[hart - 1]);
            self.hashes = None;
        }
    }

    fn index(&self, pa: usize) -> usize {
        debug_assert!(pa >= self.base && pa.is_multiple_of(PAGE));
        (pa - self.base) / PAGE
    }
    pub fn refs(&self, pa: usize) -> usize {
        self.refs.as_deref().unwrap()[self.index(pa)] as usize
    }
    pub fn retain(&mut self, pa: usize) {
        let key = self.index(pa);
        self.refs.as_deref_mut().unwrap()[key] += 1;
    }
    pub fn release(&mut self, pa: usize) {
        let key = self.index(pa);
        let refs = self.refs.as_deref_mut().unwrap();
        refs[key] -= 1;
        if refs[key] == 0 {
            unsafe { ptr::write(pa as *mut usize, self.free) }
            self.free = pa;
            self.used -= 1;
        }
    }
    fn claim(&mut self) -> usize {
        let addr = if self.free != 0 {
            let p = self.free;
            self.free = unsafe { ptr::read(p as *const usize) };
            p
        } else {
            assert!(
                self.next
                    < if self.base == ARENA {
                        COUNT
                    } else {
                        WORKER_COUNT
                    }
            );
            let p = self.base + self.next * PAGE;
            self.next += 1;
            p
        };
        self.retain(addr);
        self.invalidate_hash(addr);
        self.used += 1;
        self.claims += 1;
        self.peak = self.peak.max(self.used);
        addr
    }
    fn alloc(&mut self) -> usize {
        let addr = self.claim();
        unsafe { ptr::write_bytes(addr as *mut u8, 0, PAGE) }
        addr
    }
    fn copy(&mut self, src: usize) -> usize {
        // A full overwrite has no need for an extra page of zero stores.
        let dest = self.claim();
        unsafe { ptr::copy_nonoverlapping(src as *const u8, dest as *mut u8, PAGE) }
        dest
    }
    pub fn stats(&self, kind: Backing, units: usize) -> Reply {
        let c = &self.meta[kind as usize];
        Reply::data(c.live, c.peak, c.retained, c.cow, c.imported, units)
    }
    fn new_meta(&mut self, kind: Backing, src: usize) -> usize {
        let pa = if src == 0 {
            self.alloc()
        } else {
            self.copy(src)
        };
        let c = &mut self.meta[kind as usize];
        c.live += 1;
        c.peak = c.peak.max(c.live);
        pa
    }
    pub fn retain_meta(&mut self, kind: Backing, page: MetaPage) {
        self.retain(page.addr());
        self.meta[kind as usize].retained += 1;
    }
    pub fn release_meta(&mut self, kind: Backing, page: MetaPage) {
        if self.refs(page.addr()) == 1 {
            self.meta[kind as usize].live -= 1;
        }
        self.release(page.addr());
    }
    pub fn import_meta(&mut self, kind: Backing, src: MetaPage) -> MetaPage {
        self.meta[kind as usize].imported += 1;
        MetaPage::new(self.new_meta(kind, src.addr()))
    }
    pub fn meta_cost(&self, frame: MetaPage) -> usize {
        usize::from(!frame.present() || self.refs(frame.addr()) > 1)
    }
    pub fn writable_meta(&mut self, kind: Backing, frame: &mut MetaPage) -> usize {
        if !frame.present() {
            *frame = MetaPage::new(self.new_meta(kind, 0));
        } else if self.refs(frame.addr()) > 1 {
            let old = *frame;
            *frame = MetaPage::new(self.new_meta(kind, old.addr()));
            self.release_meta(kind, old);
            self.meta[kind as usize].cow += 1;
        }
        frame.addr()
    }
    pub fn invalidate_hash(&mut self, pa: usize) {
        if pa != 0 {
            let key = self.index(pa);
            if let Some(hashes) = self.hashes.as_deref_mut() {
                hashes[key] = 0;
            }
        }
    }
    pub fn page_hash(&mut self, pa: usize) -> (u64, bool) {
        let key = self.index(pa);
        let cached = self.hashes.as_deref().unwrap()[key];
        if cached != 0 {
            return (cached, true);
        }
        let mut h: u64 = 0x243f_6a88_85a3_08d3;
        let base = pa as *const u64;
        for i in 0..(PAGE / 8) {
            let w = unsafe { ptr::read(base.add(i)) };
            h = h
                .wrapping_add(w ^ 0x9e37_79b9_7f4a_7c15)
                .wrapping_mul(0xbf58_476d_1ce4_e5b9);
            h ^= h >> 30;
        }
        h = splitmix64(h) | 1;
        self.hashes.as_deref_mut().unwrap()[key] = h;
        (h, false)
    }
}

pub fn splitmix64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[derive(Clone, Copy)]
pub struct Pages {
    frames: [usize; SLOTS],
}
impl Pages {
    pub const EMPTY: Self = Self { frames: [0; SLOTS] };
    pub fn frames(self) -> [usize; SLOTS] {
        self.frames
    }
    pub fn retain(self, pool: &mut Pool) {
        for p in self.frames {
            if p != 0 {
                pool.retain(p)
            }
        }
    }
    pub fn release(&mut self, pool: &mut Pool) {
        for p in &mut self.frames {
            if *p != 0 {
                pool.release(*p);
                *p = 0
            }
        }
    }
    // The planner has checked the immutable image and task identity. Apply
    // a captured private chunk without binding or running the worker.
    pub fn apply_patch(&mut self, pool: &mut Pool, offset: usize, data: &[u64]) {
        let page = &mut self.frames[offset / PAGE];
        let at = offset % PAGE;
        debug_assert!(
            *page != 0 && at.is_multiple_of(8) && at + core::mem::size_of_val(data) <= PAGE
        );
        if pool.refs(*page) > 1 {
            let copy = pool.copy(*page);
            pool.release(*page);
            pool.copied += 1;
            *page = copy;
        }
        pool.invalidate_hash(*page);
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), (*page + at) as *mut u64, data.len()) }
    }
    /// Across harts there is no shared writable page or shared allocator.
    pub fn import(&mut self, pool: &mut Pool, src: Self) {
        self.release(pool);
        for (dst, old) in self.frames.iter_mut().zip(src.frames) {
            if old != 0 {
                *dst = pool.copy(old)
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Shared {
    pub frames: [usize; SHARED_PAGES],
}
impl Shared {
    pub const EMPTY: Self = Self {
        frames: [0; SHARED_PAGES],
    };
    pub fn retain(&self, pool: &mut Pool) {
        for p in self.frames {
            if p != 0 {
                pool.retain(p)
            }
        }
    }
    pub fn release(&mut self, pool: &mut Pool) {
        for p in &mut self.frames {
            if *p != 0 {
                pool.release(*p);
                *p = 0
            }
        }
    }
    pub fn import(&mut self, pool: &mut Pool, src: Self) {
        self.release(pool);
        for (dst, old) in self.frames.iter_mut().zip(src.frames) {
            if old != 0 {
                *dst = pool.copy(old)
            }
        }
    }
}

pub fn shared_slot(va: usize) -> Option<usize> {
    if (SHARED..SHARED + SHARED_PAGES * PAGE).contains(&va) {
        Some((va - SHARED) / PAGE)
    } else {
        None
    }
}

// Even with a full trace, all marks and all images, a hart's page pool
// is bounded. Snapshots may copy private and shared pages, never page tables.
const EXTRA: usize = 2;
const MAX_ELF: usize = 2 * 1024 * 1024;
const END: usize = 0x401e0000;
const TEMPLATE_PAGES: usize = (END - IMAGE) / PAGE + STACK;
const TABLE_PAGES: usize = (N + 1) * 4 + 8;
const GROUP_PAGES: usize = SHARED_PAGES + N * SLOTS + crate::history::BLOCKS + crate::disk::PAGES;
const MAX_PAGES: usize = (EXTRA + 1) * TEMPLATE_PAGES
    + TABLE_PAGES
    + SLOTS
    + (1 + crate::versions::MARKS + lk::branch::CAPACITY) * GROUP_PAGES;
const _: () = assert!(MAX_PAGES <= COUNT);
const _: () = assert!(TEMPLATE_PAGES + TABLE_PAGES + GROUP_PAGES <= WORKER_COUNT);
const _: () = assert!(WORKER_COUNT <= COUNT);
const _: () = assert!(ARENA + (COUNT + (crate::HARTS - 1) * WORKER_COUNT) * PAGE <= 0x8400_0000);
extern "C" {
    static mut __elf_staging: [u8; MAX_ELF];
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_end: u8;
    static __kernel_end: u8;
}

#[derive(Clone, Copy)]
struct Table {
    root: usize,
    leaf: usize,
    clock: usize,
    loaded: usize,
}
impl Table {
    const EMPTY: Self = Self {
        root: 0,
        leaf: 0,
        clock: 0,
        loaded: 0,
    };
}

#[derive(Clone, Copy)]
pub struct Program {
    signature: u64,
    template: [usize; 512],
    offsets: [usize; SLOTS],
    count: usize,
    pub entry: usize,
}

#[derive(Clone, Copy)]
pub struct Catalog {
    items: [Program; EXTRA],
    len: usize,
}
impl Catalog {
    pub const EMPTY: Self = Self {
        items: [Program::EMPTY; EXTRA],
        len: 0,
    };
}

pub struct Vm {
    pub pool: Pool,
    boot: Program,
    pub extra: Catalog,
    pub pinned: usize,
    // Only hart 0 exposes this immutable region to its U-mode controller.
    input: Option<&'static [u8]>,
    tables: [Table; N + 1],
}
fn set(table: usize, idx: usize, pa: usize, flags: usize) {
    unsafe {
        ptr::write(
            (table as *mut usize).add(idx),
            ((pa >> 12) << 10) | flags | 1,
        )
    }
}
fn index(va: usize) -> Option<usize> {
    if (IMAGE..STACK_END).contains(&va) {
        Some((va - IMAGE) / PAGE)
    } else {
        None
    }
}
fn page_base(entry: usize) -> usize {
    entry & !MASK
}

impl Program {
    const EMPTY: Self = Self {
        signature: 0,
        template: [0; 512],
        offsets: [0; SLOTS],
        count: 0,
        entry: 0,
    };
    fn free(&mut self, pool: &mut Pool) {
        for &p in &self.template {
            if p != 0 {
                pool.release(page_base(p))
            }
        }
        *self = Self::EMPTY;
    }
    fn install(&mut self, pool: &mut Pool, img: &[u8]) -> Result<(), &'static str> {
        if let Err(e) = self.load_elf(pool, img) {
            self.free(pool);
            return Err(e);
        }
        for i in 0..STACK {
            let idx = 512 - STACK + i;
            self.offsets[self.count] = idx;
            self.template[idx] = pool.alloc() | R | W;
            self.count += 1;
        }
        unsafe { core::arch::asm!("fence.i", options(nostack)) }
        Ok(())
    }
    pub fn executable(&self, va: usize) -> bool {
        va & 1 == 0 && index(va).is_some_and(|i| self.template[i] & X != 0)
    }
    pub fn read_exec_u16(&self, va: usize) -> Option<u16> {
        if va & 1 != 0 {
            return None;
        }
        let idx = index(va)?;
        let slot = self.template[idx];
        if slot & X == 0 {
            return None;
        }
        let pa = page_base(slot) + (va & MASK);
        Some(unsafe { ptr::read(pa as *const u16) })
    }
    fn slot(&self, va: usize) -> Option<usize> {
        let i = index(va)?;
        self.offsets[..self.count].iter().position(|x| *x == i)
    }
    // The SDK emits little-endian ET_EXEC images with page-aligned LOADs.
    // Writable data and .bss are initialized independently for each new task.
    fn load_elf(&mut self, pool: &mut Pool, bytes: &[u8]) -> Result<(), &'static str> {
        let fail = "expected RV64 LP64 ET_EXEC";
        if bytes.len() < 64
            || bytes[..6] != *b"\x7fELF\x02\x01"
            || u16_at(bytes, 16) != 2
            || u16_at(bytes, 18) != 243
            || u32_at(bytes, 48) & 6 != 0
        {
            return Err(fail);
        }
        let e = u64_at(bytes, 24);
        let ph = u64_at(bytes, 32);
        let n = u16_at(bytes, 56);
        if u16_at(bytes, 54) != 56 || ph > bytes.len() || n > (bytes.len() - ph) / 56 {
            return Err("program headers");
        }
        for i in 0..n {
            let header = ph + i * 56;
            match u32_at(bytes, header) {
                1 => {}
                2 | 3 | 7 => return Err("dynamic linking and TLS are unavailable"),
                _ => continue,
            }
            let fl = u32_at(bytes, header + 4);
            let start = u64_at(bytes, header + 8);
            let va = u64_at(bytes, header + 16);
            let bytes_on_disk = u64_at(bytes, header + 32);
            let mem = u64_at(bytes, header + 40);
            if mem == 0 {
                continue;
            }
            if va & MASK != 0
                || !(IMAGE..END).contains(&va)
                || mem > END - va
                || bytes_on_disk > mem
                || start > bytes.len()
                || bytes_on_disk > bytes.len() - start
                || !matches!(fl, 4..=6)
            {
                return Err("LOAD outside SDK layout");
            }
            let flags = match fl {
                5 => R | X,
                6 => R | W,
                _ => R,
            };
            for j in 0..mem.div_ceil(PAGE) {
                let k = (va - IMAGE) / PAGE + j;
                if self.template[k] != 0 {
                    return Err("overlapping LOAD pages");
                }
                if flags & W != 0 {
                    if self.count >= PRIVATE {
                        return Err("too many data pages");
                    }
                    self.offsets[self.count] = k;
                    self.count += 1;
                }
                let pa = pool.alloc();
                let n = bytes_on_disk.saturating_sub(j * PAGE).min(PAGE);
                if n != 0 {
                    unsafe {
                        ptr::copy_nonoverlapping(
                            bytes.as_ptr().add(start + j * PAGE),
                            pa as *mut u8,
                            n,
                        )
                    }
                }
                self.template[k] = pa | flags;
            }
        }
        if !self.executable(e) {
            return Err("no executable entry");
        }
        self.entry = e;
        Ok(())
    }
}

impl Vm {
    pub const EMPTY: Self = Self {
        pool: Pool::EMPTY,
        boot: Program::EMPTY,
        extra: Catalog::EMPTY,
        pinned: 0,
        input: None,
        tables: [Table::EMPTY; N + 1],
    };
    pub fn init(&mut self, hart: usize, img: &'static [u8]) -> Result<(), &'static str> {
        self.pool.base = ARENA
            + if hart == 0 {
                0
            } else {
                (COUNT + (hart - 1) * WORKER_COUNT) * PAGE
            };
        unsafe { self.pool.init(hart) };
        if img.starts_with(b"LKB1") || img.starts_with(b"LKB2") {
            let has_input = img.starts_with(b"LKB2");
            let header = if has_input { 20 } else { 16 };
            if img.len() < header {
                return Err("incomplete boot header");
            }
            let lengths = [u32_at(img, 4), u32_at(img, 8), u32_at(img, 12)];
            let input_len = if has_input { u32_at(img, 16) } else { 0 };
            if lengths[0] == 0
                || (!has_input && lengths[1] == 0)
                || (lengths[1] == 0 && lengths[2] != 0)
                || input_len > lk::INPUT_MAX
                || lengths.iter().sum::<usize>() + input_len != img.len() - header
            {
                return Err("boot image lengths");
            }
            let (mut rest, payload) = img[header..].split_at(img.len() - header - input_len);
            if has_input && hart == 0 {
                self.input = Some(payload);
            }
            self.boot.install(&mut self.pool, &rest[..lengths[0]])?;
            if hart == 0 {
                rest = &rest[lengths[0]..];
                for &len in &lengths[1..] {
                    if len == 0 {
                        break;
                    }
                    self.extra.items[self.pinned].install(&mut self.pool, &rest[..len])?;
                    self.pinned += 1;
                    rest = &rest[len..];
                }
                self.extra.len = self.pinned;
            }
        } else {
            self.boot.install(&mut self.pool, img)?;
        }
        let text_start = ptr::addr_of!(__text_start) as usize;
        let text_end = ptr::addr_of!(__text_end) as usize;
        let rodata_end = ptr::addr_of!(__rodata_end) as usize;
        let kernel_end = ptr::addr_of!(__kernel_end) as usize;
        let k_mid = self.pool.alloc();
        let mut pa = text_start;
        while pa < kernel_end {
            let off = pa - 0x8000_0000;
            let l1 = off / (512 * PAGE);
            let l0 = (off / PAGE) % 512;
            let entry = unsafe { ptr::read((k_mid as *const usize).add(l1)) };
            let k_leaf = if entry & 1 == 0 {
                let leaf = self.pool.alloc();
                set(k_mid, l1, leaf, 0);
                leaf
            } else {
                (entry >> 10) << 12
            };
            let flags = if pa < text_end {
                R | X | G | AD
            } else if pa < rodata_end {
                R | G | AD
            } else {
                R | W | G | AD
            };
            set(k_leaf, l0, pa, flags);
            pa += PAGE;
        }
        for table in &mut self.tables {
            let root = self.pool.alloc();
            let mid = self.pool.alloc();
            let leaf = self.pool.alloc();
            let clock = self.pool.alloc();
            *table = Table {
                root,
                leaf,
                clock,
                loaded: usize::MAX,
            };
            set(root, 2, k_mid, 0);
            set(root, IMAGE >> 30, mid, 0);
            set(mid, 0, leaf, 0);
        }
        crate::arch::fence_all();
        Ok(())
    }
    /// The initrd starts above every hart's arena and is never reused.
    /// No guest pointer or file format is needed for a bounded input read.
    pub fn input(&self, offset: usize) -> Reply {
        let data = self.input.unwrap_or_default();
        let Some(rest) = data.get(offset..) else {
            return Reply::error(err::RANGE);
        };
        let n = rest.len().min(32);
        let mut buf = [0u8; 32];
        buf[..n].copy_from_slice(&rest[..n]);
        Reply::data(
            data.len(),
            n,
            u64_at(&buf, 0),
            u64_at(&buf, 8),
            u64_at(&buf, 16),
            u64_at(&buf, 24),
        )
    }
    pub fn program(&self, image: usize) -> Option<&Program> {
        if image == 0 {
            Some(&self.boot)
        } else {
            self.extra.items[..self.extra.len].get(image - 1)
        }
    }
    /// The initial program pages are immutable, including those used to
    /// seed writable data. Hash only on first use by the controller's ADAPT.
    pub fn program_signature(&mut self, image: usize) -> u64 {
        let p = if image == 0 {
            &mut self.boot
        } else {
            &mut self.extra.items[image - 1]
        };
        if p.signature == 0 {
            let mut key = splitmix64(p.entry as u64);
            for (index, &pte) in p.template.iter().enumerate() {
                if pte != 0 {
                    let (hash, _) = self.pool.page_hash(page_base(pte));
                    let layout = ((index * PAGE) | (pte & MASK)) as u64;
                    key = splitmix64(key ^ layout).wrapping_add(hash);
                }
            }
            p.signature = key | 1;
        }
        p.signature
    }
    pub fn info(&self, image: usize) -> Reply {
        let Some(p) = self.program(image) else {
            return Reply::error(err::NOENT);
        };
        let shared = p.template.iter().filter(|&&x| x != 0 && x & W == 0).count();
        Reply::data(
            p.entry,
            shared,
            p.count - STACK,
            STACK,
            self.extra.len + 1,
            EXTRA + 1,
        )
    }
    pub fn load(&mut self, va: usize, length: usize) -> Reply {
        if self.extra.len == EXTRA {
            return Reply::error(err::FULL);
        }
        if length == 0 || length > MAX_ELF {
            return Reply::error(err::RANGE);
        }
        // Hart 0 processes LOAD synchronously. The staging area never
        // aliases the program pages, which live above the first arena.
        let buf = unsafe {
            core::slice::from_raw_parts_mut(ptr::addr_of_mut!(__elf_staging).cast::<u8>(), length)
        };
        if self.read_root(va, buf).is_none() {
            return Reply::error(err::RANGE);
        }
        let p = &mut self.extra.items[self.extra.len];
        if p.install(&mut self.pool, buf).is_err() {
            return Reply::error(err::ARG);
        }
        self.extra.len += 1;
        Reply::data(
            self.extra.len,
            p.entry,
            p.count - STACK,
            STACK,
            self.extra.len + 1,
            EXTRA + 1,
        )
    }
    fn invalidate_workers(&mut self) {
        for t in &mut self.tables[1..] {
            t.loaded = usize::MAX
        }
    }
    // Only the main hart owns the extra immutable templates and frees them.
    // It does so after every secondary has signalled DONE.
    pub fn unload_extra(&mut self) {
        for p in &mut self.extra.items[self.pinned..self.extra.len] {
            p.free(&mut self.pool)
        }
        self.extra.len = self.pinned;
        self.invalidate_workers();
    }
    pub fn borrow_extra(&mut self, extra: &Catalog) {
        self.extra = *extra;
        self.invalidate_workers();
        unsafe { core::arch::asm!("fence.i", options(nostack)) }
    }
    pub fn fresh(&mut self, image: usize) -> Pages {
        let p = if image == 0 {
            &self.boot
        } else {
            &self.extra.items[image - 1]
        };
        let mut pages = Pages::EMPTY;
        for (k, idx) in p.offsets[..p.count].iter().copied().enumerate() {
            pages.frames[k] = self.pool.copy(page_base(p.template[idx]));
        }
        pages
    }
    pub fn satp(&self, id: usize) -> usize {
        (8usize << 60) | ((id + 1) << 44) | (self.tables[id].root >> 12)
    }
    pub fn read_insn(&self, image: usize, pc: usize) -> Option<(u32, usize)> {
        let p = self.program(image)?;
        let lo = p.read_exec_u16(pc)?;
        if lo & 3 != 3 {
            Some((lo as u32, 2))
        } else {
            let hi = p.read_exec_u16(pc.checked_add(2)?)?;
            Some(((lo as u32) | ((hi as u32) << 16), 4))
        }
    }
    pub fn ensure_shared_writable(&mut self, shared: &mut Shared, page: usize) -> usize {
        if shared.frames[page] == 0 {
            shared.frames[page] = self.pool.alloc();
        } else {
            let pa = shared.frames[page];
            if self.pool.refs(pa) > 1 {
                shared.frames[page] = self.pool.copy(pa);
                self.pool.release(pa);
                self.pool.copied += 1;
            }
        }
        let pa = shared.frames[page];
        self.pool.invalidate_hash(pa);
        pa
    }
    pub fn read_shared_bytes(shared: &Shared, offset: usize, dst: &mut [u8]) {
        for (i, slot) in dst.iter_mut().enumerate() {
            let off = offset + i;
            let page = off / PAGE;
            let in_page = off % PAGE;
            let pa = shared.frames[page];
            *slot = if pa == 0 {
                0
            } else {
                unsafe { ptr::read((pa + in_page) as *const u8) }
            };
        }
    }
    pub fn write_shared_bytes(&mut self, shared: &mut Shared, offset: usize, src: &[u8]) {
        for (i, &byte) in src.iter().enumerate() {
            let off = offset + i;
            let page = off / PAGE;
            let in_page = off % PAGE;
            let pa = self.ensure_shared_writable(shared, page);
            unsafe { ptr::write((pa + in_page) as *mut u8, byte) };
        }
    }
    pub fn bind(&mut self, id: usize, image: usize, pages: &Pages) {
        let p = if image == 0 {
            &self.boot
        } else {
            &self.extra.items[image - 1]
        };
        let table = &mut self.tables[id];
        let mut dirty = false;
        if table.loaded != image {
            unsafe { ptr::write_bytes(table.leaf as *mut u8, 0, PAGE) }
            for (i, slot) in p.template.iter().copied().enumerate() {
                if slot != 0 && slot & W == 0 {
                    set(table.leaf, i, page_base(slot), (slot & MASK) | U | AD)
                }
            }
            set(table.leaf, (CLOCK - IMAGE) / PAGE, table.clock, U | R | AD);
            table.loaded = image;
            dirty = true;
        }
        for (k, idx) in p.offsets[..p.count].iter().copied().enumerate() {
            let pa = pages.frames[k];
            let mode = if self.pool.refs(pa) > 1 { COW } else { W };
            let pte = ((pa >> 12) << 10) | R | mode | U | AD | 1;
            let prev = unsafe { ptr::read((table.leaf as *const usize).add(idx)) };
            if prev != pte {
                unsafe { ptr::write((table.leaf as *mut usize).add(idx), pte) };
                dirty = true;
            }
        }
        if dirty {
            crate::arch::fence_asid(id + 1);
        }
    }
    pub fn clock(&self, id: usize, quanta: usize, ticks: usize) {
        let clk = self.tables[id].clock as *mut usize;
        unsafe {
            ptr::write_volatile(clk, quanta);
            ptr::write_volatile(clk.add(1), ticks)
        }
    }
    pub fn details(&self, image: usize, pages: &Pages, va: usize) -> Option<lk::Reply> {
        let slot = self.program(image)?.slot(va)?;
        let pa = pages.frames[slot];
        let count = self.pool.refs(pa);
        Some(lk::Reply::data(
            self.pool.index(pa) + 1,
            count,
            (count > 1) as usize,
            slot,
            0,
            0,
        ))
    }
    pub fn resolve_write(&mut self, id: usize, image: usize, pages: &mut Pages, va: usize) -> bool {
        let p = self.program(image).unwrap();
        let Some(k) = p.slot(va) else { return false };
        let idx = p.offsets[k];
        let leaf = self.tables[id].leaf;
        let pte = unsafe { ptr::read((leaf as *const usize).add(idx)) };
        if pte & COW == 0 {
            return false;
        }
        let pa = pages.frames[k];
        self.pool.faults += 1;
        if self.pool.refs(pa) > 1 {
            pages.frames[k] = self.pool.copy(pa);
            self.pool.release(pa);
            self.pool.copied += 1;
        }
        set(leaf, idx, pages.frames[k], R | W | U | AD);
        crate::arch::fence_page(va & !MASK, id + 1);
        true
    }
    pub fn invalidate_writable(&mut self, id: usize, image: usize, pages: &Pages) {
        let p = if image == 0 {
            &self.boot
        } else {
            &self.extra.items[image - 1]
        };
        let leaf = self.tables[id].leaf;
        for (k, idx) in p.offsets[..p.count].iter().copied().enumerate() {
            let pte = unsafe { ptr::read((leaf as *const usize).add(idx)) };
            if pte & W != 0 {
                self.pool.invalidate_hash(pages.frames[k]);
            }
        }
    }
    pub fn read_root(&self, mut va: usize, mut dst: &mut [u8]) -> Option<()> {
        while !dst.is_empty() {
            let i = index(va)?;
            let pte = unsafe { ptr::read((self.tables[0].leaf as *const usize).add(i)) };
            if pte & (R | U | 1) != R | U | 1 {
                return None;
            }
            let offset = va & MASK;
            let addr = ((pte >> 10) << 12) + offset;
            let n = dst.len().min(PAGE - offset);
            unsafe { ptr::copy_nonoverlapping(addr as *const u8, dst.as_mut_ptr(), n) }
            dst = &mut dst[n..];
            va += n;
        }
        Some(())
    }
    pub fn read_task(&self, id: usize, mut va: usize, mut dst: &mut [u8]) -> Option<()> {
        while !dst.is_empty() {
            let i = index(va)?;
            let pte = unsafe { ptr::read((self.tables[id].leaf as *const usize).add(i)) };
            if pte & (R | U | 1) != R | U | 1 {
                return None;
            }
            let offset = va & MASK;
            let addr = ((pte >> 10) << 12) + offset;
            let n = dst.len().min(PAGE - offset);
            unsafe { ptr::copy_nonoverlapping(addr as *const u8, dst.as_mut_ptr(), n) }
            dst = &mut dst[n..];
            va += n;
        }
        Some(())
    }
    pub fn private_cost(
        &self,
        image: usize,
        pages: &Pages,
        mut va: usize,
        mut len: usize,
    ) -> Option<usize> {
        let p = self.program(image)?;
        let mut copies = 0;
        while len != 0 {
            let k = p.slot(va)?;
            copies += usize::from(self.pool.refs(pages.frames[k]) > 1);
            let n = len.min(PAGE - (va & MASK));
            va = va.checked_add(n)?;
            len -= n;
        }
        Some(copies)
    }
    pub fn write_task(
        &mut self,
        id: usize,
        image: usize,
        pages: &mut Pages,
        mut va: usize,
        mut src: &[u8],
    ) -> Option<()> {
        let p = if image == 0 {
            &self.boot
        } else {
            self.extra.items[..self.extra.len].get(image - 1)?
        };
        self.private_cost(image, pages, va, src.len())?;
        let leaf = self.tables[id].leaf;
        while !src.is_empty() {
            let k = p.slot(va)?;
            let idx = p.offsets[k];
            let mut pa = pages.frames[k];
            if self.pool.refs(pa) > 1 {
                let copy = self.pool.copy(pa);
                self.pool.release(pa);
                pages.frames[k] = copy;
                self.pool.copied += 1;
                pa = copy;
                set(leaf, idx, pa, R | W | U | AD);
                crate::arch::fence_page(va & !MASK, id + 1);
            }
            self.pool.invalidate_hash(pa);
            let offset = va & MASK;
            let n = src.len().min(PAGE - offset);
            unsafe { ptr::copy_nonoverlapping(src.as_ptr(), (pa + offset) as *mut u8, n) };
            src = &src[n..];
            va += n;
        }
        Some(())
    }
}
fn u16_at(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap()) as usize
}
fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
}
fn u64_at(b: &[u8], i: usize) -> usize {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap()) as usize
}
