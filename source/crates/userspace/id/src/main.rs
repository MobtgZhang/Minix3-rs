//! `id` – print user and group IDs.

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use ulib::{getegid, geteuid, getgid, getpwuid, getuid, print, println};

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

fn print_u32(n: u32) {
    if n == 0 {
        print("0");
        return;
    }
    let mut buf = [0u8; 10];
    let mut i = 0;
    let mut x = n;
    while x > 0 {
        buf[i] = b'0' + (x % 10) as u8;
        x /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        print(&core::str::from_utf8(&buf[i..i + 1]).unwrap_or(""));
    }
}

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    let uid = getuid();
    let euid = geteuid();
    let gid = getgid();
    let egid = getegid();
    let uname = getpwuid(euid).unwrap_or_else(|| alloc::format!("uid-{}", euid));
    let gname = getpwuid(egid).unwrap_or_else(|| alloc::format!("gid-{}", egid));
    print("uid=");
    print_u32(uid);
    print("(");
    print(&uname);
    print(") gid=");
    print_u32(gid);
    print("(");
    print(&gname);
    print(") euid=");
    print_u32(euid);
    print("(");
    print(&uname);
    print(") egid=");
    print_u32(egid);
    print("(");
    print(&gname);
    println(")");
    0
}
