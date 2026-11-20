//! Portable kernel console for non-x86 architectures.
//!
//! Mirrors the x86 `kconsole` shell (same scancode tables and command set)
//! but gets its keys from the virtio-input polling driver (`virtinput`)
//! instead of the PS/2 controller, and renders through the active GPU
//! console (`gpu`) instead of VGA text mode.

use crate::gpu;

/// Line buffer for the console shell.
const LINE_MAX: usize = 120;
static mut LINE_LEN: usize = 0;
static mut LINE_BUF: [u8; LINE_MAX] = [0; LINE_MAX];
/// Bring up the virtio-keyboard and print the shell banner + first prompt.
pub fn init() {
    crate::virtinput::init();
    if !gpu::available() {
        return;
    }
    gpu::write_str("\n");
    gpu::write_str("Minix3-Rust kernel console — type 'help' for commands\n");
    prompt();
}

fn prompt() {
    gpu::write_str("minix> ");
}

pub fn key_char(ch: u8) {
    match ch {
        0 => return,
        b'\n' => {
            gpu::putc(b'\n');
            // Copy the line out: taking a reference into a static mut is
            // unsound if any other context could write it (IRQ nesting).
            let mut buf = [0u8; LINE_MAX];
            let len = unsafe { LINE_LEN };
            unsafe {
                core::ptr::copy_nonoverlapping(
                    &raw const LINE_BUF as *const u8,
                    buf.as_mut_ptr(),
                    len,
                );
            }
            let line = &buf[..len];
            exec(line);
            prompt();
            unsafe { LINE_LEN = 0 };
        }
        0x08 => {
            let len = unsafe { LINE_LEN };
            if len > 0 {
                unsafe { LINE_LEN = len - 1 };
                // Echo BS, space, BS to erase the character.
                gpu::putc(0x08);
                gpu::putc(b' ');
                gpu::putc(0x08);
            }
        }
        b'\t' => {
            let len = unsafe { LINE_LEN };
            if len < LINE_MAX - 4 {
                unsafe {
                    LINE_BUF[len] = b' ';
                    LINE_LEN = len + 1;
                }
                gpu::putc(b' ');
            }
        }
        _ => {
            let len = unsafe { LINE_LEN };
            if len < LINE_MAX - 1 {
                unsafe {
                    LINE_BUF[len] = ch;
                    LINE_LEN = len + 1;
                }
                gpu::putc(ch);
            }
        }
    }
}

fn exec(line: &[u8]) {
    let line = match core::str::from_utf8(line) {
        Ok(s) => s.trim(),
        Err(_) => return,
    };
    let mut words = line.split_whitespace();
    match words.next() {
        None => {}
        Some("help") => {
            gpu::write_str("commands: help, uname, uptime, clear, echo <text>, reboot\n");
        }
        Some("uname") => {
            gpu::write_str("Minix3-Rust ");
            gpu::write_str(arch_name());
            gpu::write_str(" (UEFI boot, microkernel)\n");
        }
        Some("uptime") => {
            let ticks = crate::intr::tick_count();
            gpu::write_str("up ");
            print_u64(ticks);
            gpu::write_str(" timer ticks\n");
        }
        Some("clear") => {
            gpu::clear_screen();
        }
        Some("echo") => {
            gpu::write_str(line.strip_prefix("echo").unwrap_or("").trim_start());
            gpu::putc(b'\n');
        }
        Some("reboot") => {
            gpu::write_str("rebooting...\n");
            // QEMU's loongarch64/aarch64/riscv64 firmware has no standard
            // reset port wired for us; park with interrupts off.
            loop {
                core::hint::spin_loop();
            }
        }
        Some(cmd) => {
            gpu::write_str("unknown command '");
            gpu::write_str(cmd);
            gpu::write_str("', try 'help'\n");
        }
    }
}

fn arch_name() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "aarch64"
    }
    #[cfg(target_arch = "riscv64")]
    {
        "riscv64"
    }
    #[cfg(target_arch = "loongarch64")]
    {
        "loongarch64"
    }
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64"
    }
}

/// Decimal u64 printer for the no-alloc console.
fn print_u64(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if v == 0 {
        gpu::putc(b'0');
        return;
    }
    while v > 0 && i > 0 {
        buf[i - 1] = b'0' + (v % 10) as u8;
        v /= 10;
        i -= 1;
    }
    let s = core::str::from_utf8(&buf[i..]).unwrap_or("");
    gpu::write_str(s);
}
