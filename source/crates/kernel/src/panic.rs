//! Kernel panic.

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

/// Reentrancy guard: a fault *inside* the panic path (e.g. the crash-dump
/// store touching an unmapped address) would otherwise panic again and
/// recurse forever, each level printing another dump. After the first
/// panic we only ever halt.
static PANICKING: AtomicBool = AtomicBool::new(false);

/// Stack buffer for rendering `PanicInfo::message()`. Format-args panics
/// (`panic!("x={} at {:#x}", ...)`) cannot be read back as a plain &str,
/// so they are rendered here once and shared with the crash dump.
struct FmtBuf {
    buf: [u8; 512],
    len: usize,
}

impl core::fmt::Write for FmtBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let b = s.as_bytes();
        let room = self.buf.len() - self.len;
        let n = b.len().min(room);
        self.buf[self.len..self.len + n].copy_from_slice(&b[..n]);
        self.len += n;
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // Recursive panic: the dump machinery itself faulted. Halt at once —
    // printing another dump would just fault again. This must run BEFORE
    // anything below (message rendering included) can fault.
    if PANICKING.swap(true, Ordering::Relaxed) {
        arch::halt();
    }

    // Get panic location and message
    let (file, line) = if let Some(loc) = info.location() {
        (loc.file(), loc.line())
    } else {
        ("<unknown>", 0)
    };

    // Render the message: literal panics pass through as-is; format-args
    // panics are rendered through the Display impl so the crash dump shows
    // the real coordinates instead of "<no message>".
    let mut fb = FmtBuf { buf: [0; 512], len: 0 };
    let rendered = match info.message().as_str() {
        Some(s) => {
            core::fmt::Write::write_str(&mut fb, s).is_ok()
        }
        None => core::fmt::write(
            &mut fb,
            core::format_args!("{}", info.message()),
        )
        .is_ok(),
    };
    let message = if rendered {
        match core::str::from_utf8(&fb.buf[..fb.len]) {
            Ok(s) => s,
            Err(_) => "<invalid utf8>",
        }
    } else {
        "<unformattable>"
    };

    // Flush the message straight to the serial console BEFORE the crash
    // dump: the dump machinery has been observed to fault mid-way on
    // non-x86 targets, and a second panic halts silently (reentrancy
    // guard) — the message would be lost entirely. Byte-at-a-time via
    // `write_byte` (serial only) so no GPU/fbcon state is touched.
    crate::log::write_byte(b'\r');
    crate::log::write_byte(b'\n');
    crate::log::write_byte(b'p');
    crate::log::write_byte(b'a');
    crate::log::write_byte(b'n');
    crate::log::write_byte(b'i');
    crate::log::write_byte(b'c');
    crate::log::write_byte(b':');
    crate::log::write_byte(b' ');
    for b in file.as_bytes() {
        crate::log::write_byte(*b);
    }
    crate::log::write_byte(b':');
    crate::log::write_dec(line as u64);
    crate::log::write_byte(b':');
    crate::log::write_byte(b' ');
    for b in message.as_bytes() {
        crate::log::write_byte(*b);
    }
    crate::log::write_byte(b'\r');
    crate::log::write_byte(b'\n');

    // Generate a full crash dump with registers and stack trace
    crate::crashdump::generate_crash_dump(file, line, message);

    // Never returns. `arch::halt()` is the portable ISA-specific halt path;
    // inline `hlt` is x86-only and would not assemble on other targets.
    arch::halt();
}
