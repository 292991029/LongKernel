//! FULL is a read of queue capacity. Only successful requests change the queue.
//! Use --fail-write 15 for a disposable disk. The probe commits LBA 0.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use k::{event, reason, state};
use support::*;

extern "C" fn job(_: usize, id: usize) -> ! {
    let buf = [17u8; 512];
    let addr = buf.as_ptr() as usize;
    let value = match id {
        1 => {
            put(0, 99);
            k::exit(1)
        }
        2 => {
            assert_eq!(get(0), 0);
            for n in 1..=8 {
                assert_eq!(k::blk_write(0, addr).result().unwrap().a, n);
            }
            k::exit(2)
        }
        3 | 7 | 8 => {
            if id == 8 {
                assert_eq!(get(0), 0);
            }
            let r = k::blk_write(1, addr);
            if r.code == err::FULL {
                666
            } else {
                r.result().unwrap().a
            }
        }
        4 => 42,
        5 => {
            assert_eq!(k::blk_write(16, addr).code, err::RANGE);
            assert_eq!(k::blk_write(1, 0).code, err::RANGE);
            55
        }
        _ => k::blk_flush().result().unwrap().a,
    };
    k::emit(value, id).result().unwrap();
    k::exit(value)
}

fn setup() {
    for _ in 1..=8 {
        k::spawn(job, 0, 1, 0, true).result().unwrap();
    }
}
fn main_run(tasks: &[usize]) {
    for &tid in tasks {
        k::start(tid).result().unwrap();
    }
    assert_eq!(k::finish(p::FIXED).result().unwrap().a, stop::BLOCKED);
}
fn source(tasks: &[usize]) -> usize {
    let id = fork(0);
    for &tid in tasks {
        start(id, tid);
        assert_eq!(run(id).a, stop::BLOCKED);
    }
    id
}
fn failure(tid: usize) -> usize {
    (0..report(m::CUT, 0, 0).a)
        .find(|&i| {
            let row = report(m::PIECE, 0, i);
            row.b == tid && row.c == event::OTHER
        })
        .unwrap()
}
fn local_and_partial() {
    setup();
    let mark = k::save().result().unwrap().a;
    main_run(&[2, 3, 4, 5]);
    assert_eq!((k::task(3).c, k::disk_info().d), (666, 8));
    let cause = k::cause(mark, 2, 3).result().unwrap();
    assert_eq!((cause.a, cause.d, cause.e), (reason::DISK, 1, 0));
    assert_eq!(k::cause(mark, 2, 5).a, 0);
    assert_eq!(k::affected(mark, 2).a, 6);
    assert_eq!(k::restore(mark, 2).result().unwrap().a, 6);
    assert_eq!((k::task(3).a, k::disk_info().d), (state::PARKED, 0));
    main_run(&[3]);
    assert_eq!((k::task(3).c, k::disk_info().d), (1, 1));
    k::restore(mark, 0).result().unwrap();

    let id = source(&[2, 3, 4, 5]);
    main_run(&[1]);
    let before = main_image();
    let plan = join(id, 0, m::PARTIAL);
    assert_eq!((plan.a, plan.c, plan.d), (m::READY, 24, 2));
    let i = failure(3);
    let link = report(m::LINK, 0, i);
    assert_eq!(
        (report(m::PIECE, 0, i).a, link.b),
        (m::DEPENDENT, m::FLOW_QUEUE)
    );
    assert_eq!(report(m::PIECE, 0, link.d).b, 2);
    assert_eq!(report(m::DETAIL, 0, i).d, 0);
    assert_eq!(main_image(), before);
    let apply = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((apply.a, apply.c, apply.d), (m::APPLIED, 24, 2));
    assert_eq!((k::disk_info().c, k::disk_info().d), (0, 0));
    post(&[42, 55]);
}

fn inherited() {
    setup();
    main_run(&[2]);
    let a = isolated(0, 3);
    let b = isolated(0, 7);
    for flags in [0, m::PARTIAL] {
        let both = join(a, b, flags);
        assert_eq!((both.a, both.c, both.d), (m::READY, 68, 2));
    }
    let invalid = isolated(0, 5);
    main_run(&[6]);
    for flags in [0, m::PARTIAL] {
        let old = join(a, 0, flags | m::APPLY);
        assert_eq!((old.a, old.e & m::QUEUE), (m::CONFLICT, m::QUEUE));
        if flags == m::PARTIAL {
            let p = report(m::PIECE, 0, failure(3));
            assert_eq!((p.a, p.f), (m::DIRECT, m::QUEUE));
        }
        assert_eq!(join(invalid, 0, flags).a, m::READY);
    }
    assert_eq!(join(invalid, 0, m::APPLY).c, 16);
    assert_eq!((k::disk_info().c, k::disk_info().d), (1, 0));
    post(&[8, 55]);
}

fn rejected_observer() {
    setup();
    main_run(&[2]);
    let id = source(&[8, 6]);
    main_run(&[1]);
    // Removing the failed request does not remove any item from the queue.
    let plan = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((plan.a, plan.c, plan.d), (m::APPLIED, 32, 1));
    assert_eq!((k::disk_info().c, k::disk_info().d), (1, 0));
    post(&[8]);
}

extern "C" fn holder(_: usize, id: usize) -> ! {
    if id == 1 {
        for lock in 0..8 {
            k::lock(lock).result().unwrap();
        }
        let buf: [u8; 512] = core::array::from_fn(|i| (i ^ (i >> 8)) as u8);
        k::blk_write(7, buf.as_ptr() as usize).result().unwrap();
        // EXIT releases all eight locks, waking the seven waiting tasks.
    } else {
        k::lock(id - 1).result().unwrap();
        k::unlock(id - 1).result().unwrap();
        let mut buf = [0u8; 512];
        k::blk_read(7, buf.as_mut_ptr() as usize).result().unwrap();
        assert!(buf
            .iter()
            .enumerate()
            .all(|(i, &v)| v == (i ^ (i >> 8)) as u8));
    }
    k::exit(id)
}

fn write_then_handoff() {
    for _ in 0..8 {
        k::spawn(holder, 0, 1, 0, false).result().unwrap();
    }
    for _ in 0..8 {
        assert_eq!(k::advance(1, 128).c, event::LOCK);
    }
    for id in 2..=8 {
        assert_eq!(k::advance(id, 128).c, event::WAIT);
    }
    let mark = k::save().result().unwrap().a;
    assert_eq!(
        k::run(p::FIXED, event::EXIT, 1, k::ANY, 128, 0).a,
        stop::EVENT
    );
    let direct = k::digest(0).result().unwrap();
    k::restore(mark, 0).result().unwrap();
    let id = fork(0);
    assert_eq!(
        k::branch_run(id, p::FIXED, event::EXIT, 1, k::ANY, 128).a,
        stop::EVENT
    );
    let plan = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((plan.a, plan.c, k::disk_info().d), (m::APPLIED, 255, 1));
    let actual = k::digest(0).result().unwrap();
    assert_eq!((actual.a, actual.b), (direct.a, direct.b));
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    for id in 2..=8 {
        assert_eq!(k::task(id).c, id);
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    local_and_partial();
    assert_eq!(k::reset().a, base);
    inherited();
    assert_eq!(k::reset().a, base);
    rejected_observer();
    assert_eq!(k::reset().a, base);
    write_then_handoff();
    assert_eq!(k::reset().a, base);
    k::println!(
        "SLICE QUEUE PASS | full=666 retry=1 independent=42,55 observers=2 flush=8 locks=8"
    );
    k::exit(0)
}
