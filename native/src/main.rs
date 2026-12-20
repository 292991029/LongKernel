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
mod execute;
#[path = "../../kernel/src/fdt.rs"]
mod fdt;
mod group;
mod ipc;
mod memory;
mod parallel;
mod trace;
#[path = "../../kernel/src/uart.rs"]
#[allow(dead_code)]
mod uart;
mod versions;

const _: &str = include_str!("../rv64.ld");
const HARTS: usize = 4;
const N: usize = 8;
global_asm!(".equ LK_HARTS, {harts}", include_str!("../../kernel/src/start.S"),harts=const HARTS);

#[no_mangle]
#[link_section = ".data.boot"]
static LK_RELEASED: AtomicU32 = AtomicU32::new(0);
struct Core {
    id: usize,
    lanes: usize,
    group: group::Group,
    versions: versions::Versions,
    trace: trace::Trace,
    run: execute::Run,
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
        versions: versions::Versions::EMPTY,
        trace: trace::Trace::EMPTY,
        run: execute::Run::EMPTY,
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
        log!(
            "LongKernel native | ABI {}.{} | RV64 Sv39 | harts={} | ELF={} bytes | release={}",
            lk::ABI_MAJOR,
            lk::ABI_MINOR,
            k.harts,
            bytes.len(),
            env!("CARGO_PKG_VERSION")
        );
        k.root_pages = k.vm.fresh(0);
        k.vm.bind(0, 0, &k.root_pages);
        k.root = Frame::new(0, [lk::ABI_MAJOR, lk::ABI_MINOR, k.harts, k.vm.pinned]);
        k.root.satp = k.vm.satp(0);
        k.root.pc = k.vm.program(0).unwrap().entry;
        LK_RELEASED.store(1, Ordering::Release);
        arch::arm(arch::QUANTUM * 100);
        unsafe { arch::enter_task(core::ptr::addr_of!(k.root)) }
    }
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
        // Failed commands leave an inspectable completed trial intact.
        // A successful RACE installs its own new set of completed lanes.
        if result.code == 0
            && matches!(
                num,
                op::SPAWN
                    | op::LOAD
                    | op::START
                    | op::RESET
                    | op::RUN
                    | op::PICK
                    | op::FOLLOW
                    | op::RESTORE
                    | op::COMMIT
            )
        {
            self.lanes = 0;
        }
        result
    }
    fn apply(&mut self, num: usize, x: [usize; 6]) -> Reply {
        match num {
            op::RACE => self.race(x),
            op::LANE => self.lane(x[0], x[1]),
            op::LANE_TRACE => self.lane_trace(x[0], x[1], x[2]),
            op::ADOPT => self.adopt(x[0]),
            op::INFO | op::LIMITS | op::WHO => self.info(num, 0, x[0]),
            op::SPAWN | op::LOAD if self.versions.len != 0 => Reply::error(err::BUSY),
            op::LOAD => self.vm.load(x[0], x[1]),
            op::IMAGE_INFO => self.vm.info(x[0]),
            op::PLAN => self.group.plan(x[0]),
            op::LINKS => self.group.links(x[0]),
            op::SPAWN => self.group.spawn(&mut self.vm, x),
            op::START => self.group.start(x[0]),
            op::TASK => self.group.task_info(x[0]),
            op::REG => self.group.reg(x[0], x[1]),
            op::RESET => {
                self.versions.clear(&mut self.vm.pool);
                self.group.clear(&mut self.vm.pool);
                self.vm.unload_extra();
                Reply::one(self.vm.pool.used)
            }
            op::RUN | op::PICK | op::FOLLOW => self.prepare(num, x),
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
            op::SAVE => self.versions.save(&self.group, &mut self.vm),
            op::RESTORE => self.restore(x[0], x[1]),
            op::AFFECTED => self.versions.affected(&self.group, x[0], x[1]),
            op::DIGEST => self.group.digest(&mut self.vm.pool, x[0]),
            op::DROP => self.versions.discard(x[0], &mut self.vm.pool),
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
}

#[panic_handler]
fn panic(p: &PanicInfo) -> ! {
    log!("LK PANIC {}", p);
    uart::poweroff(2)
}
