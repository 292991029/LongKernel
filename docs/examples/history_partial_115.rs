//! A partial join consumes the branch. Can we rebase just the discarded
//! path on a fresh input, without repeating accepted work or old stores?
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use k::{derive as d, history as h, state};
use support::*;

fn retain(src: usize) -> usize {
    let q = k::history_create(src, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    k::history_create(src, q.a, q.b, 8, 128, 0)
        .result()
        .unwrap()
        .a
}
extern "C" fn pipeline(arg: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, arg as u8),
        2 => put(1, 42 + get(0) / 2),
        3 => {
            k::emit(get(1) as usize, 3).result().unwrap();
        }
        _ => {
            k::emit(99, 4).result().unwrap();
        }
    }
    k::exit(tid)
}
fn recover(input: usize, commit: bool) {
    for _ in 1..=4 {
        k::spawn(pipeline, input, 1, 0, true).result().unwrap();
    }
    let src = fork(0);
    for id in [2, 3, 4] {
        start(src, id);
        run(src);
    }
    let id = retain(src);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let result = join(src, 0, m::PARTIAL | m::APPLY);
    assert_eq!((result.a, result.d), (m::APPLIED, 1));
    stale(src);
    assert_eq!(k::task(4).a, state::DONE);
    assert_ne!(k::task(3).a, state::DONE);
    if commit {
        post(&[99]);
    }
    let done = k::history_derive(id, d::TASK, 4, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((done.a, done.b), (d::EMPTY, 0));
    let out = k::history_derive(id, d::EMIT, 3, 1, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((out.a, out.c, out.f), (d::BUILT, 6, 0));
    let work = k::derive_info(d::WORK, 0);
    assert_eq!(
        work.b,
        match input {
            0 => 0,
            1 => 2,
            _ => 6,
        }
    );
    assert_eq!(k::derive_info(d::TOTAL, 0).e, 1);
    k::history_ctl(id, h::DROP, 0, 0, 0, 0).result().unwrap();
    ctl(out.b, b::ADOPT, 0);
    let value = 42 + input / 2;
    if commit {
        post(&[value]);
    } else {
        post(&[99, value]);
    }
}
extern "C" fn overwrite(_: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 99),
        2 => {
            put(0, 10);
            put(7, 66);
        }
        3 => {
            put(7, 32);
            k::emit(32, 3).result().unwrap();
        }
        _ => k::exit(get(7) as usize),
    }
    k::exit(tid)
}
fn order() {
    for _ in 1..=4 {
        k::spawn(overwrite, 0, 1, 0, true).result().unwrap();
    }
    let mark = k::save().result().unwrap().a;
    let src = isolated(0, 2);
    start(src, 3);
    run(src);
    let id = retain(src);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let applied = join(src, 0, m::PARTIAL | m::SERIAL | m::APPLY);
    assert_eq!((applied.a, applied.d), (m::APPLIED, 1));
    stale(src);
    let rejected = k::history_derive(id, d::MEMORY, k::SHARED, 1, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!(
        (rejected.a, rejected.b, rejected.f),
        (d::REFUSED, 0, d::COLLISION)
    );
    k::start(4).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(k::task(4).c, 32);
    // Restoring the pre-join mark removes the later overwrite.
    k::restore(mark, 0).result().unwrap();
    let legal = k::history_derive(id, d::TASK, 2, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((legal.a, legal.c, legal.e), (d::BUILT, 2, 0));
    ctl(legal.b, b::ADOPT, 0);
    k::start(4).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(k::task(4).c, 66);
    post(&[]);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for v in 0..=15 {
        for commit in [false, true] {
            recover(v, commit);
            assert_eq!(k::reset().a, base);
        }
    }
    order();
    assert_eq!(k::reset().a, base);
    k::println!("HISTORY PARTIAL PASS | inputs=16 batches=32 accepted=99 once=1 old_writer=rejected restored=66");
    k::exit(0)
}
