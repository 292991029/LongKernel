//! Single source for numeric ABI constants and the generated C definitions.
pub const ABI_MAJOR: usize = 1;
pub const ABI_MINOR: usize = 15;
pub const IMAGE: usize = 0x40000000;
pub const SHARED: usize = 0x401e0000;
pub const SHARED_PAGES: usize = 2;
pub const CLOCK: usize = 0x401fb000;
pub const STACK_END: usize = 0x40200000;
pub const ANY: usize = 0xffffffffffffffff;
pub const ROOT: usize = 0;
pub const INPUT_MAX: usize = 65536;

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
    pub const BLK_READ: usize = 0x4c0c;
    pub const BLK_WRITE: usize = 0x4c0d;
    pub const BLK_FLUSH: usize = 0x4c0e;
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
    pub const INPUT: usize = 0x4c1f;
    pub const SAVE: usize = 0x4c20;
    pub const RESTORE: usize = 0x4c21;
    pub const DROP: usize = 0x4c22;
    pub const MEMORY: usize = 0x4c23;
    pub const PAGE: usize = 0x4c24;
    pub const COMMIT: usize = 0x4c25;
    pub const TAKE: usize = 0x4c26;
    pub const AFFECTED: usize = 0x4c27;
    pub const DIGEST: usize = 0x4c28;
    pub const DISK: usize = 0x4c29;
    pub const SNAP_STATS: usize = 0x4c2a;
    pub const CAUSE: usize = 0x4c2b;
    pub const ADVANCE: usize = 0x4c2c;
    pub const GUARD: usize = 0x4c2d;
    pub const ATTEMPT: usize = 0x4c2e;
    pub const ADAPT: usize = 0x4c2f;
    pub const RACE: usize = 0x4c30;
    pub const LANE: usize = 0x4c31;
    pub const ADOPT: usize = 0x4c32;
    pub const LANE_TRACE: usize = 0x4c33;
    pub const HINT: usize = 0x4c34;
    pub const INFER: usize = 0x4c35;
    pub const RULE: usize = 0x4c36;
    pub const GRAPH: usize = 0x4c37;
    pub const GRAPH_INFO: usize = 0x4c38;
    pub const CONTEXT: usize = 0x4c39;
    pub const CONDITION: usize = 0x4c3a;
    pub const BRANCH_CREATE: usize = 0x4c3b;
    pub const BRANCH_RUN: usize = 0x4c3c;
    pub const BRANCH_INFO: usize = 0x4c3d;
    pub const BRANCH_CTL: usize = 0x4c3e;
    pub const BRANCH_MERGE: usize = 0x4c3f;
    pub const MERGE_INFO: usize = 0x4c40;
    pub const BRANCH_DERIVE: usize = 0x4c41;
    pub const DERIVE_INFO: usize = 0x4c42;
    pub const HISTORY_CREATE: usize = 0x4c43;
    pub const HISTORY_INFO: usize = 0x4c44;
    pub const HISTORY_CTL: usize = 0x4c45;
    pub const HISTORY_DERIVE: usize = 0x4c46;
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
    pub const SUBPAGE: usize = 1024;
    pub const DISK: usize = 2048;
    pub const SNAP_STATS: usize = 4096;
    pub const CAUSES: usize = 8192;
    pub const BOOT_INPUT: usize = 16384;
    pub const ADVANCE: usize = 32768;
    pub const GUARD: usize = 65536;
    pub const ADAPT: usize = 131072;
    pub const INFER: usize = 262144;
    pub const GRAPH: usize = 524288;
    pub const CONTEXT: usize = 1048576;
    pub const BRANCH: usize = 2097152;
    pub const MERGE: usize = 4194304;
    pub const PARTIAL_MERGE: usize = 8388608;
    pub const DERIVE: usize = 16777216;
    pub const HISTORY: usize = 33554432;
}

pub mod history {
    pub const CAPACITY: usize = 8;
    pub const ID_BIT: usize = 0x8000000000000000;
    pub const MAX_ROWS: usize = 192;
    pub const MEASURE: usize = 1;
    pub const SUSPEND: usize = 2;

    pub const STATS: usize = 0;
    pub const LIST: usize = 1;
    pub const STATUS: usize = 2;
    pub const LIMITS: usize = 3;
    pub const USAGE: usize = 4;
    pub const COST: usize = 5;
    pub const ROW: usize = 6;
    pub const POOL: usize = 7;
    pub const CAP: usize = 8;

    pub const PAUSE: usize = 1;
    pub const RESUME: usize = 2;
    pub const SET_LIMITS: usize = 4;
    pub const DROP: usize = 6;
    pub const READY: usize = 1;
    pub const PAUSED: usize = 2;
    pub const LIMITED: usize = 3;
}

pub mod derive {
    // A goal names work on a source branch beyond the current main image.
    pub const ALL: usize = 0;
    pub const EMIT: usize = 1;
    pub const TASK: usize = 2;
    pub const MEMORY: usize = 3;
    pub const REPLY: usize = 4;
    pub const SECTOR: usize = 5;
    pub const VALUE: usize = 6;
    pub const PLAN: usize = 256;
    pub const MAX_STEPS: usize = 65535;
    pub const MAX_REPLANS: usize = 8;

    pub const PLANNED: usize = 1;
    pub const BUILT: usize = 2;
    pub const REFUSED: usize = 3;
    pub const EMPTY: usize = 4;

    // DERIVE_INFO tables.
    pub const SUMMARY: usize = 0;
    pub const REQUEST: usize = 1;
    pub const TOTAL: usize = 2;
    pub const WORK: usize = 3;
    pub const ROW: usize = 4;
    pub const LINK: usize = 5;
    pub const DETAIL: usize = 6;
    pub const COST: usize = 7;
    pub const REPLANS: usize = 8;
    pub const REVISION: usize = 9;

    // Row states. LINK uses merge::FLOW_* or GOAL.
    pub const OMITTED: usize = 0;
    pub const NEEDED: usize = 1;
    pub const STARTED: usize = 2;
    pub const REUSED: usize = 3;
    pub const REDONE: usize = 4;
    pub const COVERED: usize = 5;
    pub const GOAL: usize = 0;

    // Refusal reasons and local causes of re-execution.
    pub const HISTORY: usize = 1;
    pub const LINEAGE: usize = 2;
    pub const STATE: usize = 3;
    pub const COLLISION: usize = 4;
    pub const CHANGED: usize = 5;
    pub const CONTINUATION: usize = 6;
    pub const OBSERVED: usize = 7;
    pub const STEPS: usize = 8;
    pub const TIME: usize = 9;
    pub const SPACE: usize = 10;
    pub const DIVERGED: usize = 11;
    pub const FAULT: usize = 12;
    pub const MISSED: usize = 13;
    pub const DISK: usize = 14;
    pub const OVERFLOW: usize = 15;
    pub const PROOF: usize = 16;
    pub const PATH: usize = 17;
}

pub mod branch {
    pub const CAPACITY: usize = 8;
    pub const MAX_STEPS: usize = 4294967295;
    pub const MAX_US: usize = 60000000;
    pub const MAX_PAGES: usize = 4294967295;
    pub const MAX_OUTPUTS: usize = 64;
    pub const SUSPEND: usize = 1;

    pub const STATS: usize = 0;
    pub const LIST: usize = 1;
    pub const STATUS: usize = 2;
    pub const LIMITS: usize = 3;
    pub const USAGE: usize = 4;
    pub const HEAD: usize = 5;
    pub const TASK: usize = 6;
    pub const REG: usize = 7;
    pub const DIGEST: usize = 8;
    pub const LAST: usize = 9;
    pub const COMPARE: usize = 10;
    pub const DISK: usize = 11;
    pub const LINKS: usize = 12;
    pub const OWNER: usize = 13;

    pub const PAUSE: usize = 1;
    pub const RESUME: usize = 2;
    pub const START: usize = 3;
    pub const SET_LIMITS: usize = 4;
    pub const ADOPT: usize = 5;
    pub const DROP: usize = 6;

    pub const READY: usize = 1;
    pub const PAUSED: usize = 2;
    pub const LIMITED: usize = 3;
    pub const WAITING: usize = 4;
    pub const FINISHED: usize = 5;
    pub const FAULT: usize = 6;
    pub const DEADLOCK: usize = 7;

    pub const STEPS: usize = 1;
    pub const TIME: usize = 2;
    pub const PAGES: usize = 4;
    pub const OUTPUTS: usize = 8;
}

pub mod merge {
    // BRANCH_MERGE flags. Zero requests a strict, read-only plan.
    pub const APPLY: usize = 1;
    pub const SERIAL: usize = 2;
    pub const BEST: usize = 4;
    pub const PARTIAL: usize = 16;
    pub const LIST: usize = 256;

    // Successful system call outcomes.
    pub const READY: usize = 1;
    pub const APPLIED: usize = 2;
    pub const CONFLICT: usize = 3;
    pub const EMPTY: usize = 4;

    // MERGE_INFO parts. Indices are relative to the last sorted list.
    pub const SUMMARY: usize = 0;
    pub const PLAN: usize = 1;
    pub const SOURCE: usize = 2;
    pub const PAIR: usize = 3;
    pub const EVIDENCE: usize = 4;
    pub const ORDER: usize = 5;
    pub const EFFECTS: usize = 6;
    pub const CUT: usize = 7;
    pub const PIECE: usize = 8;
    pub const LINK: usize = 9;
    pub const DETAIL: usize = 10;
    pub const PARTIAL_LIMITS: usize = 11;
    pub const TOTAL: usize = 12;

    // Dispositions in PIECE and causes in LINK.
    pub const KEPT: usize = 1;
    pub const DIRECT: usize = 2;
    pub const DEPENDENT: usize = 3;
    pub const SHARED_WORK: usize = 4;
    pub const OMITTED: usize = 5;
    pub const NO_PARENT: usize = 65535;
    pub const FLOW_TASK: usize = 1;
    pub const FLOW_MEMORY: usize = 2;
    pub const FLOW_LOCK: usize = 3;
    pub const FLOW_IPC: usize = 4;
    pub const FLOW_DISK: usize = 5;
    pub const FLOW_QUEUE: usize = 6;
    pub const FLOW_CLOCK: usize = 7;
    pub const FLOW_START: usize = 8;
    pub const FLOW_RANK: usize = 9;
    pub const FLOW_ADVANCE: usize = 10;
    pub const MAIN: usize = 8;

    // Direction bits for PAIR(i,j).
    pub const BEFORE: usize = 1;
    pub const AFTER: usize = 2;

    // Reasons for declining an input, pair, or set.
    pub const STATE: usize = 1;
    pub const LINEAGE: usize = 2;
    pub const TASK: usize = 4;
    pub const IPC: usize = 8;
    pub const LOCK: usize = 16;
    pub const WRITE_WRITE: usize = 32;
    pub const READ_WRITE: usize = 64;
    pub const DISK_WRITE: usize = 128;
    pub const DISK_READ: usize = 256;
    pub const QUEUE: usize = 512;
    pub const OBSERVED: usize = 1024;
    pub const CYCLE: usize = 2048;
    pub const STALE_READ: usize = 4096;
    pub const NO_WORK: usize = 8192;
    pub const OVERFLOW: usize = 16384;
    pub const DEADLOCK: usize = 32768;
    pub const OUTPUT_ORDER: usize = 65536;
    pub const RANK: usize = 131072;
    pub const HISTORY: usize = 262144;
    pub const DOWNSTREAM: usize = 524288;
}

pub mod graph {
    pub const LAST: usize = 0;
    pub const NODE: usize = 1;
    pub const EDGE: usize = 2;
    pub const TRIAL: usize = 3;
    pub const DETAIL: usize = 4;
    pub const ENTRY: usize = 5;
    pub const MAX_CUTS: usize = 8;
    pub const MAX_TRIES: usize = 17;
    pub const MAX_STEPS: usize = 60;
    pub const DIRECT: usize = 3;
    pub const EXPERIMENT: usize = 4;
    pub const CONTROL: usize = 5;
    pub const CONFIRM: usize = 6;
    pub const PLAIN: usize = 7;
    pub const EMPTY: usize = 0;
    pub const APPLIED: usize = 1;
    pub const RETIRED: usize = 2;
    pub const AMBIGUOUS: usize = 3;
    pub const INCONCLUSIVE: usize = 4;
    pub const LIMIT: usize = 5;
    pub const REJECTED: usize = 6;
    pub const CLASSIFIED: usize = 7;
}

pub mod condition {
    pub const STATS: usize = 0;
    pub const READ: usize = 1;
    pub const PUT: usize = 2;
    pub const FORGET: usize = 3;
    pub const CLEAR: usize = 4;
    pub const LAST: usize = 5;
    pub const MATCH: usize = 6;
    pub const FIELD: usize = 7;
    pub const UNKNOWN: usize = 0;
    pub const REQUIRED: usize = 1;
    pub const OPTIONAL: usize = 2;
    pub const DISCOVER: usize = 0;
    pub const HIT: usize = 1;
    pub const RETRY: usize = 2;
    pub const CAPACITY: usize = 48;
    pub const MAX_FIELDS: usize = 3;
    pub const MAX_TRIES: usize = 18;
    pub const MAX_STEPS: usize = 56;
}

pub mod rule {
    pub const STATS: usize = 0;
    pub const LAST: usize = 1;
    pub const READ: usize = 2;
    pub const PUT: usize = 3;
    pub const FORGET: usize = 4;
    pub const CLEAR: usize = 5;
    pub const SITES: usize = 6;
    pub const EVIDENCE: usize = 7;
    pub const ROLE: usize = 8;
    pub const MERGE: usize = 9;
    pub const CAPACITY: usize = 16;
    pub const MAX_STEPS: usize = 170;
    pub const ACCESSES: usize = 32;
    pub const NORMAL: usize = 0;
    pub const CONSTRAINED: usize = 1;
    pub const PROBE: usize = 2;
    pub const NONE: usize = 0;
    pub const LEARNED: usize = 1;
    pub const HIT: usize = 2;
    pub const REFUTED: usize = 3;
    pub const AMBIGUOUS: usize = 4;
    pub const OVERFLOW: usize = 5;
    pub const REJECTED: usize = 6;
    pub const DIVERGED: usize = 7;
}

pub mod hint {
    pub const STATS: usize = 0;
    pub const LAST: usize = 1;
    pub const READ: usize = 2;
    pub const PUT: usize = 3;
    pub const FORGET: usize = 4;
    pub const CLEAR: usize = 5;
    pub const CAPACITY: usize = 16;
    pub const MAX_STEPS: usize = 204;
    pub const SIMILAR: usize = 0x8000_0000_0000_0000;
}

pub mod guard {
    pub const CLEAN: usize = 1;
    pub const RECOVERED: usize = 2;
    pub const EXHAUSTED: usize = 3;
    pub const PLANS: usize = 4;
    pub const PREFIX: usize = 14;
    pub const MAX_STEPS: usize = 255;
    pub const UNTIL_EMIT: usize = 0x8000_0000_0000_0000;
}

pub mod reason {
    pub const AT_MARK: usize = 1;
    pub const WAIT: usize = 2;
    pub const WAKE: usize = 4;
    pub const RPC: usize = 8;
    pub const LOCK: usize = 16;
    pub const SHARED: usize = 32;
    pub const COWRITE: usize = 64;
    pub const DISK: usize = 128;
    pub const PENDING: usize = 256;
    pub const PEER: usize = 512;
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
    pub const BLK_READ: usize = 19;
    pub const BLK_WRITE: usize = 20;
    pub const BLK_FLUSH: usize = 21;
    pub const CRASH: usize = 22;
    pub const RECOVER: usize = 23;
    pub const BRANCH_CREATE: usize = 24;
    pub const BRANCH_ADOPT: usize = 25;
    pub const QUOTA: usize = 26;
    pub const BRANCH_MERGE: usize = 27;
    pub const REUSE: usize = 28;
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
    pub const MISMATCH: usize = 10;
    pub const DEADLOCK: usize = 11;
    pub const UNAVAILABLE: usize = 12;
    pub const REACHED: usize = 13;
    pub const QUOTA: usize = 14;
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
