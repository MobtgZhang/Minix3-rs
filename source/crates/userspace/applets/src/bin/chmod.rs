//! chmod – change file permission bits (octal mode).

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
        println!("usage: chmod OCTAL FILE");
        return 1;
    }
    let mode = match u32::from_str_radix(&args[1], 8) {
        Ok(m) => m,
        Err(_) => {
            println!("chmod: invalid mode {}", args[1]);
            return 1;
        }
    };
    let mut rc = 0;
    for f in &args[2..] {
        if ulib::chmod(f, mode) < 0 {
            println!("chmod: cannot chmod {}", f);
            rc = 1;
        }
    }
    rc
}
