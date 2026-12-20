//! Compare the kernel against an external permutation oracle. The worker
//! receives the graph only. Expected results stay with the U-mode controller.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn worker(graph: usize, tid: usize) -> ! {
    let mut bits = graph >> (3 * (tid - 1));
    let mut read = 0;
    for j in 1..=4 {
        if j != tid {
            if bits & 1 != 0 {
                read |= get(j - 1);
            }
            bits >>= 1;
        }
    }
    put(tid - 1, 1 << (tid - 1));
    k::emit(tid, read as usize).result().unwrap();
    k::exit(read as usize)
}
extern "C" fn inspector(_: usize, _: usize) -> ! {
    let mut actual = 0;
    for i in 0..4 {
        actual |= get(i);
    }
    k::exit(actual as usize)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let bytes = k::input(0).result().unwrap().a;
    if bytes == 0 || !bytes.is_multiple_of(6) {
        k::println!("Use python -m native.tools.merge_test to supply the permutation oracle.");
        k::exit(1)
    }
    let mut full = 0;
    let mut total = 0;
    let mut receipts = 0;
    for offset in (0..bytes).step_by(6) {
        let mut buf = [0u8; 6];
        assert_eq!(k::read_input(offset, &mut buf), Ok(6));
        let graph = u16::from_le_bytes([buf[0], buf[1]]) as usize;
        let strict = buf[2] as usize;
        let best = buf[3] as usize;
        let order = u16::from_le_bytes([buf[4], buf[5]]) as usize;
        for _ in 0..4 {
            k::spawn(worker, graph, 1, 0, true).result().unwrap();
        }
        k::spawn(inspector, 0, 1, 0, true).result().unwrap();
        for i in 1..=4 {
            isolated(0, i);
        }
        let before = main_image();
        let conservative = join(0, 0, m::BEST);
        assert_eq!(conservative.b, strict, "strict graph={}", graph);
        let all = join(0, 0, m::SERIAL);
        if best == 15 {
            full += 1;
            assert_eq!(all.a, m::READY, "acyclic graph={}", graph);
        } else {
            assert_eq!(all.a, m::CONFLICT, "cycle graph={}", graph);
            assert_ne!(all.e & m::CYCLE, 0);
        }
        assert_eq!(before, main_image());
        let selected = join(0, 0, m::SERIAL | m::BEST | m::APPLY);
        let n = best.count_ones() as usize;
        assert_eq!(
            (selected.a, selected.b, selected.c, selected.d),
            (m::APPLIED, best, best, n),
            "serial graph={}",
            graph
        );
        for j in 0..n {
            let id = order >> (4 * j) & 15;
            assert_eq!(report(m::ORDER, j, 0).b + 1, id, "order graph={}", graph);
            assert_eq!(k::task(id).c, 0);
        }
        assert_eq!(info(0, b::STATS).a, 4 - n);
        k::start(5).result().unwrap();
        k::finish(p::FIXED).result().unwrap();
        assert_eq!(k::task(5).c, best, "readback graph={}", graph);
        assert_eq!(k::commit().result().unwrap().a, n);
        for j in 0..n {
            let id = order >> (4 * j) & 15;
            let msg = k::take().result().unwrap();
            assert_eq!(
                (msg.a, msg.b, msg.c),
                (id, id, 0),
                "message graph={}",
                graph
            );
        }
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(k::reset().a, base);
        receipts += n;
        total += 1;
    }
    k::println!(
        "MERGE MATRIX PASS | graphs={} full={} cycles={} receipts={}",
        total,
        full,
        total - full,
        receipts
    );
    k::exit(0)
}
