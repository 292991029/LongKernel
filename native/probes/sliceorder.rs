//! A read has a real producer even when it also overlaps a main-line write.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

extern "C" fn write_then_read(_: usize, tid: usize) -> ! {
    let v = match tid {
        1 => {
            put(0, 99);
            99
        }
        2 => get(7), // a read before the dropped store
        3 => {
            put(0, 10);
            put(7, 66);
            10
        }
        4 => get(0) + 1, // reads the lost 10, not the initial value
        5 => {
            put(7, 32);
            get(7)
        } // local overwrite before a read
        6 => get(7) + 10,
        _ => {
            if get(0) == 99 && get(7) == 32 {
                1
            } else {
                0
            }
        }
    };
    k::emit(v as usize, tid).result().unwrap();
    k::exit(v as usize)
}
fn emit_for(tid: usize) -> usize {
    (0..report(m::CUT, 0, 0).a)
        .find(|&i| {
            let p = report(m::PIECE, 0, i);
            p.b == tid && p.c == k::event::EMIT
        })
        .unwrap()
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..7 {
        k::spawn(write_then_read, 0, 1, 0, true).result().unwrap();
    }
    let id = fork(0);
    for tid in 2..=6 {
        start(id, tid);
    }
    run(id);
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let r = join(id, 0, m::PARTIAL | m::SERIAL | m::APPLY);
    assert_eq!((r.a, r.c, r.d), (m::APPLIED, 50, 3));
    let writer = origin(emit_for(3));
    let reader = origin(emit_for(4));
    assert_eq!(report(m::PIECE, 0, writer).a, m::DIRECT);
    assert_eq!(report(m::PIECE, 0, reader).a, m::DEPENDENT);
    let link = report(m::LINK, 0, reader);
    assert_eq!(
        (origin(link.a), link.b, link.c, link.d),
        (writer, m::FLOW_MEMORY, k::SHARED, writer)
    );
    assert_ne!(link.e & m::WRITE_WRITE, 0);
    for tid in [2, 5, 6] {
        assert_eq!(report(m::PIECE, 0, emit_for(tid)).a, m::KEPT);
    }
    k::start(7).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(k::task(7).c, 1);
    post(&[99, 0, 32, 42, 1]);
    assert_eq!(k::reset().a, base);
    k::println!("SLICE ORDER PASS | prior=0 writer=3 dependent=4 overwrite=32 sum=42");
    k::exit(0)
}
