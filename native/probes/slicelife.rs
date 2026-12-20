//! Aged evidence, incomplete journals and joint deadlock.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use lk::{event, state};
extern "C" fn job(_: usize, id: usize) -> ! {
    match id {
        1 => {
            put(0, 99);
            k::exit(99)
        }
        2 => {
            let r = get(0);
            k::emit(r as usize, 2).result().unwrap();
            k::exit(2)
        }
        3 => {
            for _ in 0..1100 {
                k::yield_now();
            }
            k::emit(42, 3).result().unwrap();
            k::exit(42)
        }
        _ => unsafe { core::arch::asm!(".word 0", options(noreturn)) },
    }
}
fn aged() {
    for _ in 0..4 {
        k::spawn(job, 0, 1, 0, true).result().unwrap();
    }
    let branch = fork(0);
    for i in 2..=4 {
        start(branch, i);
    }
    assert_eq!(run(branch).a, stop::FAULT);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let original = main_image();
    assert_eq!(join(branch, 0, m::APPLY).a, m::CONFLICT);
    let p = join(branch, 0, m::PARTIAL | m::SERIAL);
    assert_eq!(original, main_image());
    assert_eq!((p.a, p.c, p.d), (m::READY, 4, 1));
    let cut = report(m::CUT, 0, 0);
    assert!(cut.a < 30);
    let emit = (0..cut.a)
        .find(|&i| {
            let p = report(m::PIECE, 0, i);
            p.c == event::EMIT && p.b == 2
        })
        .unwrap();
    let early = report(m::PIECE, 0, origin(emit));
    assert_eq!((early.a, early.b), (m::DIRECT, 2));
    assert_eq!(k::trace(early.d, 0).code, err::STALE);
    assert_ne!(early.f & m::STALE_READ, 0);
    assert_eq!(k::merge_info(m::CUT, 1, 0).code, err::NOENT);
    assert_eq!(k::merge_info(m::PIECE, 0, cut.a).code, err::NOENT);
    let r = join(branch, 0, m::PARTIAL | m::SERIAL | m::APPLY);
    assert_eq!((r.a, r.c, r.d), (m::APPLIED, 4, 1));
    assert_eq!(k::task(3).c, 42);
    assert_eq!(k::task(4).a, state::PARKED);
    stale(branch);
    post(&[42]);
    assert_eq!(report(m::CUT, 0, 0), cut);
}

extern "C" fn wait(_: usize, id: usize) -> ! {
    if id <= 2 {
        k::recv().result().unwrap();
    }
    k::emit(42, id).result().unwrap();
    k::exit(42)
}
fn deadlock() {
    for _ in 0..3 {
        k::spawn(wait, 0, 1, 0, true).result().unwrap();
    }
    let batch = fork(0);
    for i in 1..=3 {
        start(batch, i);
    }
    assert_eq!(run(batch).a, stop::DEADLOCK);
    let p = join(batch, 0, m::PARTIAL | m::APPLY);
    assert_eq!((p.a, p.c, p.d), (m::APPLIED, 5, 1));
    assert_ne!(p.e & m::DEADLOCK, 0);
    assert_eq!(k::task(1).a, state::RECV);
    assert_eq!(k::task(2).a, state::PARKED);
    assert_eq!(k::task(3).a, state::DONE);
    post(&[42]);
}
extern "C" fn busy(n: usize, _: usize) -> ! {
    for _ in 0..n {
        let _ = get(200);
        k::yield_now();
    }
    k::emit(n, 0).result().unwrap();
    k::exit(n)
}
fn bounds() {
    let cap = report(m::PARTIAL_LIMITS, 0, 0).a;
    k::spawn(busy, cap + 10, 1, 0, true).result().unwrap();
    k::spawn(busy, 2, 1, 0, true).result().unwrap();
    let short = isolated(0, 2);
    let id = isolated(0, 1);
    let before = main_image();
    let r = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!(r.a, m::CONFLICT);
    assert_ne!(r.e & m::HISTORY, 0);
    assert_eq!(before, main_image());
    assert_eq!(info(id, b::USAGE).d, 1);
    assert_ne!(row(0).d & m::HISTORY, 0);
    assert_eq!(join(short, 0, m::PARTIAL | m::APPLY).c, 2);
    assert_eq!(join(id, 0, m::APPLY).a, m::APPLIED);
    post(&[2, cap + 10]);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    aged();
    assert_eq!(k::reset().a, base);
    assert_eq!(k::merge_info(m::CUT, 0, 0).code, err::NOENT);
    bounds();
    assert_eq!(k::reset().a, base);
    deadlock();
    assert_eq!(k::reset().a, base);
    k::println!("SLICE LIFE PASS | yields=1100 fault=isolated capacity=bounded deadlock=pruned");
    k::exit(0)
}
