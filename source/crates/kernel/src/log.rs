//! Kernel log sink.
//!
//! Implements [`common::Sink`] by writing through `arch::console_putc`.
//! Installed via `common::set_sink` during `_start`. Every other crate
//! that does `common::info!(...)` ends up here.
//!
//! The serial line always receives every message (it is the development
//! channel). The *visible* consoles (VGA fbcon and the GPU console) honor
//! a runtime level: during boot everything is shown, and once ring-3 is
//! online the level drops to [`Level::Warn`] so kernel chatter never
//! interleaves with the interactive shell's output.

use common::{Level, Sink};

/// Maximum level mirrored to the visible consoles (fbcon + GPU).
/// Messages more verbose than this go to serial only.
static CONSOLE_LEVEL: core::sync::atomic::AtomicU8 =
    core::sync::atomic::AtomicU8::new(Level::Info as u8);

/// Change what the visible consoles mirror. `Level::Info` (the default)
/// shows everything; `Level::Warn` shows only warnings and errors, keeping
/// the interactive console readable.
pub fn set_console_level(level: Level) {
    CONSOLE_LEVEL.store(level as u8, core::sync::atomic::Ordering::Relaxed);
}

pub struct KernelSink;

impl Sink for KernelSink {
    fn write(&self, level: Level, msg: &str) {
        // Serial: the development channel — always every message.
        // Visible consoles (fbcon + GPU): honor the runtime level, so
        // after boot the interactive shell output is not interleaved
        // with kernel chatter.
        let to_console = (level as u8)
            <= CONSOLE_LEVEL.load(core::sync::atomic::Ordering::Relaxed);

        // Serial FIRST and unconditionally: it is the development channel,
        // and the visible-console writers below can themselves fault (e.g.
        // a GPU driver problem). Serial must never lose a message to a
        // faulting console path.
        arch::serial::write_str(level.as_str());
        arch::serial::write_str(": ");
        arch::serial::write_str(msg);
        arch::serial::write_str("\n");

        if to_console {
            // The visible console may be mid-line (a user-space prompt
            // was already echoed); start the message on a fresh line so
            // kernel output never glues itself onto user output.
            if !crate::fbcon::at_line_start() {
                crate::fbcon::write_str("\n");
            }
            crate::fbcon::write_str(level.as_str());
            crate::fbcon::write_str(": ");
            crate::fbcon::write_str(msg);
            crate::fbcon::write_str("\n");
            crate::gpu::try_log(Some(level.as_str()), msg);
        }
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
    crate::gpu::try_log(None, s);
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
