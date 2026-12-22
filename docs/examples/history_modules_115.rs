//! Archive computations from two unmodified ABI 1.14 worker images.
//! Module 1 is racer.c. Module 2 is consumer.rs (no payload) or
//! observer.rs (one input byte). No worker knows the history ABI.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use k::{derive as d, event, history as h, state};
use support::*;

extern "C" fn change(_: usize, _: usize) -> ! {
    put(0, 1);
    k::exit(1)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let observer = k::input(0).result().unwrap().a == 1;
    let base = k::memory().a;
    assert_eq!(k::image_info(0).result().unwrap().e, 3);
    k::spawn(change, 0, 1, 0, true).result().unwrap();
    assert_eq!(k::spawn_image(1, 0, 1, 0, false).result().unwrap().a, 2);
    assert_eq!(k::spawn_image(2, 1, 1, 0, false).result().unwrap().a, 3);
    let src = fork(0);
    assert_eq!(run(src).a, stop::BLOCKED);
    let cost = k::history_create(src, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    let id = k::history_create(src, cost.a, cost.b, 2, 128, 0)
        .result()
        .unwrap()
        .a;
    ctl(src, b::DROP, 0);
    stale(src);
    assert_eq!(info(0, b::STATS).a, 0);
    let copy = k::history_derive(id, d::TASK, 3, 0, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((copy.a, copy.c, copy.e, copy.f), (d::BUILT, 6, 0, 0));
    assert_eq!(
        k::branch_info(copy.b, b::TASK, 3, 0).c,
        usize::from(!observer)
    );
    ctl(copy.b, b::DROP, 0);

    k::start(1).result().unwrap();
    assert_eq!(k::advance(1, 128).c, event::EXIT);
    let before = main_image();
    let new = k::history_derive(id, d::TASK, 3, 0, 128, 1_000_000)
        .result()
        .unwrap();
    let usage = k::history_info(id, h::USAGE, 0).result().unwrap();
    assert_eq!(
        (usage.c, usage.d, usage.e),
        (2, new.e, if observer { 1 } else { 2 })
    );
    k::history_ctl(id, h::DROP, 0, 0, 0, 0).result().unwrap();
    assert_eq!(k::history_info(id, h::STATUS, 0).code, err::STALE);
    assert_eq!(main_image()[..4], before[..4]);
    assert_eq!(k::take().code, err::NOENT);
    if observer {
        // The observer explicitly checks for 1 and faults on 2.
        assert_eq!((new.a, new.b, new.f), (d::REFUSED, 0, d::FAULT));
        assert_eq!(main_image()[5..], before[5..]);
        assert_eq!(k::task(3).a, state::READY);
        k::println!("HISTORY MODULES PASS | external=2 observer=isolated source=gone");
    } else {
        assert_eq!((new.a, new.c, new.f), (d::BUILT, 6, 0));
        let work = k::derive_info(d::WORK, 0).result().unwrap();
        // New input to the C worker, then a new value read by the Rust worker.
        assert_eq!(work.b, 6);
        assert_eq!(k::branch_info(new.b, b::TASK, 3, 0).c, 2);
        let result = info(new.b, b::DIGEST);
        for (tid, event) in [
            (2, event::LOCK),
            (2, event::UNLOCK),
            (3, event::LOCK),
            (3, event::UNLOCK),
            (3, event::EMIT),
            (3, event::EXIT),
        ] {
            assert_eq!(k::advance(tid, 128).c, event);
        }
        let direct = k::digest(0);
        assert_eq!(
            (result.a, result.b, result.e),
            (direct.a, direct.b, direct.e)
        );
        ctl(new.b, b::ADOPT, 0);
        post(&[2]);
        k::println!("HISTORY MODULES PASS | external=2 consumer=1->2 source=gone");
    }
    assert_eq!(k::reset().a, base);
    k::exit(0)
}
