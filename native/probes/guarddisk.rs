//! The losing branch flushes the wrong sector value and emits it. Both
//! effects must disappear, even when a later physical commit fails once.
#![no_std]
#![no_main]
use lk::{self as k, err, event, guard as g, policy as p, stop};

fn write(lba: usize, value: u8) {
    let buf = [value; 512];
    k::blk_write(lba, buf.as_ptr() as usize).result().unwrap();
}
fn read(lba: usize) -> usize {
    let mut buf = [0u8; 512];
    k::blk_read(lba, buf.as_mut_ptr() as usize)
        .result()
        .unwrap();
    assert!(buf.iter().all(|&v| v == buf[0]));
    buf[0] as usize
}
extern "C" fn consume(_: usize, id: usize) -> ! {
    write(15, 15);
    k::blk_flush().result().unwrap();
    write(8, 8);
    k::yield_now();
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
    write(0, value as u8);
    write(1, 1);
    if value != 77 {
        write(9, 99);
    }
    k::blk_flush().result().unwrap();
    k::emit(value, id).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(value)
}
extern "C" fn produce(_: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    unsafe {
        core::ptr::write_volatile(k::SHARED as *mut usize, 77);
    }
    k::unlock(0).result().unwrap();
    k::exit(77)
}
extern "C" fn reader(_: usize, _: usize) -> ! {
    let mut seen = 0;
    for (slot, expected) in [(0, 77), (1, 1), (8, 8), (9, 0), (15, 15)] {
        if read(slot) == expected {
            seen += 1;
        }
    }
    k::exit(seen)
}
fn key() -> [usize; 5] {
    let d = k::digest(1).result().unwrap();
    let s = k::disk_info();
    [d.a, d.b, s.c, s.d, k::head().a]
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    k::spawn(consume, 0, 9, 0, false).result().unwrap();
    k::spawn(produce, 0, 1, 0, false).result().unwrap();
    k::spawn(reader, 0, 1, 0, true).result().unwrap();
    let r = k::run(p::FIXED, event::YIELD, 1, k::ANY, 32, 0)
        .result()
        .unwrap();
    assert_eq!(r.a, stop::EVENT);
    let old = key();
    assert_eq!((old[2], old[3], k::disk_pending(0).a), (1 << 15, 1, 8));
    assert_eq!(k::snap_stats(2).a, 2);
    let attempts = [p::FIXED, k::guard_plan(p::FIXED, &[2])];
    let wrong = k::guard(&attempts, 64, 0, 1, 999).result().unwrap();
    assert_eq!((wrong.a, wrong.d), (g::EXHAUSTED, stop::MISMATCH));
    assert_eq!(key(), old);
    assert_eq!((k::disk_pending(0).a, k::snap_stats(2).a), (8, 2));
    assert_eq!(k::take().code, err::NOENT);
    let clean = k::guard(&attempts, 64, 0, 1, 77).result().unwrap();
    assert_eq!(
        (clean.a, clean.b, clean.d),
        (g::RECOVERED, 2, stop::MISMATCH)
    );
    assert_eq!(k::attempt(2, 1).d > 0, harts > 1);
    assert_eq!((k::disk_info().c, k::disk_info().d), (0x8103, 0));
    assert_eq!(k::take().code, err::NOENT);
    let chosen = key();
    assert_eq!(k::commit().code, err::STATE);
    assert_eq!(key(), chosen);
    assert_eq!(k::take().code, err::NOENT);
    let done = k::commit().result().unwrap();
    assert_eq!((done.a, done.b, done.d), (1, 1, 4));
    let mail = k::take().result().unwrap();
    assert_eq!((mail.b, mail.d, mail.f), (77, 1, 1));
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::snap_stats(2).a, 0);
    k::start(3).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    assert_eq!(k::task(3).c, 5);
    assert_eq!(k::reset().a, base);
    k::println!("GUARD DISK PASS | original_queue=8 restored=ok lost_lba9=0 commit_retry=1 receipts=1 harts={}",harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
