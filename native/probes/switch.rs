//! Three workers see the same zero data and different byte-wide ready flags.
//! Only the workers know what the flags mean. No address or cut is sent to CONTEXT.
#![no_std]
#![no_main]
use lk::{self as k, condition as c, err, graph as g, guard, policy as p, rule as r, stop};
#[path = "common/conditions.rs"]
mod conditions;
const PHASE: usize = 20;
const COUNT: usize = 3;
fn prev(i: usize) -> usize {
    (i + COUNT - 1) % COUNT
}
fn cell(i: usize) -> *mut usize {
    (k::SHARED + 8 * i) as *mut usize
}
fn flag(i: usize) -> *mut u8 {
    (k::SHARED + 4095 + i) as *mut u8
}
extern "C" fn seed(mask: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    for i in 0..COUNT {
        unsafe {
            core::ptr::write_volatile(flag(i), ((mask >> i) & 1) as u8);
        }
        if mask & (8 << i) != 0 {
            unsafe {
                core::ptr::write_volatile(cell(i), 42);
            }
        }
    }
    // Unrelated memory in the same shared page changes on every layout.
    unsafe {
        core::ptr::write_volatile(cell(24), mask >> 8);
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn link(role: usize, tid: usize) -> ! {
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(cell(prev(role))) };
    let ready = unsafe { core::ptr::read_volatile(flag(role)) };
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
    start(8 << prev(writer));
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
    k::println!(
        "LKLEARN write={} read={} site={:#x} table={}",
        writer,
        (writer + 1) % COUNT,
        site.c,
        stat().a
    );
}
fn layout(harts: usize) -> [usize; 3] {
    match harts {
        1 => [2, 0, 1],
        2 => [1, 2, 0],
        3 => [2, 1, 0],
        _ => [0, 1, 2],
    }
}
fn query(action: usize, i: usize) -> k::Reply {
    k::condition(action, i, 0, 0, 0, 0).result().unwrap()
}
fn play(harts: usize, ready: usize) -> usize {
    start(ready | ((harts * 97 + ready * 5) << 8));
    let mut ids = [0; 3];
    for role in layout(harts) {
        ids[role] = spawn(role, 1 + (role + harts) % 3);
    }
    let saved = k::save().result().unwrap().a;
    let digest = k::digest(1).result().unwrap();
    let out = k::context(p::FIXED, PHASE, c::MAX_STEPS, 0, k::ANY, 42)
        .result()
        .unwrap();
    let view = query(c::LAST, 0);
    let last = gi(g::LAST, 0);
    assert_eq!((last.b, last.c, last.f, stat().a), (3, 7, 0, 3));
    let rows = query(c::STATS, 0).a;
    k::println!("LKCONTEXT flags={} route={} status={} required={} optional={} skipped={} need={} free={} conditions={} attempts={} winner={} a={} b={} c={} harts={}",
        ready,view.a,last.a,view.b,view.c,view.d,view.e,view.f,rows,out.c,out.b,ids[0],ids[1],ids[2],harts);
    for i in 1..=out.c {
        let t = gi(g::TRIAL, i);
        k::println!(
            "LKRUN step={} type={} cut={} verified={} reversed={} proved={}",
            i,
            t.a,
            t.b,
            t.c,
            t.d,
            gi(g::DETAIL, i).e
        );
        if matches!(t.a, g::CONTROL | g::EXPERIMENT) {
            assert_ne!(out.b, i);
        }
    }
    if ready == 0 {
        assert_eq!((out.a, last.a), (guard::EXHAUSTED, g::INCONCLUSIVE));
        let restored = k::digest(1).result().unwrap();
        assert_eq!((digest.a, digest.b), (restored.a, restored.b));
        k::discard(saved).result().unwrap();
        assert_eq!(k::commit().a, 0);
        return view.a;
    }
    let partial = view.a == c::DISCOVER && view.c != 0 && (view.b | view.c) != 7;
    let ambiguous = !partial && ready.count_ones() > 1 && view.a != c::HIT;
    if ambiguous {
        assert_eq!(
            (last.a, out.c, out.b, view.e, view.f),
            (g::AMBIGUOUS, 4, 4, 0, 0)
        );
    } else if partial {
        assert_eq!(last.a, g::CLASSIFIED);
        assert_eq!(view.b | view.c | view.e | view.f, 7);
        assert_eq!((view.c | view.f, view.f & view.c), (view.d, 0));
        assert_eq!(out.c, if view.f != 0 { 3 } else { 4 });
    } else if view.a == c::HIT {
        assert_eq!(
            (last.a, out.c, out.b, view.e, view.f),
            (g::APPLIED, 1, 1, 0, 0)
        );
        assert_eq!((view.b | view.c, view.c), (7, view.d));
    } else {
        let arms = 6 + usize::from(view.a == c::RETRY);
        assert_eq!((last.a, out.c, out.b), (g::CLASSIFIED, arms, arms));
        assert_eq!((view.e | view.f, view.f), (7, view.d));
    }
    for i in 1..=3 {
        let b = gi(g::EDGE, i);
        let writer = (b.c - k::SHARED) / 8;
        let reader = (writer + 1) % 3;
        let allow = ready & (1 << reader) != 0;
        assert_eq!((b.a, b.b), (ids[writer], ids[reader]));
        if ambiguous {
            if view.d & k::mask(i) != 0 {
                assert!(allow);
            }
            continue;
        }
        let matched = query(c::MATCH, i);
        let kind = if matched.b == 0 { matched.a } else { matched.b };
        assert_eq!(kind, if allow { c::OPTIONAL } else { c::REQUIRED });
        assert_eq!(
            (matched.c >> 8, matched.d, matched.e),
            (
                (((flag(reader) as usize) - k::SHARED) << 8) | 1,
                0,
                allow as usize
            )
        );
        assert_eq!(view.d & k::mask(i) != 0, allow);
        assert_eq!(gi(g::NODE, b.b).e, if allow { 0 } else { k::mask(b.a) });
    }
    k::discard(saved).result().unwrap();
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 3);
    let mut seen = 0;
    for _ in 0..3 {
        let msg = k::take().result().unwrap();
        let role = msg.b - 100;
        assert_eq!((msg.a, msg.c), (ids[role], ids[role]));
        assert_ne!((ready | (seen << 1) | (seen >> 2)) & (1 << role), 0);
        seen |= 1 << role;
    }
    assert_eq!(seen, 7);
    assert_eq!(k::take().code, err::NOENT);
    view.a
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::CONTEXT, 0);
    let profile = k::input(0).a != 0;
    if profile {
        conditions::import();
    }
    if stat().a == 0 {
        for w in 0..COUNT {
            learn(w);
        }
    }
    if profile {
        // Fixed fixtures keyed only by CPU layout. The host never computes the graph.
        let flags = [0, 2, 3, 1, 1][harts];
        play(harts, flags);
        conditions::export();
    } else {
        assert_eq!(play(harts, 3), c::DISCOVER);
        assert_eq!(query(c::STATS, 0).a, 0);
        assert_eq!(play(harts, 1), c::DISCOVER);
        // Only the B flag is new. Keep C -> A optional while comparing
        // the two orders of A -> B. Then flip A and retest just C -> A.
        assert_eq!(play(harts, 3), c::DISCOVER);
        assert_eq!(query(c::STATS, 0).a, 4);
        assert_eq!(play(5 - harts, 2), c::DISCOVER);
        assert_eq!(play(harts, 3), c::HIT);
        assert_eq!(play(harts, 4), c::DISCOVER);
        assert_eq!(query(c::STATS, 0).a, 6);
        for flags in [1, 2, 4, 3, 5, 6, 7] {
            assert_eq!(play(1 + (harts + flags) % 4, flags), c::HIT);
        }
        play(harts, 0);
        assert_eq!(query(c::STATS, 0).a, 6);
        assert_eq!(play(5 - harts, 1), c::HIT);
        // Poison only two matching labels. A bad direct order must be
        // rewound, and must not count as one of the competing experiments.
        for (reader, flag_value, wrong) in [(0, 1, c::REQUIRED), (1, 0, c::OPTIONAL)] {
            let at = (((flag(reader) as usize - k::SHARED) << 8) | 1) << 8;
            let writer = prev(reader);
            let index = (0..3)
                .find(|&i| k::rule(r::READ, i, 0, 0, 0, 0).d >> 8 == 8 * writer)
                .unwrap();
            assert_eq!(
                k::condition(c::PUT, index, at | wrong, 0, flag_value, 0)
                    .result()
                    .unwrap()
                    .a,
                6
            );
        }
        assert_eq!(play(harts, 1), c::RETRY);
        assert_eq!(play(5 - harts, 1), c::HIT);
        let a = k::rule(r::READ, 1, 0, 0, 0, 0).result().unwrap();
        k::rule(r::MERGE, a.a, a.b, a.c, a.d, a.e).result().unwrap();
        assert_eq!(play(harts, 2), c::HIT);
        k::rule(r::FORGET, 0, 0, 0, 0, 0).result().unwrap();
        assert_eq!(query(c::STATS, 0).a, 4);
        k::rule(r::CLEAR, 0, 0, 0, 0, 0).result().unwrap();
        assert_eq!(query(c::STATS, 0).a, 0);
    }
    k::println!("SWITCH PASS | harts={} rules=coexist", harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
