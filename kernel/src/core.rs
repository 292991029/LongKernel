//! Boot the external initial program directly. No experiment monitor or worker.
#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use longkernel::{arch, desk::Desk, fdt, log, memory::Pool, uart};
const _: &str = include_str!("../link.ld");

struct Machine {
    pool: Pool,
    session: Desk,
}

struct Local(UnsafeCell<Machine>);
// Only hart zero enters supervisor mode. Kernel traps do not nest.
unsafe impl Sync for Local {}
static LOCAL: Local = Local(UnsafeCell::new(Machine {
    pool: Pool::EMPTY,
    session: Desk::EMPTY,
}));

#[no_mangle]
extern "C" fn supervisor(hart: usize, dtb: usize) -> ! {
    arch::init();
    uart::init();
    let board = unsafe { fdt::board(dtb) };
    log!(
        "LongCore 0.1 | M -> S | hart={} init_pages={}",
        hart,
        board.application.pages
    );
    if board.application.pages == 0 {
        log!("No initial program. Supply -initrd.");
        uart::poweroff(1);
    }
    let k = unsafe { &mut *LOCAL.0.get() };
    k.pool.init(dtb, board.application, &[]);
    k.session.boot(&mut k.pool, abi::role::INIT);
    unsafe { arch::enter_task(k.session.dispatch()) }
}

#[no_mangle]
extern "C" fn handle_trap(cause: usize, address: usize) -> *const arch::Frame {
    let k = unsafe { &mut *LOCAL.0.get() };
    k.session.trap(&mut k.pool, cause, address);
    if !k.session.running {
        log!("Initial program exited");
        uart::poweroff(1);
    }
    k.session.dispatch()
}
