//! Shared search rules for the two external controllers. No kernel state.
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use lk::{self as k, event as e};

pub const MAX_TASKS: usize = 8;
pub type Sleep = [StepDesc; MAX_TASKS + 1];
const SEEN_CAP: usize = 512;

// The controller is single-threaded. A zero remaining budget marks an empty
// slot so we never need to repurpose a bit of the actual fingerprint.
#[derive(Clone, Copy)]
struct Seen {
    hi: usize,
    lo: usize,
    remaining: usize,
}
impl Seen {
    const EMPTY: Self = Self {
        hi: 0,
        lo: 0,
        remaining: 0,
    };
}
static mut SEEN: [Seen; SEEN_CAP] = [Seen::EMPTY; SEEN_CAP];

pub fn seen_clear() {
    for i in 0..SEEN_CAP {
        unsafe { write_volatile(addr_of_mut!(SEEN[i]), Seen::EMPTY) }
    }
}

pub fn seen_insert(hi: usize, lo: usize, remaining: usize) -> bool {
    debug_assert!(remaining > 0);
    let mut idx = (hi ^ lo.rotate_left(17)) & (SEEN_CAP - 1);
    for _ in 0..SEEN_CAP {
        let slot = unsafe { addr_of_mut!(SEEN[idx]) };
        let old = unsafe { read_volatile(slot) };
        if old.remaining == 0 || (hi, lo) == (old.hi, old.lo) {
            // A deeper visit cannot cover a later visit with more steps left.
            if old.remaining >= remaining {
                return false;
            }
            unsafe { write_volatile(slot, Seen { hi, lo, remaining }) }
            return true;
        }
        idx = (idx + 1) & (SEEN_CAP - 1);
    }
    // At capacity, continue exploring instead of dropping an unknown state.
    true
}

#[derive(Clone, Copy, Default)]
pub struct StepDesc {
    // There are eight tasks and eight locks. Keep the two sleep sets per
    // recursion level small enough for the 16 KiB U-mode stack.
    pub active: bool,
    tid: u8,
    event: u8,
    object: u8,
    peer: u8,
    wake: u8,
    held: u8,
    reads: u8,
    writes: u8,
}

impl StepDesc {
    pub fn new(tid: usize, held: usize, step: k::Reply, head: usize, pages: k::Reply) -> Self {
        let links = k::trace(head, 1).result().unwrap();
        Self {
            active: true,
            tid: tid as u8,
            event: step.c as u8,
            object: if is_lock(step.c) || is_ipc(step.c) {
                step.d as u8
            } else {
                0
            },
            peer: links.b as u8,
            wake: links.c as u8,
            held: held as u8,
            reads: pages.a as u8,
            writes: pages.b as u8,
        }
    }

    fn wakes(self, other: Self) -> bool {
        self.wake & (1 << (other.tid - 1)) != 0
    }
}
const _: () =
    assert!(MAX_TASKS <= 8 && k::SHARED_PAGES <= 8 && core::mem::size_of::<StepDesc>() <= 9);
fn is_lock(ev: usize) -> bool {
    matches!(ev, e::LOCK | e::WAIT | e::UNLOCK)
}
fn is_ipc(ev: usize) -> bool {
    matches!(ev, e::CALL | e::RECV | e::REPLY)
}
fn is_end(ev: usize) -> bool {
    matches!(ev, e::EXIT | e::FAULT)
}

fn dependent(a: StepDesc, b: StepDesc) -> bool {
    if a.writes & (b.reads | b.writes) != 0 || b.writes & a.reads != 0 {
        return true;
    }
    let (ea, eb) = (a.event as usize, b.event as usize);
    // Clock boundaries, observable output order and unknown calls (including
    // WHO) cannot be assumed to commute with an arbitrary second action.
    if [ea, eb]
        .iter()
        .any(|&ev| matches!(ev, e::TIMER | e::LIMIT | e::EMIT | e::OTHER))
    {
        return true;
    }
    if ea == e::YIELD || eb == e::YIELD {
        return false;
    }
    if is_lock(ea) && is_lock(eb) {
        return a.object == b.object;
    }
    if is_end(ea) || is_end(eb) {
        if (a.held & b.held) != 0 {
            return true;
        }
        if is_end(ea) && is_lock(eb) && (a.held & (1 << b.object)) != 0 {
            return true;
        }
        if is_end(eb) && is_lock(ea) && (b.held & (1 << a.object)) != 0 {
            return true;
        }
        if is_end(ea) && is_ipc(eb) {
            return b.object == a.tid || b.peer == a.tid || a.wakes(b);
        }
        if is_end(eb) && is_ipc(ea) {
            return a.object == b.tid || a.peer == b.tid || b.wakes(a);
        }
        return false;
    }
    if is_ipc(ea) && is_ipc(eb) {
        return a.tid == b.peer
            || b.tid == a.peer
            || (a.object != 0 && a.object == b.object)
            || (a.peer != 0 && a.peer == b.peer)
            || a.wakes(b)
            || b.wakes(a);
    }
    false
}

pub fn next_sleep(sleep: &Sleep, step: StepDesc) -> Sleep {
    let mut next = [StepDesc::default(); MAX_TASKS + 1];
    for (dest, &old) in next.iter_mut().zip(sleep) {
        if old.active && !dependent(old, step) {
            *dest = old;
        }
    }
    next
}

// Only an unrestricted visit with at least as much remaining depth may
// stand in for another search. Return the page statistics for hunt.
pub fn visit(sleep: &Sleep, remaining: usize) -> (bool, usize, usize) {
    if sleep.iter().any(|s| s.active) {
        return (true, 0, 0);
    }
    let dg = k::digest(1).result().unwrap();
    (seen_insert(dg.a, dg.b, remaining), dg.c, dg.d)
}

// At each YIELD the PC, registers and data are identical. Only the remaining
// quantum changes until a timer trap updates the read-only clock page.
core::arch::global_asm!(r#"
    .section .text.tickworker,"ax"
    .balign 4
    .globl tickworker
    .type tickworker, @function
tickworker:
    mv t3, a0
    li t1, {clock}
    li t0, 0
    li t2, 0
    li a7, {yield_op}
1:
    ecall
    li t0, 14000
2:
    addi t0, t0, -1
    bnez t0, 2b
    ld t2, 0(t1)
    beqz t2, 1b
    li a0, 9
    beqz t3, 3f
    ld a0, 0(t3)
3:
    li a7, {exit_op}
    ecall
    .size tickworker, .-tickworker
"#, clock=const k::CLOCK, yield_op=const k::op::YIELD, exit_op=const k::op::EXIT);
extern "C" {
    fn tickworker(address: usize) -> !;
}
pub extern "C" fn tick(address: usize, _: usize) -> ! {
    unsafe { tickworker(address) }
}
