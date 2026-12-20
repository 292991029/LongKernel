//! QEMU virt, RV64IMAC + Sstc. S-mode runs with nested IRQs off per hart.
use core::arch::asm;

#[allow(dead_code)]
pub const SOFT: usize = (1usize << 63) | 1;
pub const TIMER: usize = (1usize << 63) | 5;
#[allow(dead_code)]
pub const EXTERNAL: usize = (1usize << 63) | 9;
pub const ECALL: usize = 8;
pub const TICKS_PER_US: usize = 10;
pub const QUANTUM: usize = 1_000 * TICKS_PER_US;
#[allow(dead_code)]
const CLINT_MSIP: usize = 0x0200_0000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Frame {
    pub x: [usize; 32],
    pub pc: usize,
    pub satp: usize,
}

impl Frame {
    pub const EMPTY: Self = Self {
        x: [0; 32],
        pc: 0,
        satp: 0,
    };

    pub fn new(root: usize, args: [usize; 4]) -> Self {
        let mut f = Self::EMPTY;
        f.pc = abi::IMAGE;
        f.satp = (8usize << 60) | (root >> 12);
        f.x[2] = abi::STACK_END;
        f.x[10..14].copy_from_slice(&args);
        f
    }
}

extern "C" {
    fn trap_vector();
    pub fn enter_task(frame: *const Frame) -> !;
}

pub fn init() {
    unsafe {
        asm!("csrw sscratch, zero", "csrw stvec, {0}", "csrw sie, {1}",
             in(reg) trap_vector as *const () as usize, in(reg) (1usize << 5) | (1usize << 1));
    }
}

#[allow(dead_code)]
#[inline]
pub fn disarm() {
    unsafe {
        asm!("csrw 0x14d, {}", in(reg) usize::MAX, options(nostack));
    }
}

#[allow(dead_code)]
#[inline]
pub fn send_ipi(hart: usize) {
    unsafe {
        asm!("fence rw, o", options(nostack));
        core::ptr::write_volatile((CLINT_MSIP + hart * 4) as *mut u32, 1);
    }
}

#[allow(dead_code)]
#[inline]
pub fn clear_ipi() {
    unsafe {
        asm!("csrc sip, {}", in(reg) 1usize << 1, options(nostack));
    }
}

#[allow(dead_code)]
#[inline]
pub fn fence_asid(asid: usize) {
    unsafe {
        asm!("sfence.vma zero, {}", in(reg) asid, options(nostack));
    }
}

#[allow(dead_code)]
#[inline]
pub fn fence_page(va: usize, asid: usize) {
    unsafe {
        asm!("sfence.vma {}, {}", in(reg) va, in(reg) asid, options(nostack));
    }
}

#[allow(dead_code)]
#[inline]
pub fn fence_all() {
    unsafe {
        asm!("sfence.vma", options(nostack));
    }
}

#[inline]
pub fn now() -> usize {
    let v;
    unsafe {
        asm!("rdtime {}", out(reg) v, options(nostack));
    }
    v
}

#[inline]
pub fn arm(delta: usize) {
    unsafe {
        asm!("csrw 0x14d, {}", in(reg) now().wrapping_add(delta), options(nostack));
    }
}

#[allow(dead_code)]
#[inline]
pub fn set_external(on: bool) {
    let mask = if on {
        (1usize << 9) | (1usize << 5) | (1usize << 1)
    } else {
        (1usize << 5) | (1usize << 1)
    };
    unsafe {
        asm!("csrw sie, {}", in(reg) mask, options(nostack));
    }
}

#[allow(dead_code)]
#[inline]
pub fn sip() -> usize {
    let v: usize;
    unsafe {
        asm!("csrr {}, sip", out(reg) v, options(nostack));
    }
    v
}

#[allow(dead_code)]
#[inline]
pub fn wait_plic() {
    // Wait for SEIP in S-mode with sstatus.SIE == 0 so start.S never sees an S-mode trap.
    arm(QUANTUM);
    unsafe {
        asm!(
            "csrw sie, {external}",
            "wfi",
            "csrw sie, {normal}",
            external = in(reg) (1usize << 9) | (1usize << 5) | (1usize << 1),
            normal = in(reg) (1usize << 5) | (1usize << 1),
            options(nostack)
        );
    }
}

pub fn wait_external() {
    // SEIP wakes WFI without nesting a supervisor trap. Keep a long timer
    // as a fallback for QEMU Win32 character backends with polled input.
    arm(QUANTUM * 8);
    unsafe {
        asm!(
            "csrw sie, {external}",
            "wfi",
            "csrw sie, {timer}",
            external = in(reg) (1usize << 9) | (1usize << 5),
            timer = in(reg) 1usize << 5,
            options(nostack)
        );
    }
}

pub fn idle_tick() {
    let target = now() + QUANTUM;
    arm(QUANTUM);
    while now() < target {
        unsafe {
            asm!("wfi", options(nostack));
        }
    }
}

#[no_mangle]
extern "C" fn fatal_trap(cause: usize, pc: usize, addr: usize) -> ! {
    crate::log!("FATAL trap={} pc={:#x} addr={:#x}", cause, pc, addr);
    crate::uart::poweroff(2)
}
