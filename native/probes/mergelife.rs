//! Divergence evidence survives trace eviction, restores, adoption and re-merge.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn publish(arg: usize, id: usize) -> ! {
    put(arg, id as u8);
    k::emit(id, arg).result().unwrap();
    k::exit(id)
}
extern "C" fn age(_: usize, _: usize) -> ! {
    for _ in 0..1100 {
        k::yield_now();
    }
    k::exit(0)
}
extern "C" fn fail(_: usize, _: usize) -> ! {
    k::emit(999, 0).result().unwrap();
    unsafe { core::arch::asm!("unimp", options(nostack, noreturn)) }
}
fn jobs() {
    for n in [1, 2, 3, 4, 1] {
        k::spawn(publish, n, 1, 0, true).result().unwrap();
    }
    k::spawn(age, 0, 1, 0, true).result().unwrap();
    k::spawn(fail, 0, 1, 0, true).result().unwrap();
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    jobs();
    let initial = k::save().result().unwrap().a;
    let root = isolated(0, 1);
    let old = info(root, b::HEAD).a;
    let a = isolated(root, 2);
    let b = isolated(root, 3);
    let next = isolated(a, 4);
    let blocker = isolated(0, 5);
    ctl(root, b::DROP, 0);
    let long = isolated(0, 6);
    assert_eq!(k::trace(old, 0).code, err::STALE);
    assert_eq!(join(a, blocker, m::APPLY).e, m::WRITE_WRITE);
    assert_eq!(report(m::PAIR, 0, 1).c, k::SHARED + 1);
    if harts > 1 {
        k::race(p::FIXED, 0, 0, k::ANY, 64, 0).result().unwrap();
        assert_eq!(k::lane(1, 0).a, stop::BLOCKED);
        assert_eq!(join(b, blocker, m::APPLY).a, m::CONFLICT);
        assert_eq!(join(b, a, 0).a, m::READY);
        assert_eq!(k::lane(1, 0).a, stop::BLOCKED);
    }
    assert_eq!(join(b, a, m::APPLY).d, 3);
    assert_eq!(k::lane(1, 0).code, err::STALE);
    assert_eq!(join(blocker, 0, m::APPLY).e, m::WRITE_WRITE);
    let checkpoint = k::save().result().unwrap().a;
    assert_eq!(join(next, 0, 0).d, 1);
    let child = isolated(0, 4);
    assert_eq!(join(next, child, m::APPLY).e, m::TASK | m::WRITE_WRITE);

    // A full rewind restores the exact merge ancestry. Previously merged
    // work must now be included again, but only once.
    k::restore(initial, 0).result().unwrap();
    let preview = join(next, 0, 0);
    assert_eq!((preview.a, preview.c, preview.d), (m::READY, 11, 3));
    k::restore(checkpoint, 0).result().unwrap();
    let other = join(next, long, m::APPLY);
    assert_eq!((other.a, other.c, other.d), (m::APPLIED, 40, 1));
    assert_eq!(join(child, 0, m::APPLY).a, m::CONFLICT);
    post(&[1, 2, 3, 4]);
    assert_eq!(k::reset().a, base);
    jobs();
    let a = isolated(0, 1);
    let b = isolated(0, 2);
    let forked = isolated(a, 3);
    ctl(a, b::ADOPT, 0);
    let result = join(forked, b, m::APPLY);
    assert_eq!((result.a, result.c, result.d), (m::APPLIED, 6, 2));
    post(&[1, 2, 3]);
    assert_eq!(k::reset().a, base);

    // A local rollback is intentionally opaque. New work on either side
    // of it may still fork and merge inside its own lineage.
    jobs();
    let mark = k::save().result().unwrap().a;
    let old = isolated(0, 1);
    k::start(2).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    k::restore(mark, 2).result().unwrap();
    let updated = isolated(0, 4);
    assert_eq!(join(old, updated, m::APPLY).e & m::LINEAGE, m::LINEAGE);
    let fault = fork(0);
    start(fault, 7);
    assert_eq!(run(fault).a, stop::FAULT);
    let selection = join(0, 0, m::BEST | m::APPLY);
    assert_eq!((selection.a, selection.c, selection.d), (m::APPLIED, 8, 1));
    assert_eq!(selection.e & (m::LINEAGE | m::STATE), m::LINEAGE | m::STATE);
    assert_eq!(info(0, b::STATS).a, 2);
    post(&[4]);
    assert_eq!(k::reset().a, base);
    k::println!(
        "MERGE LIFE PASS | aged=1100 marks=restored incremental=1 fault=isolated harts={}",
        harts
    );
    k::exit(0)
}
