//! kill – terminate a process by pid (slot) or by name (via psinfo).

#![no_std]
#![no_main]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;
extern crate ulib;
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

use alloc::string::String;
use alloc::vec::Vec;
use ulib::{println, PSINFO_REC};

/// Read the process table: (pid, name) pairs.
fn procs() -> Vec<(u64, String)> {
    let mut buf = [0u8; PSINFO_REC * 32];
    let n = ulib::psinfo(&mut buf);
    let mut out = Vec::new();
    for i in 0..n {
        let rec = &buf[i * PSINFO_REC..(i + 1) * PSINFO_REC];
        let pid = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]) as u64;
        let name_bytes = &rec[8..24];
        let end = name_bytes.iter().position(|b| *b == 0).unwrap_or(16);
        out.push((pid, alloc::string::String::from_utf8_lossy(&name_bytes[..end]).into_owned()));
    }
    out
}

#[no_mangle]
pub extern "C" fn main(argc: usize, argv: *const *const u8) -> i32 {
    let args = ulib::argv_strs(argc, argv);
    if args.len() < 2 {
        println!("usage: kill PID|NAME...");
        return 1;
    }
    let table = procs();
    let mut rc = 0;
    for arg in &args[1..] {
        // Numeric pid, or name lookup.
        let pid = match ulib::atoi(arg) {
            Some(p) => p as u64,
            None => match table.iter().find(|(_, n)| n == arg) {
                Some((p, _)) => *p,
                None => {
                    println!("kill: no such process: ");
                    println(arg);
                    rc = 1;
                    continue;
                }
            },
        };
        if ulib::kill(pid) < 0 {
            println!("kill: cannot kill pid ");
            ulib::print_u64(pid);
            rc = 1;
        }
    }
    rc
}
