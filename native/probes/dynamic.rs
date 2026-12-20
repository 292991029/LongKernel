//! Compile with LK_ELF set to the absolute path of the foreign.c ELF.
//! No boot modules here. The controller passes bytes through the public ABI.
#![no_std]
#![no_main]
use lk::{self as k, err, policy as p, stop};

static WORKER: &[u8] = include_bytes!(env!("LK_ELF"));

extern "C" fn call(_: usize, id: usize) -> ! {
    let r = k::call(2, 30, id).result().unwrap();
    k::exit(r.b)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    assert_eq!(k::image_info(0).e, 1);
    assert_eq!(k::load(&[]).code, err::RANGE);
    assert_eq!(k::load(&WORKER[..52]).code, err::ARG);
    assert_eq!(
        k::raw(k::op::LOAD, [0x401fa000, 256, 0, 0, 0, 0]).code,
        err::RANGE
    );
    // Truncate after .text but before the data segment, exercising cleanup.
    assert_eq!(k::load(&WORKER[..0x2000]).code, err::ARG);
    assert_eq!(k::memory().a, base);
    for round in 0..16 {
        let m = k::load(WORKER).result().unwrap();
        assert_eq!((m.a, m.e), (1, 2));
        assert_eq!(k::load(WORKER).a, 2);
        assert_eq!(k::load(WORKER).code, err::FULL);
        k::spawn(call, 0, 8, 0, false).result().unwrap();
        let image = 1 + round % 2;
        assert_eq!(k::spawn_image(image, 5, 1, 0, false).a, 2);
        assert_eq!(k::links(2).a, image);
        let snap = k::save().result().unwrap();
        assert_eq!(k::load(WORKER).code, err::BUSY);
        assert_eq!(k::finish(p::PI).a, stop::FINISHED);
        assert_eq!(k::task(1).c, 42);
        k::restore(snap.a, 0).result().unwrap();
        if k::info(1).e >= 2 {
            assert_eq!(k::race(p::PI, 0, 0, k::ANY, 32, 0).a, 1);
            assert_eq!(k::lane(1, 0).a, stop::FINISHED);
            k::adopt(1).result().unwrap();
        } else {
            assert_eq!(k::finish(p::RR).a, stop::FINISHED);
        }
        assert_eq!(k::task(1).c, 42);
        assert_eq!(k::commit().a, 1);
        assert_eq!(k::take().b, 42);
        assert_eq!(k::reset().a, base);
        assert_eq!(k::image_info(1).code, err::NOENT);
    }
    k::println!(
        "DYNAMIC PASS | runtime_loads=32 resets=16 baseline={} final={} reply=42",
        base,
        k::memory().a
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
