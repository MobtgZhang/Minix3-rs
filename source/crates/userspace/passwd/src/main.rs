//! `passwd` – change user password.
//!
//! Usage: passwd [username]   (defaults to the current user)

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use alloc::vec::Vec;
use ulib::{geteuid, getpwnam, open, oflag, print, println, read_line, write, close};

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
    // Target user: argument, else the current user.
    let target: alloc::string::String = if _argc > 1 {
        // argv strings are NUL-terminated; ulib::argv_strs would parse them,
        // but here we keep it simple: the first argument (if any) is the name.
        let argv_strs = ulib::argv_strs(_argc, _argv);
        argv_strs.get(1).cloned().unwrap_or_else(|| current_name())
    } else {
        current_name()
    };

    let Some((_uid, _gid, name, _home, _shell)) = getpwnam(&target) else {
        println(&alloc::format!("passwd: no such user: {}", target));
        return 1;
    };

    let me = geteuid();
    if me != 0 && name != current_name() {
        println("passwd: permission denied");
        return 1;
    }

    print("New password: ");
    let p1 = read_line(false);
    print("\nRetype new password: ");
    let p2 = read_line(false);
    print("\n");
    if p1.trim() != p2.trim() {
        println("passwd: passwords do not match");
        return 1;
    }
    if p1.trim().is_empty() {
        println("passwd: empty password not allowed");
        return 1;
    }

    update_shadow(&name, p1.trim());
    println(&alloc::format!("passwd: password updated for {}", name));
    0
}

/// Login name of the current euid (from /etc/passwd).
fn current_name() -> alloc::string::String {
    let euid = geteuid();
    ulib::getpwuid(euid).unwrap_or_else(|| alloc::format!("uid-{}", euid))
}

/// Rewrite `/etc/shadow`, replacing the password field for `name`.
fn update_shadow(name: &str, password: &str) {
    let fd = open("/etc/shadow", oflag::RDONLY);
    let mut text = if fd >= 0 {
        let mut out = alloc::vec::Vec::new();
        let mut tmp = [0u8; 256];
        loop {
            let n = ulib::read(fd, &mut tmp);
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&tmp[..n as usize]);
        }
        close(fd);
        alloc::string::String::from_utf8_lossy(&out).into_owned()
    } else {
        alloc::string::String::new()
    };

    let mut new_lines = alloc::vec::Vec::new();
    let mut updated = false;
    for line in text.lines() {
        let mut fields = line.split(':');
        let n = fields.next().unwrap_or("");
        if n == name {
            let mut parts: Vec<&str> = line.split(':').collect();
            if parts.len() > 1 {
                parts[1] = password;
            }
            new_lines.push(parts.join(":"));
            updated = true;
        } else {
            new_lines.push(alloc::string::String::from(line));
        }
    }
    if !updated {
        new_lines.push(alloc::format!("{}:{}:0:0:99999:7:::", name, password));
    }

    let mut out = alloc::string::String::new();
    for (i, l) in new_lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(l);
    }
    out.push('\n');

    let fd = open("/etc/shadow", oflag::WRONLY | oflag::CREAT | oflag::TRUNC);
    if fd >= 0 {
        write(fd, out.as_bytes());
        close(fd);
    } else {
        println("passwd: cannot write /etc/shadow");
    }
}
