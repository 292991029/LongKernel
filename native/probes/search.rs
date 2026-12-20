//! Bounded schedule search entirely outside the kernel. At every decision
//! while A waits, use FIXED or promote C for this single dispatch only.
#![no_std]
#![no_main]
use lk::{self as k, event as e, policy as p, stop};

const DEADLINE: usize = 100_000; // 10 ms at 10 MHz
extern "C" fn task(work: usize, id: usize) -> ! {
    if id != 2 {
        k::lock(0).result().unwrap();
    }
    k::burn(work);
    if id != 2 {
        k::unlock(0).result().unwrap();
    }
    k::exit(id)
}
#[derive(Default)]
struct Search {
    leaves: usize,
    choices: usize,
    pruned: usize,
}

impl Search {
    fn try_at_most(&mut self, remaining: usize) -> bool {
        loop {
            if k::head().b >= DEADLINE {
                self.pruned += 1;
                return false;
            }
            let plan = k::plan(p::FIXED).result().unwrap();
            if remaining == 0 || plan.a != 2 {
                // A is ready, B is finished, or our intervention budget is spent.
                let end = k::run(p::FIXED, e::EXIT, 1, k::ANY, 64, 0)
                    .result()
                    .unwrap();
                assert_eq!(end.a, stop::EVENT);
                self.leaves += 1;
                return k::head().b < DEADLINE;
            }
            assert_eq!(plan.d, 6);
            assert_eq!(k::plan(p::PI).a, 3);
            let m = k::save().result().unwrap();
            self.choices += 1;
            k::pick(3, 0).result().unwrap();
            if self.try_at_most(remaining - 1) {
                k::discard(m.a).result().unwrap();
                return true;
            }
            k::restore(m.a, 0).result().unwrap();
            k::discard(m.a).result().unwrap();
            let decision = k::step(p::FIXED).result().unwrap();
            assert_eq!(decision.b, plan.a);
        }
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    for (i, (work, pri)) in [(2, 4), (10, 3), (2, 1)].iter().copied().enumerate() {
        k::spawn(task, work, pri, 0, i != 2).result().unwrap();
    }
    assert_eq!(k::step(p::FIXED).c, e::LOCK);
    k::start(1).result().unwrap();
    k::start(2).result().unwrap();
    assert_eq!(k::step(p::FIXED).c, e::WAIT);
    let m = k::save().result().unwrap();
    let request = k::links(3);
    assert_eq!((request.b, request.c), (1, 1));
    let pi = k::plan(p::PI);
    assert_eq!((pi.a, pi.b, pi.c, pi.d), (3, 1, 5, 6));
    assert_eq!(k::plan(p::FIXED).a, 2);
    assert_eq!(k::head().b, m.d);
    let mut baseline = 0;
    let mut winner = 0;
    for cap in 0..=3 {
        let mut tree = Search::default();
        let found = tree.try_at_most(cap);
        k::println!(
            "overrides<={} terminal={} pruned={} forks={} met={}",
            cap,
            tree.leaves,
            tree.pruned,
            tree.choices,
            found as usize
        );
        if cap == 0 {
            baseline = k::head().b
        }
        if found {
            winner = cap;
            break;
        }
        k::restore(m.a, 0).result().unwrap();
    }
    assert_eq!(winner, 3);
    let end = k::head();
    assert!(end.b < DEADLINE && baseline >= DEADLINE);
    let mut seq = end.a;
    let mut changes = 0;
    let mut kinds = [0; 3];
    while seq != m.b {
        let row = k::trace(seq, 0).result().unwrap();
        if row.d == p::ONCE {
            assert_eq!(row.c, 3);
            kinds[changes] = row.f;
            changes += 1;
        } else {
            assert_eq!(row.d, p::FIXED)
        }
        seq = row.b;
    }
    assert_eq!((changes, kinds), (3, [e::UNLOCK, e::TIMER, e::TIMER])); // reverse walk
    assert_eq!(k::reset().a, base);
    k::println!("SEARCH PASS | min_overrides={} events=TIMER,TIMER,UNLOCK fixed={} chosen={} deadline={} ticks",winner,baseline,end.b,DEADLINE);
    k::exit(0)
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", info);
    k::exit(1)
}
