//! Common ancestors, full restore, COMMIT boundaries and recycled handles.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, history as h};
use support::*;

extern "C" fn work(_: usize, tid: usize) -> ! {
    k::emit(40 + tid, tid).result().unwrap();
    k::exit(tid)
}
fn init() {
    for _ in 1..=3 {
        k::spawn(work, 0, 1, 0, true).result().unwrap();
    }
}
fn capture(source: usize) -> usize {
    let cost = k::history_create(source, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    k::history_create(source, cost.a, cost.b, 12, 0, 0)
        .result()
        .unwrap()
        .a
}
fn build(id: usize, task: usize) -> k::Reply {
    k::history_derive(id, d::TASK, task, 0, 0, 1_000_000)
        .result()
        .unwrap()
}
fn forget(id: usize) {
    k::history_ctl(id, h::DROP, 0, 0, 0, 0).result().unwrap();
    assert_eq!(k::history_ctl(id, h::DROP, 0, 0, 0, 0).code, err::STALE);
}
fn stats() -> k::Reply {
    k::history_info(0, h::STATS, 0).result().unwrap()
}
fn restore() -> usize {
    init();
    let mark = k::save().result().unwrap().a;
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let main = capture(0);
    assert_eq!(build(main, 1).a, d::EMPTY);
    let original = isolated(0, 2);
    let id = capture(original);
    let size = k::history_info(id, h::COST, 0);
    assert_eq!(stats().c, size.a);
    ctl(original, b::ADOPT, 0);
    stale(original);
    assert_eq!(build(id, 2).a, d::EMPTY);
    k::restore(mark, 0).result().unwrap();
    let a = build(main, 1);
    let b = build(id, 2);
    assert_eq!((a.a, a.c, b.a, b.c), (d::BUILT, 1, d::BUILT, 2));
    forget(main);
    assert_eq!(stats().c, size.a);
    assert_eq!(join(a.b, b.b, m::APPLY).a, m::APPLIED);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().a, 2);
    assert_eq!(k::commit().code, err::BUSY);
    assert_eq!(k::history_info(id, h::COST, 0), size);
    let x = k::take().b;
    let y = k::take().b;
    assert_eq!((x + y, x * y), (83, 41 * 42));
    let again = build(id, 2);
    assert_eq!((again.a, again.b, again.f), (d::REFUSED, 0, d::COLLISION));
    post(&[]);
    id
}
fn publication(old: usize) {
    init();
    assert_eq!(k::history_info(old, h::STATUS, 0).code, err::STALE);
    let source = isolated(0, 2);
    let id = capture(source);
    assert!(id > old);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    post(&[41]);
    stale(source);
    // Successful publication destroyed the original, but this work on
    // an unrelated mailbox is still usable under its own budget.
    let new = build(id, 2);
    assert_eq!((new.a, new.c, new.e), (d::BUILT, 2, 0));
    ctl(new.b, b::ADOPT, 0);
    post(&[42]);
    forget(id);
    assert_eq!(stats().c, 0);
}
fn shared() {
    init();
    let s = isolated(0, 1);
    let mut held = [0; h::CAPACITY];
    for (i, id) in held.iter_mut().enumerate() {
        *id = capture(s);
        assert_eq!(k::history_info(0, h::LIST, i).a, *id);
    }
    let bytes = k::history_info(held[0], h::COST, 0).b;
    assert_eq!(k::history_info(0, h::POOL, 0).b, bytes);
    assert_eq!(stats().f, bytes * h::CAPACITY);
    assert_eq!(
        k::history_create(s, h::MAX_ROWS, usize::MAX, 1, 0, 0).code,
        err::FULL
    );
    assert_eq!(k::history_info(0, h::LIST, h::CAPACITY).code, err::NOENT);
    let previous = held[3];
    forget(previous);
    held[3] = capture(s);
    assert!(held[3] > held[h::CAPACITY - 1]);
    assert_eq!(k::history_info(previous, h::STATUS, 0).code, err::STALE);
    ctl(s, b::DROP, 0);
    let mut live = [0; b::CAPACITY];
    for slot in &mut live {
        *slot = fork(0);
    }
    assert_eq!((stats().a, info(0, b::STATS).a), (h::CAPACITY, b::CAPACITY));
    let refused = build(held[0], 1);
    assert_eq!((refused.a, refused.b, refused.f), (d::REFUSED, 0, d::SPACE));
    assert_eq!(k::history_info(held[0], h::USAGE, 0).c, 1);
    for slot in live {
        ctl(slot, b::DROP, 0);
    }
    for id in held {
        let b = build(id, 1);
        assert_eq!((b.a, b.e), (d::BUILT, 0));
        forget(id);
        ctl(b.b, b::DROP, 0);
    }
    assert_eq!((stats().a, stats().c, stats().f), (0, 0, 0));
}
fn published_prefix() {
    init();
    let s = isolated(0, 1);
    let h = capture(s);
    let child = isolated(s, 2);
    let both = capture(child);
    ctl(s, b::ADOPT, 0);
    post(&[41]);
    // The common record must remain inspectable after its last live
    // sibling is gone. TASK 1 has already been incorporated in MAIN.
    assert_eq!(k::history_info(h, h::ROW, 0).a, 1);
    assert_eq!(build(h, 1).a, d::EMPTY);
    assert_eq!(build(both, 1).a, d::EMPTY);
    let r = build(both, 2);
    assert_eq!((r.a, r.c), (d::BUILT, 2));
    ctl(r.b, b::ADOPT, 0);
    post(&[42]);
}

extern "C" fn choose(_: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 1),
        2 => put(8, 42),
        3 => put(9, 50),
        _ => {
            k::emit(get(8 + get(0) as usize) as usize, 4)
                .result()
                .unwrap();
        }
    }
    k::exit(tid)
}
fn replan() {
    for _ in 1..=4 {
        k::spawn(choose, 0, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    for tid in 2..=4 {
        start(s, tid);
        run(s);
    }
    let id = capture(s);
    ctl(s, b::DROP, 0);
    let q = k::history_info(id, h::LIMITS, 0);
    k::history_ctl(id, h::SET_LIMITS, q.a, q.b, 1, 128)
        .result()
        .unwrap();
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let r = k::history_derive(id, d::EMIT, 4, 1, 128, 2_000_000)
        .result()
        .unwrap();
    let path = k::derive_info(d::REPLANS, 0);
    assert_eq!((r.a, path.a, path.c, path.d), (d::BUILT, 1, 10, 12));
    let bill = k::history_info(id, h::USAGE, 0);
    assert_eq!((bill.c, bill.d, bill.e), (1, r.e, 1));
    assert!(path.e > 0 && path.e < bill.d);
    ctl(r.b, b::ADOPT, 0);
    post(&[50]);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let old = restore();
    assert_eq!(k::reset().a, base);
    publication(old);
    assert_eq!(k::reset().a, base);
    shared();
    assert_eq!(k::reset().a, base);
    published_prefix();
    assert_eq!(k::reset().a, base);
    replan();
    assert_eq!(k::reset().a, base);
    assert_eq!(stats().a, 0);
    k::println!(
        "ARCHIVE LIFE PASS | histories=8 branches=8 shared=1 restore=ok post_commit=42 duplicate=0"
    );
    k::exit(0)
}
