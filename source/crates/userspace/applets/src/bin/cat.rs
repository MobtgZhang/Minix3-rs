//! cat – concatenate files to stdout.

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
    if args.len() < 2 {
        println!("usage: cat FILE...");
        return 1;
    }
    for f in &args[1..] {
        let fd = ulib::open(f, ulib::oflag::RDONLY);
        if fd < 0 {
            println!("cat: cannot open {}", f);
            return 1;
        }
        let mut buf = [0u8; 512];
        loop {
            let n = ulib::read(fd, &mut buf);
            if n <= 0 {
                break;
            }
            ulib::write(1, &buf[..n as usize]);
        }
        ulib::close(fd);
    }
    0
}
