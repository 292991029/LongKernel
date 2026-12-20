//! Merge sector overlays. Use --fail-write 1 on a fresh temporary disk.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn writer(arg: usize, id: usize) -> ! {
    let v = arg & 255;
    let sector = arg >> 8;
    let buf = [v as u8; 512];
    k::blk_write(sector, buf.as_ptr() as usize)
        .result()
        .unwrap();
    if sector < 8 {
        k::blk_flush().result().unwrap();
    }
    k::emit(v, id).result().unwrap();
    k::exit(v)
}
extern "C" fn reader(count: usize, id: usize) -> ! {
    let mut sum = 0usize;
    let mut buf = [0u8; 512];
    for sector in 0..count {
        k::blk_read(sector, buf.as_mut_ptr() as usize)
            .result()
            .unwrap();
        if buf.iter().any(|&v| v != buf[0]) {
            k::exit(200);
        }
        sum += buf[0] as usize;
    }
    k::emit(sum, id).result().unwrap();
    k::exit(sum)
}
extern "C" fn flush(_: usize, id: usize) -> ! {
    let n = k::blk_flush().result().unwrap().a;
    k::emit(n, id).result().unwrap();
    k::exit(n)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for (sector, v) in [(0, 10), (1, 32), (0, 13), (9, 17), (10, 18)] {
        k::spawn(writer, (sector << 8) | v, 1, 0, true)
            .result()
            .unwrap();
    }
    k::spawn(reader, 1, 1, 0, true).result().unwrap();
    k::spawn(reader, 2, 1, 0, true).result().unwrap();
    k::spawn(flush, 0, 1, 0, true).result().unwrap();

    let a = isolated(0, 1);
    let b = isolated(0, 2);
    let other = isolated(0, 3);
    let x = isolated(0, 4);
    let y = isolated(0, 5);
    let read = isolated(0, 6);
    let before = main_image();
    assert_eq!(join(x, y, m::APPLY | m::SERIAL).e, m::QUEUE);
    assert_eq!(join(a, other, m::APPLY | m::SERIAL).e, m::DISK_WRITE);
    assert_eq!(report(m::EVIDENCE, 0, 1).d, 1);
    assert_eq!(join(a, read, m::APPLY).e, m::DISK_READ);
    assert_eq!(report(m::EVIDENCE, 0, 1).f, 1);
    assert_eq!(before, main_image());
    assert_eq!(join(a, read, m::APPLY | m::SERIAL).a, m::APPLIED);
    assert_eq!(report(m::ORDER, 0, 0).a, read);
    assert_eq!(join(b, 0, m::APPLY).a, m::APPLIED);
    assert_eq!((k::disk_info().c, k::disk_info().d), (3, 0));
    assert_eq!(join(other, 0, m::APPLY).e, m::DISK_WRITE | m::DISK_READ);
    let merged = main_image();
    assert_eq!(k::commit().code, err::STATE);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(main_image(), merged);
    assert_eq!(info(x, b::DISK).b, 1);
    let retry = k::commit().result().unwrap();
    assert_eq!((retry.a, retry.d), (3, 2));
    stale(other);
    for expected in [0, 10, 32] {
        assert_eq!(k::take().result().unwrap().b, expected);
    }

    let probe = isolated(0, 7);
    let pending = isolated(0, 4);
    assert_eq!(join(pending, probe, m::APPLY).d, 2);
    assert_eq!(k::task(7).c, 42);
    assert_eq!((k::disk_info().c, k::disk_info().d), (0, 1));
    // Both siblings consume the same inherited queue entry.
    let first = isolated(0, 5);
    let second = isolated(0, 8);
    assert_eq!(join(first, second, m::APPLY).e & m::QUEUE, m::QUEUE);
    assert_eq!(join(second, 0, m::APPLY).a, m::APPLIED);
    assert_eq!((k::disk_info().c, k::disk_info().d), (1 << 9, 0));
    post(&[42, 17, 1]);
    assert_eq!(k::reset().a, base);
    k::println!("MERGE DISK PASS | sectors=0,1,9 retry=ok sum=42 queue=isolated stale=0");
    k::exit(0)
}
