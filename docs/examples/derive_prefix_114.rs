//! The same task has already produced its first receipt on MAIN.
//! Change its input, keep unrelated edits and accept only the new suffix.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use k::{derive as d, event};
use support::*;

extern "C" fn job(input: usize, tid: usize) -> ! {
    match tid {
        1 => {
            put(0, 10);
            k::emit(7, 1).result().unwrap();
        }
        2 => put(0, input as u8),
        3 => {
            let mut secret = [0usize; 96];
            unsafe {
                core::ptr::write_volatile(&mut secret[95], 2);
            }
            k::emit(99, 3).result().unwrap();
            let divisor = unsafe { core::ptr::read_volatile(&secret[95]) };
            let value = get(0) as usize / divisor;
            put(16, value as u8);
            k::emit(value, 3).result().unwrap();
        }
        4 => {
            k::emit(8 * get(16) as usize + 2, 4).result().unwrap();
        }
        _ => {
            k::emit(tid * 11, tid).result().unwrap();
        }
    }
    k::exit(tid)
}
fn trial(input: usize, merge: bool, partial: bool) {
    for _ in 0..6 {
        k::spawn(job, input, 1, 0, true).result().unwrap();
    }
    let root = k::save().result().unwrap().a;
    let common = isolated(0, 1);
    start(common, 3);
    assert_eq!(step(common, 3).c, event::EMIT);
    let src = fork(common);
    assert_eq!(step(src, 3).c, event::EMIT);
    for tid in [5, 4] {
        start(src, tid);
        run(src);
    }
    if merge {
        assert_eq!(join(common, 0, m::APPLY).a, m::APPLIED);
    } else {
        ctl(common, b::ADOPT, 0);
    }
    let common_mark = k::save().result().unwrap().a;
    assert_eq!(
        k::branch_derive(src, d::EMIT, 3, 1, 0, 1_000_000).a,
        d::EMPTY
    );
    let pre = k::branch_derive(src, d::EMIT | d::PLAN, 4, 1, 0, 0)
        .result()
        .unwrap();
    assert_eq!((pre.a, pre.c), (d::PLANNED, 12));
    for tid in [2, 5] {
        k::start(tid).result().unwrap();
        k::advance(tid, 64).result().unwrap();
    }
    let before = k::digest(1);
    let all = k::branch_derive(src, d::ALL, 0, 0, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((all.a, all.f), (d::REFUSED, d::COLLISION));
    let second = k::branch_derive(src, d::EMIT, 3, 2, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((second.a, second.c, second.f), (d::BUILT, 4, 0));
    assert_eq!(k::derive_info(d::TOTAL, 0).e, 1);
    ctl(second.b, b::DROP, 0);
    let r = k::branch_derive(src, d::EMIT, 4, 1, 128, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((r.a, r.c, r.f), (d::BUILT, 12, 0));
    let work = k::derive_info(d::WORK, 0);
    assert_eq!(
        work.b,
        match input {
            10 => 0,
            11 => 4,
            _ => 12,
        }
    );
    assert_eq!(k::derive_info(d::TOTAL, 0).e, 2);
    let after = k::digest(1);
    assert_eq!((before.a, before.b), (after.a, after.b));
    // A full restore can expose the same source again on its old input.
    let recent = k::save().result().unwrap().a;
    k::restore(common_mark, 0).result().unwrap();
    let again = k::branch_derive(src, d::EMIT, 4, 1, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((again.a, again.c, again.e), (d::BUILT, 12, 0));
    ctl(again.b, b::DROP, 0);
    ctl(src, b::DROP, 0);
    k::restore(recent, 0).result().unwrap();
    // MAIN advances after the branch was built. Merge the independent
    // outcome and verify that inherited output is published just once.
    k::start(6).result().unwrap();
    assert_eq!(k::advance(6, 64).c, event::EMIT);
    let live = k::save().result().unwrap().a;
    let applied = join(r.b, 0, m::APPLY | if partial { m::PARTIAL } else { 0 });
    assert_eq!(applied.a, m::APPLIED);
    let got = k::digest(0);
    let published = k::save().result().unwrap().a;
    k::restore(live, 0).result().unwrap();
    assert_eq!(k::advance(3, 64).c, event::EMIT);
    k::start(4).result().unwrap();
    assert_eq!(k::advance(4, 64).c, event::EMIT);
    let direct = k::digest(0);
    assert_eq!((got.a, got.b, got.e), (direct.a, direct.b, direct.e));
    k::restore(root, 0).result().unwrap();
    k::restore(published, 0).result().unwrap();
    post(&[7, 99, 55, 66, input / 2, 8 * (input / 2) + 2]);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for i in 0..12 {
        trial(10 + i % 3, i / 3 & 1 != 0, i / 6 != 0);
        assert_eq!(k::reset().a, base);
    }
    k::println!("DERIVE PREFIX PASS | cases=12 shared=once ordinal=2 concurrent=55,66 receipts=72");
    k::exit(0)
}
