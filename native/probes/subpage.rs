//! Sub-page 64-bit word-level race detection, RV64A atomics, and word-level
//! causal partial rollback on LongKernel ABI 1.4 (Trap-and-Emulate).
#![no_std]
#![no_main]
use core::ptr::{read_volatile, write_volatile};
use lk::{self as k, event as e, policy as p, stop};

const W0: *mut u64 = k::SHARED as *mut u64;
const W1: *mut u64 = (k::SHARED + 8) as *mut u64;
const W2: *mut u64 = (k::SHARED + 16) as *mut u64;
const W3: *mut u64 = (k::SHARED + 24) as *mut u64;
const W4: *mut u64 = (k::SHARED + 32) as *mut u64;
const W5: *mut u64 = (k::SHARED + 40) as *mut u64;
const W6: *mut u64 = (k::SHARED + 48) as *mut u64;
const W7: *mut u64 = (k::SHARED + 56) as *mut u64;
const W8: *mut u64 = (k::SHARED + 64) as *mut u64;
const P1: *mut u64 = (k::SHARED + 4096) as *mut u64;

#[inline(always)]
fn amo_add_d(ptr: *mut u64, val: u64) -> u64 {
    let old: u64;
    unsafe {
        core::arch::asm!(
            "amoadd.d {old}, {val}, ({ptr})",
            old = out(reg) old,
            val = in(reg) val,
            ptr = in(reg) ptr,
            options(nostack),
        );
    }
    old
}

#[inline(always)]
fn amo_add_d_aq(ptr: *mut u64, val: u64) -> u64 {
    let old: u64;
    unsafe {
        core::arch::asm!(
            "amoadd.d.aq {old}, {val}, ({ptr})",
            old = out(reg) old,
            val = in(reg) val,
            ptr = in(reg) ptr,
            options(nostack),
        );
    }
    old
}

#[inline(always)]
fn amo_swap_d_rl_x0(ptr: *mut u64, val: u64) {
    unsafe {
        core::arch::asm!(
            "amoswap.d.rl zero, {val}, ({ptr})",
            val = in(reg) val,
            ptr = in(reg) ptr,
            options(nostack),
        );
    }
}

#[inline(always)]
fn amo_swap_d_x0(ptr: *mut u64, val: u64) {
    unsafe {
        core::arch::asm!(
            "amoswap.d zero, {val}, ({ptr})",
            val = in(reg) val,
            ptr = in(reg) ptr,
            options(nostack),
        );
    }
}

#[inline(always)]
fn lr_sc_d(ptr: *mut u64, val: u64) -> u64 {
    let status: u64;
    unsafe {
        core::arch::asm!(
            "lr.d.aq t0, ({ptr})",
            "sc.d.rl {status}, {val}, ({ptr})",
            ptr = in(reg) ptr,
            val = in(reg) val,
            status = out(reg) status,
            out("t0") _,
            options(nostack),
        );
    }
    status
}

// A byte store at +3 overlaps the four-byte reservation. A store at +4
// shares the same history word but leaves that reservation untouched.
fn reservation_boundary(offset: usize) -> (usize, usize) {
    let status: usize;
    let second: usize;
    unsafe {
        core::arch::asm!(
            "lr.w.aqrl zero, ({base})",
            "sb {byte}, 0({target})",
            "sc.w.aqrl {status}, {value}, ({base})",
            "sc.w {second}, zero, ({base})",
            base = in(reg) W8,
            target = in(reg) W8 as usize + offset,
            byte = in(reg) 0x7busize,
            value = in(reg) 0x2468_ace0usize,
            status = out(reg) status,
            second = out(reg) second,
            options(nostack),
        );
    }
    (status, second)
}

extern "C" fn worker(role: usize, _: usize) -> ! {
    match role {
        // Test 1: adjacent words on page 0 without locks (0 false sharing)
        0 => unsafe {
            write_volatile(W0, 11);
            k::exit(read_volatile(W0) as usize);
        },
        1 => unsafe {
            write_volatile(W1, 22);
            k::exit(read_volatile(W1) as usize);
        },
        // Test 2: writer of W1, then reader of W0 (benign) followed by W1 (racing)
        2 => unsafe {
            write_volatile(W1, 99);
            k::exit(99);
        },
        3 => unsafe {
            let a = read_volatile(W0);
            let b = read_volatile(W1);
            k::exit((a + b) as usize);
        },
        // Test 3: silent store on W2
        4 => unsafe {
            k::exit(read_volatile(W2) as usize);
        },
        5 => unsafe {
            write_volatile(W2, 0);
            k::exit(0);
        },
        // Test 4A: word-level partial rollback on W0 / W1
        6 => unsafe {
            write_volatile(W0, 100);
            k::exit(100);
        },
        7 => unsafe {
            write_volatile(W1, 200);
            k::exit(200);
        },
        8 => unsafe {
            let a = read_volatile(W0);
            let b = read_volatile(W1);
            k::exit(((a << 16) | b) as usize);
        },
        // Test 4B: ReadVc upgrade + partial rollback reader preservation on W3
        9 => unsafe {
            let _ = read_volatile(W3);
            k::yield_now();
            k::exit(0);
        },
        10 => unsafe {
            let _ = read_volatile(W3);
            k::yield_now();
            write_volatile(W3, 55);
            k::exit(55);
        },
        // Test 5: sub-word sign/zero extension, sd zero, misaligned cross-word
        11 => unsafe {
            let base = k::SHARED as *mut u8;
            write_volatile(base.add(0) as *mut i8, -128);
            let s8: i64;
            let u8v: u64;
            core::arch::asm!(
                "lb {s}, 0({p})",
                "lbu {u}, 0({p})",
                p = in(reg) base,
                s = out(reg) s8,
                u = out(reg) u8v,
                options(nostack),
            );
            assert_eq!(s8, -128);
            assert_eq!(u8v, 128);

            write_volatile(base.add(2) as *mut i16, -32768);
            let s16: i64;
            let u16v: u64;
            core::arch::asm!(
                "lh {s}, 2({p})",
                "lhu {u}, 2({p})",
                p = in(reg) base,
                s = out(reg) s16,
                u = out(reg) u16v,
                options(nostack),
            );
            assert_eq!(s16, -32768);
            assert_eq!(u16v, 32768);

            write_volatile(base.add(4) as *mut i32, i32::MIN);
            let s32: i64;
            let u32v: u64;
            core::arch::asm!(
                "lw {s}, 4({p})",
                "lwu {u}, 4({p})",
                p = in(reg) base,
                s = out(reg) s32,
                u = out(reg) u32v,
                options(nostack),
            );
            assert_eq!(s32, i32::MIN as i64);
            assert_eq!(u32v, 0x8000_0000u64);

            // Verify sd zero reads x0 as 0 (not hart ID)
            write_volatile(W0, 0xdead_beef_cafe_babe);
            core::arch::asm!("sd zero, 0({p})", p = in(reg) W0, options(nostack));
            assert_eq!(read_volatile(W0), 0);
            k::exit(1);
        },
        12 => unsafe {
            let _ = read_volatile(W1);
            k::exit(0);
        },
        13 => unsafe {
            // Explicit unaligned 4-byte `sw` at SHARED+6 spans W0 and W1
            let p = k::SHARED + 6;
            let v: u32 = 0x1122_3344;
            core::arch::asm!("sw {v}, 0({p})", v = in(reg) v, p = in(reg) p, options(nostack));
            k::exit(0);
        },
        // Test 6A: concurrent amoadd.d on W4 (race-free)
        14 => {
            let _ = amo_add_d(W4, 7);
            k::exit(7);
        }
        15 => {
            let _ = amo_add_d(W4, 13);
            k::exit(13);
        }
        // Test 6B: mixed atomic + plain read on W5 (race)
        16 => {
            let _ = amo_add_d(W5, 5);
            k::exit(5);
        }
        17 => unsafe {
            k::exit(read_volatile(W5) as usize);
        },
        // Test 6C: lock-free release-acquire on W6 (data) + W7 (flag)
        18 => unsafe {
            write_volatile(W6, 0x1234_5678);
            amo_swap_d_rl_x0(W7, 1);
            k::exit(1);
        },
        19 => unsafe {
            let flag = amo_add_d_aq(W7, 0);
            assert_eq!(flag, 1);
            k::exit(read_volatile(W6) as usize);
        },
        // Test 6D: relaxed atomics do NOT synchronize plain W6
        20 => unsafe {
            write_volatile(W6, 0x8765_4321);
            amo_swap_d_x0(W7, 1);
            k::exit(1);
        },
        21 => unsafe {
            let flag = amo_add_d(W7, 0);
            assert_eq!(flag, 1);
            k::exit(read_volatile(W6) as usize);
        },
        // Test 6E: lr.d / sc.d + mismatched address/width sc failure
        22 => unsafe {
            assert_eq!(lr_sc_d(W8, 0x55aa), 0);
            let bad_addr: u64;
            let bad_width: u64;
            let p0 = W8 as usize;
            let p4 = W8 as usize + 4;
            core::arch::asm!(
                "lr.w t0, ({p0})",
                "sc.w {bad_addr}, zero, ({p4})",
                "lr.w t0, ({p0})",
                "sc.d {bad_width}, zero, ({p0})",
                p0 = in(reg) p0,
                p4 = in(reg) p4,
                bad_addr = out(reg) bad_addr,
                bad_width = out(reg) bad_width,
                out("t0") _,
                options(nostack),
            );
            assert_ne!(bad_addr, 0);
            assert_ne!(bad_width, 0);
            assert_eq!(read_volatile(W8), 0x55aa);
            k::exit(read_volatile(W8) as usize);
        },
        // Test 7 distractor on P1
        23 => unsafe {
            k::burn(4);
            k::lock(1).result().unwrap();
            let v = read_volatile(P1) + 1;
            write_volatile(P1, v);
            k::unlock(1).result().unwrap();
            k::exit(v as usize);
        },
        24 => unsafe {
            // A timer between LR and SC may also clear the reservation.
            let mut succeeded = false;
            for _ in 0..16 {
                let (first, second) = reservation_boundary(4);
                assert_ne!(second, 0);
                if first == 0 {
                    succeeded = true;
                    break;
                }
            }
            assert!(succeeded);
            assert_eq!(read_volatile(W8), 0x007b_2468_ace0);
            let (first, second) = reservation_boundary(3);
            assert_ne!(first, 0);
            assert_ne!(second, 0);
            assert_eq!(read_volatile(W8), 0x007b_7b68_ace0);
            k::exit(24)
        },
        _ => k::exit(255),
    }
}

fn spawn(role: usize, prio: usize, parked: bool) {
    k::spawn(worker, role, prio, 0, parked).result().unwrap();
}

fn run_race() -> k::Reply {
    k::run(p::FIXED, e::RACE, 0, k::ANY, 64, 0)
        .result()
        .unwrap()
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert!(k::info(1).c & k::feature::SUBPAGE != 0);
    let base = k::memory().a;

    // 1. Zero false sharing on adjacent words of page 0
    spawn(0, 2, false);
    spawn(1, 1, false);
    let r1 = run_race();
    assert_eq!(r1.a, stop::FINISHED);
    assert_eq!((k::task(1).c, k::task(2).c), (11, 22));
    k::reset().result().unwrap();

    // 2. Multi-read in a single dispatch reports exact conflict PC & byte VA (W1)
    spawn(2, 10, false);
    spawn(3, 5, false);
    let r2 = run_race();
    assert_eq!((r2.a, r2.b), (stop::RACE, 2));
    let seq2 = k::head().a;
    let tr4 = k::trace(seq2, 4).result().unwrap();
    let tr5 = k::trace(seq2, 5).result().unwrap();
    assert_eq!((tr5.b, tr5.c, tr5.d, tr5.e), (W1 as usize, 0, 0, 1));
    assert_ne!(tr5.a, tr4.c);
    let race_pc = tr5.a;
    let race_va = tr5.b;
    k::println!("subpage race_pc={:#x} race_va={:#x}", race_pc, race_va);
    k::reset().result().unwrap();

    // 3. Silent store race on W2
    spawn(4, 10, false);
    spawn(5, 5, false);
    let r3 = run_race();
    assert_eq!((r3.a, r3.b), (stop::RACE, 2));
    let tr5_s = k::trace(k::head().a, 5).result().unwrap();
    assert_eq!((tr5_s.b, tr5_s.d, tr5_s.e), (W2 as usize, 1, 1));
    k::reset().result().unwrap();

    // 4A. Word-level partial rollback on same page 0
    spawn(6, 10, false);
    spawn(7, 5, false);
    spawn(8, 1, true);
    let m4a = k::save().result().unwrap().a;
    k::pick(1, 0).result().unwrap();
    k::pick(2, 0).result().unwrap();
    assert_eq!(k::affected(m4a, k::mask(2)).result().unwrap().a, k::mask(2));
    assert_eq!(k::restore(m4a, k::mask(2)).result().unwrap().a, k::mask(2));
    assert_eq!(k::task(1).c, 100);
    k::start(3).result().unwrap();
    k::pick(3, 0).result().unwrap();
    assert_eq!(k::task(3).c, 100 << 16);
    k::reset().result().unwrap();

    // 4B. Partial rollback preserves surviving reader T1 on a multi-reader word.
    spawn(9, 10, false);
    spawn(10, 5, false);
    let m4b = k::save().result().unwrap().a;
    k::pick(1, 0).result().unwrap();
    k::pick(2, 0).result().unwrap();
    assert_eq!(k::affected(m4b, k::mask(2)).result().unwrap().a, k::mask(2));
    assert_eq!(k::restore(m4b, k::mask(2)).result().unwrap().a, k::mask(2));
    k::pick(2, 0).result().unwrap();
    let r4b = k::pick(2, 0).result().unwrap();
    assert_eq!(r4b.c, e::EXIT);
    let tr5_4b = k::trace(k::head().a, 5).result().unwrap();
    assert_eq!((tr5_4b.b, tr5_4b.d, tr5_4b.e), (W3 as usize, 1, 1));
    k::reset().result().unwrap();

    // 5. Sub-word sign/zero extension, sd zero, and misaligned cross-word store
    spawn(11, 1, false);
    assert_eq!(run_race().a, stop::FINISHED);
    assert_eq!(k::task(1).c, 1);
    k::reset().result().unwrap();

    spawn(12, 10, false);
    spawn(13, 5, false);
    let r5 = run_race();
    assert_eq!((r5.a, r5.b), (stop::RACE, 2));
    let tr5_m = k::trace(k::head().a, 5).result().unwrap();
    assert_eq!((tr5_m.b, tr5_m.d, tr5_m.e), (k::SHARED + 6, 1, 1));
    k::reset().result().unwrap();

    // 6A. Concurrent amoadd.d is race-free
    spawn(14, 2, false);
    spawn(15, 1, false);
    assert_eq!(run_race().a, stop::FINISHED);
    k::reset().result().unwrap();

    // 6B. Mixed amoadd.d + plain load reports a race on W5
    spawn(16, 10, false);
    spawn(17, 5, false);
    let r6b = run_race();
    assert_eq!((r6b.a, r6b.b), (stop::RACE, 2));
    assert_eq!(k::trace(k::head().a, 5).b, W5 as usize);
    k::reset().result().unwrap();

    // 6C. Lock-free release-acquire synchronizes plain W6
    spawn(18, 10, false);
    spawn(19, 5, false);
    assert_eq!(run_race().a, stop::FINISHED);
    assert_eq!(k::task(2).c, 0x1234_5678);
    k::reset().result().unwrap();

    // 6D. Relaxed atomics do NOT synchronize plain W6
    spawn(20, 10, false);
    spawn(21, 5, false);
    let r6d = run_race();
    assert_eq!((r6d.a, r6d.b), (stop::RACE, 2));
    assert_eq!(k::trace(k::head().a, 5).b, W6 as usize);
    k::reset().result().unwrap();

    // 6E. lr.d.aq / sc.d.rl
    spawn(22, 1, false);
    assert_eq!(run_race().a, stop::FINISHED);
    assert_eq!(k::task(1).c, 0x55aa);
    k::reset().result().unwrap();
    spawn(24, 1, false);
    assert_eq!(run_race().a, stop::FINISHED);
    assert_eq!(k::task(1).c, 24);
    k::reset().result().unwrap();

    // 7. 4-hart parallel RACE | FIRST | BUG on word offset W1
    let mut cancelled = 0usize;
    if harts >= 4 {
        spawn(2, 10, false);
        spawn(3, 5, false);
        spawn(23, 1, false);
        let cfg = p::FIXED
            | (p::FIXED << 8)
            | (p::FIXED << 16)
            | k::race_seed(1, 3)
            | k::race_seed(2, 1)
            | k::race_seed(3, 2)
            | p::FIRST
            | p::BUG;
        let trial = k::race(cfg, e::RACE, 0, k::ANY, 64, 0).result().unwrap();
        let winner = trial.f;
        assert!(winner == 2 || winner == 3);
        assert_eq!(k::lane(winner, 0).a, stop::RACE);
        for h in 1..=3 {
            if h != winner && k::lane(h, 0).a == stop::CANCELLED {
                cancelled += 1;
            }
        }
        assert!(cancelled >= 1);
        k::adopt(winner).result().unwrap();
        let race_seq = k::trace(k::head().a, 0).b;
        assert_eq!(k::trace(race_seq, 5).b, W1 as usize);
        k::reset().result().unwrap();
    }

    assert_eq!(k::memory().a, base);
    k::println!(
        "SUBPAGE PASS | false_sharing=0 multi_read=ok silent_store=ok word_rollback=ok atomics=ok race_pc={:#x} race_va={:#x} harts={} cancelled={}",
        race_pc,
        race_va,
        harts,
        cancelled
    );
    k::exit(0)
}

#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
