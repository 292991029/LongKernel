//! Machine-level witnesses reused by the two merge modes.
use super::*;
pub extern "C" fn publish(which: usize, _: usize) -> ! {
    let flag = k::SHARED + 4 * which;
    put(16 + 8 * which, if which == 0 { 10 } else { 32 });
    unsafe {
        core::arch::asm!("amoswap.w.rl zero, {val}, ({ptr})",ptr=in(reg)flag,val=in(reg)1usize,options(nostack));
    }
    k::exit(which)
}
pub extern "C" fn read(acquire: usize, _: usize) -> ! {
    let mut result = 0usize;
    for i in 0..2 {
        if acquire != 0 {
            let v: usize;
            unsafe {
                core::arch::asm!("lr.w.aq {v}, ({ptr})",ptr=in(reg)(k::SHARED+i*4),v=out(reg)v,options(nostack));
            }
            if v != 1 {
                k::exit(102);
            }
        }
        result += get(16 + i * 8) as usize;
    }
    k::exit(result)
}
pub extern "C" fn wide(_: usize, _: usize) -> ! {
    unsafe {
        core::arch::asm!("sd {v},0({ptr})",v=in(reg)0x0807_0605_0403_0201usize,ptr=in(reg)(k::SHARED+4093),options(nostack));
    }
    k::exit(10)
}
pub extern "C" fn byte(offset: usize, _: usize) -> ! {
    put(offset, 42);
    k::exit(offset)
}
pub extern "C" fn verify(_: usize, _: usize) -> ! {
    for i in 0..8 {
        if get(4093 + i) != i as u8 + 1 {
            k::exit(200 + i);
        }
    }
    k::exit(get(4101) as usize)
}
