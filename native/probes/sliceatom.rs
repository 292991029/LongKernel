//! Cut an intervening release and detect byte overlap at a page boundary.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

#[path = "common/atom.rs"]
mod atom;
use atom::*;
use lk::event;
extern "C" fn stale_writer(_: usize, _: usize) -> ! {
    let _ = get(100);
    put(32, 88);
    unsafe {
        core::arch::asm!("amoswap.w.rl zero, {v}, ({ptr})",ptr=in(reg)(k::SHARED+4),v=in(reg)3usize,options(nostack));
    }
    k::exit(111)
}
extern "C" fn clean(_: usize, _: usize) -> ! {
    k::exit(get(32) as usize)
}
fn releases() {
    for i in 0..2 {
        k::spawn(publish, i, 1, 0, true).result().unwrap();
    }
    for i in [1, 0] {
        k::spawn(read, i, 1, 0, true).result().unwrap();
    }
    k::spawn(stale_writer, 0, 1, 0, true).result().unwrap();
    k::spawn(byte, 100, 1, 0, true).result().unwrap();
    k::spawn(clean, 0, 1, 0, true).result().unwrap();
    let src = fork(0);
    // A rejected release must not replace or contaminate the other half-word.
    for t in [1, 2, 5] {
        start(src, t);
        run(src);
    }
    k::start(6).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let result = join(src, 0, m::PARTIAL | m::APPLY);
    assert_eq!((result.a, result.c), (m::APPLIED, 3));
    assert_eq!(report(m::CUT, 0, 0).c, 16);
    let mark = k::save().result().unwrap().a;
    for t in [3, 7] {
        k::start(t).result().unwrap();
        let sync = k::run(p::FIXED, event::RACE, 0, k::ANY, 128, 0)
            .result()
            .unwrap();
        assert_eq!(sync.a, stop::BLOCKED);
        assert_eq!(k::task(t).c, if t == 3 { 42 } else { 0 });
    }
    k::restore(mark, 0).result().unwrap();
    k::start(4).result().unwrap();
    let plain = k::run(p::FIXED, event::RACE, 0, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!((plain.a, plain.b), (stop::RACE, 4));
    let hits = k::trace(k::head().a, 4);
    assert_ne!(hits.e & 3, 0);
    assert_eq!(hits.e & 16, 0);
}
fn crossing() {
    k::spawn(wide, 0, 1, 0, true).result().unwrap();
    for off in [4100, 4101] {
        k::spawn(byte, off, 1, 0, true).result().unwrap();
    }
    k::spawn(verify, 0, 1, 0, true).result().unwrap();
    let s = fork(0);
    start(s, 2);
    start(s, 3);
    run(s);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let r = join(s, 0, m::PARTIAL | m::APPLY);
    assert_eq!((r.a, r.c), (m::APPLIED, 4));
    let c = report(m::CUT, 0, 0);
    assert!((0..c.a).any(|i| report(m::DETAIL, 0, i).a == k::SHARED + 4100));
    k::start(4).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(4).c, 42);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    releases();
    assert_eq!(k::reset().a, base);
    crossing();
    assert_eq!(k::reset().a, base);
    k::println!("SLICE ATOMIC PASS | release=both discarded=clean wide=8 overlap=4100 next=4101");
    k::exit(0)
}
