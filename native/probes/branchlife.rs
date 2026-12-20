//! Long-lived references outlast their parent, trace entries and slot reuse.
#![no_std]
#![no_main]
use lk::{self as k, branch as b, err, event, policy as p, stop};

extern "C" fn job(_: usize, _: usize) -> ! {
    k::emit(17, 0).result().unwrap();
    for _ in 0..180 {
        k::yield_now();
    }
    k::emit(42, 1).result().unwrap();
    k::exit(42)
}
fn fork(parent: usize) -> usize {
    k::branch_create(parent, 1000, 2_000_000, 16, 1, 0)
        .result()
        .unwrap()
        .a
}
fn ctl(id: usize, action: usize) -> k::Reply {
    k::branch_ctl(id, action, 0, 0, 0, 0).result().unwrap()
}
fn query(id: usize, part: usize) -> k::Reply {
    k::branch_info(id, part, 0, 0).result().unwrap()
}
fn run(id: usize, n: usize) -> k::Reply {
    k::branch_run(id, p::RR, event::NONE, 0, k::ANY, n)
        .result()
        .unwrap()
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    k::spawn(job, 0, 1, 0, false).result().unwrap();
    k::run(p::FIXED, event::EMIT, 1, k::ANY, 100, 0)
        .result()
        .unwrap();
    assert_eq!(k::commit().result().unwrap().a, 1);
    let parent = fork(0);
    let origin = query(parent, b::HEAD).a;
    let mut ids = [0; 7];
    for id in &mut ids {
        *id = fork(parent);
    }
    assert_eq!(ctl(parent, b::DROP).a, 7);
    assert_eq!(k::branch_info(0, b::OWNER, origin, 0).a, parent);
    let parked = fork(ids[0]);
    ctl(parked, b::PAUSE);
    for _ in 0..11 {
        for &id in &ids {
            assert_eq!(run(id, 15).a, stop::STEPS);
        }
    }
    assert_eq!(k::branch_info(0, b::OWNER, origin, 0).code, err::STALE);
    assert_eq!(query(parked, b::USAGE).a, 0);
    assert_eq!(query(parked, b::COMPARE).a, 1);
    for &id in &ids {
        let s = query(id, b::STATUS);
        assert_eq!((s.b, s.c), (parent, b::READY));
        let u = query(id, b::USAGE);
        assert_eq!((u.a, u.e), (165, 11));
        assert_eq!(run(id, 500).a, stop::FINISHED);
        assert_eq!(query(id, b::USAGE).d, 1);
    }
    let chosen = ids[3];
    let adoption = ctl(chosen, b::ADOPT);
    assert_eq!(adoption.e, 7);
    assert_eq!(k::commit().code, err::BUSY);
    assert_eq!(query(0, b::STATS).a, 7);
    let first = k::take().result().unwrap();
    assert_eq!(first.b, 17);
    assert_eq!(k::commit().result().unwrap().a, 1);
    let last = k::take().result().unwrap();
    assert_eq!((last.b, last.d, last.f), (42, first.d + 1, first.f + 1));
    assert_eq!(query(0, b::STATS).a, 0);
    assert_eq!(k::reset().a, base);
    k::spawn(job, 0, 1, 0, false).result().unwrap();
    let held = k::memory().a;
    let mut old = parked;
    for _ in 0..128 {
        let id = fork(0);
        assert!(id > old);
        assert_eq!(k::branch_ctl(old, b::DROP, 0, 0, 0, 0).code, err::STALE);
        assert_eq!(run(id, 3).a, stop::STEPS);
        assert_eq!(ctl(id, b::DROP).a, 0);
        assert_eq!(k::memory().a, held);
        old = id;
    }
    assert_eq!(k::branch_info(old + 1, b::STATUS, 0, 0).code, err::NOENT);
    assert_eq!(k::reset().a, base);
    k::println!(
        "BRANCH LIFE PASS | siblings=7 expired_trace=1 busy_retry=ok reused=128 base={}",
        base
    );
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
