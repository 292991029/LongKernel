//! Compare local rollback against running only the retained writers.
//! Offsets cover adjacent words, history blocks and the shared-page boundary.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use support::*;

const OFFSETS: [usize; 6] = [0, 8, 72, 4088, 4096, 8184];
const ALL: usize = (1 << OFFSETS.len()) - 1;

extern "C" fn write(config: usize, id: usize) -> ! {
    if id == 7 {
        for (i, &offset) in OFFSETS.iter().enumerate() {
            if config & (1 << (offset / 4096)) != 0 {
                put(offset, 100 + i as u8);
            }
        }
    } else {
        let value = if config & k::mask(id) != 0 {
            0
        } else {
            id as u8
        };
        put(OFFSETS[id - 1], value);
    }
    k::exit(id)
}

fn run_subset(mask: usize) -> (usize, usize, usize, usize) {
    for id in 1..=6 {
        if mask & k::mask(id) != 0 {
            k::start(id).result().unwrap();
        }
    }
    if mask != 0 {
        k::finish(p::FIXED).result().unwrap();
    }
    let d = k::digest(0).result().unwrap();
    (d.a, d.b, d.e, k::memory().a)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut cases = 0;
    for existing in 0..=3 {
        for zeros in [0, 0b101010, ALL] {
            for _ in OFFSETS {
                k::spawn(write, zeros, 1, 0, true).result().unwrap();
            }
            k::spawn(write, existing, 1, 0, false).result().unwrap();
            k::finish(p::FIXED).result().unwrap();
            let mark = k::save().result().unwrap().a;
            for drop in 1..=ALL {
                k::restore(mark, 0).result().unwrap();
                let direct = run_subset(ALL ^ drop);
                k::restore(mark, 0).result().unwrap();
                run_subset(ALL);
                let pin = k::save().result().unwrap().a;
                assert_eq!(k::affected(mark, drop).result().unwrap().a, drop);
                assert_eq!(k::restore(mark, drop).result().unwrap().a, drop);
                k::discard(pin).result().unwrap();
                assert_eq!(
                    run_subset(0),
                    direct,
                    "initial={} zeros={} drop={}",
                    existing,
                    zeros,
                    drop
                );
                cases += 1;
            }
            assert_eq!(k::reset().a, base);
        }
    }
    k::println!(
        "ROLLBACK SWEEP PASS | pages=4 patterns=3 subsets=63 cases={}",
        cases
    );
    k::exit(0)
}
