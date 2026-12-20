//! Prior imports, shared parents, slot reuse and a reader-before-writer witness.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn worker(_: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 99),
        2 => put(8, get(0) + 1),
        3 => put(8, 42),
        4 => {
            let x = get(8) as usize;
            k::emit(x, 4).result().unwrap();
            k::exit(x)
        }
        5 => {
            k::emit(5, 5).result().unwrap();
        }
        _ => {}
    }
    k::exit(tid)
}
fn inherited() {
    for _ in 1..=5 {
        k::spawn(worker, 0, 1, 0, true).result().unwrap();
    }
    let common = isolated(0, 2);
    start(common, 3);
    run(common);
    let first = fork(common);
    let next = isolated(common, 4);
    let last = isolated(common, 5);
    ctl(common, b::DROP, 0);
    let copy = fork(next);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let clean = k::save().result().unwrap().a;
    let flags = m::PARTIAL | m::SERIAL | m::APPLY;
    let a = join(first, 0, flags);
    assert_eq!((a.a, a.c), (m::APPLIED, 4));
    let b = join(next, 0, flags);
    // The blind overwrite already imported into MAIN supersedes the
    // missing writer in this child. Reading that value is still valid.
    assert_eq!((b.a, b.c, b.d), (m::APPLIED, 8, 1));
    assert_eq!(k::task(4).c, 42);
    assert_eq!(k::task(2).a, k::state::PARKED);
    k::restore(clean, 0).result().unwrap();
    let c = join(copy, last, flags);
    assert_eq!((c.a, c.b, c.c, c.d), (m::APPLIED, 3, 28, 2));
    assert_eq!(report(m::CUT, 1, 0).e, 4);
    assert_ne!(report(m::TOTAL, 0, 0).d, 0);
    assert_eq!(k::task(4).c, 42);
    post(&[5, 42]);
}
extern "C" fn access(_: usize, tid: usize) -> ! {
    match tid {
        1 => put(9, 42),
        2 => k::exit(get(9) as usize),
        _ => {
            k::emit(32, 0).result().unwrap();
        }
    }
    k::exit(tid)
}
fn reader() {
    for _ in 0..3 {
        k::spawn(access, 0, 1, 0, true).result().unwrap();
    }
    let mark = k::save().result().unwrap().a;
    let writer = isolated(0, 1);
    let old = fork(writer);
    let reader = isolated(0, 2);
    let flags = m::PARTIAL | m::SERIAL | m::APPLY;
    assert_eq!(join(writer, reader, flags).a, m::APPLIED);
    assert_eq!(report(m::ORDER, 0, 0).a, reader);
    let later = isolated(0, 3);
    k::restore(mark, 0).result().unwrap();
    assert_eq!(join(old, 0, flags).a, m::APPLIED);
    assert_eq!(join(later, 0, m::SERIAL | m::APPLY).a, m::CONFLICT);
    let plan = join(later, 0, flags);
    assert_eq!((plan.a, plan.c, plan.d), (m::APPLIED, 4, 1));
    assert_ne!(plan.e & m::STALE_READ, 0);
    assert_eq!(k::task(2).a, k::state::PARKED);
    post(&[32]);
}
#[path = "common/overlap.rs"]
mod overlap;
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    inherited();
    assert_eq!(k::reset().a, base);
    overlap::superseded(false);
    assert_eq!(k::reset().a, base);
    reader();
    assert_eq!(k::reset().a, base);
    k::println!(
        "SLICE DAG PASS | shared=once restore=exact reader=blocked blind=42 overwritten=42"
    );
    k::exit(0)
}
