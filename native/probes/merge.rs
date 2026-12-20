//! Two siblings keep their common prefix and independent progress made on
//! the main line. The two stores share a single 64-bit tracking word.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn producer(v: usize, id: usize) -> ! {
    if id == 1 {
        put(2, 7);
    }
    if id == 2 || id == 3 {
        if get(2) != 7 {
            k::exit(101);
        }
        k::lock(id).result().unwrap();
        put(id - 2, v as u8);
        k::unlock(id).result().unwrap();
    }
    k::emit(v, id).result().unwrap();
    k::exit(v)
}
extern "C" fn consumer(_: usize, id: usize) -> ! {
    let sum = get(0) as usize + get(1) as usize;
    if get(2) != 7 {
        k::exit(102);
    }
    k::emit(sum, id).result().unwrap();
    k::exit(sum)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::MERGE, 0);
    assert_eq!(k::merge_info(m::SUMMARY, 0, 0).code, err::NOENT);
    assert_eq!(join(0, 0, m::APPLY).a, m::EMPTY);
    let base = k::memory().a;
    for v in [7, 10, 32, 99] {
        k::spawn(producer, v, 1, 0, true).result().unwrap();
    }
    k::spawn(consumer, 0, 1, 0, true).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let root = isolated(0, 1);
    let prefix = info(root, b::USAGE).b;
    let a = isolated(root, 2);
    let b = isolated(root, 3);
    let spare = fork(root);
    ctl(root, b::DROP, 0);
    stale(root);
    let ah = info(a, b::HEAD).a;
    let bh = info(b, b::HEAD).a;
    let ticks = prefix + info(a, b::USAGE).b + info(b, b::USAGE).b;
    k::start(4).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    let before = main_image();
    let check = join(b, a, 0);
    assert_eq!(
        (check.a, check.b, check.c, check.d, check.e),
        (m::READY, 3, 7, 3, 0)
    );
    assert_eq!(before, main_image());
    assert_eq!((row(0).a, row(1).a), (a, b));
    assert_eq!((row(0).c, row(1).c), (3, 5));
    assert_eq!(report(m::PAIR, 0, 1).a, 0);
    assert_eq!(report(m::PLAN, 0, 0).e, ticks);
    let e = report(m::EFFECTS, 0, 0);
    assert_eq!((e.a, e.b, e.c), (1, 2, 1 << 2));
    assert_eq!(k::take().code, err::NOENT);
    let applied = join(a, b, m::APPLY);
    assert_eq!((applied.a, applied.b, applied.d), (m::APPLIED, 3, 3));
    stale(a);
    stale(b);
    assert_eq!(k::affected(mark, 1).code, err::STALE);
    assert_eq!(k::affected(mark, 0).result().unwrap().a, 31);
    assert_eq!(k::head().b, before[3] + ticks);
    let mut parent = before[2];
    for (i, (id, old_head, mask, n)) in [(a, ah, 3, 2), (b, bh, 4, 1)].into_iter().enumerate() {
        let r = report(m::ORDER, i, 0);
        assert_eq!((r.a, r.c, r.d), (id, mask, n));
        let t = k::trace(r.f, 0);
        let detail = k::trace(r.f, 1);
        assert_eq!(
            (t.b, t.f, detail.a, detail.b),
            (parent, k::event::BRANCH_MERGE, id, old_head)
        );
        assert_eq!(k::branch_info(0, b::OWNER, r.f, 0).a, id);
        parent = r.f;
    }
    assert_eq!(parent, applied.f);
    assert_eq!(join(spare, 0, m::APPLY).a, m::EMPTY);
    assert_eq!(info(spare, b::USAGE).f, 1);
    for (i, v) in [7, 10, 32, 99].into_iter().enumerate() {
        assert_eq!(k::task(i + 1).c, v);
    }
    k::start(5).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    assert_eq!(k::task(5).c, 42);
    post(&[99, 7, 10, 32, 42]);
    stale(spare);
    assert_eq!(k::reset().a, base);
    assert_eq!(k::merge_info(m::SUMMARY, 0, 0).code, err::NOENT);
    k::println!(
        "MERGE PASS | main=99 prefix=7 left=10 right=32 both=42 once=5 harts={}",
        harts
    );
    k::exit(0)
}
