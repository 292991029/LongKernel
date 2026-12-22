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
        blk_read(lba,ptr) => BLK_READ;
        blk_write(lba,ptr) => BLK_WRITE;
        blk_flush() => BLK_FLUSH;
        start(tid) => START;
        task(tid) => TASK;
        reg(tid,which) => REG;
        reset() => RESET;
        run(strategy,kind,actor,object,max_steps,budget_us) => RUN;
        pick(tid,budget_us) => PICK;
        advance(tid,max_dispatches) => ADVANCE;
        attempt(index,part) => ATTEMPT;
        adapt(plan,scope,max_steps,budget_us,watch,expected) => ADAPT;
        hint(action,first,second,plan) => HINT;
        infer(plan,scope,max_steps,budget_us,watch,expected) => INFER;
        rule(action,first,second,third,fourth,fifth) => RULE;
        graph(plan,scope,max_steps,budget_us,watch,expected) => GRAPH;
        graph_info(action,index) => GRAPH_INFO;
        context(plan,scope,max_steps,budget_us,watch,expected) => CONTEXT;
        condition(action,first,second,third,fourth,fifth) => CONDITION;
        branch_create(parent,steps,budget_us,pages,outputs,flags) => BRANCH_CREATE;
        branch_run(id,strategy,kind,actor,object,max_steps) => BRANCH_RUN;
        branch_info(id,part,index,detail) => BRANCH_INFO;
        branch_ctl(id,action,first,second,third,fourth) => BRANCH_CTL;
        branch_merge(first,second,flags) => BRANCH_MERGE;
        merge_info(part,index,other) => MERGE_INFO;
        branch_derive(source,goal,key,detail,max_steps,budget_us) => BRANCH_DERIVE;
        derive_info(part,index) => DERIVE_INFO;
        history_create(source,rows,bytes,uses,steps,flags) => HISTORY_CREATE;
        history_info(id,part,index) => HISTORY_INFO;
        history_ctl(id,action,rows,bytes,uses,steps) => HISTORY_CTL;
        history_derive(id,goal,key,detail,max_steps,budget_us) => HISTORY_DERIVE;
        follow(waiter,max_steps,budget_us) => FOLLOW;
        head() => HEAD;
        trace(sequence,part) => TRACE;
        ready() => READY;
        image_info(image) => IMAGE_INFO;
        input(offset) => INPUT;
        plan(strategy) => PLAN;
        links(tid) => LINKS;
        save() => SAVE;
        restore(mark,mask) => RESTORE;
        discard(mark) => DROP;
        memory() => MEMORY;
        snap_stats(part) => SNAP_STATS;
        page(tid,address) => PAGE;
        commit() => COMMIT;
        take() => TAKE;
        affected(mark,mask) => AFFECTED;
        cause(mark,from,to) => CAUSE;
        digest(mode) => DIGEST;
        disk(action,arg) => DISK;
        race(policies,kind,actor,object,max_steps,budget_us) => RACE;
        lane(hart,part) => LANE;
        adopt(hart) => ADOPT;
        lane_trace(hart,sequence,part) => LANE_TRACE;
    }

    /// Execute the primary plan. Passing just one plan asks the kernel
    /// to derive alternatives. Inspect Reply.a before committing outputs.
    pub fn guard(
        plans: &[usize],
        max_steps: usize,
        budget_us: usize,
        watch: usize,
        expected: usize,
    ) -> Reply {
        raw(
            op::GUARD,
            [
                plans.as_ptr() as usize,
                plans.len(),
                max_steps,
                budget_us,
                watch,
                expected,
            ],
        )
    }

    /// Each selected task runs to its next event, across timer slices.
    /// Zero denotes a malformed plan and is rejected by GUARD.
    pub fn guard_plan(strategy: usize, prefix: &[usize]) -> usize {
        if !(policy::FIXED..=policy::EDF).contains(&strategy) || prefix.len() > guard::PREFIX {
            return 0;
        }
        let mut plan = strategy;
        for (i, &tid) in prefix.iter().enumerate() {
            if !(1..=8).contains(&tid) {
                return 0;
            }
            plan |= tid << (8 + 4 * i);
        }
        plan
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

    /// Consider only the given one to eight live branch IDs, even when
    /// other branches exist. Report indices are in increasing ID order.
    pub fn merge_set(ids: &[usize], flags: usize) -> Reply {
        branch_merge(ids.as_ptr() as usize, ids.len(), flags | merge::LIST)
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

    /// Read at most dst.len() bytes of immutable boot input. Returns the
    /// number read (zero at EOF), or RANGE if the offset is past the end.
    pub fn read_input(mut offset: usize, dst: &mut [u8]) -> Result<usize, isize> {
        let mut done = 0;
        loop {
            let r = input(offset).result()?;
            let n = r.b.min(dst.len() - done);
            let words = [r.c, r.d, r.e, r.f];
            for i in 0..n {
                dst[done + i] = words[i / 8].to_le_bytes()[i % 8];
            }
            done += n;
            offset += n;
            if done == dst.len() || n == 0 || offset >= r.a {
                return Ok(done);
            }
        }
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
    /// Return the first observed conflict in a completed multi-dispatch
    /// action, including time slices preceding the final trap.
    pub fn first_conflict(last: usize, count: usize) -> Reply {
        if count == 0 || count > last {
            return Reply::error(err::ARG);
        }
        for seq in last - count + 1..=last {
            let hit = trace(seq, 5);
            if hit.code != 0 || hit.a != 0 {
                return hit;
            }
        }
        Reply::OK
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
    pub fn disk_info() -> Reply {
        disk(0, 0)
    }
    pub fn disk_crash(subset: usize) -> Reply {
        disk(1, subset)
    }
    pub fn disk_pending(index: usize) -> Reply {
        disk(2, index)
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
