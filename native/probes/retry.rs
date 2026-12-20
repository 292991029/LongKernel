//! The host injects one VirtIO write error for LBA 1 on a disposable image.
#![no_std]
#![no_main]
use lk::{self as k, err, policy as p};
extern "C" fn writer(_: usize, _: usize) -> ! {
    let buf = [77u8; 512];
    k::blk_write(0, buf.as_ptr() as usize).result().unwrap();
    k::blk_write(1, buf.as_ptr() as usize).result().unwrap();
    k::blk_flush().result().unwrap();
    k::emit(123, 0).result().unwrap();
    k::exit(0)
}
extern "C" fn check(_: usize, _: usize) -> ! {
    let mut buf = [0u8; 512];
    k::blk_read(0, buf.as_mut_ptr() as usize).result().unwrap();
    k::exit(buf[0] as usize)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    k::spawn(writer, 0, 1, 0, false).result().unwrap();
    k::spawn(check, 0, 1, 0, true).result().unwrap();
    let unmodified = k::digest(0).result().unwrap();
    let initial = k::save().result().unwrap().a;
    assert_eq!(k::finish(p::FIXED).result().unwrap().a, k::stop::BLOCKED);
    let before = k::save().result().unwrap().a;
    let c = k::commit();
    let receipt = k::take();
    k::println!(
        "commit={} take={} value={} batch={} persisted_mask={}",
        c.code,
        receipt.code,
        receipt.b,
        receipt.d,
        k::disk_info().c
    );
    assert_eq!((c.code, receipt.code), (err::STATE, err::NOENT));
    assert_eq!(k::disk_info().c, 3);
    k::restore(initial, 0).result().unwrap();
    let restored = k::digest(0).result().unwrap();
    assert_eq!((unmodified.a, unmodified.b), (restored.a, restored.b));
    k::start(2).result().unwrap();
    k::pick(2, 0).result().unwrap();
    k::pick(2, 0).result().unwrap();
    assert_eq!(k::task(2).c, 0);
    k::restore(before, 0).result().unwrap();
    let retry = k::commit().result().unwrap();
    assert_eq!((retry.a, retry.b, retry.d), (1, 1, 2));
    assert_eq!(k::commit().code, err::BUSY);
    let mail = k::take().result().unwrap();
    assert_eq!((mail.b, mail.d), (123, 1));
    assert_eq!(k::take().code, err::NOENT);
    k::reset().result().unwrap();
    k::spawn(writer, 0, 1, 0, false).result().unwrap();
    k::spawn(check, 0, 1, 0, true).result().unwrap();
    let committed = k::digest(0).result().unwrap();
    assert_ne!((unmodified.a, unmodified.b), (committed.a, committed.b));
    k::start(2).result().unwrap();
    k::pick(2, 0).result().unwrap();
    k::pick(2, 0).result().unwrap();
    assert_eq!(k::task(2).c, 77);
    k::println!("COMMIT RETRY PASS | failed_take=NOENT old=0 committed=77 batch=1 receipts=1");
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
