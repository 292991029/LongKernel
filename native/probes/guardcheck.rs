//! Bounds and rollback invariants of the public GUARD/ATTEMPT protocol.
#![no_std]
#![no_main]
use lk::{self as k, err, event as e, guard as g, policy as p, reason, state, stop};

extern "C" fn basic(kind: usize, id: usize) -> ! {
    match kind {
        1 => loop {
            k::yield_now();
        },
        2 => {
            k::burn(3);
            k::yield_now();
        }
        3 => {
            k::call(2, 1, 0).result().unwrap();
        }
        4 => {
            let r = k::recv().result().unwrap();
            k::reply(r.a, 2, 1).result().unwrap();
        }
        5 => {
            k::lock(0).result().unwrap();
            k::unlock(0).result().unwrap();
        }
        6 => {
            k::emit(700, id).result().unwrap();
        }
        _ => {}
    }
    k::exit(id)
}
extern "C" fn read_after_unlock(writer: usize, id: usize) -> ! {
    let ptr = k::SHARED as *mut usize;
    k::lock(0).result().unwrap();
    if writer != 0 {
        unsafe { core::ptr::write_volatile(ptr, 42) }
    }
    k::unlock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(ptr) };
    k::emit(value, id).result().unwrap();
    k::exit(value)
}
fn setup(kinds: &[usize]) {
    k::reset().result().unwrap();
    for (i, kind) in kinds.iter().enumerate() {
        k::spawn(basic, *kind, 9 - i, 0, false).result().unwrap();
    }
}
fn state_key() -> [usize; 6] {
    let d = k::digest(1).result().unwrap();
    let m = k::memory();
    [d.a, d.b, k::head().a, m.a, m.e, k::ready().a]
}
fn check_args() {
    assert_eq!(k::guard(&[p::FIXED], 16, 0, 0, 0).code, err::STATE);
    setup(&[0, 0]);
    let initial = state_key();
    assert_eq!(k::guard_plan(p::ONCE, &[1]), 0);
    assert_eq!(k::guard_plan(p::RR, &[0]), 0);
    assert_eq!(k::guard_plan(p::RR, &[1; 15]), 0);
    assert_eq!(k::guard(&[], 1, 0, 0, 0).code, err::RANGE);
    assert_eq!(k::guard(&[1; 5], 1, 0, 0, 0).code, err::RANGE);
    assert_eq!(k::guard(&[1], 256, 0, 0, 0).code, err::RANGE);
    assert_eq!(k::guard(&[1], 0, 0, 0, 0).code, err::RANGE);
    assert_eq!(k::guard(&[1], 1, 60_000_001, 0, 0).code, err::RANGE);
    assert_eq!(k::raw(k::op::GUARD, [0, 1, 2, 0, 0, 0]).code, err::RANGE);
    assert_eq!(k::guard(&[1], 2, 0, 3, 1).code, err::NOENT);
    assert_eq!(k::guard(&[1], 2, 0, 0, 1).code, err::ARG);
    for bad in [&[1, 1], &[1, 5], &[1, 0x301], &[1, 0x1001]] {
        assert_eq!(k::guard(bad, 2, 0, 0, 0).code, err::ARG);
    }
    assert_eq!(state_key(), initial);
    let mut marks = [0; 8];
    for mark in &mut marks {
        *mark = k::save().result().unwrap().a;
    }
    let full = state_key();
    assert_eq!(k::guard(&[p::RR], 16, 0, 0, 0).code, err::FULL);
    assert_eq!(state_key(), full);
    for mark in marks {
        k::discard(mark).result().unwrap();
    }
    let ok = k::guard(&[p::FIXED, p::RR], 2, 0, 2, 2).result().unwrap();
    assert_eq!(
        (ok.a, ok.b, ok.c, ok.d, ok.e),
        (g::CLEAN, 1, 1, stop::FINISHED, 2)
    );
    assert_eq!(k::attempt(2, 0).code, err::NOENT);
    assert_eq!(k::attempt(0, 0).code, err::NOENT);
    assert_eq!(k::attempt(1, 2).code, err::ARG);
    assert_eq!(k::guard(&[p::RR], 16, 0, 0, 0).code, err::STATE);
    assert_eq!(k::attempt(1, 0).a, stop::FINISHED);
    // Internal checkpoints never consume an externally visible mark ID.
    assert_eq!(k::save().a, marks[7] + 1);
}
fn bounded() {
    setup(&[1]);
    let original = state_key();
    let plans = [p::FIXED, p::PI, p::RR, p::EDF];
    let r = k::guard(&plans, g::MAX_STEPS, 0, 0, 0).result().unwrap();
    assert_eq!(
        (r.a, r.b, r.c, r.d, r.e),
        (g::EXHAUSTED, 0, 4, stop::STEPS, 1020)
    );
    for i in 1..=4 {
        let d = k::attempt(i, 1).result().unwrap();
        assert_eq!(k::attempt(i, 0).a, stop::STEPS);
        assert_eq!(k::trace(d.b, 0).result().unwrap().b, original[2]);
        assert_eq!(k::trace(d.c, 3).result().unwrap().f, d.d);
    }
    assert_eq!(state_key(), original);
    let budget = k::guard(&plans, 64, 5, 0, 0).result().unwrap();
    assert_eq!((budget.a, budget.d), (g::EXHAUSTED, stop::BUDGET));
    assert_eq!(state_key(), original);
    setup(&[0, 2]);
    let r = k::guard(&[k::guard_plan(p::RR, &[2])], 32, 0, 1, 1)
        .result()
        .unwrap();
    assert_eq!(r.a, g::CLEAN);
    let d = k::attempt(1, 1);
    let mut cuts = 0;
    for seq in d.b..=d.c {
        let row = k::trace(seq, 0).result().unwrap();
        assert_eq!(row.c, 2);
        if row.f == e::YIELD {
            break;
        }
        assert_eq!(row.f, e::TIMER);
        cuts += 1;
    }
    assert!(cuts >= 3);
    setup(&[0]);
    let r = k::guard(&[k::guard_plan(p::FIXED, &[1, 1]), p::RR], 16, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!((r.a, r.b, r.d), (g::RECOVERED, 2, stop::UNAVAILABLE));
}
fn parked() {
    setup(&[3]);
    k::spawn(basic, 4, 1, 0, true).result().unwrap();
    let before = state_key();
    let r = k::guard(&[p::RR, k::guard_plan(p::FIXED, &[2])], 32, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!((r.a, r.d), (g::EXHAUSTED, stop::BLOCKED));
    assert_eq!(k::attempt(2, 0).a, stop::UNAVAILABLE);
    assert_eq!((k::attempt(2, 1).b, k::attempt(2, 1).c), (0, 0));
    assert_eq!(state_key(), before);
    assert_eq!(k::guard(&[1], 16, 0, 2, 2).code, err::STATE);
    k::start(2).result().unwrap();
    assert_eq!(k::guard(&[p::RR], 16, 0, 2, 2).a, g::CLEAN);
    assert_eq!(k::task(1).a, state::DONE);
}

fn graph(harts: usize) {
    k::reset().result().unwrap();
    k::spawn(read_after_unlock, 0, 9, 0, false)
        .result()
        .unwrap();
    k::spawn(read_after_unlock, 1, 1, 0, false)
        .result()
        .unwrap();
    let mark = k::save().result().unwrap().a;
    let before = state_key();
    let miss = k::guard(&[p::FIXED, p::PI], 32, 0, 0, 0).result().unwrap();
    assert_eq!((miss.a, miss.d), (g::EXHAUSTED, stop::RACE));
    let bad = k::trace(k::attempt(1, 1).c, 5).result().unwrap();
    assert_eq!((bad.b, bad.e), (k::SHARED, 1));
    assert_eq!(state_key(), before);
    assert_eq!(k::cause(mark, 1, 2), k::Reply::OK);
    assert_eq!(k::cause(mark, 2, 1), k::Reply::OK);
    assert_eq!(k::affected(mark, 1).a, 1);
    assert_eq!(k::snap_stats(0).a, 0);
    let plans = [
        p::FIXED,
        k::guard_plan(p::FIXED, &[2]),
        k::guard_plan(p::RR, &[2, 2]),
    ];
    let r = k::guard(&plans, 32, 0, 0, 0).result().unwrap();
    assert_eq!((r.a, r.b, r.c, r.d), (g::RECOVERED, 2, 2, stop::RACE));
    assert_eq!(k::attempt(2, 1).d, 0);
    assert_eq!(k::cause(mark, 1, 2), k::Reply::OK);
    assert_ne!(k::cause(mark, 2, 1).a & reason::SHARED, 0);
    assert_eq!(k::affected(mark, 2).a, 3);
    assert_eq!(k::restore(mark, 2).result().unwrap().a, 3);
    assert_eq!(k::ready().a, 3);
    k::discard(mark).result().unwrap();
    let r = k::guard(&plans, 32, 0, 1, 42).result().unwrap();
    assert_eq!((r.a, r.b, r.d), (g::RECOVERED, 2, stop::MISMATCH));
    assert_eq!(k::attempt(2, 1).d, if harts > 1 { 1 } else { 0 });
    if harts >= 3 {
        assert_eq!(k::attempt(3, 0).a, stop::FINISHED);
    }
    assert_eq!(k::commit().a, 2);
    assert_eq!((k::take().b, k::take().b), (42, 42));

    // A non-empty graph predating the command must survive exhaustion.
    setup(&[5, 5]);
    let mark = k::save().result().unwrap().a;
    assert_eq!(k::advance(1, 16).c, e::LOCK);
    assert_eq!(k::advance(2, 16).c, e::WAIT);
    let edge = k::cause(mark, 1, 2).result().unwrap();
    assert_ne!(edge.a & reason::WAIT, 0);
    let prior = state_key();
    let failed = k::guard(&[p::FIXED, p::RR], 32, 0, 2, 777)
        .result()
        .unwrap();
    assert_eq!((failed.a, failed.d), (g::EXHAUSTED, stop::MISMATCH));
    assert_eq!(state_key(), prior);
    assert_eq!(k::cause(mark, 1, 2), edge);
    assert_eq!(k::affected(mark, 1).a, 3);
    assert_eq!(k::restore(mark, 1).result().unwrap().a, 3);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    check_args();
    bounded();
    parked();
    graph(harts);
    assert_eq!(k::reset().a, base);
    k::println!("GUARD LIMITS PASS | cap=1020 budget=ok cycle_vs_park=ok race=avoided mismatch=avoided local=kept harts={}",harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
