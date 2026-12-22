//! Independent input records describe a graph, its backward slice,
//! input-sensitive rerun set and final value. Compare against the full
//! logical state of a second, directly dispatched RV64 execution too.
use crate::support::*;
use k::{derive as d, history as h};

extern "C" fn work(graph: usize, tid: usize) -> ! {
    if tid == 7 {
        put(6, 1);
        k::exit(1);
    }
    let mut value = if tid == 1 { get(6) } else { 0 };
    let first = (tid - 1) * tid.saturating_sub(2) / 2;
    for i in 0..tid - 1 {
        if graph & (1 << (first + i)) != 0 {
            value = value.wrapping_add(get(i));
        }
    }
    if tid == 2 || tid == 4 {
        value /= 2;
    }
    let result = value.wrapping_add((tid * 6) as u8);
    put(tid - 1, result);
    k::exit(result as usize)
}

pub fn check<const ARCHIVE: bool>() -> ! {
    let base = k::memory().a;
    let bytes = k::input(0).result().unwrap().a;
    if bytes == 0 || !bytes.is_multiple_of(5) {
        k::println!(
            "Use python -m native.tools.derive_test with the independent reference inputs."
        );
        k::exit(1);
    }
    let mut selected = 0;
    let mut real = 0;
    let mut sum = 0;
    for at in (0..bytes).step_by(5) {
        let mut raw = [0; 5];
        assert_eq!(k::read_input(at, &mut raw), Ok(5));
        let graph = u16::from_le_bytes([raw[0], raw[1]]) as usize;
        let wanted = raw[2] as usize;
        let changed = raw[3] as usize;
        let answer = raw[4] as usize;
        for i in 1..=7 {
            k::spawn(work, graph, 1, 0, i == 7).result().unwrap();
        }
        let src = fork(0);
        assert_eq!(run(src).a, stop::BLOCKED);
        let id = if ARCHIVE {
            let q = k::history_create(src, 0, 0, 0, 0, h::MEASURE)
                .result()
                .unwrap();
            let id = k::history_create(src, q.a, q.b, 1, 128, 0)
                .result()
                .unwrap()
                .a;
            ctl(src, b::DROP, 0);
            stale(src);
            assert_eq!(info(0, b::STATS).a, 0);
            id
        } else {
            src
        };
        k::start(7).result().unwrap();
        assert_eq!(k::advance(7, 100).c, k::event::EXIT);
        let out = if ARCHIVE {
            k::history_derive(id, d::TASK, 6, 0, 128, 2_000_000)
        } else {
            k::branch_derive(id, d::TASK, 6, 0, 128, 2_000_000)
        }
        .result()
        .unwrap();
        assert_eq!(
            (out.a, out.c, out.f),
            (d::BUILT, wanted, 0),
            "graph={}",
            graph
        );
        if ARCHIVE {
            let usage = k::history_info(id, h::USAGE, 0).result().unwrap();
            assert_eq!((usage.c, usage.d, usage.e), (1, out.e, 1));
            k::history_ctl(id, h::DROP, 0, 0, 0, 0).result().unwrap();
            assert_eq!(k::history_info(0, h::POOL, 0).a, 0);
        }
        let workload = k::derive_info(d::WORK, 0);
        assert_eq!(
            (workload.a & !changed, workload.b),
            (wanted & !changed, changed),
            "graph={}",
            graph
        );
        let image = info(out.b, b::DIGEST);
        assert_eq!(
            k::branch_info(out.b, b::TASK, 6, 0).c,
            answer,
            "graph={}",
            graph
        );
        for tid in 1..=6 {
            if wanted & k::mask(tid) != 0 {
                assert_eq!(k::advance(tid, 100).c, k::event::EXIT);
            }
        }
        let direct = k::digest(0).result().unwrap();
        assert_eq!(
            (image.a, image.b, image.e),
            (direct.a, direct.b, direct.e),
            "graph={}",
            graph
        );
        assert_eq!(k::reset().a, base);
        selected += wanted.count_ones() as usize;
        real += changed.count_ones() as usize;
        sum += answer;
    }
    k::println!(
        "{} MATRIX PASS | graphs={} selected={} redone={} reused={} sum={}",
        if ARCHIVE { "ARCHIVE" } else { "DERIVE" },
        bytes / 5,
        selected,
        real,
        selected - real,
        sum
    );
    k::exit(0)
}
