//! One atomic instruction reads an old value and overwrites it with
//! a constant. Inspect both halves and the acquire/release history.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use core::arch::asm;
use k::derive as d;
use support::*;
fn swap(value: usize) -> usize {
    let old: usize;
    unsafe {
        asm!("amoswap.w.aqrl {old}, {value}, ({ptr})",ptr=in(reg)(k::SHARED+4),value=in(reg)value,old=out(reg)old,options(nostack));
    }
    old
}
extern "C" fn actor(_: usize, id: usize) -> ! {
    match id {
        1 | 2 => {
            put(4, 9 + id as u8);
            k::exit(id)
        }
        3 => {
            put(18, 2);
            let old = swap(5);
            let same = swap(5);
            k::exit(old * 10 + same)
        }
        4 => {
            let v: usize;
            unsafe {
                asm!("lr.w.aq {v}, ({ptr})",ptr=in(reg)(k::SHARED+4),v=out(reg)v,options(nostack));
            }
            k::exit(v * 8 + get(18) as usize)
        }
        5 => k::exit(get(18) as usize),
        _ => k::exit(0),
    }
}
fn atomic() {
    for _ in 0..5 {
        k::spawn(actor, 0, 1, 0, true).result().unwrap();
    }
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let src = fork(0);
    for id in 3..=4 {
        start(src, id);
        run(src);
    }
    assert_eq!(k::branch_info(src, b::TASK, 3, 0).c, 105);
    let same = k::branch_derive(src, d::TASK, 4, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((same.a, same.c, same.e), (d::BUILT, 12, 0));
    assert_eq!(k::branch_info(same.b, b::COMPARE, src, 1).a, 1);
    ctl(same.b, b::DROP, 0);
    k::start(2).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let out = k::branch_derive(src, d::TASK, 4, 0, 128, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((out.a, out.c, out.f), (d::BUILT, 12, 0));
    assert_eq!(k::derive_info(d::WORK, 0).b, 4);
    assert_eq!(k::branch_info(out.b, b::TASK, 3, 0).c, 115);
    assert_eq!(k::branch_info(out.b, b::TASK, 4, 0).c, 42);
    let evidence = (0..k::derive_info(d::TOTAL, 0).a)
        .map(|i| k::derive_info(d::DETAIL, i))
        .find(|r| r.a == d::CHANGED)
        .unwrap();
    assert_eq!(
        (evidence.b, evidence.c, evidence.d),
        (k::SHARED + 4, 10, 11)
    );
    let got = info(out.b, b::DIGEST);
    for t in 3..=4 {
        k::start(t).result().unwrap();
        k::advance(t, 64).result().unwrap();
    }
    let direct = k::digest(0);
    assert_eq!((got.a, got.b), (direct.a, direct.b));
    ctl(out.b, b::ADOPT, 0);
    k::start(5).result().unwrap();
    let race = k::run(p::FIXED, k::event::RACE, 5, k::ANY, 128, 0);
    assert_eq!(race.a, stop::RACE);
}

extern "C" fn many(count: usize, _: usize) -> ! {
    for i in 0..count {
        if i > 0 && swap(i) != i - 1 {
            k::exit(0)
        }
    }
    k::exit(count)
}
fn evidence_limit() {
    let count = 4200;
    k::spawn(many, count, 1, 0, false).result().unwrap();
    let src = fork(0);
    assert_eq!(run(src).a, stop::FINISHED);
    assert_eq!(k::branch_info(src, b::TASK, 1, 0).c, count);
    // Additional AMO operands are optional. Old merge semantics still
    // work, but a derive without a redo budget cannot guess them.
    let refused = k::branch_derive(src, d::ALL, 0, 0, 0, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((refused.a, refused.b, refused.f), (d::REFUSED, 0, d::STEPS));
    let row = k::derive_info(d::TOTAL, 0).f;
    assert_eq!(k::derive_info(d::DETAIL, row).a, d::PROOF);
    assert_eq!(join(src, 0, m::PARTIAL).a, m::READY);
    let repaired = k::branch_derive(src, d::ALL, 0, 0, 512, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((repaired.a, repaired.f), (d::BUILT, 0));
    assert!(repaired.e > 0);
    assert_eq!(k::branch_info(repaired.b, b::COMPARE, src, 0).a, 1);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    atomic();
    assert_eq!(k::reset().a, base);
    evidence_limit();
    assert_eq!(k::reset().a, base);
    k::println!("DERIVE ATOMIC PASS | old=10->11 published=5 observed=42 amo_fallback=ok");
    k::exit(0)
}
