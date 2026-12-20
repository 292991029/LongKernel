//! A handwritten user task with no SDK calls. Exercise every saved integer
//! register, including gp, tp, t0 (sscratch swap) and the syscall number.
#![no_std]
#![no_main]
use lk::{self as k, event as e, op, policy as p, stop};
core::arch::global_asm!(
    r#"
    .section .text.canary,"ax"
    .globl raw_worker
    .balign 4
raw_worker:
    li x1, 1025
    li sp, 0x40200000
    li x3, 1027
    li x4, 1028
    li x5, 1029
    li x6, 1030
    li x7, 1031
    li x8, 1032
    li x9, 1033
    li x10, 1034
    li x11, 1035
    li x12, 1036
    li x13, 1037
    li x14, 1038
    li x15, 1039
    li x16, 1040
    li a7, 0x4c05
    li x18, 1042
    li x19, 1043
    li x20, 1044
    li x21, 1045
    li x22, 1046
    li x23, 1047
    li x24, 1048
    li x25, 1049
    li x26, 1050
    li x27, 1051
    li x28, 1052
    li x29, 1053
    li x30, 1054
    li x31, 1055
    ecall
    sd tp,-8(sp)
    li a0,350000
1:
    addi a0,a0,-1
    bnez a0,1b
    ld a0,-8(sp)
    mv a1,s11
    li a7,0x4c0b
    ecall
    mv a0,t0
    li a7,0x4c03
    ecall
2:  j 2b
"#
);

extern "C" {
    fn raw_worker() -> !;
}
extern "C" fn entry(_: usize, _: usize) -> ! {
    unsafe { raw_worker() }
}

fn check(after_timer: bool) {
    for i in 0..32 {
        let value = k::reg(1, i).result().unwrap().a;
        match i {
            0 => assert_eq!(value, 0),
            2 => assert_eq!(value, k::STACK_END),
            10 if after_timer => assert!(value > 0 && value <= 350000),
            10..=16 => assert_eq!(value, 0),
            17 => assert_eq!(value, op::YIELD),
            _ => assert_eq!(value, 0x400 + i, "x{}", i),
        }
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let harts = k::info(1).e;
    k::spawn(entry, 0, 1, 0, false).result().unwrap();
    assert_eq!(k::pick(1, 0).c, e::YIELD);
    check(false);
    let before = k::save().result().unwrap();
    let sp_page = k::page(1, k::STACK_END - 8).a;
    assert_eq!(k::pick(1, 0).c, e::TIMER);
    check(true);
    assert_eq!(k::trace(k::head().a, 1).f, 1);
    assert_ne!(k::page(1, k::STACK_END - 8).a, sp_page);
    let inside = k::save().result().unwrap();
    let at = k::reg(1, 32);
    let counter = k::reg(1, 10).a;
    assert_eq!(k::finish(p::RR).a, stop::FINISHED);
    assert_eq!(k::task(1).c, 0x405);
    k::restore(before.a, 0).result().unwrap();
    check(false);
    assert_eq!(k::page(1, k::STACK_END - 8).a, sp_page);
    k::restore(inside.a, 0).result().unwrap();
    check(true);
    assert_eq!(k::reg(1, 32), at);
    assert_eq!(k::reg(1, 10).a, counter);
    if harts >= 2 {
        k::race(p::FIXED, 0, 0, k::ANY, 64, 0).result().unwrap();
        assert_eq!(k::lane(1, 0).a, stop::FINISHED);
        k::adopt(1).result().unwrap();
    } else {
        assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    }
    assert_eq!(k::task(1).c, 0x405);
    assert_eq!(k::commit().a, 1);
    let msg = k::take().result().unwrap();
    assert_eq!((msg.a, msg.b, msg.c), (1, 0x404, 0x41b));
    assert_eq!(k::reset().a, base);
    k::println!(
        "REGISTERS PASS | x0..31 resumed_pc={:#x} counter={} tp={} t0={} s11={} harts={}",
        at.a,
        counter,
        msg.b,
        0x405,
        msg.c,
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
