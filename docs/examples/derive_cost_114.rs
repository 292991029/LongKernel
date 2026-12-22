//! Compare BRANCH_RUN on a fresh direct fork with the entire DERIVE.
//! Direct time excludes fork creation. Both runs must agree on state.
//! Count ticks and wall ticks are separate experiments.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use k::derive as d;
use support::*;

extern "C" fn worker(arg: usize, tid: usize) -> ! {
    match tid {
        1 => {
            let raw = get(0);
            put(16, raw / 2);
            k::exit(raw as usize)
        }
        2 => {
            let mut x = get(16) as usize;
            for i in 0..arg {
                x = core::hint::black_box(
                    (x ^ i).rotate_left(7).wrapping_mul(1234567).wrapping_add(i),
                );
            }
            k::exit(x)
        }
        _ => {
            put(0, arg as u8);
            k::exit(arg)
        }
    }
}
fn sample(rounds: usize, input: usize) {
    for (arg, parked) in [(0, false), (rounds, false), (10, true), (input, true)] {
        k::spawn(worker, arg, 1, 0, parked).result().unwrap();
    }
    k::start(3).result().unwrap();
    assert_eq!(k::advance(3, 128).c, k::event::EXIT);
    let src = fork(0);
    assert_eq!(run(src).a, stop::BLOCKED);
    k::start(4).result().unwrap();
    assert_eq!(k::advance(4, 128).c, k::event::EXIT);
    let mut full = [0usize; 9];
    let mut incremental = [0usize; 9];
    let mut counts = [0usize; 9];
    for i in 0..9 {
        let id = fork(0);
        let direct = run(id);
        assert_eq!(direct.a, stop::FINISHED);
        let made = k::branch_derive(src, d::TASK, 2, 0, 4096, 2_000_000)
            .result()
            .unwrap();
        assert_eq!((made.a, made.c, made.f), (d::BUILT, 3, 0));
        let work = k::derive_info(d::WORK, 0).result().unwrap();
        assert_eq!(
            work.b,
            match input {
                10 => 0,
                11 => 1,
                _ => 3,
            }
        );
        let cost = k::derive_info(d::COST, 0).result().unwrap();
        assert_eq!(cost.c, made.e);
        let a = info(made.b, b::DIGEST);
        let b = info(id, b::DIGEST);
        assert_eq!((a.a, a.b, a.e), (b.a, b.b, b.e));
        full[i] = direct.f;
        incremental[i] = cost.d;
        counts[i] = made.e;
        ctl(id, b::DROP, 0);
        ctl(made.b, b::DROP, 0);
    }
    full.sort_unstable();
    incremental.sort_unstable();
    counts.sort_unstable();
    k::println!(
        "COST iterations={} input={} direct={} derive={} real={}",
        rounds,
        input,
        full[4],
        incremental[4],
        counts[4]
    );
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for n in [0, 2048, 120_000] {
        for v in [10, 11, 12] {
            sample(n, v);
            assert_eq!(k::reset().a, base);
        }
    }
    k::println!(
        "DERIVE COST PASS | pairs=81 median=9 ticks_per_us={}",
        k::info(1).d / 1_000_000
    );
    k::exit(0)
}
