//! Cut an invalid RPC and lock chain. Preserve a separate RPC pair and a real priority donation.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use lk::{event, state};
extern "C" fn jobs(_: usize, id: usize) -> ! {
    let value = match id {
        1 => {
            put(0, 99);
            99
        }
        2 => k::call(3, get(0) as usize + 1, 0).result().unwrap().b,
        3 => {
            let r = k::recv().result().unwrap();
            k::lock(4).result().unwrap();
            k::unlock(4).result().unwrap();
            k::reply(r.a, r.b + 1, 0).result().unwrap();
            k::exit(3)
        }
        4 => {
            k::lock(4).result().unwrap();
            k::unlock(4).result().unwrap();
            4
        }
        5 => k::call(6, 10, 0).result().unwrap().b,
        6 => {
            let r = k::recv().result().unwrap();
            k::reply(r.a, r.b + 32, 0).result().unwrap();
            k::exit(6)
        }
        7 => k::who().result().unwrap().e,
        _ => 8,
    };
    k::emit(value, id).result().unwrap();
    k::exit(value)
}

fn find(tid: usize, event: usize) -> usize {
    (0..report(m::CUT, 0, 0).a)
        .find(|&i| {
            let r = report(m::PIECE, 0, i);
            r.b == tid && r.c == event
        })
        .unwrap()
}

fn rpc() {
    for _ in 0..8 {
        k::spawn(jobs, 0, 1, 0, true).result().unwrap();
    }
    let branch = fork(0);
    for tid in 2..=8 {
        start(branch, tid);
    }
    assert_eq!(run(branch).a, stop::BLOCKED);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let before = main_image();
    let plan = join(branch, 0, m::SERIAL | m::PARTIAL);
    assert_eq!(main_image(), before);
    assert_eq!((plan.a, plan.c, plan.d), (m::READY, 176, 2));
    let src = origin(find(2, event::CALL));
    assert_ne!(report(m::PIECE, 0, src).f & m::STALE_READ, 0);
    let receiver = report(m::LINK, 0, find(3, event::RECV));
    assert_eq!((receiver.b, receiver.d), (m::FLOW_IPC, src));
    let lock = report(m::LINK, 0, find(4, event::LOCK));
    assert_eq!((lock.b, lock.c, lock.d), (m::FLOW_LOCK, 4, src));
    let observe = report(m::PIECE, 0, find(7, event::OTHER));
    assert_ne!(observe.f & m::OBSERVED, 0);
    let result = join(branch, 0, m::SERIAL | m::PARTIAL | m::APPLY);
    assert_eq!((result.a, result.c, result.d), (m::APPLIED, 176, 2));
    for tid in [2, 3, 4, 7] {
        assert_eq!(k::task(tid).a, state::PARKED);
    }
    assert_eq!(k::task(5).c, 42);
    assert_eq!(k::task(6).c, 6);
    assert_eq!(k::task(8).c, 8);
    post(&[99, 42, 8]);
}

// A discarded CALL can have a destination without waking it. The
// destination has not received this request. Its unrelated RPC is valid.
// The subsequent EXIT, which *would* wake the discarded caller, is not.
extern "C" fn sender(_: usize, id: usize) -> ! {
    match id {
        1 => put(0, 99),
        2 => {
            let _ = k::call(3, get(0) as usize, 0);
        }
        3 => {
            let value = k::call(4, 10, 0).result().unwrap().b;
            k::emit(value, id).result().unwrap();
        }
        4 => {
            let r = k::recv().result().unwrap();
            k::reply(r.a, r.b + 32, 0).result().unwrap();
        }
        _ => unreachable!(),
    }
    k::exit(id)
}
fn unreceived() {
    for _ in 1..=4 {
        k::spawn(sender, 0, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    for id in 2..=4 {
        start(s, id);
    }
    assert_eq!(run(s).a, stop::BLOCKED);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let r = join(s, 0, m::PARTIAL | m::APPLY);
    assert_eq!((r.a, r.c, r.d), (m::APPLIED, 12, 1));
    assert_eq!(k::task(2).a, state::PARKED);
    assert_eq!(k::task(3).a, state::READY);
    assert_eq!(k::task(4).a, state::DONE);
    let edge = report(m::LINK, 0, find(3, event::EXIT));
    assert_eq!((edge.b, edge.c), (m::FLOW_IPC, 2));
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(3).c, 3);
    post(&[42]);
}
extern "C" fn rank(_: usize, id: usize) -> ! {
    match id {
        1 => {
            k::lock(0).result().unwrap();
            k::unlock(0).result().unwrap();
        }
        2 => {
            k::lock(1).result().unwrap();
            k::lock(0).result().unwrap();
        }
        3 => {
            k::lock(0).result().unwrap();
        }
        4 => {
            k::lock(1).result().unwrap();
        }
        _ => {
            k::emit(42, 0).result().unwrap();
        }
    }
    k::exit(id)
}
fn donation() {
    for priority in [1, 10, 20, 99, 5] {
        k::spawn(rank, 0, priority, 0, false).result().unwrap();
    }
    for (tid, e) in [
        (1, event::LOCK),
        (2, event::LOCK),
        (2, event::WAIT),
        (3, event::WAIT),
    ] {
        assert_eq!(k::advance(tid, 128).c, e);
    }
    let id = fork(0);
    assert_eq!(step(id, 1).c, event::UNLOCK);
    assert_eq!(step(id, 5).c, event::EMIT);
    assert_eq!(step(id, 5).c, event::EXIT);
    assert_eq!(k::advance(4, 128).c, event::WAIT);
    let r = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((r.a, r.c, r.d), (m::APPLIED, 16, 1));
    let why = report(m::DETAIL, 0, find(1, event::UNLOCK));
    assert_eq!(why.b, 2);
    assert_ne!(r.e & m::RANK, 0);
    assert_eq!(k::advance(1, 128).c, event::UNLOCK);
    assert_eq!(k::links(2).b, 3);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    post(&[42]);
}
extern "C" fn rr_worker(explicit: usize, id: usize) -> ! {
    if id != 3 {
        k::lock(0).result().unwrap();
        if explicit != 0 {
            k::unlock(0).result().unwrap();
        }
    }
    k::exit(id)
}

fn round_robin(explicit: bool) {
    // Cursor 5 at the fork, cursor 4 after an independent dispatch.
    // Both handoffs start at 2 because actor 1 releases the lock.
    for tid in 1..=5 {
        k::spawn(rr_worker, explicit as usize, 1, 0, tid == 3 || tid == 5)
            .result()
            .unwrap();
    }
    for (tid, e) in [(1, event::LOCK), (2, event::WAIT), (4, event::WAIT)] {
        assert_eq!(k::advance(tid, 128).c, e);
    }
    let id = fork(0);
    let e = if explicit { event::UNLOCK } else { event::EXIT };
    assert_eq!(
        k::branch_run(id, p::RR, e, 1, k::ANY, 128)
            .result()
            .unwrap()
            .a,
        stop::EVENT
    );
    assert_eq!(k::branch_info(id, b::LINKS, 2, 0).b, 1);
    k::start(3).result().unwrap();
    assert_eq!(k::advance(3, 128).c, event::EXIT);
    let mark = k::save().result().unwrap().a;

    // A third waiter really does change the lock dependency.
    k::start(5).result().unwrap();
    assert_eq!(k::advance(5, 128).c, event::WAIT);
    for flags in [0, m::PARTIAL] {
        let plan = join(id, 0, flags);
        assert_eq!((plan.a, plan.e & m::LOCK), (m::CONFLICT, m::LOCK));
    }
    k::restore(mark, 0).result().unwrap();
    assert_eq!(
        k::run(p::RR, e, 1, k::ANY, 128, 0).result().unwrap().a,
        stop::EVENT
    );
    assert_eq!((k::links(2).b, k::links(4).d), (1, 2));
    let reference = k::digest(0).result().unwrap();
    k::restore(mark, 0).result().unwrap();
    let plan = join(id, 0, 0);
    assert_eq!((plan.a, plan.c), (m::READY, 3));
    let actual = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((actual.a, actual.c), (m::APPLIED, 3));
    let d = k::digest(0).result().unwrap();
    assert_eq!((d.a, d.b), (reference.a, reference.b));
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    rpc();
    assert_eq!(k::reset().a, base);
    unreceived();
    assert_eq!(k::reset().a, base);
    donation();
    assert_eq!(k::reset().a, base);
    for explicit in [true, false] {
        round_robin(explicit);
        assert_eq!(k::reset().a, base);
    }
    k::println!("SLICE SYNC PASS | rpc=42 unreceived=42 lock=4 observed=blocked rank=2 rr=2");
    k::exit(0)
}
