//! Negative controls. A real RPC determines success while the observed
//! shared word merely happens to change. No rule should survive.
#![no_std]
#![no_main]
use lk::{self as k, err, guard as g, policy as p, rule as r, stop};
fn info(which: usize) -> k::Reply {
    k::rule(which, 0, 0, 0, 0, 0).result().unwrap()
}
extern "C" fn rpc_reader(_: usize, id: usize) -> ! {
    k::lock(0).result().unwrap();
    let noise = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
    let real = k::call(3, 0, 0).result().unwrap().b;
    k::emit(noise, id).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(real)
}
extern "C" fn rpc_writer(_: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    unsafe { core::ptr::write_volatile(k::SHARED as *mut usize, 77) };
    k::call(3, 42, 0).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn service(_: usize, _: usize) -> ! {
    let mut real = 0;
    for _ in 0..2 {
        let req = k::recv().result().unwrap();
        if req.b != 0 {
            real = req.b;
        }
        k::reply(req.a, real, 0).result().unwrap();
    }
    k::exit(42)
}
fn counterexample(local: bool) {
    k::reset().result().unwrap();
    k::spawn(rpc_reader, 0, 9, 0, false).result().unwrap();
    k::spawn(rpc_writer, 0, 5, 0, false).result().unwrap();
    k::spawn(service, 0, 3, 0, false).result().unwrap();
    if local {
        k::save().result().unwrap();
    }
    let out = k::infer(p::FIXED, 5, 80, 0, k::ANY, 42).result().unwrap();
    let last = info(r::LAST);
    assert_eq!(
        (out.a, out.d, last.a),
        (g::RECOVERED, stop::MISMATCH, r::REFUTED)
    );
    assert!(last.e > out.b);
    let proof = info(r::EVIDENCE);
    assert_eq!((proof.a, proof.b), (0, 77));
    assert!(proof.f > proof.e);
    assert_eq!(k::attempt(last.e, 2).a, r::PROBE);
    // Even when it passes, a diagnostic is NEVER eligible for selection.
    assert_eq!(k::attempt(last.e, 0).a, stop::FINISHED);
    assert_eq!(k::trace(k::head().a, 0).b, k::attempt(out.b, 1).c);
    assert_eq!(info(r::STATS).a, 0);
    assert_eq!(k::commit().a, 1);
    assert_eq!(k::take().b, 77);
    assert_eq!(k::take().code, err::NOENT);
}
extern "C" fn read(mode: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    let a = k::SHARED as *const usize;
    let mut val = unsafe { core::ptr::read_volatile(a) };
    if mode == 2 {
        val += unsafe { core::ptr::read_volatile(a.add(1)) };
    }
    if mode == 3 {
        for _ in 0..r::ACCESSES {
            unsafe {
                core::ptr::read_volatile(a.add(2));
            }
        }
    }
    k::unlock(0).result().unwrap();
    k::exit(val)
}
extern "C" fn put(mode: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    let a = k::SHARED as *mut usize;
    unsafe {
        if mode == 1 {
            core::ptr::write_volatile(a as *mut u32, 42);
        } else if mode == 2 {
            core::ptr::write_volatile(a, 40);
            core::ptr::write_volatile(a.add(1), 2);
        } else {
            core::ptr::write_volatile(a, 42);
        }
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
fn setup(mode: usize) {
    k::reset().result().unwrap();
    k::spawn(read, mode, 10, 0, false).result().unwrap();
    k::spawn(put, mode, 3, 0, false).result().unwrap();
}
fn run(scope: usize) -> k::Reply {
    k::infer(p::FIXED, scope, 100, 0, k::ANY, 42)
        .result()
        .unwrap()
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_eq!(k::rule(r::LAST, 0, 0, 0, 0, 0).code, err::NOENT);
    counterexample(false);
    counterexample(true);
    for (mode, reason) in [(1, r::NONE), (2, r::AMBIGUOUS), (3, r::OVERFLOW)] {
        setup(mode);
        let out = run(1);
        let last = info(r::LAST);
        assert_eq!(
            (out.a, last.a, last.e, info(r::STATS).a),
            (g::RECOVERED, reason, 0, 0)
        );
    }
    setup(0);
    assert_eq!(run(1).a, g::RECOVERED);
    assert_eq!(info(r::LAST).a, r::LEARNED);
    setup(0);
    k::spawn(put, 0, 2, 0, false).result().unwrap();
    assert_eq!(run(1).a, g::RECOVERED);
    assert_eq!((info(r::LAST).a, info(r::LAST).c), (r::AMBIGUOUS, 0));
    setup(0);
    assert_eq!(run(2).a, g::RECOVERED);
    assert_eq!(info(r::STATS).a, 2);
    setup(0);
    let before = info(r::LAST);
    assert_eq!(k::infer(p::FIXED, 0, 100, 0, k::ANY, 42).code, err::ARG);
    assert_eq!(
        k::infer(p::FIXED, 1, r::MAX_STEPS + 1, 0, k::ANY, 42).code,
        err::RANGE
    );
    assert_eq!(k::rule(r::ROLE, 3, 0, 0, 0, 0).code, err::NOENT);
    assert_eq!(k::rule(r::PUT, 1, 2, 3, 0, 0).code, err::ARG);
    assert_eq!(info(r::LAST), before);
    // The wrong output goal has no successful branch and must not reuse
    // or overwrite either known rule.
    assert_eq!(k::infer(p::FIXED, 1, 100, 0, k::ANY, 11).a, g::EXHAUSTED);
    assert_eq!((info(r::LAST).c, info(r::STATS).a), (0, 2));
    assert_eq!(run(1).a, g::CLEAN);
    let entry = info(r::READ);
    for n in 1..=r::CAPACITY + 1 {
        k::rule(r::PUT, n, entry.b, entry.c, entry.d, entry.e)
            .result()
            .unwrap();
    }
    assert_eq!(
        (info(r::STATS).a, info(r::READ).a),
        (r::CAPACITY, r::CAPACITY + 1)
    );
    assert_eq!(k::rule(r::READ, r::CAPACITY - 1, 0, 0, 0, 0).a, 2);
    assert_eq!(info(r::CLEAR).a, r::CAPACITY);
    k::println!("REFUTE PASS | rpc=refuted diagnostic=discarded partial=ignored ambiguous=ignored overflow=ignored harts={}",harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
