//! `su` – substitute user identity.
//!
//! Switch to another user (default: root) and start a shell. Root may
//! switch without a password; other users must supply the target user's
//! password. This implementation changes credentials in the current process
//! and execs the shell.

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;

use ulib::{check_password, geteuid, getpwnam, print, println, read_line, setgid, setuid};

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
    // Parse target user from arguments, default to "root".
    let argv_strs = ulib::argv_strs(_argc, _argv);
    let target: &str = argv_strs.get(1).map(|s| s.as_str()).unwrap_or("root");
    print(&alloc::format!("su: target={}\n", target));

    let Some((uid, gid, _name, _home, _shell)) = getpwnam(target) else {
        println(&alloc::format!("su: no such user: {}", target));
        return 1;
    };
    print(&alloc::format!("su: found user uid={} gid={}\n", uid, gid));

    // Root may switch without a password; non-root users must supply the target password.
    let me = geteuid();
    if me != 0 {
        print("Password: ");
        let password = read_line(false);
        let password = password.trim();
        print("\n");
        if !check_password(target, password) {
            println(&alloc::format!("su: authentication failure"));
            return 1;
        }
    }

    // Switch credentials to the target user.
    print(&alloc::format!("su: setgid({}) setuid({})\n", gid, uid));
    setgid(gid);
    setuid(uid);

    // Direct execve /sbin/ush to replace this process with the shell.
    print("su: exec /sbin/ush\n");
    let path: &[u8] = b"/sbin/ush\0";
    let arg0: &[u8] = b"ush\0";
    let mut cpath = [0u8; 256];
    let np = path.len().min(255);
    cpath[..np].copy_from_slice(&path[..np]);

    // Build argv pointer array on the stack: [ptr_to_arg0, 0, 0]
    let mut argv_ptrs: [*const u8; 3] = [arg0.as_ptr(), core::ptr::null(), core::ptr::null()];

    let ret: i64;
    unsafe {
        core::arch::asm!(
            "int 0x80",
            inlateout("rax") 7i64 => ret,
            in("rdi") cpath.as_ptr() as u64,
            in("rsi") argv_ptrs.as_ptr() as u64,
            in("rdx") 0u64,
            in("rcx") 0u64,
            in("r8") 0u64,
            in("r9") 0u64,
            options(nostack)
        );
    }

    // If we return here, execve failed.
    println(&alloc::format!("su: exec failed with return code {}", ret));
    ulib::exit(127);
}