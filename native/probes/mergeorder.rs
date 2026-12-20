//! Strict snapshots, anti-dependencies, cycles, stale reads and ABA writes.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn work(arg: usize, tid: usize) -> ! {
    let v = match arg {
        1 => {
            put(0, 1);
            0
        }
        2 => {
            let x = get(0);
            put(8, 2);
            x
        }
        3 => {
            let y = get(8);
            put(16, 3);
            y
        }
        4 => {
            let z = get(16);
            put(0, 4);
            z
        }
        5 => {
            put(0, 99);
            put(0, 0);
            0
        }
        6 => get(0),
        7 => {
            put(24, 7);
            0
        }
        _ => 0,
    };
    k::emit(100 * arg + v as usize, tid).result().unwrap();
    k::exit(v as usize)
}
fn jobs(args: &[usize]) {
    k::reset().result().unwrap();
    for &arg in args {
        k::spawn(work, arg, 1, 0, true).result().unwrap();
    }
}
fn blocked(first: usize, second: usize, flags: usize, reason: usize) {
    let before = main_image();
    let result = join(first, second, flags | m::APPLY);
    assert_eq!(result.a, m::CONFLICT);
    assert_eq!(result.b, 0);
    assert_eq!(result.e & reason, reason);
    assert_eq!(main_image(), before);
    assert_eq!(k::take().code, err::NOENT);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    jobs(&[1, 2, 3]);
    let ids = [isolated(0, 1), isolated(0, 2), isolated(0, 3)];
    blocked(0, 0, 0, m::READ_WRITE);
    assert_eq!(report(m::PAIR, 0, 1).b, m::AFTER);
    assert_eq!(report(m::PAIR, 1, 0).b, m::BEFORE);
    assert_eq!(report(m::EVIDENCE, 0, 1).c, k::SHARED);
    assert_eq!(report(m::EVIDENCE, 2, 1).b, k::SHARED + 8);
    let check = join(0, 0, m::SERIAL);
    assert_eq!(
        (check.a, check.b, check.c, check.d, check.e),
        (m::READY, 7, 7, 3, 0)
    );
    assert_eq!((row(0).f, row(1).f, row(2).f), (2, 4, 0));
    for i in 0..3 {
        assert_eq!(report(m::ORDER, i, 0).a, ids[2 - i]);
    }
    assert_eq!(join(0, 0, m::SERIAL | m::APPLY).a, m::APPLIED);
    assert_eq!(k::task(2).c, 0);
    assert_eq!(k::task(3).c, 0);
    post(&[300, 200, 100]);

    jobs(&[2, 3, 4]);
    for i in 1..=3 {
        isolated(0, i);
    }
    blocked(0, 0, m::SERIAL, m::CYCLE);
    assert_eq!((row(0).f, row(1).f, row(2).f), (2, 4, 1));
    let best = join(0, 0, m::APPLY | m::SERIAL | m::BEST);
    assert_eq!((best.a, best.b, best.c, best.d), (m::APPLIED, 3, 3, 2));
    assert_eq!(best.e & m::CYCLE, m::CYCLE);
    assert_eq!(info(0, b::STATS).a, 1);
    let left = info(0, b::LIST).a;
    blocked(left, 0, m::SERIAL, m::STALE_READ);
    assert_eq!(report(m::EVIDENCE, 0, m::MAIN).b, k::SHARED + 16);
    post(&[300, 200]);

    // Identical final bytes still record two conflicting write intents.
    jobs(&[5, 5, 6]);
    let x = isolated(0, 1);
    let y = isolated(0, 2);
    let reader = isolated(0, 3);
    blocked(x, y, m::SERIAL, m::WRITE_WRITE);
    assert_eq!(report(m::EVIDENCE, 0, 1).a, k::SHARED);
    blocked(x, reader, 0, m::READ_WRITE);
    assert_eq!(join(reader, x, m::SERIAL | m::APPLY).a, m::APPLIED);
    blocked(y, 0, m::SERIAL, m::WRITE_WRITE);
    post(&[600, 500]);

    // The main line is a fixed prefix. Accept its read before the writer,
    // refuse an older reader after the main line has performed a write.
    jobs(&[1, 6]);
    let first = isolated(0, 2);
    let second = isolated(0, 1);
    assert_eq!(join(first, 0, m::APPLY).a, m::APPLIED);
    blocked(second, 0, 0, m::READ_WRITE);
    assert_eq!(join(second, 0, m::APPLY | m::SERIAL).a, m::APPLIED);
    post(&[600, 100]);
    jobs(&[1, 6]);
    let old = isolated(0, 2);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    blocked(old, 0, m::SERIAL, m::STALE_READ);
    assert_eq!(report(m::PAIR, 0, m::MAIN).c, k::SHARED);
    post(&[100]);
    assert_eq!(k::reset().a, base);
    k::println!("MERGE ORDER PASS | chain=321 cycle=3 best=2 aba=blocked stale=blocked");
    k::exit(0)
}
