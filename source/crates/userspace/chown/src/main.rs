//! `chown` – change file owner and group.
//!
//! Usage: chown [OWNER][:GROUP] FILE

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use ulib::{chown, print, println};

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    ulib::print("panic: ");
    if let Some(loc) = info.location() {
        ulib::print(loc.file());
        ulib::print(":");
        ulib::print_u64(loc.line() as u64);
    }
    ulib::print("\n");
    ulib::exit(134);
}

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(_argc, _argv);
    if args.len() < 3 {
        println("usage: chown [OWNER][:GROUP] FILE");
        return 1;
    }
    let spec = &args[1];
    let file = &args[2];

    let (uid, gid) = parse_spec(spec);

    let rc = chown(file, uid, gid);
    if rc < 0 {
        println(&alloc::format!("chown: cannot change owner of '{}'", file));
        return 1;
    }
    0
}

fn parse_spec(spec: &str) -> (u32, u32) {
    if let Some((u, g)) = spec.split_once(':') {
        let uid = u.parse::<u32>().unwrap_or(0);
        let gid = g.parse::<u32>().unwrap_or(0);
        (uid, gid)
    } else {
        let uid = spec.parse::<u32>().unwrap_or(0);
        (uid, 0)
    }
}
