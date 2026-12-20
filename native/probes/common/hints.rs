//! Optional controller convention for "run --hints" and "adapt". The
//! kernel itself implements only ADAPT and HINT and knows no file format.
use lk::{self as k, hint as h};

pub fn import(offset: usize) {
    assert_ne!(k::info(1).c & k::feature::ADAPT, 0);
    let start = k::input(offset).result().unwrap();
    let count = start.d;
    assert_eq!(start.c, usize::from_le_bytes(*b"LKADAPT1"));
    assert!(start.b >= 16 && count <= h::CAPACITY);
    assert_eq!(start.a, offset + 16 + 24 * count);
    for i in 0..count {
        let rec = k::input(offset + 16 + i * 24).result().unwrap();
        assert!(rec.b >= 24);
        assert_eq!(
            k::hint(h::PUT, rec.c, rec.d, rec.e).result().unwrap().a,
            i + 1
        );
    }
}
pub fn export() {
    let stats = k::hint(h::STATS, 0, 0, 0).result().unwrap();
    k::println!(
        "LKHINTS count={} queries={} hits={} rejected={} learned={}",
        stats.a,
        stats.c,
        stats.d,
        stats.e,
        stats.f
    );
    for i in 0..stats.a {
        let item = k::hint(h::READ, i, 0, 0).result().unwrap();
        k::println!(
            "LKSLOT hi={:#x} lo={:#x} plan={:#x}",
            item.a,
            item.b,
            item.c
        );
    }
}
