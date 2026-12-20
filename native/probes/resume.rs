//! Adopt a live task and keep running at the instruction after its marker.
#![no_std]
#![no_main]
use lk::{self as k, err, event, guard as g, policy as p, state, stop};

extern "C" fn service(_: usize, id: usize) -> ! {
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(k::SHARED as *const usize) };
    if value != 42 {
        k::emit(666, id).result().unwrap();
        unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
    }
    k::unlock(0).result().unwrap();
    k::emit(value, id).result().unwrap();
    k::yield_now();
    k::emit(value + 1, id).result().unwrap();
    k::exit(value + 2)
}
extern "C" fn initialise(_: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    unsafe {
        core::ptr::write_volatile(k::SHARED as *mut usize, 42);
    }
    k::unlock(0).result().unwrap();
    k::exit(0)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    k::spawn(service, 0, 9, 0, false).result().unwrap();
    k::spawn(initialise, 0, 1, 0, false).result().unwrap();
    let watch = g::UNTIL_EMIT | 1;
    let r = k::guard(&[p::FIXED], 64, 0, watch, 42).result().unwrap();
    assert_eq!((r.a, r.d), (g::RECOVERED, stop::FAULT));
    assert_eq!(k::attempt(r.b, 0).a, stop::REACHED);
    let win = k::attempt(r.b, 1).result().unwrap();
    assert_eq!(win.d > 0, harts > 1);
    assert_eq!(k::trace(win.c, 0).f, event::EMIT);
    let marker = k::head().a;
    assert_eq!(k::trace(marker, 0).b, win.c);
    assert_eq!((k::task(1).a, k::links(1).e), (state::READY, 1));
    assert_eq!(k::take().code, err::NOENT);
    // This exact frame must resume, without repeating initialisation or EMIT.
    let next = k::advance(1, 32).result().unwrap();
    assert_eq!(next.c, event::YIELD);
    assert_eq!(k::trace(k::head().a + 1 - next.e, 0).b, marker);
    let second = k::head().a;
    let fault = k::trace(k::attempt(1, 1).c, 2).result().unwrap();
    let emitted = k::trace(win.c, 2).result().unwrap();
    let resumed = k::trace(second, 2).result().unwrap();
    assert_eq!((fault.c, emitted.c, resumed.c), (2, 8, 8));
    assert_eq!(k::trace(second + 1 - next.e, 2).a, emitted.b + 4);
    k::println!(
        "HANDOVER fault_pc={:#x} emit_pc={:#x} hart={} yield_pc={:#x}",
        fault.b,
        emitted.b,
        win.d,
        resumed.b
    );
    // An old outbox entry must never satisfy the next invocation.
    let miss = k::guard(&[p::FIXED, p::RR], 32, 0, watch, 42)
        .result()
        .unwrap();
    assert_eq!((miss.a, miss.d), (g::EXHAUSTED, stop::MISMATCH));
    assert_eq!((k::head().a, k::links(1).e), (second, 1));
    let again = k::guard(&[p::FIXED], 32, 0, watch, 43).result().unwrap();
    assert_eq!((again.a, again.d), (g::CLEAN, stop::REACHED));
    assert_eq!(k::task(1).a, state::READY);
    assert_eq!(k::commit().result().unwrap().a, 2);
    for serial in 1..=2 {
        let receipt = k::take().result().unwrap();
        assert_eq!((receipt.a, receipt.b, receipt.f), (1, 41 + serial, serial));
    }
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    assert_eq!(k::task(1).c, 44);
    assert_eq!(k::reset().a, base);
    k::println!("RESUME PASS | fault=2 marker=42 next=YIELD markers=42,43 exit=44 winner={} hart={} harts={}",r.b,win.d,harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
