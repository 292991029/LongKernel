//! Hold all marks open and dirty each writable data page in every task.
#![no_std]
#![no_main]
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use lk::{self as k, err, policy as p, stop};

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
    for round in 1..=8 {
        marks[round - 1] = k::save().result().unwrap().a;
        for id in 1..=8 {
            for _ in 0..32 {
                if k::links(id).e == round {
                    break;
                }
                let r = k::pick(id, 0).result().unwrap();
                assert_ne!(r.a, stop::FAULT);
            }
            assert_eq!(k::links(id).e, round);
        }
    }
    let held = k::memory();
    assert!(held.c >= 1024);
    assert_eq!(k::save().code, err::FULL);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    k::restore(marks[4], 0).result().unwrap();
    for id in 1..=8 {
        assert_eq!(k::links(id).e, 4)
    }
    assert_eq!(k::finish(p::RR).a, stop::FINISHED);
    for id in 1..=8 {
        assert_eq!(k::task(id).c, id)
    }
    assert_eq!(k::take().code, err::NOENT);
    let batch = k::commit().result().unwrap();
    assert_eq!(batch.a, 64);
    assert_eq!(k::restore(marks[0], 0).code, err::STALE);
    assert_eq!(k::reset().a, start.a);
    let live = k::save().result().unwrap();
    assert_eq!(k::commit().code, err::BUSY);
    k::restore(live.a, 0).result().unwrap();
    let mut counts = [0; 9];
    let mut serial = 0;
    for i in 0..64 {
        let r = k::take().result().unwrap();
        counts[r.a] += 1;
        assert_eq!(
            (r.b, r.c, r.d, r.e),
            (r.a * 100 + counts[r.a], counts[r.a], batch.b, 63 - i)
        );
        assert!(r.f > serial);
        serial = r.f;
    }
    assert_eq!(counts[1..], [8; 8]);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().a, 0);
    let end = k::memory();
    assert_eq!(end.a, start.a);
    k::println!("CAPACITY PASS | tasks=8 marks=8 data_pages=16 dirty_copies={} peak={} baseline={} final={} unique_outputs=64",held.c,end.b,start.a,end.a);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
