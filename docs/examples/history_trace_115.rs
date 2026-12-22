//! Count actual worker ECALLs in QEMU's trap log. Two optional input bytes
//! select the number of pure reuses and whether MAIN then changes an input.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use k::{derive as d, event, history as h};
use support::*;

extern "C" fn work(_: usize, tid: usize) -> ! {
    if tid == 1 {
        put(0, 2);
        k::exit(0)
    }
    let n = get(0) as usize;
    for _ in 0..64 {
        k::yield_now();
    }
    k::exit(42 + n)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let mut raw = [8, 1];
    if k::input(0).a == 2 {
        assert_eq!(k::read_input(0, &mut raw), Ok(2));
    }
    let copies = raw[0] as usize;
    let change = raw[1] as usize;
    assert!(change <= 1);
    let base = k::memory().a;
    k::spawn(work, 0, 1, 0, true).result().unwrap();
    k::spawn(work, 0, 1, 0, false).result().unwrap();
    let pages = k::memory().a;
    let src = fork(0);
    assert_eq!(run(src).a, stop::BLOCKED);
    let q = k::history_create(src, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    let id = k::history_create(src, q.a, q.b, copies + change, 256, 0)
        .result()
        .unwrap()
        .a;
    ctl(src, b::DROP, 0);
    stale(src);
    assert_eq!(k::memory().a, pages);
    let mut pc = 0;
    let mut yields = 0;
    for i in 0..q.a {
        let r = k::history_info(id, h::ROW, i).result().unwrap();
        if r.b == event::YIELD {
            let addr = k::trace(r.c, 2).result().unwrap().b;
            assert!(pc == 0 || pc == addr);
            pc = addr;
            yields += r.e;
        }
    }
    assert_eq!(yields, 64);
    assert_ne!(pc, 0);
    for _ in 0..copies {
        let out = k::history_derive(id, d::TASK, 2, 0, 0, 1_000_000)
            .result()
            .unwrap();
        assert_eq!((out.a, out.e), (d::BUILT, 0));
        assert_eq!(k::branch_info(out.b, b::TASK, 2, 0).c, 42);
        assert_eq!(k::derive_info(d::WORK, 0).d, q.c);
        ctl(out.b, b::DROP, 0);
        assert_eq!(k::memory().a, pages);
    }
    if change == 1 {
        k::start(1).result().unwrap();
        assert_eq!(k::advance(1, 64).c, event::EXIT);
        let out = k::history_derive(id, d::TASK, 2, 0, 256, 2_000_000)
            .result()
            .unwrap();
        assert_eq!(out.a, d::BUILT);
        assert!(out.e >= 65);
        assert_eq!(k::branch_info(out.b, b::TASK, 2, 0).c, 44);
        ctl(out.b, b::DROP, 0);
    }
    let bill = k::history_info(id, h::USAGE, 0);
    assert_eq!((bill.c, bill.e), (copies + change, copies + change));
    if change == 0 {
        assert_eq!(bill.d, 0);
    }
    assert_eq!(k::reset().a, base);
    k::println!(
        "HISTORY TRACE PASS | pc={:#x} copies={} changed={} steps={} original_steps={}",
        pc,
        copies,
        change,
        bill.d,
        q.c
    );
    k::exit(0)
}
