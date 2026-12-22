//! A kernel image with a versioned register ABI. No monitor or bundled workload.
#![no_std]
#![no_main]

extern crate lk as abi;
use arch::Frame;
use core::{
    arch::global_asm,
    cell::UnsafeCell,
    panic::PanicInfo,
    sync::atomic::{AtomicU32, Ordering},
};
use lk::{err, op, Reply};
use memory::{Pages, Vm};

#[path = "../../kernel/src/arch.rs"]
#[allow(dead_code)]
mod arch;
mod branches;
mod disk;
mod emulate;
mod execute;
#[path = "../../kernel/src/fdt.rs"]
mod fdt;
mod group;
mod guard;
mod hints;
mod history;
mod ipc;
mod memory;
mod parallel;
mod rules;
mod trace;
#[path = "../../kernel/src/uart.rs"]
#[allow(dead_code)]
mod uart;
mod versions;
mod virtio;

const _: &str = include_str!("../rv64.ld");
const HARTS: usize = 4;
const N: usize = 8;
const STACK_CANARY: usize = 0x4c4b_5354_4143_4b21;
extern "C" {
    static __stack_top: u8;
}
fn stack_canary_ptr(hart: usize) -> *mut usize {
    let top = core::ptr::addr_of!(__stack_top) as usize;
    (top + (hart << 17) - 128 * 1024) as *mut usize
}
global_asm!(".equ LK_HARTS, {harts}", include_str!("../../kernel/src/start.S"),harts=const HARTS);

#[no_mangle]
#[link_section = ".data.boot"]
static LK_RELEASED: AtomicU32 = AtomicU32::new(0);
static WORKERS_READY: AtomicU32 = AtomicU32::new(0);
struct Core {
    id: usize,
    lanes: usize,
    group: group::Group,
    branches: branches::Table,
    history: history::History,
    versions: versions::Versions,
    trace: trace::Trace,
    run: execute::Run,
    guard: guard::Guard,
    hints: hints::Hints,
    rules: rules::Rules,
    graph: rules::graph::Graph,
    samples: rules::Samples,
    output_serial: usize,
    mail: versions::Mail,
    vm: Vm,
    root: Frame,
    root_pages: Pages,
    harts: usize,
}
impl Core {
    const EMPTY: Self = Self {
        id: 0,
        lanes: 0,
        group: group::Group::EMPTY,
        branches: branches::Table::EMPTY,
        history: history::History::EMPTY,
        versions: versions::Versions::EMPTY,
        trace: trace::Trace::EMPTY,
        run: execute::Run::EMPTY,
        guard: guard::Guard::EMPTY,
        hints: hints::Hints::EMPTY,
        rules: rules::Rules::EMPTY,
        graph: rules::graph::Graph::EMPTY,
        samples: rules::Samples::EMPTY,
        output_serial: 0,
        mail: versions::Mail::EMPTY,
        vm: Vm::EMPTY,
        root: Frame::EMPTY,
        root_pages: Pages::EMPTY,
        harts: 0,
    };
}
struct Private(UnsafeCell<Core>);
// Each hart owns its Core, private page arena and supervisor stack.
unsafe impl Sync for Private {}
static CORES: [Private; HARTS] = [const { Private(UnsafeCell::new(Core::EMPTY)) }; HARTS];

fn hart() -> usize {
    let id;
    unsafe { core::arch::asm!("mv {},tp",out(reg) id,options(nomem,nostack)) }
    id
}

#[no_mangle]
extern "C" fn supervisor(id: usize, dtb: usize) -> ! {
    arch::init();
    if id == 0 {
        uart::init()
    }
    let info = unsafe { fdt::board(dtb) };
    if info.application.pages == 0
        || info.application.base < 0x84000000
        || info.bytes < 128 << 20
        || info.timebase != 10_000_000
    {
        log!(
            "LK BOOT expected virt 128M / 10 MHz / -initrd user.elf base={:#x}",
            info.application.base
        );
        uart::poweroff(1)
    }
    let k = unsafe { &mut *CORES[id].0.get() };
    k.id = id;
    unsafe { core::ptr::write_volatile(stack_canary_ptr(id), STACK_CANARY) };
    unsafe { k.trace.init(id) };
    // Keep cold Core and Lane arrays zero-filled in .bss. Only live
    // groups need a cursor and only active tasks own a time slice.
    k.group.cursor = 1;
    k.harts = info.harts.clamp(1, HARTS);
    let bytes = unsafe {
        core::slice::from_raw_parts(info.application.base as *const u8, info.application_bytes)
    };
    if let Err(e) = k.vm.init(id, bytes) {
        log!("LK ELF {}", e);
        uart::poweroff(1)
    }
    if id == 0 {
        unsafe {
            k.versions.init_controller();
            k.branches.init_controller();
        }
        log!(
            "LongKernel native | ABI {}.{} | RV64 Sv39 | harts={} | ELF={} bytes | release={}",
            lk::ABI_MAJOR,
            lk::ABI_MINOR,
            k.harts,
            bytes.len(),
            env!("CARGO_PKG_VERSION")
        );
        let _ = virtio::init(info.plic_base, &info.virtio_slots[..info.virtio_count]);
        k.root_pages = k.vm.fresh(0);
        k.vm.bind(0, 0, &k.root_pages);
        k.root = Frame::new(0, [lk::ABI_MAJOR, lk::ABI_MINOR, k.harts, k.vm.pinned]);
        k.root.satp = k.vm.satp(0);
        k.root.pc = k.vm.program(0).unwrap().entry;
        LK_RELEASED.store(1, Ordering::Release);
        // The first time budget starts after secondary ELF loading. Under
        // icount that work advances the same clock as a hart-zero dispatch.
        let workers = (1u32 << k.harts) - 2;
        while WORKERS_READY.load(Ordering::Acquire) & workers != workers {
            core::hint::spin_loop();
        }
        arch::arm(arch::QUANTUM * 100);
        unsafe { arch::enter_task(core::ptr::addr_of!(k.root)) }
    }
    WORKERS_READY.fetch_or(1 << id, Ordering::Release);
    let task = parallel::serve(k);
    unsafe { arch::enter_task(task) }
}

fn respond(frame: &mut Frame, r: Reply) {
    frame.x[10..17].copy_from_slice(&[r.code as usize, r.a, r.b, r.c, r.d, r.e, r.f]);
}

#[no_mangle]
extern "C" fn handle_trap(cause: usize, addr: usize) -> *const Frame {
    let now = arch::now();
    let id = hart();
    if unsafe { core::ptr::read_volatile(stack_canary_ptr(id)) } != STACK_CANARY {
        panic!("kernel stack overflow hart={}", id);
    }
    let k = unsafe { &mut *CORES[id].0.get() };
    if k.run.active {
        let task = k.worker_trap(cause, addr, now);
        return if task.is_null() {
            parallel::serve(k)
        } else {
            task
        };
    }
    match cause {
        arch::TIMER => {}
        arch::SOFT => arch::clear_ipi(),
        arch::ECALL => {
            k.root.pc += 4;
            let op = k.root.x[17];
            let args = core::array::from_fn(|i| k.root.x[10 + i]);
            let r = k.command(op, args);
            if k.run.active {
                return k.dispatch();
            }
            respond(&mut k.root, r);
        }
        _ => {
            log!(
                "LK INIT TRAP cause={} pc={:#x} va={:#x}",
                cause,
                k.root.pc,
                addr
            );
            uart::poweroff(1)
        }
    }
    arch::arm(arch::QUANTUM * 100);
    core::ptr::addr_of!(k.root)
}

impl Core {
    fn info(&self, num: usize, id: usize, param: usize) -> Reply {
        use lk::feature::*;
        let features = DISPATCH
            | IPC
            | COW
            | LOCAL
            | COMMIT
            | IMAGES
            | DIGEST
            | SHARED
            | SUBPAGE
            | SNAP_STATS
            | CAUSES
            | BOOT_INPUT
            | ADVANCE
            | GUARD
            | ADAPT
            | INFER
            | GRAPH
            | CONTEXT
            | BRANCH
            | MERGE
            | PARTIAL_MERGE
            | DERIVE
            | HISTORY
            | if virtio::online() { DISK } else { 0 }
            | if self.harts > 1 {
                HART_RACE | EARLY_STOP
            } else {
                0
            };
        match num {
            op::INFO if param != 0 && param != lk::ABI_MAJOR => Reply::error(err::VERSION),
            op::INFO => Reply::data(
                lk::ABI_MAJOR,
                lk::ABI_MINOR,
                features,
                10_000_000,
                self.harts,
                arch::QUANTUM,
            ),
            op::LIMITS => Reply::data(
                N,
                group::LOCKS,
                versions::MARKS,
                trace::CAP,
                group::OUT,
                memory::PRIVATE,
            ),
            _ => {
                let t = &self.group.tasks[id];
                Reply::data(
                    id,
                    self.id,
                    t.quanta,
                    t.cpu,
                    self.group.elapsed,
                    self.group.head,
                )
            }
        }
    }
    fn command(&mut self, num: usize, x: [usize; 6]) -> Reply {
        let result = self.apply(num, x);
        if result.code == 0 {
            match num {
                op::START => self.branches.main_started(x[0]),
                op::RUN | op::PICK | op::ADVANCE | op::FOLLOW => self.branches.track_main(),
                // Changes without an exact run log separate two merge histories.
                // Branches forked after this point can still merge normally.
                op::SPAWN
                | op::ADOPT
                | op::GUARD
                | op::ADAPT
                | op::INFER
                | op::GRAPH
                | op::CONTEXT => self.branches.fence_main(),
                op::DISK if x[0] == 1 => self.branches.fence_main(),
                _ => {}
            }
        }
        // Failed commands leave an inspectable completed trial intact.
        // A successful RACE installs its own new set of completed lanes.
        if result.code == 0
            && (matches!(
                num,
                op::SPAWN
                    | op::LOAD
                    | op::START
                    | op::RESET
                    | op::RUN
                    | op::PICK
                    | op::ADVANCE
                    | op::GUARD
                    | op::ADAPT
                    | op::INFER
                    | op::GRAPH
                    | op::CONTEXT
                    | op::FOLLOW
                    | op::RESTORE
                    | op::COMMIT
            ) || (num == op::DISK && x[0] == 1))
        {
            self.lanes = 0;
        }
        result
    }
    fn apply(&mut self, num: usize, x: [usize; 6]) -> Reply {
        match num {
            op::BRANCH_CREATE => self.branch_create(x),
            op::BRANCH_RUN => self.branch_run(x),
            op::BRANCH_INFO => self.branch_info(x),
            op::BRANCH_CTL => self.branch_ctl(x),
            op::BRANCH_MERGE => self.branch_merge(x),
            op::MERGE_INFO => self.branches.merge_info(x),
            op::BRANCH_DERIVE => self.branch_derive(x),
            op::DERIVE_INFO => self.branches.derive_info(x[0], x[1]),
            op::HISTORY_CREATE => self.history_create(x),
            op::HISTORY_INFO => self.branches.history_info(x),
            op::HISTORY_CTL => self.branches.history_ctl(x),
            op::HISTORY_DERIVE => self.history_derive(x),
            op::RACE => self.race(x),
            op::GUARD | op::ADAPT | op::INFER | op::GRAPH | op::CONTEXT => self.guard_begin(x, num),
            op::CONDITION => self.condition_command(x),
            op::GRAPH_INFO if self.guard.graph => self.graph.read(x[0], x[1]),
            op::GRAPH_INFO => Reply::error(err::NOENT),
            op::RULE => self.rule_command(x),
            op::HINT => self.hints.command(x),
            op::ATTEMPT if self.guard.graph && x[1] == 2 => self.graph.kind(x[0]),
            op::ATTEMPT => self.guard.read(x[0], x[1]),
            op::LANE => self.lane(x[0], x[1]),
            op::LANE_TRACE => self.lane_trace(x[0], x[1], x[2]),
            op::ADOPT => self.adopt(x[0]),
            op::INFO | op::LIMITS | op::WHO => self.info(num, 0, x[0]),
            op::SPAWN | op::LOAD if self.versions.len != 0 => Reply::error(err::BUSY),
            op::LOAD => self.vm.load(x[0], x[1]),
            op::INPUT => self.vm.input(x[0]),
            op::IMAGE_INFO => self.vm.info(x[0]),
            op::PLAN => self.group.plan(x[0]),
            op::LINKS => self.group.links(x[0]),
            op::SPAWN => self.group.spawn(&mut self.vm, x),
            op::START => self.group.start(x[0]),
            op::TASK => self.group.task_info(x[0]),
            op::REG => self.group.reg(x[0], x[1]),
            op::RESET => {
                self.guard = guard::Guard::EMPTY;
                self.branches.forget_report();
                self.branches.clear(&mut self.vm.pool);
                self.versions.clear(&mut self.vm.pool);
                self.group.clear(&mut self.vm.pool);
                self.history.clear(&mut self.vm.pool);
                self.vm.unload_extra();
                Reply::one(self.vm.pool.used)
            }
            op::RUN | op::PICK | op::FOLLOW | op::ADVANCE => self.prepare(num, x),
            op::HEAD => Reply::data(
                self.group.head,
                self.group.elapsed,
                self.trace.first(),
                self.trace.sequence,
                self.group.count,
                self.versions.len,
            ),
            op::READY => Reply::data(
                self.group.ready(),
                self.group.mask(),
                self.group.cursor,
                self.group.parked(),
                self.group.deadlocked() as usize,
                0,
            ),
            op::TRACE => self.trace.read(x[0], x[1]),
            op::SAVE => {
                let r = self.versions.save(&self.group, &self.history, &mut self.vm);
                if r.code == 0 {
                    self.branches.mark_saved(self.versions.slot(r.a).unwrap());
                }
                r
            }
            op::RESTORE => self.restore(x[0], x[1]),
            op::AFFECTED => self.versions.affected(&self.group, x[0], x[1]),
            op::DIGEST => self.group.digest(&mut self.vm.pool, &self.history, x[0]),
            op::DISK => self.disk_cmd(x[0], x[1]),
            op::DROP => {
                let idx = self.versions.slot(x[0]);
                let r = self.versions.discard(x[0], &mut self.vm.pool);
                if let Ok(i) = idx {
                    self.branches.mark_dropped(i);
                }
                r
            }
            op::CAUSE => self.versions.cause(&self.group, x[0], x[1], x[2]),
            op::SNAP_STATS if x[0] == 2 => self.group.disk.stats(&self.vm.pool),
            op::SNAP_STATS => self.history.stats(&self.vm.pool, x[0]),
            op::MEMORY => Reply::data(
                self.vm.pool.used,
                self.vm.pool.peak,
                self.vm.pool.copied,
                self.vm.pool.faults,
                self.versions.len,
                memory::PAGE,
            ),
            op::PAGE if !self.group.valid(x[0]) => Reply::error(err::NOENT),
            op::PAGE => {
                let t = &self.group.tasks[x[0]];
                self.vm
                    .details(t.image, &t.pages, x[1])
                    .unwrap_or(Reply::error(err::RANGE))
            }
            op::COMMIT => self.commit(),
            op::TAKE => self.mail.take(),
            op::WRITE => {
                let n = x[1];
                let mut data = [0u8; 1024];
                if n > data.len() || self.vm.read_root(x[0], &mut data[..n]).is_none() {
                    return Reply::error(err::RANGE);
                }
                for &ch in &data[..n] {
                    uart::put(ch)
                }
                Reply::one(n)
            }
            op::EXIT => uart::poweroff(x[0].min(255) as u32),
            _ => Reply::error(err::NOSYS),
        }
    }

    fn disk_cmd(&mut self, action: usize, arg: usize) -> Reply {
        match action {
            0 => Reply::data(
                virtio::online() as usize,
                disk::DISK_BLOCKS,
                self.group.disk.persisted_mask as usize,
                self.group.disk.pending_len as usize,
                virtio::plic_irqs(),
                virtio::hw_flushes(),
            ),
            1 => {
                if !virtio::online() {
                    return Reply::error(err::OFFLINE);
                }
                let (applied, dropped) = match self.group.disk.crash(&mut self.vm.pool, arg) {
                    Ok(v) => v,
                    Err(e) => return Reply::error(e),
                };
                let g = &mut self.group;
                g.shared.release(&mut self.vm.pool);
                g.owners = [0; group::LOCKS];
                g.vc = [[0; N + 1]; N + 1];
                g.lock_vc = [[0; N + 1]; group::LOCKS];
                self.history.clear(&mut self.vm.pool);
                g.lr_owner = 0;
                for tid in 1..=g.count {
                    let t = &mut g.tasks[tid];
                    if t.state != lk::state::PARKED {
                        t.state = lk::state::DONE;
                        t.object = 0;
                        t.nout = 0;
                    } else {
                        g.vc[tid][tid] = 1;
                    }
                }
                self.versions.invalidate_local();
                let r = trace::Record {
                    parent: g.head,
                    event: lk::event::CRASH,
                    object: arg,
                    after: g.ready(),
                    start: g.elapsed,
                    end: g.elapsed,
                    ..trace::Record::EMPTY
                };
                g.head = self.trace.add(r);
                Reply::data(
                    applied,
                    g.disk.persisted_mask as usize,
                    dropped,
                    g.head,
                    0,
                    0,
                )
            }
            2 => {
                if !virtio::online() {
                    return Reply::error(err::OFFLINE);
                }
                let n = self.group.disk.pending_len as usize;
                if arg >= n {
                    return Reply::error(err::NOENT);
                }
                Reply::data(
                    self.group.disk.pending[arg] as usize,
                    n,
                    self.group.disk.persisted_mask as usize,
                    0,
                    0,
                    0,
                )
            }
            _ => Reply::error(err::ARG),
        }
    }
}

#[panic_handler]
fn panic(p: &PanicInfo) -> ! {
    log!("LK PANIC {}", p);
    uart::poweroff(2)
}
