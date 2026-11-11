//! `userdel` – delete a user account.
//!
//! Usage: userdel USERNAME

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use ulib::{close, open, oflag, println, read, write};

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
        println("usage: userdel USERNAME");
        return 1;
    }
    let target = &args[1];
    if target == "root" {
        println("userdel: cannot remove the root account");
        return 1;
    }

    let mut removed = false;
    rewrite_passwd(target, None, None, &mut removed);
    rewrite_shadow(target, &mut removed);

    if removed {
        println(&alloc::format!("userdel: user '{}' deleted", target));
    } else {
        println(&alloc::format!("userdel: no such user: {}", target));
        return 1;
    }
    0
}

/// Read a file fully into a String.
fn read_file(path: &str) -> alloc::string::String {
    let fd = open(path, oflag::RDONLY);
    if fd < 0 {
        return alloc::string::String::new();
    }
    let mut out = alloc::vec::Vec::new();
    let mut tmp = [0u8; 256];
    loop {
        let n = read(fd, &mut tmp);
        if n <= 0 {
            break;
        }
        out.extend_from_slice(&tmp[..n as usize]);
    }
    close(fd);
    alloc::string::String::from_utf8_lossy(&out).into_owned()
}

/// Rewrite a file, skipping any line whose first `:`-field equals `target`.
fn rewrite_file(path: &str, target: &str, removed: &mut bool) {
    let text = read_file(path);
    let mut out = alloc::string::String::new();
    let mut first = true;
    for line in text.lines() {
        let name = line.split(':').next().unwrap_or("");
        if name == target {
            *removed = true;
            continue;
        }
        if !first {
            out.push('\n');
        }
        first = false;
        out.push_str(line);
    }
    if !out.is_empty() {
        out.push('\n');
    }
    let fd = open(path, oflag::WRONLY | oflag::CREAT | oflag::TRUNC);
    if fd >= 0 {
        write(fd, out.as_bytes());
        close(fd);
    }
}

fn rewrite_passwd(target: &str, _new_name: Option<&str>, _new_shell: Option<&str>, removed: &mut bool) {
    rewrite_file("/etc/passwd", target, removed);
}

fn rewrite_shadow(target: &str, removed: &mut bool) {
    rewrite_file("/etc/shadow", target, removed);
}
