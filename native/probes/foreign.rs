//! Same single-request protocol as foreign.c, independent binary and layout.
#![no_std]
#![no_main]
use lk as k;

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(delta: usize, id: usize) -> ! {
    let request = k::recv().result().unwrap();
    let value = request.b + delta + 7;
    k::emit(value, id).result().unwrap();
    k::reply(request.a, value, request.c).result().unwrap();
    k::exit(value)
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    k::exit(201)
}
