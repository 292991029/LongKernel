//! Standalone worker for the crash and device-error plans. No controller calls.
#![no_std]
#![no_main]
use lk as k;

fn write(lba: usize, value: u8) {
    let data = [value; 512];
    k::blk_write(lba, data.as_ptr() as usize).result().unwrap();
}

fn read(lba: usize) -> u8 {
    let mut data = [0u8; 512];
    k::blk_read(lba, data.as_mut_ptr() as usize)
        .result()
        .unwrap();
    data[0]
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(role: usize, _: usize) -> ! {
    match role {
        0 | 2 => {
            write(0, 77);
            if role == 2 {
                k::blk_flush().result().unwrap();
            }
            write(1, 1);
            k::blk_flush().result().unwrap();
            k::emit(123, 0).result().unwrap();
            k::exit(0)
        }
        1 => {
            let data = read(0);
            let flag = read(1);
            k::exit(if flag == 1 && data != 77 { 99 } else { 0 })
        }
        _ => k::exit(100),
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    k::exit(101)
}
