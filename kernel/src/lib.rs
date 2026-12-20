//! Common kernel mechanisms. The lab monitor is linked into only one binary.
#![no_std]

core::arch::global_asm!(include_str!("start.S"));

pub mod arch;
pub mod desk;
pub mod fdt;
pub mod memory;
pub mod task;
pub mod uart;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    log!("KERNEL PANIC {}", info);
    uart::poweroff(1)
}
