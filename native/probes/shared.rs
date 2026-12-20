//! Exercise the public shared-page ABI, including rollback, clocks and early stop.
#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use lk::{self as k, event as e, policy as p, stop};

const PAGE0: *mut usize = k::SHARED as *mut usize;
const PAGE1: *mut usize = (k::SHARED + 4096) as *mut usize;

extern "C" fn worker(role: usize, _: usize) -> ! {
    match role {
        0 => {
            k::lock(0).result().unwrap();
            let v = unsafe { read_volatile(PAGE0) } + 1;
            unsafe { write_volatile(PAGE0, v) };
            k::unlock(0).result().unwrap();
            k::exit(v)
        }
        1 => {
            unsafe { write_volatile(PAGE0, 77) };
            k::yield_now();
            k::lock(0).result().unwrap();
            k::unlock(0).result().unwrap();
        }
        2 => {
            k::lock(0).result().unwrap();
            k::exit(unsafe { read_volatile(PAGE0) })
        }
        3 => {
            k::lock(0).result().unwrap();
            k::unlock(0).result().unwrap();
        }
        4 => unsafe { write_volatile(PAGE1, 91) },
        5 => unsafe {
            // The first fault is unrelated to the subsequent racing load.
            write_volatile(PAGE0, 9);
            k::exit(read_volatile(PAGE1))
        },
        6 => {
            k::lock(0).result().unwrap();
            k::unlock(0).result().unwrap();
            k::exit(unsafe { read_volatile(PAGE0) })
        }
        7 => unsafe {
            // Access page 1 before page 0, in the opposite order to their indices.
            let v = read_volatile(PAGE1);
            write_volatile(PAGE0, v);
        },
        n => {
            for _ in 0..n {
                k::lock(0).result().unwrap();
                k::unlock(0).result().unwrap();
            }
            // No release orders this write with the reader's acquire.
            unsafe { write_volatile(PAGE0, 33) };
        }
    }
    k::exit(0)
}

fn spawn(role: usize) {
    k::spawn(worker, role, 1, 0, false).result().unwrap();
}

fn play(path: &[usize]) -> k::Reply {
    for &tid in path {
        k::pick(tid, 0).result().unwrap();
    }
    k::trace(k::head().a, 4).result().unwrap()
}

fn until(actor: usize, page: usize) -> k::Reply {
    k::run(p::FIXED, e::RACE, actor, page, 64, 0)
        .result()
        .unwrap()
}

fn partial() {
    spawn(0);
    spawn(0);
    spawn(4);
    let m = k::save().result().unwrap().a;
    assert_eq!(until(0, k::ANY).a, stop::FINISHED);
    assert_eq!((k::task(1).c, k::task(2).c), (1, 2));
    let separate = k::task(3);
    for tid in [2, 1, 2] {
        assert_eq!(k::affected(m, k::mask(tid)).result().unwrap().a, 3);
        assert_eq!(k::restore(m, k::mask(tid)).result().unwrap().a, 3);
        assert_eq!(until(0, k::ANY).a, stop::FINISHED);
        assert_eq!((k::task(1).c, k::task(2).c), (1, 2));
        assert_eq!(k::task(3), separate);
    }
    k::reset().result().unwrap();

    spawn(1);
    spawn(2);
    let m = k::save().result().unwrap().a;
    for partial in [false, true] {
        k::restore(m, 0).result().unwrap();
        if partial {
            play(&[1, 1, 1, 1]);
            assert_eq!(k::restore(m, 1).result().unwrap().a, 1);
        }
        let tr = play(&[1, 2, 2]);
        assert_eq!((k::task(2).c, tr.e, tr.f), (77, 1, 1));
    }
    k::reset().result().unwrap();

    // Removing a later release must still retain earlier synchronization.
    spawn(1);
    spawn(3);
    spawn(2);
    let m = k::save().result().unwrap().a;
    play(&[1, 1, 1, 1, 2, 2, 2]);
    assert_eq!(k::restore(m, 2).result().unwrap().a, 2);
    assert_eq!(play(&[3, 3]).f, 0);
    assert_eq!(k::task(3).c, 77);
    k::reset().result().unwrap();
}

fn histories() {
    spawn(0);
    spawn(6);
    let m = k::save().result().unwrap().a;
    play(&[1, 1, 2, 2, 1]);
    let safe = k::digest(0).result().unwrap();
    assert_eq!(play(&[2]).f, 0);
    k::restore(m, 0).result().unwrap();
    play(&[2, 2, 1, 1, 1]);
    let unsafe_order = k::digest(0).result().unwrap();
    assert_ne!((safe.a, safe.b), (unsafe_order.a, unsafe_order.b));
    assert_eq!(play(&[2]).f, 1);
    k::reset().result().unwrap();
}

fn filters(harts: usize) {
    spawn(4);
    spawn(5);
    let m = k::save().result().unwrap().a;
    for (actor, page, expected) in [
        (1, k::ANY, stop::FINISHED),
        (2, 0, stop::FINISHED),
        (0, k::ANY, stop::RACE),
        (2, 1, stop::RACE),
    ] {
        k::restore(m, 0).result().unwrap();
        let end = until(actor, page);
        assert_eq!((end.a, end.b), (expected, 2));
        let head = k::head().a;
        let tr = k::trace(head, 4).result().unwrap();
        let hit = k::trace(head, 5).result().unwrap();
        assert_eq!((tr.a, tr.b, tr.e, tr.f), (2, 1, 1, 2));
        assert_ne!(tr.c, tr.d);
        assert_eq!(
            (hit.a, hit.b, hit.c, hit.d, hit.e),
            (tr.c, PAGE1 as usize, 1, 0, 1)
        );
        assert_eq!(k::trace(head, 6).a, 0);
        assert_eq!(k::trace(head, 7), hit);
    }
    let hit = k::trace(k::head().a, 5);
    k::println!(
        "shared race_pc={:#x} page={} read_value={}",
        hit.a,
        hit.c,
        k::task(2).c
    );
    if harts >= 4 {
        k::restore(m, 0).result().unwrap();
        let flags = p::FIXED | (p::FIXED << 8) | (p::RR << 16) | p::FIRST;
        for mode in [flags, flags | p::BUG] {
            let skipped = k::race(mode, e::RACE, 1, k::ANY, 64, 0).result().unwrap();
            assert_eq!(skipped.f, 0);
            let winner = k::race(mode, e::RACE, 2, 1, 64, 0).result().unwrap().f;
            assert!((1..=3).contains(&winner));
            let lane = k::lane(winner, 0).result().unwrap();
            assert_eq!((lane.a, lane.b), (stop::RACE, 2));
            assert_eq!(k::lane_trace(winner, lane.e, 5), hit);
            k::adopt(winner).result().unwrap();
            let parent = k::trace(k::head().a, 0).b;
            assert_eq!(k::trace(parent, 5), hit);
            k::restore(m, 0).result().unwrap();
            k::println!("first bug={} winner={}", mode & p::BUG != 0, winner);
        }
    }
    k::reset().result().unwrap();
}

fn two_pages() {
    spawn(0);
    spawn(4);
    spawn(7);
    let m = k::save().result().unwrap().a;
    for requested in [0, 1] {
        k::restore(m, 0).result().unwrap();
        let end = until(3, requested);
        assert_eq!((end.a, end.b), (stop::RACE, 3));
        let seq = k::head().a;
        let pages = k::trace(seq, 4).result().unwrap();
        let first = k::trace(seq, 5).result().unwrap();
        let store = k::trace(seq, 6).result().unwrap();
        let load = k::trace(seq, 7).result().unwrap();
        assert_eq!((pages.e, pages.f), (3, 3));
        assert_eq!(first, load);
        assert_eq!(
            (load.a, load.b, load.c, load.d, load.e),
            (pages.c, PAGE1 as usize, 1, 0, 2)
        );
        assert_eq!(
            (store.a, store.b, store.c, store.d, store.e),
            (pages.d, PAGE0 as usize, 0, 1, 1)
        );
        assert_ne!(load.a, store.a);
        assert_eq!(k::trace(seq, 8).code, k::err::ARG);
    }
    k::reset().result().unwrap();
}

fn long_clock() {
    for n in [65534, 65535, 65536] {
        spawn(n);
        spawn(2);
        let mut steps = 0;
        loop {
            let r = k::run(p::FIXED, e::RACE, 0, k::ANY, 65535, 0)
                .result()
                .unwrap();
            steps += r.e;
            if r.a != stop::STEPS {
                assert_eq!((r.a, r.b, k::task(2).c), (stop::RACE, 2, 33));
                break;
            }
        }
        k::println!("clock releases={} steps={} race=1", n, steps);
        k::reset().result().unwrap();
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    partial();
    histories();
    filters(harts);
    two_pages();
    if harts == 1 {
        long_clock();
    }
    assert_eq!(k::memory().a, base);
    k::println!(
        "SHARED PASS | rollback=1,2 sync=ok digest=ok filters=ok harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
