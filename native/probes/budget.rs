//! Compare bounded execution and a full quantum, and force a wait cycle.
#![no_std]
#![no_main]
use lk::{self as k, err, event as e, policy as p, stop};

extern "C" fn spin(_: usize, _: usize) -> ! {
    k::burn(3);
    k::exit(55)
}
extern "C" fn short(_: usize, _: usize) -> ! {
    for _ in 0..1100 {
        k::yield_now();
    }
    k::exit(9)
}
extern "C" fn dead(first: usize, _: usize) -> ! {
    k::lock(first).result().unwrap();
    k::lock(1 - first).result().unwrap();
    k::exit(0)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let cap = k::limits().result().unwrap();
    let base = k::memory().a;
    k::spawn(spin, 0, 1, 0, false).result().unwrap();
    let limit = k::run(p::RR, e::EXIT, 1, k::ANY, 6, 500).result().unwrap();
    assert_eq!((limit.a, limit.c), (stop::BUDGET, e::LIMIT));
    let left = k::reg(1, 0).f;
    assert!(left > 0 && left < 10_000);
    assert_eq!(k::task(1).e, 0);
    assert_eq!(k::step(p::FIXED).c, e::TIMER);
    assert_eq!(k::task(1).e, 1);
    let second = k::trace(k::head().a, 3).a;
    assert!(second >= left && second < 10000);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    assert_eq!(k::task(1).c, 55);
    k::reset();

    k::spawn(dead, 0, 2, 0, false).result().unwrap();
    k::spawn(dead, 1, 1, 0, false).result().unwrap();
    for id in [1, 2, 1, 2] {
        k::pick(id, 0).result().unwrap();
    }
    assert_eq!(k::follow(1, 20, 300).code, err::CYCLE);
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::pick(1, 0).code, err::STATE);
    k::reset();

    let m = k::save().result().unwrap().a;
    for _ in 1..cap.c {
        k::save().result().unwrap();
    }
    assert_eq!(k::save().code, err::FULL);
    assert_eq!(k::spawn(spin, 0, 0, 0, false).code, err::BUSY);
    k::discard(m).result().unwrap();
    assert_eq!(k::restore(m, 0).code, err::STALE);
    let m2 = k::save().result().unwrap().a;
    assert_ne!(m, m2);
    k::reset();
    k::spawn(short, 0, 1, 0, false).result().unwrap();
    let first = k::head().d + 1;
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    let head = k::head();
    assert_eq!(head.d - head.c + 1, cap.d);
    assert_eq!(k::trace(first, 0).code, err::STALE);
    assert_eq!(k::trace(head.c, 0).a, head.c);
    assert_eq!(k::trace(head.d, 0).f, e::EXIT);
    let micro = k::task(1);
    assert!(micro.d > 0);
    assert_eq!(k::reset().a, base);
    k::println!("BUDGET PASS | limit_us=500 observed_ticks={} residual={} next_cpu={} ring={} yields=1100 cpu={} cycle=detected",limit.f,left,second,cap.d,micro.d);
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
