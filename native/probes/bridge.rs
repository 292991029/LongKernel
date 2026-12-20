//! An external controller. Load one or two separate binaries with --module.
#![no_std]
#![no_main]
use lk::{self as k, err, event, policy as p, state, stop};

extern "C" fn sender(count: usize, _: usize) -> ! {
    let mut current = 30;
    for tid in 2..=count + 1 {
        let tag = 0x8800 + tid;
        let r = k::call(tid, current, tag).result().unwrap();
        assert_eq!((r.a, r.c), (tid, tag));
        current = r.b;
    }
    k::emit(current, 1).result().unwrap();
    k::exit(current)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(major: usize, minor: usize, harts: usize, modules: usize) -> ! {
    let caps = k::info(major).result().unwrap();
    assert_eq!((major, minor, harts), (caps.a, caps.b, caps.e));
    assert!(caps.c & k::feature::IMAGES != 0);
    assert!(
        (1..=2).contains(&modules),
        "provide --module foreign.c or foreign.rs"
    );
    let before = k::memory().a;
    assert_eq!(k::image_info(0).e, modules + 1);
    assert_eq!(k::image_info(modules + 1).code, err::NOENT);
    let expected = 30 + 12 * modules;
    for round in 0..4 {
        k::spawn(sender, modules, 6, 1, false).result().unwrap();
        for image in 1..=modules {
            let layout = k::image_info(image).result().unwrap();
            let spawned = k::spawn_image(image, 5, 1, 90, false).result().unwrap();
            assert_eq!(spawned.a, 1 + image);
            assert_eq!(k::reg(spawned.a, 32).a, layout.a);
        }
        assert_eq!(k::pick(1, 0).c, event::CALL);
        let m = k::save().result().unwrap();
        assert_eq!(k::task(1).a, state::SEND);
        assert_eq!(k::follow(1, 16, 0).a, stop::READY);
        assert_eq!(k::finish(p::EDF).a, stop::FINISHED);
        assert_eq!(k::task(1).c, expected);
        k::restore(m.a, 0).result().unwrap();
        assert_eq!(k::task(1).a, state::SEND);
        if harts >= 2 {
            let packed = (1..harts).fold(0, |a, h| {
                a | ([p::EDF, p::RR, p::PI][h - 1] << (8 * (h - 1)))
            });
            assert_eq!(
                k::race(packed, 0, 0, k::ANY, 64, 0).result().unwrap().a,
                harts - 1
            );
            for h in 1..harts {
                assert_eq!(k::lane(h, 0).a, stop::FINISHED);
                assert_eq!(k::lane(h, 2).c, expected);
            }
            k::adopt(round % (harts - 1) + 1).result().unwrap();
        } else {
            assert_eq!(k::finish(p::RR).a, stop::FINISHED);
        }
        assert_eq!(k::task(1).c, expected);
        assert_eq!(k::commit().a, modules + 1);
        for image in 1..=modules {
            let out = k::take().result().unwrap();
            assert_eq!(
                (out.a, out.b, out.c),
                (1 + image, 30 + 12 * image, 1 + image)
            );
        }
        let last = k::take().result().unwrap();
        assert_eq!((last.a, last.b, last.c), (1, expected, 1));
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(k::reset().a, before);
        assert_eq!(k::image_info(0).e, modules + 1);
    }
    k::println!(
        "BRIDGE PASS | independent_elfs={} harts={} reply={} resets=4 pages={}",
        modules + 1,
        harts,
        expected,
        before
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
