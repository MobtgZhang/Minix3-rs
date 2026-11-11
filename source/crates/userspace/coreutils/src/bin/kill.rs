//! `kill` – send a signal to a process.
//!
//! Parses: `kill -SIG PID` or `kill PID`
//! Calls PM_KILL to deliver a signal to the target process.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use common::message::callnr;
use common::{Endpoint, RawMessage};

const PM: Endpoint = Endpoint::new(0x12);
const TTY: Endpoint = Endpoint::new(0x32);

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 0);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = libsys::ipc::sendrec(TTY, &mut m);
}

fn write_str(s: &str) {
    for byte in s.bytes() {
        write_byte(byte);
    }
}

fn print_dec(mut n: i32) {
    if n < 0 {
        write_byte(b'-');
        n = -n;
    }
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 12];
    let mut i = 0;
    let mut val = n as u32;
    while val > 0 {
        buf[i] = b'0' + (val % 10) as u8;
        val /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

/// Well-known signal numbers.
fn signal_number(sig_bytes: &[u8]) -> Option<u32> {
    let s = core::str::from_utf8(sig_bytes).ok()?;
    match s {
        "HUP"  | "SIGHUP"  => Some(1),
        "INT"  | "SIGINT"  => Some(2),
        "QUIT" | "SIGQUIT" => Some(3),
        "KILL" | "SIGKILL" => Some(9),
        "TERM" | "SIGTERM" => Some(15),
        "STOP" | "SIGSTOP" => Some(19),
        "CONT" | "SIGCONT" => Some(18),
        "USR1" | "SIGUSR1" => Some(10),
        "USR2" | "SIGUSR2" => Some(12),
        "CHLD" | "SIGCHLD" => Some(17),
        "ALRM" | "SIGALRM" => Some(14),
        _ => None,
    }
}

/// Parse a decimal integer from a byte slice.
fn parse_u32(buf: &[u8]) -> Option<u32> {
    let mut val: u32 = 0;
    for &b in buf {
        if b < b'0' || b > b'9' {
            return None;
        }
        val = val.wrapping_mul(10).wrapping_add((b - b'0') as u32);
    }
    Some(val)
}

/// Parse kill arguments from payload.
fn parse_args(payload: &[u8]) -> Option<(u32, u32)> {
    let mut pid: u32 = 0;
    let mut sig: u32 = 15; // default: SIGTERM

    let mut i = 0;
    while i < payload.len() {
        // Skip whitespace.
        while i < payload.len()
            && (payload[i] == b' ' || payload[i] == b'\t' || payload[i] == b'\r' || payload[i] == b'\n')
        {
            i += 1;
        }
        if i >= payload.len() {
            break;
        }

        let start = i;
        while i < payload.len()
            && payload[i] != b' ' && payload[i] != b'\t'
            && payload[i] != b'\r' && payload[i] != b'\n'
        {
            i += 1;
        }
        let arg = &payload[start..i];

        if arg.is_empty() {
            continue;
        }

        if arg[0] == b'-' && arg.len() > 1 {
            // Signal option.
            let sig_str = if arg[1] == b's' && arg.len() > 2 {
                // `-s SIGNAME`
                &arg[2..]
            } else {
                // `-SIGNAME` or `-N`
                let stripped = &arg[1..];
                // Strip "SIG" prefix.
                if stripped.len() >= 3
                    && stripped[0] == b'S'
                    && stripped[1] == b'I'
                    && stripped[2] == b'G'
                {
                    &stripped[3..]
                } else {
                    stripped
                };
                stripped
            };
            if let Some(n) = signal_number(sig_str) {
                sig = n;
            } else if let Some(n) = parse_u32(sig_str) {
                sig = n;
            }
        } else {
            // PID.
            if let Some(n) = parse_u32(arg) {
                pid = n;
            }
        }
    }

    if pid > 0 {
        Some((pid, sig))
    } else {
        None
    }
}

/// Call PM_KILL with the given PID and signal.
fn pm_kill(pid: u32, sig: u32) -> i32 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(callnr::PM_KILL);
    msg.set_u32(4, pid);
    msg.set_u32(8, sig);
    if libsys::ipc::sendrec(PM, &mut msg).is_err() {
        return -5; // EIO
    }
    msg.get_u32(4) as i32
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut payload = [0u8; 64];
    let mut msg = RawMessage::zeroed();
    unsafe { msg.read_bytes(0, &mut payload); }

    match parse_args(&payload) {
        Some((pid, sig)) => {
            let err = pm_kill(pid, sig);
            if err < 0 {
                write_str("kill: failed to send signal to ");
                print_dec(pid as i32);
                write_str(" (err=");
                print_dec(err);
                write_str(")\n");
            }
        }
        None => {
            write_str("usage: kill [-s SIGNAL] PID\n");
            write_str("       kill PID         (sends SIGTERM)\n");
        }
    }

    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}
