//! ps – list processes (psinfo based).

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


use ulib::{print, println, print_u64};

const REC: usize = ulib::PSINFO_REC;

#[no_mangle]
pub extern "C" fn main(_argc: usize, _argv: *const *const u8) -> i32 {
    println!("PID  STATE  NAME              TICKS");
    let mut buf = [0u8; REC * 256];
    let n = ulib::psinfo(&mut buf);
    for i in 0..n {
        let r = &buf[i * REC..(i + 1) * REC];
        let pid = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
        let state = u32::from_le_bytes([r[4], r[5], r[6], r[7]]);
        let name = &r[8..24];
        let end = name.iter().position(|b| *b == 0).unwrap_or(16);
        let ticks = u64::from_le_bytes([
            r[24], r[25], r[26], r[27], r[28], r[29], r[30], r[31],
        ]);
        let state_s = match state {
            1 => "RUN ",
            2 => "READY",
            3 => "RBLK",
            4 => "SBLK",
            5 => "STOP",
            6 => "DEAD",
            _ => "??? ",
        };
        print_u64(pid as u64);
        print("  ");
        print(state_s);
        print("  ");
        // Pad the name to 16 chars.
        let nb = &name[..end];
        print(core::str::from_utf8(nb).unwrap_or("?"));
        for _ in end..16 {
            print(" ");
        }
        print("  ");
        print_u64(ticks);
        println("");
    }
    0
}
