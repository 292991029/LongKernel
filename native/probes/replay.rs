//! Search-free U-mode controller. LKRUN1 is a client convention, not a
//! kernel protocol. Every image, argument and operation comes from INPUT.
#![no_std]
#![no_main]
use lk::{self as k, err, event, op, state, Reply};

#[path = "common/wire.rs"]
mod wire;

fn waits(count: usize) -> (usize, usize, usize) {
    let mut links = 0;
    let mut objects = 0;
    for id in 1..=count {
        let t = k::task(id).result().unwrap();
        if t.b != 0 {
            links |= t.b << (4 * (id - 1));
            let resource = if t.a == state::BLOCKED {
                1 + t.f
            } else {
                128 + t.a
            };
            objects |= resource << (8 * (id - 1));
        }
    }
    let mut cycles = 0;
    for src in 1..=count {
        let mut next = src;
        for _ in 0..count {
            next = (links >> (4 * (next - 1))) & 15;
            if next == 0 {
                break;
            }
            if next == src {
                cycles |= k::mask(src);
                break;
            }
        }
    }
    (links, objects, cycles)
}

fn step(i: usize, kind: usize, arg: usize, count: usize) -> bool {
    let ready = k::ready().a;
    let r = match kind {
        op::PICK => k::pick(arg, 0),
        op::ADVANCE => k::advance(arg, 64),
        op::START => k::start(arg),
        op::DISK => k::disk_crash(arg),
        op::COMMIT if arg == 0 => k::commit(),
        op::TAKE if arg == 0 => k::take(),
        _ => panic!("unknown replay action"),
    };
    let mut hit = Reply::OK;
    let mut pc = 0;
    let mut object = 0;
    let mut ev = 0;
    let mut fault = 0;
    let mut peer = 0;
    let mut wake = 0;
    let mut code = r.code;
    let mut task = 0;
    let mut image = 0;
    let mut result = [0usize; 6];
    let mut tail_ip = 0;
    let mut cuts = 0;
    if matches!(kind, op::PICK | op::ADVANCE) && r.code == 0 {
        let seq = k::head().a;
        let a = k::trace(seq, 0).result().unwrap();
        let b = k::trace(seq, 1).result().unwrap();
        let c = k::trace(seq, 2).result().unwrap();
        hit = k::first_conflict(seq, r.e).result().unwrap();
        assert_eq!(a.c, arg);
        if kind == op::ADVANCE {
            cuts = r.e - 1;
        }
        task = a.c;
        image = k::links(task).result().unwrap().a;
        ev = a.f;
        object = b.a;
        peer = b.b;
        wake = b.c;
        code = b.d as isize;
        tail_ip = c.b;
        pc = if hit.a != 0 { hit.a } else { tail_ip };
        if ev == event::FAULT {
            fault = c.d;
        }
    } else {
        result = [r.a, r.b, r.c, r.d, r.e, r.f];
        // Trace sequence numbers are global, including earlier discarded
        // trials. Check them locally and compare only portable results.
        if r.code == 0 && kind == op::DISK {
            ev = event::CRASH;
            assert_eq!(k::trace(r.d, 0).result().unwrap().f, ev);
            assert_eq!(r.d, k::head().a);
            result[3] = 0;
        }
        if r.code == 0 && kind == op::COMMIT {
            assert_eq!(r.c, k::head().a);
            result[2] = 0;
        }
    }
    // Record actual queue order and overlay membership through the public
    // interface. The host can then verify the origin of each sector read.
    let disk = k::disk_info().result().unwrap();
    let mut queue = 0;
    for index in 0..disk.d {
        queue |= k::disk_pending(index).result().unwrap().a << (4 * index);
    }
    let (links, resources, cycles) = waits(count);
    let d = k::digest(0).result().unwrap();
    k::println!(
        "LKSTEP step={} op={} arg={} task={} image={} event={} object={} ip={:#x} conflict={} addr={:#x} page={} write={} peers={} peer={} wake={} ready={} after={} waits={} resources={} cycles={} fault={:#x} status={} code={} a={} b={} c={} d={} e={} f={} tail_ip={:#x} overlay={} pending={} queue={} cuts={} digest={:016x}{:016x}",
        i,kind,arg,task,image,ev,object,pc,(hit.a!=0) as usize,hit.b,hit.c,hit.d,hit.e,peer,wake,
        ready,k::ready().a,links,resources,cycles,fault,r.code,code,result[0],result[1],result[2],result[3],result[4],result[5],tail_ip,disk.c,disk.d,queue,cuts,d.a,d.b
    );
    // A disabled action is a distinct result, never a silent skip. COMMIT
    // failures and empty TAKE are observable experiment outcomes.
    (r.code == 0 && !(kind == op::ADVANCE && r.a == k::stop::STEPS))
        || matches!(kind, op::COMMIT | op::TAKE)
}

fn graph(mark: usize, count: usize, seq: usize, heads: &[usize]) {
    let first = k::cause(mark, 1, 0);
    if first.code == err::STALE {
        k::println!("LKGRAPH valid=0");
        return;
    }
    first.result().unwrap();
    k::println!("LKGRAPH valid=1");
    for from in 1..=count {
        let row = k::cause(mark, from, 0).result().unwrap().a;
        let affected = k::affected(mark, k::mask(from)).result().unwrap().a;
        k::println!("LKROW task={} direct={} affected={}", from, row, affected);
        for to in 1..=count {
            if row & k::mask(to) == 0 {
                continue;
            }
            let e = k::cause(mark, from, to).result().unwrap();
            k::println!("LKEDGE src={} dst={} reasons={} locks={} word={:#x} src_lba={} dst_lba={} observed={}",
                from,to,e.a,e.b,e.c,e.d,e.e,if e.f<=seq {0} else {heads.partition_point(|&s| s<e.f)+1});
        }
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, _: usize, modules: usize) -> ! {
    let (mut input, count, trials) = wire::setup(modules);
    let root = k::save().result().unwrap().a;
    for trial in 0..trials {
        if trial > 0 {
            k::restore(root, 0).result().unwrap();
        }
        let seq = k::head().d;
        let d = k::digest(0).result().unwrap();
        let [steps] = input.words();
        assert!(steps <= 256);
        k::println!(
            "LKBEGIN trial={} digest={:016x}{:016x} ready={}",
            trial,
            d.a,
            d.b,
            k::ready().a
        );
        let mut active = true;
        let mut heads = [0usize; 256];
        for i in 1..=steps {
            let [kind, arg] = input.words();
            if active {
                active = step(i, kind, arg, count);
            }
            heads[i - 1] = k::head().a;
        }
        graph(root, count, seq, &heads[..steps]);
        for tid in 1..=count {
            let t = k::task(tid).result().unwrap();
            let value = if t.a == state::DONE || t.a == state::FAULT {
                t.c
            } else {
                0
            };
            k::println!(
                "LKSTATE task={} state={} wait={} value={}",
                tid,
                t.a,
                t.b,
                value
            );
        }
        k::println!("LKEND complete={}", active as usize);
    }
    assert_eq!(input.0, k::input(0).a);
    k::println!("REPLAY DRIVER PASS | trials={}", trials);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
