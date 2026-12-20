//! Two durable branch handles stage different sectors. A flush spanning
//! two overlay pages must either fit the budget in full or remain pending.
//! Run with --fail-write 1 to fail the first physical COMMIT.
#![no_std]
#![no_main]
use lk::{self as k, branch as b, err, event, policy as p, stop};

extern "C" fn writer(v: usize, id: usize) -> ! {
    let buf = [v as u8; 512];
    for sector in [0, 1, 9] {
        k::blk_write(sector, buf.as_ptr() as usize)
            .result()
            .unwrap();
    }
    k::yield_now();
    k::blk_flush().result().unwrap();
    k::emit(v, id).result().unwrap();
    k::exit(v)
}
#[repr(align(4096))]
struct Buffer([u8; 8192]);
static mut BLOCK: Buffer = Buffer([0; 8192]);
extern "C" fn reader(_: usize, _: usize) -> ! {
    // The copy to user memory crosses a page boundary.
    let base = unsafe { core::ptr::addr_of_mut!(BLOCK.0).cast::<u8>().add(3840) };
    for sector in [0, 1, 9] {
        k::blk_read(sector, base as usize).result().unwrap();
        for i in 0..512 {
            if unsafe { core::ptr::read_volatile(base.add(i)) } != 42 {
                k::exit(1);
            }
        }
    }
    k::exit(42)
}
fn info(id: usize, part: usize) -> k::Reply {
    k::branch_info(id, part, 0, 0).result().unwrap()
}
fn create(tid: usize) -> usize {
    let id = k::branch_create(0, 100, 500_000, 16, 2, 0)
        .result()
        .unwrap()
        .a;
    k::branch_ctl(id, b::START, tid, 0, 0, 0).result().unwrap();
    id
}
fn run(id: usize, event: usize) -> k::Reply {
    k::branch_run(id, p::FIXED, event, 0, k::ANY, 60)
        .result()
        .unwrap()
}
fn quota(id: usize, max: usize) {
    k::branch_ctl(id, b::SET_LIMITS, 100, 500_000, max, 2)
        .result()
        .unwrap();
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    k::spawn(writer, 13, 1, 0, true).result().unwrap();
    k::spawn(writer, 42, 1, 0, true).result().unwrap();
    k::spawn(reader, 0, 1, 0, true).result().unwrap();
    let other = create(1);
    let chosen = create(2);
    assert_eq!(run(other, 0).a, stop::BLOCKED);
    assert_eq!(run(chosen, event::YIELD).c, event::YIELD);
    let before = info(chosen, b::USAGE).c;
    quota(chosen, before + 1);
    assert_eq!(run(chosen, 0).a, stop::QUOTA);
    assert_eq!(info(chosen, b::USAGE).c, before);
    assert_eq!(info(chosen, b::LIMITS).e, 2);
    let private = info(chosen, b::DISK);
    assert_eq!((private.a, private.b), (0, 3));
    assert_eq!(info(other, b::DISK).a, 0x203);
    assert_eq!((k::disk_info().c, k::disk_info().d), (0, 0));
    quota(chosen, before + 2);
    assert_eq!(run(chosen, 0).a, stop::BLOCKED);
    assert_eq!(info(chosen, b::USAGE).c, before + 2);
    assert_eq!(info(chosen, b::DISK).a, 0x203);
    k::branch_ctl(chosen, b::ADOPT, 0, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!(k::commit().code, err::STATE);
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(info(other, b::DISK).a, 0x203);
    let committed = k::commit().result().unwrap();
    assert_eq!((committed.a, committed.d), (1, 3));
    assert_eq!(k::branch_info(other, b::STATUS, 0, 0).code, err::STALE);
    assert_eq!(k::take().result().unwrap().b, 42);
    assert_eq!(k::take().code, err::NOENT);
    let check = create(3);
    quota(check, 1);
    assert_eq!(run(check, 0).a, stop::QUOTA);
    let spent = info(check, b::USAGE).c;
    assert_eq!(info(check, b::LIMITS).e, 2);
    quota(check, spent + 8);
    assert_eq!(run(check, 0).a, stop::BLOCKED);
    assert_eq!(k::branch_info(check, b::TASK, 3, 0).c, 42);
    assert_eq!(k::reset().a, base);
    k::println!(
        "BRANCH DISK PASS | pending=3 two_page_flush=atomic retry=ok lost=13 persisted=42 harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
