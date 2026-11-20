//! `sync` – flush filesystem buffers

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    ulib::exit(134)
}

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    ulib::write(2, b"sync: persistent filesystem sync is not implemented\n");
    1
}
