//! Reuse the same causal-cut workspace across two 16-bit generation wraps.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use support::*;

const BYTES: [usize; 4] = [1, 4095, 4096, 8191];
extern "C" fn task(_: usize, id: usize) -> ! {
    match id {
        1 => put(0, 99),
        2 => {
            let value = get(0) + 1;
            for offset in BYTES {
                put(offset, value);
            }
        }
        3 => {
            let value: usize = BYTES.iter().map(|&off| get(off) as usize).sum();
            k::emit(value, id).result().unwrap();
        }
        _ => {}
    }
    k::exit(id)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..4 {
        k::spawn(task, 0, 1, 0, true).result().unwrap();
    }
    let bad = fork(0);
    start(bad, 2);
    start(bad, 3);
    assert_eq!(run(bad).a, stop::BLOCKED);
    let read = isolated(0, 3);
    let quiet = isolated(0, 4);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let before = main_image();
    for _ in 0..2 {
        // Plant four rejected producers, including the last byte in each
        // shared page. The intervening source never touches these bytes.
        let old = join(bad, 0, m::PARTIAL);
        assert_eq!(
            (old.a, old.c, old.e & m::DOWNSTREAM),
            (m::CONFLICT, 0, m::DOWNSTREAM)
        );
        for _ in 1..u16::MAX {
            let empty = join(quiet, 0, m::PARTIAL);
            assert_eq!((empty.a, empty.c, empty.d, empty.e), (m::READY, 8, 0, 0));
        }
        let fresh = join(read, 0, m::PARTIAL);
        assert_eq!((fresh.a, fresh.c, fresh.d, fresh.e), (m::READY, 4, 1, 0));
        assert_eq!(main_image(), before);
    }
    let applied = join(read, 0, m::PARTIAL | m::APPLY);
    assert_eq!((applied.a, applied.c, applied.d), (m::APPLIED, 4, 1));
    post(&[0]);
    assert_eq!(k::reset().a, base);
    k::println!("SLICE GENERATIONS PASS | previews=131072 wraps=2 bytes=4 output=0");
    k::exit(0)
}
