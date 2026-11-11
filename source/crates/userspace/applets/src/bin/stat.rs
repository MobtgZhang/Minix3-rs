//! stat – report file type, size and permission bits.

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
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    if args.len() < 2 {
        println!("usage: stat FILE...");
        return 1;
    }
    let mut rc = 0;
    for f in &args[1..] {
        match ulib::stat(f) {
            Some(st) => {
                print(f);
                print(": ");
                print(if st.is_dir { "directory" } else { "regular file" });
                print(", size=");
                print_u64(st.size);
                print(", mode=0o");
                // Octal mode without format! support.
                let mut m = st.mode;
                if m == 0 {
                    print("0");
                } else {
                    let mut digits = [0u8; 8];
                    let mut n = 0;
                    while m > 0 && n < 8 {
                        digits[n] = b'0' + (m % 8) as u8;
                        m /= 8;
                        n += 1;
                    }
                    let mut out = [0u8; 8];
                    for i in 0..n {
                        out[i] = digits[n - 1 - i];
                    }
                    print(core::str::from_utf8(&out[..n]).unwrap_or("0"));
                }
                println("");
            }
            None => {
                println("stat: cannot stat ");
                println(f);
                rc = 1;
            }
        }
    }
    rc
}
