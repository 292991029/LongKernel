//! One decision changes, every later decision uses the same fixed priorities.
#![no_std]
#![no_main]
use lk::{self as k, event as ev, policy as p, state as st, stop};

extern "C" fn actor(arg: usize, id: usize) -> ! {
    if id != 2 {
        k::lock(0).result().unwrap();
    }
    k::burn(arg);
    if id != 2 {
        k::unlock(0).result().unwrap();
    }
    k::exit(100 + id)
}

fn dump(mut end: usize, ancestor: usize) {
    while end != ancestor {
        let r = k::trace(end, 0).result().unwrap();
        let meta = k::trace(end, 1);
        let tm = k::trace(end, 2);
        let p = k::trace(end, 3);
        k::println!(
            "  #{} parent={} task={} event={} cpu={} charged={} wake={} at={:#x}",
            r.a,
            r.b,
            r.c,
            r.f,
            p.a,
            meta.e,
            meta.c,
            tm.b
        );
        end = r.b;
    }
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    k::info(1).result().unwrap();
    for (i, (work, pri)) in [(2, 4), (10, 3), (2, 1)].iter().copied().enumerate() {
        assert_eq!(
            k::spawn(actor, work, pri, 0, i != 2).result().unwrap().a,
            i + 1
        );
    }
    let taken = k::run(p::FIXED, ev::LOCK, 3, 0, 10, 0).result().unwrap();
    assert_eq!(taken.a, stop::EVENT);
    k::start(1).result().unwrap();
    k::start(2).result().unwrap();
    assert_eq!(k::step(p::FIXED).c, ev::WAIT);
    for _ in 0..5 {
        assert_eq!(k::step(p::FIXED).b, 2)
    }
    for _ in 0..2 {
        assert_eq!(k::step(p::PI).b, 3)
    }
    let mark = k::save().result().unwrap();
    let before = k::task(3);
    assert_eq!((before.e, k::task(1).b), (2, 3));
    k::println!(
        "checkpoint={} head={} C.quanta={} A.owner={}",
        mark.a,
        mark.b,
        before.e,
        k::task(1).b
    );
    let baseline = k::run(p::FIXED, ev::EXIT, 1, k::ANY, 64, 0)
        .result()
        .unwrap();
    let late = k::head();
    k::println!("fixed A.finish={} ticks steps={}", late.b, baseline.e);
    k::restore(mark.a, 0).result().unwrap();
    let picked = k::pick(3, 500).result().unwrap();
    let fork = k::head().a;
    dump(fork, mark.b);
    assert_eq!(picked.c, ev::UNLOCK);
    assert_eq!(k::task(3).e, 2);
    assert_eq!(k::task(1).a, st::READY);
    assert_eq!(k::trace(fork, 1).c, k::mask(1));
    assert_eq!(k::trace(fork, 1).e, 0);
    let changed = k::run(p::FIXED, ev::EXIT, 1, k::ANY, 64, 0)
        .result()
        .unwrap();
    let early = k::head();
    k::println!(
        "pick C once then fixed A.finish={} ticks steps={}",
        early.b,
        changed.e + 1
    );
    assert_eq!(k::trace(late.a, 0).f, ev::EXIT);
    assert_eq!(k::trace(mark.b + 1, 0).c, 2);
    assert_eq!(k::trace(fork, 0).b, mark.b);
    assert_eq!(k::trace(fork, 0).c, 3);
    assert!(early.b < late.b);
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    k::restore(mark.a, 0).result().unwrap();
    let until = k::run(p::PI, ev::UNLOCK, 3, 0, 20, 500).result().unwrap();
    assert_eq!(
        (until.a, until.b, until.c, until.e),
        (stop::EVENT, 3, ev::UNLOCK, 1)
    );
    k::restore(mark.a, 0).result().unwrap();
    let flow = k::follow(1, 20, 500).result().unwrap();
    assert_eq!((flow.a, flow.e), (stop::READY, 1));
    k::println!("follow A: released by task {} in {} ticks", flow.b, flow.f);
    k::println!("ONE PASS");
    k::exit(0)
}

#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
