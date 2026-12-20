//! A separate initial program. Only this file and the shared ABI are linked.
#![no_std]
#![no_main]

use abi::{sys, Packet, CLOCK, PRIVATE};
use core::{arch::asm, fmt::Write, panic::PanicInfo, ptr};

const _: &str = include_str!("../../user/link.ld");

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    for n in 1..=5 {
        while unsafe { ptr::read_volatile(CLOCK as *const usize) } < n {
            core::hint::spin_loop();
        }
        let mut packet = Packet::EMPTY;
        let _ = write!(packet, "Pulse | tick {}", n);
        unsafe {
            ptr::write_volatile(PRIVATE as *mut Packet, packet);
            asm!("ecall", in("a7") sys::PRINT, out("a0") _, options(nostack));
        }
    }
    unsafe { asm!("ecall", in("a7") sys::HALT, options(noreturn)) }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe { asm!("unimp", options(noreturn)) }
}
