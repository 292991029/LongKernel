//! Compare an imported mix of task prefixes to direct RV64 execution.
//! No kernel diagnostics are used to choose the reference steps.
use super::*;
use lk::{event, state};

const TASKS: usize = 4;
const STAGES: usize = 3;
const OUTPUTS: usize = TASKS * STAGES;

fn mix(mut x: usize) -> usize {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
fn addresses(seed: usize, id: usize, n: usize) -> (usize, usize) {
    let v = mix((seed << 8) | (id << 4) | n);
    (v % 6, 1 + ((v >> 16) % 5))
}
// The high bit propagates an input change through both private and
// shared values. Low bits distinguish ordinary work. Stores replace a
// cell, even if a different worker previously published a tainted value.
fn combine(old: u8, x: u8, id: usize, n: usize) -> u8 {
    let low = 1 + ((old as usize * 31 + x as usize * 13 + id * 7 + n) % 127);
    ((old | x) & 128) | low as u8
}
fn tag(id: usize, n: usize) -> usize {
    16 * id + n
}

static mut ACC: u8 = 0;
extern "C" fn worker(seed: usize, id: usize) -> ! {
    if id == 5 {
        put(0, 128);
        k::exit(128);
    }
    let acc = core::ptr::addr_of_mut!(ACC);
    for n in 0..STAGES {
        let (read, write) = addresses(seed, id, n);
        let value = combine(unsafe { acc.read_volatile() }, get(read), id, n);
        unsafe {
            acc.write_volatile(value);
        }
        put(write, value);
        k::emit(value as usize, tag(id, n)).result().unwrap();
    }
    k::exit(unsafe { acc.read_volatile() } as usize)
}
struct Model {
    shared: [u8; 6],
    private: [u8; TASKS + 1],
}
impl Model {
    fn new(input: u8) -> Self {
        Self {
            shared: [input, 0, 0, 0, 0, 0],
            private: [0; TASKS + 1],
        }
    }
    fn execute(&mut self, seed: usize, id: usize, n: usize) -> u8 {
        let (src, dst) = addresses(seed, id, n);
        let v = combine(self.private[id], self.shared[src], id, n);
        self.shared[dst] = v;
        self.private[id] = v;
        v
    }
}
fn logical() -> (usize, usize) {
    let r = k::digest(0).result().unwrap();
    (r.a, r.b)
}
fn complete(progress: &[usize; TASKS + 1]) {
    for (id, &n) in progress.iter().enumerate().skip(1) {
        if n == 0 {
            k::start(id).result().unwrap();
        }
        for _ in n..STAGES {
            assert_eq!(k::advance(id, 128).c, event::EMIT);
        }
        if n < STAGES {
            assert_eq!(k::advance(id, 128).c, event::EXIT);
        }
    }
}

pub fn check(cases: usize) -> (usize, usize, usize) {
    let base = k::memory().a;
    let mut counts = (0, 0, 0);
    for seed in 0..cases {
        let mut old = Model::new(0);
        let mut fresh = Model::new(128);
        let mut reference = Model::new(128);
        let mut kept = [0; TASKS + 1];
        let mut messages = [(0, 0, 0); OUTPUTS];
        let mut len = 0;
        for _ in 1..=5 {
            k::spawn(worker, seed, 1, 0, true).result().unwrap();
        }
        let src = fork(0);
        for id in 1..=TASKS {
            start(src, id);
        }
        for n in 0..STAGES {
            let mut perm = [1, 2, 3, 4];
            let mut x = mix(seed * STAGES + n);
            for j in (1..TASKS).rev() {
                perm.swap(j, x % (j + 1));
                x >>= 8;
            }
            for id in perm {
                assert_eq!(step(src, id).c, event::EMIT);
                let v = old.execute(seed, id, n);
                if v == fresh.execute(seed, id, n) {
                    assert_eq!(kept[id], n);
                    kept[id] += 1;
                    assert_eq!(reference.execute(seed, id, n), v);
                    messages[len] = (id, v as usize, tag(id, n));
                    len += 1;
                }
            }
        }
        let mut mask = 0;
        let mut mixed = 0usize;
        for (id, &n) in kept.iter().enumerate().skip(1) {
            assert_eq!(step(src, id).c, event::EXIT);
            if n > 0 {
                mask |= 1 << (id - 1);
            }
            if n > 0 && n < STAGES {
                mixed |= 1 << (id - 1);
            }
        }
        counts.0 += len;
        counts.1 += mixed.count_ones() as usize;
        counts.2 += usize::from(mask == 0);
        k::start(5).result().unwrap();
        assert_eq!(k::advance(5, 128).c, event::EXIT);
        let clean = k::save().result().unwrap().a;
        let result = join(src, 0, m::PARTIAL | m::SERIAL | m::APPLY);
        assert_eq!(
            (result.a, result.c, result.d),
            (if mask == 0 { m::CONFLICT } else { m::APPLIED }, mask, len),
            "seed {}",
            seed
        );
        assert_eq!(report(m::TOTAL, 0, 0).f, mixed, "seed {}", seed);
        for (id, &n) in kept.iter().enumerate().skip(1) {
            assert_eq!(
                k::task(id).a,
                match n {
                    0 => state::PARKED,
                    STAGES => state::DONE,
                    _ => state::READY,
                }
            );
        }
        let prefix = logical();
        let imported = k::save().result().unwrap().a;
        k::restore(clean, 0).result().unwrap();
        for (id, &n) in kept.iter().enumerate().skip(1) {
            if n > 0 {
                k::start(id).result().unwrap();
            }
        }
        for &(id, _, _) in &messages[..len] {
            assert_eq!(k::advance(id, 128).c, event::EMIT);
        }
        for (id, &n) in kept.iter().enumerate().skip(1) {
            if n == STAGES {
                assert_eq!(k::advance(id, 128).c, event::EXIT);
            }
        }
        assert_eq!(logical(), prefix, "direct prefix {}", seed);
        complete(&kept);
        let finished = logical();
        k::restore(imported, 0).result().unwrap();
        assert_eq!(logical(), prefix);
        complete(&kept);
        assert_eq!(logical(), finished, "resumed {}", seed);
        for (id, &n) in kept.iter().enumerate().skip(1) {
            for k in n..STAGES {
                let v = reference.execute(seed, id, k);
                messages[len] = (id, v as usize, tag(id, k));
                len += 1;
            }
            assert_eq!(k::task(id).c, reference.private[id] as usize);
        }
        assert_eq!(k::commit().result().unwrap().a, OUTPUTS);
        for expected in messages {
            let item = k::take().result().unwrap();
            assert_eq!((item.a, item.b, item.c), expected, "receipt {}", seed);
        }
        assert_eq!(k::take().code, err::NOENT);
        assert_eq!(k::reset().a, base);
    }
    counts
}
