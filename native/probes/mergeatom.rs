//! Carry release clocks separately for adjacent flags and retain access epochs.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use lk::event;
#[path = "common/atom.rs"]
mod atom;
use atom::*;
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for i in 0..2 {
        k::spawn(publish, i, 1, 0, true).result().unwrap();
    }
    for i in [1, 0] {
        k::spawn(read, i, 1, 0, true).result().unwrap();
    }
    let a = isolated(0, 1);
    let b = isolated(0, 2);
    assert_eq!(join(a, b, m::APPLY).a, m::APPLIED);
    let effects = report(m::EFFECTS, 0, 0);
    assert_eq!((effects.a, effects.b), (4, 5));
    let mark = k::save().result().unwrap().a;
    k::start(3).result().unwrap();
    let sync = k::run(p::FIXED, event::RACE, 0, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!(sync.a, stop::BLOCKED);
    assert_eq!(k::task(3).c, 42);
    k::restore(mark, 0).result().unwrap();
    k::start(4).result().unwrap();
    let plain = k::run(p::FIXED, event::RACE, 0, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!((plain.a, plain.b), (stop::RACE, 4));
    // A read-only observer cannot erase either writer's history.
    let hits = k::trace(k::head().a, 4);
    assert_ne!(hits.e & 3, 0);
    assert_eq!(k::reset().a, base);
    k::spawn(wide, 0, 1, 0, true).result().unwrap();
    for offset in [4100, 4101] {
        k::spawn(byte, offset, 1, 0, true).result().unwrap();
    }
    k::spawn(verify, 0, 1, 0, true).result().unwrap();
    let w = isolated(0, 1);
    let hit = isolated(0, 2);
    let near = isolated(0, 3);
    assert_eq!(join(w, hit, m::APPLY).e, m::WRITE_WRITE);
    assert_eq!(report(m::EVIDENCE, 0, 1).a, k::SHARED + 4100);
    assert_eq!(join(w, near, m::APPLY).a, m::APPLIED);
    assert_eq!(report(m::EFFECTS, 0, 0).b, 8);
    k::start(4).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!(k::task(4).c, 42);
    assert_eq!(k::reset().a, base);
    k::println!("MERGE ATOMIC PASS | release=both race=retained wide=8 overlap=4100 next=4101");
    k::exit(0)
}
