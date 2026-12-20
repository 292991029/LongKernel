//! An independently built user-mode scheduling policy. No kernel symbols.
use abi::{sys, Ballot, GUARD, PRIVATE};
use core::{arch::asm, ptr};

// Least laxity first, then closest absolute deadline, then task number.
fn choose(b: &Ballot) -> usize {
    (0..3)
        .filter(|i| b.mask & (1 << i) != 0)
        .min_by_key(|&i| {
            let slack = b.deadline[i] as isize - b.tick as isize - b.work[i] as isize;
            (slack, b.deadline[i], i)
        })
        .unwrap_or(0)
}

pub fn run() -> ! {
    loop {
        let b = unsafe { ptr::read_volatile(PRIVATE as *const Ballot) };
        if b.tick >= b.trigger {
            match b.experiment {
                1 => unsafe {
                    asm!("sd zero, 0({})",in(reg) GUARD,options(nostack));
                },
                2 => loop {
                    core::hint::spin_loop();
                },
                _ => {}
            }
        }
        let id = choose(&b);
        unsafe {
            asm!("ecall",in("a7") sys::CHOOSE,inlateout("a0") id=>_,options(nostack));
        }
    }
}
