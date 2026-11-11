//! Kernel log sink.
//!
//! Implements [`common::Sink`] by writing through `arch::console_putc`.
//! Installed via `common::set_sink` during `_start`. Every other crate
//! that does `common::info!(...)` ends up here.

use common::{Level, Sink};

pub struct KernelSink;

impl Sink for KernelSink {
    fn write(&self, level: Level, msg: &str) {
        // Serial only: the framebuffer console belongs to userland (the
        // shell and applets print there), so kernel logs must never mix
        // into user output on the VGA screen.
        arch::serial::write_str(level.as_str());
        arch::serial::write_str(": ");
        arch::serial::write_str(msg);
        arch::serial::write_str("\n");
    }
}

pub static KERNEL_SINK: KernelSink = KernelSink;

/// Install the kernel sink.
pub fn install() {
    common::set_sink(&KERNEL_SINK);
}

/// Direct write helpers used by the panic handler.
pub fn write_str(s: &str) {
    arch::serial::write_str(s);
    crate::fbcon::write_str(s);
}

pub fn write_byte(b: u8) { arch::console_putc(b); }

pub fn write_dec(mut n: u64) {
    if n == 0 {
        arch::console_putc(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = 0;
    while n > 0 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        arch::console_putc(buf[i]);
    }
}

pub fn write_hex(mut n: u64) {
    arch::console_putc(b'0');
    arch::console_putc(b'x');
    if n == 0 {
        arch::console_putc(b'0');
        return;
    }
    let mut buf = [0u8; 16];
    let mut i = 0;
    while n > 0 {
        let d = (n & 0xF) as u8;
        buf[i] = if d < 10 { b'0' + d } else { b'a' + d - 10 };
        n >>= 4;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        arch::console_putc(buf[i]);
    }
}

pub fn flush() {}
