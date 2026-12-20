#![no_std]
#![no_main]

#[no_mangle]
#[link_section = ".text.entry"]
pub extern "C" fn _start() -> ! {
    let cap = lk::info(lk::ABI_MAJOR).result().unwrap();
    // This client only relies on base calls. A newer minor is compatible.
    assert_eq!(cap.a, lk::ABI_MAJOR);
    assert_ne!(cap.c & lk::feature::DISPATCH, 0);
    lk::println!(
        "external rust | abi={}.{} hz={} harts={} quantum={} features={:#x}",
        cap.a,
        cap.b,
        cap.d,
        cap.e,
        cap.f,
        cap.c
    );
    assert_eq!(lk::info(99).code, lk::err::VERSION);
    assert_eq!(lk::raw(0xaaaa, [0; 6]).code, lk::err::NOSYS);
    lk::println!("HELLO PASS");
    lk::exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    lk::exit(1)
}
