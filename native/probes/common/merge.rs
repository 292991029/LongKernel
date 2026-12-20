//! Public ABI helpers shared by the branch merge experiments.
#![allow(dead_code)]
pub use lk::{self as k, branch as b, err, merge as m, policy as p, stop};
pub fn fork(parent: usize) -> usize {
    k::branch_create(parent, 4096, 3_000_000, 320, 64, 0)
        .result()
        .unwrap()
        .a
}
pub fn info(id: usize, part: usize) -> k::Reply {
    k::branch_info(id, part, 0, 0).result().unwrap()
}
pub fn ctl(id: usize, action: usize, param: usize) -> k::Reply {
    k::branch_ctl(id, action, param, 0, 0, 0).result().unwrap()
}
pub fn step(id: usize, task: usize) -> k::Reply {
    k::branch_run(id, p::ONCE, 0, task, k::ANY, 200)
        .result()
        .unwrap()
}
pub fn run(id: usize) -> k::Reply {
    k::branch_run(id, p::FIXED, 0, 0, k::ANY, 2048)
        .result()
        .unwrap()
}
pub fn start(id: usize, task: usize) {
    ctl(id, b::START, task);
}
pub fn isolated(parent: usize, tid: usize) -> usize {
    let id = fork(parent);
    start(id, tid);
    let r = run(id);
    assert!(matches!(r.a, stop::BLOCKED | stop::FINISHED));
    id
}
pub fn join(a: usize, b: usize, flags: usize) -> k::Reply {
    k::branch_merge(a, b, flags).result().unwrap()
}
pub fn report(part: usize, index: usize, other: usize) -> k::Reply {
    k::merge_info(part, index, other).result().unwrap()
}
// A timer can fall between the load, the store and the final ECALL.
// Walk only real same-task continuations. The first different edge and
// the root must still be exactly the ones expected by each experiment.
pub fn origin(mut row: usize) -> usize {
    let mut left = report(m::CUT, 0, 0).a;
    loop {
        let p = report(m::PIECE, 0, row);
        let link = report(m::LINK, 0, row);
        if link.b != m::FLOW_TASK {
            return row;
        }
        assert!(left > 0 && link.a < row);
        let prior = report(m::PIECE, 0, link.a);
        assert_eq!((p.a, prior.b, link.c), (m::DEPENDENT, p.b, p.b));
        assert_eq!(link.d, report(m::LINK, 0, link.a).d);
        left -= 1;
        row = link.a;
    }
}
pub fn row(index: usize) -> k::Reply {
    report(m::SOURCE, index, 0)
}
pub fn stale(id: usize) {
    assert_eq!(k::branch_info(id, b::STATUS, 0, 0).code, err::STALE);
}
pub fn main_image() -> [usize; 7] {
    let d = k::digest(1).result().unwrap();
    let h = k::head();
    [d.a, d.b, h.a, h.b, h.d, k::memory().a, info(0, b::STATS).a]
}
pub fn post(values: &[usize]) {
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, values.len());
    let mut last = 0;
    for &v in values {
        let out = k::take().result().unwrap();
        assert_eq!(out.b, v);
        assert!(last == 0 || out.f == last + 1);
        last = out.f;
    }
    assert_eq!(k::take().code, err::NOENT);
}
pub fn put(n: usize, v: u8) {
    unsafe {
        core::ptr::write_volatile((k::SHARED + n) as *mut u8, v);
    }
}
pub fn get(n: usize) -> u8 {
    unsafe { core::ptr::read_volatile((k::SHARED + n) as *const u8) }
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
