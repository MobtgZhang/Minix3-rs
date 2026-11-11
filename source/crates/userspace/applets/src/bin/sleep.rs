//! sleep – suspend for N seconds.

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


use ulib::println;

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    let secs = args
        .get(1)
        .and_then(|s| ulib::atoi(s))
        .unwrap_or(1)
        .max(0) as u64;
    if secs > 3600 {
        println!("sleep: too long");
        return 1;
    }
    ulib::sleep(secs);
    0
}
