//! Independent SDK test for a ring at the eight-task and eight-candidate limits.
//! Each pass rotates task IDs, priorities and the position of the obsolete edge.
//! python kernel.py run docs/examples/ring_sweep_19.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
#![no_std]
#![no_main]
use lk::{self as k, err, graph as g, guard, policy as p, rule as r, stop};
const PHASE: usize = 19;
const COUNT: usize = 8;
// Roles 0..7 form a ring. Roles 8..10 and 11..13 form two smaller
// rings in the separate boundary test, reusing the same shared page.
fn ring(i: usize) -> (usize, usize) {
    match i {
        0..=7 => (0, COUNT),
        8..=10 => (8, 3),
        _ => (11, 3),
    }
}
fn prev(i: usize) -> usize {
    let (base, n) = ring(i);
    base + (i - base + n - 1) % n
}
fn next(i: usize) -> usize {
    let (base, n) = ring(i);
    base + (i - base + 1) % n
}
fn cell(i: usize) -> *mut usize {
    (k::SHARED + 8 * (i % COUNT)) as *mut usize
}
extern "C" fn seed(mask: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    for i in 0..COUNT {
        // During training the missing input contains 7, never the default 0.
        unsafe {
            core::ptr::write_volatile(cell(i), if mask & (1 << i) != 0 { 42 } else { 7 });
        }
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn link(role: usize, tid: usize) -> ! {
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(cell(prev(role))) };
    // After RESET the eight slots are zero. Only the first role of each ring accepts 0.
    if !(value == 42 || (role == ring(role).0 && value == 0)) {
        k::emit(666, tid).result().unwrap();
        unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
    }
    unsafe {
        core::ptr::write_volatile(cell(role), 42);
    }
    k::emit(100 + role, tid).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(42)
}
fn start(mask: usize) {
    k::reset().result().unwrap();
    k::spawn(seed, mask, 1, 0, false).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
}
fn spawn(role: usize, pri: usize) -> usize {
    k::spawn(link, role, pri, pri * 17, false)
        .result()
        .unwrap()
        .a
}
fn stat() -> k::Reply {
    k::rule(r::STATS, 0, 0, 0, 0, 0).result().unwrap()
}
fn gi(action: usize, i: usize) -> k::Reply {
    k::graph_info(action, i).result().unwrap()
}
fn learn(writer: usize) {
    start(1 << (prev(writer) % COUNT));
    let reader = spawn(next(writer), 9);
    let writer_id = spawn(writer, 1);
    let out = k::infer(p::FIXED, PHASE, 60, 0, k::ANY, 42)
        .result()
        .unwrap();
    let evidence = k::rule(r::LAST, 0, 0, 0, 0, 0).result().unwrap();
    let site = k::rule(r::SITES, 0, 0, 0, 0, 0).result().unwrap();
    assert_eq!(
        (out.a, out.d, evidence.a),
        (guard::RECOVERED, stop::FAULT, r::LEARNED)
    );
    assert_eq!(
        (site.a, site.b, site.c),
        (writer_id, reader, cell(writer) as usize)
    );
    assert_eq!(k::attempt(evidence.e, 2).a, r::PROBE);
}

fn sweep(shift: usize) {
    k::rule(r::CLEAR, 0, 0, 0, 0, 0).result().unwrap();
    for i in 0..COUNT {
        learn((i + shift) % COUNT);
    }
    assert_eq!(stat().a, COUNT);
    k::reset().result().unwrap();
    let mut ids = [0; COUNT];
    for i in 0..COUNT {
        let role = (i + 3 * shift) % COUNT;
        ids[role] = spawn(role, 1 + (role + 5 * shift) % COUNT);
    }
    let out = k::graph(p::FIXED, PHASE, g::MAX_STEPS, 0, k::ANY, 42)
        .result()
        .unwrap();
    let info = gi(g::LAST, 0);
    k::println!(
        "SWEEP shift={} status={} cut={} arms={} steps={}",
        shift,
        info.a,
        info.f,
        out.c,
        out.e
    );
    assert_eq!((info.a, info.b, info.c, info.d), (g::RETIRED, 8, 255, 8));
    assert_eq!((info.e, info.f, stat().a), (1 << shift, 1 << shift, 7));
    assert_eq!((out.a, out.b, out.c), (guard::RECOVERED, 16, 16));
    let stale = gi(g::EDGE, shift + 1);
    assert_eq!((stale.a, stale.b), (ids[7], ids[0]));
    let mut tested = 0;
    let mut checked = 0;
    for i in 1..=8 {
        let arm = gi(g::TRIAL, i);
        assert_eq!((arm.a, arm.b), (g::EXPERIMENT, k::mask(i)));
        tested |= arm.b;
    }
    for i in 9..=15 {
        let proof = gi(g::DETAIL, i);
        assert_eq!(gi(g::TRIAL, i).a, g::CONTROL);
        assert_eq!(
            (proof.b, proof.c, proof.e, proof.f),
            (0, 42, 1, stop::FAULT)
        );
        checked |= k::mask(proof.a);
    }
    assert_eq!((tested, checked), (255, 255 ^ info.f));
    let real = gi(g::TRIAL, out.b);
    assert_eq!((real.a, real.c, real.d), (g::CONFIRM, checked, info.f));
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, COUNT);
    let mut ancestors = 0;
    for (role, id) in ids.into_iter().enumerate() {
        let node = gi(g::NODE, id);
        assert_eq!((node.b, node.f), (255, ancestors));
        ancestors |= k::mask(id);
        let msg = k::take().result().unwrap();
        assert_eq!((msg.a, msg.b, msg.c), (id, 100 + role, id));
    }
    assert_eq!(k::take().code, err::NOENT);
}
fn check_limits() {
    k::rule(r::CLEAR, 0, 0, 0, 0, 0).result().unwrap();
    for role in 8..14 {
        learn(role);
    }
    let run = || {
        k::graph(p::FIXED, PHASE, g::MAX_STEPS, 0, k::ANY, 42)
            .result()
            .unwrap()
    };
    // Two disjoint 3-cycles give nine minimum cuts. A partial ranking
    // could miss a winning cut. Execute only the caller's original plan.
    k::reset().result().unwrap();
    for role in 8..14 {
        spawn(role, 15 - role);
    }
    let over = run();
    let last = gi(g::LAST, 0);
    assert_eq!(
        (last.a, last.b, last.c, last.d, last.f),
        (g::LIMIT, 6, 63, 0, 0)
    );
    assert_eq!(
        (over.a, over.c, gi(g::TRIAL, 1).a),
        (guard::CLEAN, 1, g::PLAIN)
    );
    assert_eq!(k::commit().result().unwrap().a, 6);
    for role in 8..14 {
        assert_eq!(k::take().result().unwrap().b, 100 + role);
    }
    // Two identical writer roles. This call cannot bind an unambiguous edge.
    k::reset().result().unwrap();
    spawn(8, 3);
    spawn(8, 2);
    spawn(9, 1);
    let dupe = run();
    assert_eq!(
        (gi(g::LAST, 0).a, dupe.a, dupe.c),
        (g::EMPTY, guard::CLEAN, 1)
    );
    assert_eq!(k::commit().result().unwrap().a, 3);
    for _ in 0..3 {
        k::take().result().unwrap();
    }
    // The 9 -> 10 edge is real, but role 9 needs absent role 8. Both
    // the constrained and plain executions will fail. Preserve the table.
    k::reset().result().unwrap();
    spawn(9, 1);
    spawn(10, 2);
    let root = k::head().a;
    let fail = run();
    assert_eq!(
        (gi(g::LAST, 0).a, fail.a, fail.c),
        (g::REJECTED, guard::EXHAUSTED, 2)
    );
    assert_eq!(
        (gi(g::TRIAL, 1).a, gi(g::TRIAL, 2).a),
        (g::DIRECT, g::PLAIN)
    );
    assert_eq!((k::head().a, k::commit().a, stat().a), (root, 0, 6));
    k::println!("BOUNDARY PASS | nine=limited duplicate=unbound missing=restored rules=6");
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    for shift in 0..COUNT {
        sweep(shift);
    }
    check_limits();
    k::println!(
        "RING SWEEP PASS | harts={} graphs=8 candidates=64 controls=56 confirmations=8 messages=64",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
