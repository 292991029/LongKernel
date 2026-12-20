//! Use the exact same frozen registers with three independent policy trials.
#![no_std]
#![no_main]
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use lk::{self as k, err, event as e, policy as p, state as s, stop};

static mut TAG: usize = 0;
extern "C" fn actor(work: usize, id: usize) -> ! {
    if id != 2 {
        k::lock(0).result().unwrap();
    }
    let hart = k::who().b;
    unsafe { write_volatile(addr_of_mut!(TAG), 100 * id + hart) }
    k::burn(work);
    if id != 2 {
        k::unlock(0).result().unwrap();
    }
    // C wrote the tag before A ran. After adoption its memory on hart 0
    // must still reflect the secondary hart that produced that version.
    let saved = unsafe { read_volatile(addr_of_mut!(TAG)) };
    k::emit(saved, id).result().unwrap();
    k::exit(saved)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let caps = k::info(1).result().unwrap();
    let harts = caps.e;
    if harts < 4 {
        assert_eq!(
            k::race(p::FIXED | (p::PI << 8) | (p::RR << 16), 0, 0, k::ANY, 32, 0).code,
            err::OFFLINE
        );
        k::println!("RACE OFFLINE harts={}", harts);
        k::exit(0)
    }
    let before = k::memory().a;
    for (i, (work, pri)) in [(2, 4), (10, 3), (2, 1)].iter().copied().enumerate() {
        k::spawn(actor, work, pri, 0, i != 2).result().unwrap();
    }
    assert_eq!(k::run(p::FIXED, e::LOCK, 3, 0, 32, 0).a, stop::EVENT);
    k::start(1);
    k::start(2);
    assert_eq!(k::run(p::FIXED, e::WAIT, 1, 0, 32, 0).a, stop::EVENT);
    let save = k::save().result().unwrap();
    let root = k::head();
    let group_before = [k::task(1), k::task(2), k::task(3)];
    let policies = p::FIXED | (p::PI << 8) | (p::RR << 16);
    let mut chosen = 0;
    let mut best = usize::MAX;
    let trial = k::race(policies, e::EXIT, 1, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!(trial.a, 3);
    for h in 1..=3 {
        let stop = k::lane(h, 0).result().unwrap();
        let info = k::lane(h, 1);
        let a = k::lane(h, 2);
        k::println!(
            "hart={} policy={} stop={} steps={} elapsed={} A.value={} A.quanta={}",
            h,
            info.a,
            stop.a,
            stop.e,
            stop.f,
            a.c,
            a.e
        );
        assert_eq!((stop.a, stop.b, stop.c), (stop::EVENT, 1, e::EXIT));
        assert_eq!((a.a, a.c), (s::DONE, 100 + h));
        assert_eq!(info.b, stop.e);
        assert_eq!(k::lane_trace(h, 1, 3).f, h);
        assert_eq!(k::lane_trace(h, stop.e, 0).f, e::EXIT);
        if stop.f < best {
            best = stop.f;
            chosen = h;
        }
    }
    assert_eq!(k::head(), root);
    assert_eq!([k::task(1), k::task(2), k::task(3)], group_before);
    let selection = k::adopt(chosen).result().unwrap();
    assert_eq!(k::trace(selection.b, 0).f, e::ADOPT);
    assert_eq!(k::lane(1, 0).code, err::STALE);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    assert_eq!(k::task(3).c, 300 + chosen);
    let alternate = k::save().result().unwrap();
    k::restore(save.a, 0).result().unwrap();
    assert_eq!(k::head().a, root.a);
    assert_eq!([k::task(1), k::task(2), k::task(3)], group_before);
    let early = k::race(policies | p::FIRST, e::EXIT, 1, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!(early.a, 3);
    assert_eq!(early.f, chosen);
    assert_eq!(k::lane(early.f, 0).a, stop::EVENT);
    let mut cancelled = 0;
    for h in 1..=3 {
        if h != early.f && k::lane(h, 0).a == stop::CANCELLED {
            cancelled += 1;
            assert_eq!(k::adopt(h).code, err::STATE);
            assert_eq!(k::head().a, root.a);
            assert_eq!(k::lane(early.f, 0).a, stop::EVENT);
        }
    }
    assert!(cancelled >= 1);
    k::adopt(early.f).result().unwrap();
    k::restore(alternate.a, 0).result().unwrap();
    let count = k::commit().a;
    assert_eq!(count, 3);
    let mut emitted = 0;
    for _ in 1..=count {
        let msg = k::take().result().unwrap();
        if msg.c == 1 || msg.c == 3 {
            assert_eq!(msg.b, msg.c * 100 + chosen)
        }
        emitted |= k::mask(msg.c);
    }
    assert_eq!(emitted, 7);
    assert_eq!(k::reset().a, before);
    k::println!(
        "RACE PASS | winner={} selected_ticks={} actual_race_ticks={} early_cancelled={} committed={}",
        chosen,
        best,
        trial.b,
        cancelled,
        count
    );
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
