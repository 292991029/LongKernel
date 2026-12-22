//! Exercise shared history past the old bounded metadata tables.
#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use lk::{self as k, event as e, policy as p, stop};
const DATA: *mut u64 = k::SHARED as *mut u64;
const FLAGS: *mut u64 = (k::SHARED + 8) as *mut u64;
const WORDS: usize = k::SHARED_PAGES * 4096 / 8;

extern "C" fn worker(op: usize, _: usize) -> ! {
    unsafe {
        match op {
            0 => {
                for i in 0..40 {
                    read_volatile(FLAGS.add(i));
                }
            }
            1 => write_volatile(DATA, 1),
            2 | 9 => {
                write_volatile(DATA, 7);
                let count = if op == 9 { WORDS - 1 } else { 12 };
                for i in 0..count {
                    core::arch::asm!("amoswap.d.rl zero, {v}, ({p})",
                        p = in(reg) FLAGS.add(i), v = in(reg) 1usize, options(nostack));
                }
            }
            3 | 10 => {
                let flag = if op == 10 { WORDS - 2 } else { 11 };
                core::arch::asm!("amoadd.d.aq zero, zero, ({p})",
                    p = in(reg) FLAGS.add(flag), options(nostack));
                k::exit(read_volatile(DATA) as usize)
            }
            4 => {
                write_volatile(DATA, 8);
                core::arch::asm!("amoswap.w.rl zero, {v}, ({p})",p=in(reg) FLAGS, v=in(reg) 1usize, options(nostack));
            }
            5 => {
                core::arch::asm!("amoadd.w.aq zero, zero, ({p})",p=in(reg) (FLAGS as usize + 4),options(nostack));
                k::exit(read_volatile(DATA) as usize)
            }
            6 => {
                k::lock(1);
                write_volatile(FLAGS, 1);
                k::unlock(1);
            }
            7 => {
                k::lock(1);
                core::arch::asm!("amoadd.d.aq zero, zero, ({p})",p=in(reg) FLAGS,options(nostack));
                k::exit(read_volatile(DATA) as usize)
            }
            8 => k::exit(read_volatile(DATA) as usize),
            _ => k::exit(99),
        }
    }
    k::exit(0)
}
fn start(roles: &[usize]) {
    k::reset().result().unwrap();
    for &op in roles {
        k::spawn(worker, op, 1, 0, false).result().unwrap();
    }
}
fn end() -> usize {
    k::run(p::FIXED, e::RACE, 0, k::ANY, 256, 0)
        .result()
        .unwrap()
        .a
}

extern "C" fn page_writer(value: usize, id: usize) -> ! {
    for page in 0..k::SHARED_PAGES {
        let offset = if id == 2 { 4095 } else { 0 };
        unsafe {
            write_volatile((k::SHARED + page * 4096 + offset) as *mut u8, value as u8);
        }
    }
    k::exit(id)
}
fn logical_state() -> (usize, usize, usize) {
    let d = k::digest(0).result().unwrap();
    (d.a, d.b, d.e)
}
fn page_rollback() {
    let base = k::reset().result().unwrap().a;
    for allocated in [false, true] {
        for value in [42, 0, 23] {
            k::spawn(page_writer, value, 1, 0, true).result().unwrap();
        }
        if allocated {
            k::start(3).result().unwrap();
            k::finish(p::FIXED).result().unwrap();
        }
        let mark = k::save().result().unwrap().a;
        for keep_zero in [false, true] {
            k::restore(mark, 0).result().unwrap();
            if keep_zero {
                k::start(2).result().unwrap();
                k::finish(p::FIXED).result().unwrap();
            }
            let direct = logical_state();
            let frames = k::memory().a;
            k::start(1).result().unwrap();
            k::finish(p::FIXED).result().unwrap();
            // Keep the changed pages live in a different snapshot. Undoing
            // task 1 must preserve both that image and task 2's zero stores.
            let changed = logical_state();
            let pinned = k::save().result().unwrap().a;
            for _ in 0..2 {
                assert_eq!(k::restore(mark, 1).result().unwrap().a, 1);
                assert_eq!(logical_state(), direct);
            }
            let undo = k::save().result().unwrap().a;
            k::restore(pinned, 0).result().unwrap();
            assert_eq!(logical_state(), changed);
            k::restore(undo, 0).result().unwrap();
            k::discard(pinned).result().unwrap();
            k::discard(undo).result().unwrap();
            assert_eq!(logical_state(), direct);
            assert_eq!(k::memory().a, frames);
        }
        assert_eq!(k::reset().result().unwrap().a, base);
    }
}

extern "C" fn long_trial(_: usize, _: usize) -> ! {
    let hart = k::who().result().unwrap().b;
    for page in 0..k::SHARED_PAGES {
        let ptr = (k::SHARED + page * 4096) as *mut u8;
        unsafe {
            assert_eq!(read_volatile(ptr), 23);
            write_volatile(ptr, hart as u8);
        }
    }
    for _ in 0..256 {
        k::yield_now().result().unwrap();
    }
    for page in 0..k::SHARED_PAGES {
        let ptr = (k::SHARED + page * 4096) as *const u8;
        assert_eq!(unsafe { read_volatile(ptr) }, hart as u8);
    }
    k::exit(hart)
}

fn trial_capacity(harts: usize) {
    let base = k::reset().result().unwrap().a;
    k::spawn(page_writer, 23, 1, 0, false).result().unwrap();
    k::spawn(long_trial, 0, 1, 0, true).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let idle = k::save().result().unwrap().a;
    k::start(2).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let before = logical_state();
    let policies = (1..harts).fold(0, |v, h| v | (p::FIXED << (8 * (h - 1))));
    for selected in 1..harts {
        let r = k::race(policies, e::NONE, 0, k::ANY, 256, 0)
            .result()
            .unwrap();
        assert_eq!((r.a, r.e), (harts - 1, 256));
        // Bad requests must leave all completed alternatives intact.
        for (config, steps) in [(policies | p::BUG, 256), (policies, 257)] {
            assert_eq!(
                k::race(config, e::NONE, 0, k::ANY, steps, 0).code,
                k::err::ARG
            );
        }
        for lane in 1..harts {
            let end = k::lane(lane, 0).result().unwrap();
            assert_eq!((end.a, end.e), (stop::STEPS, 256));
            for seq in 1..=256 {
                let t = k::lane_trace(lane, seq, 0).result().unwrap();
                assert_eq!((t.a, t.b, t.c), (seq, seq - 1, 2));
                assert_eq!(k::lane_trace(lane, seq, 3).f, lane);
            }
            assert_eq!(k::lane_trace(lane, 257, 0).code, k::err::NOENT);
        }
        assert_eq!(logical_state(), before);
        let adopted = k::adopt(selected).result().unwrap();
        assert_eq!(adopted.e, 256);
        assert_eq!(k::trace(adopted.b - 256, 0).b, adopted.d);
        assert_eq!(k::trace(adopted.b - 1, 3).f, selected);
        assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
        assert_eq!(k::task(2).c, selected);
        k::restore(mark, 0).result().unwrap();
        assert_eq!(logical_state(), before);
    }
    // Reuse the very same rings. A short or empty trial must not expose
    // the suffix from the previous 256-step run, including after ADOPT.
    for (saved, count, why) in [(mark, 1, stop::STEPS), (idle, 0, stop::BLOCKED)] {
        k::restore(saved, 0).result().unwrap();
        k::race(policies, e::NONE, 0, k::ANY, 1, 0)
            .result()
            .unwrap();
        for lane in 1..harts {
            let end = k::lane(lane, 0).result().unwrap();
            assert_eq!((end.a, end.e), (why, count));
            assert_eq!(k::lane_trace(lane, count + 1, 0).code, k::err::NOENT);
            assert_eq!(k::lane_trace(lane, 256, 0).code, k::err::NOENT);
        }
        let adopted = k::adopt(1).result().unwrap();
        assert_eq!(adopted.e, count);
        assert_eq!(k::trace(adopted.b - count, 0).b, adopted.d);
    }
    assert_eq!(k::reset().a, base);
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    start(&[0, 0, 1]);
    let readers = end();
    start(&[2, 3]);
    let sync = end();
    start(&[4, 5]);
    let half = end();
    start(&[4, 6, 7]);
    k::finish(p::FIXED).result().unwrap();
    let after_store = k::trace(k::head().a, 5);
    start(&[1, 1, 8]);
    k::finish(p::FIXED);
    let writers = k::trace(k::head().a, 4).e;
    k::println!(
        "readers={} releases={} adjacent={} post_store={:#x} writers={}",
        readers,
        sync,
        half,
        after_store.b,
        writers
    );
    assert_eq!((readers, sync), (stop::FINISHED, stop::FINISHED));
    assert_eq!((half, after_store.b, writers), (stop::RACE, k::SHARED, 3));

    // Exercise every tracking word before a save, fork and adoption.
    start(&[9, 10]);
    let done = k::run(p::FIXED, e::EXIT, 1, k::ANY, 256, 0)
        .result()
        .unwrap();
    assert_eq!((done.a, done.b), (stop::EVENT, 1));
    let root = k::save().result().unwrap().a;
    let old = k::digest(0).result().unwrap();
    assert_eq!(end(), stop::FINISHED);
    assert_eq!(k::task(2).c, 7);
    k::restore(root, 0).result().unwrap();
    let restored = k::digest(0).result().unwrap();
    assert_eq!((old.a, old.b), (restored.a, restored.b));
    if harts > 1 {
        k::race(p::FIXED, e::RACE, 0, k::ANY, 64, 0)
            .result()
            .unwrap();
        assert_eq!(k::lane(1, 0).a, stop::FINISHED);
        k::adopt(1).result().unwrap();
        assert_eq!(k::task(2).c, 7);
    }
    // Releases must disappear when their publisher is rewound.
    k::restore(root, 0).result().unwrap();
    start(&[2, 3, 1]);
    let mark = k::save().result().unwrap().a;
    k::run(p::FIXED, e::EXIT, 1, k::ANY, 256, 0)
        .result()
        .unwrap();
    assert_eq!(k::restore(mark, 1).result().unwrap().a, 1);
    k::pick(3, 0).result().unwrap();
    k::pick(2, 0).result().unwrap();
    assert_eq!(k::trace(k::head().a, 4).e, 4);
    page_rollback();
    if harts > 1 {
        trial_capacity(harts);
    }
    k::println!(
        "HISTORY PASS | readers=40 release_flags=12 distinct_halves=ok peers=3 words={} harts={} page_rollback=4",
        WORDS,
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
