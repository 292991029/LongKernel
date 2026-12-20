//! Transactional virtio-blk + PLIC + power-loss crash-consistency model checker.
//! Tests a buggy mini-WAL (missing BLK_FLUSH), a fixed mini-WAL (ordered flushes),
//! hardware COMMIT via virtio-blk + PLIC, and cross-reboot persistence verification.
#![no_std]
#![no_main]
use lk::{self as k, err, event as e, policy as p, stop};

const MAGIC: u64 = 0x4c4b_5741_4c31_3430; // "LKWAL140"
const PAYLOAD_SEED: u64 = 0x51a7_c0de_1400_0001;

#[repr(C, align(8))]
struct Sector([u8; 512]);

fn write_u64(buf: &mut [u8; 512], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn read_u64(buf: &[u8; 512], off: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[off..off + 8]);
    u64::from_le_bytes(b)
}

fn checksum(data: &[u8; 512]) -> u64 {
    let mut h: u64 = 0x243f_6a88_85a3_08d3;
    let mut i = 0;
    while i < 512 {
        h = h
            .wrapping_add(read_u64(data, i) ^ 0x9e37_79b9_7f4a_7c15)
            .wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 30;
        i += 8;
    }
    h
}

fn build_data(buf: &mut [u8; 512]) {
    *buf = [0u8; 512];
    let mut i = 0;
    while i < 512 {
        write_u64(buf, i, PAYLOAD_SEED.wrapping_add(i as u64));
        i += 8;
    }
}

fn build_super(buf: &mut [u8; 512], crc: u64) {
    *buf = [0u8; 512];
    write_u64(buf, 0, MAGIC);
    write_u64(buf, 8, 1);
    write_u64(buf, 16, crc);
}

extern "C" fn offline_worker(_: usize, _: usize) -> ! {
    let mut sec = Sector([0u8; 512]);
    let r = k::blk_read(0, sec.0.as_mut_ptr() as usize);
    k::exit(if r.code == err::OFFLINE { 0 } else { 1 })
}

extern "C" fn buggy_writer(_: usize, _: usize) -> ! {
    let mut data = Sector([0u8; 512]);
    let mut sb = Sector([0u8; 512]);
    build_data(&mut data.0);
    let crc = checksum(&data.0);
    build_super(&mut sb.0, crc);
    k::blk_write(1, data.0.as_ptr() as usize).result().unwrap();
    k::blk_write(0, sb.0.as_ptr() as usize).result().unwrap();
    k::exit(0)
}

extern "C" fn fixed_writer(_: usize, _: usize) -> ! {
    let mut data = Sector([0u8; 512]);
    let mut sb = Sector([0u8; 512]);
    build_data(&mut data.0);
    let crc = checksum(&data.0);
    build_super(&mut sb.0, crc);
    k::blk_write(1, data.0.as_ptr() as usize).result().unwrap();
    k::blk_flush().result().unwrap();
    k::blk_write(0, sb.0.as_ptr() as usize).result().unwrap();
    k::blk_flush().result().unwrap();
    k::exit(0)
}

extern "C" fn recover(_: usize, _: usize) -> ! {
    let mut sb = Sector([0u8; 512]);
    let mut data = Sector([0u8; 512]);
    k::blk_read(0, sb.0.as_mut_ptr() as usize).result().unwrap();
    let magic = read_u64(&sb.0, 0);
    if magic == 0 {
        k::exit(0);
    }
    if magic != MAGIC {
        k::exit(2);
    }
    let expected = read_u64(&sb.0, 16);
    k::blk_read(1, data.0.as_mut_ptr() as usize)
        .result()
        .unwrap();
    if checksum(&data.0) != expected {
        k::exit(2);
    }
    k::exit(1)
}

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start(_: usize, _: usize, harts: usize) -> ! {
    let base = k::memory().a;
    if (k::info(1).c & k::feature::DISK) == 0 {
        assert_eq!(k::disk_info().a, 0);
        k::spawn(offline_worker, 0, 1, 0, false).result().unwrap();
        assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
        assert_eq!(k::task(1).c, 0);
        k::println!("DISK OFFLINE");
        k::exit(0);
    }

    // Phase 0: Check if a previous boot already committed our WAL to virtio-blk.
    k::spawn(recover, 0, 1, 0, false).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
    let initial_status = k::task(1).c;
    k::reset().result().unwrap();
    if initial_status == 1 {
        let info = k::disk_info().result().unwrap();
        k::println!(
            "CRASH REBOOT VERIFY PASS | lba0_magic=ok lba1_crc=ok plic_irqs={}",
            info.e
        );
        k::exit(0);
    }
    assert_eq!(initial_status, 0);

    // Phase 1: Buggy WAL (missing BLK_FLUSH between data and superblock).
    k::spawn(buggy_writer, 0, 5, 0, false).result().unwrap();
    k::spawn(recover, 0, 1, 0, true).result().unwrap();
    assert_eq!(k::finish(p::FIXED).a, stop::BLOCKED);
    let d1 = k::disk_info().result().unwrap();
    assert_eq!(d1.d, 2);
    assert_eq!(k::disk_pending(0).result().unwrap().a, 1);
    assert_eq!(k::disk_pending(1).result().unwrap().a, 0);
    let m1 = k::save().result().unwrap().a;
    let mut corrupt_mask = 0usize;
    for subset in 0..4usize {
        k::restore(m1, 0).result().unwrap();
        k::disk_crash(subset).result().unwrap();
        k::start(2).result().unwrap();
        assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
        if k::task(2).c == 2 {
            corrupt_mask |= 1 << subset;
        }
    }
    assert_eq!(corrupt_mask, 1 << 0b10);
    k::reset().result().unwrap();

    // Phase 2: Fixed WAL (BLK_FLUSH between LBA 1 and LBA 0, and after LBA 0).
    k::spawn(fixed_writer, 0, 5, 0, false).result().unwrap();
    k::spawn(recover, 0, 1, 0, true).result().unwrap();
    let mut fixed_corrupt = 0usize;
    let mut subsets_checked = 0usize;
    let mut last_mark;
    loop {
        let r = k::run(p::FIXED, e::BLK_WRITE, 1, k::ANY, 16, 0)
            .result()
            .unwrap();
        if r.a == stop::BLOCKED {
            break;
        }
        assert_eq!(r.a, stop::EVENT);
        let pending = k::disk_info().result().unwrap().d;
        last_mark = k::save().result().unwrap().a;
        for subset in 0..(1usize << pending) {
            k::restore(last_mark, 0).result().unwrap();
            k::disk_crash(subset).result().unwrap();
            k::start(2).result().unwrap();
            assert_eq!(k::finish(p::FIXED).a, stop::FINISHED);
            subsets_checked += 1;
            if k::task(2).c == 2 {
                fixed_corrupt += 1;
            }
        }
        k::restore(last_mark, 0).result().unwrap();
        k::discard(last_mark).result().unwrap();
    }
    assert_eq!(fixed_corrupt, 0);
    assert!(subsets_checked >= 4);

    // Phase 3: Commit persisted sectors to real virtio-blk hardware via PLIC.
    let committed = k::commit().result().unwrap();
    assert_eq!(committed.d, 2);
    let info = k::disk_info().result().unwrap();
    assert!(info.e > 0);
    assert!(info.f >= 1);
    assert_eq!(k::reset().a, base);

    k::println!(
        "CRASH PASS | buggy_corrupt={:#x} fixed_corrupt={} subsets_checked={} plic_irqs={} hw_flushes={} harts={}",
        corrupt_mask,
        fixed_corrupt,
        subsets_checked,
        info.e,
        info.f,
        harts
    );
    k::exit(0)
}

#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    k::println!("FAIL {}", p);
    k::exit(1)
}
