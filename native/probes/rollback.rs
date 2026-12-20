//! A->B->C and D->E finish independently. Roll C back; only A,B,C restart.
#![no_std]
#![no_main]
use lk::{self as k, err, policy as p, state as s, stop};
extern "C" fn worker(peer: usize, id: usize) -> ! {
    match id {
        1 | 4 => {
            let r = k::call(peer, 10 * id, id).result().unwrap();
            k::emit(r.b, id).result().unwrap();
            k::exit(r.b);
        }
        2 => {
            let request = k::recv().result().unwrap();
            let r = k::call(peer, request.b + 1, request.c).result().unwrap();
            k::reply(request.a, r.b + 1, r.c).result().unwrap();
            k::exit(r.b + 1);
        }
        _ => {
            let request = k::recv().result().unwrap();
            k::reply(request.a, request.b + 1, request.c)
                .result()
                .unwrap();
            k::exit(request.b + 1);
        }
    }
}
extern "C" fn owner(_: usize, id: usize) -> ! {
    k::lock(2).result().unwrap();
    k::yield_now();
    k::unlock(2).result().unwrap();
    k::exit(id)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for (id, peer) in [2, 3, 0, 5, 0].iter().copied().enumerate() {
        assert_eq!(
            k::spawn(worker, peer, 10 - id, 0, false)
                .result()
                .unwrap()
                .a,
            id + 1
        );
    }
    let start = k::save().result().unwrap().a;
    assert_eq!(k::pick(1, 0).c, k::event::CALL);
    assert_eq!(k::step(p::PI).c, k::event::RECV);
    assert_eq!(k::step(p::PI).c, k::event::CALL);
    assert_eq!(k::task(1).b, 2);
    assert_eq!(k::task(2).b, 3);
    let middle = k::save().result().unwrap().a;
    let follow = k::follow(1, 8, 500).result().unwrap();
    assert_eq!(
        (follow.a, follow.b, follow.c, follow.e),
        (stop::READY, 2, k::event::REPLY, 3)
    );
    let head = k::head().a;
    let from = k::trace(k::trace(head, 0).b, 0).b;
    assert_eq!(k::trace(from, 3).e, 7);
    assert_eq!(k::finish(p::RR).a, stop::FINISHED);
    let d = k::task(4);
    let e = k::task(5);
    assert_eq!((k::task(1).c, d.c), (13, 41));
    assert_eq!(k::affected(start, k::mask(3)).a, 7);
    assert_eq!(k::affected(start, k::mask(4)).a, 24);
    let when = k::head().b;
    let rolled = k::restore(start, k::mask(3)).result().unwrap();
    assert_eq!(rolled.a, 7);
    assert_eq!(k::head().b, when);
    assert_eq!(k::affected(middle, 1).code, err::STALE);
    for id in 1..=3 {
        assert_eq!(k::task(id).a, s::READY)
    }
    assert_eq!((k::task(4), k::task(5)), (d, e));
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    assert_eq!((k::task(4), k::task(5)), (d, e));
    assert_eq!(k::commit().result().unwrap().a, 2);
    let first = k::take().result().unwrap();
    let second = k::take().result().unwrap();
    assert_eq!((first.a, first.b, second.a, second.b), (4, 41, 1, 13));
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::restore(start, 0).code, err::STALE);
    assert_eq!(k::reset().a, base);

    for _ in 0..3 {
        k::spawn(owner, 0, 1, 0, false).result().unwrap();
    }
    assert_eq!(k::pick(1, 0).c, k::event::LOCK);
    let lock_mark = k::save().result().unwrap().a;
    assert_eq!(k::pick(2, 0).c, k::event::WAIT);
    assert_eq!(k::affected(lock_mark, 2).a, 2);
    assert_eq!(k::affected(lock_mark, 1).a, 3);
    assert_eq!(k::restore(lock_mark, 1).a, 3);
    assert_eq!(k::task(2).a, s::READY);
    assert_eq!(k::finish(p::RR).a, stop::FINISHED);
    assert_eq!(k::affected(lock_mark, 4).a, 4);
    assert_eq!(k::affected(lock_mark, 2).a, 6);
    assert_eq!(k::affected(lock_mark, 1).a, 7);
    assert_eq!(k::restore(lock_mark, 4).a, 4);
    assert_eq!(k::task(1).a, s::DONE);
    assert_eq!(k::task(2).a, s::DONE);
    assert_eq!(k::task(3).a, s::READY);
    assert_eq!(k::finish(p::RR).a, stop::FINISHED);
    assert_eq!(k::reset().a, base);
    k::println!("ROLLBACK PASS | root=C restored=ABC mask={:#x} DE_unchanged=1 outputs={}:{} {}:{} follow_steps={}",
        rolled.a,first.a,first.b,second.a,second.b,follow.e);
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
