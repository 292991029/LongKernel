//! Standalone worker paired with racer.c role 0. The writer must go first.
//! Mode 0 checks a precondition under the lock. Mode 1 deliberately reads
//! outside it, so a future store has no happens-before edge from the load.
#![no_std]
#![no_main]
use lk as k;

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(mode: usize, tid: usize) -> ! {
    k::lock(0).result().unwrap();
    if mode == 1 {
        k::unlock(0).result().unwrap();
    }
    let input = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
    k::emit(input, tid).result().unwrap();
    if mode == 0 {
        if input != 1 {
            unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
        }
        k::unlock(0).result().unwrap();
    }
    k::exit(input)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    k::exit(202)
}
