//! Sector and queue dependencies. Use --fail-write 2 on an empty disk.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

fn store(lba: usize, value: u8, flush: bool) {
    let buf = [value; 512];
    k::blk_write(lba, buf.as_ptr() as usize).result().unwrap();
    if flush {
        k::blk_flush().result().unwrap();
    }
}
fn read(lba: usize) -> u8 {
    let mut buf = [0; 512];
    k::blk_read(lba, buf.as_mut_ptr() as usize)
        .result()
        .unwrap();
    let n = buf[0];
    if buf.iter().any(|&v| v != n) {
        k::exit(222);
    }
    n
}
extern "C" fn io(mode: usize, id: usize) -> ! {
    let v = match (mode, id) {
        (0, 1) => {
            store(0, 99, true);
            99
        }
        (0, 2) => {
            store(0, 10, true);
            10
        }
        (0, 3) => {
            let n = read(0);
            store(1, n + 1, true);
            n
        }
        (0, 4) => read(1),
        (0, 5) => {
            store(2, 32, true);
            32
        }
        (0, 6) => read(2),
        (0, _) => {
            if read(0) != 99 || read(1) != 0 || read(2) != 32 {
                k::exit(201);
            }
            42
        }
        (1, 1) => read(3),
        (1, 2) => {
            store(3, 10, false);
            10
        }
        (1, 3) => {
            store(4, 11, false);
            11
        }
        (1, 4) => k::blk_flush().result().unwrap().a as u8,
        (1, 5) => {
            store(5, 42, true);
            42
        }
        _ => {
            if read(3) != 0 || read(4) != 0 {
                k::exit(202);
            }
            read(5)
        }
    };
    k::emit(v as usize, id).result().unwrap();
    k::exit(v as usize)
}
fn find(actor: usize, event: usize) -> usize {
    (0..report(m::CUT, 0, 0).a)
        .find(|&i| {
            let p = report(m::PIECE, 0, i);
            p.b == actor && p.c == event
        })
        .unwrap()
}
fn scenario(mode: usize, n: usize) {
    for _ in 1..=n {
        k::spawn(io, mode, 1, 0, true).result().unwrap();
    }
    let id = fork(0);
    for tid in 2..n {
        start(id, tid);
    }
    assert_eq!(run(id).a, stop::BLOCKED);
    let backup = fork(id);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let expected = if mode == 0 { 48 } else { 16 };
    let plan = join(id, 0, m::PARTIAL);
    assert_eq!((plan.a, plan.c), (m::READY, expected));
    assert_eq!(
        report(m::DETAIL, 0, find(2, k::event::BLK_WRITE)).d,
        if mode == 0 { 1 } else { 8 }
    );
    if mode == 0 {
        let flow = report(m::LINK, 0, find(4, k::event::BLK_READ));
        assert_eq!((flow.b, flow.c), (m::FLOW_DISK, 1));
    } else {
        let flow = report(m::LINK, 0, find(3, k::event::BLK_WRITE));
        assert_eq!(flow.b, m::FLOW_QUEUE);
    }
    let apply = join(id, 0, m::PARTIAL | m::APPLY);
    assert_eq!((apply.a, apply.c), (m::APPLIED, expected));
    assert_eq!(k::take().code, err::NOENT);
    if mode == 0 {
        assert_eq!((k::disk_info().c, k::disk_info().d), (5, 0));
        let before = main_image();
        assert_eq!(k::commit().code, err::STATE);
        assert_eq!(main_image(), before);
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(info(backup, b::DISK).a, 7);
    } else {
        assert_eq!((k::disk_info().c, k::disk_info().d), (32, 0));
    }
    let reply = k::commit().result().unwrap();
    assert_eq!(reply.d, if mode == 0 { 2 } else { 1 });
    stale(backup);
    let values: &[usize] = if mode == 0 { &[99, 32, 32] } else { &[0, 42] };
    for &v in values {
        assert_eq!(k::take().result().unwrap().b, v);
    }
    assert_eq!(k::take().code, err::NOENT);
    k::start(n).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(k::task(n).c, 42);
    post(&[42]);
}

#[path = "common/overlap.rs"]
mod overlap;
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    overlap::superseded(true);
    assert_eq!(k::reset().a, base);
    scenario(0, 7);
    assert_eq!(k::reset().a, base);
    scenario(1, 6);
    assert_eq!(k::reset().a, base);
    k::println!(
        "SLICE DISK PASS | persisted=0,2 retry=ok inherited=blocked fresh=42 overwritten=42"
    );
    k::exit(0)
}
