//! The same U-mode binary runs on ABI 1.4 and 1.5, including the old kernel.
#![no_std]
#![no_main]
use lk::{self as k, policy, stop};

const ROUNDS: usize = 128;
const DENSE: usize = k::SHARED_PAGES * 4096 / 8;

extern "C" fn fill(count: usize, _: usize) -> ! {
    for i in 0..count {
        let p = (k::SHARED as *mut usize).wrapping_add(i);
        unsafe { core::ptr::write_volatile(p, i + 1) }
    }
    k::exit(count)
}

fn bench(count: usize) {
    let start = k::reset().result().unwrap().a;
    k::spawn(fill, count, 1, 0, false).result().unwrap();
    assert_eq!(k::finish(policy::FIXED).a, stop::FINISHED);
    assert_eq!(k::task(1).c, count);
    let before = k::digest(0).result().unwrap();
    let initial = k::memory();
    let counters = k::snap_stats(0);
    for _ in 0..ROUNDS {
        let mark = k::save().result().unwrap().a;
        k::restore(mark, 0).result().unwrap();
        k::discard(mark).result().unwrap();
    }
    let after = k::digest(0).result().unwrap();
    assert_eq!((before.a, before.b), (after.a, after.b));
    let final_mem = k::memory();
    assert_eq!((initial.a, initial.c), (final_mem.a, final_mem.c));
    if counters.code == 0 {
        let delta = k::snap_stats(0);
        assert_eq!(counters.d, delta.d);
        assert_eq!(counters.a, delta.a);
        assert_eq!(delta.c - counters.c, ROUNDS * counters.a);
        k::println!(
            "SHADOW words={} blocks={} retained={} copied={} directory={}",
            count,
            delta.a,
            delta.c - counters.c,
            delta.d - counters.d,
            k::snap_stats(1).d
        );
    } else {
        assert_eq!(counters.code, k::err::NOSYS);
    }
    assert_eq!(k::reset().a, start);
    k::println!(
        "SNAPBENCH PASS | words={} rounds={} pages={} released={} digest={:#x},{:#x}",
        count,
        ROUNDS,
        initial.a - start,
        final_mem.a - start,
        before.a,
        before.b
    );
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    match option_env!("LK_SNAPSHOT_LOAD") {
        Some("dense") => bench(DENSE),
        Some("sparse") => bench(1),
        _ => {
            bench(1);
            bench(DENSE);
        }
    }
    k::exit(0)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
