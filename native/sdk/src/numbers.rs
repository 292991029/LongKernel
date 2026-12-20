//! Single source for numeric ABI constants and the generated C definitions.
pub const ABI_MAJOR: usize = 1;
pub const ABI_MINOR: usize = 2;
pub const IMAGE: usize = 0x40000000;
pub const SHARED: usize = 0x401e0000;
pub const SHARED_PAGES: usize = 2;
pub const CLOCK: usize = 0x401fb000;
pub const STACK_END: usize = 0x40200000;
pub const ANY: usize = 0xffffffffffffffff;
pub const ROOT: usize = 0;

pub mod op {
    pub const INFO: usize = 0x4c00;
    pub const LIMITS: usize = 0x4c01;
    pub const WHO: usize = 0x4c02;
    pub const EXIT: usize = 0x4c03;
    pub const WRITE: usize = 0x4c04;
    pub const YIELD: usize = 0x4c05;
    pub const LOCK: usize = 0x4c06;
    pub const UNLOCK: usize = 0x4c07;
    pub const CALL: usize = 0x4c08;
    pub const RECV: usize = 0x4c09;
    pub const REPLY: usize = 0x4c0a;
    pub const EMIT: usize = 0x4c0b;
    pub const SPAWN: usize = 0x4c10;
    pub const START: usize = 0x4c11;
    pub const TASK: usize = 0x4c12;
    pub const REG: usize = 0x4c13;
    pub const RESET: usize = 0x4c14;
    pub const RUN: usize = 0x4c15;
    pub const PICK: usize = 0x4c16;
    pub const FOLLOW: usize = 0x4c17;
    pub const HEAD: usize = 0x4c18;
    pub const TRACE: usize = 0x4c19;
    pub const READY: usize = 0x4c1a;
    pub const LOAD: usize = 0x4c1b;
    pub const IMAGE_INFO: usize = 0x4c1c;
    pub const PLAN: usize = 0x4c1d;
    pub const LINKS: usize = 0x4c1e;
    pub const SAVE: usize = 0x4c20;
    pub const RESTORE: usize = 0x4c21;
    pub const DROP: usize = 0x4c22;
    pub const MEMORY: usize = 0x4c23;
    pub const PAGE: usize = 0x4c24;
    pub const COMMIT: usize = 0x4c25;
    pub const TAKE: usize = 0x4c26;
    pub const AFFECTED: usize = 0x4c27;
    pub const DIGEST: usize = 0x4c28;
    pub const RACE: usize = 0x4c30;
    pub const LANE: usize = 0x4c31;
    pub const ADOPT: usize = 0x4c32;
    pub const LANE_TRACE: usize = 0x4c33;
}

pub mod feature {
    pub const DISPATCH: usize = 1;
    pub const IPC: usize = 2;
    pub const COW: usize = 4;
    pub const LOCAL: usize = 8;
    pub const COMMIT: usize = 16;
    pub const HART_RACE: usize = 32;
    pub const IMAGES: usize = 64;
    pub const EARLY_STOP: usize = 128;
    pub const DIGEST: usize = 256;
    pub const SHARED: usize = 512;
}

pub mod policy {
    pub const FIXED: usize = 1;
    pub const PI: usize = 2;
    pub const RR: usize = 3;
    pub const EDF: usize = 4;
    pub const ONCE: usize = 5;
    pub const FOLLOW: usize = 6;
    pub const BUG: usize = 0x4000_0000_0000_0000;
    pub const FIRST: usize = 0x8000_0000_0000_0000;
}

pub mod state {
    pub const EMPTY: usize = 0;
    pub const READY: usize = 1;
    pub const PARKED: usize = 2;
    pub const BLOCKED: usize = 3;
    pub const SEND: usize = 4;
    pub const RECV: usize = 5;
    pub const REPLY: usize = 6;
    pub const DONE: usize = 7;
    pub const FAULT: usize = 8;
}

pub mod event {
    pub const NONE: usize = 0;
    pub const TIMER: usize = 1;
    pub const EXIT: usize = 2;
    pub const YIELD: usize = 3;
    pub const LOCK: usize = 4;
    pub const WAIT: usize = 5;
    pub const UNLOCK: usize = 6;
    pub const CALL: usize = 7;
    pub const RECV: usize = 8;
    pub const REPLY: usize = 9;
    pub const EMIT: usize = 10;
    pub const FAULT: usize = 11;
    pub const LIMIT: usize = 12;
    pub const OTHER: usize = 13;
    pub const COW: usize = 14;
    pub const ROLLBACK: usize = 15;
    pub const ADOPT: usize = 16;
    /// An early-stop IPI interrupted an in-flight dispatch (trace only).
    pub const CANCELLED: usize = 17;
    pub const RACE: usize = 18;
}

pub mod stop {
    pub const EVENT: usize = 1;
    pub const STEPS: usize = 2;
    pub const BUDGET: usize = 3;
    pub const FINISHED: usize = 4;
    pub const BLOCKED: usize = 5;
    pub const FAULT: usize = 6;
    pub const READY: usize = 7;
    pub const CANCELLED: usize = 8;
    pub const RACE: usize = 9;
}

pub mod err {
    pub const ARG: isize = -1;
    pub const VERSION: isize = -2;
    pub const STATE: isize = -3;
    pub const NOENT: isize = -4;
    pub const FULL: isize = -5;
    pub const STALE: isize = -6;
    pub const NOSYS: isize = -7;
    pub const BUSY: isize = -8;
    pub const CYCLE: isize = -9;
    pub const OFFLINE: isize = -10;
    pub const RANGE: isize = -11;
    pub const PEER: isize = -12;
}
