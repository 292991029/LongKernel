//! Independently replay every legal partial permutation of three workers
//! before re-importing a saved join. No read happens to be visible in the
//! output in silent mode. Emitting mode must also preserve the output prefix.
use super::*;

fn reads(graph: usize, i: usize) -> usize {
    let mut bit = 1 << (2 * i);
    let mut mask = 0;
    for j in 0..3 {
        if i != j {
            if graph & bit != 0 {
                mask |= 1 << j;
            }
            bit <<= 1;
        }
    }
    mask
}

extern "C" fn access(graph: usize, id: usize) -> ! {
    let mut r = 0;
    for j in 0..3 {
        if reads(graph, id - 1) & (1 << j) != 0 {
            r |= get(j);
        }
    }
    put(id - 1, 1);
    if graph & 64 != 0 {
        k::emit(id, 0).result().unwrap();
    }
    k::exit(r as usize)
}

// All simple paths on three labeled vertices, including the empty path.
const PREFIXES: [&[usize]; 16] = [
    &[],
    &[0],
    &[1],
    &[2],
    &[0, 1],
    &[0, 2],
    &[1, 0],
    &[1, 2],
    &[2, 0],
    &[2, 1],
    &[0, 1, 2],
    &[0, 2, 1],
    &[1, 0, 2],
    &[1, 2, 0],
    &[2, 0, 1],
    &[2, 1, 0],
];

fn valid(graph: usize, order: &[usize], mut written: usize) -> Option<usize> {
    for &i in order {
        if written & (1 << i) != 0 {
            continue;
        }
        if reads(graph, i) & written != 0 {
            return None;
        }
        written |= 1 << i;
    }
    Some(written)
}

pub fn check() -> usize {
    let base = k::memory().a;
    let mut cases = 0;
    for graph in 0..128 {
        let Some(&order) = PREFIXES[10..].iter().find(|p| valid(graph, p, 0).is_some()) else {
            continue;
        };
        let visible = graph & 64 != 0;
        for _ in 0..3 {
            k::spawn(access, graph, 1, 0, true).result().unwrap();
        }
        let mark = k::save().result().unwrap().a;
        let ids = [isolated(0, 1), isolated(0, 2), isolated(0, 3)];
        let retained = ids.map(fork);
        assert_eq!(k::merge_set(&ids, m::APPLY | m::SERIAL).a, m::APPLIED);
        for (i, &task) in order.iter().enumerate() {
            assert_eq!(report(m::ORDER, i, 0).b, task);
        }
        let combined = fork(0);
        for prefix in PREFIXES {
            let Some(written) = valid(graph, prefix, 0) else {
                continue;
            };
            k::restore(mark, 0).result().unwrap();
            for &i in prefix {
                assert_eq!(
                    join(fork(retained[i]), 0, m::APPLY | m::SERIAL).a,
                    m::APPLIED
                );
            }
            let candidate = fork(combined);
            let before = main_image();
            let res = join(candidate, 0, m::APPLY | m::SERIAL);
            let compatible =
                valid(graph, order, written).is_some() && (!visible || order.starts_with(prefix));
            let want = if !compatible {
                m::CONFLICT
            } else if written == 7 {
                m::EMPTY
            } else {
                m::APPLIED
            };
            assert_eq!(
                res.a, want,
                "graph={} prefix={:?} reasons={}",
                graph, prefix, res.e
            );
            if want == m::APPLIED {
                assert_eq!(res.c, 7 ^ written);
                assert_eq!(res.d, if visible { 3 - prefix.len() } else { 0 });
                for t in 1..=3 {
                    assert_eq!(k::task(t).c, 0);
                }
            } else {
                assert_eq!(before, main_image());
                ctl(candidate, b::DROP, 0);
            }
            cases += 1;
        }
        assert_eq!(k::reset().a, base);
    }
    cases
}
