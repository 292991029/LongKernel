//! Re-run an archived dispatch prefix through the public automatic recovery
//! call. With the LKADAPT1 trailer also restore and export schedule hints.
//! The host reconstructs evidence only. It never selects a branch.
#![no_std]
#![no_main]
use lk::{self as k, event, guard as g, hint as h, op, state, stop};
#[path = "common/hints.rs"]
mod hints;
#[path = "common/wire.rs"]
mod wire;

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, _: usize, modules: usize) -> ! {
    assert_ne!(k::info(1).c & k::feature::GUARD, 0);
    let (mut input, count, trials) = wire::setup(modules);
    assert_eq!(trials, 1);
    let [n] = input.words();
    assert!((1..=g::PREFIX).contains(&n));
    let mut prefix = [0; g::PREFIX];
    for tid in &mut prefix[..n] {
        let [op, arg] = input.words();
        assert!(matches!(op, op::ADVANCE | op::PICK));
        *tid = arg;
    }
    let adaptive = input.0 < k::input(0).a;
    if adaptive {
        hints::import(input.0);
    } else {
        assert_eq!(input.0, k::input(0).a);
    }
    let plan = k::guard_plan(k::policy::FIXED, &prefix[..n]);
    let root = k::head().a;
    let d = k::digest(0).result().unwrap();
    let before = k::digest(1).result().unwrap();
    let chosen = if adaptive {
        k::adapt(plan, 1, h::MAX_STEPS, 0, 0, 0)
    } else {
        k::guard(&[plan], g::MAX_STEPS, 0, 0, 0)
    }
    .result()
    .unwrap();
    let head = k::head().a;
    k::println!("LKDECISION digest={:016x}{:016x} status={} winner={} attempts={} trigger={} steps={} ticks={} head={}",
        d.a,d.b,chosen.a,chosen.b,chosen.c,chosen.d,chosen.e,chosen.f,head);
    let mut winner = 0;
    for i in 1..=chosen.c {
        let result = k::attempt(i, 0).result().unwrap();
        let meta = k::attempt(i, 1).result().unwrap();
        if winner == 0 && result.a == stop::FINISHED {
            winner = i;
        }
        k::println!(
            "LKTRY index={} stop={} plan={:#x} hart={} steps={} ticks={} ready={} unfinished={}",
            i,
            result.a,
            meta.a,
            meta.d,
            result.e,
            result.f,
            meta.e,
            meta.f
        );
        let mut parent = root;
        for j in 0..result.e {
            let seq = meta.b + j;
            let row = k::trace(seq, 0).result().unwrap();
            assert_eq!(row.b, parent);
            parent = seq;
            let b = k::trace(seq, 1).result().unwrap();
            let c = k::trace(seq, 2).result().unwrap();
            let clash = k::trace(seq, 5).result().unwrap();
            let image = k::links(row.c).result().unwrap().a;
            k::println!("LKPATH seq={} task={} image={} event={} object={} peer={} ip={:#x} fault={:#x} conflict={:#x} addr={:#x} page={} write={} peers={}",
                seq,row.c,image,row.f,b.a,b.b,c.b,c.d,clash.a,clash.b,clash.c,clash.d,clash.e);
        }
        if result.e > 0 {
            assert_eq!(meta.c, parent);
        }
    }
    assert_eq!(chosen.b, winner);
    match chosen.a {
        g::EXHAUSTED => {
            assert_eq!((winner, head), (0, root));
            let d = k::digest(1).result().unwrap();
            assert_eq!((d.a, d.b), (before.a, before.b));
        }
        g::RECOVERED => {
            let last = k::trace(head, 0).result().unwrap();
            assert_eq!((last.f, last.b), (event::RECOVER, k::attempt(winner, 1).c));
            assert_eq!(k::trace(head, 1).a, winner);
        }
        g::CLEAN => assert_eq!(winner, 1),
        _ => panic!("unexpected GUARD result"),
    }
    for id in 1..=count {
        let t = k::task(id).result().unwrap();
        if winner != 0 {
            assert!(matches!(t.a, state::DONE | state::PARKED));
        }
        k::println!(
            "LKFINAL task={} state={} value={} outbox={}",
            id,
            t.a,
            t.c,
            k::links(id).e
        );
    }
    if adaptive {
        let last = k::hint(h::LAST, 0, 0, 0).result().unwrap();
        let stats = k::hint(h::STATS, 0, 0, 0).result().unwrap();
        assert_eq!((last.c, stats.c), (plan, 1));
        let final_state = k::digest(0).result().unwrap();
        k::println!("LKHINT hi={:#x} lo={:#x} original={:#x} predicted={:#x} learned={:#x} original_stop={} hits={} rejected={} count={} digest={:016x}{:016x}",
           last.a,last.b,last.c,last.d,last.e,last.f,stats.d,stats.e,stats.a,final_state.a,final_state.b);
        hints::export();
    }
    // Discard this experiment without committing disk writes or messages.
    assert_eq!(k::take().code, k::err::NOENT);
    k::println!("GUARD DRIVER PASS");
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
