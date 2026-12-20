//! Two persistent tasks from an optional, separately loaded image. The kernel
//! sees packets, replies and page snapshots. File names live entirely in U mode.
use crate::{
    arch, log,
    memory::Pool,
    out,
    task::{Policy, State, Task, Workload},
    uart,
};
use abi::{role, sys, Packet};
use core::fmt::Write;

const SHELL: usize = 0;
const FILES: usize = 1;

pub struct Desk {
    tasks: Workload,
    saved: Workload,
    committed: Task,
    pub running: bool,
    current: usize,
}

impl Desk {
    pub const EMPTY: Self = Self {
        tasks: Workload::EMPTY,
        saved: Workload::EMPTY,
        committed: Task::EMPTY,
        running: false,
        current: 0,
    };

    pub fn reset(&mut self, pool: &mut Pool) {
        self.tasks.clear(pool);
        self.saved.clear(pool);
        self.committed.space.free(pool);
        *self = Self::EMPTY;
    }

    fn commit(&mut self, pool: &mut Pool) {
        self.committed.space.free(pool);
        self.committed = self.tasks.tasks[FILES].duplicate(pool);
    }

    pub fn boot(&mut self, pool: &mut Pool, entry: usize) {
        self.tasks.tasks[SHELL] = Task::from_image(pool, pool.desk, SHELL, [entry, 0, 0], 2);
        self.running = true;
    }

    fn start_peer(&mut self, pool: &mut Pool, entry: usize) {
        self.tasks.tasks[FILES] = Task::from_image(pool, pool.desk, FILES, [entry, 0, 0], 1);
        self.tasks.tasks[FILES].state = State::Receiving;
        self.tasks.owners[0] = FILES;
        self.commit(pool);
        log!(
            "DESK image={:#x} pages={} shell={:#x} files={:#x}",
            pool.desk.base,
            pool.desk.pages,
            self.tasks.tasks[SHELL].space.root,
            self.tasks.tasks[FILES].space.root
        );
    }

    pub fn launch(&mut self, pool: &mut Pool, command: &str) {
        if pool.desk.pages == 0 {
            log!("ERR no user image attached");
            return;
        }
        if self.tasks.tasks[SHELL].state == State::Off {
            self.boot(pool, role::SHELL);
        }
        self.feed(command);
    }

    pub fn feed(&mut self, command: &str) {
        let mut packet = Packet::EMPTY;
        let _ = packet.write_str(command);
        self.tasks.tasks[SHELL].space.write(packet);
        self.tasks.tasks[SHELL].state = State::Ready;
        self.running = true;
    }

    pub fn dispatch(&mut self) -> *const arch::Frame {
        self.current = self.tasks.choose(Policy::Inherit).unwrap();
        let t = &self.tasks.tasks[self.current];
        arch::arm(arch::QUANTUM);
        core::ptr::addr_of!(t.frame)
    }

    pub fn trap(&mut self, pool: &mut Pool, cause: usize, address: usize) {
        let id = self.current;
        let t = &mut self.tasks.tasks[id];
        if cause == arch::TIMER {
            t.cpu += 1;
            t.space.charge(t.cpu);
            return;
        }
        if cause != arch::ECALL {
            if id == FILES {
                let old = t.space.root;
                let replacement = self.committed.duplicate(pool);
                t.space.free(pool);
                *t = replacement;
                log!(
                    "RECOVER cause={} address={:#x} old={:#x} new={:#x}",
                    cause,
                    address,
                    old,
                    t.space.root
                );
                let client = &mut self.tasks.tasks[SHELL];
                client.frame.x[10] = 1;
                client.state = State::Ready;
            } else {
                log!(
                    "DESK_EXIT cause={} pc={:#x} address={:#x}",
                    cause,
                    t.frame.pc,
                    address
                );
                self.reset(pool);
            }
            return;
        }
        let op = t.frame.x[17];
        let arg = t.frame.x[10];
        t.frame.pc += 4;
        t.frame.x[10] = 0;
        match op {
            sys::START_PEER => self.start_peer(pool, arg),
            sys::HALT => {
                log!("HALT");
                uart::poweroff(0);
            }
            sys::READ_LINE => {
                out!("{}", t.space.read().text());
                let mut line = [0; 192];
                self.feed(uart::read_line(&mut line));
            }
            sys::INPUT => {
                t.state = State::Receiving;
                self.running = false;
            }
            sys::PRINT => log!("{}", t.space.read().text()),
            sys::SEND => {
                let packet = t.space.read();
                t.state = State::Blocked(0);
                let server = &mut self.tasks.tasks[FILES];
                server.space.write(packet);
                server.state = State::Ready;
            }
            sys::ANSWER => {
                let packet = t.space.read();
                t.state = State::Receiving;
                self.commit(pool);
                let client = &mut self.tasks.tasks[SHELL];
                client.space.write(packet);
                client.state = State::Ready;
            }
            sys::SAVE => self.tasks.duplicate_into(&mut self.saved, pool),
            sys::LOAD if self.saved.tasks[SHELL].state != State::Off => {
                self.saved.duplicate_into(&mut self.tasks, pool);
                self.commit(pool);
                // Return at the original SAVE call site, on the restored stack.
                self.tasks.tasks[SHELL].frame.x[10] = 1;
            }
            sys::LOAD => {}
            sys::TIME => t.frame.x[10] = arch::now() / arch::TICKS_PER_US,
            sys::FRAMES => t.frame.x[10] = pool.used,
            _ => {
                log!("DESK_EXIT ecall={}", op);
                self.reset(pool);
            }
        }
    }
}
