//! Mixed dependency path. A waits on lock 0 held by B, B waits on an
//! RPC to C, and C waits on lock 2 held by D. E is independent.
#![no_std]
#![no_main]
use lk::{self as k, err, event as e, policy as p, state, stop};

extern "C" fn work(_: usize, id: usize) -> ! {
    match id {
        1 => {
            k::lock(0).result().unwrap();
        }
        2 => {
            k::lock(0).result().unwrap();
            let r = k::call(3, 17, 7).result().unwrap();
            assert_eq!((r.a, r.b, r.c), (3, 18, 7));
            k::unlock(0).result().unwrap();
        }
        3 => {
            let req = k::recv().result().unwrap();
            k::lock(2).result().unwrap();
            k::reply(req.a, req.b + 1, req.c).result().unwrap();
        }
        4 => {
            k::lock(2).result().unwrap();
            k::yield_now();
            k::unlock(2).result().unwrap();
        }
        _ => {}
    }
    k::exit(id)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for (priority, deadline) in [(20, 100), (3, 400), (2, 0), (1, 900), (15, 300)] {
        k::spawn(work, 0, priority, deadline, false)
            .result()
            .unwrap();
    }
    for (id, ev) in [
        (4, e::LOCK),
        (2, e::LOCK),
        (2, e::CALL),
        (3, e::RECV),
        (3, e::WAIT),
        (1, e::WAIT),
    ] {
        assert_eq!(k::pick(id, 0).result().unwrap().c, ev);
    }
    let snapshot = k::save().result().unwrap();
    assert_eq!(k::affected(snapshot.a, 1).a, 15);
    assert_eq!(k::links(2).b, 1);
    assert_eq!(k::links(4).b, 4);
    assert_eq!(k::links(3).c, 2);
    assert_eq!(k::links(3).d, 4);
    assert_eq!(k::plan(p::FIXED).a, 5);
    assert_eq!(k::plan(p::ONCE).code, err::ARG);
    let old = k::task(5);
    for policy in [p::PI, p::EDF] {
        k::restore(snapshot.a, 0).result().unwrap();
        let old_head = k::head();
        let plan = k::plan(policy).result().unwrap();
        assert_eq!(
            (plan.a, plan.b, plan.c, plan.d, plan.e, plan.f),
            (4, 1, 15, 24, 20, 100)
        );
        assert_eq!(k::head(), old_head);
        assert_eq!(k::step(policy).b, plan.a);
        let r = k::trace(k::head().a, 3);
        assert_eq!((r.d, r.e), (plan.b, plan.c));
    }
    k::restore(snapshot.a, 0).result().unwrap();
    let follow = k::follow(1, 16, 0).result().unwrap();
    assert_eq!(
        (follow.a, follow.b, follow.c, follow.e),
        (stop::READY, 2, e::UNLOCK, 4)
    );
    assert_eq!(k::task(5), old);
    assert_eq!(k::task(1).a, state::READY);
    assert_eq!(k::links(1).b, 1);
    assert_eq!(k::finish(p::RR).a, stop::FINISHED);
    assert_eq!(k::plan(p::PI).a, 0);
    for id in 1..=5 {
        assert_eq!(k::task(id).c, id)
    }
    assert_eq!(k::reset().a, base);
    k::println!(
        "CHAIN PASS | A-lock-B-call-C-lock-D path=15 fixed=E pi=D edf=D follow={} E_untouched=1",
        follow.e
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
