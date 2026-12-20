//! Same packets, different order. A real store page fault in a worker
//! must not force us to repeat an unrelated worker's completed operation.
#![no_std]
#![no_main]
use lk::{self as k, err, event as e, policy as p, state as s, stop};

extern "C" fn client(initialise: usize, id: usize) -> ! {
    let r = k::call(2, initialise, id).result().unwrap();
    if initialise == 0 {
        k::emit(r.b, id).result().unwrap();
    }
    k::exit(r.b)
}

extern "C" fn server(_: usize, _: usize) -> ! {
    let mut ready = false;
    for _ in 0..2 {
        let r = k::recv().result().unwrap();
        if r.b == 1 {
            ready = true
        }
        if !ready {
            // This address is in the deliberately unmapped guard page.
            unsafe {
                core::arch::asm!("sd zero, 0({})",in(reg)0x401fa000usize,options(nostack,noreturn))
            }
        }
        k::reply(r.a, 42, r.c).result().unwrap();
    }
    k::exit(42)
}

extern "C" fn independent(_: usize, id: usize) -> ! {
    k::emit(900, id).result().unwrap();
    k::exit(900)
}

fn step(tid: usize, expected: usize) {
    let r = k::pick(tid, 0).result().unwrap();
    assert_eq!((r.b, r.c), (tid, expected))
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    k::spawn(client, 0, 9, 0, false).result().unwrap();
    k::spawn(server, 0, 1, 0, false).result().unwrap();
    k::spawn(client, 1, 8, 0, false).result().unwrap();
    k::spawn(independent, 0, 3, 0, false).result().unwrap();
    let m = k::save().result().unwrap();
    step(4, e::EMIT);
    step(4, e::EXIT);
    let untouched = k::task(4);
    step(2, e::RECV);
    step(1, e::CALL);
    step(3, e::CALL);
    let fault = k::pick(2, 0).result().unwrap();
    assert_eq!(
        (fault.a, fault.b, fault.c, fault.d),
        (stop::FAULT, 2, e::FAULT, 15)
    );
    let seq = k::head().a;
    let trap = k::trace(seq, 2);
    assert_eq!((trap.c, trap.d), (15, 0x401fa000));
    assert_eq!(k::task(2).a, s::FAULT);
    assert_eq!(k::reg(1, 10).a as isize, err::PEER);
    assert_eq!(k::reg(3, 10).a as isize, err::PEER);
    assert_eq!(k::affected(m.a, k::mask(2)).a, 7);
    let rollback = k::restore(m.a, k::mask(2)).result().unwrap();
    assert_eq!(rollback.a, 7);
    assert_eq!(k::trace(rollback.b, 0).b, seq);
    assert_eq!(k::task(4), untouched);
    step(2, e::RECV);
    step(3, e::CALL);
    step(1, e::CALL);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    for id in 1..=3 {
        assert_eq!((k::task(id).a, k::task(id).c), (s::DONE, 42))
    }
    assert_eq!(k::task(4), untouched);
    assert_eq!(k::commit().a, 2);
    let d = k::take().result().unwrap();
    let a = k::take().result().unwrap();
    assert_eq!((d.a, d.b, a.a, a.b), (4, 900, 1, 42));
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::reset().a, base);
    k::println!("RECOVER PASS | cause={} fault_pc={:#x} address={:#x} rollback_mask={} kept=4 published=900,42",trap.c,trap.b,trap.d,rollback.a);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
