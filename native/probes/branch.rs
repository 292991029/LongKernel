//! A stopped branch, two independent descendants, opposite task orders.
//! No mark is required to keep a branch alive. Forked tasks run through
//! the kernel dispatcher, including locks, COW faults and user ecall traps.
#![no_std]
#![no_main]
use lk::{self as k, branch as b, err, event, policy as p, state, stop};
fn info(id: usize, part: usize, index: usize) -> k::Reply {
    k::branch_info(id, part, index, 0).result().unwrap()
}
fn ctl(id: usize, op: usize) -> k::Reply {
    k::branch_ctl(id, op, 0, 0, 0, 0).result().unwrap()
}
fn create(parent: usize, flags: usize) -> usize {
    let r = k::branch_create(parent, 120, 500_000, 64, 8, flags)
        .result()
        .unwrap();
    assert_eq!(r.b, parent);
    r.a
}
fn run(id: usize, policy: usize, task: usize) -> k::Reply {
    k::branch_run(id, policy, event::NONE, task, k::ANY, 60)
        .result()
        .unwrap()
}
fn status(id: usize) -> usize {
    info(id, b::STATUS, 0).c
}
fn same(id: usize, other: usize) -> bool {
    info(id, b::COMPARE, other).a != 0
}
fn owner(id: usize) -> usize {
    info(0, b::OWNER, info(id, b::HEAD, 0).a).a
}
fn gone(id: usize) {
    assert_eq!(k::branch_info(id, b::STATUS, 0, 0).code, err::STALE);
}

extern "C" fn task(value: usize, id: usize) -> ! {
    k::lock(0).result().unwrap();
    let cell = k::SHARED as *mut usize;
    let prior = unsafe { core::ptr::read_volatile(cell) };
    unsafe {
        core::ptr::write_volatile(cell, prior + value);
    }
    k::emit(prior + value, id).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(prior + value)
}
extern "C" fn crashed(_: usize, _: usize) -> ! {
    k::emit(666, 0).result().unwrap();
    unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::BRANCH, 0);
    let base = k::memory().a;
    assert_eq!(k::branch_create(0, 1, 1, 1, 1, 0).code, err::STATE);
    k::spawn(task, 10, 9, 0, false).result().unwrap();
    k::spawn(task, 32, 1, 0, false).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let entry = k::head();
    let old = k::digest(1);
    let parent = create(0, b::SUSPEND);
    assert_eq!(status(parent), b::PAUSED);
    assert_eq!(
        k::branch_run(parent, p::FIXED, 0, 0, k::ANY, 8).code,
        err::STATE
    );
    let left = create(parent, 0);
    let right = create(parent, 0);
    assert_eq!(info(0, b::STATS, 0).a, 3);
    assert_eq!(info(0, b::LIST, 1).a, left);
    assert!(same(left, right) && same(left, 0));
    assert_eq!(owner(right), right);
    ctl(parent, b::DROP);
    gone(parent);
    let sentinel = create(0, 0);
    assert!(sentinel > right);
    assert_eq!(info(right, b::STATUS, 0).b, parent);
    assert_eq!(run(left, p::ONCE, 1).c, event::LOCK);
    assert_eq!(ctl(left, b::PAUSE).c, b::PAUSED);
    assert_eq!(run(right, p::ONCE, 2).c, event::LOCK);
    assert!(!same(left, right));
    let frozen = info(left, b::USAGE, 0);
    let saved = info(left, b::HEAD, 0);
    assert_eq!(run(right, p::FIXED, 0).a, stop::FINISHED);
    assert_eq!(status(right), b::FINISHED);
    assert_eq!(info(right, b::TASK, 2).c, 32);
    assert_eq!(info(right, b::TASK, 1).c, 42);
    assert_eq!(info(right, b::USAGE, 0).f, 2);
    assert_eq!(info(left, b::USAGE, 0).b, frozen.b);
    assert_eq!(info(left, b::HEAD, 0).a, saved.a);
    assert_eq!(ctl(left, b::RESUME).c, b::READY);
    assert_eq!(run(left, p::FIXED, 0).a, stop::FINISHED);
    assert_eq!(info(left, b::TASK, 1).c, 10);
    assert_eq!(info(left, b::TASK, 2).c, 42);
    assert_ne!(info(left, b::DIGEST, 0).a, info(right, b::DIGEST, 0).a);
    assert_eq!((owner(left), owner(right)), (left, right));
    assert!(same(sentinel, 0));
    assert_eq!(k::head().a, entry.a);
    assert_eq!((k::digest(1).a, k::digest(1).b), (old.a, old.b));
    assert_eq!(k::affected(mark, 1).result().unwrap().a, 1);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::task(1).a, state::READY);
    // Normal main-line execution can advance independently too.
    k::advance(1, 30).result().unwrap();
    assert!(!same(sentinel, 0));
    let live = k::head().a;
    let chosen = ctl(right, b::ADOPT);
    assert_eq!((chosen.d, chosen.e), (live, 2));
    assert_eq!(k::trace(chosen.b, 0).f, event::BRANCH_ADOPT);
    assert_eq!(info(0, b::OWNER, chosen.b).a, right);
    gone(right);
    assert_eq!(k::affected(mark, 1).code, err::STALE);
    assert_eq!(k::affected(mark, 0).result().unwrap().a, 3);
    assert_eq!(k::task(1).c, 42);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 2);
    gone(left);
    gone(sentinel);
    for (id, v) in [(2, 32), (1, 42)] {
        let msg = k::take().result().unwrap();
        assert_eq!((msg.a, msg.b, msg.c), (id, v, id));
    }
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::reset().a, base);
    k::spawn(crashed, 0, 1, 0, true).result().unwrap();
    let failed = create(0, 0);
    assert_eq!(status(failed), b::WAITING);
    k::branch_ctl(failed, b::START, 1, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!(run(failed, p::FIXED, 0).a, stop::FAULT);
    assert_eq!(status(failed), b::FAULT);
    assert_eq!(k::branch_ctl(failed, b::ADOPT, 0, 0, 0, 0).code, err::STATE);
    assert_eq!(k::task(1).a, state::PARKED);
    assert_eq!(k::reset().a, base);
    gone(failed);
    k::println!("BRANCH PASS | parent={} left={} right={} chosen={} receipts=32,42 isolated=1 base={} harts={}",parent,left,right,chosen.a,base,harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
