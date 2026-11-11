//! `groupadd` – add a user group (minimal).
//!
//! Minix3 stores group ids inside `/etc/passwd` (each user's gid field),
//! so there is no separate `/etc/group`. Use `chown` to change a file's
//! gid and `usermod` to adjust a user's gid.

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use ulib::{println};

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
    if args.len() < 2 {
        println("usage: groupadd GROUP");
        return 1;
    }
    let group = &args[1];
    println(&alloc::format!(
        "groupadd: note: groups are embedded in /etc/passwd (gid field); \
         create the owning user with useradd, or chown files to gid of {}.",
        group
    ));
    0
}
