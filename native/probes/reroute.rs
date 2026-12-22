//! Two data-dependent addresses move the causal slice twice. Old and
//! new producers can even emit the same final value.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, state};
use support::*;

extern "C" fn choose(last: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 1),
        2 => put(8, 0),
        3 => put(9, 1),
        4 => put(16, get(8 + get(0) as usize)),
        5 => {
            let answer = get(32 + get(16) as usize) as usize;
            k::emit(answer, 5).result().unwrap();
            k::exit(answer)
        }
        6 => put(32, 42),
        7 => put(33, last as u8),
        _ => {
            k::emit(99, 8).result().unwrap();
        }
    }
    k::exit(tid)
}
fn only_trace_advanced(before: [usize; 7]) {
    let after = main_image();
    // HEAD.d observes discarded attempts too. The main head, elapsed
    // time, digests, live frames and branch count must not advance.
    assert!(after[4] > before[4]);
    assert_eq!(after[..4], before[..4]);
    assert_eq!(after[5..], before[5..]);
}
fn example(last: usize) {
    for _ in 1..=8 {
        k::spawn(choose, last, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    for id in [8, 2, 3, 4, 6, 7, 5] {
        start(s, id);
        run(s);
    }
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let saved = k::save().result().unwrap().a;
    let before = main_image();
    let plan = k::branch_derive(s, d::EMIT | d::PLAN, 5, 1, 0, 0)
        .result()
        .unwrap();
    assert_eq!((plan.a, plan.c), (d::PLANNED, 58));
    assert_eq!(main_image(), before);
    let short = k::branch_derive(s, d::EMIT, 5, 1, 2, 2_000_000)
        .result()
        .unwrap();
    assert_eq!(
        (short.a, short.b, short.e, short.f),
        (d::REFUSED, 0, 2, d::STEPS)
    );
    assert_eq!(k::derive_info(d::COST, 0).c, 2);
    only_trace_advanced(before);
    let value = k::branch_derive(s, d::VALUE, 42, k::ANY, 128, 2_000_000)
        .result()
        .unwrap();
    if last == 42 {
        assert_eq!((value.a, value.c), (d::BUILT, 92));
        ctl(value.b, b::DROP, 0);
    } else {
        assert_eq!((value.a, value.b, value.f), (d::REFUSED, 0, d::MISSED));
    }
    assert_eq!(k::memory().a, before[5]);
    assert_eq!(info(0, b::STATS).a, 1);
    let out = k::branch_derive(s, d::EMIT, 5, 1, 128, 2_000_000)
        .result()
        .unwrap();
    let routes = k::derive_info(d::REPLANS, 0).result().unwrap();
    assert_eq!((out.a, out.c, out.f), (d::BUILT, 92, 0));
    assert_eq!((routes.a, routes.c, routes.d), (2, 58, 92));
    assert!(routes.e < out.e);
    for (i, from, to, addr) in [(0, 58, 60, 8), (1, 60, 92, 32)] {
        let report = k::derive_info(d::REVISION, i).result().unwrap();
        assert_eq!(
            (report.c, report.d, report.e, report.f),
            (from, to, k::SHARED + addr, k::SHARED + addr + 1)
        );
    }
    assert_eq!(k::derive_info(d::REVISION, 2).code, err::NOENT);
    assert_eq!(info(0, b::STATS).a, 2);
    let result = info(out.b, b::DIGEST);
    for i in [2, 6, 8] {
        assert_eq!(k::branch_info(out.b, b::TASK, i, 0).a, state::PARKED);
    }
    for id in [3, 4, 7, 5] {
        k::start(id).result().unwrap();
        k::advance(id, 128).result().unwrap();
    }
    let baseline = k::digest(0);
    assert_eq!(
        (result.a, result.b, result.e),
        (baseline.a, baseline.b, baseline.e)
    );
    k::restore(saved, 0).result().unwrap();
    ctl(out.b, b::ADOPT, 0);
    post(&[last]);
}

extern "C" fn switch_many(n: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 1),
        2 => {
            let index = get(0) as usize;
            let mut sum = 0;
            for i in 0..n {
                sum += get(8 + 2 * i + index) as usize;
                k::yield_now();
            }
            k::emit(sum, 2).result().unwrap();
        }
        _ => {
            for i in 0..n {
                put(8 + 2 * i + tid - 3, tid as u8);
            }
        }
    }
    k::exit(tid)
}
fn bounded(n: usize) {
    for _ in 1..=4 {
        k::spawn(switch_many, n, 1, 0, true).result().unwrap();
    }
    let src = fork(0);
    for id in [3, 4, 2] {
        start(src, id);
        run(src);
    }
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let before = main_image();
    let r = k::branch_derive(src, d::EMIT, 2, 1, 512, 2_000_000)
        .result()
        .unwrap();
    let changes = k::derive_info(d::REPLANS, 0).result().unwrap();
    assert_eq!(
        (changes.a, changes.b, changes.c),
        (d::MAX_REPLANS, d::MAX_REPLANS, 6)
    );
    assert!(changes.e >= d::MAX_REPLANS * (d::MAX_REPLANS + 1) / 2 && changes.e < r.e);
    assert_eq!(k::take().code, err::NOENT);
    if n == d::MAX_REPLANS {
        assert_eq!((r.a, r.c, r.f), (d::BUILT, 10, 0));
        ctl(r.b, b::ADOPT, 0);
        post(&[4 * n]);
    } else {
        assert_eq!((r.a, r.b, r.f), (d::REFUSED, 0, d::DIVERGED));
        only_trace_advanced(before);
    }
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for last in [42, 50] {
        example(last);
        assert_eq!(k::reset().a, base);
    }
    for n in [d::MAX_REPLANS, d::MAX_REPLANS + 1] {
        bounded(n);
        assert_eq!(k::reset().a, base);
    }
    k::println!(
        "REROUTE PASS | 0x3a -> 0x3c -> 0x5c goal=5.1 exact=42 updated=50 stale=0 max_replans=8"
    );
    k::exit(0)
}
