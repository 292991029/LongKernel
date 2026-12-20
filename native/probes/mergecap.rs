//! All eight inputs write distinct bytes of every word across both shared pages.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use core::ptr::{addr_of_mut, read_volatile, write_volatile};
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
extern "C" fn compete(wide: usize, id: usize) -> ! {
    if wide == 1 {
        for i in 0..7 {
            put(i, 99);
        }
    } else {
        put(id - 2, id as u8);
    }
    k::emit(id, 0).result().unwrap();
    k::exit(id)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for _ in 0..8 {
        k::spawn(stripe, 0, 1, 0, true).result().unwrap();
    }
    let mut marks = [0; 8];
    let mut ids = [0; 8];
    for i in 0..8 {
        marks[i] = k::save().result().unwrap().a;
        ids[i] = isolated(0, i + 1);
        assert!(info(ids[i], b::USAGE).c >= 132);
    }
    assert_eq!(info(0, b::STATS).a, 8);
    let held = k::memory().a;
    let result = join(0, 0, m::BEST | m::APPLY);
    assert_eq!(
        (result.a, result.b, result.c, result.d, result.e),
        (m::APPLIED, 255, 255, 64, 0)
    );
    for (i, &id) in ids.iter().enumerate() {
        stale(id);
        assert_eq!(report(m::EFFECTS, i, 0).b, 1024);
        assert_eq!(report(m::ORDER, i, 0).d, 8);
        assert_eq!(k::task(i + 1).c, i + 1);
    }
    let merged = k::digest(0).result().unwrap();
    k::discard(marks[7]).result().unwrap();
    let saved = k::save().result().unwrap().a;
    k::restore(marks[0], 0).result().unwrap();
    for i in 1..=8 {
        k::start(i).result().unwrap();
        let r = k::finish(p::FIXED).result().unwrap();
        assert!(matches!(r.a, stop::FINISHED | stop::BLOCKED));
    }
    // This compares task-private bytes, all 8192 shared bytes, access
    // histories, pending messages and lock/vector clocks.
    let direct = k::digest(0).result().unwrap();
    assert_eq!((merged.a, merged.b), (direct.a, direct.b));
    k::restore(saved, 0).result().unwrap();
    assert_eq!(k::commit().result().unwrap().a, 64);
    for tid in 1..=8 {
        for i in 1..=8 {
            let msg = k::take().result().unwrap();
            assert_eq!(
                (msg.a, msg.b, msg.f),
                (tid, 10 * tid + i, (tid - 1) * 8 + i)
            );
        }
    }
    let peak = k::memory().b;
    assert_eq!(k::reset().a, base);
    for n in 1..=8 {
        k::spawn(compete, n, 1, 0, true).result().unwrap();
    }
    for (i, x) in ids.iter_mut().enumerate() {
        *x = isolated(0, i + 1);
    }
    let before = main_image();
    let subset = k::merge_set(&[ids[6], ids[2], ids[3]], 0).result().unwrap();
    assert_eq!(
        (subset.a, subset.b, subset.c, subset.d),
        (m::READY, 7, 76, 3)
    );
    assert_eq!((row(0).a, row(1).a, row(2).a), (ids[2], ids[3], ids[6]));
    assert_eq!(
        k::merge_set(&[ids[3], ids[0], ids[3]], m::APPLY).code,
        err::ARG
    );
    assert_eq!(
        k::merge_set(&[ids[3], ids[0], 0], m::APPLY).code,
        err::NOENT
    );
    assert_eq!(k::merge_set(&ids, 0).result().unwrap().a, m::CONFLICT);
    let strict = join(0, 0, m::APPLY);
    assert_eq!((strict.a, strict.e), (m::CONFLICT, m::WRITE_WRITE));
    assert_eq!(main_image(), before);
    assert_eq!(row(0).e, 254);
    let best = join(0, 0, m::BEST | m::APPLY);
    assert_eq!((best.a, best.b, best.c, best.d), (m::APPLIED, 254, 254, 7));
    assert_eq!(info(ids[0], b::USAGE).f, 1);
    assert_eq!(join(ids[0], 0, m::APPLY).a, m::CONFLICT);
    post(&[2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(k::reset().a, base);
    k::println!("MERGE CAPACITY PASS | bytes=8192 direct=equal receipts=64 marks=8 best=7 held={} peak={} base={}",held,peak,base);
    k::exit(0)
}
