//! Use a disposable disk and --fail-write 1. A committed input replaces
//! the old overlay. The history still describes the original read.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, history as h};
use support::*;

fn write(lba: usize, n: u8) {
    let mut buf = [0u8; 512];
    buf[511] = n;
    k::blk_write(lba, buf.as_ptr() as usize).result().unwrap();
    k::blk_flush().result().unwrap();
}
fn read(lba: usize) -> u8 {
    let mut buf = [0u8; 512];
    k::blk_read(lba, buf.as_mut_ptr() as usize)
        .result()
        .unwrap();
    buf[511]
}
extern "C" fn disk(_: usize, tid: usize) -> ! {
    match tid {
        1 => write(1, 2),
        2 => write(2, read(1) + 40),
        3 => {
            k::emit(read(2) as usize, 3).result().unwrap();
        }
        _ => k::exit(read(2) as usize),
    }
    k::exit(tid)
}
fn task(tid: usize) {
    k::start(tid).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..4 {
        k::spawn(disk, 0, 1, 0, true).result().unwrap();
    }
    let source = isolated(0, 2);
    start(source, 3);
    run(source);
    let q = k::history_create(source, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    let id = k::history_create(source, q.a, q.b, 4, 128, 0)
        .result()
        .unwrap()
        .a;
    let bill = k::history_info(id, h::USAGE, 0);
    task(1);
    assert_eq!(k::commit().code, err::STATE);
    assert_eq!(k::history_info(id, h::USAGE, 0), bill);
    assert_eq!(info(source, b::DISK).a, 4);
    assert_eq!(k::commit().result().unwrap().d, 1);
    stale(source);
    let before = k::disk_info();
    let same = k::history_derive(id, d::SECTOR, 2, 0, 0, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((same.a, same.b, same.f), (d::REFUSED, 0, d::STEPS));
    let out = k::history_derive(id, d::EMIT, 3, 1, 128, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((out.a, out.c, out.f), (d::BUILT, 6, 0));
    assert_eq!(info(out.b, b::DISK).a, 4);
    assert_eq!(k::derive_info(d::WORK, 0).b, 6);
    assert_eq!(k::disk_info(), before);
    assert_eq!(k::take().code, err::NOENT);
    ctl(out.b, b::ADOPT, 0);
    let done = k::commit().result().unwrap();
    assert_eq!((done.a, done.d), (1, 1));
    assert_eq!(k::take().b, 42);
    assert_eq!(k::take().code, err::NOENT);
    task(4);
    assert_eq!(k::task(4).c, 42);
    assert_eq!(k::history_info(id, h::USAGE, 0).c, 2);
    assert_eq!(k::reset().a, base);
    k::println!("ARCHIVE DISK PASS | failed_commit=1 retry=ok source=gone changed_lba=1 result_lba=2 receipt=42");
    k::exit(0)
}
