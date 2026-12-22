//! Recompute a changing RPC producer and stop at an equal reply.
//! Lock handoffs use the recorded policy, including implicit releases.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, event, state};
use support::*;

extern "C" fn rpc(input: usize, tid: usize) -> ! {
    match tid {
        1 => {
            let v = k::call(2, 37, 11).result().unwrap().b;
            k::emit(v, 1).result().unwrap();
            k::exit(v)
        }
        2 => {
            let request = k::recv().result().unwrap();
            let n = get(3) as usize;
            k::reply(request.a, request.b + n / 2, request.c)
                .result()
                .unwrap();
            k::emit(66, 2).result().unwrap();
            k::exit(n)
        }
        3 | 4 => put(3, input as u8),
        _ => {
            k::emit(99, 5).result().unwrap();
        }
    }
    k::exit(tid)
}

fn call(input: usize, first: usize) {
    for tid in 1..=5 {
        k::spawn(rpc, if tid == 3 { 10 } else { input }, 1, 0, true)
            .result()
            .unwrap();
    }
    k::start(3).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let src = fork(0);
    for tid in [1, 2, 5] {
        start(src, tid);
    }
    step(src, first);
    run(src);
    k::start(4).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let base = k::save().result().unwrap().a;
    let reply = k::branch_derive(src, d::REPLY, 1, 2, 64, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((reply.a, reply.c, reply.f), (d::BUILT, 3, 0));
    assert_eq!(k::derive_info(d::TOTAL, 0).e, 0);
    assert_eq!(k::branch_info(reply.b, b::TASK, 1, 0).a, state::READY);
    assert_eq!(k::branch_info(reply.b, b::REG, 1, 12).a, 37 + input / 2);
    assert_eq!(k::branch_info(reply.b, b::TASK, 5, 0).a, state::PARKED);
    ctl(reply.b, b::DROP, 0);
    let emit = k::branch_derive(src, d::EMIT, 1, 1, 64, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((emit.a, emit.c, emit.f), (d::BUILT, 3, 0));
    assert_eq!(k::derive_info(d::TOTAL, 0).e, 1);
    let mut made = 0;
    for i in 0..k::derive_info(d::TOTAL, 0).a {
        let r = k::derive_info(d::ROW, i);
        if r.b == 1 && r.c == event::EMIT {
            made += 1;
            if input == 11 {
                assert_eq!(r.a, d::REUSED);
            } else {
                assert!(matches!(r.a, d::REDONE | d::COVERED));
            }
        }
    }
    assert_eq!(made, 1);
    let expected = info(emit.b, b::DIGEST);
    for t in [1, 2] {
        k::start(t).result().unwrap();
    }
    k::advance(first, 64).result().unwrap();
    k::advance(3 - first, 64).result().unwrap();
    assert_eq!(k::advance(2, 64).c, event::REPLY);
    assert_eq!(k::advance(1, 64).c, event::EMIT);
    let direct = k::digest(0);
    assert_eq!((expected.a, expected.b), (direct.a, direct.b));
    k::restore(base, 0).result().unwrap();
    ctl(emit.b, b::ADOPT, 0);
    post(&[37 + input / 2]);
}

extern "C" fn lock(_: usize, tid: usize) -> ! {
    if tid == 4 {
        k::emit(999, 4).result().unwrap();
        k::exit(4)
    }
    k::lock(6).result().unwrap();
    match tid {
        1 => {
            put(0, 10);
            k::unlock(6).result().unwrap();
        }
        2 => put(0, get(0) + 32),
        _ => {
            k::emit(get(0) as usize, 3).result().unwrap();
        }
    }
    k::exit(tid)
}
fn handoff() {
    for t in 1..=4 {
        k::spawn(lock, 0, t, 0, true).result().unwrap();
    }
    let src = fork(0);
    for i in [4, 1, 2, 3] {
        start(src, i);
        step(src, i);
    }
    // Leave only the owner runnable. RR must select 2, although a PI
    // handoff would pick the higher priority waiter 3.
    step(src, 4);
    assert_eq!(
        k::branch_run(src, p::RR, event::UNLOCK, 1, 6, 128).c,
        event::UNLOCK
    );
    assert_eq!(step(src, 2).c, event::EXIT);
    assert_eq!(step(src, 3).c, event::EMIT);
    let out = k::branch_derive(src, d::VALUE, 42, 3, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((out.a, out.c, out.e, out.f), (d::BUILT, 7, 0, 0));
    let got = info(out.b, b::DIGEST);
    for i in 1..=3 {
        k::start(i).result().unwrap();
        k::advance(i, 64).result().unwrap();
    }
    assert_eq!(k::run(p::RR, event::UNLOCK, 1, 6, 128, 0).c, event::UNLOCK);
    assert_eq!(k::advance(2, 64).c, event::EXIT);
    assert_eq!(k::advance(3, 64).c, event::EMIT);
    let direct = k::digest(0);
    assert_eq!((got.a, got.b), (direct.a, direct.b));
    ctl(out.b, b::ADOPT, 0);
    assert_eq!(k::links(3).b, 1 << 6);
    post(&[42]);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for input in [11, 12] {
        for first in [1, 2] {
            call(input, first);
            assert_eq!(k::reset().a, base);
        }
    }
    handoff();
    assert_eq!(k::reset().a, base);
    k::println!(
        "DERIVE IPC PASS | reply=42,43 sender_first=ok receiver_first=ok rr=2 exit_handoff=3"
    );
    k::exit(0)
}
