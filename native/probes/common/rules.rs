//! The optional LKORDER1 input and serial protocol belongs to the client.
use lk::{self as k, rule as r};
pub fn import() {
    let head = k::input(0).result().unwrap();
    let count = head.d;
    assert_eq!(head.c, usize::from_le_bytes(*b"LKORDER1"));
    assert!(head.b >= 16 && count <= r::CAPACITY);
    assert_eq!(head.a, 16 + 40 * count);
    let insert = if k::info(1).c & k::feature::GRAPH != 0 {
        r::MERGE
    } else {
        r::PUT
    };
    for i in 0..count {
        let base = 16 + i * 40;
        let row = k::input(base).result().unwrap();
        let end = k::input(base + 32).result().unwrap();
        assert!(row.b >= 32 && end.b >= 8);
        let n = k::rule(insert, row.c, row.d, row.e, row.f, end.c)
            .result()
            .unwrap()
            .a;
        assert_eq!(n, i + 1);
    }
}
pub fn export() {
    let stats = k::rule(r::STATS, 0, 0, 0, 0, 0).result().unwrap();
    k::println!(
        "LKRULES count={} queries={} hits={} rejected={} learned={}",
        stats.a,
        stats.c,
        stats.d,
        stats.e,
        stats.f
    );
    for i in 0..stats.a {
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
}
