//! Eight simultaneous candidates, checked against all executable prefixes.
//! Run from the workspace with the public SDK and a packaged kernel.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use support::*;

const ROUNDS: usize = 512;

extern "C" fn worker(arg: usize, tid: usize) -> ! {
    let mut old = 0;
    for i in 0..8 {
        if arg & (1 << i) != 0 {
            old |= get(i) as usize;
        }
    }
    put(tid - 1, 1 << (tid - 1));
    for i in 0..arg >> 8 {
        k::emit(tid, (i << 8) | old).result().unwrap();
    }
    k::exit(old)
}

struct Work {
    arg: [usize; 8],
    job: [usize; 8],
    fixed: usize,
}

impl Work {
    fn new(round: usize) -> Self {
        let mut state = (round + 31) as u32;
        let mut sample = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as usize
        };
        let mut case = Self {
            arg: [0; 8],
            job: [0; 8],
            fixed: 0,
        };
        for i in 0..8 {
            let reads = match round % 4 {
                0 => 0,
                1 => 1 << ((i + 1) % 8),
                2 => sample() & sample(),
                _ => sample(),
            };
            case.arg[i] = (reads & !(1 << i)) | ((sample() % 4) << 8);
            let mut batch = 1 << ((i + round) % 8);
            if i < 6 {
                for _ in 0..sample() % 4 {
                    batch |= 1 << (sample() % 8);
                }
            }
            case.job[i] = batch;
        }
        if round % 3 != 0 {
            case.fixed = 1 << (sample() % 8);
        }
        case
    }

    // Try appending every remaining whole batch. Instead of topological
    // sorting, replay its reads twice: in isolation and after this prefix.
    fn search(&self, prefix: Trial, best: &mut Trial, visited: &mut usize) {
        *visited += 1;
        if prefix.score() > best.score() {
            *best = prefix;
        }
        let prior = self.fixed | prefix.tasks;
        'batch: for i in 0..8 {
            let batch = self.job[i];
            if batch & prior != 0 {
                continue;
            }
            let mut current = prefix;
            let mut alone = 0;
            for j in 0..8 {
                if batch & (1 << j) == 0 {
                    continue;
                }
                let arg = self.arg[j];
                if arg & alone != arg & (prior | alone) {
                    continue 'batch;
                }
                current.outputs += arg >> 8;
                alone |= 1 << j;
            }
            current.tasks |= batch;
            current.mask |= 1 << i;
            current.steps[prefix.len] = i;
            current.len += 1;
            self.search(current, best, visited);
        }
    }

    fn receipts(&self, batch: usize, serial: &mut usize) {
        let mut old = 0;
        for j in 0..8 {
            if batch & (1 << j) == 0 {
                continue;
            }
            let arg = self.arg[j];
            assert_eq!(k::task(j + 1).c, old & arg);
            for i in 0..arg >> 8 {
                let msg = k::take().result().unwrap();
                assert_eq!(
                    (msg.a, msg.b, msg.c),
                    (j + 1, j + 1, (i << 8) | (old & arg))
                );
                if *serial != 0 {
                    assert_eq!(msg.f, *serial + 1);
                }
                *serial = msg.f;
            }
            old |= 1 << j;
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Trial {
    mask: usize,
    tasks: usize,
    outputs: usize,
    steps: [usize; 8],
    len: usize,
}

impl Trial {
    fn score(self) -> (u32, usize, usize, usize) {
        (
            self.tasks.count_ones(),
            self.outputs,
            self.len,
            255 - self.mask,
        )
    }
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut trials = 0;
    let mut accepted = 0;
    let mut affected = 0;
    let mut added = 0;
    for round in 0..ROUNDS {
        let case = Work::new(round);
        let mut want = Trial::default();
        case.search(Trial::default(), &mut want, &mut trials);
        for arg in case.arg {
            k::spawn(worker, arg, 1, 0, true).result().unwrap();
        }
        let mut ids = [0; 8];
        for (i, id) in ids.iter_mut().enumerate() {
            *id = fork(0);
            for j in 0..8 {
                if case.job[i] & (1 << j) != 0 {
                    start(*id, j + 1);
                }
            }
            assert!(matches!(run(*id).a, stop::BLOCKED | stop::FINISHED));
        }
        if case.fixed != 0 {
            k::start(case.fixed.trailing_zeros() as usize + 1)
                .result()
                .unwrap();
            assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
        }
        let before = main_image();
        let preview = join(0, 0, m::SERIAL | m::BEST);
        assert_eq!(main_image(), before);
        assert_eq!(
            (preview.b, preview.c, preview.d),
            (want.mask, want.tasks, want.outputs),
            "case={}",
            round
        );
        let applied = join(0, 0, m::SERIAL | m::BEST | m::APPLY);
        assert_eq!(
            applied.a,
            if want.len != 0 {
                m::APPLIED
            } else {
                m::CONFLICT
            }
        );
        assert_eq!(
            (applied.b, applied.c, applied.d),
            (want.mask, want.tasks, want.outputs)
        );
        for i in 0..want.len {
            let index = want.steps[i];
            let step = report(m::ORDER, i, 0);
            assert_eq!(
                (step.a, step.b, step.c),
                (ids[index], index, case.job[index])
            );
        }
        assert_eq!(info(0, b::STATS).a, 8 - want.len);
        for (i, id) in ids.into_iter().enumerate() {
            if want.mask & (1 << i) != 0 {
                stale(id);
            } else {
                assert_eq!(info(id, b::STATUS).a, id);
            }
        }
        k::commit().result().unwrap();
        let mut serial = 0;
        case.receipts(case.fixed, &mut serial);
        for i in 0..want.len {
            case.receipts(case.job[want.steps[i]], &mut serial);
        }
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(k::reset().result().unwrap().a, base);
        accepted += want.len;
        affected += want.tasks.count_ones();
        added += want.outputs;
    }
    k::println!(
        "MERGE SWEEP PASS | sets={} prefixes={} selected={} tasks={} messages={} peak={} base={}",
        ROUNDS,
        trials,
        accepted,
        affected,
        added,
        k::memory().b,
        base
    );
    k::exit(0)
}
