//! LongKernel native U-mode interface for RV64. No allocator, runtime or libc.
#![no_std]
mod numbers;
pub use numbers::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct Reply {
    pub code: isize,
    pub a: usize,
    pub b: usize,
    pub c: usize,
    pub d: usize,
    pub e: usize,
    pub f: usize,
}

impl Reply {
    pub const OK: Self = Self::error(0);
    pub const fn error(code: isize) -> Self {
        Self {
            code,
            a: 0,
            b: 0,
            c: 0,
            d: 0,
            e: 0,
            f: 0,
        }
    }
    pub const fn data(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> Self {
        Self {
            code: 0,
            a,
            b,
            c,
            d,
            e,
            f,
        }
    }
    pub const fn one(a: usize) -> Self {
        Self::data(a, 0, 0, 0, 0, 0)
    }
    pub fn result(self) -> Result<Self, isize> {
        if self.code < 0 {
            Err(self.code)
        } else {
            Ok(self)
        }
    }
}

pub type Entry = extern "C" fn(usize, usize) -> !;

/// The kernel consumes a0..a5, with a7 selecting the operation.
/// It writes a0..a6 and preserves other integer registers.
#[cfg(target_arch = "riscv64")]
#[inline(always)]
pub fn raw(op: usize, args: [usize; 6]) -> Reply {
    let [a, b, c, d, e, f] = args;
    let out: Reply;
    unsafe {
        let (status, a1, a2, a3, a4, a5, a6);
        core::arch::asm!("ecall",
            in("a7") op, inlateout("a0") a => status, inlateout("a1") b => a1,
            inlateout("a2") c => a2,inlateout("a3") d => a3,inlateout("a4") e => a4,
            inlateout("a5") f => a5,lateout("a6") a6,options(nostack));
        out = Reply {
            code: status,
            a: a1,
            b: a2,
            c: a3,
            d: a4,
            e: a5,
            f: a6,
        };
    }
    out
}

#[cfg(target_arch = "riscv64")]
mod calls {
    use super::*;
    macro_rules! calls {
        ($($name:ident($($param:ident),*) => $which:ident;)+) => {
            $(#[inline] pub fn $name($($param:usize),*) -> Reply {
                let mut fields = [0usize;6];
                let args:&[usize] = &[$($param),*];
                fields[..args.len()].copy_from_slice(args);
                raw(op::$which,fields)
            })+
        }
    }
    calls! {
        info(major) => INFO;
        limits() => LIMITS;
        who() => WHO;
        yield_now() => YIELD;
        lock(object) => LOCK;
        unlock(object) => UNLOCK;
        call(peer,value,tag) => CALL;
        recv() => RECV;
        reply(client,value,tag) => REPLY;
        emit(value,tag) => EMIT;
        start(tid) => START;
        task(tid) => TASK;
        reg(tid,which) => REG;
        reset() => RESET;
        run(strategy,kind,actor,object,max_steps,budget_us) => RUN;
        pick(tid,budget_us) => PICK;
        follow(waiter,max_steps,budget_us) => FOLLOW;
        head() => HEAD;
        trace(sequence,part) => TRACE;
        ready() => READY;
        image_info(image) => IMAGE_INFO;
        plan(strategy) => PLAN;
        links(tid) => LINKS;
        save() => SAVE;
        restore(mark,mask) => RESTORE;
        discard(mark) => DROP;
        memory() => MEMORY;
        page(tid,address) => PAGE;
        commit() => COMMIT;
        take() => TAKE;
        affected(mark,mask) => AFFECTED;
        digest(mode) => DIGEST;
        race(policies,kind,actor,object,max_steps,budget_us) => RACE;
        lane(hart,part) => LANE;
        adopt(hart) => ADOPT;
        lane_trace(hart,sequence,part) => LANE_TRACE;
    }

    pub fn spawn(
        entry: Entry,
        arg: usize,
        priority: usize,
        deadline: usize,
        parked: bool,
    ) -> Reply {
        raw(
            op::SPAWN,
            [entry as usize, arg, priority, deadline, parked as usize, 0],
        )
    }

    /// Copy an independent ELF from this controller into a fresh program slot.
    pub fn load(elf: &[u8]) -> Reply {
        raw(op::LOAD, [elf.as_ptr() as usize, elf.len(), 0, 0, 0, 0])
    }

    /// Start a task at its own ELF entry, with a fresh address space.
    pub fn spawn_image(
        image: usize,
        arg: usize,
        priority: usize,
        deadline: usize,
        parked: bool,
    ) -> Reply {
        raw(
            op::SPAWN,
            [0, arg, priority, deadline, parked as usize, image],
        )
    }

    pub fn write(bytes: &[u8]) -> Reply {
        raw(
            op::WRITE,
            [bytes.as_ptr() as usize, bytes.len(), 0, 0, 0, 0],
        )
    }

    pub fn exit(code: usize) -> ! {
        raw(op::EXIT, [code, 0, 0, 0, 0, 0]);
        loop {
            core::hint::spin_loop()
        }
    }

    pub fn ticks() -> usize {
        unsafe { core::ptr::read_volatile(CLOCK as *const usize) }
    }
    pub fn burn(n: usize) {
        let start = ticks();
        while ticks().wrapping_sub(start) < n {
            core::hint::spin_loop()
        }
    }
    pub fn step(strategy: usize) -> Reply {
        run(strategy, event::NONE, 0, ANY, 1, 0)
    }
    pub fn finish(strategy: usize) -> Reply {
        run(strategy, event::NONE, 0, ANY, 4096, 0)
    }
    pub fn mask(tid: usize) -> usize {
        1 << (tid - 1)
    }
    pub const fn race_seed(lane: usize, tid: usize) -> usize {
        (tid & 0xff) << (32 + (lane - 1) * 8)
    }

    pub struct Console;
    impl core::fmt::Write for Console {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            for chunk in text.as_bytes().chunks(1024) {
                if write(chunk).code != 0 {
                    return Err(core::fmt::Error);
                }
            }
            Ok(())
        }
    }
}
#[cfg(target_arch = "riscv64")]
pub use calls::*;

#[macro_export]
macro_rules! println {
    ($($arg:tt)*) => {{
        use core::fmt::Write as _;
        let _ = writeln!($crate::Console,$($arg)*);
    }};
}
