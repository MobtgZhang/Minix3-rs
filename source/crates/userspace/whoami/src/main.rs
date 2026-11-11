//! `whoami` – print the effective user name.

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate ulib;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    ulib::print("panic: ");
    if let Some(loc) = info.location() {
        ulib::print(loc.file());
        ulib::print(":");
        ulib::print_u64(loc.line() as u64);
    }
    ulib::print("\n");
    ulib::exit(134);
}

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    0
}
