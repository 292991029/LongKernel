#![no_std]
#![no_main]

// Booted as an independent raw image via QEMU's -initrd, never linked into the kernel.
const _: &str = include_str!("../../user/link.ld");

use abi::{role, sys, Packet, PRIVATE};
use core::{arch::asm, fmt::Write, panic::PanicInfo, ptr};
mod files;
mod planner;

#[inline(always)]
fn trap(op: usize) -> usize {
    let value;
    unsafe {
        asm!("ecall",in("a7") op,lateout("a0") value,options(nostack));
    }
    value
}

fn incoming() -> Packet {
    unsafe { ptr::read_volatile(PRIVATE as *const Packet) }
}

fn deliver(op: usize, packet: Packet) {
    unsafe {
        ptr::write_volatile(PRIVATE as *mut Packet, packet);
    }
    trap(op);
}

fn tell(args: core::fmt::Arguments<'_>) {
    let mut p = Packet::EMPTY;
    let _ = p.write_fmt(args);
    deliver(sys::PRINT, p);
}

macro_rules! say {
    ($($t:tt)*)=>{tell(format_args!($($t)*))};
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(kind: usize) -> ! {
    if kind == role::PLANNER {
        planner::run()
    }
    if kind == role::FILES {
        files::serve()
    }
    let standalone = kind == role::INIT;
    unsafe {
        asm!("ecall", in("a7") sys::START_PEER, inlateout("a0") role::FILES => _, options(nostack));
    }
    if standalone {
        say!("LongDesk | type help for commands, halt to turn off");
    }
    let mut serial = 0usize;
    loop {
        if standalone {
            let mut prompt = Packet::EMPTY;
            let _ = prompt.write_str("desk> ");
            deliver(sys::READ_LINE, prompt);
        }
        serial += 1;
        let line = incoming();
        let mut words = line.text().split_ascii_whitespace();
        let cmd = words.next().unwrap_or("help");
        match cmd {
            "halt" if standalone => {
                trap(sys::HALT);
            }
            "help" => {
                say!("LongDesk  |  RV64 U-mode shell + RAM service");
                say!("put <name> <text>   cat <name>   ls   rm <name>");
                say!("save   load   crash   info   fib <0..93>");
            }
            "save" => match trap(sys::SAVE) {
                0 => say!("SAVED command={}", serial),
                _ => say!("RESTORED command={}", serial),
            },
            "load" => {
                trap(sys::LOAD);
                say!("No saved workspace");
            }
            "info" => say!(
                "USER shell=A files=B command={} frames={} uptime_us={}",
                serial,
                trap(sys::FRAMES),
                trap(sys::TIME)
            ),
            "fib" => {
                let n = words
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(12)
                    .min(93);
                let (mut a, mut b) = (0usize, 1usize);
                for _ in 0..n {
                    (a, b) = (b, a.wrapping_add(b));
                }
                say!("fib({}) = {}", n, a);
            }
            _ => {
                if trap(sys::SEND) == 0 {
                    let reply = incoming();
                    deliver(sys::PRINT, reply);
                } else {
                    say!("SERVICE RESTORED | last completed file operation retained");
                }
            }
        }
        if !standalone {
            trap(sys::INPUT);
        }
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    unsafe {
        asm!("unimp", options(noreturn));
    }
}
