//! Cross-layout inference. Task IDs, deadlines, relative rank of the
//! bystander and number of elapsed quanta are not part of an exported edge.
#![no_std]
#![no_main]
use lk::{self as k, event, guard as g, policy as p, rule as r, stop};
#[path = "common/rules.rs"]
mod rules;
const CELL: usize = k::SHARED + 24;
const SCOPE: usize = 0x3344;
fn rule(a: usize) -> k::Reply {
    k::rule(a, 0, 0, 0, 0, 0).result().unwrap()
}
extern "C" fn reader(_: usize, id: usize) -> ! {
    k::lock(0).result().unwrap();
    let value = unsafe { core::ptr::read_volatile(CELL as *const u32) } as usize;
    if value != 42 {
        k::emit(666, id).result().unwrap();
        unsafe { core::arch::asm!("unimp", options(noreturn, nostack)) }
    }
    k::unlock(0).result().unwrap();
    k::emit(value, id).result().unwrap();
    k::exit(value)
}
extern "C" fn writer(value: usize, _: usize) -> ! {
    k::lock(0).result().unwrap();
    k::yield_now();
    unsafe {
        core::ptr::write_volatile(CELL as *mut u32, value as u32);
    }
    k::unlock(0).result().unwrap();
    k::exit(42)
}
extern "C" fn noise(_: usize, _: usize) -> ! {
    unsafe {
        core::ptr::write_volatile((CELL + 8) as *mut u32, 777);
    }
    k::exit(42)
}
fn spawn(task: extern "C" fn(usize, usize) -> !, arg: usize, pri: usize) -> usize {
    k::spawn(task, arg, pri, pri * 10, false)
        .result()
        .unwrap()
        .a
}
fn setup(layout: usize) -> (usize, usize, usize) {
    k::reset().result().unwrap();
    match layout {
        4 => {
            spawn(reader, 0, 9);
            spawn(noise, 0, 1);
            spawn(writer, 42, 3);
            (1, 3, 2)
        }
        3 => {
            spawn(writer, 42, 5);
            spawn(reader, 0, 10);
            spawn(noise, 0, 12);
            (2, 1, 3)
        }
        2 => {
            spawn(reader, 0, 6);
            spawn(writer, 42, 2);
            spawn(noise, 0, 4);
            (1, 2, 3)
        }
        _ => {
            spawn(noise, 0, 13);
            spawn(writer, 42, 1);
            spawn(reader, 0, 8);
            (3, 2, 1)
        }
    }
}
fn run(layout: usize, expect: Option<bool>, local: bool) {
    let (reader_id, writer_id, other) = setup(layout);
    let key = |id| k::rule(r::ROLE, id, 0, 0, 0, 0).result().unwrap().a;
    let (wr, rd) = (key(writer_id), key(reader_id));
    let root = k::head().a;
    let mark = if local {
        k::save().result().unwrap().a
    } else {
        0
    };
    let result = k::infer(p::FIXED, SCOPE, 64, 0, g::UNTIL_EMIT | reader_id, 42)
        .result()
        .unwrap();
    let last = rule(r::LAST);
    let stats = rule(r::STATS);
    k::println!("LKINFER layout={} reader={} writer={} status={} redirects={} rejected={} attempts={} winner={} probe={} entries={} base={}",
        layout,reader_id,writer_id,last.a,last.d,last.f,result.c,result.b,last.e,stats.a,last.b);
    let sites = rule(r::SITES);
    let ev = rule(r::EVIDENCE);
    let entry = rule(r::READ);
    assert_eq!((entry.b, entry.c), (wr, rd));
    assert_eq!(
        (sites.a, sites.b, sites.c, sites.d),
        (writer_id, reader_id, CELL, 4)
    );
    assert_eq!(
        (entry.d, entry.e),
        ((24 << 8) | 4, (sites.e << 32) | sites.f)
    );
    assert_eq!(ev.b, 42);
    assert_eq!(
        (k::trace(ev.d, 0).c, k::trace(ev.e, 0).c),
        (writer_id, reader_id)
    );
    assert!(ev.d < ev.e);
    let win = k::attempt(result.b, 1).result().unwrap();
    assert_eq!(k::trace(win.b, 0).b, root);
    assert_eq!(k::attempt(result.b, 0).a, stop::REACHED);
    assert_eq!(k::trace(win.c, 0).f, event::EMIT);
    let first = k::trace(win.b, 0).c;
    let warm = last.a == r::HIT;
    if let Some(hit) = expect {
        assert_eq!(warm, hit);
    }
    if warm {
        assert_eq!(
            (result.a, result.c, last.a, last.b, last.c, last.e),
            (g::CLEAN, 1, r::HIT, 0, 1, 0)
        );
        assert!(last.d >= 2);
        assert_eq!(k::attempt(1, 2).a, r::CONSTRAINED);
        assert_eq!(
            first,
            if matches!(layout, 1 | 3) {
                other
            } else {
                writer_id
            }
        );
        assert_eq!(k::head().a, win.c);
    } else {
        assert_eq!(
            (result.a, last.a, last.b, last.e),
            (g::RECOVERED, r::LEARNED, 1 + last.f, result.c)
        );
        assert_eq!(k::attempt(last.b, 0).a, stop::FAULT);
        assert!(last.e > result.b);
        assert_eq!(k::attempt(last.e, 2).a, r::PROBE);
        assert_eq!(k::attempt(last.e, 0).a, stop::FAULT);
        assert_eq!(
            (ev.a, k::trace(ev.c, 0).c, k::trace(ev.f, 0).c),
            (0, reader_id, reader_id)
        );
        let probe = k::attempt(last.e, 1);
        assert!(probe.b <= ev.f && ev.f <= probe.c);
        assert_eq!(k::trace(probe.b, 0).b, root);
        assert_eq!(k::trace(k::head().a, 0).b, win.c);
        assert_eq!(k::trace(k::head().a, 1).b, k::attempt(1, 1).c);
        if local {
            assert_eq!(win.d, 0);
        }
    }
    if local {
        k::discard(mark).result().unwrap();
    }
    assert_eq!(k::take().code, k::err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 1);
    let receipt = k::take().result().unwrap();
    assert_eq!(
        (receipt.a, receipt.b, receipt.c),
        (reader_id, 42, reader_id)
    );
    assert_eq!(k::take().code, k::err::NOENT);
    k::println!("LKEDGE store={:#x} load={:#x} address={:#x} width={} old={} new={} first={} producer_seq={} consumer_seq={} receipt={}",
        sites.e,sites.f,sites.c,sites.d,ev.a,ev.b,first,ev.d,ev.e,receipt.b);
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::INFER, 0);
    if k::input(0).a != 0 {
        rules::import();
        run(harts, None, false);
        rules::export();
        k::println!("PRECEDENCE PASS | layout={} harts={}", harts, harts);
        k::exit(0)
    }
    run(4, Some(false), false);
    for layout in 1..=4 {
        run(layout, Some(true), false);
    }
    assert_eq!((rule(r::STATS).d, rule(r::STATS).f), (4, 1));
    rule(r::CLEAR);
    run(4, Some(false), true);
    run(1, Some(true), true);
    k::println!(
        "PRECEDENCE PASS | permuted=4 rollback=ok local=ok harts={}",
        harts
    );
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
