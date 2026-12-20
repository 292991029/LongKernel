//! Arbitrate competing sets without losing the loser's independent tail.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;
#[path = "common/phases.rs"]
mod phases;

extern "C" fn worker(_: usize, tid: usize) -> ! {
    if tid == 1 {
        for n in 0..6 {
            put(n, 1);
        }
    } else {
        put(tid - 2, tid as u8);
    }
    k::emit(tid, 0).result().unwrap();
    k::exit(tid)
}
fn jobs() {
    for _ in 0..8 {
        k::spawn(worker, 0, 1, 0, true).result().unwrap();
    }
}
fn paired() {
    jobs();
    let a = isolated(0, 1);
    start(a, 8);
    run(a);
    let b = fork(0);
    for t in 2..=7 {
        start(b, t);
    }
    run(b);
    let before = main_image();
    let basic = join(a, b, m::PARTIAL);
    assert_eq!((basic.a, basic.b, basic.c, basic.d), (m::READY, 1, 129, 2));
    let flags = m::BEST | m::PARTIAL;
    let plan = k::merge_set(&[b, a], flags).result().unwrap();
    assert_eq!((plan.a, plan.b, plan.c, plan.d), (m::READY, 3, 254, 7));
    assert_eq!(main_image(), before);
    assert_eq!(report(m::ORDER, 0, 0).a, b);
    let cut = report(m::CUT, 0, 0);
    assert_eq!((cut.b, cut.c), (128, 1));
    assert_eq!(report(m::CUT, 1, 0).b, 126);
    let winner = join(a, b, flags | m::APPLY);
    assert_eq!((winner.a, winner.c, winner.d), (m::APPLIED, 254, 7));
    assert_eq!(report(m::CUT, 0, 0), cut);
    assert_eq!(report(m::ORDER, 1, 0).a, a);
    stale(a);
    stale(b);
    assert_eq!(k::task(1).a, k::state::PARKED);
    post(&[2, 3, 4, 5, 6, 7, 8]);
}
fn eight() {
    jobs();
    let first = isolated(0, 1);
    for t in 2..=8 {
        isolated(0, t);
    }
    let r = join(0, 0, m::BEST | m::PARTIAL | m::APPLY);
    assert_eq!((r.a, r.b, r.c, r.d), (m::APPLIED, 254, 254, 7));
    assert_eq!(report(m::CUT, 0, 0).b, 0);
    assert_eq!(info(first, b::STATUS).a, first);
    assert_eq!(join(first, 0, m::PARTIAL | m::APPLY).a, m::CONFLICT);
    post(&[2, 3, 4, 5, 6, 7, 8]);
}
// Only C, B, A obtains all four narrow results. A wins the first pair
// if it precedes B. B wins the second pair if it precedes C.
extern "C" fn rival(_: usize, id: usize) -> ! {
    let bytes = [0, 3, 1, 2, 12, 4, 8][id];
    for n in 0..4 {
        if bytes & (1 << n) != 0 {
            put(n, id as u8);
        }
    }
    k::emit(id, 0).result().unwrap();
    k::exit(id)
}
fn reverse() {
    for _ in 0..6 {
        k::spawn(rival, 0, 1, 0, true).result().unwrap();
    }
    let a = isolated(0, 1);
    let b = fork(0);
    for id in 2..=4 {
        start(b, id);
    }
    run(b);
    let c = fork(0);
    for id in 5..=6 {
        start(c, id);
    }
    run(c);
    let flags = m::PARTIAL | m::BEST;
    let p = join(0, 0, flags);
    assert_eq!((p.a, p.b, p.c, p.d), (m::READY, 6, 54, 4));
    assert_eq!(report(m::ORDER, 0, 0).a, c);
    assert_eq!(report(m::ORDER, 1, 0).a, b);
    assert_eq!(report(m::CUT, 0, 0).b, 0);
    assert_eq!(report(m::CUT, 1, 0).c, 8);
    let r = join(0, 0, flags | m::SERIAL | m::APPLY);
    assert_eq!((r.a, r.b, r.c, r.d), (m::APPLIED, 6, 54, 4));
    assert_eq!(info(a, b::STATUS).a, a);
    stale(b);
    stale(c);
    post(&[5, 6, 2, 3]);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    paired();
    assert_eq!(k::reset().a, base);
    reverse();
    assert_eq!(k::reset().a, base);
    eight();
    assert_eq!(k::reset().a, base);
    let (messages, mixed, empty) = phases::check(64);
    assert_eq!((messages, mixed, empty), (461, 114, 1));
    k::println!("SLICE MULTI PASS | greedy=2 best=7 inputs=8 untouched=1 reverse=4 replays=64 kept={} prefixes={} empty={}",messages,mixed,empty);
    k::exit(0)
}
