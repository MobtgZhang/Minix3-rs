//! `ulogin` – Minix3 login prompt.
//!
//! Prompts for a user name and password, verifies them against
//! `/etc/passwd` + `/etc/shadow`, then switches to the matching uid/gid
//! and execs `/sbin/ush`.

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use alloc::vec::Vec;
use ulib::{check_password, getpwnam, print, println, read_line, setgid, setuid};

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
    loop {
        print("Minix3 login: ");
        let name = read_line(true);
        let name = name.trim();
        if name.is_empty() {
            continue;
        }

        print("Password: ");
        let password = read_line(false);
        let password = password.trim();
        print("\n");

        let Some((uid, gid, _name, _home, _shell)) = getpwnam(name) else {
            println("Login incorrect");
            continue;
        };

        if check_password(name, password) {
            // Switch to the target user, then start the shell.
            setgid(gid);
            setuid(uid);
            exec_shell();
        } else {
            println("Login incorrect");
        }
    }
}

fn exec_shell() -> ! {
    let path = "/sbin/ush";
    let mut strs: Vec<Vec<u8>> = Vec::new();
    strs.push(b"ush\0".to_vec());
    let mut ptrs: Vec<*const u8> = strs.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(core::ptr::null());
    let _ = ulib::execve(path, &ptrs);
    // execve failed.
    let _ = ulib::write(2, b"ulogin: exec failed\n");
    ulib::exit(127);
}
