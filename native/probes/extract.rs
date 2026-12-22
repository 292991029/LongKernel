//! Slice two inputs, a shadowed store and several outputs. Different
//! goals must leave different, resumable RV64 task boundaries.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, event, state};
use support::*;

extern "C" fn graph(_: usize, tid: usize) -> ! {
    match tid {
        1 => {
            put(4095, 90);
            k::exit(90)
        }
        2 => {
            put(4095, 10);
            k::exit(10)
        }
        3 => {
            put(4096, 32);
            k::exit(32)
        }
        4 => {
            let sum = get(4095) + get(4096);
            put(70, sum);
            k::emit(sum as usize, 4).result().unwrap();
            k::emit(66, 4).result().unwrap();
            k::exit(sum as usize)
        }
        5 => {
            k::emit(99, 5).result().unwrap();
            k::exit(99)
        }
        6 => {
            let x = get(70);
            k::emit(2 * x as usize, 6).result().unwrap();
            k::exit(x as usize)
        }
        7 => {
            // An immediate self-read depends on neither older producer.
            put(4095, 12);
            let x = get(4095);
            put(4095, x + 1);
            k::exit(x as usize)
        }
        _ => k::exit(get(4095) as usize + get(4096) as usize),
    }
}
fn check(src: usize, goal: usize, key: usize, arg: usize, mask: usize, outputs: usize) -> usize {
    let before = main_image();
    let pre = k::branch_derive(src, goal | d::PLAN, key, arg, 0, 0)
        .result()
        .unwrap();
    assert_eq!(main_image(), before);
    assert_eq!((pre.a, pre.c), (d::PLANNED, mask));
    let projected = k::derive_info(d::TOTAL, 0);
    assert_eq!(projected.a, projected.b + projected.c);
    let made = k::branch_derive(src, goal, key, arg, 0, 1_000_000)
        .result()
        .unwrap();
    assert_eq!((made.a, made.c, made.e), (d::BUILT, mask, 0));
    let total = k::derive_info(d::TOTAL, 0);
    assert_eq!((total.b, total.e), (projected.b, outputs));
    let mut seen = 0;
    let mut roots = 0;
    let mut memory_edges = 0;
    for i in 0..total.a {
        let row = k::derive_info(d::ROW, i);
        let edge = k::derive_info(d::LINK, i);
        if row.a == d::OMITTED {
            continue;
        }
        seen |= row.e;
        if edge.d != 0 {
            roots += 1;
        } else {
            assert!(edge.a > i && edge.a < total.a);
            assert_ne!(k::derive_info(d::ROW, edge.a).a, d::OMITTED);
            if edge.b == m::FLOW_MEMORY {
                memory_edges |= row.e;
            }
        }
    }
    assert_eq!(seen, mask);
    assert!(roots > 0);
    if mask == 14 && goal == d::EMIT {
        assert_eq!(memory_edges & 6, 6);
    }
    assert_eq!(k::derive_info(d::ROW, total.a).code, err::NOENT);
    assert_eq!(k::branch_info(made.b, b::USAGE, 0, 0).f, outputs);
    assert_eq!(k::take().code, err::NOENT);
    made.b
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..8 {
        k::spawn(graph, 0, 1, 0, true).result().unwrap();
    }
    let mark = k::save().result().unwrap().a;
    let src = fork(0);
    for id in [1, 2, 5, 3, 4, 6] {
        start(src, id);
        run(src);
    }
    let prefix = fork(src);
    start(src, 7);
    run(src);
    // The last two writers straddle a page boundary. After a blind
    // overwrite the first byte comes from 7, not 1 or 2.
    for (source, mask, expected) in [(prefix, 6, 42), (src, 68, 45)] {
        let pick = check(source, d::MEMORY, k::SHARED + 4095, 2, mask, 0);
        start(pick, 8);
        k::branch_ctl(pick, b::SET_LIMITS, 200, 1_000_000, 320, 64)
            .result()
            .unwrap();
        ctl(pick, b::RESUME, 0);
        assert_eq!(step(pick, 8).c, event::EXIT);
        assert_eq!(k::branch_info(pick, b::TASK, 8, 0).c, expected);
        ctl(pick, b::DROP, 0);
    }
    for (kind, arg, detail, mask, messages) in [
        (d::VALUE, 42, 4, 14, 1),
        (d::EMIT, 4, 2, 14, 2),
        (d::TASK, 4, 0, 14, 2),
        (d::TASK, 6, 0, 46, 2),
        (d::EMIT, 5, 0, 16, 1),
    ] {
        let selected = check(src, kind, arg, detail, mask, messages);
        if kind == d::TASK {
            assert_eq!(k::branch_info(selected, b::TASK, arg, 0).a, state::DONE);
        }
        ctl(selected, b::DROP, 0);
    }
    assert_eq!(
        k::branch_derive(src, d::VALUE, 42, 3, 0, 1_000_000).a,
        d::EMPTY
    );
    let one = check(src, d::EMIT, 4, 1, 14, 1);
    let image = info(one, b::DIGEST);
    assert_eq!(k::branch_info(one, b::TASK, 4, 0).a, state::READY);
    let applied = join(one, 0, m::PARTIAL | m::APPLY);
    assert_eq!((applied.a, applied.c, applied.d), (m::APPLIED, 14, 1));
    assert_eq!(k::task(1).a, state::PARKED);
    assert_eq!(k::task(5).a, state::PARKED);
    assert_eq!(k::task(6).a, state::PARKED);
    assert_eq!(k::task(7).a, state::PARKED);
    assert_eq!(k::digest(0).a, image.a);
    let selected = k::save().result().unwrap().a;
    k::restore(mark, 0).result().unwrap();
    for id in [2, 3, 4] {
        k::start(id).result().unwrap();
        let event = k::advance(id, 200);
        assert_eq!(event.c, if id == 4 { event::EMIT } else { event::EXIT });
    }
    let direct = k::digest(0);
    assert_eq!((direct.a, direct.b), (image.a, image.b));
    k::restore(selected, 0).result().unwrap();
    post(&[42]);
    assert_eq!(k::derive_info(d::SUMMARY, 0).b, one);
    assert_eq!(k::advance(4, 200).c, event::EMIT);
    post(&[66]);
    assert_eq!(k::reset().a, base);
    k::println!(
        "EXTRACT PASS | inputs=2,3 target=42 excluded=1,5,6,7 continuation=66 final_bytes=42,45"
    );
    k::exit(0)
}
