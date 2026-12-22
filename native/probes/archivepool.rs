//! Fill the journal with shared live rows, force general compaction, then
//! wrap the public trace. The same frozen ranks must still replay exactly.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, history as h};
use support::*;

extern "C" fn load(n: usize, tid: usize) -> ! {
    for i in 0..n {
        put(tid, i as u8);
        k::yield_now();
    }
    k::emit(get(tid) as usize, tid).result().unwrap();
    k::exit(tid)
}
fn quote(s: usize) -> k::Reply {
    k::history_create(s, 0, 0, 0, 0, h::MEASURE)
}
fn pin(s: usize) -> k::Reply {
    let q = quote(s).result().unwrap();
    k::history_create(s, q.a, q.b, 16, 0, 0)
}
fn rows(id: usize) -> usize {
    let mut sum = 0usize;
    for i in 0..k::history_info(id, h::COST, 0).a {
        let r = k::history_info(id, h::ROW, i).result().unwrap();
        for v in [r.a, r.b, r.c, r.d, r.e, r.f] {
            sum = sum.rotate_left(7) ^ v;
        }
    }
    sum
}
fn make(id: usize) -> usize {
    let r = k::history_derive(id, d::ALL, 0, 0, 0, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((r.a, r.c, r.e, r.f), (d::BUILT, 1, 0, 0));
    r.b
}
fn forget(id: usize) {
    k::history_ctl(id, h::DROP, 0, 0, 0, 0).result().unwrap();
}
fn check(start_first: bool) {
    for n in [42, 160, 1400, 1] {
        k::spawn(load, n, 1, 0, true).result().unwrap();
    }
    let pages = k::memory().a;
    let a = isolated(0, 1);
    let digest = info(a, b::DIGEST);
    let first = pin(a).result().unwrap();
    let id = first.a;
    let fingerprint = rows(id);
    let usage = k::history_info(0, h::POOL, 0);
    assert!(usage.a >= 45 && usage.a < 100);
    ctl(a, b::DROP, 0);
    assert_eq!(k::memory().a, pages);

    // Neither a failed reservation nor a rejected capture can evict id.
    let b = isolated(0, 2);
    let q = quote(b).result().unwrap();
    assert!(q.a <= h::MAX_ROWS && q.a + usage.a > h::MAX_ROWS);
    assert_eq!(pin(b).code, err::FULL);
    assert_eq!(k::history_info(0, h::POOL, 0), usage);
    ctl(b, b::DROP, 0);
    let long = fork(0);
    start(long, 3);
    let target = 512 - usage.a;
    loop {
        let have = quote(long).result().unwrap().a;
        if have == target {
            break;
        }
        assert!(have < target);
        let r = k::branch_run(long, p::FIXED, 0, 0, k::ANY, target - have)
            .result()
            .unwrap();
        assert_eq!(r.a, stop::STEPS);
    }
    let peer = fork(long);
    // No exclusively owned live rows remain. Exercise both allocation
    // paths, including making room after an immutable PLAN.
    let extra = fork(0);
    if start_first {
        start(extra, 4);
    } else {
        assert_eq!(k::history_derive(id, d::PLAN, 0, 0, 0, 0).a, d::PLANNED);
        assert_eq!(quote(peer).a, target);
        let copy = make(id);
        ctl(copy, b::DROP, 0);
    }
    assert_eq!(quote(peer).code, err::STALE);
    ctl(extra, b::DROP, 0);
    ctl(peer, b::DROP, 0);
    assert_eq!(rows(id), fingerprint);
    assert_eq!(run(long).a, stop::BLOCKED);
    assert!(k::head().c > first.d);
    assert_eq!(quote(long).code, err::STALE);
    ctl(long, b::DROP, 0);
    assert_eq!(k::memory().a, pages);
    assert_eq!(k::history_info(0, h::POOL, 0), usage);
    assert_eq!(rows(id), fingerprint);
    let mut current = id;
    for _ in 0..24 {
        let branch = make(current);
        let new = pin(branch).result().unwrap();
        ctl(branch, b::DROP, 0);
        forget(current);
        current = new.a;
        assert_eq!(k::memory().a, pages);
        assert_eq!(k::history_info(0, h::POOL, 0), usage);
    }
    let final_branch = make(current);
    forget(current);
    let got = info(final_branch, b::DIGEST);
    assert_eq!((got.a, got.b, got.e), (digest.a, digest.b, digest.e));
    ctl(final_branch, b::ADOPT, 0);
    post(&[41]);
    let larger = isolated(0, 2);
    let last = pin(larger).result().unwrap();
    forget(last.a);
    assert_eq!(k::history_info(0, h::POOL, 0).a, 0);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for start_first in [true, false] {
        check(start_first);
        assert_eq!(k::reset().a, base);
    }
    k::println!(
        "ARCHIVE POOL PASS | journal=512 compact=shared trace=wrapped generations=48 receipt=41"
    );
    k::exit(0)
}
