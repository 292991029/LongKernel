use core::{
    fmt, ptr,
    sync::atomic::{AtomicBool, Ordering},
};

const BASE: usize = 0x1000_0000;
const STATUS: usize = BASE + 5;
const IER: usize = BASE + 1;
// QEMU virt, hart 0 S-mode PLIC context (context 1).
const PLIC: usize = 0x0c00_0000;
const IRQ: usize = 10;
const ENABLE: usize = PLIC + 0x2080;
const THRESHOLD: usize = PLIC + 0x201000;
const CLAIM: usize = THRESHOLD + 4;

pub fn init() {
    unsafe {
        ptr::write_volatile(IER as *mut u8, 0);
        ptr::write_volatile((BASE + 2) as *mut u8, 0x07);
        ptr::write_volatile((PLIC + IRQ * 4) as *mut u32, 1);
        ptr::write_volatile(ENABLE as *mut u32, 1 << IRQ);
        ptr::write_volatile(THRESHOLD as *mut u32, 0);
    }
}

pub fn wait_input() {
    unsafe {
        // Data arriving just before WFI also asserts the level-triggered RX IRQ.
        ptr::write_volatile(IER as *mut u8, 1);
        crate::arch::wait_external();
        let source = ptr::read_volatile(CLAIM as *const u32);
        ptr::write_volatile(IER as *mut u8, 0);
        if source != 0 {
            ptr::write_volatile(CLAIM as *mut u32, source);
        }
    }
}

pub fn read_line(buffer: &mut [u8]) -> &str {
    let mut n = 0;
    loop {
        let Some(byte) = get() else {
            wait_input();
            continue;
        };
        match byte {
            b'\r' | b'\n' if n != 0 => {
                let text = core::str::from_utf8(&buffer[..n]).unwrap_or("");
                crate::log!("{}", text);
                return text;
            }
            8 | 127 => {
                n = n.saturating_sub(1);
                while n > 0 && buffer[n] & 0xc0 == 0x80 {
                    n -= 1;
                }
            }
            0x20..=0xff if n < buffer.len() => {
                buffer[n] = byte;
                n += 1;
            }
            _ => {}
        }
    }
}

fn get() -> Option<u8> {
    unsafe {
        if ptr::read_volatile(STATUS as *const u8) & 1 == 0 {
            return None;
        }
        Some(ptr::read_volatile(BASE as *const u8))
    }
}

pub fn put(byte: u8) {
    unsafe {
        while ptr::read_volatile(STATUS as *const u8) & 0x20 == 0 {
            core::hint::spin_loop();
        }
        ptr::write_volatile(BASE as *mut u8, byte);
    }
}

struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            if byte == b'\n' {
                put(b'\r');
            }
            put(byte);
        }
        Ok(())
    }
}

static PRINT_LOCK: AtomicBool = AtomicBool::new(false);

pub fn print(args: fmt::Arguments<'_>) {
    use fmt::Write;
    while PRINT_LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    let _ = Console.write_fmt(args);
    PRINT_LOCK.store(false, Ordering::Release);
}

#[macro_export]
macro_rules! out {
    ($($arg:tt)*) => { $crate::uart::print(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! log {
    () => { $crate::out!("\n") };
    ($fmt:literal $(, $($rest:tt)*)?) => { $crate::out!(concat!($fmt, "\n") $(, $($rest)*)?) };
}

pub fn poweroff(code: u32) -> ! {
    let value = if code == 0 {
        0x5555
    } else {
        (code << 16) | 0x3333
    };
    unsafe {
        ptr::write_volatile(0x0010_0000 as *mut u32, value);
    }
    loop {
        core::hint::spin_loop();
    }
}
