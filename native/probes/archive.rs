//! Hold a point in a live branch, discard the original and reuse the same
//! evidence under three budgets. No controller-side replay or saved pages.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{derive as d, history as h};
use support::*;

static mut LOCAL: u8 = 0;
extern "C" fn worker(_: usize, tid: usize) -> ! {
    match tid {
        1 => put(0, 2),
        2 => {
            unsafe {
                core::ptr::write_volatile(&raw mut LOCAL, get(0) + 42);
            }
            k::yield_now();
            put(1, unsafe { core::ptr::read_volatile(&raw const LOCAL) });
        }
        3 => {
            k::emit(get(1) as usize, 3).result().unwrap();
        }
        _ => {
            k::emit(99, 4).result().unwrap();
        }
    }
    k::exit(tid)
}

fn read(id: usize, part: usize) -> k::Reply {
    k::history_info(id, part, 0).result().unwrap()
}
fn build(id: usize, steps: usize) -> k::Reply {
    k::history_derive(id, d::EMIT, 3, 1, steps, 2_000_000)
        .result()
        .unwrap()
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    assert_ne!(k::info(1).c & k::feature::HISTORY, 0);
    let base = k::memory().a;
    for _ in 1..=4 {
        k::spawn(worker, 0, 1, 0, true).result().unwrap();
    }
    let initial = k::memory().a;
    let s = fork(0);
    assert_eq!(
        k::history_create(s, 0, 0, 0, 0, h::MEASURE).code,
        err::STATE
    );
    for tid in [2, 3] {
        start(s, tid);
        run(s);
    }
    let image = info(s, b::DIGEST);
    let cost = k::history_create(s, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    assert_eq!((cost.d, cost.e), (6, 1));
    assert!(cost.a > 2 && cost.b > 0 && cost.c >= 4);
    let stats = read(0, h::STATS);
    for (rows, bytes) in [(cost.a - 1, cost.b), (cost.a, cost.b - 1)] {
        assert_eq!(k::history_create(s, rows, bytes, 3, 1, 0).code, err::RANGE);
        assert_eq!(read(0, h::STATS), stats);
    }
    let record = k::history_create(s, cost.a, cost.b, 2, 1, h::SUSPEND)
        .result()
        .unwrap();
    let id = record.a;
    assert_eq!(id, h::ID_BIT + 1);
    assert_eq!(
        (record.b, record.c, record.d, record.e, record.f),
        (h::PAUSED, s, cost.f, 4, 6)
    );
    assert_eq!(read(0, h::LIST), record);
    assert_eq!(k::history_info(s, h::STATUS, 0).code, err::NOENT);
    assert_eq!(k::branch_info(id, b::STATUS, 0, 0).code, err::NOENT);
    assert_eq!(k::branch_derive(id, d::PLAN, 0, 0, 0, 0).code, err::NOENT);
    let first = read(id, h::ROW);
    assert_eq!((first.a, first.b, first.c, first.d), (2, 0, 0, 2));
    assert_eq!(k::history_info(id, h::ROW, cost.a).code, err::NOENT);
    let detail = read(id, h::COST);
    assert_eq!((detail.a, detail.b, detail.c), (cost.a, cost.b, 3));
    assert!(detail.e > 0 && detail.f > 0);
    start(s, 4);
    run(s);
    assert!(k::memory().a > initial);
    ctl(s, b::DROP, 0);
    stale(s);
    assert_eq!(k::memory().a, initial);
    assert_eq!(info(0, b::STATS).a, 0);
    assert_eq!(read(id, h::COST), detail);
    assert_eq!(read(id, h::ROW), first);
    let other = isolated(0, 4);
    let before = main_image();
    let plan = k::history_derive(id, d::PLAN, 0, 0, 0, 0).result().unwrap();
    assert_eq!((plan.a, plan.c), (d::PLANNED, 6));
    assert_eq!(k::derive_info(d::REQUEST, 0).a, id);
    assert_eq!(
        k::history_derive(id, d::ALL, 0, 0, 1, 500_000).code,
        err::STATE
    );
    assert_eq!(main_image(), before);
    assert_eq!(read(id, h::USAGE).c, 0);
    assert_eq!(k::history_ctl(id, h::RESUME, 0, 0, 0, 0).b, h::READY);
    assert_eq!(
        k::history_derive(id, d::TASK, 5, 0, 0, 1000).code,
        err::NOENT
    );
    let same = k::history_derive(id, d::ALL, 0, 0, 0, 2_000_000)
        .result()
        .unwrap();
    assert_eq!((same.a, same.c, same.e, same.f), (d::BUILT, 6, 0, 0));
    let digest = info(same.b, b::DIGEST);
    assert_eq!((digest.a, digest.b, digest.e), (image.a, image.b, image.e));
    ctl(same.b, b::DROP, 0);
    ctl(other, b::DROP, 0);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let pages = k::memory().a;
    let refused = build(id, 128);
    assert_eq!(
        (refused.a, refused.b, refused.e, refused.f),
        (d::REFUSED, 0, 1, d::STEPS)
    );
    assert_eq!(k::derive_info(d::COST, 0).a, 1);
    assert_eq!(k::memory().a, pages);
    let bill = read(id, h::USAGE);
    assert_eq!(
        (bill.a, bill.b, bill.c, bill.d, bill.e),
        (cost.a, cost.b, 2, 1, 1)
    );
    assert_eq!(read(id, h::STATUS).b, h::LIMITED);
    assert_eq!(
        k::history_derive(id, d::ALL, 0, 0, 0, 1000).code,
        err::STATE
    );
    assert_eq!(k::history_derive(id, d::PLAN, 0, 0, 0, 0).a, d::PLANNED);
    for (uses, steps) in [(1, 128), (3, 0)] {
        assert_eq!(
            k::history_ctl(id, h::SET_LIMITS, cost.a, cost.b, uses, steps).code,
            err::RANGE
        );
    }
    assert_eq!(
        k::history_ctl(id, h::SET_LIMITS, cost.a, cost.b, 3, 128).b,
        h::READY
    );
    let out = build(id, 128);
    assert_eq!((out.a, out.c, out.f), (d::BUILT, 6, 0));
    assert_eq!(k::derive_info(d::WORK, 0).b, 6);
    let final_bill = read(id, h::USAGE);
    assert_eq!(
        (final_bill.c, final_bill.d, final_bill.e),
        (3, out.e + 1, 2)
    );
    assert_eq!(k::history_ctl(id, h::DROP, 0, 0, 0, 0).a, 0);
    assert_eq!(k::history_info(id, h::STATUS, 0).code, err::STALE);
    assert_eq!(k::history_derive(id, d::PLAN, 0, 0, 0, 0).code, err::STALE);
    assert_eq!(read(0, h::POOL).a, 0);
    ctl(out.b, b::ADOPT, 0);
    post(&[44]);
    assert_eq!(k::reset().a, base);
    k::println!("ARCHIVE PASS | rows={} bytes={} released_pages=all original=42 updated=44 attempts=3 real={} builds=2",cost.a,cost.b,final_bill.d);
    k::exit(0)
}
