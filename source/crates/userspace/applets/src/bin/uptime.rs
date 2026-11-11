//! uptime – seconds since boot (100 Hz ticks).

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    ulib::print("panic: ");
    if let Some(loc) = info.location() {
        ulib::print(loc.file());
        ulib::print(":");
        ulib::print_u64(loc.line() as u64);
    }
    ulib::print("\n");
    ulib::exit(134);
}


use ulib::{print, println, print_u64};

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    let ticks = ulib::uptime();
    print("up ");
    print_u64(ticks / 100);
    print(" s (");
    print_u64(ticks);
    println(" ticks)");
    0
}
