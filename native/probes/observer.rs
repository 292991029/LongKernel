//! A second standalone ELF. Turn a violated precondition into a U-mode
//! exception after a conflicting read, within the same dispatch.
#![no_std]
#![no_main]
use lk as k;

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(expected: usize, _: usize) -> ! {
    let value = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
    if value != expected {
        unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
    }
    k::exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    k::exit(101)
}
