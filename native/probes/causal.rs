//! A queryable rollback graph. Reconstruct each closure from the external ABI.
#![no_std]
#![no_main]
use lk::{self as k, err, event, policy, reason as why};

fn check_graph(mark: usize) {
    let before = (k::head(), k::digest(1));
    let n = before.0.e;
    let mut successors = [0usize; 9];
    for id in 1..=n {
        let mut direct = 0;
        for to in 1..=n {
            let edge = k::cause(mark, id, to).result().unwrap();
            if edge.a != 0 {
                direct |= k::mask(to);
            } else {
                assert_eq!(edge, k::Reply::OK);
            }
        }
        assert_eq!(direct, k::cause(mark, id, 0).result().unwrap().a);
        successors[id] = direct;
    }
    for seed in 1..1 << n {
        let mut s = seed;
        loop {
            let prev = s;
            for id in 1..=n {
                if s & k::mask(id) != 0 {
                    s |= successors[id];
                }
            }
            if prev == s {
                break;
            }
        }
        assert_eq!(k::affected(mark, seed).result().unwrap().a, s);
    }
    let after = (k::head(), k::digest(1));
    assert_eq!(
        (before.0, before.1.a, before.1.b),
        (after.0, after.1.a, after.1.b)
    );
}

extern "C" fn actor(role: usize, id: usize) -> ! {
    let p = (k::SHARED + 40) as *mut usize;
    match role {
        0 => {
            k::lock(3).result().unwrap();
            k::unlock(3).result().unwrap();
        }
        1 => unsafe {
            core::ptr::write_volatile(p, id);
        },
        2 => unsafe {
            core::ptr::read_volatile(p);
        },
        3 => k::exit(id),
        4 => {
            assert_eq!(k::call(1, 9, 0).code, err::PEER);
        }
        5 => {
            let mut b = [0u8; 512];
            k::blk_read(7, b.as_mut_ptr() as usize).result().unwrap();
        }
        6 => {
            let b = [4u8; 512];
            k::blk_write(2, b.as_ptr() as usize).result().unwrap();
        }
        7 => {
            k::blk_flush().result().unwrap();
        }
        8 => {
            unsafe {
                core::ptr::read_volatile(p);
            }
            k::burn(3);
            k::yield_now();
        }
        _ => k::exit(100),
    }
    k::exit(id)
}

fn start(roles: &[usize]) -> usize {
    k::reset().result().unwrap();
    for &r in roles {
        k::spawn(actor, r, 1, 0, false).result().unwrap();
    }
    k::save().result().unwrap().a
}
fn pick(t: usize) -> usize {
    k::pick(t, 0).result().unwrap().c
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    let len = k::input(0).result().unwrap().a;
    let mut buf = [0u8; 71];
    let mut pos = 0;
    while pos < len {
        let n = k::read_input(pos, &mut buf).unwrap();
        assert!(n > 0 && n <= buf.len());
        for (i, &v) in buf[..n].iter().enumerate() {
            assert_eq!(v, (pos + i) as u8);
        }
        pos += n;
    }
    assert_eq!(k::read_input(len, &mut buf), Ok(0));
    assert_eq!(k::read_input(len + 1, &mut buf), Err(err::RANGE));
    assert_eq!(k::cause(0, 1, 2).code, err::NOENT);
    let mark = start(&[1, 8]);
    assert_eq!(k::advance(1, 0).code, err::RANGE);
    assert_eq!(k::advance(2, 257).code, err::RANGE);
    assert_eq!(k::advance(0, 1).code, err::NOENT);
    assert_eq!(k::advance(1, 64).c, event::EXIT);
    assert_eq!(k::advance(1, 1).code, err::STATE);
    let cut = k::advance(2, 1).result().unwrap();
    assert_eq!((cut.a, cut.c, cut.e), (k::stop::STEPS, event::TIMER, 1));
    k::restore(mark, 0).result().unwrap();
    assert_eq!(k::advance(1, 64).c, event::EXIT);
    let seq = k::head().a;
    let advance = k::advance(2, 64).result().unwrap();
    let last = k::head().a;
    assert_eq!((advance.a, advance.c), (k::stop::EVENT, event::YIELD));
    assert!(advance.e >= 4 && last - seq == advance.e);
    assert_eq!(k::trace(last, 5).a, 0);
    let hit = k::first_conflict(last, advance.e);
    assert_eq!((hit.b, hit.e), (k::SHARED + 40, 1));
    assert_eq!(k::first_conflict(last, 0).code, err::ARG);
    assert_eq!(k::first_conflict(last, last + 1).code, err::ARG);
    assert_eq!(k::task(2).e, advance.e - 1);
    check_graph(mark);
    let m = start(&[0, 0, 3]);
    assert_eq!((pick(1), pick(2)), (event::LOCK, event::WAIT));
    let e = k::cause(m, 1, 2);
    assert_eq!((e.a, e.b, e.f), (why::WAIT | why::PENDING, 8, k::head().a));
    let held = k::save().a;
    assert_eq!(k::cause(held, 2, 1).a, why::AT_MARK);
    check_graph(m);
    check_graph(held);
    assert_eq!(pick(1), event::UNLOCK);
    let e = k::cause(m, 1, 2);
    assert_eq!((e.a, e.b), (why::LOCK | why::WAIT | why::WAKE, 8));
    assert_eq!(k::trace(e.f, 0).f, event::WAIT);
    check_graph(m);
    assert_eq!(k::restore(m, 1).a, 3);
    assert_eq!(k::cause(held, 1, 2).code, err::STALE);
    assert_eq!(k::cause(m, 1, 0).a, 0);
    k::restore(held, 0).result().unwrap();
    check_graph(held);
    assert_eq!(k::cause(m, 1, 2).code, err::STALE);

    let m = start(&[1, 1, 2, 3]);
    k::finish(policy::FIXED).result().unwrap();
    for id in 1..=4 {
        assert_eq!(k::task(id).c, id);
    }
    assert_eq!(k::cause(m, 1, 2).a, why::SHARED | why::COWRITE);
    assert_eq!(k::cause(m, 2, 1).a, why::COWRITE);
    assert_eq!(k::cause(m, 1, 3).a, why::SHARED);
    assert_eq!(k::cause(m, 2, 3).c, k::SHARED + 40);
    assert_eq!(k::cause(m, 3, 1).a, 0);
    check_graph(m);
    assert_eq!(k::restore(m, 4).a, 4);
    assert_eq!(k::cause(m, 1, 3).a, 0);
    assert_eq!(k::cause(m, 1, 2).a, why::SHARED | why::COWRITE);
    check_graph(m);
    if harts > 1 {
        k::race(policy::FIXED, event::NONE, 0, k::ANY, 16, 0)
            .result()
            .unwrap();
        k::adopt(1).result().unwrap();
        assert_eq!(k::cause(m, 1, 2).code, err::STALE);
        k::restore(m, 0).result().unwrap();
        check_graph(m);
    }

    let m = start(&[3, 4]);
    k::finish(policy::FIXED).result().unwrap();
    assert_eq!(k::cause(m, 1, 2).a, why::PEER);
    k::commit().result().unwrap();
    assert_eq!(k::cause(m, 1, 2).code, err::STALE);
    let disk = k::disk_info().a;
    if disk != 0 {
        let m = start(&[5, 6, 7, 3]);
        k::finish(policy::FIXED).result().unwrap();
        let e = k::cause(m, 2, 1);
        assert_eq!((e.a, e.d, e.e), (why::DISK, 4, 128));
        assert_eq!(k::cause(m, 3, 1).d, 4);
        assert_eq!(k::cause(m, 1, 2).a, 0);
        check_graph(m);
        assert_eq!(k::restore(m, 2).a, 7);
        assert_eq!(k::disk_info().c, 0);
        check_graph(m);
    }
    assert_eq!(k::reset().a, base);
    k::println!(
        "CAUSAL PASS | edges=lock,wait,wake,word,cowrite,peer masks=all stale=ok disk={} harts={}",
        disk,
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
