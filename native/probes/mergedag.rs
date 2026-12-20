//! Re-project a prior join through forks, full restore and slot reuse.
#![no_std]
#![no_main]
#[path = "common/projection.rs"]
mod projection;
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn access(mode: usize, id: usize) -> ! {
    let mut buf = [42u8; 512];
    let v = if mode == 2 {
        if id == 1 {
            k::blk_write(4, buf.as_ptr() as usize).result().unwrap();
            k::blk_flush().result().unwrap();
            42
        } else {
            k::blk_read(4, buf.as_mut_ptr() as usize).result().unwrap();
            buf[0] as usize
        }
    } else if id == 1 {
        put(9, 42);
        42
    } else {
        get(9) as usize
    };
    if mode == 1 {
        k::emit(v, id).result().unwrap();
    }
    k::exit(v)
}
fn projected(mode: usize) {
    for _ in 0..2 {
        k::spawn(access, mode, 1, 0, true).result().unwrap();
    }
    let mark = k::save().result().unwrap().a;
    let writer = isolated(0, 1);
    let original = fork(writer);
    let reader = isolated(0, 2);
    let first = join(writer, reader, m::APPLY | m::SERIAL);
    assert_eq!(first.a, m::APPLIED);
    assert_eq!(report(m::ORDER, 0, 0).a, reader);
    let both = fork(0);
    k::restore(mark, 0).result().unwrap();
    let copy = fork(original);
    ctl(original, b::DROP, 0);
    let retry = fork(copy);
    let alt = fork(both);
    assert_eq!(join(copy, 0, m::APPLY).a, m::APPLIED);
    let before = main_image();
    let denied = join(both, 0, m::SERIAL | m::APPLY);
    assert_eq!(denied.a, m::CONFLICT);
    let expected = if mode == 1 {
        m::OUTPUT_ORDER | m::STALE_READ
    } else {
        m::STALE_READ
    };
    assert_eq!(denied.e, expected);
    assert_eq!(before, main_image());
    let evidence = report(m::EVIDENCE, 0, m::MAIN);
    if mode == 2 {
        assert_eq!(evidence.e, 1 << 4);
    } else {
        assert_eq!(evidence.b, k::SHARED + 9);
    }
    // Writer-only cannot go first. The full result can still arrive
    // first on a clean prefix and absorb the redundant copy.
    k::restore(mark, 0).result().unwrap();
    let plan = join(retry, alt, m::SERIAL | m::APPLY);
    assert_eq!(plan.a, m::APPLIED);
    assert_eq!(report(m::ORDER, 0, 0).a, alt);
    assert_eq!(report(m::ORDER, 1, 0).c, 0);
    assert_eq!(k::task(1).c, 42);
    assert_eq!(k::task(2).c, 0);
    if mode == 1 {
        post(&[0, 42]);
    } else {
        post(&[]);
    }
}
extern "C" fn message(_: usize, id: usize) -> ! {
    k::emit(id, 0).result().unwrap();
    k::exit(id)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for mode in 0..3 {
        projected(mode);
        assert_eq!(k::reset().a, base);
    }
    for _ in 0..3 {
        k::spawn(message, 0, 1, 0, true).result().unwrap();
    }
    let mark = k::save().result().unwrap().a;
    let a = isolated(0, 1);
    let b = isolated(0, 2);
    let x = fork(b);
    let y = fork(a);
    assert_eq!(join(a, b, m::APPLY).a, m::APPLIED);
    let child = isolated(0, 3);
    k::restore(mark, 0).result().unwrap();
    assert_eq!(join(x, y, m::APPLY).a, m::APPLIED);
    let before = main_image();
    let rejected = join(child, 0, m::APPLY);
    assert_eq!((rejected.a, rejected.e), (m::CONFLICT, m::OUTPUT_ORDER));
    assert_eq!(main_image(), before);
    post(&[2, 1]);
    assert_eq!(k::reset().a, base);
    let replayed = projection::check();
    assert_eq!(replayed, 500);
    k::println!(
        "MERGE DAG PASS | silent=blocked visible=blocked disk=blocked order=preserved prefixes={}",
        replayed
    );
    k::exit(0)
}
