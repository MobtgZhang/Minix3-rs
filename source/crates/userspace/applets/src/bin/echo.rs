//! echo – write arguments to stdout.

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

// use alloc::string::String;
use ulib::println;

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    let mut newline = true;
    let mut start = 1;
    if args.len() > 1 && args[1] == "-n" {
        newline = false;
        start = 2;
    }
    let msg = args[start..].join(" ");
    if newline {
        println(&msg);
    } else {
        ulib::print(&msg);
    }
    0
}
