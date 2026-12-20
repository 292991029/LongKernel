//! Keep one chosen leaf while traversing all 7! orderings with just 8 slots.
//! This is a normal controller ELF, using only the public LongKernel ABI.
#![no_std]
#![no_main]
use lk::{self as k, branch as b, err, event, policy as p, stop};
const TARGET: usize = 3142657;
extern "C" fn digit(_: usize, tid: usize) -> ! {
    let addr = k::SHARED as *mut usize;
    let value = unsafe { core::ptr::read_volatile(addr) } * 10 + tid;
    unsafe { core::ptr::write_volatile(addr, value) };
    k::emit(value, value).result().unwrap();
    k::exit(value)
}
#[derive(Default)]
struct Tree {
    nodes: usize,
    leaves: usize,
    peak: usize,
    chosen: usize,
    pages: usize,
}
fn query(id: usize, part: usize) -> k::Reply {
    k::branch_info(id, part, 0, 0).result().unwrap()
}
impl Tree {
    fn walk(&mut self, parent: usize, mut mask: usize, prefix: usize, depth: usize) {
        let candidates = mask;
        while mask != 0 {
            let digit = mask.trailing_zeros() as usize + 1;
            mask &= mask - 1;
            let id = k::branch_create(parent, 128, 1_000_000, 8, 1, 0)
                .result()
                .unwrap()
                .a;
            self.nodes += 1;
            self.peak = self.peak.max(query(0, b::STATS).a);
            let v = prefix * 10 + digit;
            let r = k::branch_run(id, p::ONCE, 0, digit, k::ANY, 96)
                .result()
                .unwrap();
            assert_eq!((r.a, r.c, r.d), (stop::EVENT, event::EMIT, v));
            let u = query(id, b::USAGE);
            assert_eq!((u.d, u.f), (1, depth + 1));
            self.pages += u.c;
            if depth == 6 {
                self.leaves += 1;
                if v == TARGET {
                    assert_eq!(self.chosen, 0);
                    self.chosen = id;
                    continue;
                }
            } else {
                self.walk(id, candidates & !(1 << (digit - 1)), v, depth + 1);
                let kept = query(id, b::USAGE);
                assert_eq!((kept.a, kept.b, kept.c, kept.d), (u.a, u.b, u.c, u.d));
            }
            k::branch_ctl(id, b::DROP, 0, 0, 0, 0).result().unwrap();
        }
    }
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for i in 1..=7 {
        k::spawn(digit, 0, i, 0, false).result().unwrap();
    }
    let start = k::digest(1);
    let mut tree = Tree::default();
    tree.walk(0, 127, 0, 0);
    assert_eq!((tree.nodes, tree.leaves, tree.peak), (13699, 5040, 8));
    let end = k::digest(1);
    assert_eq!((start.a, start.b), (end.a, end.b));
    assert_eq!(query(0, b::STATS).a, 1);
    let winner = tree.chosen;
    let old = query(winner, b::HEAD).a;
    assert_eq!(k::branch_info(0, b::OWNER, old, 0).code, err::STALE);
    assert_eq!(
        k::branch_run(winner, p::FIXED, 0, 0, k::ANY, 128)
            .result()
            .unwrap()
            .a,
        stop::FINISHED
    );
    k::branch_ctl(winner, b::ADOPT, 0, 0, 0, 0)
        .result()
        .unwrap();
    assert_eq!(k::take().code, err::NOENT);
    assert_eq!(k::commit().result().unwrap().a, 7);
    let mut prefix = 0;
    for (i, digit) in [3, 1, 4, 2, 6, 5, 7].into_iter().enumerate() {
        prefix = prefix * 10 + digit;
        let item = k::take().result().unwrap();
        assert_eq!(
            (item.a, item.b, item.c, item.f),
            (digit, prefix, prefix, i + 1)
        );
    }
    assert_eq!(k::take().code, err::NOENT);
    let peak = k::memory().b;
    assert_eq!(k::reset().a, base);
    k::println!("TREE PASS | nodes={} leaves={} peak_slots={} picked={} result={} outputs=7 allocations={} peak_pages={} base={}",tree.nodes,tree.leaves,tree.peak,winner,prefix,tree.pages,peak,base);
    k::exit(0)
}
#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
