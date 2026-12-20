//! The S-mode kernel uses physical addresses. Each U task gets three page-table
//! pages, one accounting page, one data page and two stack pages.
use abi::{CLOCK, IMAGE, PRIVATE, STACK_END};
use core::ptr;

pub const PAGE: usize = 4096;
const V: usize = 1;
const R: usize = 2;
const W: usize = 4;
const X: usize = 8;
const U: usize = 16;
const AD: usize = 0xc0;

extern "C" {
    static __kernel_end: u8;
}

#[derive(Copy, Clone)]
pub struct Image {
    pub base: usize,
    pub pages: usize,
}

impl Image {
    pub const NONE: Self = Self { base: 0, pages: 0 };
}

pub struct Pool {
    next: usize,
    end: usize,
    recycled: usize,
    pub used: usize,
    pub peak: usize,
    pub capacity: usize,
    pub worker: Image,
    pub desk: Image,
}

impl Pool {
    pub const EMPTY: Self = Self {
        next: 0,
        end: 0,
        recycled: 0,
        used: 0,
        peak: 0,
        capacity: 0,
        worker: Image::NONE,
        desk: Image::NONE,
    };

    pub fn init(&mut self, dtb: usize, desk: Image, worker: &[u8]) {
        self.next = ptr::addr_of!(__kernel_end) as usize;
        // The DTB sits in the final portion of RAM. Leave it intact.
        self.end = dtb & !(PAGE - 1);
        self.desk = desk;
        self.capacity = (self.end - self.next) / PAGE - desk.pages;
        self.worker = Image {
            base: self.next,
            pages: worker.len().div_ceil(PAGE),
        };
        for src in worker.chunks(PAGE) {
            let addr = self.alloc();
            unsafe {
                ptr::copy_nonoverlapping(src.as_ptr(), addr as *mut u8, src.len());
            }
        }
        unsafe {
            core::arch::asm!("fence.i");
        }
    }

    fn alloc(&mut self) -> usize {
        let addr = if self.recycled != 0 {
            let addr = self.recycled;
            self.recycled = unsafe { ptr::read(addr as *const usize) };
            addr
        } else {
            if self.next == self.desk.base {
                self.next += self.desk.pages * PAGE;
            }
            if self.next >= self.end {
                panic!("out of frames");
            }
            self.next += PAGE;
            self.next - PAGE
        };
        self.used += 1;
        self.peak = self.peak.max(self.used);
        unsafe {
            ptr::write_bytes(addr as *mut u8, 0, PAGE);
        }
        addr
    }

    fn release(&mut self, addr: usize) {
        unsafe {
            ptr::write(addr as *mut usize, self.recycled);
        }
        self.recycled = addr;
        self.used -= 1;
    }
}

#[derive(Clone, Copy)]
pub struct Space {
    pub root: usize,
    pub image: Image,
    middle: usize,
    leaves: usize,
    private: [usize; 4],
}

fn set(table: usize, slot: usize, pa: usize, flags: usize) {
    let entry = ((pa >> 12) << 10) | flags | V;
    unsafe {
        ptr::write((table as *mut usize).add(slot), entry);
    }
}

impl Space {
    pub const EMPTY: Self = Self {
        root: 0,
        image: Image::NONE,
        middle: 0,
        leaves: 0,
        private: [0; 4],
    };

    pub fn new(pool: &mut Pool, image: Image) -> Self {
        let s = Self {
            root: pool.alloc(),
            image,
            middle: pool.alloc(),
            leaves: pool.alloc(),
            private: core::array::from_fn(|_| pool.alloc()),
        };
        // Identity mappings for devices and the supervisor. User range starts at 1 GiB.
        set(s.root, 0, 0, R | W | AD);
        set(s.root, 2, 0x8000_0000, R | W | X | AD);
        set(s.root, IMAGE >> 30, s.middle, 0);
        set(s.middle, 0, s.leaves, 0);
        for i in 0..image.pages {
            set(s.leaves, i, image.base + i * PAGE, R | X | U | AD);
        }
        for (i, va) in [CLOCK, PRIVATE, STACK_END - 2 * PAGE, STACK_END - PAGE]
            .iter()
            .enumerate()
        {
            let access = if i == 0 { R } else { R | W };
            set(s.leaves, (va - IMAGE) / PAGE, s.private[i], access | U | AD);
        }
        s
    }

    pub fn charge(&self, ticks: usize) {
        unsafe {
            ptr::write_volatile(self.private[0] as *mut usize, ticks);
        }
    }

    pub fn read(&self) -> abi::Packet {
        unsafe { ptr::read(self.private[1] as *const abi::Packet) }
    }

    pub fn write(&self, packet: abi::Packet) {
        unsafe {
            ptr::write(self.private[1] as *mut abi::Packet, packet);
        }
    }

    pub fn ballot(&self, data: abi::Ballot) {
        unsafe {
            ptr::write(self.private[1] as *mut abi::Ballot, data);
        }
    }

    pub fn copy_state(&self, to: Self) {
        for (src, dst) in self.private.into_iter().zip(to.private) {
            unsafe {
                ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, PAGE);
            }
        }
    }

    pub fn free(&mut self, pool: &mut Pool) {
        if self.root == 0 {
            return;
        }
        for addr in self.private {
            pool.release(addr);
        }
        pool.release(self.leaves);
        pool.release(self.middle);
        pool.release(self.root);
        *self = Self::EMPTY;
    }
}
