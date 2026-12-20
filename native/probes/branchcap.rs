//! Saturate eight ordinary marks and eight live branches together.
//! The same frames are initially shared. Every image later diverges.
#![no_std]
#![no_main]
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use lk::{self as k, branch as b, err, event, policy as p, stop};

#[repr(align(4096))]
struct Bank([usize; 16 * 512]);
static mut BANK: Bank = Bank([0; 16 * 512]);

extern "C" fn producer(_: usize, id: usize) -> ! {
    for round in 1..=8 {
        for page in 0..16 {
            unsafe {
                let x = addr_of_mut!(BANK.0).cast::<usize>().add(page * 512);
                let prior = if round == 1 {
                    0
                } else {
                    1000 * id + 100 * (round - 1) + page
                };
                if read_volatile(x) != prior {
                    k::exit(201)
                }
                write_volatile(x, 1000 * id + 100 * round + page);
            }
        }
        if id == 1 {
            // Rotate the epoch. Every round changes all 114 access-history
            // blocks and the two shared pages in addition to private data.
            k::lock(0).result().unwrap();
            for word in (0..1024).step_by(9) {
                unsafe {
                    write_volatile((k::SHARED + word * 8) as *mut usize, round);
                }
            }
            k::unlock(0).result().unwrap();
        }
        k::emit(id * 100 + round, round).result().unwrap();
    }
    assert_eq!(k::emit(123, 9).code, err::FULL);
    k::exit(id)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let start = k::memory();
    let n = k::limits();
    assert_eq!((n.a, n.c, n.e, n.f), (8, 8, 8, 16));
    assert_eq!(k::image_info(0).c, 16);
    for id in 1..=8 {
        assert_eq!(k::spawn(producer, 0, id, 0, false).result().unwrap().a, id);
    }
    assert_eq!(k::spawn(producer, 0, 1, 0, false).code, err::FULL);
    let mut marks = [0; 8];
    let mut ids = [0; 8];
    for round in 0..8 {
        marks[round] = k::save().result().unwrap().a;
        let taken = k::memory().a;
        ids[round] = k::branch_create(0, 2048, 3_000_000, 320, 64, 0)
            .result()
            .unwrap()
            .a;
        assert_eq!(k::memory().a, taken);
        for task in 1..=8 {
            for _ in 0..6 {
                let r = k::advance(task, 200).result().unwrap();
                assert_eq!(r.a, stop::EVENT);
                if r.c == event::EMIT {
                    break;
                }
            }
            assert_eq!(k::links(task).e, round + 1);
        }
    }
    assert_eq!(k::branch_create(0, 4, 1000, 1, 1, 0).code, err::FULL);
    assert_eq!(k::save().code, err::FULL);
    let anchor = k::head().a;
    let d = k::digest(1);
    for (round, id) in ids.into_iter().enumerate() {
        let r = k::branch_run(id, p::FIXED, 0, 0, k::ANY, 2048)
            .result()
            .unwrap();
        assert_eq!(r.a, stop::FINISHED);
        let used = k::branch_info(id, b::USAGE, 0, 0).result().unwrap();
        assert!(used.c >= 244 && used.c <= 276);
        assert_eq!((used.d, used.f), ((8 - round) * 8, 64));
        assert_eq!(k::head().a, anchor);
        for tid in 1..=8 {
            assert_eq!(k::branch_info(id, b::TASK, tid, 0).c, tid);
        }
    }
    let held = k::memory();
    assert!(held.a > 4096);
    assert_eq!((k::digest(1).a, k::digest(1).b), (d.a, d.b));
    k::restore(marks[0], 0).result().unwrap();
    assert_eq!(k::links(1).e, 0);
    k::branch_ctl(ids[3], b::ADOPT, 0, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!(k::commit().result().unwrap().a, 64);
    assert_eq!(k::branch_info(0, b::STATS, 0, 0).a, 0);
    let mut times = [0; 9];
    for serial in 1..=64 {
        let m = k::take().result().unwrap();
        times[m.a] += 1;
        assert_eq!(
            (m.b, m.c, m.f),
            (100 * m.a + times[m.a], times[m.a], serial)
        );
    }
    assert_eq!(times[1..], [8; 8]);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::reset().a, start.a);
    k::println!(
        "BRANCH CAPACITY PASS | branches=8 marks=8 tasks=8 held={} peak={} base={} output=64",
        held.a,
        held.b,
        start.a
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
