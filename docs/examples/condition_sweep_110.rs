//! Independent SDK exercise. Seven cold starts supply 28 distinct local
//! three-field conditions. Recombine them into 127 nonempty ready sets.
//! python kernel.py run docs/examples/condition_sweep_110.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
#![no_std]
#![no_main]
use lk::{self as k, condition as c, err, graph as g, guard, policy as p, rule as r, stop};
const PHASE: usize = 20;
const COUNT: usize = 7;
fn prev(i: usize) -> usize {
    (i + COUNT - 1) % COUNT
}
fn cell(i: usize) -> *mut usize {
    (k::SHARED + 8 * i) as *mut usize
}
fn low(i: usize) -> *mut u8 {
    (k::SHARED + 96 + i) as *mut u8
}
fn high(i: usize) -> *mut u8 {
    (k::SHARED + 8191 - i) as *mut u8
}
extern "C" fn seed(mask: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    for i in 0..COUNT {
        unsafe {
            core::ptr::write_volatile(low(i), ((mask >> i) & 1) as u8);
            core::ptr::write_volatile(high(i), ((mask >> (8 + i)) & 1) as u8);
        }
        if mask & (1 << (16 + i)) != 0 {
            unsafe {
                core::ptr::write_volatile(cell(i), 42);
            }
        }
    }
    // Unrelated memory in the same shared page changes on every layout.
    unsafe {
        core::ptr::write_volatile(cell(24), mask >> 24);
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn link(role: usize, tid: usize) -> ! {
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(cell(prev(role))) };
    // Read in reverse address order. Neither byte suffices on its own.
    let hi = unsafe { core::ptr::read_volatile(high(role)) };
    let lo = unsafe { core::ptr::read_volatile(low(role)) };
    let ready = hi & lo;
    if value != 42 && ready == 0 {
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
    start(1 << (16 + prev(writer)));
    let reader = spawn((writer + 1) % COUNT, 9);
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

const ALL: usize = (1 << COUNT) - 1;
fn cond(action: usize, i: usize) -> k::Reply {
    k::condition(action, i, 0, 0, 0, 0).result().unwrap()
}
fn exercise(ready: usize, phase: usize, train: bool, policy: usize) -> usize {
    let mut bits = phase << 24;
    for i in 0..COUNT {
        let dist = (i + COUNT - phase % COUNT) % COUNT;
        let pair = if ready & (1 << i) != 0 {
            3
        } else if train {
            (dist - 1) % 3
        } else {
            (phase + 2 * i) % 3
        };
        bits |= (pair & 1) << i | (pair >> 1) << (8 + i);
    }
    start(bits);
    let mut ids = [0; COUNT];
    for i in 0..COUNT {
        let role = (phase + 3 * i) % COUNT;
        ids[role] = spawn(role, 1 + (phase * 3 + role) % COUNT);
    }
    let base = k::head().a;
    let out = k::context(policy, PHASE, c::MAX_STEPS, 0, k::ANY, 42)
        .result()
        .unwrap();
    let view = cond(c::LAST, 0);
    let report = gi(g::LAST, 0);
    assert_eq!(
        (report.b, report.c, report.f, stat().a),
        (COUNT, ALL, 0, COUNT)
    );
    if ready == 0 {
        assert_eq!(
            (out.a, report.a, k::head().a),
            (guard::EXHAUSTED, g::INCONCLUSIVE, base)
        );
        assert_eq!(k::commit().a, 0);
        return 0;
    }
    if train {
        assert_eq!((report.a, view.a, out.c), (g::CLASSIFIED, c::DISCOVER, 14));
        assert_eq!((view.e | view.f, view.f.count_ones()), (ALL, 1));
    } else {
        assert_eq!((report.a, view.a, out.c), (g::APPLIED, c::HIT, 1));
        assert_eq!(
            (view.b | view.c, view.c, view.e, view.f),
            (ALL, view.d, 0, 0)
        );
    }
    for j in 1..=COUNT {
        let edge = gi(g::EDGE, j);
        let writer = (edge.c - k::SHARED) / 8;
        let reader = (writer + 1) % COUNT;
        let free = ready & (1 << reader) != 0;
        assert_eq!(view.d & k::mask(j) != 0, free);
        let row = cond(c::MATCH, j);
        let tag = if free { c::OPTIONAL } else { c::REQUIRED };
        assert_eq!(
            row.c,
            tag | (((96 + reader) << 8) | 1) << 8 | (((8191 - reader) << 8) | 1) << 32
        );
        assert_eq!(
            (row.d, row.e, row.f),
            (0, (bits >> reader) & 1, (bits >> (8 + reader)) & 1)
        );
        let mut dep = 0;
        let mut r = reader;
        while ready & (1 << r) == 0 {
            r = prev(r);
            dep |= k::mask(ids[r]);
        }
        assert_eq!(gi(g::NODE, ids[reader]).f, dep);
    }
    assert_eq!(k::commit().result().unwrap().a, COUNT);
    let mut seen = 0;
    for _ in 0..COUNT {
        let msg = k::take().result().unwrap();
        let role = msg.b - 100;
        assert_eq!((msg.a, msg.c), (ids[role], ids[role]));
        assert!(ready & (1 << role) != 0 || seen & (1 << prev(role)) != 0);
        seen |= 1 << role;
    }
    assert_eq!(seen, ALL);
    assert_eq!(k::take().code, err::NOENT);
    out.e
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    for i in 0..COUNT {
        learn(i);
    }
    for i in 0..COUNT {
        exercise(1 << i, i, true, p::FIXED);
    }
    assert_eq!(cond(c::STATS, 0).a, 28);
    exercise(0, 1, false, p::FIXED);
    for policy in [p::FIXED, p::PI, p::RR, p::EDF] {
        let mut steps = 0;
        for mask in 1..=ALL {
            steps += exercise(mask, mask + policy + harts, false, policy);
        }
        k::println!(
            "SETS policy={} count={} steps={} hits={}",
            policy,
            ALL,
            steps,
            cond(c::STATS, 0).d
        );
    }
    let stats = cond(c::STATS, 0);
    assert_eq!((stats.a, stats.d, stats.e), (28, 508, 0));
    k::println!(
        "CONDITION SWEEP PASS | predicates=28 graphs=508 receipts=3556 harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
