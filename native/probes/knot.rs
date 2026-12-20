//! Three genuine INFER observations form a ring. The controller changes
//! the initial data, never requests a specific exclusion or trial order.
#![no_std]
#![no_main]
use lk::{self as k, err, event, graph as g, guard, policy as p, rule as r, stop};
#[path = "common/rules.rs"]
mod rules;
const PHASE: usize = 19;
const COUNT: usize = 3;
fn prev(i: usize) -> usize {
    (i + COUNT - 1) % COUNT
}
fn cell(i: usize) -> *mut usize {
    (k::SHARED + 8 * i) as *mut usize
}
extern "C" fn seed(mask: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    for i in 0..COUNT {
        if mask & (1 << i) != 0 {
            unsafe {
                core::ptr::write_volatile(cell(i), 42);
            }
        }
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn link(role: usize, tid: usize) -> ! {
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(cell(prev(role))) };
    if value != 42 {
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
    start(1 << prev(writer));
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
fn experiment(harts: usize, mask: usize, want: usize, local: bool) {
    start(mask);
    let mut ids = [0; 3];
    for role in layout(harts) {
        ids[role] = spawn(role, (role + 1) * 3 + harts);
    }
    let root = k::head().a;
    let mark = if local {
        k::save().result().unwrap().a
    } else {
        0
    };
    let before = k::digest(1).result().unwrap();
    let out = k::graph(p::FIXED, PHASE, g::MAX_STEPS, 0, k::ANY, 42)
        .result()
        .unwrap();
    let details = gi(g::LAST, 0);
    let mut removed = 0;
    for i in 1..=details.b {
        let edge = gi(g::EDGE, i);
        let role = (edge.c - k::SHARED) / 8;
        assert_eq!(
            (edge.a, edge.b, edge.d),
            (ids[role], ids[(role + 1) % 3], 8)
        );
        assert_ne!(gi(g::ENTRY, i).a, 0);
        if details.f & k::mask(i) != 0 {
            removed |= 1 << role;
        }
    }
    k::println!("LKGRAPH seed={} a={} b={} c={} status={} edges={} cycle={} cuts={} selected={} retired={} removed={} left={} attempts={} winner={} steps={} harts={}",
        mask,ids[0],ids[1],ids[2],details.a,details.b,details.c,details.d,details.e,details.f,removed,stat().a,out.c,out.b,out.e,harts);
    let mut controls = 0;
    for i in 1..=out.c {
        let trial = gi(g::TRIAL, i);
        let proof = gi(g::DETAIL, i);
        let result = k::attempt(i, 0).result().unwrap();
        let path = k::attempt(i, 1).result().unwrap();
        assert_eq!(k::attempt(i, 2).a, trial.a);
        assert_eq!(proof.f, result.a);
        if result.e > 0 {
            assert_eq!(k::trace(path.b, 0).b, root);
        }
        if trial.a == g::CONTROL {
            controls += 1;
            assert_eq!(
                (proof.b, proof.c, proof.e, result.a),
                (0, 42, 1, stop::FAULT)
            );
            assert!(proof.a < i && proof.d >= path.b && proof.d <= path.c);
        }
        if matches!(trial.a, g::CONTROL | g::EXPERIMENT) {
            assert_ne!(out.b, i);
        }
        k::println!("LKARM index={} kind={} cut={} verified={} reversed={} target={} redirects={} stop={} from={} old={} good={} proved={}",
            i,trial.a,trial.b,trial.c,trial.d,trial.e,trial.f,result.a,proof.a,proof.b,proof.c,proof.e);
    }
    assert_eq!(details.a, want);
    let cycle = want != g::APPLIED;
    if cycle {
        assert_eq!((details.b, details.c, details.d), (3, 7, 3));
        for id in ids {
            assert_eq!(gi(g::NODE, id).b, 14);
        }
    }
    if want == g::RETIRED {
        assert_eq!(
            (out.a, out.c, controls, removed, stat().a),
            (guard::RECOVERED, 6, 2, mask, 2)
        );
        assert_eq!(details.e, details.f);
        assert_eq!(gi(g::TRIAL, out.b).a, g::CONFIRM);
    } else {
        assert_eq!((details.f, controls), (0, 0));
    }
    if want == g::INCONCLUSIVE {
        assert_eq!((out.a, out.b, stat().a), (guard::EXHAUSTED, 0, 3));
        assert_eq!(k::head().a, root);
        let after = k::digest(1).result().unwrap();
        assert_eq!((before.a, before.b), (after.a, after.b));
        assert_eq!(k::commit().a, 0);
        return;
    }
    if want == g::AMBIGUOUS {
        assert_eq!((out.c, out.b, stat().a), (4, 4, 3));
        assert_eq!(gi(g::TRIAL, 4).a, g::CONFIRM);
    } else {
        let start = (mask.trailing_zeros() as usize + 1) % 3;
        let end = prev(start);
        let middle = prev(end);
        assert_eq!(gi(g::NODE, ids[start]).f, 0);
        assert_eq!(gi(g::NODE, ids[middle]).f, k::mask(ids[start]));
        assert_eq!(
            gi(g::NODE, ids[end]).f,
            k::mask(ids[start]) | k::mask(ids[middle])
        );
        if want == g::APPLIED {
            assert_eq!(
                (out.a, out.b, out.c, details.b, details.c),
                (guard::CLEAN, 1, 1, 2, 0)
            );
            assert_eq!(gi(g::TRIAL, 1).c, 3);
        }
    }
    let win = k::attempt(out.b, 1);
    if out.a == guard::RECOVERED {
        let row = k::trace(k::head().a, 0);
        assert_eq!((row.b, row.f), (win.c, event::RECOVER));
    } else {
        assert_eq!(k::head().a, win.c);
    }
    if local {
        k::discard(mark).result().unwrap();
    }
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 3);
    let mut seen = 0;
    let mut last = 0;
    for i in 0..3 {
        let msg = k::take().result().unwrap();
        let role = msg.b - 100;
        assert_eq!((msg.a, msg.c), (ids[role], ids[role]));
        if want != g::AMBIGUOUS {
            assert_eq!(role, (mask.trailing_zeros() as usize + 1 + i) % 3);
        }
        if i > 0 {
            assert_eq!(msg.f, last + 1);
        }
        last = msg.f;
        seen |= 1 << role;
    }
    assert_eq!(seen, 7);
    assert_eq!(k::take().code, err::NOENT);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::GRAPH, 0);
    if k::input(0).a != 0 {
        rules::import();
        match stat().a {
            0 => {
                for w in [0, 1, 2] {
                    learn(w);
                }
                experiment(harts, 7, g::AMBIGUOUS, false);
            }
            3 => experiment(harts, 4, g::RETIRED, false),
            2 => experiment(harts, 4, g::APPLIED, false),
            _ => panic!("use a separate file for this workload"),
        }
        rules::export();
    } else {
        learn(0);
        learn(1);
        experiment(harts, 4, g::APPLIED, false);
        learn(2);
        experiment(harts, 7, g::AMBIGUOUS, false);
        experiment(harts, 0, g::INCONCLUSIVE, true);
        for old in [2, 0, 1] {
            experiment(harts, 1 << old, g::RETIRED, true);
            experiment(5 - harts, 1 << old, g::APPLIED, false);
            learn(old);
        }
    }
    k::println!("KNOT PASS | graph=ok harts={}", harts);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
