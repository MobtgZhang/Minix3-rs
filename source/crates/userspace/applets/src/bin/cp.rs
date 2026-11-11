//! cp – copy files (read/write loop through ulib).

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
    if args.len() < 3 {
        println!("usage: cp SRC DST");
        return 1;
    }
    let src = args[1].clone();
    let dst = args[2].clone();

    let sfd = ulib::open(&src, oflag::RDONLY);
    if sfd < 0 {
        println!("cp: cannot open {}", src);
        return 1;
    }
    let dfd = ulib::open(&dst, oflag::WRONLY | oflag::CREAT | oflag::TRUNC);
    if dfd < 0 {
        println!("cp: cannot create {}", dst);
        ulib::close(sfd);
        return 1;
    }
    let mut buf = [0u8; 512];
    loop {
        let n = ulib::read(sfd, &mut buf);
        if n <= 0 {
            break;
        }
        let mut off = 0usize;
        let bytes = n as usize;
        while off < bytes {
            let w = ulib::write(dfd, &buf[off..bytes]);
            if w <= 0 {
                println!("cp: write error");
                ulib::close(sfd);
                ulib::close(dfd);
                return 1;
            }
            off += w as usize;
        }
    }
    ulib::close(sfd);
    ulib::close(dfd);
    0
}
