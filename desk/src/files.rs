//! The store lives entirely on this task's private U-mode stack.
use super::{deliver, incoming};
use abi::{sys, Packet, GUARD};
use core::{arch::asm, fmt::Write};

#[derive(Copy, Clone)]
struct File {
    name: [u8; 20],
    len: u8,
    data: Packet,
}

impl File {
    const EMPTY: Self = Self {
        name: [0; 20],
        len: 0,
        data: Packet::EMPTY,
    };
    fn key(&self) -> &str {
        core::str::from_utf8(&self.name[..self.len as usize]).unwrap_or("")
    }
}

pub fn serve() -> ! {
    let mut files = [File::EMPTY; 8];
    loop {
        let request = incoming();
        let mut reply = Packet::EMPTY;
        process(&mut files, &request, &mut reply);
        deliver(sys::ANSWER, reply);
    }
}

#[inline(never)]
fn process(files: &mut [File], request: &Packet, reply: &mut Packet) {
    let text = request.text().trim();
    let (cmd, rest) = text.split_once(' ').unwrap_or((text, ""));
    let (key, value) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
    let index = files.iter().position(|f| f.len > 0 && f.key() == key);
    match cmd {
        "ls" => {
            let mut count = 0;
            for f in files.iter().filter(|f| f.len != 0) {
                let _ = write!(reply, "{}  ", f.key());
                count += 1;
            }
            let _ = write!(reply, "({}/8)", count);
        }
        "put" => {
            if key.is_empty() || key.len() > 20 {
                let _ = write!(reply, "Use a name of 1..20 UTF-8 bytes");
                return;
            }
            let free = || files.iter().position(|f| f.len == 0);
            if let Some(i) = index.or_else(free) {
                let f = &mut files[i];
                f.len = key.len() as u8;
                f.name[..key.len()].copy_from_slice(key.as_bytes());
                f.data = Packet::EMPTY;
                let _ = f.data.write_str(value);
                let _ = write!(reply, "WROTE {} bytes={}", key, f.data.len);
            } else {
                let _ = write!(reply, "No free slots");
            }
        }
        "cat" | "rm" => {
            if let Some(i) = index {
                if cmd == "cat" {
                    *reply = files[i].data;
                } else {
                    files[i] = File::EMPTY;
                    let _ = write!(reply, "REMOVED {}", key);
                }
            } else {
                let _ = write!(reply, "No file named {}", key);
            }
        }
        "crash" => unsafe {
            asm!("sd zero,0({})",in(reg) GUARD,options(nostack));
        },
        _ => {
            let _ = write!(reply, "Unknown command. Type help");
        }
    }
}
