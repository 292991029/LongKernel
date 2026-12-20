//! An independent three-source oracle. Replay all six orders from the
//! same base. Compare the winner, visibility, each task and all receipts.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/merge.rs"]
mod support;
use core::cmp::Reverse;
use lk::state;
use support::*;
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];
fn rw(seed: usize, t: usize) -> (usize, usize) {
    let mut x = (seed * 8 + t).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x % 7, (x >> 32) % 7)
}
extern "C" fn worker(seed: usize, tid: usize) -> ! {
    if tid == 7 {
        put(0, 99);
        k::exit(99);
    }
    if tid == 8 {
        let mut value = 0;
        for i in 0..7 {
            value |= (get(i) as usize) << (8 * i);
        }
        k::exit(value)
    }
    let (r, w) = rw(seed, tid);
    let observed = get(r) as usize;
    put(w, tid as u8);
    k::emit(observed, tid).result().unwrap();
    k::exit(observed)
}
struct Answer {
    tasks: usize,
    sources: usize,
    order: [usize; 3],
    length: usize,
    receipts: [(usize, usize); 6],
    memory: usize,
}
impl Answer {
    fn score(&self) -> (u32, u32, Reverse<usize>) {
        (
            self.tasks.count_ones(),
            self.sources.count_ones(),
            Reverse(self.sources),
        )
    }
}
fn simulate(seed: usize, order: [usize; 3], serial: bool) -> Answer {
    let mut result = Answer {
        tasks: 0,
        sources: 0,
        order: [0; 3],
        length: 0,
        receipts: [(0, 0); 6],
        memory: 0,
    };
    let mut current = [0; 7];
    current[0] = 99;
    let mut seen = [false; 7];
    let mut written = [false; 7];
    written[0] = true;
    let mut num = 0;
    for i in order {
        let mut local = [0; 7];
        let external_reads = seen;
        let external_writes = written;
        let mut any = false;
        for t in 2 * i + 1..=2 * i + 2 {
            let (r, w) = rw(seed, t);
            let old = local[r];
            local[w] = t;
            if external_writes[w]
                || external_writes[r]
                || (!serial && external_reads[w])
                || current[r] != old
            {
                continue;
            }
            current[w] = t;
            seen[r] = true;
            written[w] = true;
            result.tasks |= 1 << (t - 1);
            result.receipts[num] = (t, old);
            num += 1;
            any = true;
        }
        if any {
            result.sources |= 1 << i;
            result.order[result.length] = i;
            result.length += 1;
        }
    }
    for (j, v) in current.into_iter().enumerate() {
        result.memory |= v << (8 * j);
    }
    result
}
fn run_one(seed: usize, serial: bool) -> (usize, usize, usize) {
    for _ in 0..8 {
        k::spawn(worker, seed, 1, 0, true).result().unwrap();
    }
    let mut ids = [0; 3];
    for (i, id) in ids.iter_mut().enumerate() {
        *id = fork(0);
        for tid in 2 * i + 1..=2 * i + 2 {
            start(*id, tid);
        }
        assert_eq!(run(*id).a, stop::BLOCKED);
    }
    k::start(7).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let flags = m::PARTIAL | m::BEST | if serial { m::SERIAL } else { 0 };
    let p = join(0, 0, flags | m::APPLY);
    let options = ORDERS.map(|o| simulate(seed, o, serial));
    let best = options.iter().map(Answer::score).max().unwrap();
    let n = best.0 as usize;
    assert_eq!(
        (p.a, p.b, p.d),
        (if n == 0 { m::CONFLICT } else { m::APPLIED }, best.2 .0, n),
        "seed={} serial={}",
        seed,
        serial
    );
    let answer = options
        .iter()
        .find(|a| {
            a.score() == best
                && a.tasks == p.c
                && (0..a.length).all(|j| report(m::ORDER, j, 0).a == ids[a.order[j]])
        })
        .unwrap();
    assert_eq!(report(m::TOTAL, 0, 0).f, 0);
    let mut mixed = 0;
    for (i, &id) in ids.iter().enumerate() {
        let mask = answer.tasks & (3 << (2 * i));
        assert_eq!(report(m::CUT, i, 0).b, mask);
        if mask != 0 {
            stale(id);
        } else {
            assert_eq!(info(id, b::STATUS).a, id);
        }
        mixed += usize::from(mask.count_ones() == 1);
    }
    for id in 1..=6 {
        let expected = if answer.tasks & (1 << (id - 1)) == 0 {
            state::PARKED
        } else {
            state::DONE
        };
        assert_eq!(k::task(id).a, expected);
    }
    k::start(8).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(k::task(8).c, answer.memory);
    assert_eq!(k::commit().result().unwrap().a, n);
    for &(tid, v) in &answer.receipts[..n] {
        let msg = k::take().result().unwrap();
        assert_eq!((msg.a, msg.b, msg.c), (tid, v, tid));
        assert_eq!(k::task(tid).c, v);
    }
    assert_eq!(k::take().code, err::NOENT);
    (n, mixed, usize::from(best.0 > options[0].score().0))
}
#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let base = k::memory().a;
    let mut kept = 0;
    let mut mixed = 0;
    let mut better = 0;
    for seed in 0..1024 {
        for serial in [false, true] {
            let (a, b, c) = run_one(seed, serial);
            kept += a;
            mixed += b;
            better += c;
            assert_eq!(k::reset().a, base);
        }
    }
    k::println!(
        "SLICE ORDERS PASS | cases=2048 permutations=12288 kept={} mixed={} better={}",
        kept,
        mixed,
        better
    );
    k::exit(0)
}
