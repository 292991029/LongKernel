//! Physical page ownership per hart. Page tables stay with the hart; only
//! writable application frames participate in a version of a task.
use crate::N;
use core::ptr;
use lk::{err, Reply, CLOCK, IMAGE, SHARED, SHARED_PAGES, STACK_END};

pub const PAGE: usize = 4096;
const COUNT: usize = 3072; // 12 MiB per hart in the 48 MiB reserved after the kernel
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

pub struct Pool {
    base: usize,
    next: usize,
    free: usize,
    refs: [u16; COUNT],
    hashes: [u64; COUNT],
    pub used: usize,
    pub peak: usize,
    pub copied: usize,
    pub faults: usize,
}

impl Pool {
    const EMPTY: Self = Self {
        base: 0,
        next: 0,
        free: 0,
        refs: [0; COUNT],
        hashes: [0; COUNT],
        used: 0,
        peak: 0,
        copied: 0,
        faults: 0,
    };

    fn index(&self, pa: usize) -> usize {
        (pa - self.base) / PAGE
    }
    pub fn refs(&self, pa: usize) -> usize {
        self.refs[self.index(pa)] as usize
    }
    pub fn retain(&mut self, pa: usize) {
        let key = self.index(pa);
        self.refs[key] += 1;
    }
    pub fn release(&mut self, pa: usize) {
        let key = self.index(pa);
        self.refs[key] -= 1;
        if self.refs[key] == 0 {
            unsafe { ptr::write(pa as *mut usize, self.free) }
            self.free = pa;
            self.used -= 1;
        }
    }
    fn alloc(&mut self) -> usize {
        let addr = if self.free != 0 {
            let p = self.free;
            self.free = unsafe { ptr::read(p as *const usize) };
            p
        } else {
            assert!(self.next < COUNT);
            let p = self.base + self.next * PAGE;
            self.next += 1;
            p
        };
        self.retain(addr);
        self.hashes[self.index(addr)] = 0;
        self.used += 1;
        self.peak = self.peak.max(self.used);
        unsafe { ptr::write_bytes(addr as *mut u8, 0, PAGE) }
        addr
    }
    fn copy(&mut self, src: usize) -> usize {
        let dest = self.alloc();
        unsafe { ptr::copy_nonoverlapping(src as *const u8, dest as *mut u8, PAGE) }
        dest
    }
    pub fn invalidate_hash(&mut self, pa: usize) {
        if pa != 0 {
            self.hashes[self.index(pa)] = 0;
        }
    }
    pub fn page_hash(&mut self, pa: usize) -> (u64, bool) {
        let key = self.index(pa);
        let cached = self.hashes[key];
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
        self.hashes[key] = h;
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
const MAX_PAGES: usize = (EXTRA + 1) * ((END - IMAGE) / PAGE + STACK)
    + (N + 1) * 4
    + 8
    + (1 + crate::versions::MARKS) * SHARED_PAGES
    + (1 + N * (1 + crate::versions::MARKS)) * SLOTS;
const _: () = assert!(MAX_PAGES <= COUNT);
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
        tables: [Table::EMPTY; N + 1],
    };
    pub fn init(&mut self, hart: usize, img: &[u8]) -> Result<(), &'static str> {
        self.pool.base = ARENA + hart * COUNT * PAGE;
        if img.starts_with(b"LKB1") {
            // Optional boot layout. The three u32 lengths (little endian)
            // refer to independent, unmodified, contiguous ELF files.
            if img.len() < 16 {
                return Err("incomplete boot header");
            }
            let lengths = [u32_at(img, 4), u32_at(img, 8), u32_at(img, 12)];
            if lengths[0] == 0 || lengths[1] == 0 || lengths.iter().sum::<usize>() != img.len() - 16
            {
                return Err("boot image lengths");
            }
            let mut rest = &img[16..];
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
    pub fn program(&self, image: usize) -> Option<&Program> {
        if image == 0 {
            Some(&self.boot)
        } else {
            self.extra.items[..self.extra.len].get(image - 1)
        }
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
        for s in 0..SHARED_PAGES {
            let idx = (SHARED - IMAGE) / PAGE + s;
            let prev = unsafe { ptr::read((table.leaf as *const usize).add(idx)) };
            if prev != 0 {
                unsafe { ptr::write((table.leaf as *mut usize).add(idx), 0) };
                dirty = true;
            }
        }
        if dirty {
            crate::arch::fence_asid(id + 1);
        }
    }
    pub fn resolve_shared(
        &mut self,
        id: usize,
        shared: &mut Shared,
        va: usize,
        write: bool,
    ) -> Option<usize> {
        let s = shared_slot(va)?;
        let idx = (SHARED - IMAGE) / PAGE + s;
        let leaf = self.tables[id].leaf;
        if shared.frames[s] == 0 {
            shared.frames[s] = self.pool.alloc();
        }
        if write {
            let pa = shared.frames[s];
            if self.pool.refs(pa) > 1 {
                shared.frames[s] = self.pool.copy(pa);
                self.pool.release(pa);
                self.pool.copied += 1;
            }
            self.pool.invalidate_hash(shared.frames[s]);
            set(leaf, idx, shared.frames[s], R | W | U | AD);
        } else {
            set(leaf, idx, shared.frames[s], R | U | AD);
        }
        crate::arch::fence_page(va & !MASK, id + 1);
        Some(s)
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
