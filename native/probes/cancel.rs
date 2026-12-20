//! Interrupt a running task, verify its last partial dispatch, and leave the
//! winning alternative available after an attempt to adopt the cancelled one.
#![no_std]
#![no_main]

use lk::{self as k, err, event as e, policy as p, stop};

extern "C" fn task(_: usize, id: usize) -> ! {
    if id == 1 {
        k::burn(8);
    } else {
        // Leave enough time for the first hart to enter U mode in count mode.
        unsafe {
            core::arch::asm!("li t0,12000","2:","addi t0,t0,-1","bnez t0,2b",out("t0") _,options(nostack));
        }
    }
    k::exit(0)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    assert!(k::info(1).e >= 3, "use --harts 3 or 4");
    let base = k::memory().a;
    k::spawn(task, 0, 1, 0, false).result().unwrap();
    k::spawn(task, 0, 2, 0, false).result().unwrap();
    let mark = k::save().result().unwrap();
    let head = k::head();
    let before = k::reg(1, 32);
    let cfg = p::FIXED | (p::FIXED << 8) | k::race_seed(1, 1) | k::race_seed(2, 2) | p::FIRST;
    let race = k::race(cfg, e::EXIT, 2, k::ANY, 64, 0).result().unwrap();
    assert_eq!(race.f, 2);
    let lost = k::lane(1, 0).result().unwrap();
    let cpu = k::lane(1, 2).result().unwrap().d;
    let winner = k::lane(2, 0).result().unwrap();
    assert_eq!((lost.a, winner.a), (stop::CANCELLED, stop::EVENT));
    let rejected = k::adopt(1);
    k::println!(
        "interrupted hart=1 steps={} cpu={} adopt={}",
        lost.e,
        cpu,
        rejected.code
    );
    assert_eq!(rejected.code, err::STATE);
    assert_eq!(k::head(), head);
    assert_eq!(k::reg(1, 32), before);
    assert_eq!(k::lane(1, 0), lost);
    assert_eq!(k::lane(2, 0), winner);
    assert_eq!(k::affected(mark.a, 1).a, 1);
    assert!(cpu > 0 && lost.e > 0);
    assert_eq!(k::lane(1, 1).b, lost.e);
    let mut charged = 0;
    for i in 1..=lost.e {
        let step = k::lane_trace(1, i, 3).result().unwrap();
        assert_eq!(step.f, 1);
        charged += step.a;
    }
    assert_eq!(charged, cpu);
    let last = k::lane_trace(1, lost.e, 0).result().unwrap();
    let trap = k::lane_trace(1, lost.e, 2).result().unwrap();
    assert_eq!((last.c, last.f), (1, lost.c));
    assert_eq!(lost.c, e::CANCELLED);
    assert_eq!(trap.c, (1usize << 63) | 1);
    k::adopt(2).result().unwrap();
    assert_eq!(k::lane(1, 0).code, err::STALE);
    assert_eq!(k::task(1).d, 0);
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    assert_eq!(k::reset().a, base);
    k::println!(
        "CANCEL PASS | stop={} event={} trace_steps={} cpu={} ipi_pc={:#x} adopt={} winner={}",
        lost.a,
        last.f,
        lost.e,
        cpu,
        trap.b,
        rejected.code,
        race.f
    );
    k::exit(0)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
