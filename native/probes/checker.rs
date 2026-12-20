//! Black-box multi-image concurrency checker with MMU shared-page race
//! detection, 4-hart parallel frontier search, and counterexample shrinking.
//! Load an independent target binary with `--module racer-c`.
#![no_std]
#![no_main]
#[path = "common/search.rs"]
mod search;
use lk::{self as k, event as e, policy as p, state, stop};
use search::*;

const MAX_DEPTH: usize = 24;
const MAX_SNAPS: usize = 6;

fn has_cycle(count: usize) -> bool {
    for start in 1..=count {
        let mut cur = start;
        let mut seen = 0usize;
        while cur != 0 {
            if seen & k::mask(cur) != 0 {
                return true;
            }
            seen |= k::mask(cur);
            cur = k::task(cur).b;
        }
    }
    false
}

fn replay_check(root: usize, path: &[u8], want_race: bool, want_cycle: bool, count: usize) -> bool {
    k::restore(root, 0).result().unwrap();
    for &tid in path {
        let t = tid as usize;
        if k::task(t).a != state::READY {
            return false;
        }
        let r = k::pick(t, 0).result().unwrap();
        let tr4 = k::trace(k::head().a, 4);
        if want_race && tr4.f != 0 {
            return true;
        }
        if want_cycle && has_cycle(count) {
            return true;
        }
        if r.a == stop::FAULT {
            return false;
        }
    }
    false
}

fn shrink_path(
    root: usize,
    raw: &[u8],
    count: usize,
    want_race: bool,
    want_cycle: bool,
    out: &mut [u8; MAX_DEPTH],
) -> usize {
    let mut len = raw.len().min(MAX_DEPTH);
    out[..len].copy_from_slice(&raw[..len]);
    let mut tmp = [0u8; MAX_DEPTH];
    // First try dropping all steps of each task.
    for tid in 1..=count {
        let mut n = 0;
        for &x in &out[..len] {
            if x as usize != tid {
                tmp[n] = x;
                n += 1;
            }
        }
        if n < len && replay_check(root, &tmp[..n], want_race, want_cycle, count) {
            out[..n].copy_from_slice(&tmp[..n]);
            len = n;
        }
    }
    // Then try dropping individual steps from the tail backward.
    let mut i = len;
    while i > 0 {
        i -= 1;
        let mut n = 0;
        for (j, &x) in out[..len].iter().enumerate() {
            if j != i {
                tmp[n] = x;
                n += 1;
            }
        }
        if replay_check(root, &tmp[..n], want_race, want_cycle, count) {
            out[..n].copy_from_slice(&tmp[..n]);
            len = n;
        }
    }
    len
}

struct Checker {
    snaps: [usize; MAX_SNAPS],
    path: [u8; MAX_DEPTH],
    len: usize,
    bug: usize,
    race_pc: usize,
    steps: usize,
    pruned: usize,
    want_race: bool,
}

impl Checker {
    fn new(want_race: bool) -> Self {
        Self {
            snaps: [0; MAX_SNAPS],
            path: [0; MAX_DEPTH],
            len: 0,
            bug: 0,
            race_pc: 0,
            steps: 0,
            pruned: 0,
            want_race,
        }
    }

    fn run(&mut self, root: usize) -> bool {
        seen_clear();
        self.snaps[0] = root;
        self.dfs(0, [StepDesc::default(); MAX_TASKS + 1])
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
            if sleep[tid].active {
                self.pruned += 1;
                continue;
            }
            let held = k::links(tid).b;
            let r = k::pick(tid, 0).result().unwrap();
            self.steps += 1;
            self.path[depth] = tid as u8;
            let head = k::head().a;
            let tr4 = k::trace(head, 4).result().unwrap();
            let desc = StepDesc::new(tid, held, r, head, tr4);
            if self.want_race && tr4.f != 0 {
                self.bug = stop::RACE;
                self.len = depth + 1;
                self.race_pc = k::trace(head, 5).result().unwrap().a;
                found = true;
                break;
            }
            if !self.want_race && has_cycle(count) {
                self.bug = stop::BLOCKED;
                self.len = depth + 1;
                found = true;
                break;
            }
            if r.a == stop::FAULT {
                self.bug = stop::FAULT;
                self.len = depth + 1;
                found = true;
                break;
            }
            if depth + 1 < MAX_DEPTH && k::ready().a != 0 {
                let next = next_sleep(&sleep, desc);
                if visit(&next, MAX_DEPTH - depth - 1).0 && self.dfs(depth + 1, next) {
                    found = true;
                    break;
                }
            }
            self.restore_to(depth);
            sleep[tid] = desc;
        }
        if pushed {
            k::discard(self.snaps[depth]).result().unwrap();
            self.snaps[depth] = 0;
        }
        found
    }
}

fn collect_actors(start_parent: usize, out: &mut [u8; MAX_DEPTH]) -> usize {
    let mut tmp = [0u8; MAX_DEPTH];
    let mut n = 0;
    let mut seq = k::head().a;
    while seq != start_parent && seq != 0 && n < MAX_DEPTH {
        let r = k::trace(seq, 0);
        if r.f == e::ADOPT {
            seq = r.b;
            continue;
        }
        if r.c != 0 {
            tmp[n] = r.c as u8;
            n += 1;
        }
        seq = r.b;
    }
    for i in 0..n {
        out[i] = tmp[n - 1 - i];
    }
    n
}

extern "C" fn seed(_: usize, _: usize) -> ! {
    unsafe { core::ptr::write_volatile(k::SHARED as *mut usize, 9) };
    k::exit(0)
}

extern "C" fn deep_reader(_: usize, _: usize) -> ! {
    for _ in 1..MAX_DEPTH {
        k::yield_now();
    }
    unsafe {
        // The unrelated store on the other page must not supply the race PC.
        core::ptr::write_volatile((k::SHARED + 4096) as *mut usize, 42);
        k::exit(core::ptr::read_volatile(k::SHARED as *const usize))
    }
}

fn check_search(harts: usize) {
    // A restricted visit must not populate the table for a later full search.
    let mut restricted = Sleep::default();
    restricted[1].active = true;
    seen_clear();
    assert!(visit(&restricted, 4).0);
    assert!(visit(&Sleep::default(), 4).0);
    assert!(!visit(&Sleep::default(), 2).0);
    assert!(visit(&Sleep::default(), 5).0);

    for (entry, param) in [(tick as k::Entry, k::SHARED), (deep_reader, 0)] {
        k::spawn(entry, param, 1, 0, false).result().unwrap();
        k::spawn(seed, 0, 1, 0, false).result().unwrap();
        k::pick(2, 0).result().unwrap();
        let root = k::save().result().unwrap().a;
        // Use the same single-dispatch boundary as DFS. Continuous RUN
        // can see a different timer boundary on a multi-hart machine.
        let mut direct = 0;
        for i in 1..=MAX_DEPTH {
            k::pick(1, 0).result().unwrap();
            if k::trace(k::head().a, 4).f != 0 {
                direct = i;
                break;
            }
        }
        assert_ne!(direct, 0);
        let expected = k::trace(k::head().a, 5).result().unwrap();
        assert_eq!(
            (expected.b, expected.c, expected.d, expected.e),
            (k::SHARED, 0, 0, 2)
        );
        k::restore(root, 0).result().unwrap();
        let mut search = Checker::new(true);
        assert!(search.run(root));
        assert_eq!(search.bug, stop::RACE);
        assert_eq!(k::trace(k::head().a, 5).result().unwrap(), expected);
        // Other harts can advance the platform clock between dispatches.
        // Check the entire conflict on every hart count, and the precise
        // witness length when testing the deterministic single-hart clock.
        if harts == 1 || param == 0 {
            assert_eq!(search.len, direct);
        }
        let page = k::trace(k::head().a, 4);
        assert_eq!((page.f, search.race_pc), (1, page.c));
        if param == 0 {
            assert_eq!(search.len, MAX_DEPTH);
            assert_eq!(page.b, 2);
            assert_ne!(page.d, search.race_pc);
        } else {
            assert!(search.len > 2);
        }
        k::println!(
            "checker direct={} search={} conflict_pc={:#x}",
            direct,
            search.len,
            search.race_pc
        );
        k::reset().result().unwrap();
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_major: usize, _minor: usize, harts: usize, modules: usize) -> ! {
    assert!(modules >= 1, "pass --module racer-c");
    assert!(k::info(1).c & k::feature::SHARED != 0);
    let base = k::memory().a;
    check_search(harts);
    assert_eq!(k::memory().a, base);

    // Test A: Safe locked shared memory + shared-page causal partial rollback.
    k::spawn_image(1, 0, 6, 0, false).result().unwrap();
    k::spawn_image(1, 0, 5, 0, false).result().unwrap();
    k::spawn_image(1, 2, 1, 0, false).result().unwrap();
    let root_a = k::save().result().unwrap();
    let end_a = k::run(p::FIXED, e::RACE, 0, k::ANY, 128, 0)
        .result()
        .unwrap();
    assert_eq!(end_a.a, stop::FINISHED);
    assert_eq!(k::task(1).c + k::task(2).c, 3);
    assert_eq!(k::task(3).c, 1);
    let t3_done = k::task(3);
    for tid in [2, 1] {
        assert_eq!(k::affected(root_a.a, k::mask(tid)).a, 3);
        let rolled = k::restore(root_a.a, k::mask(tid)).result().unwrap();
        assert_eq!(rolled.a, 3);
        assert_eq!(k::task(3), t3_done);
        let end_a2 = k::run(p::FIXED, e::RACE, 0, k::ANY, 128, 0)
            .result()
            .unwrap();
        assert_eq!(end_a2.a, stop::FINISHED);
        assert_eq!((k::task(1).c, k::task(2).c), (1, 2));
        assert_eq!(k::task(3), t3_done);
    }
    assert_eq!(k::reset().a, base);

    // Test B: Black-box shared-memory Data Race hunt + counterexample shrinker.
    k::spawn_image(1, 0, 6, 0, false).result().unwrap();
    k::spawn_image(1, 1, 5, 0, false).result().unwrap();
    k::spawn_image(1, 2, 1, 0, false).result().unwrap();
    let pre_b = k::save().result().unwrap();
    let mut raw_b = [0u8; MAX_DEPTH];
    let raw_b_len;
    let race_pc;
    let mut cancelled = 0usize;
    if harts >= 4 {
        let cfg = p::FIXED
            | (p::FIXED << 8)
            | (p::FIXED << 16)
            | k::race_seed(1, 1)
            | k::race_seed(2, 2)
            | k::race_seed(3, 3)
            | p::FIRST
            | p::BUG;
        let trial = k::race(cfg, e::RACE, 0, k::ANY, 64, 0).result().unwrap();
        assert_eq!(trial.a, 3);
        let winner = trial.f;
        assert!(winner == 1 || winner == 2);
        assert_eq!(k::lane(winner, 0).a, stop::RACE);
        for h in 1..=3 {
            if h != winner && k::lane(h, 0).a == stop::CANCELLED {
                cancelled += 1;
            }
        }
        assert!(cancelled >= 1);
        k::adopt(winner).result().unwrap();
        let race_seq = k::trace(k::head().a, 0).b;
        let tr4 = k::trace(race_seq, 4);
        assert_eq!(tr4.f, 1);
        race_pc = k::trace(race_seq, 5).result().unwrap().a;
        assert!((0x4000_0000..0x401e_0000).contains(&race_pc));
        raw_b[0] = 3; // prepend distractor step so shrinker proves removal
        let mut rest = [0u8; MAX_DEPTH];
        let rlen = collect_actors(pre_b.b, &mut rest);
        raw_b[1..1 + rlen].copy_from_slice(&rest[..rlen]);
        raw_b_len = 1 + rlen;
    } else {
        k::pick(3, 0).result().unwrap();
        let after_noise = k::save().result().unwrap();
        let mut ch = Checker::new(true);
        assert!(ch.run(after_noise.a));
        assert_eq!(ch.bug, stop::RACE);
        race_pc = ch.race_pc;
        assert!((0x4000_0000..0x401e_0000).contains(&race_pc));
        raw_b[0] = 3;
        raw_b[1..1 + ch.len].copy_from_slice(&ch.path[..ch.len]);
        raw_b_len = 1 + ch.len;
    }
    let mut shrunk_b = [0u8; MAX_DEPTH];
    let shrunk_b_len = shrink_path(pre_b.a, &raw_b[..raw_b_len], 3, true, false, &mut shrunk_b);
    assert!(shrunk_b_len < raw_b_len);
    assert!(replay_check(
        pre_b.a,
        &shrunk_b[..shrunk_b_len],
        true,
        false,
        3
    ));
    assert_eq!(k::reset().a, base);

    // Test C: Black-box C AB-BA deadlock hunt + shrinker.
    k::spawn_image(1, 10, 10, 0, false).result().unwrap();
    k::spawn_image(1, 11, 5, 0, false).result().unwrap();
    k::spawn_image(1, 12, 1, 0, false).result().unwrap();
    let root_c = k::save().result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    k::restore(root_c.a, 0).result().unwrap();
    // Run distractor once before search so raw counterexample includes noise.
    k::pick(3, 0).result().unwrap();
    let noise_c = k::save().result().unwrap();
    let mut dl = Checker::new(false);
    assert!(dl.run(noise_c.a));
    assert_eq!(dl.bug, stop::BLOCKED);
    let mut raw_c = [0u8; MAX_DEPTH];
    raw_c[0] = 3;
    raw_c[1..1 + dl.len].copy_from_slice(&dl.path[..dl.len]);
    let raw_c_len = 1 + dl.len;
    let mut shrunk_c = [0u8; MAX_DEPTH];
    let shrunk_c_len = shrink_path(root_c.a, &raw_c[..raw_c_len], 3, false, true, &mut shrunk_c);
    assert!(shrunk_c_len < raw_c_len);
    assert!(replay_check(
        root_c.a,
        &shrunk_c[..shrunk_c_len],
        false,
        true,
        3
    ));
    assert_eq!((k::links(1).d, k::links(2).d), (2, 1));
    assert_eq!(k::reset().a, base);

    k::println!(
        "CHECKER PASS | safe_races=0 sh_rollback=ok race_pc={:#x} race_shrink={}->{} dl_shrink={}->{} harts={} cancelled={}",
        race_pc,
        raw_b_len,
        shrunk_b_len,
        raw_c_len,
        shrunk_c_len,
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
