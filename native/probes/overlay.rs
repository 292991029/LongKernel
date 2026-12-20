//! Exercise all 16 LBAs, COW and one failed commit on a disposable disk.
#![no_std]
#![no_main]
use lk::{self as k, err, event, policy, stop};

fn write(lba: usize, byte: u8) -> k::Reply {
    let buf = [byte; 512];
    k::blk_write(lba, buf.as_ptr() as usize)
}
extern "C" fn writer(_: usize, _: usize) -> ! {
    for half in [0, 8] {
        for j in 0..8 {
            let lba = half + j;
            assert_eq!(write(lba, lba as u8 + 1).result().unwrap().a, j + 1);
        }
        assert_eq!(write(0, 200).code, err::FULL);
        assert_eq!(k::blk_flush().result().unwrap().a, 8);
    }
    write(0, 77).result().unwrap();
    k::yield_now();
    write(8, 88).result().unwrap();
    write(0, 99).result().unwrap();
    k::yield_now();
    assert_eq!(k::blk_flush().result().unwrap().a, 3);
    k::exit(0)
}

extern "C" fn read_all(_: usize, _: usize) -> ! {
    let mut sector = [0u8; 512];
    let mut pair = 0;
    for lba in 0..16 {
        k::blk_read(lba, sector.as_mut_ptr() as usize)
            .result()
            .unwrap();
        let v = sector[0];
        assert!(sector.iter().all(|&b| b == v));
        match lba {
            0 => pair = v as usize,
            8 => pair |= (v as usize) << 8,
            _ => assert_eq!(v, lba as u8 + 1),
        }
    }
    k::exit(pair)
}
fn verify(low: usize, high: usize) {
    k::start(2).result().unwrap();
    assert_eq!(k::finish(policy::FIXED).result().unwrap().a, stop::FINISHED);
    assert_eq!(k::task(2).c, low | (high << 8));
}
fn next() {
    let r = k::run(policy::FIXED, event::YIELD, 1, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!((r.a, r.c), (stop::EVENT, event::YIELD));
}
fn stats() -> k::Reply {
    k::snap_stats(2).result().unwrap()
}
fn digest() -> (usize, usize) {
    let d = k::digest(0).result().unwrap();
    (d.a, d.b)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let baseline = k::memory().a;
    assert_eq!((stats().a, stats().f), (0, 8));
    k::spawn(writer, 0, 1, 0, false).result().unwrap();
    k::spawn(read_all, 0, 1, 0, true).result().unwrap();
    next();
    let init = digest();
    let m = k::save().result().unwrap().a;
    assert_eq!((stats().a, stats().c, stats().d), (3, 3, 0));
    assert_eq!((k::disk_info().c, k::disk_info().d), (0xffff, 1));
    next();
    assert_eq!((stats().a, stats().d), (4, 1));
    assert_eq!(k::restore(m, 1).result().unwrap().a, 1);
    assert_eq!((stats().a, k::disk_info().d), (3, 1));
    assert_eq!(k::disk_pending(0).a, 0);
    k::restore(m, 0).result().unwrap();
    assert_eq!(digest(), init);
    if harts > 1 {
        k::race(policy::FIXED, event::YIELD, 1, k::ANY, 128, 0)
            .result()
            .unwrap();
        assert_eq!(k::lane(1, 0).a, stop::EVENT);
        k::adopt(1).result().unwrap();
        assert_eq!((stats().a, stats().e), (6, 3));
        assert_eq!(k::cause(m, 1, 2).code, err::STALE);
        assert_eq!(k::disk_pending(1).result().unwrap().a, 8);
        k::disk_crash(3).result().unwrap();
        verify(77, 88);
        k::restore(m, 0).result().unwrap();
        assert_eq!(digest(), init);
    }
    next();
    let full = k::save().result().unwrap().a;
    assert_eq!(k::disk_pending(2).result().unwrap().a, 0);
    let before = stats().d;
    assert_eq!(k::disk_crash(8).code, err::ARG);
    assert_eq!(k::disk_info().d, 3);
    for mask in 0..8 {
        k::restore(full, 0).result().unwrap();
        let copies = stats().d;
        let crash = k::disk_crash(mask).result().unwrap();
        let touched = (mask & 5 != 0) as usize + (mask & 2 != 0) as usize;
        assert_eq!(stats().d - copies, touched);
        assert_eq!(crash.a, mask.count_ones() as usize);
        let low = if mask & 4 != 0 {
            99
        } else if mask & 1 != 0 {
            77
        } else {
            1
        };
        verify(low, if mask & 2 != 0 { 88 } else { 9 });
    }
    k::restore(full, 0).result().unwrap();
    assert_eq!(stats().d - before, 10);
    let unseen = digest();
    assert_eq!(k::commit().code, err::STATE);
    assert_eq!(digest(), unseen);
    assert_eq!(stats().a, 4);
    assert_eq!(k::commit().result().unwrap().d, 16);
    assert_eq!((stats().a, k::disk_info().d), (1, 3));
    verify(99, 88);
    assert_eq!(k::commit().result().unwrap().d, 2);
    assert_eq!(stats().a, 0);
    assert_eq!(k::reset().a, baseline);
    k::println!("OVERLAY PASS | sectors=16 masks=8 queued_cow=1 crash_cow=10 imported={} released=all harts={}",stats().e,harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
