//! Bare-metal concurrency model checker on LongKernel ABI 1.2:
//! 1) COW-cached 128-bit state digest + bounded sleep-set search
//! 2) Automatic AB-BA deadlock hunting hidden under fixed priority
//! 3) Hidden order-dependent crash hunting via 4-hart seeded RACE | FIRST | BUG
#![no_std]
#![no_main]
#[path = "common/search.rs"]
mod search;
use lk::{self as k, event as e, policy as p, stop};
use search::*;

const MAX_DEPTH: usize = 20;
const MAX_SNAPS: usize = 6; // root reuses snaps[0]; depths 1..=5 stay within MARKS=8

struct Checker {
    dedup: bool,
    dpor: bool,
    stop_on_bug: bool,
    max_depth: usize,
    snaps: [usize; MAX_SNAPS],
    path: [u8; MAX_DEPTH],
    steps: usize,
    leaves: usize,
    dedup_hits: usize,
    dpor_pruned: usize,
    pages_hashed: usize,
    cache_hits: usize,
    bug_kind: usize,
    bug_len: usize,
}

impl Checker {
    fn new(dedup: bool, dpor: bool, stop_on_bug: bool, max_depth: usize) -> Self {
        assert!((1..=MAX_DEPTH).contains(&max_depth));
        Self {
            dedup,
            dpor,
            stop_on_bug,
            max_depth,
            snaps: [0; MAX_SNAPS],
            path: [0; MAX_DEPTH],
            steps: 0,
            leaves: 0,
            dedup_hits: 0,
            dpor_pruned: 0,
            pages_hashed: 0,
            cache_hits: 0,
            bug_kind: 0,
            bug_len: 0,
        }
    }

    /// Look for short witnesses first. Each horizon gets a fresh table and
    /// the same initial snapshot, with the original depth cap as final pass.
    fn find(root: usize, limit: usize) -> Option<Self> {
        let mut horizon = limit.min(4);
        loop {
            k::restore(root, 0).result().unwrap();
            let mut checker = Self::new(true, true, true, horizon);
            if checker.run(root) {
                return Some(checker);
            }
            if horizon == limit {
                return None;
            }
            horizon = (horizon * 2).min(limit);
        }
    }

    fn run(&mut self, root: usize) -> bool {
        if self.dedup {
            seen_clear();
        }
        let initial = k::ready().result().unwrap();
        if initial.a == 0 {
            if initial.e != 0 {
                self.bug_kind = stop::BLOCKED;
                return self.stop_on_bug;
            }
            self.leaves += 1;
            return false;
        }
        self.snaps[0] = root;
        let sleep = [StepDesc::default(); MAX_TASKS + 1];
        self.dfs(0, sleep)
    }

    fn restore_to(&self, depth: usize) {
        if depth < MAX_SNAPS {
            k::restore(self.snaps[depth], 0).result().unwrap();
        } else {
            k::restore(self.snaps[MAX_SNAPS - 1], 0).result().unwrap();
            for d in (MAX_SNAPS - 1)..depth {
                k::pick(self.path[d] as usize, 0).result().unwrap();
            }
        }
    }

    fn dfs(&mut self, depth: usize, mut sleep: [StepDesc; MAX_TASKS + 1]) -> bool {
        let pushed = depth > 0 && depth < MAX_SNAPS;
        if pushed {
            self.snaps[depth] = k::save().result().unwrap().a;
        }
        let info = k::ready();
        let ready = info.a;
        let count = info.b.count_ones() as usize;
        let mut found = false;
        for tid in 1..=count {
            if ready & k::mask(tid) == 0 {
                continue;
            }
            if self.dpor && sleep[tid].active {
                self.dpor_pruned += 1;
                continue;
            }
            let held = k::links(tid).b;
            let r = k::pick(tid, 0).result().unwrap();
            self.steps += 1;
            self.path[depth] = tid as u8;
            let head = k::head().a;
            let pages = k::trace(head, 4).result().unwrap();
            let desc = StepDesc::new(tid, held, r, head, pages);
            let is_bug = r.a == stop::FAULT || (r.c == e::EXIT && r.d != 0);
            let after = k::ready().result().unwrap();
            let deadlock = after.e != 0;
            if is_bug || deadlock {
                if self.bug_kind == 0 {
                    self.bug_kind = if deadlock {
                        stop::BLOCKED
                    } else if r.c == e::EXIT {
                        e::EXIT
                    } else {
                        r.a
                    };
                    self.bug_len = depth + 1;
                }
                if self.stop_on_bug {
                    found = true;
                    break;
                }
            } else if after.a == 0 {
                self.leaves += 1;
            } else if depth + 1 < self.max_depth {
                let next_sleep = if self.dpor {
                    next_sleep(&sleep, desc)
                } else {
                    Sleep::default()
                };
                let mut descend = true;
                if self.dedup {
                    let (new, hashed, hits) = visit(&next_sleep, self.max_depth - depth - 1);
                    self.pages_hashed += hashed;
                    self.cache_hits += hits;
                    descend = new;
                    if !descend {
                        self.dedup_hits += 1;
                    }
                }
                if descend && self.dfs(depth + 1, next_sleep) {
                    found = true;
                    break;
                }
            }
            self.restore_to(depth);
            if self.dpor {
                sleep[tid] = desc;
            }
        }
        if pushed {
            k::discard(self.snaps[depth]).result().unwrap();
            self.snaps[depth] = 0;
        }
        found
    }
}

extern "C" fn pair_worker(lock: usize, _: usize) -> ! {
    k::lock(lock).result().unwrap();
    k::unlock(lock).result().unwrap();
    k::exit(0)
}

extern "C" fn single_lock(lock: usize, _: usize) -> ! {
    k::lock(lock).result().unwrap();
    k::exit(0)
}

extern "C" fn abba(first: usize, _: usize) -> ! {
    if first == 2 {
        k::lock(2).result().unwrap();
        k::yield_now();
        k::unlock(2).result().unwrap();
        k::exit(0);
    }
    let second = 1 - first;
    k::lock(first).result().unwrap();
    k::yield_now();
    k::lock(second).result().unwrap();
    k::unlock(second).result().unwrap();
    k::unlock(first).result().unwrap();
    k::exit(0);
}

extern "C" fn server(_: usize, _: usize) -> ! {
    let mut inited = false;
    for _ in 0..2 {
        let req = k::recv().result().unwrap();
        if req.c == 1 {
            inited = true;
        } else if !inited {
            unsafe {
                core::arch::asm!("sd zero, 0({})", in(reg) 0x401fa000usize, options(nostack, noreturn));
            }
        }
        k::reply(req.a, 42, req.c).result().unwrap();
    }
    k::exit(0)
}

extern "C" fn req_client(tag: usize, _: usize) -> ! {
    k::call(1, tag, tag).result().unwrap();
    k::exit(0)
}

extern "C" fn bg(_: usize, _: usize) -> ! {
    k::burn(4);
    k::exit(0)
}

extern "C" fn done(_: usize, _: usize) -> ! {
    k::exit(0)
}
extern "C" fn deep(_: usize, _: usize) -> ! {
    for _ in 1..MAX_DEPTH {
        k::yield_now().result().unwrap();
    }
    k::exit(9)
}

fn check_timed_search() {
    // Preserve all 128 key bits and revisit a state when the new prefix
    // leaves a larger search horizon.
    seen_clear();
    assert!(seen_insert(0, 0, 2));
    assert!(seen_insert(1, 0, 2));
    assert!(!seen_insert(0, 0, 1));
    assert!(seen_insert(0, 0, 4));
    assert!(!seen_insert(0, 0, 4));
    k::spawn(tick, 0, 1, 0, false).result().unwrap();
    let mark = k::save().result().unwrap().a;
    assert_eq!(k::pick(1, 0).c, e::YIELD);
    let first = k::digest(0).result().unwrap();
    let first_timed = k::digest(1).result().unwrap();
    let left = k::reg(1, 0).f;
    assert_eq!(k::pick(1, 0).c, e::YIELD);
    let second = k::digest(0).result().unwrap();
    let second_timed = k::digest(1).result().unwrap();
    assert!(k::reg(1, 0).f < left);
    assert_eq!((first.a, first.b), (second.a, second.b));
    assert_ne!(
        (first_timed.a, first_timed.b),
        (second_timed.a, second_timed.b)
    );
    let mut depths = [0; 3];
    for (i, (dedup, dpor)) in [(false, false), (true, false), (true, true)]
        .into_iter()
        .enumerate()
    {
        k::restore(mark, 0).result().unwrap();
        let mut search = Checker::new(dedup, dpor, true, 16);
        let found = search.run(mark);
        k::println!(
            "timer dedup={} sleep={} found={} steps={} hits={}",
            dedup,
            dpor,
            found,
            search.steps,
            search.dedup_hits
        );
        assert!(found);
        assert_eq!((search.bug_kind, k::task(1).c), (e::EXIT, 9));
        depths[i] = search.bug_len;
    }
    assert!(depths[0] > 2 && depths[1..] == [depths[0]; 2]);
    k::reset();
    // Exercise the deepest supported search on a 16 KiB controller stack.
    k::spawn(deep, 0, 1, 0, false).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let full = Checker::find(mark, MAX_DEPTH).expect("failed at the supported depth limit");
    assert_eq!((full.bug_kind, full.bug_len), (e::EXIT, MAX_DEPTH));
    k::println!("search stack depth={} exit={}", full.bug_len, k::task(1).c);
    k::reset();
}

fn check_parked(harts: usize) {
    k::spawn(done, 0, 1, 0, false).result().unwrap();
    k::spawn(done, 0, 1, 0, true).result().unwrap();
    let mark = k::save().result().unwrap().a;
    let mut search = Checker::new(true, true, true, 16);
    let found = search.run(mark);
    k::println!("parked found={} bug={}", found, search.bug_kind);
    assert!(!found && search.bug_kind == 0);
    k::restore(mark, 0).result().unwrap();
    if harts > 1 {
        let race = k::race(p::FIXED | p::FIRST | p::BUG, 0, 0, k::ANY, 16, 0)
            .result()
            .unwrap();
        assert_eq!((race.f, k::lane(1, 0).a), (0, stop::BLOCKED));
    }
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    let wait = k::ready().result().unwrap();
    assert_eq!((wait.a, wait.d, wait.e), (0, k::mask(2), 0));
    let paused = k::save().result().unwrap().a;
    let mut idle = Checker::new(true, true, true, 16);
    assert!(!idle.run(paused) && idle.bug_kind == 0);
    k::start(2).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    k::reset();

    // A request waiting for a parked server is also recoverable via START.
    k::spawn(server, 0, 1, 0, true).result().unwrap();
    k::spawn(req_client, 1, 10, 0, false).result().unwrap();
    k::spawn(req_client, 2, 5, 0, false).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    assert_eq!((k::ready().d, k::ready().e), (1, 0));
    k::start(1).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    k::reset();

    // Conversely, an unrelated parked task cannot resolve a real lock cycle.
    k::spawn(abba, 0, 1, 0, false).result().unwrap();
    k::spawn(abba, 1, 1, 0, false).result().unwrap();
    k::spawn(done, 0, 1, 0, true).result().unwrap();
    for tid in [1, 2, 1, 2, 1, 2] {
        k::pick(tid, 0).result().unwrap();
    }
    let cycle = k::ready().result().unwrap();
    assert_eq!((cycle.a, cycle.d, cycle.e), (0, k::mask(3), 1));
    if harts > 1 {
        let race = k::race(p::FIXED | p::FIRST | p::BUG, 0, 0, k::ANY, 16, 0)
            .result()
            .unwrap();
        assert_eq!((race.f, k::lane(1, 0).a), (1, stop::BLOCKED));
    }
    k::println!("parked resume=ok rpc=ok unrelated_parked_cycle=detected");
    k::reset();
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let harts = k::info(1).result().unwrap().e;
    check_parked(harts);
    check_timed_search();
    assert_eq!(k::memory().a, base);

    // Scenario 1: compare exhaustive, schedule-aware and sleep-set searches.
    k::spawn(pair_worker, 0, 10, 0, false).result().unwrap();
    k::spawn(pair_worker, 0, 9, 0, false).result().unwrap();
    k::spawn(single_lock, 1, 8, 0, false).result().unwrap();
    let root = k::save().result().unwrap().a;
    let d0 = k::digest(0).result().unwrap();
    k::pick(1, 0).result().unwrap();
    k::pick(3, 0).result().unwrap();
    let d13 = k::digest(0).result().unwrap();
    k::restore(root, 0).result().unwrap();
    let dr = k::digest(0).result().unwrap();
    assert_eq!((dr.a, dr.b), (d0.a, d0.b));
    assert_eq!((dr.c, dr.d), (0, dr.e));
    k::pick(3, 0).result().unwrap();
    k::pick(1, 0).result().unwrap();
    let d31 = k::digest(0).result().unwrap();
    assert_eq!((d13.a, d13.b), (d31.a, d31.b));
    k::restore(root, 0).result().unwrap();

    let mut naive = Checker::new(false, false, false, 16);
    naive.run(root);
    k::restore(root, 0).result().unwrap();
    let mut dedup = Checker::new(true, false, false, 16);
    dedup.run(root);
    k::restore(root, 0).result().unwrap();
    let mut dpor = Checker::new(true, true, false, 16);
    dpor.run(root);
    assert_eq!((naive.bug_kind, dedup.bug_kind, dpor.bug_kind), (0, 0, 0));
    assert!(dpor.steps < dedup.steps && dedup.steps < naive.steps);
    assert!(dedup.dedup_hits > 0 && dpor.dpor_pruned > 0 && dpor.cache_hits > 0);
    k::println!(
        "prune naive={} dedup={} (hits={}) dpor={} (pruned={}, cache_hits={}, hashed={})",
        naive.steps,
        dedup.steps,
        dedup.dedup_hits,
        dpor.steps,
        dpor.dpor_pruned,
        dpor.cache_hits,
        dpor.pages_hashed
    );
    assert_eq!(k::reset().a, base);

    // Scenario 2: Automatic AB-BA deadlock hunting hidden under fixed priority.
    k::spawn(abba, 0, 10, 0, false).result().unwrap();
    k::spawn(abba, 1, 5, 0, false).result().unwrap();
    k::spawn(abba, 2, 1, 0, false).result().unwrap();
    let dl_root = k::save().result().unwrap().a;
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    k::restore(dl_root, 0).result().unwrap();
    let mut dl = Checker::new(true, true, true, 16);
    assert!(dl.run(dl_root));
    assert_eq!(dl.bug_kind, stop::BLOCKED);
    assert_eq!((k::links(1).d, k::links(2).d), (2, 1));
    k::println!(
        "deadlock found in {} steps (depth={}, pruned={}) cycle=1<->2",
        dl.steps,
        dl.bug_len,
        dl.dpor_pruned
    );
    assert_eq!(k::reset().a, base);

    // Scenario 3: Hidden order-dependent crash + 4-hart seeded RACE | FIRST | BUG.
    k::spawn(server, 0, 8, 0, false).result().unwrap();
    k::spawn(req_client, 1, 5, 0, false).result().unwrap();
    k::spawn(req_client, 2, 3, 0, false).result().unwrap();
    k::spawn(bg, 0, 1, 0, false).result().unwrap();
    assert_eq!(k::pick(1, 0).c, e::RECV);
    let bug_root = k::save().result().unwrap().a;
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    k::restore(bug_root, 0).result().unwrap();

    let mut cancelled = 0usize;
    let fault_pc;
    if harts >= 4 {
        let cfg = p::FIXED
            | (p::FIXED << 8)
            | (p::FIXED << 16)
            | k::race_seed(1, 2)
            | k::race_seed(2, 3)
            | k::race_seed(3, 4)
            | p::FIRST
            | p::BUG;
        let trial = k::race(cfg, 0, 0, k::ANY, 64, 0).result().unwrap();
        assert_eq!(trial.a, 3);
        assert_eq!(trial.f, 2);
        let win = k::lane(2, 0).result().unwrap();
        assert_eq!((win.a, win.d), (stop::FAULT, 15));
        for h in 1..=3 {
            if h != 2 && k::lane(h, 0).a == stop::CANCELLED {
                cancelled += 1;
            }
        }
        assert!(cancelled >= 1);
        k::adopt(2).result().unwrap();
        let fault_seq = k::trace(k::head().a, 0).b;
        let tr2 = k::trace(fault_seq, 2);
        assert_eq!((tr2.c, tr2.d), (15, 0x401fa000));
        fault_pc = tr2.b;
    } else {
        let hunt = Checker::find(bug_root, 16).expect("no fault in the bounded search");
        assert_eq!(hunt.bug_kind, stop::FAULT);
        let tr2 = k::trace(k::head().a, 2);
        assert_eq!((tr2.c, tr2.d), (15, 0x401fa000));
        fault_pc = tr2.b;
    }
    assert_eq!(k::reset().a, base);
    k::println!(
        "HUNT PASS | naive={} dedup={} dpor={} dl_steps={} fault_pc={:#x} harts={} cancelled={}",
        naive.steps,
        dedup.steps,
        dpor.steps,
        dl.steps,
        fault_pc,
        harts,
        cancelled
    );
    k::exit(0)
}

#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
