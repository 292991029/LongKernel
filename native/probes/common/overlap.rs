// The original input conflict can disappear after two *different*
// partial imports. A missing write must never jump over its own later
// replacement when that replacement is now on the main line.
use super::*;
fn write_value(disk: bool, value: u8) {
    if disk {
        let buf = [value; 512];
        k::blk_write(7, buf.as_ptr() as usize).result().unwrap();
        k::blk_flush().result().unwrap();
    } else {
        put(8, value);
    }
}
extern "C" fn overwritten(mode: usize, tid: usize) -> ! {
    let disk = mode != 0;
    match tid {
        1 => put(0, 99),
        2 => write_value(disk, get(0) + 1),
        3 => write_value(disk, 42),
        4 => k::exit(get(0) as usize),
        _ if disk => {
            let mut buf = [0u8; 512];
            k::blk_read(7, buf.as_mut_ptr() as usize).result().unwrap();
            k::exit(buf[0] as usize)
        }
        _ => k::exit(get(8) as usize),
    }
    k::exit(tid)
}
pub fn superseded(disk: bool) {
    let expected = if disk { m::DISK_WRITE } else { m::WRITE_WRITE };
    for _ in 0..5 {
        k::spawn(overwritten, disk as usize, 1, 0, true)
            .result()
            .unwrap();
    }
    let original = isolated(0, 2);
    start(original, 3);
    run(original);
    let a = fork(original);
    let mark = k::save().result().unwrap().a;
    k::start(1).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    let flags = m::PARTIAL | m::APPLY;
    assert_eq!(join(a, 0, flags).c, 4);
    let changed = fork(0);
    k::restore(mark, 0).result().unwrap();
    k::start(4).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(join(changed, 0, flags).c, 4);
    let tail = isolated(0, 5);
    // Both t2 and t4 only read byte 0. The hazard now concerns byte 8 or sector 7.
    let before = main_image();
    let whole = join(original, 0, m::SERIAL);
    assert_eq!(whole.a, m::CONFLICT);
    assert_ne!(whole.e & expected, 0);
    let evidence = report(m::EVIDENCE, 0, m::MAIN);
    if disk {
        assert_eq!(evidence.d, 1 << 7);
    } else {
        assert_eq!(evidence.a, k::SHARED + 8);
    }
    let p = join(original, 0, flags | m::SERIAL);
    k::start(5).result().unwrap();
    k::finish(p::FIXED).result().unwrap();
    assert_eq!(k::task(5).c, 42);
    assert_eq!((p.a, p.c), (m::CONFLICT, 0));
    assert_eq!(p.f, before[2]);
    assert_ne!(p.e & expected, 0);
    assert!((0..report(m::CUT, 0, 0).a).any(|i| {
        let detail = report(m::DETAIL, 0, i);
        if disk {
            detail.d == 1 << 7
        } else {
            detail.a == k::SHARED + 8
        }
    }));
    // Now reverse the histories. The earlier write is already hidden
    // by the shared overwrite. The observer reads this shared value.
    k::restore(mark, 0).result().unwrap();
    assert_eq!(join(original, 0, flags).c, 6);
    let r = join(tail, 0, flags | m::SERIAL);
    assert_eq!((r.a, r.c), (m::APPLIED, 24));
    assert_eq!(k::task(5).c, 42);
}
