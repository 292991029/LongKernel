//! Disjoint private BSS pages. Only the touched frame must detach.
#![no_std]
#![no_main]
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use lk::{self as k, err, policy as p, stop};

#[repr(align(4096))]
struct Two([usize; 1024]);
static mut DATA: Two = Two([0; 1024]);
fn ptr(i: usize) -> *mut usize {
    unsafe { addr_of_mut!(DATA.0).cast::<usize>().add(i) }
}
extern "C" fn writer(val: usize, _: usize) -> ! {
    unsafe {
        write_volatile(ptr(0), val);
        write_volatile(ptr(512), 999);
        k::yield_now();
        let n = read_volatile(ptr(0));
        write_volatile(ptr(0), n + 1);
        k::emit(n + 1, 10);
        k::yield_now();
        write_volatile(ptr(512), read_volatile(ptr(0)) + read_volatile(ptr(512)));
        k::exit(read_volatile(ptr(512)));
    }
}
extern "C" fn bad(_: usize, _: usize) -> ! {
    unsafe { core::arch::asm!("sd zero,0({})",in(reg)0x401fa000usize,options(nostack,noreturn)) }
}
fn page(i: usize) -> k::Reply {
    k::page(1, ptr(i) as usize).result().unwrap()
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut seen = 0;
    for n in 1..=12 {
        assert_eq!(k::spawn(writer, n, 1, 0, false).result().unwrap().a, 1);
        assert_eq!(k::step(p::RR).c, k::event::YIELD);
        let orig = page(0);
        let clean = page(512);
        let before = k::memory();
        let a = k::save().result().unwrap().a;
        assert_eq!(k::memory().a, before.a);
        assert_eq!((page(0).b, page(512).b), (2, 2));
        assert_eq!(k::step(p::RR).c, k::event::EMIT);
        let changed = page(0);
        assert_ne!(changed.a, orig.a);
        assert_eq!(page(512).a, clean.a);
        assert_eq!(page(512).b, 2);
        let copied = k::memory().c - before.c;
        assert_eq!(copied, 1);
        seen += copied;
        let b = k::save().result().unwrap().a;
        k::restore(a, 0).result().unwrap();
        assert_eq!(page(0).a, orig.a);
        k::finish(p::FIXED).result().unwrap();
        assert_eq!(k::task(1).c, n + 1000);
        k::restore(b, 0).result().unwrap();
        assert_eq!(page(0).a, changed.a);
        assert_eq!(page(0).b, 2);
        k::finish(p::FIXED).result().unwrap();
        assert_eq!(k::task(1).c, n + 1000);
        assert_eq!(k::commit().result().unwrap().a, 1);
        assert_eq!(k::restore(a, 0).code, err::STALE);
        assert_eq!(k::commit().code, err::BUSY);
        assert_eq!(k::take().b, n + 1);
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(k::reset().a, base);
    }
    k::spawn(bad, 0, 1, 0, false).result().unwrap();
    k::save().result().unwrap();
    let crash = k::finish(p::RR).result().unwrap();
    assert_eq!((crash.a, crash.d), (stop::FAULT, 15));
    assert_eq!(k::trace(k::head().a, 2).d, 0x401fa000);
    k::reset();
    k::println!("PAGES PASS | rounds=12 copied_first_writes={} cow_faults={} baseline={} final={} guard_fault={}",seen,k::memory().d,base,k::memory().a,crash.d);
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
