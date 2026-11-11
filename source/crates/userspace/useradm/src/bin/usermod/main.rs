//! `usermod` – modify a user account (minimal).
//!
//! Usage: usermod -s SHELL USERNAME      (change login shell)
//!        usermod -l NEWNAME USERNAME    (rename login name)

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use alloc::vec::Vec;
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
    if args.len() < 3 {
        println("usage: usermod -s SHELL USERNAME   (or -l NEWNAME USERNAME)");
        return 1;
    }
    let mut target: Option<&str> = None;
    let mut new_shell: Option<alloc::string::String> = None;
    let mut new_name: Option<alloc::string::String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-s" => {
                i += 1;
                if i < args.len() {
                    new_shell = Some(alloc::string::String::from(args[i].as_str()));
                }
            }
            "-l" => {
                i += 1;
                if i < args.len() {
                    new_name = Some(alloc::string::String::from(args[i].as_str()));
                }
            }
            a => target = Some(a),
        }
        i += 1;
    }
    let Some(target) = target else {
        println("usermod: missing USERNAME");
        return 1;
    };
    if new_shell.is_none() && new_name.is_none() {
        println("usermod: nothing to change");
        return 1;
    }

    let text = read_file("/etc/passwd");
    let mut out = alloc::string::String::new();
    let mut first = true;
    let mut modified = false;
    for line in text.lines() {
        let mut fields: Vec<&str> = line.split(':').collect();
        if fields.first() == Some(&target) {
            if let Some(s) = &new_shell {
                if fields.len() > 6 {
                    fields[6] = s;
                } else {
                    fields.push(s);
                }
            }
            if let Some(n) = &new_name {
                fields[0] = n;
            }
            modified = true;
        }
        if !first {
            out.push('\n');
        }
        first = false;
        out.push_str(&fields.join(":"));
    }
    if !modified {
        println(&alloc::format!("usermod: no such user: {}", target));
        return 1;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    write_file("/etc/passwd", &out);
    println(&alloc::format!("usermod: user '{}' modified", target));
    0
}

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

fn write_file(path: &str, content: &alloc::string::String) {
    let fd = open(path, oflag::WRONLY | oflag::CREAT | oflag::TRUNC);
    if fd >= 0 {
        write(fd, content.as_bytes());
        close(fd);
    } else {
        println(&alloc::format!("usermod: cannot write {}", path));
    }
}
