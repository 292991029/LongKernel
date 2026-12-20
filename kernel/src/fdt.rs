//! Walk the flattened device tree supplied in a1 by the virt reset ROM.
//! All cells in the DTB, including 64-bit addresses, are big endian.
use crate::memory::{Image, PAGE};

pub struct BoardInfo {
    pub application: Image,
    pub application_bytes: usize,
    pub harts: usize,
    pub timebase: usize,
    pub bytes: usize,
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
                cursor = (cursor + node.len() + 4) & !3;
            }
            2 => node = &b[..0],
            3 => {
                let n = word(b, cursor);
                let key = cstr(&b[names + word(b, cursor + 4)..]);
                let val = &b[cursor + 8..cursor + 8 + n];
                match (node, key) {
                    (b"chosen", b"linux,initrd-start") => start = cell(val),
                    (b"chosen", b"linux,initrd-end") => end = cell(val),
                    (b"cpus", b"timebase-frequency") => hz = cell(val),
                    (b"memory@80000000", b"reg") => size = cell(&val[8..]),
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
    }
}
