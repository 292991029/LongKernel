//! Reuse the pair workload from native/probes/split.rs. Three independent
//! cycles exceed the cold cut budget. Learn each pair, then compose all.
//! python kernel.py run docs/examples/conditional_pairs_110.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
#![no_std]
#![no_main]
use lk::{self as k, condition as c, err, graph as d, guard as g, policy as p, rule as r, stop};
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
fn cond(action: usize) -> k::Reply {
    k::condition(action, 0, 0, 0, 0, 0).result().unwrap()
}
fn phase(first: usize, count: usize, init: usize, rev: bool, policy: usize) -> k::Reply {
    setup(init);
    for i in 0..count {
        add(first + if rev { count - i - 1 } else { i }, 1 + i);
    }
    let out = k::context(policy, 12, c::MAX_STEPS, 0, k::ANY, 42)
        .result()
        .unwrap();
    assert_eq!(info(d::LAST, 0).f, 0);
    assert_eq!(rule(r::STATS, 0).a, 6);
    out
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
    combine(&all);
    // A direct three-edge cut is beyond the cold search budget.
    let cold = phase(0, 6, 21, false, p::FIXED);
    assert_eq!(
        (info(d::LAST, 0).a, cold.c, cond(c::STATS).a),
        (d::LIMIT, 1, 0)
    );
    drain(6);
    phase(0, 2, 2 | 256, false, p::FIXED);
    assert_eq!((info(d::LAST, 0).a, cond(c::STATS).a), (d::INCONCLUSIVE, 0));
    drain(2);
    // Learn both directions of each two-cycle independently.
    for i in 0..6 {
        let out = phase(i & !1, 2, 1 << i, i % 2 == 0, p::FIXED);
        assert_eq!(
            (out.c, info(d::LAST, 0).a, cond(c::STATS).a),
            (4, d::CLASSIFIED, 2 * (i + 1))
        );
        drain(2);
    }
    // No previous training run ever contained all three pairs.
    for policy in [p::FIXED, p::PI, p::RR, p::EDF] {
        for choice in 0..8 {
            let mut mask = 0;
            for i in 0..3 {
                mask |= 1 << (2 * i + ((choice >> i) & 1));
            }
            let out = phase(0, 6, mask, (choice + harts) % 2 == 0, policy);
            let ctx = cond(c::LAST);
            let full = info(d::LAST, 0);
            assert_eq!((full.a, full.c, full.d, out.c), (d::APPLIED, 63, 0, 1));
            assert_eq!((ctx.a, ctx.b | ctx.c, ctx.c.count_ones()), (c::HIT, 63, 3));
            for j in 1..=6 {
                let edge = info(d::EDGE, j);
                let writer = (edge.c - k::SHARED) / 8;
                let free = mask & (1 << writer) != 0;
                assert_eq!(ctx.d & k::mask(j) != 0, free);
                assert_eq!(
                    info(d::NODE, edge.b).e,
                    if free { 0 } else { k::mask(edge.a) }
                );
            }
            drain(6);
        }
    }
    k::println!(
        "PAIRS PASS | rules=6 predicates=12 cycles=3 direct=32 harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
