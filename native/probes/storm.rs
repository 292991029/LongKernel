//! Repeat multicore exchanges with live page sets. Also exercise zero-step
//! completion, failed controller operations, and trace wrap after adoption.
#![no_std]
#![no_main]
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use lk::{self as k, err, event as e, policy as p, stop};

static mut SCRATCH: usize = 0;
extern "C" fn worker(_: usize, id: usize) -> ! {
    let hart = k::who().b;
    for j in 1..=6 {
        let ptr = addr_of_mut!(SCRATCH);
        let val = unsafe { read_volatile(ptr) };
        unsafe { write_volatile(ptr, val + 100 * hart + id + j) }
        k::yield_now();
    }
    let out = unsafe { read_volatile(addr_of_mut!(SCRATCH)) };
    k::emit(out, id).result().unwrap();
    k::exit(out)
}
fn expected(h: usize, id: usize) -> usize {
    6 * (100 * h + id) + 21
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let count = k::info(1).e - 1;
    assert!((1..=3).contains(&count), "use --harts 2, 3 or 4");
    let base = k::memory().a;
    let policies = (p::FIXED | (p::EDF << 8) | (p::RR << 16)) & ((1 << (count * 8)) - 1);
    assert_eq!(k::race(policies, 0, 0, k::ANY, 256, 0).a, count);
    for h in 1..=count {
        assert_eq!(k::lane(h, 0).a, stop::FINISHED);
        assert_eq!(k::lane(h, 0).e, 0);
    }
    k::adopt(1).result().unwrap();
    k::reset();
    for id in 1..=8 {
        k::spawn(worker, 0, 10 - id, 10 - id, false)
            .result()
            .unwrap();
    }
    let saved = k::save().result().unwrap();
    let original = k::head().a;
    let mut selected = 0;
    let mut total = 0;
    const ROUNDS: usize = 48;
    for i in 0..ROUNDS {
        let trial = k::race(policies, 0, 0, k::ANY, 256, 0).result().unwrap();
        assert_eq!(trial.a, count);
        assert_eq!(k::head().a, original);
        assert_eq!(k::ready().a, 255);
        assert_eq!(k::pick(40, 0).code, err::NOENT);
        assert_eq!(k::race(0, 0, 0, k::ANY, 10, 0).code, err::ARG);
        assert_eq!(k::adopt(count + 1).code, err::STALE);
        for h in 1..=count {
            let res = k::lane(h, 0).result().unwrap();
            assert_eq!(res.a, stop::FINISHED);
            assert!(res.e >= 72);
            total += res.e;
            assert_eq!(k::lane_trace(h, res.e, 3).f, h);
            for id in 1..=8 {
                assert_eq!(k::lane(h, id + 1).c, expected(h, id));
            }
        }
        selected = 1 + i % count;
        let adopt = k::adopt(selected).result().unwrap();
        assert_eq!(k::trace(adopt.b, 0).f, e::ADOPT);
        assert_eq!(k::trace(adopt.b - 1, 3).f, selected);
        assert_eq!(k::trace(adopt.b - adopt.e, 0).b, original);
        assert_eq!(k::affected(saved.a, 1).code, err::STALE);
        assert_eq!(k::lane(selected, 0).code, err::STALE);
        if i + 1 < ROUNDS {
            k::restore(saved.a, 0).result().unwrap();
            assert_eq!(k::memory().a, saved.e);
        }
    }
    assert_eq!(k::commit().a, 8);
    for _ in 0..8 {
        let msg = k::take().result().unwrap();
        assert_eq!(msg.b, expected(selected, msg.a));
    }
    assert_eq!(k::trace(1, 0).code, err::STALE);
    assert_eq!(k::reset().a, base);
    k::println!(
        "STORM PASS | harts={} rounds={} lanes={} decisions={} committed=8 baseline={} final={}",
        count + 1,
        ROUNDS,
        count * ROUNDS,
        total,
        base,
        k::memory().a
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
