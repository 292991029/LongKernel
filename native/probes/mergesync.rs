//! Waiting peers and lock handoffs also change tasks that did not run.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use lk::{event, state};
extern "C" fn caller(_: usize, _: usize) -> ! {
    let r = k::call(2, 40, 1).result().unwrap();
    k::emit(r.b, 1).result().unwrap();
    k::exit(r.b)
}
extern "C" fn server(_: usize, _: usize) -> ! {
    let r = k::recv().result().unwrap();
    k::reply(r.a, r.b + 2, r.c).result().unwrap();
    k::exit(2)
}
extern "C" fn single(value: usize, id: usize) -> ! {
    k::emit(value, id).result().unwrap();
    k::exit(value)
}
extern "C" fn locked(_: usize, id: usize) -> ! {
    k::lock(2).result().unwrap();
    k::exit(id)
}
extern "C" fn observe(_: usize, _: usize) -> ! {
    let r = k::who().result().unwrap();
    k::exit(r.e)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    k::spawn(caller, 0, 1, 0, true).result().unwrap();
    k::spawn(server, 0, 1, 0, true).result().unwrap();
    k::spawn(single, 7, 1, 0, true).result().unwrap();
    k::spawn(observe, 0, 1, 0, true).result().unwrap();
    let req = isolated(0, 1);
    let svc = isolated(0, 2);
    let observer = isolated(0, 4);
    let plain = isolated(0, 3);
    // The server thought there was no caller. Neither isolated SEND
    // nor isolated RECV can be installed side by side.
    assert_eq!(join(req, svc, m::APPLY | m::SERIAL).e, m::IPC);
    assert_ne!(report(m::PAIR, 0, 1).d & 2, 0);
    assert_eq!(join(observer, plain, m::APPLY | m::SERIAL).e, m::OBSERVED);
    let child = fork(req);
    start(child, 2);
    assert_eq!(step(child, 2).c, event::RECV);
    assert_eq!(join(child, plain, m::APPLY).c, 7);
    assert_eq!(k::task(1).a, state::REPLY);
    assert_eq!(k::task(2).a, state::READY);
    assert_eq!(k::task(3).c, 7);
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(1).c, 42);
    assert_eq!(k::task(2).c, 2);
    post(&[7, 42]);
    assert_eq!(k::reset().a, base);
    for _ in 0..2 {
        k::spawn(locked, 0, 1, 0, false).result().unwrap();
    }
    k::spawn(single, 8, 1, 0, true).result().unwrap();
    let a = fork(0);
    let b = fork(0);
    // Compare two independent attempts, even though both will end
    // with a free lock. The release clocks cannot both be installed.
    for (id, t) in [(a, 1), (b, 2)] {
        assert_eq!(step(id, t).c, event::LOCK);
        assert_eq!(step(id, t).c, event::EXIT);
    }
    assert_eq!(join(a, b, m::APPLY).e, m::LOCK);
    assert_eq!(report(m::PAIR, 0, 1).e, 4);
    ctl(a, b::DROP, 0);
    ctl(b, b::DROP, 0);
    assert_eq!(k::advance(1, 128).c, event::LOCK);
    assert_eq!(k::advance(2, 128).c, event::WAIT);
    let wake = fork(0);
    assert_eq!(step(wake, 1).c, event::EXIT);
    let other = fork(0);
    start(other, 3);
    assert_eq!(step(other, 3).c, event::EMIT);
    let out = join(wake, other, m::APPLY);
    assert_eq!((out.a, out.c), (m::APPLIED, 7));
    assert_eq!(k::links(2).b, 4);
    assert_eq!(k::task(2).a, state::READY);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    assert_eq!(k::links(2).b, 0);
    post(&[8]);
    assert_eq!(k::reset().a, base);
    // No overlapping resources. Combining two passive receivers would
    // strand the whole group, so the final-state check must still reject.
    for _ in 0..2 {
        k::spawn(server, 0, 1, 0, true).result().unwrap();
    }
    let l = isolated(0, 1);
    let r = isolated(0, 2);
    let before = main_image();
    let stop = join(l, r, m::APPLY);
    assert_eq!((stop.a, stop.e), (m::CONFLICT, m::DEADLOCK));
    assert_eq!(report(m::PAIR, 0, 1).a, 0);
    assert_eq!(before, main_image());
    assert_eq!(join(l, r, m::BEST | m::APPLY).b, 1);
    assert_eq!(k::task(2).a, state::PARKED);
    assert_eq!(k::reset().a, base);
    k::println!("MERGE SYNC PASS | rpc=42 lock=handoff observer=blocked joint_deadlock=blocked");
    k::exit(0)
}
