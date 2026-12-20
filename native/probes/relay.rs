//! Each successful recovery resumes the same two live loops. Task 2 is
//! unrelated but ready at every checkpoint. No reset or manual scheduling
//! between rounds. The previous committed batch stays unread during GUARD.
#![no_std]
#![no_main]
use lk::{self as k, err, event, guard as g, hint, policy as p, state, stop};

#[path = "common/hints.rs"]
mod hints;
const ROUNDS: usize = 96;
extern "C" fn consumer(_: usize, id: usize) -> ! {
    for n in 1..=ROUNDS {
        k::lock(0).result().unwrap();
        let data = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
        if data != n {
            k::emit(666, id).result().unwrap();
            unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
        }
        k::unlock(0).result().unwrap();
        k::emit(data, id).result().unwrap();
    }
    k::exit(ROUNDS)
}
extern "C" fn independent(_: usize, _: usize) -> ! {
    for _ in 0..(2 * ROUNDS) {
        k::yield_now();
    }
    k::exit(0)
}
extern "C" fn producer(_: usize, _: usize) -> ! {
    for n in 1..=ROUNDS {
        k::lock(0).result().unwrap();
        unsafe {
            core::ptr::write_volatile(k::SHARED as *mut usize, n);
        }
        k::unlock(0).result().unwrap();
    }
    k::exit(ROUNDS)
}
fn drain(n: usize, offset: usize) {
    let r = k::take().result().unwrap();
    assert_eq!(
        (r.a, r.b, r.c, r.d, r.e, r.f),
        (1, n, 1, offset + n, 0, offset + n)
    );
    assert_eq!(k::take().code, err::NOENT);
}
fn exercise(harts: usize, pass: usize, offset: usize) -> (usize, usize, usize) {
    let base = k::memory().a;
    k::spawn(consumer, 0, 9, 0, false).result().unwrap();
    k::spawn(independent, 0, 1, 0, false).result().unwrap();
    k::spawn(producer, 0, 4, 0, false).result().unwrap();
    let mut high = 0;
    let mut dispatches = 0;
    let mut foreign = 0;
    let mut faults = 0;
    let mut attempts = 0;
    for n in 1..=ROUNDS {
        let root = k::head().a;
        let r = if pass == 0 {
            k::guard(&[p::FIXED], 64, 0, g::UNTIL_EMIT | 1, n)
        } else {
            k::adapt(p::FIXED, hint::SIMILAR | 77, 64, 0, g::UNTIL_EMIT | 1, n)
        }
        .result()
        .unwrap();
        attempts += r.c;
        let win = k::attempt(r.b, 1).result().unwrap();
        assert_eq!(k::attempt(r.b, 0).a, stop::REACHED);
        assert_eq!(k::trace(win.b, 0).b, root);
        if r.a == g::CLEAN {
            assert_ne!(pass, 0);
            assert_eq!((r.c, r.d, k::head().a), (1, stop::REACHED, win.c));
            assert_eq!(k::trace(win.b, 0).c, 3);
            let last = k::hint(hint::LAST, 0, 0, 0).result().unwrap();
            assert_eq!((last.d, last.e, last.f), (win.a, 0, 0));
        } else {
            assert_eq!((r.a, r.d), (g::RECOVERED, stop::FAULT));
            assert_eq!(k::trace(k::head().a, 0).b, win.c);
            faults += 1;
        }
        assert_eq!((k::task(1).a, k::links(1).e), (state::READY, 1));
        assert_eq!(k::trace(win.c, 0).f, event::EMIT);
        if win.d != 0 {
            foreign += 1;
        }
        dispatches += r.e;
        if n > 1 {
            assert_eq!(k::commit().code, err::BUSY);
            drain(n - 1, offset);
        }
        let pubout = k::commit().result().unwrap();
        assert_eq!((pubout.a, pubout.b), (1, offset + n));
        let used = k::memory().a;
        if n == 1 {
            high = used;
        } else {
            assert_eq!(used, high);
        }
    }
    drain(ROUNDS, offset);
    assert_eq!(foreign, if harts > 1 { faults } else { 0 });
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    assert_eq!(
        (k::task(1).c, k::task(2).c, k::task(3).c),
        (ROUNDS, 0, ROUNDS)
    );
    if pass == 0 {
        assert_eq!(k::trace(1, 0).code, err::STALE);
    }
    assert_eq!(k::reset().a, base);
    k::println!("LKRELAY pass={} rounds={} faults={} hits={} attempts={} dispatches={} cross_hart={} receipts={} harts={}",pass,ROUNDS,faults,ROUNDS-faults,attempts,dispatches,foreign,ROUNDS,harts);
    (faults, attempts, dispatches)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    if k::input(0).a != 0 {
        // One live workload per boot. Never run a failing baseline just
        // to demonstrate a hit, and never publish a record twice.
        hints::import(0);
        let run = exercise(harts, 1, 0);
        let stats = k::hint(hint::STATS, 0, 0, 0).result().unwrap();
        assert_eq!((stats.c, stats.d), (ROUNDS, ROUNDS - run.0));
        hints::export();
        k::println!(
            "RELAY PASS | faults={} hits={} committed={} harts={}",
            run.0,
            stats.d,
            ROUNDS,
            harts
        );
        k::exit(0)
    }
    let plain = exercise(harts, 0, 0);
    assert_eq!(plain.0, ROUNDS);
    if k::info(1).c & k::feature::ADAPT != 0 {
        let cold = exercise(harts, 1, ROUNDS);
        let hot = exercise(harts, 2, 2 * ROUNDS);
        assert!(cold.0 > 0 && cold.0 < ROUNDS && cold.1 < plain.1);
        assert_eq!((hot.0, hot.1), (0, ROUNDS));
        let stats = k::hint(hint::STATS, 0, 0, 0).result().unwrap();
        assert_eq!(
            (stats.c, stats.d, stats.e, stats.f),
            (2 * ROUNDS, 2 * ROUNDS - cold.0, 0, cold.0)
        );
    }
    k::println!(
        "RELAY PASS | baseline_faults={} committed_per_pass={} harts={}",
        plain.0,
        ROUNDS,
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
