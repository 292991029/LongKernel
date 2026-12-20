//! Recover the seven independent jobs and trace a three-task rejection.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn unit(_: usize, tid: usize) -> ! {
    put(tid - 1, tid as u8);
    k::emit(tid, 0).result().unwrap();
    k::exit(tid)
}

fn seven() {
    for _ in 1..=8 {
        k::spawn(unit, 0, 1, 0, true).result().unwrap();
    }
    let mark = k::save().result().unwrap().a;
    let batch = fork(0);
    for id in 1..=8 {
        start(batch, id);
    }
    assert_eq!(run(batch).a, stop::FINISHED);
    let sibling = fork(batch);
    k::start(1).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    let before = main_image();
    let usage = info(batch, b::USAGE);
    let whole = join(batch, 0, m::APPLY);
    assert_eq!(whole.a, m::CONFLICT);
    let plan = join(batch, 0, m::PARTIAL);
    assert_eq!((plan.a, plan.b, plan.c, plan.d), (m::READY, 1, 254, 7));
    assert_eq!(main_image(), before);
    assert_eq!(info(batch, b::USAGE), usage);
    let cut = report(m::CUT, 0, 0);
    assert_eq!((cut.b, cut.c), (254, 1));
    assert_eq!(k::take().code, err::NOENT);
    let mut ticks = 0;
    for i in 0..cut.a {
        let r = report(m::PIECE, 0, i);
        if r.a == m::KEPT {
            ticks += report(m::DETAIL, 0, i).e;
        } else {
            assert_eq!(r.b, 1);
        }
    }
    assert_eq!(report(m::PLAN, 0, 0).e, ticks);
    let applied = join(batch, 0, m::PARTIAL | m::APPLY);
    assert_eq!((applied.a, applied.c, applied.d), (m::APPLIED, 254, 7));
    assert_eq!(report(m::CUT, 0, 0), cut);
    assert_eq!(k::head().b, before[3] + ticks);
    stale(batch);
    assert_eq!(report(m::ORDER, 0, 0).f, applied.f);
    assert_eq!(k::trace(applied.f, 0).f, k::event::BRANCH_MERGE);
    assert_eq!(join(sibling, 0, m::PARTIAL | m::APPLY).a, m::CONFLICT);
    assert_eq!(row(0).c, 1);
    for tid in 1..=8 {
        assert_eq!(k::task(tid).c, tid);
    }
    let result = k::digest(0).result().unwrap();
    let merged = k::save().result().unwrap().a;
    k::restore(mark, 0).result().unwrap();
    for i in 1..=8 {
        k::start(i).result().unwrap();
    }
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    let direct = k::digest(0).result().unwrap();
    assert_eq!((result.a, result.b), (direct.a, direct.b));
    k::restore(merged, 0).result().unwrap();
    post(&[1, 2, 3, 4, 5, 6, 7, 8]);
}

extern "C" fn chain(_: usize, tid: usize) -> ! {
    let v = match tid {
        1 => {
            put(0, 99);
            99
        }
        2 => {
            let x = get(0) + 10;
            put(1, x);
            x
        }
        3 => {
            let x = get(1) + 1;
            put(2, x);
            x
        }
        4 => get(2) + 1,
        5 => {
            put(6, 32);
            32
        }
        6 => {
            put(1, 7);
            7
        }
        7 => get(1) + get(6) + 3,
        _ => {
            if get(0) != 99 || get(1) != 7 || get(2) != 0 {
                k::exit(123);
            }
            42
        }
    };
    k::emit(v as usize, tid).result().unwrap();
    k::exit(v as usize)
}

fn first_emit(actor: usize) -> usize {
    (0..report(m::CUT, 0, 0).a)
        .find(|&i| {
            let r = report(m::PIECE, 0, i);
            r.b == actor && r.c == k::event::EMIT
        })
        .unwrap()
}

fn cascade() {
    for _ in 1..=8 {
        k::spawn(chain, 0, 1, 0, true).result().unwrap();
    }
    let branch = fork(0);
    for tid in 2..=7 {
        start(branch, tid);
    }
    assert_eq!(run(branch).a, stop::BLOCKED);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let applied = join(branch, 0, m::PARTIAL | m::APPLY | m::SERIAL);
    assert_eq!((applied.a, applied.c, applied.d), (m::APPLIED, 112, 3));
    let a = origin(first_emit(2));
    let b = origin(first_emit(3));
    let c = origin(first_emit(4));
    assert_eq!(report(m::PIECE, 0, a).a, m::DIRECT);
    assert_eq!(report(m::DETAIL, 0, a).a, k::SHARED);
    for (idx, prev, off) in [(b, a, 1), (c, b, 2)] {
        assert_eq!(report(m::PIECE, 0, idx).a, m::DEPENDENT);
        let link = report(m::LINK, 0, idx);
        assert_eq!(
            (origin(link.a), link.b, link.c, link.d),
            (prev, m::FLOW_MEMORY, k::SHARED + off, a)
        );
        assert_ne!(link.e & m::STALE_READ, 0);
    }
    for tid in 2..=4 {
        assert_eq!(k::task(tid).a, k::state::PARKED);
    }
    for tid in 5..=7 {
        assert_eq!(k::task(tid).a, k::state::DONE);
    }
    assert_eq!(k::task(7).c, 42);
    k::start(8).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(8).c, 42);
    post(&[99, 32, 7, 42, 42]);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    assert_ne!(k::info(1).c & k::feature::PARTIAL_MERGE, 0);
    assert!(report(m::PARTIAL_LIMITS, 0, 0).a >= 64);
    seven();
    assert_eq!(k::reset().a, base);
    cascade();
    assert_eq!(k::reset().a, base);
    k::println!("SLICE PASS | keep=7/8 conflict=2 downstream=3,4 independent=5,6,7 readback=42");
    k::exit(0)
}
