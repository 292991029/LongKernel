//! Exercise immutable user logs shared by many independently owned
//! branches. Rebuilding a long compressed action still pays every step.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use k::derive as d;
use support::*;

#[repr(align(4096))]
struct Bank([usize; 16 * 512]);
static mut BANK: Bank = Bank([0; 16 * 512]);

extern "C" fn bulk(_: usize, _: usize) -> ! {
    let base = unsafe { addr_of_mut!(BANK.0).cast::<usize>() };
    // More than half of all private patch slots. Two independent
    // recordings would not fit, seven reuses should fit.
    for n in 1..=10 {
        for i in (0..16 * 512).step_by(8) {
            unsafe {
                write_volatile(base.add(i), i + n);
            }
        }
        k::yield_now();
    }
    for i in (0..16 * 512).step_by(8) {
        if unsafe { read_volatile(base.add(i)) } != i + 10 {
            k::exit(0)
        }
    }
    k::emit(42, 1).result().unwrap();
    k::exit(42)
}
fn capacity() {
    k::spawn(bulk, 0, 1, 0, false).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let mut ids = [0usize; 8];
    ids[0] = fork(0);
    assert_eq!(run(ids[0]).a, stop::FINISHED);
    for i in 1..8 {
        let got = k::branch_derive(ids[i - 1], d::ALL, 0, 0, 0, 2_000_000)
            .result()
            .unwrap();
        assert_eq!((got.a, got.e, got.f), (d::BUILT, 0, 0), "generation={}", i);
        ids[i] = got.b;
        assert_eq!(k::branch_info(ids[i], b::COMPARE, ids[0], 1).a, 1);
    }
    assert_eq!(info(0, b::STATS).a, 8);
    for i in [0, 2, 4, 6, 3, 1, 5] {
        ctl(ids[i], b::DROP, 0);
    }
    let final_branch = k::branch_derive(ids[7], d::TASK, 1, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((final_branch.a, final_branch.f), (d::BUILT, 0));
    ctl(ids[7], b::DROP, 0);
    let result = info(final_branch.b, b::DIGEST);
    let joined = join(final_branch.b, 0, m::APPLY | m::PARTIAL);
    assert_eq!(joined.a, m::APPLIED);
    assert_eq!(k::digest(0).a, result.a);
    k::restore(mark, 0).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    let direct = k::digest(0);
    assert_eq!((direct.a, direct.b), (result.a, result.b));
    post(&[42]);
}
extern "C" fn repeated(_: usize, tid: usize) -> ! {
    if tid == 2 {
        put(0, 1);
        k::exit(0);
    }
    let input = get(0) as usize;
    for _ in 0..700 {
        k::yield_now();
    }
    k::exit(41 + input)
}
fn repeats() {
    k::spawn(repeated, 0, 1, 0, false).result().unwrap();
    k::spawn(repeated, 0, 1, 0, true).result().unwrap();
    let src = fork(0);
    run(src);
    k::start(2).result().unwrap();
    k::advance(2, 128).result().unwrap();
    let pages = k::memory().a;
    let partial = k::branch_derive(src, d::ALL, 0, 0, 699, 2_000_000)
        .result()
        .unwrap();
    assert_eq!(
        (partial.a, partial.e, partial.f),
        (d::REFUSED, 699, d::STEPS)
    );
    assert_eq!(k::memory().a, pages);
    let ok = k::branch_derive(src, d::ALL, 0, 0, 2048, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((ok.a, ok.f), (d::BUILT, 0));
    assert!(ok.e >= 701);
    assert_eq!(k::branch_info(ok.b, b::TASK, 1, 0).c, 42);
    let replay = k::branch_derive(ok.b, d::ALL, 0, 0, 0, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((replay.a, replay.e), (d::BUILT, 0));
    assert_eq!(k::branch_info(ok.b, b::COMPARE, replay.b, 1).a, 1);
    assert!(k::derive_info(d::WORK, 0).d >= 701);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..2 {
        capacity();
        assert_eq!(k::reset().a, base);
    }
    repeats();
    assert_eq!(k::reset().a, base);
    k::println!(
        "DERIVE POOL PASS | live=8 private=16 pages yields=700 limit=699 second_generation=ok"
    );
    k::exit(0)
}
