//! touch – create an empty file or update its (conceptual) mtime.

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

use ulib::{oflag, println};

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    if args.len() < 2 {
        println!("usage: touch FILE...");
        return 1;
    }
    let mut rc = 0;
    for f in &args[1..] {
        // Open for writing without TRUNC: creates when missing, keeps
        // existing contents otherwise.
        let fd = ulib::open(f, oflag::WRONLY | oflag::CREAT);
        if fd < 0 {
            println!("touch: cannot touch {}", f);
            rc = 1;
            continue;
        }
        ulib::close(fd);
    }
    rc
}
