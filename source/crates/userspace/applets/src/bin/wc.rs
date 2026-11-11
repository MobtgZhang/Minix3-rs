//! wc – count lines, words and bytes.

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

use ulib::{oflag, print, println, print_u64};

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    if args.len() < 2 {
        println!("usage: wc FILE...");
        return 1;
    }
    let mut rc = 0;
    for f in &args[1..] {
        let fd = ulib::open(f, oflag::RDONLY);
        if fd < 0 {
            println!("wc: cannot open {}", f);
            rc = 1;
            continue;
        }
        let mut lines: u64 = 0;
        let mut words: u64 = 0;
        let mut bytes: u64 = 0;
        let mut in_word = false;
        let mut buf = [0u8; 512];
        loop {
            let n = ulib::read(fd, &mut buf);
            if n <= 0 {
                break;
            }
            bytes += n as u64;
            for &b in &buf[..n as usize] {
                if b == b'\n' {
                    lines += 1;
                }
                if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
                    in_word = false;
                } else if !in_word {
                    in_word = true;
                    words += 1;
                }
            }
        }
        ulib::close(fd);
        print_u64(lines);
        print(" ");
        print_u64(words);
        print(" ");
        print_u64(bytes);
        print(" ");
        println(f);
    }
    rc
}
