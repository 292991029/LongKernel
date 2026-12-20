//! Walk the flattened device tree supplied in a1 by the virt reset ROM.
//! All cells in the DTB, including 64-bit addresses, are big endian.
use crate::memory::{Image, PAGE};

pub struct BoardInfo {
    pub application: Image,
    pub application_bytes: usize,
    pub harts: usize,
    pub timebase: usize,
    pub bytes: usize,
    #[allow(dead_code)]
    pub plic_base: usize,
    #[allow(dead_code)]
    pub virtio_slots: [(usize, usize); 8],
    #[allow(dead_code)]
    pub virtio_count: usize,
}

fn word(b: &[u8], i: usize) -> usize {
    u32::from_be_bytes(b[i..i + 4].try_into().unwrap()) as usize
}

fn cstr(b: &[u8]) -> &[u8] {
    b.split(|x| *x == 0).next().unwrap_or_default()
}

fn cell(b: &[u8]) -> usize {
    b.iter().fold(0, |acc, x| (acc << 8) | *x as usize)
}

/// # Safety
/// The reset ROM must supply a readable flattened tree that remains in RAM.
pub unsafe fn board(addr: usize) -> BoardInfo {
    let header = core::slice::from_raw_parts(addr as *const u8, 40);
    let b = core::slice::from_raw_parts(addr as *const u8, word(header, 4));
    let mut cursor = word(b, 8);
    let names = word(b, 12);
    let (mut start, mut end, mut hz, mut size) = (0, 0, 0, 0);
    let mut plic_base = 0x0c00_0000;
    let mut virtio_slots = [(0usize, 0usize); 8];
    let mut virtio_count = 0usize;
    let mut cur_virtio_reg = 0usize;
    let mut cur_virtio_irq = 0usize;
    let mut in_virtio = false;
    let mut node = &b[..0];
    let mut harts = 0;
    loop {
        let tag = word(b, cursor);
        cursor += 4;
        match tag {
            1 => {
                node = cstr(&b[cursor..]);
                if node.starts_with(b"cpu@") {
                    harts += 1;
                }
                if node.starts_with(b"virtio_mmio@") {
                    in_virtio = true;
                    cur_virtio_reg = 0;
                    cur_virtio_irq = 0;
                }
                cursor = (cursor + node.len() + 4) & !3;
            }
            2 => {
                if in_virtio {
                    if cur_virtio_reg != 0 && cur_virtio_irq != 0 && virtio_count < 8 {
                        virtio_slots[virtio_count] = (cur_virtio_reg, cur_virtio_irq);
                        virtio_count += 1;
                    }
                    in_virtio = false;
                }
                node = &b[..0];
            }
            3 => {
                let n = word(b, cursor);
                let key = cstr(&b[names + word(b, cursor + 4)..]);
                let val = &b[cursor + 8..cursor + 8 + n];
                match (node, key) {
                    (b"chosen", b"linux,initrd-start") => start = cell(val),
                    (b"chosen", b"linux,initrd-end") => end = cell(val),
                    (b"cpus", b"timebase-frequency") => hz = cell(val),
                    (b"memory@80000000", b"reg") => size = cell(&val[8..]),
                    (n, b"reg") if n.starts_with(b"plic@") && val.len() >= 8 => {
                        plic_base = cell(&val[..8]);
                    }
                    (n, b"reg") if n.starts_with(b"virtio_mmio@") && val.len() >= 8 => {
                        cur_virtio_reg = cell(&val[..8]);
                    }
                    (n, b"interrupts") if n.starts_with(b"virtio_mmio@") && val.len() >= 4 => {
                        cur_virtio_irq = cell(&val[..4]);
                    }
                    _ => {}
                }
                cursor = (cursor + 8 + n + 3) & !3;
            }
            4 => {}
            _ => break,
        }
    }
    BoardInfo {
        application_bytes: end - start,
        harts,
        application: Image {
            base: start,
            pages: (end - start).div_ceil(PAGE),
        },
        timebase: hz,
        bytes: size,
        plic_base,
        virtio_slots,
        virtio_count,
    }
}
