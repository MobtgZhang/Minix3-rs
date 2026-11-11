//! ln – create a link to a file (materialised as a copy in the RAM fs).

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
    if args.len() < 3 {
        println!("usage: ln SRC DST");
        return 1;
    }
    let src = args[1].clone();
    let dst = args[2].clone();
    if ulib::link(&src, &dst) < 0 {
        println!("ln: cannot link {} to {}", src, dst);
        return 1;
    }
    0
}
