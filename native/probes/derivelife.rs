//! Invalid requests, reuse-only mode, quota interruptions, failed
//! redelivery, dead references, old history, trace wrap and slot pressure.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, event, state};
use support::*;

extern "C" fn jobs(_: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 1),
        2 => {
            let v = get(0) as usize;
            k::emit(40 + v, 2).result().unwrap();
            k::yield_now();
            k::exit(v + 1)
        }
        3 => {
            let r = k::who().result().unwrap();
            k::exit(r.f)
        }
        4 => {
            if get(0) != 0 {
                unsafe {
                    core::arch::asm!("unimp", options(noreturn));
                }
            }
            k::exit(0)
        }
        5 => {
            let offset = 10 + get(0) as usize;
            put(offset, 1);
        }
        6 => {
            assert_eq!(k::branch_derive(1, d::ALL, 0, 0, 1, 1).code, err::NOSYS);
            assert_eq!(k::derive_info(d::SUMMARY, 0).code, err::NOSYS);
            k::emit(42, 6).result().unwrap();
        }
        _ => {}
    }
    k::exit(tid)
}
fn stable(src: usize) -> [usize; 11] {
    let g = k::digest(1).result().unwrap();
    let h = k::head();
    let s = k::branch_info(src, b::DIGEST, 1, 0).result().unwrap();
    let u = info(src, b::USAGE);
    [
        g.a,
        g.b,
        h.a,
        h.b,
        k::memory().a,
        info(0, b::STATS).a,
        s.a,
        s.b,
        u.a,
        u.c,
        u.f,
    ]
}

fn boundaries() {
    for _ in 1..=6 {
        k::spawn(jobs, 0, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    for tid in [3, 2, 4, 5, 6] {
        start(s, tid);
        run(s);
    }
    let first = info(s, b::HEAD).a;
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let before = stable(s);
    let plan = k::branch_derive(s, d::PLAN | d::TASK, 2, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!(plan.a, d::PLANNED);
    for (kind, key, detail, n, us, code) in [
        (7, 0, 0, 1, 1, err::ARG),
        (d::PLAN, 0, 0, 1, 0, err::ARG),
        (d::ALL, 0, 0, 1, 0, err::RANGE),
        (d::ALL, 0, 0, d::MAX_STEPS + 1, 1000, err::RANGE),
        (d::MEMORY, k::SHARED + 8191, 2, 1, 500, err::RANGE),
        (d::MEMORY, k::ANY, k::ANY, 1, 500, err::RANGE),
        (d::EMIT, 0, 1, 1, 500, err::NOENT),
        (d::SECTOR, 16, 0, 1, 100, err::RANGE),
    ] {
        assert_eq!(k::branch_derive(s, kind, key, detail, n, us).code, code);
        assert_eq!(k::derive_info(d::SUMMARY, 0), plan);
    }
    for (goal, tid, n, why) in [
        (d::TASK, 2, 0, d::STEPS),
        (d::TASK, 2, 1, d::STEPS),
        (d::TASK, 3, 0, d::STEPS),
        (d::TASK, 4, 64, d::FAULT),
        (d::TASK, 5, 64, d::DIVERGED),
    ] {
        let r = k::branch_derive(s, goal, tid, 0, n, 1_000_000)
            .result()
            .unwrap();
        assert_eq!(
            (r.a, r.b, r.f),
            (d::REFUSED, 0, why),
            "tid={} steps={}",
            tid,
            n
        );
        assert!(r.e <= n);
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(stable(s), before);
    }
    let tiny = k::branch_derive(s, d::TASK, 2, 0, 64, 1).result().unwrap();
    assert_eq!((tiny.a, tiny.f), (d::REFUSED, d::TIME));
    assert_eq!(stable(s), before);
    let live = k::branch_derive(s, d::TASK, 3, 0, 64, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((live.a, live.c), (d::BUILT, 4));
    assert!(live.e >= 2);
    let observed = k::branch_info(live.b, b::TASK, 3, 0).c;
    assert_eq!(k::branch_info(0, b::OWNER, observed, 0).a, live.b);
    assert_ne!(observed, k::branch_info(s, b::TASK, 3, 0).c);
    ctl(live.b, b::DROP, 0);
    for _ in 0..7 {
        fork(0);
    }
    let full = stable(s);
    let r = k::branch_derive(s, d::TASK, 6, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((r.a, r.f), (d::REFUSED, d::SPACE));
    assert_eq!(stable(s), full);
    assert_eq!(
        k::branch_derive(s, d::TASK | d::PLAN, 6, 0, 0, 0).a,
        d::PLANNED
    );
    while info(0, b::STATS).a > 1 {
        let id = k::branch_info(0, b::LIST, 1, 0).a;
        assert_ne!(id, s);
        ctl(id, b::DROP, 0);
    }
    // Recycle the same result slot and allow the global trace to wrap.
    for _ in 0..360 {
        let r = k::branch_derive(s, d::TASK, 6, 0, 0, 1_000_000)
            .result()
            .unwrap();
        assert_eq!((r.a, r.c, r.e), (d::BUILT, 32, 0));
        ctl(r.b, b::DROP, 0);
    }
    assert_eq!(k::trace(first, 0).code, err::STALE);
    assert_eq!(stable(s), before);
    let yes = k::branch_derive(s, d::TASK, 6, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!(yes.a, d::BUILT);
    let old_head = k::head().a;
    ctl(yes.b, b::DROP, 0);
    assert_eq!(
        k::branch_derive(yes.b, d::ALL, 0, 0, 1, 1000).code,
        err::STALE
    );
    assert_eq!(k::derive_info(d::SUMMARY, 0), yes);
    assert_eq!(k::head().a, old_head);
    k::start(6).result().unwrap();
    let conflict = k::branch_derive(s, d::TASK, 6, 0, 64, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((conflict.a, conflict.f), (d::REFUSED, d::COLLISION));
    assert_eq!(k::task(6).a, state::READY);
    k::spawn(jobs, 0, 1, 0, true).result().unwrap();
    assert_eq!(
        k::branch_derive(s, d::ALL, 0, 0, 1, 1_000_000).f,
        d::LINEAGE
    );
}

extern "C" fn repeat(_: usize, _: usize) -> ! {
    for i in 0..560 {
        put(0, i as u8);
        k::yield_now();
    }
    k::exit(42)
}
fn pressure() {
    k::spawn(repeat, 0, 1, 0, false).result().unwrap();
    let s = fork(0);
    for _ in 0..270 {
        assert_eq!(step(s, 1).c, event::YIELD);
    }
    let b = stable(s);
    let r = k::branch_derive(s, d::ALL, 0, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((r.a, r.f), (d::REFUSED, d::SPACE));
    assert_eq!(stable(s), b);
    assert_eq!(run(s).a, stop::FINISHED);
    let summarized = k::branch_derive(s, d::TASK, 1, 0, 1, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((summarized.a, summarized.f), (d::REFUSED, d::HISTORY));
    assert_eq!(join(s, 0, m::APPLY).a, m::APPLIED);
    assert_eq!(k::task(1).c, 42);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    boundaries();
    assert_eq!(k::reset().a, base);
    pressure();
    assert_eq!(k::reset().a, base);
    k::println!("DERIVE LIFE PASS | failed_runs=isolated budget=real trace=wrapped reused_slots=360 pressure=bounded");
    k::exit(0)
}
