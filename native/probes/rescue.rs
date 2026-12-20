//! One ecall per experiment. The controller never restores, chooses a
//! worker, or adopts a lane itself. Only it can publish the winning outbox.
#![no_std]
#![no_main]
use lk::{self as k, err, event as e, guard as g, policy as p, state, stop};

extern "C" fn opposite(first: usize, id: usize) -> ! {
    k::lock(first).result().unwrap();
    k::emit(100 + id, id).result().unwrap();
    k::yield_now();
    k::lock(1 - first).result().unwrap();
    k::unlock(1 - first).result().unwrap();
    k::unlock(first).result().unwrap();
    k::exit(42)
}

extern "C" fn fail(_: usize, id: usize) -> ! {
    k::emit(666, id).result().unwrap();
    unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
}

fn fingerprint() -> (usize, usize) {
    let r = k::digest(1).result().unwrap();
    (r.a, r.b)
}

fn show(r: k::Reply) {
    k::println!(
        "GUARD status={} winner={} tried={} trigger={} dispatches={} elapsed={}",
        r.a,
        r.b,
        r.c,
        r.d,
        r.e,
        r.f
    );
    for i in 1..=r.c {
        let s = k::attempt(i, 0).result().unwrap();
        let d = k::attempt(i, 1).result().unwrap();
        k::println!(
            "TRY id={} plan={:#x} hart={} stop={} steps={} first={} last={} ready={} unfinished={}",
            i,
            d.a,
            d.d,
            s.a,
            s.e,
            d.b,
            d.c,
            d.e,
            d.f
        );
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let baseline = k::memory().a;
    assert_ne!(k::info(1).c & k::feature::GUARD, 0);
    assert_eq!(k::attempt(1, 0).code, err::NOENT);
    k::spawn(opposite, 0, 2, 0, false).result().unwrap();
    k::spawn(opposite, 1, 1, 0, false).result().unwrap();
    let parent = k::head().a;
    let r = k::guard(&[p::RR], 64, 0, k::ANY, 42).result().unwrap();
    show(r);
    assert_eq!((r.a, r.d), (g::RECOVERED, stop::DEADLOCK));
    assert!(r.b > 1 && r.b <= r.c && r.c <= g::PLANS);
    assert_eq!(k::memory().e, 0);
    let mut total = 0;
    for i in 1..=r.c {
        let result = k::attempt(i, 0);
        let detail = k::attempt(i, 1);
        total += result.e;
        if result.e != 0 {
            assert_eq!(detail.c + 1 - detail.b, result.e);
            assert_eq!(k::trace(detail.b, 0).b, parent);
            assert_eq!(k::trace(detail.c, 3).f, detail.d);
        }
        if i < r.b {
            assert_ne!(result.a, stop::FINISHED);
        }
    }
    assert_eq!(total, r.e);
    let bad = k::attempt(1, 1);
    assert_eq!((bad.e, bad.f), (0, 3));
    assert_eq!(k::trace(bad.c, 0).f, e::WAIT);
    let win = k::attempt(r.b, 1);
    assert_eq!(k::attempt(r.b, 0).a, stop::FINISHED);
    assert_eq!(win.d > 0, harts > 1);
    let head = k::head().a;
    let chosen = k::trace(head, 0).result().unwrap();
    assert_eq!((chosen.f, chosen.b), (e::RECOVER, win.c));
    assert_eq!((k::trace(head, 1).a, k::trace(head, 1).b), (r.b, bad.c));
    for tid in 1..=2 {
        assert_eq!((k::task(tid).a, k::task(tid).c), (state::DONE, 42));
    }
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 2);
    let mut seen = 0;
    for serial in 1..=2 {
        let out = k::take().result().unwrap();
        assert_eq!((out.b, out.c, out.f), (100 + out.a, out.a, serial));
        seen |= k::mask(out.a);
    }
    assert_eq!(seen, 3);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::reset().a, baseline);
    assert_eq!(k::attempt(1, 0).code, err::NOENT);
    k::spawn(fail, 0, 1, 0, false).result().unwrap();
    let before = (k::head().a, fingerprint(), k::memory().a);
    let failed = k::guard(&[p::FIXED, p::PI, p::RR, p::EDF], 32, 0, 0, 0)
        .result()
        .unwrap();
    show(failed);
    assert_eq!(
        (failed.a, failed.b, failed.d),
        (g::EXHAUSTED, 0, stop::FAULT)
    );
    for i in 1..=failed.c {
        assert_eq!(k::attempt(i, 0).a, stop::FAULT);
        assert_eq!(k::trace(k::attempt(i, 1).c, 2).c, 2);
    }
    assert_eq!((k::head().a, fingerprint(), k::memory().a), before);
    assert_eq!(k::task(1).a, state::READY);
    assert_eq!(k::commit().result().unwrap().a, 0);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::reset().a, baseline);
    k::println!(
        "RESCUE PASS | deadlock=avoided winner={} hart={} permanent=restored receipts=2 harts={}",
        r.b,
        win.d,
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
