//! `useradd` – create a new user account.
//!
//! Usage: useradd [-m] [-s SHELL] USERNAME

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use ulib::{chown, close, mkdir, open, oflag, println, write};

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
    let mut home = false;
    let mut shell = alloc::string::String::from("/sbin/ush");
    let mut name: Option<alloc::string::String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-m" => home = true,
            "-s" => {
                i += 1;
                if i < args.len() {
                    shell = alloc::string::String::from(args[i].as_str());
                }
            }
            a if !a.starts_with('-') => name = Some(alloc::string::String::from(a)),
            _ => {}
        }
        i += 1;
    }
    let Some(name) = name else {
        println("usage: useradd [-m] [-s SHELL] USERNAME");
        return 1;
    };

    // Allocate a uid: at least 1000, one above the current maximum.
    let mut max_uid: u32 = 999;
    let data = ulib::read_passwd();
    let text = alloc::string::String::from_utf8_lossy(&data);
    for line in text.lines() {
        let mut fields = line.split(':');
        let _n = fields.next();
        let _p = fields.next();
        if let Some(u) = fields.next().and_then(|s| s.trim().parse::<u32>().ok()) {
            if u > max_uid {
                max_uid = u;
            }
        }
    }
    let uid = (max_uid + 1).max(1000);
    let gid = uid;

    // Append to /etc/passwd.
    let entry = alloc::format!(
        "{}:x:{}:{}:Minix user:/home/{}:{}\n",
        name, uid, gid, name, shell
    );
    append_passwd(&entry);

    // Append to /etc/shadow (password not set yet).
    let shadow_entry = alloc::format!("{}:*:0:0:99999:7:::\n", name);
    append_shadow(&shadow_entry);

    if home {
        let homedir = alloc::format!("/home/{}", name);
        if mkdir(&homedir) < 0 {
            println(&alloc::format!("useradd: cannot create {}", homedir));
        } else {
            let _ = chown(&homedir, uid, gid);
        }
    }

    println(&alloc::format!("useradd: user '{}' created (uid={}, gid={})", name, uid, gid));
    0
}

fn append_passwd(line: &str) {
    let fd = open("/etc/passwd", oflag::WRONLY | oflag::CREAT | oflag::APPEND);
    if fd >= 0 {
        write(fd, line.as_bytes());
        close(fd);
    } else {
        println("useradd: cannot open /etc/passwd");
    }
}

fn append_shadow(line: &str) {
    let fd = open("/etc/shadow", oflag::WRONLY | oflag::CREAT | oflag::APPEND);
    if fd >= 0 {
        write(fd, line.as_bytes());
        close(fd);
    } else {
        println("useradd: cannot open /etc/shadow");
    }
}
