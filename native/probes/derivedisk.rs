//! Only run with a disposable, initially zero block device. The build
//! operation must never submit a physical sector or publish messages.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, event};
use support::*;

fn read(lba: usize) -> [u8; 512] {
    let mut b = [0; 512];
    k::blk_read(lba, b.as_mut_ptr() as usize).result().unwrap();
    b
}
fn write(lba: usize, v: u8) -> k::Reply {
    let mut b = [0; 512];
    b[511] = v;
    k::blk_write(lba, b.as_ptr() as usize)
}
extern "C" fn io(input: usize, tid: usize) -> ! {
    match tid {
        1 => {
            write(1, input as u8).result().unwrap();
            k::blk_flush().result().unwrap();
        }
        2 => {
            let source = read(1);
            write(2, 42 + source[511] / 2).result().unwrap();
            k::blk_flush().result().unwrap();
            k::emit(66, 2).result().unwrap();
        }
        3 => {
            let data = read(2);
            assert_eq!(data[..511], [0; 511]);
            k::emit(data[511] as usize, 3).result().unwrap();
        }
        4 => {
            write(4, 99).result().unwrap();
            k::blk_flush().result().unwrap();
        }
        _ => k::exit(read(2)[511] as usize),
    }
    k::exit(tid)
}
fn check(input: usize) {
    for _ in 0..5 {
        k::spawn(io, input, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    // An earlier, closed batch at LBA 4 is not needed by LBA 2.
    for tid in [4, 2, 3] {
        start(s, tid);
        run(s);
    }
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let disk = k::disk_info();
    let sector = k::branch_derive(s, d::SECTOR, 2, 0, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((sector.a, sector.c, sector.f), (d::BUILT, 2, 0));
    assert_eq!(info(sector.b, b::DISK).a, 6);
    assert_eq!(info(sector.b, b::USAGE).f, 0);
    assert_eq!(k::disk_info(), disk);
    ctl(sector.b, b::DROP, 0);
    let chosen = k::branch_derive(s, d::EMIT, 3, 1, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((chosen.a, chosen.c, chosen.f), (d::BUILT, 6, 0));
    assert_eq!(k::derive_info(d::WORK, 0).b, if input == 1 { 2 } else { 6 });
    let mut observed = false;
    for i in 0..k::derive_info(d::TOTAL, 0).a {
        let r = k::derive_info(d::ROW, i);
        let delta = k::derive_info(d::DETAIL, i);
        if r.b == 2 && r.c == event::BLK_READ {
            assert_eq!(
                (delta.a, delta.b, delta.c, delta.d),
                (d::DISK, 1023, 0, input)
            );
            observed = true;
        }
    }
    assert!(observed);
    let result = info(chosen.b, b::DIGEST);
    assert_eq!(k::disk_info(), disk);
    for (t, events) in [
        (
            2,
            &[event::BLK_READ, event::BLK_WRITE, event::BLK_FLUSH][..],
        ),
        (3, &[event::BLK_READ, event::EMIT][..]),
    ] {
        k::start(t).result().unwrap();
        for &ev in events {
            assert_eq!(k::advance(t, 128).c, ev);
        }
    }
    let direct = k::digest(0);
    assert_eq!((result.a, result.b), (direct.a, direct.b));
    ctl(chosen.b, b::ADOPT, 0);
    k::start(5).result().unwrap();
    assert_eq!(k::advance(5, 64).c, event::BLK_READ);
    assert_eq!(k::advance(5, 64).c, event::EXIT);
    assert_eq!(k::task(5).c, 42 + input / 2);
    assert_eq!(k::disk_info().f, disk.f);
    if input == 2 {
        assert_eq!(k::take().code, err::NOENT);
        let result = k::commit().result().unwrap();
        assert_eq!((result.a, result.d), (1, 2));
        assert_eq!(k::take().b, 43);
        assert_eq!(k::take().code, err::NOENT);
    }
}

extern "C" fn queue(_: usize, tid: usize) -> ! {
    match tid {
        1 => {
            for i in 0..8 {
                write(6, i).result().unwrap();
            }
        }
        2 => {
            let r = write(7, 1);
            k::emit(if r.code == err::FULL { 42 } else { 99 }, 2)
                .result()
                .unwrap();
        }
        _ => {
            k::blk_flush().result().unwrap();
        }
    }
    k::exit(0)
}
// The target's own prefix leaves one entry pending. A flush by a
// different task is necessary for its second write to see an empty queue.
extern "C" fn batches(_: usize, tid: usize) -> ! {
    if tid == 1 {
        assert_eq!(write(6, 6).result().unwrap().a, 1);
        assert_eq!(write(7, 7).result().unwrap().a, 1);
        k::emit(42, 1).result().unwrap();
    } else {
        assert_eq!(k::blk_flush().result().unwrap().a, 1);
    }
    k::exit(tid)
}
fn intervening_flush() {
    for _ in 1..=2 {
        k::spawn(batches, 0, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    start(s, 1);
    assert_eq!(step(s, 1).c, event::BLK_WRITE);
    start(s, 2);
    assert_eq!(step(s, 2).c, event::BLK_FLUSH);
    assert_eq!(step(s, 1).c, event::BLK_WRITE);
    assert_eq!(step(s, 1).c, event::EMIT);
    let pick = k::branch_derive(s, d::EMIT, 1, 1, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((pick.a, pick.c, pick.e, pick.f), (d::BUILT, 3, 0, 0));
    let disk = info(pick.b, b::DISK);
    assert_eq!((disk.a, disk.b), (1 << 6, 1));
    assert_eq!(k::branch_info(pick.b, b::COMPARE, s, 0).a, 1);
    assert_eq!((k::disk_info().c, k::disk_info().d), (0, 0));
}
fn occupancy() {
    for _ in 0..3 {
        k::spawn(queue, 0, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    for i in 1..=3 {
        start(s, i);
        run(s);
    }
    let pick = k::branch_derive(s, d::VALUE, 42, 2, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((pick.a, pick.c), (d::BUILT, 3));
    let disk = info(pick.b, b::DISK);
    assert_eq!((disk.a, disk.b), (0, 8));
    let n = k::derive_info(d::TOTAL, 0).a;
    assert!((0..n).any(|i| k::derive_info(d::LINK, i).b == m::FLOW_QUEUE));
    assert_eq!((k::disk_info().c, k::disk_info().d), (0, 0));
    ctl(pick.b, b::ADOPT, 0);
    assert_eq!(k::disk_info().d, 8);
    post(&[42]);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    intervening_flush();
    assert_eq!(k::reset().a, base);
    occupancy();
    assert_eq!(k::reset().a, base);
    for v in [1, 2] {
        check(v);
        assert_eq!(k::reset().a, base);
    }
    k::println!(
        "DERIVE DISK PASS | sector=2 last_byte=511 queue=8 results=42,43 external_writes=2"
    );
    k::exit(0)
}
