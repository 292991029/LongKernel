//! Independent histories, two simultaneous cycles and a decoy input.
//! The graph's conclusions must depend on actual counterfactual outcomes.
#![no_std]
#![no_main]
use lk::{self as k, err, graph as d, guard as g, policy as p, rule as r, stop};
fn slot(i: usize) -> *mut usize {
    (k::SHARED + 8 * i) as *mut usize
}
fn read(i: usize) -> usize {
    unsafe { core::ptr::read_volatile(slot(i)) }
}
fn write(i: usize, v: usize) {
    unsafe { core::ptr::write_volatile(slot(i), v) }
}
fn rule(a: usize, i: usize) -> k::Reply {
    k::rule(a, i, 0, 0, 0, 0).result().unwrap()
}
fn info(a: usize, i: usize) -> k::Reply {
    k::graph_info(a, i).result().unwrap()
}
extern "C" fn seed(mask: usize, _: usize) -> ! {
    k::lock(1).result().unwrap();
    for i in 0..6 {
        if mask & (1 << i) != 0 {
            write(i, 42);
            write(8 + i, 42);
        }
    }
    write(16, mask >> 8);
    k::unlock(1).result().unwrap();
    k::exit(42)
}
#[inline(never)]
fn publish(i: usize) {
    write(i, 42);
}
extern "C" fn half(i: usize, id: usize) -> ! {
    k::lock(1).result().unwrap();
    let mode = read(16);
    let original = read(i ^ 1);
    let check = if mode == 1 {
        read(8 + (i ^ 1))
    } else {
        original
    };
    if check != 42 {
        k::emit(999, id).result().unwrap();
        k::exit(0)
    }
    publish(i);
    if mode == 1 {
        write(8 + i, 42);
    }
    // The decoy control that reads zero also exits successfully.
    // Its output must never reach the published queue.
    k::emit(original, id).result().unwrap();
    k::unlock(1).result().unwrap();
    k::exit(42)
}
fn setup(mask: usize) {
    k::reset().result().unwrap();
    k::spawn(seed, mask, 1, 0, false).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
}
fn add(role: usize, priority: usize) {
    k::spawn(half, role, priority, 0, false).result().unwrap();
}
fn learn(writer: usize) -> k::Reply {
    rule(r::CLEAR, 0);
    setup(1 << (writer ^ 1));
    add(writer ^ 1, 9);
    add(writer, 2);
    let out = k::infer(p::FIXED, 12, 60, 0, k::ANY, 42).result().unwrap();
    assert_eq!(
        (out.a, out.d, rule(r::LAST, 0).a),
        (g::RECOVERED, stop::MISMATCH, r::LEARNED)
    );
    rule(r::READ, 0)
}
fn combine(records: &[k::Reply]) {
    rule(r::CLEAR, 0);
    for (i, b) in records.iter().enumerate() {
        assert_eq!(
            k::rule(r::MERGE, b.a, b.b, b.c, b.d, b.e)
                .result()
                .unwrap()
                .a,
            i + 1
        );
    }
}
fn trial(mask: usize, n: usize, steps: usize) -> k::Reply {
    setup(mask);
    for i in 0..n {
        add(i, 13 - i);
    }
    k::save().result().unwrap();
    k::graph(p::FIXED, 12, steps, 0, k::ANY, 42)
        .result()
        .unwrap()
}
fn drain(n: usize) {
    assert_eq!(k::commit().result().unwrap().a, n);
    for _ in 0..n {
        assert_eq!(k::take().result().unwrap().b, 42);
    }
    assert_eq!(k::take().code, err::NOENT);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let all = core::array::from_fn::<_, 6, _>(learn);
    combine(&all[..2]);
    let no = trial(2 | 256, 2, 60);
    let result = info(d::LAST, 0);
    assert_eq!((result.a, result.d, result.f), (d::INCONCLUSIVE, 2, 0));
    assert_eq!((no.a, no.b, no.c), (g::RECOVERED, 4, 4));
    assert_eq!(info(d::TRIAL, 3).a, d::CONTROL);
    let check = info(d::DETAIL, 3);
    assert_eq!(
        (check.b, check.c, check.e, check.f),
        (0, 42, 0, stop::FINISHED)
    );
    assert_eq!(rule(r::STATS, 0).a, 2);
    drain(2);

    let short = trial(2, 2, 1);
    assert_eq!(
        (short.a, info(d::LAST, 0).a, rule(r::STATS, 0).a),
        (g::EXHAUSTED, d::INCONCLUSIVE, 2)
    );
    drain(0);

    combine(&all[..4]);
    let both = trial(10, 4, 60);
    let two = info(d::LAST, 0);
    assert_eq!(
        (two.a, two.c, two.d, two.f.count_ones()),
        (d::RETIRED, 15, 4, 2)
    );
    assert_eq!((both.b, both.c, rule(r::STATS, 0).a), (8, 8, 2));
    for i in 5..=7 {
        assert_eq!((info(d::TRIAL, i).a, info(d::DETAIL, i).e), (d::CONTROL, 1));
    }
    for i in 0..2 {
        assert_eq!(rule(r::READ, i).d >> 8, (1 - i) * 16);
    }
    drain(4);
    let warm = trial(10, 4, 60);
    assert_eq!(
        (warm.a, warm.c, info(d::LAST, 0).a),
        (g::CLEAN, 1, d::APPLIED)
    );
    drain(4);

    combine(&all);
    let complex = trial(42, 6, 60);
    let info_limit = info(d::LAST, 0);
    assert_eq!((info_limit.a, info_limit.d, info_limit.f), (d::LIMIT, 0, 0));
    assert_eq!(
        (complex.c, info(d::TRIAL, 1).a, rule(r::STATS, 0).a),
        (1, d::PLAIN, 6)
    );
    drain(6);
    setup(3);
    add(0, 1);
    add(1, 2);
    let empty = k::graph(p::FIXED, 77, 60, 0, k::ANY, 42).result().unwrap();
    assert_eq!((info(d::LAST, 0).a, empty.c), (d::EMPTY, 1));
    assert_eq!(k::graph_info(d::EDGE, 1).code, err::NOENT);
    drain(2);
    k::println!(
        "SPLIT PASS | decoy=kept budget=kept double=resolved triple=limited receipts=ok harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
