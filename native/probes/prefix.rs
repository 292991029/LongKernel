//! Retain a real RV64 continuation before a stale read and resume it twice.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use core::ptr::{addr_of_mut, read_volatile, write_volatile};
#[repr(align(4096))]
struct Bank([usize; 16 * 512]);
static mut BANK: Bank = Bank([0; 16 * 512]);

extern "C" fn worker(_: usize, id: usize) -> ! {
    match id {
        1 => {
            put(0, 99);
            k::emit(99, 1).result().unwrap();
            k::exit(99)
        }
        2 => {
            let base = unsafe { addr_of_mut!(BANK.0).cast::<usize>() };
            for i in 0..16 {
                unsafe {
                    write_volatile(base.add(512 * i + 7), 10 + i);
                }
            }
            put(1, 10);
            k::emit(10, id).result().unwrap();
            // The discarded suffix changes the very same private and
            // shared addresses. Reading the final branch image is wrong.
            if get(0) == 0 {
                for i in 0..16 {
                    unsafe {
                        write_volatile(base.add(512 * i + 7), 600 + i);
                    }
                }
                put(1, 66);
                k::emit(666, id).result().unwrap();
                k::exit(666)
            }
            for i in 0..16 {
                if unsafe { read_volatile(base.add(512 * i + 7)) } != 10 + i {
                    k::exit(123);
                }
            }
            let v = get(1) as usize + get(2) as usize;
            k::emit(v, id).result().unwrap();
            k::exit(v)
        }
        3 => {
            let v = get(1) + 22;
            put(2, v);
            k::emit(v as usize, id).result().unwrap();
            k::exit(v as usize)
        }
        4 => {
            let v = get(1) as usize;
            k::emit(v, id).result().unwrap();
            k::exit(v)
        }
        _ => k::exit(0),
    }
}

// Exhaust private post-images without exhausting the dispatch journal.
// A consumer of the missing suffix must be cut, even though the producer
// proceeds to completion on its own branch.
extern "C" fn heavy(rounds: usize, tid: usize) -> ! {
    let value = match tid {
        1 => {
            k::emit(10, 1).result().unwrap();
            let base = unsafe { addr_of_mut!(BANK.0).cast::<usize>() };
            for n in 1..=rounds {
                for i in (0..16 * 512).step_by(8) {
                    unsafe {
                        write_volatile(base.add(i), n);
                    }
                }
                k::yield_now();
            }
            put(300, 66);
            666
        }
        2 => get(300) as usize,
        3 => 42,
        _ => k::exit(get(300) as usize),
    };
    k::emit(value, tid).result().unwrap();
    k::exit(value)
}
fn pressure() {
    let limit = report(m::PARTIAL_LIMITS, 0, 0);
    let rounds = limit.c * limit.e / (16 * 4096) + 3;
    for _ in 0..4 {
        k::spawn(heavy, rounds, 1, 0, true).result().unwrap();
    }
    let s = fork(0);
    for t in [3, 1, 2] {
        start(s, t);
        assert_eq!(run(s).a, stop::BLOCKED);
    }
    assert_eq!(k::branch_info(s, b::TASK, 1, 0).c, 666);
    assert_eq!(k::branch_info(s, b::TASK, 2, 0).c, 66);
    let before = main_image();
    let preview = join(s, 0, m::PARTIAL);
    assert_eq!(main_image(), before);
    assert_eq!((preview.a, preview.c, preview.d), (m::READY, 5, 2));
    assert_ne!(preview.e & m::HISTORY, 0);
    let apply = join(s, 0, m::PARTIAL | m::APPLY);
    assert_eq!((apply.a, apply.c, apply.d), (m::APPLIED, 5, 2));
    let cut = report(m::CUT, 0, 0);
    assert_eq!(cut.c, 1);
    let i = (0..cut.a)
        .find(|&i| {
            let piece = report(m::PIECE, 0, i);
            piece.b == 2 && piece.c == k::event::EMIT
        })
        .unwrap();
    let link = report(m::LINK, 0, origin(i));
    assert_eq!((link.b, link.c), (m::FLOW_MEMORY, k::SHARED + 300));
    assert_ne!(link.e & m::HISTORY, 0);
    assert_eq!(k::task(1).a, k::state::READY);
    assert_eq!(k::task(2).a, k::state::PARKED);
    assert_eq!(k::task(3).c, 42);
    k::start(4).result().unwrap();
    assert_eq!(k::advance(4, 128).c, k::event::EXIT);
    assert_eq!(k::task(4).c, 0);
    post(&[42, 10]);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..4 {
        k::spawn(worker, 0, 1, 0, true).result().unwrap();
    }
    let initial = k::save().result().unwrap().a;
    let branch = fork(0);
    start(branch, 2);
    assert_eq!(step(branch, 2).c, k::event::EMIT);
    let pc = k::branch_info(branch, b::REG, 2, 32).result().unwrap().a;
    let prefix = fork(branch);
    start(branch, 3);
    assert_eq!(step(branch, 3).c, k::event::EMIT);
    assert_eq!(step(branch, 3).c, k::event::EXIT);
    assert_eq!(step(branch, 2).c, k::event::EMIT);
    assert_eq!(step(branch, 2).c, k::event::EXIT);
    start(branch, 4);
    assert_eq!(run(branch).a, stop::BLOCKED);
    let copy = fork(branch);
    assert_eq!(k::branch_info(branch, b::TASK, 2, 0).c, 666);
    assert_eq!(k::branch_info(branch, b::TASK, 4, 0).c, 66);
    k::start(1).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(join(branch, 0, m::SERIAL).a, m::CONFLICT);
    let result = join(branch, 0, m::PARTIAL | m::APPLY | m::SERIAL);
    assert_eq!((result.a, result.c, result.d), (m::APPLIED, 6, 2));
    let cut = report(m::CUT, 0, 0);
    assert_eq!(cut.b & cut.c, 2);
    assert_eq!(report(m::TOTAL, 0, 0).f, 2);
    assert_eq!(k::reg(2, 32).a, pc);
    assert_eq!(k::task(2).a, k::state::READY);
    assert_eq!(k::task(3).c, 32);
    assert_eq!(k::task(4).a, k::state::PARKED);
    assert_eq!(join(prefix, 0, m::PARTIAL).a, m::EMPTY);
    assert_eq!(
        join(copy, 0, m::PARTIAL | m::APPLY | m::SERIAL).a,
        m::CONFLICT
    );
    assert_eq!(k::take().code, err::NOENT);
    let chosen = k::save().result().unwrap().a;
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(2).c, 42);
    k::restore(initial, 0).result().unwrap();
    assert_eq!(join(copy, 0, m::PARTIAL).d, 4);
    k::restore(chosen, 0).result().unwrap();
    assert_eq!(k::reg(2, 32).a, pc);
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(2).c, 42);
    // A full rewind discards receipt 4 without reissuing its serial.
    assert_eq!(k::commit().result().unwrap().a, 4);
    for (serial, id, v) in [(1, 1, 99), (2, 2, 10), (3, 3, 32), (5, 2, 42)] {
        let msg = k::take().result().unwrap();
        assert_eq!((msg.f, msg.a, msg.b), (serial, id, v));
    }
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::reset().a, base);
    pressure();
    assert_eq!(k::reset().a, base);
    k::println!(
        "PREFIX PASS | gap=isolated private=16 pages old=666 suffix=discarded resume=42 receipts=99,10,32,42"
    );
    k::exit(0)
}
