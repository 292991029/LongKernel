#![no_std]
#![no_main]
#[path = "common/derive_matrix.rs"]
mod matrix;
#[path = "common/merge.rs"]
mod support;

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    matrix::check::<false>()
}
