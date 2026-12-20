//! Eight marks and the full 8192-byte shared mapping. Both a partial
//! import of seven workers and an eight-source import must reproduce a
//! direct execution, including all private pages, epochs and 64 messages.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use support::*;
#[repr(align(4096))]
struct Bank([usize; 16 * 512]);
static mut BANK: Bank = Bank([0; 16 * 512]);
extern "C" fn stripe(_: usize, id: usize) -> ! {
    for page in 0..16 {
        let v = id * 100 + page;
        unsafe {
            let ptr = addr_of_mut!(BANK.0).cast::<usize>().add(page * 512);
            write_volatile(ptr, v);
            if read_volatile(ptr) != v {
                k::exit(101);
            }
        }
    }
    for word in 0..1024 {
        put(word * 8 + id - 1, id as u8);
    }
    for i in 1..=8 {
        k::emit(10 * id + i, i).result().unwrap();
    }
    k::exit(id)
}

fn saturated(split: bool) -> usize {
    for _ in 0..8 {
        k::spawn(stripe, 0, 1, 0, true).result().unwrap();
    }
    let mut marks = [0; 8];
    for slot in &mut marks {
        *slot = k::save().result().unwrap().a;
    }
    let (mask, inputs, outputs) = if split {
        for id in 1..=8 {
            isolated(0, id);
        }
        (255, 255, 64)
    } else {
        let s = fork(0);
        for id in 1..=8 {
            start(s, id);
        }
        assert_eq!(run(s).a, stop::FINISHED);
        // Fill the table with descendants sharing all the same work.
        for _ in 1..8 {
            fork(s);
        }
        k::start(1).result().unwrap();
        assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
        (254, 1, 56)
    };
    let held = k::memory().a;
    let before = main_image();
    let flags = m::PARTIAL | m::SERIAL | m::BEST;
    let plan = join(0, 0, flags);
    assert_eq!(
        (plan.a, plan.b, plan.c, plan.d),
        (m::READY, inputs, mask, outputs),
        "reasons={}",
        plan.e
    );
    assert_eq!(main_image(), before);
    let r = join(0, 0, flags | m::APPLY);
    assert_eq!((r.a, r.b, r.c, r.d), (m::APPLIED, inputs, mask, outputs));
    if !split {
        assert_eq!(info(0, b::STATS).a, 7);
        for i in 1..8 {
            assert_eq!(report(m::CUT, i, 0).e, 254);
        }
    }
    let result = k::digest(0).result().unwrap();
    k::discard(marks[7]).result().unwrap();
    let chosen = k::save().result().unwrap().a;
    k::restore(marks[0], 0).result().unwrap();
    for t in 1..=8 {
        k::start(t).result().unwrap();
    }
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    let direct = k::digest(0).result().unwrap();
    assert_eq!((result.a, result.b), (direct.a, direct.b));
    k::restore(chosen, 0).result().unwrap();
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 64);
    let mut previous = 0;
    for t in 1..=8 {
        for i in 1..=8 {
            let item = k::take().result().unwrap();
            assert_eq!((item.a, item.b, item.c), (t, 10 * t + i, i));
            assert!(previous == 0 || previous + 1 == item.f);
            previous = item.f;
        }
    }
    assert_eq!(k::take().code, err::NOENT);
    held
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let independent = saturated(true);
    assert_eq!(k::reset().a, base);
    let overlap = saturated(false);
    assert_eq!(k::reset().a, base);
    k::println!("SLICE CAPACITY PASS | marks=8 sources=8 bytes=8192 receipts=128 held={},{} peak={} base={}",independent,overlap,k::memory().b,base);
    k::exit(0)
}
