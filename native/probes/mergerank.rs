//! A change to lock 1 can affect who is granted lock 0 through donation.
#![no_std]
#![no_main]
#[path = "common/merge.rs"]
mod support;
use support::*;

use lk::event;
extern "C" fn job(_: usize, id: usize) -> ! {
    match id {
        1 => {
            k::lock(0).result().unwrap();
            k::unlock(0).result().unwrap();
        }
        2 => {
            k::lock(1).result().unwrap();
            k::lock(0).result().unwrap();
        }
        3 => {
            k::lock(0).result().unwrap();
        }
        4 => {
            k::lock(1).result().unwrap();
        }
        _ => {}
    }
    k::exit(id)
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    for priority in [1, 10, 20, 99, 5] {
        k::spawn(job, 0, priority, 0, false).result().unwrap();
    }
    for (tid, e) in [
        (1, event::LOCK),
        (2, event::LOCK),
        (2, event::WAIT),
        (3, event::WAIT),
    ] {
        assert_eq!(k::advance(tid, 128).c, e);
    }
    let mark = k::save().result().unwrap().a;
    let donation = fork(0);
    let release = fork(0);
    assert_eq!(step(donation, 4).c, event::WAIT);
    assert_eq!(step(release, 1).c, event::UNLOCK);
    assert_eq!(k::branch_info(release, b::LINKS, 3, 0).b, 1);
    // Execute that same order on the main line as a control.
    assert_eq!(k::advance(4, 128).c, event::WAIT);
    assert_eq!(k::advance(1, 128).c, event::UNLOCK);
    assert_eq!(k::links(2).b, 3);
    assert_eq!(k::links(3).b, 0);
    k::restore(mark, 0).result().unwrap();
    let before = main_image();
    let r = join(donation, release, m::APPLY);
    k::println!(
        "donation | direct=2 isolated=3 result={} reasons={}",
        r.a,
        r.e
    );
    assert_eq!((r.a, r.e), (m::CONFLICT, m::RANK));
    assert_eq!(report(m::PAIR, 0, 1).d, 2);
    assert_eq!(before, main_image());
    let clean = fork(0);
    assert_eq!(step(clean, 5).c, event::EXIT);
    assert_eq!(join(release, clean, m::APPLY).a, m::APPLIED);
    assert_eq!(k::links(3).b, 1);
    assert_eq!(k::finish(p::PI).a, stop::FINISHED);
    k::println!("MERGE RANK PASS | direct=2 isolated=3 independent=ok");
    k::exit(0)
}
