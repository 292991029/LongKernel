//! Each graph is a subset of the 15 possible forward edges on six
//! producers. The controller receives the independent oracle via LKB2.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn producer(graph: usize, id: usize) -> ! {
    let mut v = if id == 1 { get(6) } else { 0 };
    let shift = (id - 1) * id.saturating_sub(2) / 2;
    for i in 0..id - 1 {
        if graph & (1 << (shift + i)) != 0 {
            v |= get(i);
        }
    }
    let value = v | (1 << (id - 1));
    put(id - 1, value);
    k::emit(id, value as usize).result().unwrap();
    k::exit(value as usize)
}
extern "C" fn main_write(_: usize, _: usize) -> ! {
    put(6, 128);
    k::exit(0)
}
extern "C" fn observer(_: usize, _: usize) -> ! {
    if get(6) != 128 {
        k::exit(200);
    }
    let mut mask = 0;
    for i in 0..6 {
        let v = get(i);
        if v != 0 {
            if v & 128 != 0 || v & (1 << i) == 0 {
                k::exit(201);
            }
            mask |= 1 << i;
        }
    }
    k::exit(mask)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let bytes = k::input(0).result().unwrap().a;
    if bytes == 0 || !bytes.is_multiple_of(3) {
        k::println!("Use python -m native.tools.slice_test to supply the reference values.");
        k::exit(1)
    }
    let mut sets = 0;
    let mut empty = 0;
    let mut outputs = 0;
    let mut linked = 0;
    for at in (0..bytes).step_by(3) {
        let mut row = [0u8; 3];
        assert_eq!(k::read_input(at, &mut row), Ok(3));
        let graph = u16::from_le_bytes([row[0], row[1]]) as usize;
        let keep = row[2] as usize;
        let n = keep.count_ones() as usize;
        for _ in 0..6 {
            k::spawn(producer, graph, 1, 0, true).result().unwrap();
        }
        k::spawn(main_write, 0, 1, 0, true).result().unwrap();
        k::spawn(observer, 0, 1, 0, true).result().unwrap();
        let branch = fork(0);
        for tid in 1..=6 {
            start(branch, tid);
        }
        assert_eq!(run(branch).a, stop::BLOCKED);
        k::start(7).result().unwrap();
        k::finish(p::FIXED).result().unwrap();
        let cut = join(branch, 0, m::PARTIAL | m::APPLY | m::SERIAL);
        let status = if keep == 0 { m::CONFLICT } else { m::APPLIED };
        assert_eq!(
            (cut.a, cut.c, cut.d),
            (status, keep, n),
            "graph={} bits={}",
            graph,
            cut.e
        );
        let details = report(m::CUT, 0, 0);
        assert_ne!(cut.e & m::STALE_READ, 0);
        assert_eq!(details.c, 1);
        let mut bad = 0;
        for i in 0..details.a {
            let piece = report(m::PIECE, 0, i);
            if piece.c != k::event::EMIT {
                continue;
            }
            let mask = 1 << (piece.b - 1);
            if keep & mask != 0 {
                assert_eq!(piece.a, m::KEPT);
            } else {
                bad |= mask;
                let link = report(m::LINK, 0, i);
                let root = report(m::PIECE, 0, link.d);
                assert_eq!((root.a, root.b), (m::DIRECT, 1));
                assert_ne!(link.e & m::STALE_READ, 0);
                if piece.b > 1 {
                    linked += 1;
                }
            }
        }
        assert_eq!(bad, 63 ^ keep);
        k::start(8).result().unwrap();
        k::finish(p::FIXED).result().unwrap();
        assert_eq!(k::task(8).c, keep, "readback graph={}", graph);
        assert_eq!(k::commit().result().unwrap().a, n);
        for i in 0..6 {
            let t = k::task(i + 1);
            if keep & (1 << i) != 0 {
                let msg = k::take().result().unwrap();
                assert_eq!((msg.a, msg.b, msg.c), (i + 1, i + 1, t.c));
            } else {
                assert_eq!(t.a, k::state::PARKED);
            }
        }
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(k::reset().a, base);
        sets += 1;
        empty += usize::from(keep == 0);
        outputs += n;
    }
    k::println!(
        "SLICE MATRIX PASS | graphs={} empty={} kept={} downstream={}",
        sets,
        empty,
        outputs,
        linked
    );
    k::exit(0)
}
