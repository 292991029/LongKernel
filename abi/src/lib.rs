//! Shared constants. User tasks enter at IMAGE and use RV64 registers a0,a1,a7.
#![no_std]

pub const IMAGE: usize = 0x4000_0000;
pub const CLOCK: usize = 0x401f_b000;
pub const PRIVATE: usize = 0x401f_c000;
pub const GUARD: usize = 0x401f_d000;
pub const STACK_END: usize = 0x4020_0000;

pub mod role {
    pub const SPIN: usize = 1;
    pub const AUDIO: usize = 2;
    pub const HOLDER: usize = 3;
    pub const UPSTREAM: usize = 4;
    pub const CLIENT: usize = 5;
    pub const WORKER: usize = 6;
    pub const PERIODIC: usize = 7;
    pub const SHELL: usize = 8;
    pub const FILES: usize = 9;
    pub const PLANNER: usize = 10;
    pub const INIT: usize = 11;
}

pub mod sys {
    pub const EXIT: usize = 0;
    pub const LOCK: usize = 1;
    pub const UNLOCK: usize = 2;
    pub const START: usize = 3;
    pub const CALL: usize = 4;
    pub const RECEIVE: usize = 5;
    pub const REPLY: usize = 6;
    pub const PRINT: usize = 8;
    pub const INPUT: usize = 9;
    pub const SEND: usize = 10;
    pub const ANSWER: usize = 11;
    pub const SAVE: usize = 12;
    pub const LOAD: usize = 13;
    pub const TIME: usize = 14;
    pub const FRAMES: usize = 15;
    pub const CHOOSE: usize = 16;
    pub const START_PEER: usize = 17;
    pub const READ_LINE: usize = 18;
    pub const HALT: usize = 19;
}

/// A single scheduling decision for the three periodic producers.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Ballot {
    pub tick: usize,
    pub mask: usize,
    pub deadline: [usize; 3],
    pub work: [usize; 3],
    pub trigger: usize,
    pub experiment: usize,
}

/// The first bytes of a task's private data page form a small message window.
#[derive(Copy, Clone)]
#[repr(C)]
pub struct Packet {
    pub len: u8,
    pub bytes: [u8; 223],
}

impl Packet {
    pub const EMPTY: Self = Self {
        len: 0,
        bytes: [0; 223],
    };

    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }
}

impl core::fmt::Write for Packet {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let old = self.len as usize;
        let mut n = s.len().min(self.bytes.len() - old);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.bytes[old..old + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len = (old + n) as u8;
        Ok(())
    }
}
