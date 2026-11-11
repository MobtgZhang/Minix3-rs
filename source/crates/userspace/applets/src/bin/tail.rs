//! tail – print the last N lines of a file (default 10).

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

use alloc::string::String;
use alloc::vec::Vec;
use ulib::{oflag, println};

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    let mut count: usize = 10;
    let mut files: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "-n" && i + 1 < args.len() {
            count = ulib::atoi(&args[i + 1]).unwrap_or(10).max(0) as usize;
            i += 2;
        } else {
            files.push(args[i].clone());
            i += 1;
        }
    }
    if files.is_empty() {
        println!("usage: tail [-n N] FILE");
        return 1;
    }

    let mut rc = 0;
    for f in &files {
        let fd = ulib::open(f, oflag::RDONLY);
        if fd < 0 {
            println!("tail: cannot open {}", f);
            rc = 1;
            continue;
        }
        // Rolling window of the last `count` complete lines.
        let cap = count.max(1);
        let mut window: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut buf = [0u8; 512];
        loop {
            let n = ulib::read(fd, &mut buf);
            if n <= 0 {
                break;
            }
            for &b in &buf[..n as usize] {
                if b == b'\n' {
                    if window.len() == cap {
                        window.remove(0);
                    }
                    window.push(core::mem::take(&mut cur));
                } else {
                    let mut ch = [0u8; 1];
                    ch[0] = b;
                    cur.push_str(core::str::from_utf8(&ch).unwrap_or("?"));
                }
            }
        }
        ulib::close(fd);
        // A trailing partial line still counts.
        if !cur.is_empty() {
            if window.len() == cap {
                window.remove(0);
            }
            window.push(cur);
        }
        for line in window {
            ulib::print(&line);
            ulib::print("\n");
        }
    }
    rc
}
