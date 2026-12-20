//! Larger independent prefix and continuation comparison from the workspace.
#![no_std]
#![no_main]
#[path = "../../native/probes/common/phases.rs"]
mod phases;
#[path = "../../native/probes/common/merge.rs"]
mod support;
use support::*;

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let (kept, mixed, empty) = phases::check(4096);
    k::println!(
        "SLICE PHASES PASS | cases=4096 kept={} mixed={} empty={} receipts=49152",
        kept,
        mixed,
        empty
    );
    k::exit(0)
}
