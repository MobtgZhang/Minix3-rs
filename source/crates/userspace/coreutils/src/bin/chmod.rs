//! chmod – change file permission bits.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    ulib::println("chmod: unexpected internal error");
    ulib::exit(134);
}

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    rapplets::chmod::run(&ulib::argv_strs(argc, argv))
}
