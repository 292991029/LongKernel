//! State-dependent, stale and imported schedule hints through the public ABI.
#![no_std]
#![no_main]
use lk::{self as k, err, event, guard as g, hint as h, policy as p, stop};

const DOMAIN: usize = 0x101;
const SIM: usize = h::SIMILAR | DOMAIN;
extern "C" fn read(_: usize, id: usize) -> ! {
    k::lock(0).result().unwrap();
    let val = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
    k::emit(val, id).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(val)
}
extern "C" fn write(value: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    unsafe {
        core::ptr::write_volatile(k::SHARED as *mut usize, value);
    }
    k::unlock(0).result().unwrap();
    k::exit(value)
}
fn setup(value: usize) {
    k::reset().result().unwrap();
    k::spawn(read, 0, 9, 0, false).result().unwrap();
    k::spawn(write, value, 1, 0, false).result().unwrap();
}
fn query(scope: usize, expected: usize) -> k::Reply {
    k::adapt(p::FIXED, scope, 64, 0, g::UNTIL_EMIT | 1, expected)
        .result()
        .unwrap()
}
fn info(which: usize) -> k::Reply {
    k::hint(which, 0, 0, 0).result().unwrap()
}
fn seed(key: k::Reply, plan: usize) {
    k::hint(h::PUT, key.a, key.b, plan).result().unwrap();
}
fn check_reuse() {
    setup(42);
    let initial = k::save().result().unwrap().a;
    let first = query(DOMAIN, 42);
    assert_eq!((first.a, first.d), (g::RECOVERED, stop::MISMATCH));
    let original = info(h::LAST);
    let good = k::attempt(first.b, 1).a;
    assert_eq!(
        (original.c, original.d, original.e, original.f),
        (p::FIXED, 0, good, stop::MISMATCH)
    );
    assert_eq!(
        info(h::READ),
        k::Reply::data(original.a, original.b, good, 0, 0, 0)
    );
    // Advice survives restore, is independent of speculative state, and
    // never changes the non-adaptive GUARD call.
    k::restore(initial, 0).result().unwrap();
    let plain = k::guard(&[p::FIXED], 64, 0, g::UNTIL_EMIT | 1, 42)
        .result()
        .unwrap();
    assert_eq!((plain.a, plain.d), (g::RECOVERED, stop::MISMATCH));
    assert_eq!(info(h::STATS).c, 1);
    k::restore(initial, 0).result().unwrap();
    let ok = query(DOMAIN, 42);
    assert_eq!((ok.a, ok.c, ok.d), (g::CLEAN, 1, stop::REACHED));
    assert_eq!(k::attempt(1, 1).a, good);
    assert_eq!(k::head().f, 1);
    assert_eq!(k::take().code, err::NOENT);
    // With exact matching, the target value and caller namespace matter.
    k::restore(initial, 0).result().unwrap();
    assert_eq!(query(DOMAIN, 0).a, g::CLEAN);
    assert_eq!(info(h::LAST).d, 0);
    setup(42);
    assert_eq!(query(DOMAIN + 1, 42).a, g::RECOVERED);
    assert_eq!(info(h::LAST).d, 0);
    assert_eq!(info(h::STATS).a, 2);

    // Supply a plausible but bad ordering. Both the hint and original
    // will fail. The normal fallback must still be able to learn a fix.
    setup(42);
    let bad = k::guard_plan(p::FIXED, &[1]);
    seed(original, bad);
    let r = query(DOMAIN, 42);
    assert_eq!((r.a, r.d), (g::RECOVERED, stop::MISMATCH));
    assert!(r.b > 2);
    assert_eq!((k::attempt(1, 1).a, k::attempt(2, 1).a), (bad, p::FIXED));
    let corrected = info(h::LAST);
    assert_eq!(
        (corrected.d, corrected.e, corrected.f),
        (bad, good, stop::MISMATCH)
    );
    assert_eq!(info(h::READ).c, good);
    assert_eq!(k::links(1).e, 1);
    assert_eq!(k::commit().a, 1);
    assert_eq!(k::take().b, 42);
    assert_eq!(k::take().code, err::NOENT);
}

fn stale() {
    info(h::CLEAR);
    setup(42);
    assert_eq!(query(SIM, 42).a, g::RECOVERED);
    let learned = info(h::READ);
    setup(7);
    assert_eq!(query(SIM, 7).a, g::RECOVERED);
    assert_eq!(info(h::LAST).d, 0); // changed producer argument
    setup(42);
    let root = k::head().a;
    let r = query(SIM, 0); // the former remedy produces 42, now we need 0
    assert_eq!((r.a, r.b, r.c, r.d), (g::RECOVERED, 2, 2, stop::MISMATCH));
    assert_eq!((info(h::LAST).d, info(h::LAST).e), (learned.c, 0));
    assert_eq!(
        (k::attempt(1, 1).a, k::attempt(2, 1).a),
        (learned.c, p::FIXED)
    );
    for i in 1..=2 {
        assert_eq!(k::trace(k::attempt(i, 1).b, 0).b, root);
    }
    assert_eq!(k::trace(k::head().a, 0).f, event::RECOVER);
    assert_eq!(k::hint(h::FORGET, learned.a, learned.b, 0).code, err::NOENT);
    assert_eq!(info(h::STATS).e, 1);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().a, 1);
    let msg = k::take().result().unwrap();
    assert_eq!((msg.b, msg.e), (0, 0));
    setup(42);
    assert_eq!(query(SIM, 0).a, g::CLEAN);
    assert_eq!(info(h::LAST).d, 0);
    // Even an imported schedule is validated against the actual group.
    setup(42);
    seed(learned, k::guard_plan(p::FIXED, &[8]));
    assert_eq!(query(SIM, 0).a, g::CLEAN);
    assert_eq!(info(h::LAST).d, 0);
}

extern "C" fn spin(_: usize, id: usize) -> ! {
    if id == 2 {
        k::emit(42, 2).result().unwrap();
    }
    loop {
        k::yield_now();
    }
}
fn bounds() {
    info(h::CLEAR);
    assert_eq!(k::hint(h::LAST, 0, 0, 0).code, err::NOENT);
    for plan in [0, 5, 0x901, 0x10101] {
        assert_eq!(k::hint(h::PUT, 1, 1, plan).code, err::ARG);
    }
    for i in 0..h::CAPACITY {
        assert_eq!(k::hint(h::PUT, i, 123, p::PI).a, i + 1);
    }
    k::hint(h::PUT, 0, 123, p::RR).result().unwrap();
    k::hint(h::PUT, 999, 123, p::PI).result().unwrap();
    assert_eq!(info(h::READ).a, 999);
    assert_eq!(k::hint(h::READ, 1, 0, 0).a, 0);
    assert_eq!(k::hint(h::READ, h::CAPACITY, 0, 0).code, err::NOENT);
    assert_eq!(k::hint(h::FORGET, 1, 123, 0).code, err::NOENT);
    assert_eq!(k::hint(h::FORGET, 0, 123, 0).a, h::CAPACITY - 1);
    assert_eq!(info(h::CLEAR).a, h::CAPACITY - 1);

    k::reset().result().unwrap();
    k::spawn(spin, 0, 9, 0, false).result().unwrap();
    k::spawn(spin, 0, 1, 0, false).result().unwrap();
    let key = k::digest(1).result().unwrap();
    let root = k::head().a;
    for scope in [0, h::SIMILAR] {
        assert_eq!(k::adapt(1, scope, 1, 0, 0, 0).code, err::ARG);
    }
    assert_eq!(k::adapt(1, 1, h::MAX_STEPS + 1, 0, 0, 0).code, err::RANGE);
    assert_eq!(k::adapt(0x301, 1, 1, 0, 0, 0).code, err::ARG);
    assert_eq!(info(h::STATS).c, 0);
    let r = k::adapt(p::FIXED, DOMAIN, h::MAX_STEPS, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!((r.a, r.c, r.d), (g::EXHAUSTED, 4, stop::STEPS));
    assert_eq!(info(h::STATS).a, 0);
    seed(info(h::LAST), p::PI);
    let r = k::adapt(p::FIXED, DOMAIN, h::MAX_STEPS, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!((r.a, r.c, r.e), (g::EXHAUSTED, 5, 1020));
    for i in 1..=5 {
        assert_eq!(k::attempt(i, 0).a, stop::STEPS);
        assert_eq!(k::trace(k::attempt(i, 1).b, 0).result().unwrap().b, root);
    }
    let after = k::digest(1);
    assert_eq!((after.a, after.b, k::head().a), (key.a, key.b, root));
    assert_eq!(info(h::STATS), k::Reply::data(0, h::CAPACITY, 2, 0, 1, 0));
    // Finding a faster order after mere step exhaustion is not a bug fix.
    let r = k::adapt(p::FIXED, DOMAIN, 2, 0, g::UNTIL_EMIT | 2, 42)
        .result()
        .unwrap();
    assert_eq!((r.a, r.d), (g::RECOVERED, stop::STEPS));
    assert_eq!(info(h::STATS).a, 0);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    assert_ne!(k::info(1).c & k::feature::ADAPT, 0);
    check_reuse();
    stale();
    bounds();
    assert_eq!(k::reset().a, base);
    k::println!("LESSONS PASS | scope=ok false_prediction=rolled_back replaced=ok max_dispatches=1020 harts={}",harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
