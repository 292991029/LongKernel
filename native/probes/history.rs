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
    k::println!(
        "HISTORY PASS | readers=40 release_flags=12 distinct_halves=ok peers=3 words={} harts={}",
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
