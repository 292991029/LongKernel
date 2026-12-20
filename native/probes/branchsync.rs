//! Precise resource stops, IPC continuation and branch-private deadlocks.
#![no_std]
#![no_main]
use lk::{self as k, branch as b, err, event, policy as p, state, stop};

extern "C" fn same_word(_: usize, _: usize) -> ! {
    let addr = k::SHARED as *const usize;
    let first = unsafe { core::ptr::read_volatile(addr) };
    k::yield_now();
    let second = unsafe { core::ptr::read_volatile(addr) };
    k::exit(first + second)
}
extern "C" fn cross(_: usize, _: usize) -> ! {
    k::yield_now();
    let addr = k::SHARED + 4093;
    let v: usize;
    unsafe {
        core::arch::asm!("sd {src}, 0({ptr})","ld {out}, 0({ptr})",
            ptr=in(reg)addr,src=in(reg)0x0001_0203_0405_0607usize,out=out(reg)v,options(nostack));
    }
    k::exit(v)
}
extern "C" fn request(_: usize, _: usize) -> ! {
    let answer = k::call(2, 40, 12).result().unwrap();
    k::exit(answer.b)
}
extern "C" fn service(_: usize, _: usize) -> ! {
    let msg = k::recv().result().unwrap();
    k::reply(msg.a, msg.b + 2, msg.c).result().unwrap();
    k::exit(42)
}
extern "C" fn invert(first: usize, _: usize) -> ! {
    k::lock(first).result().unwrap();
    k::lock(first ^ 1).result().unwrap();
    k::exit(42)
}
fn fork(parent: usize, pages: usize) -> usize {
    k::branch_create(parent, 100, 1_000_000, pages, 0, 0)
        .result()
        .unwrap()
        .a
}
fn run(id: usize, policy: usize, tid: usize) -> k::Reply {
    k::branch_run(id, policy, 0, tid, k::ANY, 50)
        .result()
        .unwrap()
}
fn info(id: usize, kind: usize, i: usize) -> k::Reply {
    k::branch_info(id, kind, i, 0).result().unwrap()
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    k::spawn(same_word, 0, 2, 0, false).result().unwrap();
    assert_eq!(k::advance(1, 40).c, event::YIELD);
    let zero = fork(0, 0);
    assert_eq!(run(zero, p::FIXED, 0).a, stop::FINISHED);
    assert_eq!(info(zero, b::USAGE, 0).c, 0);
    assert_eq!(k::reset().a, base);

    k::spawn(cross, 0, 1, 0, false).result().unwrap();
    assert_eq!(k::advance(1, 40).c, event::YIELD);
    let wide = fork(0, 2);
    let before = k::memory().a;
    assert_eq!(run(wide, p::FIXED, 0).a, stop::QUOTA);
    assert_eq!(
        (info(wide, b::LIMITS, 0).e, info(wide, b::USAGE, 0).c),
        (3, 0)
    );
    assert_eq!(k::memory().a, before);
    k::branch_ctl(wide, b::SET_LIMITS, 100, 1_000_000, 3, 0)
        .result()
        .unwrap();
    assert_eq!(run(wide, p::FIXED, 0).a, stop::FINISHED);
    assert_eq!(info(wide, b::USAGE, 0).c, 3);
    assert_eq!(info(wide, b::TASK, 1).c, 0x0001_0203_0405_0607);
    assert_eq!(k::reset().a, base);

    k::spawn(request, 0, 8, 0, false).result().unwrap();
    k::spawn(service, 0, 1, 0, false).result().unwrap();
    let waiting = fork(0, 12);
    assert_eq!(run(waiting, p::ONCE, 1).c, event::CALL);
    assert_eq!(info(waiting, b::TASK, 1).a, state::SEND);
    let copy = fork(waiting, 12);
    assert_eq!(run(copy, p::FOLLOW, 1).a, stop::READY);
    assert_eq!(info(waiting, b::TASK, 1).a, state::SEND);
    assert_eq!(info(copy, b::TASK, 1).a, state::READY);
    assert_eq!(k::task(1).a, state::READY);
    assert_eq!(run(copy, p::FIXED, 0).a, stop::FINISHED);
    assert_eq!(info(copy, b::TASK, 1).c, 42);
    if harts > 1 {
        k::race(p::FIXED, event::NONE, 0, k::ANY, 60, 0)
            .result()
            .unwrap();
        assert_eq!(k::lane(1, 0).a, stop::FINISHED);
    }
    assert_eq!(run(waiting, p::PI, 0).a, stop::FINISHED);
    assert_eq!(info(waiting, b::COMPARE, copy).a, 1);
    if harts > 1 {
        assert_eq!(k::lane(1, 0).a, stop::FINISHED);
    }
    k::branch_ctl(copy, b::ADOPT, 0, 0, 0, 0).result().unwrap();
    assert_eq!(k::lane(1, 0).code, err::STALE);
    assert_eq!(k::reset().a, base);

    for i in 0..2 {
        k::spawn(invert, i, 1, 0, false).result().unwrap();
    }
    let bad = fork(0, 10);
    for i in 1..=2 {
        assert_eq!(run(bad, p::ONCE, i).c, event::LOCK);
    }
    assert_eq!(run(bad, p::FIXED, 0).a, stop::DEADLOCK);
    assert_eq!(info(bad, b::STATUS, 0).c, b::DEADLOCK);
    assert_eq!(k::branch_ctl(bad, b::ADOPT, 0, 0, 0, 0).code, err::STATE);
    assert_eq!(k::ready().a, 3);
    assert_eq!(k::reset().a, base);
    k::println!(
        "BRANCH SYNC PASS | repeat=0 cross=3 ipc=42 deadlock=isolated harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
