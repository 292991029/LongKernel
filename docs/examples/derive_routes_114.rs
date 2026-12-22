//! Exhaust every four-entry pointer table and all pairs of old and
//! new indexes. A stale first read can hide the actual second writer.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use k::{derive as d, event};
use support::*;

fn at(table: usize, index: usize) -> usize {
    (table >> (2 * index)) & 3
}
fn pair(i: usize, j: usize) -> usize {
    k::mask(i + 2) | k::mask(j + 2)
}

extern "C" fn work(arg: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, (arg >> 8 ^ arg >> 10) as u8 & 3),
        2..=5 => put(8 + tid - 2, at(arg, tid - 2) as u8),
        6 => {
            let idx = (arg >> 8 & 3) ^ get(0) as usize;
            let next = get(8 + idx) as usize;
            let last = get(8 + next) as usize;
            let value = idx * 100 + next * 10 + last;
            k::emit(value, 6).result().unwrap();
            k::exit(value)
        }
        7 => {
            // These blind writes are all superseded, including writes
            // that agree with the final value.
            for n in 0..4 {
                put(8 + n, n as u8);
            }
            k::emit(777, 7).result().unwrap();
        }
        _ => k::exit(999),
    }
    k::exit(tid)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut hist = [0; 3];
    let mut sum = 0;
    for arg in 0..4096 {
        let old = arg >> 8 & 3;
        let new = arg >> 10;
        let wanted = pair(new, at(arg, new));
        let initial = pair(old, at(arg, old));
        let first = if initial & k::mask(new + 2) != 0 {
            at(arg, new)
        } else {
            0
        };
        let interim = pair(new, first);
        let revisions = usize::from(initial != interim) + usize::from(interim != wanted);
        let answer = new * 100 + at(arg, new) * 10 + at(arg, at(arg, new));
        for tid in 1..=7 {
            k::spawn(work, arg, 1, 0, tid == 1 || tid == 7)
                .result()
                .unwrap();
        }
        let src = fork(0);
        start(src, 7);
        assert_eq!(step(src, 7).c, event::EMIT);
        assert_eq!(step(src, 7).c, event::EXIT);
        assert_eq!(run(src).a, stop::BLOCKED);
        k::start(1).result().unwrap();
        assert_eq!(k::advance(1, 128).c, event::EXIT);
        let r = k::branch_derive(src, d::TASK, 6, 0, 256, 1_000_000)
            .result()
            .unwrap();
        assert_eq!((r.a, r.c, r.f), (d::BUILT, wanted | 32, 0), "case {}", arg);
        let rev = k::derive_info(d::REPLANS, 0).result().unwrap();
        assert_eq!(
            (rev.a, rev.c, rev.d),
            (revisions, initial | 32, wanted | 32),
            "case {}",
            arg
        );
        let work = k::derive_info(d::WORK, 0).result().unwrap();
        assert_eq!(work.b, if old == new { 0 } else { 32 }, "case {}", arg);
        assert_eq!(k::branch_info(r.b, b::TASK, 6, 0).c, answer);
        assert_eq!(k::derive_info(d::TOTAL, 0).e, 1);
        let image = info(r.b, b::DIGEST);
        for tid in 2..=6 {
            if (wanted | 32) & k::mask(tid) != 0 {
                assert_eq!(
                    k::advance(tid, 128).c,
                    if tid == 6 { event::EMIT } else { event::EXIT }
                );
            }
        }
        assert_eq!(k::advance(6, 128).c, event::EXIT);
        let direct = k::digest(0);
        assert_eq!(
            (image.a, image.b, image.e),
            (direct.a, direct.b, direct.e),
            "case {}",
            arg
        );
        ctl(r.b, b::ADOPT, 0);
        post(&[answer]);
        hist[revisions] += 1;
        sum += answer;
        assert_eq!(k::reset().a, base);
    }
    k::println!(
        "DERIVE ROUTES PASS | tables=256 pairs=4096 initial={} once={} twice={} sum={}",
        hist[0],
        hist[1],
        hist[2],
        sum
    );
    k::exit(0)
}
