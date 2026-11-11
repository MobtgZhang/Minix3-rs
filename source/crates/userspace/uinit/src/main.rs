//! uinit – the first ring-3 process (PID slot 2).
//!
//! The kernel execve()s this image at boot. It starts the shell and
//! reaps/resurrects it forever (a classic init).

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate ulib;

use ulib::{execve, fork, print, println, wait, wait_status};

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

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    println!("uinit: Minix3-Rust userspace starting");

    loop {
        let pid = fork();
        if pid < 0 {
            print("uinit: fork failed\n");
            ulib::sleep(2);
            continue;
        }
        if pid == 0 {
            // Child: become the shell.
            let path = b"/sbin/ush\0";
            let argv = [path.as_ptr()];
            let r = execve("/sbin/ush", &argv);
            // execve only returns on failure.
            print("uinit: exec /sbin/ush failed (");
            ulib::print_i64(r);
            println(")");
            ulib::exit(127);
        }
        // Parent: wait for the shell; respawn on exit.
        let r = wait();
        let (wpid, code) = wait_status(r);
        print("uinit: shell pid ");
        ulib::print_i64(wpid);
        print(" exited with status ");
        ulib::print_i64(code as i64);
        println("; restarting");
    }
}
