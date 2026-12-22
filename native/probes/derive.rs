//! No host scheduler. Run the same RV64 instruction chain under three
//! different inputs and compare the new image with a direct execution.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, event, state};
use support::*;

// One identifiable guest ecall site. The host independently counts
// execution at this PC in the QEMU interrupt log.
#[inline(never)]
fn tick() {
    k::yield_now();
}
extern "C" fn chain(input: usize, tid: usize) -> ! {
    let answer = match tid {
        1 | 2 => {
            put(0, input as u8);
            input
        }
        3 => {
            let a = get(0);
            put(1, a);
            a as usize
        }
        4 => {
            let b = get(1) / 2;
            put(2, b);
            b as usize
        }
        5 => {
            let c = get(2) as usize;
            // Each yield is real guest work. Consecutive private yields
            // can be compressed in a journal, including their repeat count.
            let mut private = [0usize; 128];
            for i in 0..32 {
                unsafe {
                    core::ptr::write_volatile(&mut private[i * 3], c + i);
                }
                tick();
            }
            let value = unsafe { core::ptr::read_volatile(&private[93]) } - 31;
            put(3, (value * 8) as u8);
            value * 8
        }
        6 => {
            let v = get(3) as usize + 2;
            k::emit(v, tid).result().unwrap();
            v
        }
        7 => {
            put(25, 55);
            k::emit(55, tid).result().unwrap();
            55
        }
        _ => 0,
    };
    k::exit(answer)
}

fn decide(part: usize, i: usize) -> k::Reply {
    k::derive_info(part, i).result().unwrap()
}

fn trial(input: usize) {
    for id in 1..=7 {
        k::spawn(chain, if id == 1 { 10 } else { input }, 1, 0, true)
            .result()
            .unwrap();
    }
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let src = fork(0);
    for tid in [3, 7, 4, 5, 6] {
        start(src, tid);
        run(src);
    }
    assert_eq!(k::branch_info(src, b::TASK, 6, 0).c, 42);
    let old = info(src, b::DIGEST);
    k::start(2).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let main = main_image();
    let control = k::branch_derive(src, d::ALL | d::PLAN, 0, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!((control.a, control.b, control.c), (d::PLANNED, 0, 124));
    assert_eq!(decide(d::TOTAL, 0).f, m::NO_PARENT);
    assert_eq!(main_image(), main);
    let result = k::branch_derive(src, d::ALL, 0, 0, 200, 2_000_000)
        .result()
        .unwrap();
    let work = decide(d::WORK, 0);
    k::println!(
        "INPUT {} status={} reused={:#x} redo={:#x} skipped_dispatches={} real={} why={} at={}",
        input,
        result.a,
        work.a,
        work.b,
        work.d,
        result.e,
        result.f,
        decide(d::TOTAL, 0).f
    );
    assert_eq!(result.a, d::BUILT);
    assert_eq!(result, decide(d::SUMMARY, 0));
    assert_eq!(info(src, b::DIGEST).a, old.a);
    assert_eq!((k::head().a, k::head().b), (main[2], main[3]));
    assert_eq!(k::take().code, err::NOENT);
    let mask = match input {
        10 => 0,
        11 => 12,
        _ => 60,
    };
    assert_eq!(work.b, mask);
    assert_eq!(work.a & !mask, 124 & !mask);
    if input == 10 {
        assert_eq!(result.e, 0);
    }
    if input == 11 {
        assert!(work.d >= 32);
    }
    if input == 12 {
        assert!(result.e >= 32);
    }
    let mut changed = 0;
    let mut pc = 0;
    let mut new_writer = false;
    for i in 0..decide(d::TOTAL, 0).a {
        let row = decide(d::ROW, i);
        let why = decide(d::DETAIL, i);
        if row.c == event::YIELD && row.b == 5 {
            let current = k::trace(row.d, 2).result().unwrap().b;
            assert!(pc == 0 || current == pc);
            pc = current;
        }
        if row.a == d::REUSED {
            assert_eq!(k::trace(why.e, 0).f, event::REUSE);
            assert_eq!(k::trace(why.e, 1).a, row.d);
            assert_eq!(k::trace(why.e, 2).c, 0);
            let access = k::trace(why.e, 4).result().unwrap();
            if input == 10 && row.b == 3 && access.a != 0 {
                // T2 stored the exact same byte. Only the new history
                // should name it as an unordered writer.
                assert_eq!(k::trace(row.d, 4).e & k::mask(2), 0);
                assert_ne!(access.e & k::mask(2), 0);
                assert_eq!(k::trace(why.e, 5).b, k::SHARED);
                new_writer = true;
            }
        }
        if why.a == d::CHANGED {
            changed |= k::mask(row.b);
            if row.b == 3 {
                assert_eq!((why.b, why.c, why.d), (k::SHARED, 10, input));
            }
        }
    }
    assert_eq!(new_writer, input == 10);
    assert_eq!(changed, mask);
    assert_ne!(pc, 0);
    k::println!("DERIVE YIELD pc={:#x}", pc);
    let value = input / 2 * 8 + 2;
    assert_eq!(k::branch_info(result.b, b::TASK, 6, 0).c, value);
    assert_eq!(k::task(6).a, state::PARKED);
    let made = info(result.b, b::DIGEST);
    // A second derivation uses the repaired journal after its original
    // source has gone. It must need no U-mode dispatch.
    ctl(src, b::DROP, 0);
    let again = k::branch_derive(result.b, d::ALL, 0, 0, 0, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((again.a, again.e), (d::BUILT, 0));
    assert_eq!(k::branch_info(again.b, b::COMPARE, result.b, 1).a, 1);
    ctl(again.b, b::DROP, 0);
    ctl(result.b, b::ADOPT, 0);
    assert_eq!(k::digest(0).a, made.a);
    k::restore(mark, 0).result().unwrap();
    for tid in [3, 7, 4, 5, 6] {
        k::start(tid).result().unwrap();
        k::finish(p::FIXED).result().unwrap();
    }
    let direct = k::digest(0).result().unwrap();
    assert_eq!((made.a, made.b, made.e), (direct.a, direct.b, direct.e));
    post(&[55, value]);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    assert_ne!(k::info(1).c & k::feature::DERIVE, 0);
    for input in 10..=12 {
        trial(input);
        assert_eq!(k::reset().a, base);
        assert_eq!(k::derive_info(d::SUMMARY, 0).code, err::NOENT);
    }
    k::println!(
        "DERIVE PASS | 10=42 11=42 12=50 convergence=5 independent=55 second_generation=equal"
    );
    k::exit(0)
}
