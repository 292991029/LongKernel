#![no_std]
#![no_main]

const _: &str = include_str!("../link.ld");

use abi::{role, sys, CLOCK, GUARD, PRIVATE};
use core::{arch::asm, panic::PanicInfo, ptr};

#[inline(always)]
fn call(op: usize, value: usize) -> usize {
    let mut a0 = value;
    unsafe {
        asm!("ecall", inlateout("a0") a0, in("a7") op, options(nostack));
    }
    a0
}

// CLOCK is incremented on timer interrupts, exclusively for the running task.
// There is deliberately no yield or ecall inside this loop.
#[inline(never)]
fn compute(until: usize) {
    unsafe {
        while ptr::read_volatile(CLOCK as *const usize) < until {
            asm!("nop", options(nomem, nostack));
        }
    }
}

fn exit(value: usize) -> ! {
    call(sys::EXIT, value);
    loop {
        core::hint::spin_loop();
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(kind: usize, work: usize, option: usize, tag: usize) -> ! {
    // Same virtual address in every task. A read after preemption is observable at exit.
    unsafe { ptr::write_volatile(PRIVATE as *mut usize, tag) };
    match kind {
        role::SPIN | role::PERIODIC => compute(work),
        role::UPSTREAM => {
            call(sys::LOCK, 1);
            call(sys::START, 1);
            compute(work);
            call(sys::UNLOCK, 1);
        }
        role::HOLDER => {
            call(sys::LOCK, 0);
            call(sys::START, 0);
            if option != 0 {
                call(sys::LOCK, 1);
            }
            compute(work);
            if option != 0 {
                call(sys::UNLOCK, 1);
            }
            call(sys::UNLOCK, 0);
        }
        role::AUDIO => {
            call(sys::LOCK, 0);
            compute(work);
            call(sys::UNLOCK, 0);
        }
        role::CLIENT => {
            let mut total: usize = 0;
            for i in 0..work {
                total = total.wrapping_add(call(sys::CALL, option + i));
            }
            exit(total);
        }
        role::WORKER => {
            let mut i = 0;
            loop {
                let value = call(sys::RECEIVE, 0);
                if value == usize::MAX {
                    break;
                }
                i += 1;
                compute(i);
                if i == option {
                    // Deliberate, reproducible store into our unmapped stack guard.
                    unsafe {
                        asm!("sd zero, 0({})", in(reg) GUARD, options(nostack));
                    }
                }
                call(sys::REPLY, value.wrapping_mul(3).wrapping_add(1));
            }
        }
        _ => exit(usize::MAX),
    }
    exit(unsafe { ptr::read_volatile(PRIVATE as *const usize) })
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(usize::MAX)
}
