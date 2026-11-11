//! Kernel console keyboard input.
//!
//! The PS/2 keyboard interrupt (IRQ1) is handled here until the user-mode
//! `input` driver stack is fully brought up: the kernel reads the
//! scancode from port 0x60, translates it (scancode set 1) and echoes
//! the character to the framebuffer console with a small interactive
//! line shell (`help`, `uname`, `uptime`, `clear`, `reboot`, ...).
//!
//! This mirrors what other kernels do with an "early console": it makes
//! the machine interactive on the visible display even before the
//! userspace service tree is running.



use crate::fbcon;

const PS2_DATA_PORT: u16 = 0x60;
const PS2_STATUS_PORT: u16 = 0x64;

/// Read a byte from an I/O port (local helper, like kernel/debug.rs).
#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        core::arch::asm!(
            "inb %dx, %al",
            out("al") value,
            in("dx") port,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
    value
}

/// Write a byte to an I/O port.
#[inline(always)]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
        core::arch::asm!(
            "outb %al, %dx",
            in("dx") port,
            in("al") value,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
}

/// Line buffer for the console shell.
const LINE_MAX: usize = 120;
static mut LINE_LEN: usize = 0;
static mut LINE_BUF: [u8; LINE_MAX] = [0; LINE_MAX];
static mut SHIFT: bool = false;

/// Scancode set 1 → ASCII (make codes). Index = scancode (0x00-0x63).
const MAP: [u8; 100] = [
    0,   0x1B, b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', // 0x00-0x09
    b'9', b'0', b'-', b'=', 0x08, b'\t', b'q', b'w', b'e', b'r', // 0x0A-0x13
    b't', b'y', b'u', b'i', b'o', b'p', b'[', b']', b'\n', 0,   // 0x14-0x1D
    b'a', b's', b'd', b'f', b'g', b'h', b'j', b'k', b'l', b';', // 0x1E-0x27
    b'\'', b'`', 0, b'\\', b'z', b'x', b'c', b'v', b'b', b'n',  // 0x28-0x31
    b'm', b',', b'.', b'/', 0, b'*', 0, b' ', 0, 0,             // 0x32-0x3B
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,                               // 0x3C-0x45
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,                               // 0x46-0x4F
    0, 0, 0, 0, 0,                                              // 0x50-0x54
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,                               // 0x55-0x5E
    0, 0, 0, 0, 0,                                              // 0x5F-0x63
];

/// Shifted variants for the symbol rows.
const SHIFT_MAP: [u8; 100] = [
    0, 0x1B, b'!', b'@', b'#', b'$', b'%', b'^', b'&', b'*',
    b'(', b')', b'_', b'+', 0x08, b'\t', b'Q', b'W', b'E', b'R',
    b'T', b'Y', b'U', b'I', b'O', b'P', b'{', b'}', b'\n', 0,
    b'A', b'S', b'D', b'F', b'G', b'H', b'J', b'K', b'L', b':',
    b'"', b'~', 0, b'|', b'Z', b'X', b'C', b'V', b'B', b'N',
    b'M', b'<', b'>', b'?', 0, 0, 0, b' ', 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0,
];

/// Print the shell banner and first prompt.
pub fn init() {
    if !fbcon::available() {
        return;
    }
    fbcon::write_str("\n");
    fbcon::write_str("Minix3-Rust kernel console — type 'help' for commands\n");
    prompt();
}

fn prompt() {
    fbcon::write_str("minix> ");
}

/// Called from the IRQ1 handler with a raw scancode.
pub fn key(scancode: u8) {
    // Break (release) codes clear modifier state; nothing else.
    if scancode & 0x80 != 0 {
        let make = scancode & 0x7F;
        if make == 0x2A || make == 0x36 {
            unsafe { SHIFT = false };
        }
        return;
    }
    // Extended (0xE0-prefixed) sequences: ignore the prefix byte.
    if scancode == 0xE0 {
        return;
    }
    // Modifier make codes.
    if scancode == 0x2A || scancode == 0x36 {
        unsafe { SHIFT = true };
        return;
    }

    let ch = match translate_char(scancode) {
        Some(c) => c,
        None => return,
    };
    match ch {
        0 => return,
        b'\n' => {
            fbcon::putc(b'\n');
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
                fbcon::putc(0x08);
                fbcon::putc(b' ');
                fbcon::putc(0x08);
            }
        }
        b'\t' => {
            let len = unsafe { LINE_LEN };
            if len < LINE_MAX - 4 {
                unsafe {
                    LINE_BUF[len] = b' ';
                    LINE_LEN = len + 1;
                }
                fbcon::putc(b' ');
            }
        }
        _ => {
            let len = unsafe { LINE_LEN };
            if len < LINE_MAX - 1 {
                unsafe {
                    LINE_BUF[len] = ch;
                    LINE_LEN = len + 1;
                }
                fbcon::putc(ch);
            }
        }
    }
}

/// Translate a make scancode into a character, updating shift state.
/// `None` for non-character keys (F-keys, arrows, ...) and break codes.
/// Shared by the kernel console (`key`) and the user-mode input path
/// (`fault::keyboard_irq_hook` → `usys::console_input`).
pub fn translate_char(scancode: u8) -> Option<u8> {
    // Break (release) codes clear modifier state.
    if scancode & 0x80 != 0 {
        let make = scancode & 0x7F;
        if make == 0x2A || make == 0x36 {
            unsafe { SHIFT = false };
        }
        return None;
    }
    // Extended (0xE0-prefixed) sequences: ignore the prefix byte.
    if scancode == 0xE0 {
        return None;
    }
    // Modifier make codes.
    if scancode == 0x2A || scancode == 0x36 {
        unsafe { SHIFT = true };
        return None;
    }
    let shift = unsafe { SHIFT };
    let idx = scancode as usize;
    if idx >= 100 {
        return None;
    }
    let ch = if shift { SHIFT_MAP[idx] } else { MAP[idx] };
    if ch == 0 {
        None
    } else {
        Some(ch)
    }
}

/// Read the pending scancode from the PS/2 controller (IRQ1 context).
pub fn read_scancode() -> Option<u8> {
    // SAFETY: port I/O in interrupt context; the controller guarantees
    // an output-buffer byte when IRQ1 fired.
    let status = unsafe { inb(PS2_STATUS_PORT) };
    if status & 0x01 != 0 {
        Some(unsafe { inb(PS2_DATA_PORT) })
    } else {
        None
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
            fbcon::write_str(
                "commands: help, uname, uptime, clear, echo <text>, reboot\n",
            );
        }
        Some("uname") => {
            fbcon::write_str("Minix3-Rust x86_64 (UEFI boot, microkernel)\n");
        }
        Some("uptime") => {
            let ticks = crate::intr::tick_count();
            fbcon::write_str("up ");
            print_u64(ticks);
            fbcon::write_str(" timer ticks\n");
        }
        Some("clear") => {
            crate::fbcon::clear();
        }
        Some("echo") => {
            fbcon::write_str(line.strip_prefix("echo").unwrap_or("").trim_start());
            fbcon::putc(b'\n');
        }
        Some("reboot") => {
            fbcon::write_str("rebooting...\n");
            // SAFETY: 8042 pulse-reset; QEMU honors this.
            unsafe { outb(0x64, 0xFE) };
            loop {
                #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
                #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
                #[cfg(target_arch = "aarch64")]
                unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
                #[cfg(target_arch = "riscv64")]
                unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
                #[cfg(target_arch = "loongarch64")]
                unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
            }
        }
        Some(cmd) => {
            fbcon::write_str("unknown command '");
            fbcon::write_str(cmd);
            fbcon::write_str("', try 'help'\n");
        }
    }
}

/// Decimal u64 printer for the no-alloc console.
fn print_u64(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if v == 0 {
        fbcon::putc(b'0');
        return;
    }
    while v > 0 && i > 0 {
        buf[i - 1] = b'0' + (v % 10) as u8;
        v /= 10;
        i -= 1;
    }
    // SAFETY-free: the slice bounds are derived from the buffer length.
    let s = core::str::from_utf8(&buf[i..]).unwrap_or("");
    fbcon::write_str(s);
}
