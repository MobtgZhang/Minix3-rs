//! TTY driver – character device with line discipline.
//!
//! Implements canonical mode with ICANON, ECHO, and ISIG support.
//! Reads from the shared input buffer filled by the input driver.
//! Writes to serial port at 0x3F8.

#![no_std]
#![no_main]
#![allow(dead_code)]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { unsafe {
core::arch::asm!("hlt", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "aarch64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "riscv64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "loongarch64")]
        unsafe { unsafe {
core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags))
    }; }
    }
}

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const TTY_ENDPOINT: Endpoint = Endpoint::new(0x32);
const TTY_OPEN: u32 = 0x0001;
const TTY_CLOSE: u32 = 0x0002;
const TTY_READ: u32 = 0x0003;
const TTY_WRITE: u32 = 0x0004;
const TTY_IOCTL: u32 = 0x0005;
const TTY_SELECT: u32 = 0x0006;
/// Keyboard byte delivery from the input driver (see input driver's
/// `notify_tty`): u32(4) = byte count, data[8..] = raw bytes.
const KBD_PUSH: u32 = 0x0008;

// Line discipline flags (termios-like)
const ICANON: u32 = 0x0001;  // Canonical input (line buffering)
const ECHO: u32 = 0x0002;    // Echo input characters
const ECHOE: u32 = 0x0004;   // Echo erase as backspace-space-backspace
const ECHOK: u32 = 0x0008;   // Echo KILL
const ECHONL: u32 = 0x0010;  // Echo NL even if ECHO is off
const ISIG: u32 = 0x0020;    // Enable signals (INTR, QUIT, SUSP)
const IEXTEN: u32 = 0x0040;  // Extended input processing

// Serial port I/O ports
const SERIAL_DATA: u16 = 0x3F8;    // Data register (R/W)
const SERIAL_INTR_ENABLE: u16 = 0x3F9;  // Interrupt enable
const SERIAL_LINE_CTRL: u16 = 0x3FB; // Line control
const SERIAL_MODEM_CTRL: u16 = 0x3FC; // Modem control
const SERIAL_LINE_STATUS: u16 = 0x3FD; // Line status
const SERIAL_MODEM_STATUS: u16 = 0x3FE; // Modem status

// Line status bits
const SERIAL_LSR_THRE: u8 = 0x20;  // Transmitter holding register empty
const SERIAL_LSR_TEMT: u8 = 0x40;  // Transmitter empty

const BUF_SIZE: usize = 4096;
const LINE_BUF_SIZE: usize = 256;

#[derive(Copy, Clone)]
struct LineDiscipline {
    flags: u32,
    baud: u32,
    vmin: u8,
    vtime: u8,
}

impl LineDiscipline {
    const fn empty() -> Self {
        Self {
            flags: ICANON | ECHO | ECHOE | ISIG,
            baud: 115200,
            vmin: 0,
            vtime: 0,
        }
    }
}

// Input buffer (from keyboard)
static mut BUFFER: [u8; BUF_SIZE] = [0; BUF_SIZE];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;

// Line buffer (for canonical mode)
static mut LINE_BUFFER: [u8; LINE_BUF_SIZE] = [0; LINE_BUF_SIZE];
static mut LINE_LEN: usize = 0;

// Current line discipline settings
static mut LINE: LineDiscipline = LineDiscipline::empty();

/// Read a byte from an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
core::arch::asm!(
        "inb %dx, %al",
        out("al") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
    value
}

/// Non-x86 builds have no port I/O; reads behave like an absent device.
#[inline(always)]
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
unsafe fn inb(_port: u16) -> u8 {
    0xFF
}

/// Write a byte to an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
core::arch::asm!(
        "outb %al, %dx",
        in("dx") port,
        in("al") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
}

/// Non-x86 builds have no port I/O; writes are dropped.
#[inline(always)]
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
unsafe fn outb(_port: u16, _value: u8) {}

/// Wait for the transmit holding register to be empty.
#[inline(always)]
unsafe fn serial_wait_thre() {
    let mut timeout = 10000;
    while timeout > 0 {
        let status = inb(SERIAL_LINE_STATUS);
        if status & SERIAL_LSR_THRE != 0 {
            break;
        }
        timeout -= 1;
    }
}

/// Write a byte to the serial port.
unsafe fn serial_putc(b: u8) {
    serial_wait_thre();
    outb(SERIAL_DATA, b);
}

/// Write a string to the serial port.
fn serial_puts(s: &str) {
    for &b in s.as_bytes() {
        unsafe { serial_putc(b); }
    }
}

/// Push a single byte into the input buffer (called by the input driver).
pub fn push_byte(b: u8) {
    unsafe {
        let next = (HEAD + 1) % BUF_SIZE;
        if next != TAIL {
            BUFFER[HEAD] = b;
            HEAD = next;
        }
    }
}

fn pop_byte() -> Option<u8> {
    unsafe {
        if HEAD == TAIL {
            return None;
        }
        let b = BUFFER[TAIL];
        TAIL = (TAIL + 1) % BUF_SIZE;
        Some(b)
    }
}

/// Check if input is available.
fn input_available() -> bool {
    unsafe { HEAD != TAIL }
}

/// Add a character to the line buffer.
fn line_add(ch: u8) -> bool {
    unsafe {
        if LINE_LEN < LINE_BUF_SIZE - 1 {
            LINE_BUFFER[LINE_LEN] = ch;
            LINE_LEN += 1;
            true
        } else {
            false
        }
    }
}

/// Remove the last character from the line buffer.
fn line_backspace() {
    unsafe {
        if LINE_LEN > 0 {
            LINE_LEN -= 1;
        }
    }
}

/// Clear the line buffer.
fn line_clear() {
    unsafe { LINE_LEN = 0; }
}

/// Get the current line buffer contents.
fn line_contents() -> &'static [u8] {
    unsafe {
        &LINE_BUFFER[..LINE_LEN]
    }
}

/// Send a signal to the process group.
fn send_signal(sig: u32) {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(sig); // SIGINT=2, SIGQUIT=3, SIGTSTP=20
    let _ = libsys::ipc::send(common::Endpoint::new(common::consts::SYSTEM_ENDPOINT), &msg);
}

/// Video driver endpoint (GPU text console mirror).
const VIDEO_ENDPOINT: Endpoint = Endpoint::new(0x38);
/// VIDEO_CONSOLE_WRITE message type (see video driver).
const VIDEO_CONSOLE_WRITE: u32 = 0x0007;

/// Mirror console output bytes to the video driver's GPU text console.
/// Best-effort: failures (video not up, no GPU) are silently ignored.
fn mirror_console(bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let mut m = RawMessage::zeroed();
    m.set_m_type(VIDEO_CONSOLE_WRITE);
    // Payload area: data[8..MSG_SIZE].
    let n = bytes.len().min(common::consts::MSG_SIZE - 8);
    m.set_u32(4, n as u32);
    m.data[8..8 + n].copy_from_slice(&bytes[..n]);
    let _ = libsys::ipc::sendrec(VIDEO_ENDPOINT, &mut m);
}

/// Write console bytes to serial + kernel console + video mirror.
fn console_emit(bytes: &[u8]) {
    for &b in bytes {
        arch::console_putc(b);
        unsafe { serial_putc(b); }
    }
    mirror_console(bytes);
}

/// Echo a character to the output.
fn echo_char(ch: u8) {
    unsafe {
        if LINE.flags & ECHO != 0 {
            // Handle special characters
            if ch == 0x08 && (LINE.flags & ECHOE) != 0 {
                // Backspace: echo BS, SPACE, BS
                console_emit(&[0x08, b' ', 0x08]);
            } else if ch == 0x7F {
                // DEL character - treat as backspace
                if LINE.flags & ECHOE != 0 {
                    console_emit(&[0x08, b' ', 0x08]);
                }
            } else if ch == b'\n' && (LINE.flags & ECHONL) != 0 {
                // Echo NL
                console_emit(&[ch]);
            } else if ch >= 0x20 || ch == b'\t' || ch == b'\n' || ch == b'\r' {
                console_emit(&[ch]);
            }
        }
    }
}

/// Echo the line kill character.
fn echo_kill() {
    unsafe {
        if LINE.flags & ECHOK != 0 {
            // Echo # and newline
            console_emit(b"#");
        }
    }
}

/// Process a character in canonical mode.
fn process_char(ch: u8) -> Option<u8> {
    // Handle control characters
    unsafe {
        if LINE.flags & ISIG != 0 {
            // Ctrl-C (SIGINT)
            if ch == 0x03 {
                send_signal(2); // SIGINT
                line_clear();
                return None;
            }
            // Ctrl-\ (SIGQUIT)
            if ch == 0x1C {
                send_signal(3); // SIGQUIT
                line_clear();
                return None;
            }
            // Ctrl-Z (SIGTSTP)
            if ch == 0x1A {
                send_signal(20); // SIGTSTP
                line_clear();
                return None;
            }
        }
    }

    match ch {
        0x08 | 0x7F => {
            // Backspace or DEL
            if line_contents().is_empty() {
                // Bell if line is empty
                arch::console_putc(0x07);
            } else {
                line_backspace();
            }
            None
        }
        0x03 => {
            // Ctrl-C
            unsafe {
                if LINE.flags & ISIG != 0 {
                    send_signal(2);
                    line_clear();
                }
            }
            None
        }
        0x15 => {
            // Ctrl-U: kill line
            echo_kill();
            line_clear();
            None
        }
        0x17 => {
            // Ctrl-W: kill word
            unsafe {
                while LINE_LEN > 0 {
                    let ch = LINE_BUFFER[LINE_LEN - 1];
                    if ch == b' ' || ch == b'\t' {
                        line_backspace();
                        break;
                    }
                    line_backspace();
                }
            }
            None
        }
        0x0A | 0x0D => {
            // Newline or CR - complete the line
            if unsafe { LINE.flags & ICANON } == 0 {
                // Non-canonical mode: return the character
                echo_char(ch);
                return Some(ch);
            }
            // Echo and add newline to line buffer
            line_add(b'\n');
            echo_char(b'\n');
            line_clear();
            // Return newline to signal end of line
            return Some(b'\n');
        }
        _ if ch >= 0x20 => {
            // Regular character
            if line_add(ch) {
                echo_char(ch);
            }
            None
        }
        _ => {
            // Other control characters
            if unsafe { LINE.flags & ICANON } == 0 {
                return Some(ch);
            }
            None
        }
    }
}

/// Read bytes in non-canonical mode.
fn read_noncanonical(count: usize, reply: &mut RawMessage) -> usize {
    let mut i = 0;
    while i < count {
        if let Some(b) = pop_byte() {
            reply.data[4 + i] = b;
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// Read bytes in canonical mode (line mode).
fn read_canonical(count: usize, reply: &mut RawMessage) -> usize {
    // Read characters until we have a complete line or count bytes
    let mut i = 0;
    while i < count {
        // First, process any pending characters in the line buffer
        if !line_contents().is_empty() {
            // Find the newline in the line buffer
            let line = line_contents();
            if let Some(pos) = line.iter().position(|&c| c == b'\n') {
                // Return up to and including the newline
                let to_copy = (pos + 1).min(count);
                reply.data[4..4 + to_copy].copy_from_slice(&line[..to_copy]);
                unsafe {
                    // Remove the returned portion from line buffer
                    LINE_BUFFER[..LINE_LEN - pos - 1]
                        .copy_from_slice(&LINE_BUFFER[pos + 1..LINE_LEN]);
                    LINE_LEN -= pos + 1;
                }
                return to_copy;
            }
        }

        // Read more characters from input buffer
        if let Some(ch) = pop_byte() {
            if let Some(result) = process_char(ch) {
                if i < count {
                    reply.data[4 + i] = result;
                    i += 1;
                }
            }
        } else {
            // No more input available
            break;
        }
    }
    i
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("tty: console driver starting (endpoint {:?})", TTY_ENDPOINT);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        TTY_OPEN => {
            reply.set_m_type(TTY_OPEN);
            reply.set_u32(4, 0);
        }
        TTY_CLOSE => {
            reply.set_m_type(TTY_CLOSE);
            reply.set_u32(4, 0);
        }
        TTY_READ => {
            let count = msg.get_u32(8) as usize;
            let line = unsafe { LINE };

            let bytes_read = if line.flags & ICANON != 0 {
                read_canonical(count, &mut reply)
            } else {
                read_noncanonical(count, &mut reply)
            };

            reply.set_m_type(TTY_READ);
            reply.set_u32(4, bytes_read as u32);
        }
        KBD_PUSH => {
            // Bytes from the keyboard driver go straight into the raw
            // input buffer; echo and line discipline run at read time
            // (read_canonical/read_noncanonical call process_char).
            let count = msg.get_u32(4) as usize;
            let count = count.min(common::consts::MSG_SIZE - 8);
            for &b in &msg.data[8..8 + count] {
                push_byte(b);
            }
            reply.set_m_type(KBD_PUSH);
            reply.set_u32(4, 0);
        }
        TTY_WRITE => {
            let count = msg.get_u32(8) as usize;
            let count = count.min(common::consts::MSG_SIZE - 12);
            // Write to console, serial and the video GPU mirror.
            console_emit(&msg.data[12..12 + count]);
            let written = count;
            reply.set_m_type(TTY_WRITE);
            reply.set_u32(4, written as u32);
        }
        TTY_IOCTL => {
            let req = msg.get_u32(4);
            let val = msg.get_u32(8);
            #[allow(unused_unsafe)]
            unsafe {
                match req {
                    0 => {
                        // TCGETS: get line discipline settings
                        reply.set_u32(8, LINE.flags);
                        reply.set_u32(12, LINE.baud);
                        reply.set_u32(16, LINE.vmin as u32);
                        reply.set_u32(20, LINE.vtime as u32);
                    }
                    1 => {
                        // TCSETS: set line discipline settings
                        LINE.flags = val;
                    }
                    2 => {
                        // TCSETSW: set settings and wait for drain
                        LINE.flags = val;
                    }
                    3 => {
                        // TCSANOW: set settings immediately
                        LINE.flags = val;
                    }
                    4 => {
                        // Set baud rate
                        LINE.baud = val;
                    }
                    5 => {
                        // TCSETAW: set baud and wait
                        LINE.baud = val;
                    }
                    6 => {
                        // TCFLSH: flush buffers
                        match val {
                            0 => { HEAD = 0; TAIL = 0; } // Flush input
                            1 => { LINE_LEN = 0; } // Flush output (line buffer)
                            2 => {
                                HEAD = 0; TAIL = 0;
                                LINE_LEN = 0;
                            } // Flush both
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            reply.set_m_type(TTY_IOCTL);
            reply.set_u32(4, 0);
        }
        TTY_SELECT => {
            // Check if input is available
            let sel_type = msg.get_u32(4); // 0=read, 1=write, 2=except
            if sel_type == 0 {
                // Check for read readiness
                let ready = if unsafe { LINE.flags & ICANON } != 0 {
                    // In canonical mode, check for complete line
                    line_contents().contains(&b'\n')
                } else {
                    input_available()
                };
                reply.set_u32(4, if ready { 1 } else { 0 });
            } else {
                reply.set_u32(4, 1); // Always ready for write
            }
            reply.set_m_type(TTY_SELECT);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}
