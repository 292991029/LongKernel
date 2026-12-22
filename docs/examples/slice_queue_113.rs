//! Enumerate all legal inherited queue lengths and additional writes.
//! Use --fail-write 15 for a disposable block device.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use support::*;

extern "C" fn task(count: usize, id: usize) -> ! {
    let data = [id as u8; 512];
    let buf = data.as_ptr() as usize;
    let value = match id {
        1 => {
            put(0, 99);
            k::exit(1)
        }
        2 | 5 => {
            if id == 2 {
                assert_eq!(get(0), 0);
            }
            for _ in 0..count {
                k::blk_write(id, buf).result().unwrap();
            }
            k::exit(id)
        }
        3 => {
            let r = k::blk_write(id, buf);
            if r.code == err::FULL {
                666
            } else {
                r.result().unwrap().a
            }
        }
        _ => {
            assert_eq!(k::blk_write(16, buf).code, err::RANGE);
            42
        }
    };
    k::emit(value, id).result().unwrap();
    k::exit(value)
}

fn result(n: usize) -> usize {
    if n == 8 {
        666
    } else {
        n + 1
    }
}
fn main_run(tid: usize) {
    k::start(tid).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
}
fn state() -> (usize, usize, usize) {
    let d = k::digest(0).result().unwrap();
    (d.a, d.b, k::disk_info().result().unwrap().d)
}

fn check(initial: usize, extra: usize) -> bool {
    for count in [0, extra, 0, 0, initial] {
        k::spawn(task, count, 1, 0, true).result().unwrap();
    }
    main_run(5);
    let mark = k::save().result().unwrap().a;
    // Direct oracle. The candidate's return value is reusable only if it
    // would be identical with the rejected writer absent.
    let keep = result(initial + extra) == result(initial);
    main_run(1);
    if keep {
        main_run(3);
    }
    main_run(4);
    let direct = state();
    k::restore(mark, 0).result().unwrap();
    let id = fork(0);
    for tid in 2..=4 {
        start(id, tid);
    }
    assert_eq!(run(id).a, stop::BLOCKED);
    let v = k::branch_info(id, b::TASK, 3, 0).result().unwrap().c;
    assert_eq!(v, result(initial + extra));
    main_run(1);
    let before = main_image();
    let expected = if keep { 12 } else { 8 };
    for flags in [0, m::BEST, m::SERIAL, m::SERIAL | m::BEST] {
        let r = join(id, 0, flags | m::PARTIAL);
        assert_eq!(
            (r.a, r.c),
            (m::READY, expected),
            "base={} extra={} flags={}",
            initial,
            extra,
            flags
        );
        assert_eq!(main_image(), before);
    }
    let r = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((r.a, r.c), (m::APPLIED, expected));
    assert_eq!(state(), direct, "base={} extra={}", initial, extra);
    if keep {
        post(&[v, 42]);
    } else {
        post(&[42]);
    }
    keep
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut kept = 0;
    let mut full = 0;
    let mut cases = 0;
    for n in 0..=8 {
        for more in 0..=8 - n {
            kept += usize::from(check(n, more));
            full += usize::from(n + more == 8);
            cases += 1;
            assert_eq!(k::reset().a, base);
        }
    }
    assert_eq!((cases, kept, full), (45, 9, 9));
    k::println!(
        "SLICE QUEUE SWEEP PASS | cases={} kept={} full={} plans={}",
        cases,
        kept,
        full,
        4 * cases
    );
    k::exit(0)
}
