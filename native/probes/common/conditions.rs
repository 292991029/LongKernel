//! Optional controller-side LKCOND01 transport. The kernel chooses all predicates.
use lk::{self as k, condition as c, rule as r};

pub fn import() {
    let head = k::input(0).result().unwrap();
    assert!(head.b >= 16 && head.c == usize::from_le_bytes(*b"LKCOND01") && head.d <= r::CAPACITY);
    let mut pos = 16;
    let mut rows = 0;
    for i in 0..head.d {
        let a = k::input(pos).result().unwrap();
        let b = k::input(pos + 32).result().unwrap();
        assert!(a.b >= 32 && b.b >= 16 && b.d <= c::CAPACITY - rows);
        assert_eq!(
            k::rule(r::MERGE, a.c, a.d, a.e, a.f, b.c)
                .result()
                .unwrap()
                .a,
            i + 1
        );
        pos += 48;
        for _ in 0..b.d {
            let p = k::input(pos).result().unwrap();
            assert_eq!(p.b, 32);
            rows += 1;
            assert_eq!(
                k::condition(c::PUT, 0, p.c, p.d, p.e, p.f)
                    .result()
                    .unwrap()
                    .a,
                rows
            );
            pos += 32;
        }
    }
    assert_eq!(pos, head.a);
}
pub fn export() {
    let count = k::rule(r::STATS, 0, 0, 0, 0, 0).result().unwrap().a;
    k::println!("LKRULES count={}", count);
    for i in 0..count {
        let row = k::rule(r::READ, i, 0, 0, 0, 0).result().unwrap();
        k::println!(
            "LKRULE domain={:#x} writer={:#x} reader={:#x} site={:#x} pcs={:#x}",
            row.a,
            row.b,
            row.c,
            row.d,
            row.e
        );
    }
    let n = k::condition(c::STATS, 0, 0, 0, 0, 0).result().unwrap().a;
    k::println!("LKCONDITIONS count={}", n);
    for i in 0..n {
        let p = k::condition(c::READ, i, 0, 0, 0, 0).result().unwrap();
        k::println!(
            "LKIF rule={} tag={:#x} x={:#x} y={:#x} z={:#x}",
            p.a,
            p.b,
            p.c,
            p.d,
            p.e
        );
    }
}
