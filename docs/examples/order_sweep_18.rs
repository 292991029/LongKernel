//! Optional standalone SDK exercise. Train on two tasks and reuse a single
//! rule across 168 ordered pairs of reader and writer IDs per policy.
//! Run from the repository root:
//! python kernel.py run docs/examples/order_sweep_18.rs --kernel dist/native/LongKernel-rv64.elf --harts 4
#![no_std]
#![no_main]
use lk::{self as k, guard as g, policy as p, rule as r};
extern "C" fn read(_: usize, id: usize) -> ! {
    k::lock(0).result().unwrap();
    let n = unsafe { core::ptr::read_volatile((k::SHARED + 56) as *const usize) };
    k::emit(n, id).result().unwrap();
    k::unlock(0).result().unwrap();
    k::exit(n)
}
extern "C" fn write(arg: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    k::yield_now();
    unsafe {
        core::ptr::write_volatile((k::SHARED + 56) as *mut usize, arg);
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn bystander(_: usize, _: usize) -> ! {
    k::yield_now();
    k::exit(42)
}
fn sample(t: usize, reader: usize, writer: usize, policy: usize, i: usize) -> usize {
    k::reset().result().unwrap();
    let start = k::memory().a;
    for id in 1..=t {
        let rank = if i == 0 {
            10 - id
        } else {
            (3 * id + i * 7) % 17 + 1
        };
        let deadline = (17 * id + i * 3) % 21 + 1;
        let (task, arg): (extern "C" fn(usize, usize) -> !, usize) = if id == reader {
            (read, 0)
        } else if id == writer {
            (write, 42)
        } else {
            (bystander, 0)
        };
        assert_eq!(
            k::spawn(task, arg, rank, deadline, false)
                .result()
                .unwrap()
                .a,
            id
        );
    }
    let mark = if i > 0 && i % 3 == 0 {
        k::save().result().unwrap().a
    } else {
        0
    };
    let answer = k::infer(policy, 71, 160, 0, k::ANY, 42).result().unwrap();
    let last = k::rule(r::LAST, 0, 0, 0, 0, 0).result().unwrap();
    if i == 0 {
        assert_eq!((answer.a, last.a), (g::RECOVERED, r::LEARNED));
    } else {
        assert_eq!(
            (answer.a, answer.c, last.a, last.b, last.e),
            (g::CLEAN, 1, r::HIT, 0, 0)
        );
        let ids = k::rule(r::SITES, 0, 0, 0, 0, 0).result().unwrap();
        assert_eq!((ids.a, ids.b), (writer, reader));
    }
    if mark != 0 {
        k::discard(mark).result().unwrap();
    }
    assert_eq!(k::commit().result().unwrap().a, 1);
    let receipt = k::take().result().unwrap();
    assert_eq!(
        (receipt.a, receipt.b, receipt.c, receipt.f),
        (reader, 42, reader, i + 1)
    );
    assert_eq!(k::take().code, k::err::NOENT);
    assert_eq!(k::reset().result().unwrap().a, start);
    (last.d != 0) as usize
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    sample(2, 1, 2, p::FIXED, 0);
    let mut n = 0;
    let mut diverted = 0;
    for policy in [p::FIXED, p::PI, p::RR, p::EDF] {
        for t in 2..=8 {
            for a in 1..=t {
                for b in 1..=t {
                    if a == b {
                        continue;
                    }
                    n += 1;
                    diverted += sample(t, a, b, policy, n);
                }
            }
        }
    }
    let s = k::rule(r::STATS, 0, 0, 0, 0, 0).result().unwrap();
    assert_eq!((s.a, s.c, s.d, s.e, s.f), (1, 673, 672, 0, 1));
    k::println!(
        "SWEEP PASS harts={} hits={} redirected={} already_ordered={} receipts={}",
        harts,
        n,
        diverted,
        n - diverted,
        n + 1
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
