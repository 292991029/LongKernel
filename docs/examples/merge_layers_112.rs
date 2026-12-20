//! Shared work can be inherited through several different joins. Build
//! three intersecting histories and a fourth main line from the same four
//! roots. Independently reconstruct every accepted read and message order.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use support::*;

extern "C" fn worker(arg: usize, tid: usize) -> ! {
    let mut v = 0;
    for i in 0..4 {
        if (arg >> i) & 1 != 0 {
            v |= get(i);
        }
    }
    put(tid - 1, 1 << (tid - 1));
    if arg & 16 != 0 {
        k::emit(tid, v as usize).result().unwrap();
    }
    k::exit(v as usize)
}

#[derive(Copy, Clone, Default, Debug)]
struct Line {
    tasks: usize,
    order: [usize; 4],
    n: usize,
}

impl Line {
    fn new(mask: usize, reads: [usize; 4], rng: &mut u32) -> Self {
        let mut line = Self {
            tasks: mask,
            ..Self::default()
        };
        let mut left = mask;
        while left != 0 {
            let start = sample(rng) % 4;
            for k in 0..4 {
                let i = (start + k) % 4;
                if left & (1 << i) != 0
                    && !(0..4).any(|j| left & (1 << j) != 0 && reads[j] & (1 << i) != 0)
                {
                    left ^= 1 << i;
                    line.order[line.n] = i;
                    line.n += 1;
                    break;
                }
            }
        }
        line
    }
    fn list(&self) -> &[usize] {
        &self.order[..self.n]
    }
    fn install(&self, roots: [usize; 4]) {
        for &i in self.list() {
            assert_eq!(join(fork(roots[i]), 0, m::SERIAL | m::APPLY).a, m::APPLIED);
        }
    }
    fn append(&mut self, next: Self, reads: [usize; 4], visible: usize) -> bool {
        let mut pos = 0;
        for &i in next.list() {
            if self.tasks & (1 << i) == 0 {
                if reads[i] & self.tasks != 0 {
                    return false;
                }
                self.tasks |= 1 << i;
                self.order[self.n] = i;
                self.n += 1;
            }
            if visible & (1 << i) != 0 {
                while pos < self.n && self.order[pos] != i {
                    pos += 1;
                }
                if pos == self.n {
                    return false;
                }
                pos += 1;
            }
        }
        true
    }
    fn check(&self, visible: usize) {
        assert_eq!(
            k::commit().result().unwrap().a,
            (self.tasks & visible).count_ones() as usize
        );
        for &i in self.list() {
            assert_eq!(k::task(i + 1).c, 0);
            if visible & (1 << i) != 0 {
                let r = k::take().result().unwrap();
                assert_eq!((r.a, r.b, r.c), (i + 1, i + 1, 0));
            }
        }
        assert_eq!(k::take().code, err::NOENT);
    }
}

fn sample(state: &mut u32) -> usize {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    (*state >> 24) as usize
}

fn ticks(mut mask: usize, cost: [usize; 4]) -> usize {
    let mut sum = 0;
    while mask != 0 {
        sum += cost[mask.trailing_zeros() as usize];
        mask &= mask - 1;
    }
    sum
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut rng = 63519;
    let (mut selected, mut skipped, mut full, mut checks) = (0, 0, 0, 0);
    for trial in 0..2048 {
        let visible = trial % 16;
        let mut graph = trial / 32;
        let mut reads = [0; 4];
        for (i, r) in reads.iter_mut().enumerate() {
            for j in i + 1..4 {
                *r |= (graph & 1) << j;
                graph >>= 1;
            }
            k::spawn(worker, *r | ((visible >> i & 1) << 4), 1, 0, true)
                .result()
                .unwrap();
        }
        let empty = k::save().result().unwrap().a;
        let roots = [
            isolated(0, 1),
            isolated(0, 2),
            isolated(0, 3),
            isolated(0, 4),
        ];
        let cost = roots.map(|id| info(id, b::USAGE).b);
        let mut branches = [0; 3];
        let mut lines = [Line::default(); 3];
        for i in 0..3 {
            let mask = 1 + sample(&mut rng) % 15;
            lines[i] = Line::new(mask, reads, &mut rng);
            lines[i].install(roots);
            assert_eq!(k::head().b, ticks(mask, cost));
            let mark = k::save().result().unwrap().a;
            k::restore(empty, 0).result().unwrap();
            k::restore(mark, 0).result().unwrap();
            branches[i] = fork(0);
            k::restore(empty, 0).result().unwrap();
        }
        let mut main = Line::new(sample(&mut rng) % 16, reads, &mut rng);
        main.install(roots);
        assert_eq!(k::head().b, ticks(main.tasks, cost));
        let before = main_image();
        for i in 0..3 {
            let mut trial_line = main;
            let valid = trial_line.append(lines[i], reads, visible);
            let want = if !valid {
                m::CONFLICT
            } else if trial_line.tasks == main.tasks {
                m::EMPTY
            } else {
                m::READY
            };
            let p = join(branches[i], 0, m::SERIAL);
            assert_eq!(
                p.a, want,
                "trial={} i={} reasons={} main={:?} candidate={:?}",
                trial, i, p.e, main, lines[i]
            );
            checks += 1;
        }
        let a = k::merge_set(&branches, m::BEST | m::SERIAL | m::APPLY)
            .result()
            .unwrap();
        if a.a == m::APPLIED {
            let n = report(m::PLAN, 0, 0).d;
            if n == 3 {
                full += 1;
            }
            selected += n;
            let initial = main.tasks;
            let mut mask = 0;
            for index in 0..n {
                let step = report(m::ORDER, index, 0);
                let line = lines[step.b];
                mask |= 1 << step.b;
                let fresh = line.tasks & !main.tasks;
                assert_eq!(
                    (step.c, step.d, step.e),
                    (
                        fresh,
                        (fresh & visible).count_ones() as usize,
                        ticks(fresh, cost)
                    )
                );
                assert!(
                    main.append(line, reads, visible),
                    "trial={} bad replay",
                    trial
                );
            }
            assert_eq!((a.b, a.c), (mask, main.tasks ^ initial));
            assert_eq!(k::head().b, ticks(main.tasks, cost));
        } else {
            skipped += 1;
            assert_eq!(before, main_image());
        }
        main.check(visible);
        assert_eq!(k::reset().a, base);
    }
    k::println!("MERGE LAYERS PASS | histories=2048 singles={} selected={} full={} skipped={} peak={} base={}",
                 checks,selected,full,skipped,k::memory().b,base);
    k::exit(0)
}
