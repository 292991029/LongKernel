//! Stress all eight marks with independent versions of every shadow page.
#![no_std]
#![no_main]
use lk::{self as k, err, event, policy, stop};

const WORDS: usize = k::SHARED_PAGES * 4096 / 8;
const BASE: *mut u64 = k::SHARED as *mut u64;

extern "C" fn writer(_: usize, _: usize) -> ! {
    for round in 1..=9usize {
        for i in 0..WORDS {
            let p = BASE.wrapping_add(i);
            // A new release epoch at each address changes the metadata too.
            unsafe {
                core::arch::asm!("amoswap.d.rl zero, {v}, ({p})",
                    p = in(reg) p, v = in(reg) round + i, options(nostack));
            }
        }
        k::yield_now();
    }
    k::exit(9)
}

extern "C" fn sparse(_: usize, _: usize) -> ! {
    for _ in 0..2 {
        unsafe {
            core::ptr::read_volatile(BASE);
        }
        k::yield_now();
    }
    unsafe {
        core::ptr::write_volatile(BASE, 1);
    }
    k::exit(1)
}

extern "C" fn change_one(_: usize, _: usize) -> ! {
    for i in [0, WORDS / 2, WORDS - 1] {
        unsafe {
            core::ptr::read_volatile(BASE.wrapping_add(i));
        }
    }
    k::yield_now();
    for i in [WORDS / 2, WORDS / 4] {
        unsafe {
            core::ptr::write_volatile(BASE.wrapping_add(i), i as u64);
        }
    }
    k::exit(0)
}

fn next_yield() {
    let r = k::run(policy::FIXED, event::YIELD, 1, k::ANY, 512, 0)
        .result()
        .unwrap();
    assert_eq!((r.a, r.b, r.c), (stop::EVENT, 1, event::YIELD));
}

fn fingerprint() -> (usize, usize) {
    let d = k::digest(0).result().unwrap();
    (d.a, d.b)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::SNAP_STATS, 0);
    assert_eq!(k::snap_stats(3).code, err::ARG);
    let base = k::memory().a;
    let empty = k::snap_stats(0);
    let blocks = WORDS.div_ceil(empty.f);
    assert_eq!(empty.a, 0);
    k::spawn(sparse, 0, 1, 0, false).result().unwrap();
    let seed = k::save().result().unwrap().a;
    next_yield();
    let mark = k::save().result().unwrap().a;
    assert_eq!((k::snap_stats(1).b, k::snap_stats(1).c), (1, 1));
    next_yield();
    assert_eq!(k::snap_stats(0).d, 0);
    assert_eq!(k::finish(policy::FIXED).a, stop::FINISHED);
    assert_eq!((k::snap_stats(0).a, k::snap_stats(0).d), (2, 1));
    k::restore(seed, 1).result().unwrap();
    assert_eq!((k::snap_stats(1).a, k::snap_stats(0).a), (0, 1));
    k::restore(mark, 0).result().unwrap();
    assert_eq!(k::snap_stats(1).c, 1);
    assert_eq!(k::reset().a, base);
    assert_eq!(k::snap_stats(0).a, 0);

    // Two directories share two blocks. Exactly one old block is changed,
    // a fourth is newly allocated. Restore transfers only the changed slot.
    k::spawn(change_one, 0, 1, 0, false).result().unwrap();
    next_yield();
    let initial = fingerprint();
    let mark = k::save().result().unwrap().a;
    let old = k::snap_stats(0);
    assert_eq!(old.a, 3);
    assert_eq!(k::finish(policy::FIXED).a, stop::FINISHED);
    let changed = k::snap_stats(0);
    assert_eq!((changed.a, changed.d - old.d), (5, 1));
    k::restore(mark, 0).result().unwrap();
    let restored = k::snap_stats(0);
    assert_eq!((restored.a, restored.c - changed.c), (3, 1));
    assert_eq!(fingerprint(), initial);
    assert_eq!(k::reset().a, base);
    assert_eq!(k::snap_stats(2).a, 0);

    k::spawn(writer, 0, 1, 0, false).result().unwrap();
    let mut marks = [0; 8];
    let mut states = [(0, 0); 8];
    let initial = k::snap_stats(0);
    for i in 0..8 {
        next_yield();
        let seen = k::snap_stats(1);
        assert_eq!((seen.a, seen.b, seen.c), (blocks, 0, WORDS));
        states[i] = fingerprint();
        marks[i] = k::save().result().unwrap().a;
        let stats = k::snap_stats(0);
        assert_eq!(stats.a, blocks * (i + 1));
        assert_eq!(stats.d - initial.d, blocks * i);
        assert_eq!(k::snap_stats(1).b, blocks);
    }
    assert_eq!(k::save().code, err::FULL);
    next_yield();
    let full = k::snap_stats(0);
    assert_eq!((full.a, full.d - initial.d), (blocks * 9, blocks * 8));
    for i in [3, 0, 7, 2, 5, 1, 4, 6] {
        k::restore(marks[i], 0).result().unwrap();
        assert_eq!(fingerprint(), states[i]);
    }
    assert_eq!(k::snap_stats(0).d, full.d);
    if harts > 1 {
        let r = k::race(policy::FIXED, event::YIELD, 1, k::ANY, 256, 0)
            .result()
            .unwrap();
        assert_eq!(r.a, 1);
        assert_eq!(k::lane(1, 0).a, stop::EVENT);
        k::adopt(1).result().unwrap();
        assert_eq!(k::snap_stats(0).e - initial.e, blocks);
        assert_eq!(k::snap_stats(1).c, WORDS);
        k::restore(marks[6], 0).result().unwrap();
        assert_eq!(fingerprint(), states[6]);
    }
    for m in marks {
        k::discard(m).result().unwrap();
    }
    assert_eq!(k::snap_stats(0).a, blocks);
    k::save().result().unwrap();
    let copy_start = k::snap_stats(0);
    for _ in 0..128 {
        let temp = k::save().result().unwrap().a;
        k::restore(temp, 0).result().unwrap();
        k::discard(temp).result().unwrap();
    }
    let copy_end = k::snap_stats(0);
    assert_eq!(copy_start.d, copy_end.d);
    assert_eq!(copy_end.c - copy_start.c, 128 * blocks);
    k::commit().result().unwrap();
    assert_eq!(k::snap_stats(1).b, 0);
    assert_eq!(k::reset().a, base);
    assert_eq!(k::snap_stats(0).a, 0);
    k::println!("SNAPSHOTS PASS | words={} blocks={} marks=8 peak={} cow={} idle_copies=0 released=all harts={}",
        WORDS,blocks,full.b,full.d-initial.d,harts);
    k::exit(0)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
