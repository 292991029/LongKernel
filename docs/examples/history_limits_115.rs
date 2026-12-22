//! Optional ABI 1.15 stress test. Walk right up to each storage boundary,
//! then exceed it by one and check that the held record is unchanged.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use core::arch::asm;
use k::{derive as d, history as h};
use support::*;

#[repr(align(4096))]
struct Data([u8; 65536]);
static mut DATA: Data = Data([0; 65536]);
extern "C" fn worker(n: usize, tid: usize) -> ! {
    match tid {
        1 => {
            for _ in 0..n {
                let _ = get(0);
            }
        }
        2 => {
            for i in 1..=n {
                unsafe {
                    asm!("amoswap.w.aqrl zero, {v}, ({addr})", v=in(reg)i,addr=in(reg)k::SHARED, options(nostack));
                }
            }
        }
        3 => {
            let p = unsafe { core::ptr::addr_of_mut!(DATA.0).cast::<u8>() };
            for i in 0..n {
                unsafe {
                    core::ptr::write_volatile(p.add(i % 1024 * 64), (i / 1024 + 1) as u8);
                }
                if (i + 1) % 1024 == 0 {
                    k::yield_now();
                }
            }
        }
        _ => {
            k::emit(42, 4).result().unwrap();
        }
    }
    k::exit(n)
}
fn create(s: usize) -> k::Reply {
    let q = k::history_create(s, 0, 0, 0, 0, h::MEASURE)
        .result()
        .unwrap();
    assert!(q.a <= h::MAX_ROWS, "rows={} dispatches={}", q.a, q.c);
    k::history_create(s, q.a, q.b, 3, 0, 0)
}
fn meter(tid: usize, n: usize) {
    for i in 1..=4 {
        k::spawn(worker, if i == tid { n } else { 0 }, 1, 0, true)
            .result()
            .unwrap();
    }
    let base = k::memory().a;
    let s = isolated(0, tid);
    let old = info(s, b::DIGEST);
    let held = create(s).result().unwrap().a;
    let bill = k::history_info(held, h::COST, 0);
    let used = match tid {
        1 => bill.c,
        2 => bill.d,
        _ => bill.f,
    };
    assert_eq!(used, n);
    ctl(s, b::DROP, 0);
    assert_eq!(k::memory().a, base);
    // A second independent copy cannot fit in the retention quota.
    let other = isolated(0, tid);
    assert_eq!(create(other).code, err::FULL);
    assert_eq!(k::history_info(0, h::POOL, 0), bill);
    ctl(other, b::DROP, 0);
    let small = isolated(0, 4);
    let second = create(small).result().unwrap();
    ctl(small, b::DROP, 0);
    k::history_ctl(second.a, h::DROP, 0, 0, 0, 0)
        .result()
        .unwrap();
    let out = k::history_derive(held, d::ALL, 0, 0, 0, 5_000_000)
        .result()
        .unwrap();
    assert_eq!((out.a, out.e, out.f), (d::BUILT, 0, 0));
    let new = info(out.b, b::DIGEST);
    assert_eq!((new.a, new.b, new.e), (old.a, old.b, old.e));
    ctl(out.b, b::DROP, 0);
    k::history_ctl(held, h::DROP, 0, 0, 0, 0).result().unwrap();
    assert_eq!(k::history_info(0, h::POOL, 0).a, 0);
    assert_eq!(k::memory().a, base);
    k::println!(
        "POOL tid={} quota={} rows={} bytes={}",
        tid,
        used,
        bill.a,
        bill.b
    );
}
fn overflow(tid: usize, n: usize) {
    for _ in 0..tid {
        k::spawn(worker, n, 1, 0, true).result().unwrap();
    }
    let s = isolated(0, tid);
    let before = k::history_info(0, h::STATS, 0);
    assert_eq!(create(s).code, err::FULL);
    assert_eq!(k::history_info(0, h::STATS, 0), before);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let cap = k::history_info(0, h::CAP, 0).result().unwrap();
    for (tid, n) in [(1, cap.c), (2, cap.d), (3, cap.f)] {
        meter(tid, n);
        assert_eq!(k::reset().a, base);
        overflow(tid, n + 1);
        assert_eq!(k::reset().a, base);
    }
    k::println!(
        "HISTORY LIMITS PASS | operations={} atomic_inputs={} private_blocks={}",
        cap.c,
        cap.d,
        cap.f
    );
    k::exit(0)
}
