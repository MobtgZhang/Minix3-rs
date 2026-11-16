//! Input driver – keyboard + mouse.
//!
//! Receives PS/2 scancodes via the IRQ1 handler (which forwards bytes
//! to a shared ring buffer) and translates them into ASCII for the TTY
//! driver. Implements scancode set 1 translation.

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

const INPUT_ENDPOINT: Endpoint = Endpoint::new(0x33);

const IN_OPEN: u32 = 0x0001;
const IN_CLOSE: u32 = 0x0002;
const IN_PUSH: u32 = 0x0010;
const IN_SETLED: u32 = 0x0011;
const IN_READ: u32 = 0x0012;

// PS/2 keyboard I/O port
const PS2_DATA_PORT: u16 = 0x60;
const PS2_STATUS_PORT: u16 = 0x64;
const PS2_COMMAND_PORT: u16 = 0x64;

// Status bits
const PS2_STATUS_OUTPUT: u8 = 0x01;  // Output buffer full
const PS2_STATUS_INPUT: u8 = 0x02;   // Input buffer full

const BUF_SIZE: usize = 1024;

static mut BUFFER: [u8; BUF_SIZE] = [0; BUF_SIZE];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;

/// Shift key state
static mut SHIFT: bool = false;
/// Caps lock state
static mut CAPS_LOCK: bool = false;
/// Ctrl key state
static mut CTRL: bool = false;
/// Alt key state
static mut ALT: bool = false;
/// Release prefix flag
static mut ESCAPE_RECEIVED: bool = false;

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

/// Scan code to ASCII translation table (Set 1).
/// Maps make codes to ASCII characters. 0 means no translation.
const SCANCODE_MAP: [u8; 128] = [
    0,    // 0x00 - None
    0x1B, // 0x01 - Escape
    b'1', // 0x02 - 1
    b'2', // 0x03 - 2
    b'3', // 0x04 - 3
    b'4', // 0x05 - 4
    b'5', // 0x06 - 5
    b'6', // 0x07 - 6
    b'7', // 0x08 - 7
    b'8', // 0x09 - 8
    b'9', // 0x0A - 9
    b'0', // 0x0B - 0
    b'-', // 0x0C - -
    b'=', // 0x0D - =
    0x08, // 0x0E - Backspace
    b'\t', // 0x0F - Tab
    b'q', // 0x10 - Q
    b'w', // 0x11 - W
    b'e', // 0x12 - E
    b'r', // 0x13 - R
    b't', // 0x14 - T
    b'y', // 0x15 - Y
    b'u', // 0x16 - U
    b'i', // 0x17 - I
    b'o', // 0x18 - O
    b'p', // 0x19 - P
    b'[', // 0x1A - [
    b']', // 0x1B - ]
    0x0D, // 0x1C - Enter
    0x00, // 0x1D - Left Ctrl (control code)
    b'a', // 0x1E - A
    b's', // 0x1F - S
    b'd', // 0x20 - D
    b'f', // 0x21 - F
    b'g', // 0x22 - G
    b'h', // 0x23 - H
    b'j', // 0x24 - J
    b'k', // 0x25 - K
    b'l', // 0x26 - L
    b';', // 0x27 - ;
    b'\'', // 0x28 - '
    b'`', // 0x29 - `
    0x00, // 0x2A - Left Shift
    b'\\', // 0x2B - \
    b'z', // 0x2C - Z
    b'x', // 0x2D - X
    b'c', // 0x2E - C
    b'v', // 0x2F - V
    b'b', // 0x30 - B
    b'n', // 0x31 - N
    b'm', // 0x32 - M
    b',', // 0x33 - ,
    b'.', // 0x34 - .
    b'/', // 0x35 - /
    0x00, // 0x36 - Right Shift
    b'*', // 0x37 - Keypad *
    0x00, // 0x38 - Left Alt (Alt)
    b' ', // 0x39 - Space
    0x00, // 0x3A - Caps Lock (toggle)
    b'1', // 0x3B - F1
    b'2', // 0x3C - F2
    b'3', // 0x3D - F3
    b'4', // 0x3E - F4
    b'5', // 0x3F - F5
    b'6', // 0x40 - F6
    b'7', // 0x41 - F7
    b'8', // 0x42 - F8
    b'9', // 0x43 - F9
    b'0', // 0x44 - F10
    b'1', // 0x45 - Keypad 1 / End
    b'2', // 0x46 - Keypad 2 / Down
    b'3', // 0x47 - Keypad 3 / Page Down
    b'4', // 0x48 - Keypad 4 / Left
    b'5', // 0x49 - Keypad 5
    b'6', // 0x4A - Keypad 6 / Right
    b'7', // 0x4B - Keypad 7 / Home
    b'8', // 0x4C - Keypad 8 / Up
    b'9', // 0x4D - Keypad 9 / Page Up
    b'0', // 0x4E - Keypad 0 / Insert
    b'.', // 0x4F - Keypad . / Delete
    0,    // 0x50 - (undefined)
    0,    // 0x51 - (undefined)
    0,    // 0x52 - (undefined)
    0,    // 0x53 - Keypad 00
    0,    // 0x54 - (undefined)
    0,    // 0x55 - (undefined)
    0,    // 0x56 - (undefined)
    0,    // 0x57 - F11
    0,    // 0x58 - F12
    0,    // 0x59 - (undefined)
    0,    // 0x5A - (undefined)
    0,    // 0x5B - (undefined)
    0,    // 0x5C - (undefined)
    0,    // 0x5D - (undefined)
    0,    // 0x5E - (undefined)
    0,    // 0x5F - (undefined)
    0,    // 0x60 - (undefined)
    0,    // 0x61 - (undefined)
    0,    // 0x62 - (undefined)
    0,    // 0x63 - (undefined)
    0,    // 0x64 - (undefined)
    0,    // 0x65 - (undefined)
    0,    // 0x66 - Keypad = (none)
    0,    // 0x67 - (undefined)
    0,    // 0x68 - (undefined)
    0,    // 0x69 - (undefined)
    0,    // 0x6A - (undefined)
    0,    // 0x6B - (undefined)
    0,    // 0x6C - (undefined)
    0,    // 0x6D - (undefined)
    0,    // 0x6E - (undefined)
    0,    // 0x6F - (undefined)
    0,    // 0x70 - (undefined)
    0,    // 0x71 - (undefined)
    0,    // 0x72 - (undefined)
    0,    // 0x73 - (undefined)
    0,    // 0x74 - (undefined)
    0,    // 0x75 - Keypad = (none)
    0,    // 0x76 - (undefined)
    0,    // 0x77 - (undefined)
    0,    // 0x78 - (undefined)
    0,    // 0x79 - (undefined)
    0,    // 0x7A - (undefined)
    0,    // 0x7B - (undefined)
    0,    // 0x7C - (undefined)
    0,    // 0x7D - (undefined)
    0,    // 0x7E - (undefined)
    0,    // 0x7F - (undefined)
];

/// Shifted character map
const SHIFT_MAP: [u8; 128] = [
    0,    // 0x00
    0x1B, // 0x01 - Escape
    b'!', // 0x02 - 1
    b'@', // 0x03 - 2
    b'#', // 0x04 - 3
    b'$', // 0x05 - 4
    b'%', // 0x06 - 5
    b'^', // 0x07 - 6
    b'&', // 0x08 - 7
    b'*', // 0x09 - 8
    b'(', // 0x0A - 9
    b')', // 0x0B - 0
    b'_', // 0x0C - -
    b'+', // 0x0D - =
    0x08, // 0x0E - Backspace
    0,    // 0x0F - Tab
    b'Q', // 0x10 - Q
    b'W', // 0x11 - W
    b'E', // 0x12 - E
    b'R', // 0x13 - R
    b'T', // 0x14 - T
    b'Y', // 0x15 - Y
    b'U', // 0x16 - U
    b'I', // 0x17 - I
    b'O', // 0x18 - O
    b'P', // 0x19 - P
    b'{', // 0x1A - [
    b'}', // 0x1B - ]
    0x0D, // 0x1C - Enter
    0,    // 0x1D - Left Ctrl
    b'A', // 0x1E - A
    b'S', // 0x1F - S
    b'D', // 0x20 - D
    b'F', // 0x21 - F
    b'G', // 0x22 - G
    b'H', // 0x23 - H
    b'J', // 0x24 - J
    b'K', // 0x25 - K
    b'L', // 0x26 - L
    b':', // 0x27 - ;
    b'"', // 0x28 - '
    b'~', // 0x29 - `
    0,    // 0x2A - Left Shift
    b'|', // 0x2B - \
    b'Z', // 0x2C - Z
    b'X', // 0x2D - X
    b'C', // 0x2E - C
    b'V', // 0x2F - V
    b'B', // 0x30 - B
    b'N', // 0x31 - N
    b'M', // 0x32 - M
    b'<', // 0x33 - ,
    b'>', // 0x34 - .
    b'?', // 0x35 - /
    0,    // 0x36 - Right Shift
    b'*', // 0x37 - Keypad *
    0,    // 0x38 - Left Alt
    b' ', // 0x39 - Space
    0,    // 0x3A - Caps Lock
    0,    // 0x3B - F1
    0,    // 0x3C - F2
    0,    // 0x3D - F3
    0,    // 0x3E - F4
    0,    // 0x3F - F5
    0,    // 0x40 - F6
    0,    // 0x41 - F7
    0,    // 0x42 - F8
    0,    // 0x43 - F9
    0,    // 0x44 - F10
    b'1', // 0x45 - Keypad 1
    b'2', // 0x46 - Keypad 2
    b'3', // 0x47 - Keypad 3
    b'4', // 0x48 - Keypad 4
    b'5', // 0x49 - Keypad 5
    b'6', // 0x4A - Keypad 6
    b'7', // 0x4B - Keypad 7
    b'8', // 0x4C - Keypad 8
    b'9', // 0x4D - Keypad 9
    b'0', // 0x4E - Keypad 0
    b'.', // 0x4F - Keypad .
    0,    // 0x50
    0,    // 0x51
    0,    // 0x52
    0,    // 0x53
    0,    // 0x54
    0,    // 0x55
    0,    // 0x56
    0,    // 0x57 - F11
    0,    // 0x58 - F12
    0,    // 0x59
    0,    // 0x5A
    0,    // 0x5B
    0,    // 0x5C
    0,    // 0x5D
    0,    // 0x5E
    0,    // 0x5F
    0,    // 0x60
    0,    // 0x61
    0,    // 0x62
    0,    // 0x63
    0,    // 0x64
    0,    // 0x65
    0,    // 0x66
    0,    // 0x67
    0,    // 0x68
    0,    // 0x69
    0,    // 0x6A
    0,    // 0x6B
    0,    // 0x6C
    0,    // 0x6D
    0,    // 0x6E
    0,    // 0x6F
    0,    // 0x70
    0,    // 0x71
    0,    // 0x72
    0,    // 0x73
    0,    // 0x74
    0,    // 0x75
    0,    // 0x76
    0,    // 0x77
    0,    // 0x78
    0,    // 0x79
    0,    // 0x7A
    0,    // 0x7B
    0,    // 0x7C
    0,    // 0x7D
    0,    // 0x7E
    0,    // 0x7F
];

/// Translate a scancode to ASCII, handling modifier keys.
fn translate_scancode(scancode: u8) -> Option<u8> {
    let code = scancode & 0x7F; // Remove break bit
    let is_break = (scancode & 0x80) != 0;

    match code {
        0x2A | 0x36 => {
            // Left/Right Shift
            unsafe { SHIFT = !is_break; }
            None
        }
        0x1D => {
            // Left Ctrl
            unsafe { CTRL = !is_break; }
            None
        }
        0x38 => {
            // Left Alt
            unsafe { ALT = !is_break; }
            None
        }
        0x3A => {
            // Caps Lock (toggle on press)
            if !is_break {
                unsafe { CAPS_LOCK = !CAPS_LOCK; }
            }
            None
        }
        _ => {
            if is_break {
                return None;
            }

            let ch = unsafe {
                let shift = SHIFT;
                let _caps = CAPS_LOCK;

                if shift {
                    SHIFT_MAP[code as usize]
                } else {
                    SCANCODE_MAP[code as usize]
                }
            };

            if ch == 0 {
                None
            } else {
                // Apply caps lock for letters
                if unsafe { CAPS_LOCK } && ch >= b'a' && ch <= b'z' {
                    Some(ch - b'a' + b'A')
                } else {
                    Some(ch)
                }
            }
        }
    }
}

/// Read a byte from the PS/2 keyboard controller.
pub fn read_ps2_data() -> Option<u8> {
    unsafe {
        let status = inb(PS2_STATUS_PORT);
        if status & PS2_STATUS_OUTPUT != 0 {
            Some(inb(PS2_DATA_PORT))
        } else {
            None
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("input: keyboard/mouse driver starting (endpoint {:?})", INPUT_ENDPOINT);
    run_server(handle)
}

fn push(b: u8) {
    unsafe {
        let next = (HEAD + 1) % BUF_SIZE;
        if next != TAIL {
            BUFFER[HEAD] = b;
            HEAD = next;
        }
    }
}

fn pop() -> Option<u8> {
    unsafe {
        if HEAD == TAIL {
            return None;
        }
        let b = BUFFER[TAIL];
        TAIL = (TAIL + 1) % BUF_SIZE;
        Some(b)
    }
}

/// Send a byte to the TTY driver's keyboard-push interface.
/// m_type 0x0008 = KBD_PUSH (see tty driver), payload data[8] = byte.
fn notify_tty(byte: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0008); // KBD_PUSH delivery
    m.set_u32(0, common::Endpoint::new(0x32).0); // source
    m.set_u32(4, 1); // byte count
    m.data[8] = byte;
    let _ = libsys::ipc::send(common::Endpoint::new(0x32), &m);
}

/// Process one raw PS/2 scancode: buffer it, translate to ASCII and
/// forward to the tty. Control-key state is updated by translation.
fn handle_scancode(b: u8) {
    push(b);
    if let Some(ascii) = translate_scancode(b) {
        let ch = if unsafe { CTRL } {
            // Ctrl+A through Ctrl+Z = ASCII 1-26
            if ascii >= b'a' && ascii <= b'z' {
                ascii - b'a' + 1
            } else if ascii >= b'A' && ascii <= b'Z' {
                ascii - b'A' + 1
            } else {
                ascii
            }
        } else {
            ascii
        };
        notify_tty(ch);
    }
    // Non-translated codes (break codes, shift markers) are buffered but
    // not forwarded; shift/ctrl state was already updated above.
}

/// Drain all pending bytes from the PS/2 controller (called on IRQ
/// notification from the kernel).
fn poll_keyboard() {
    while let Some(sc) = read_ps2_data() {
        handle_scancode(sc);
    }
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        IN_OPEN => {
            reply.set_m_type(IN_OPEN);
            reply.set_u32(4, 0);
        }
        IN_CLOSE => {
            reply.set_m_type(IN_CLOSE);
            reply.set_u32(4, 0);
        }
        IN_PUSH => {
            // Kernel IRQ handler forwards a byte here.
            let b = msg.data[4];
            handle_scancode(b);

            reply.set_m_type(IN_PUSH);
            reply.set_u32(4, 0);
        }
        IN_READ => {
            // Direct read from PS/2 controller
            if let Some(scancode) = read_ps2_data() {
                // Translate and forward
                if let Some(ascii) = translate_scancode(scancode) {
                    notify_tty(ascii);
                }
                reply.set_m_type(IN_READ);
                reply.set_u32(4, 1);
                reply.data[8] = scancode;
            } else {
                reply.set_m_type(IN_READ);
                reply.set_u32(4, 0);
            }
        }
        IN_SETLED => {
            // Set keyboard LEDs
            let leds = msg.get_u32(4);
            // Bit 0 = Scroll Lock, Bit 1 = Num Lock, Bit 2 = Caps Lock
            let cmd = 0xED;
            unsafe {
                // Wait for input buffer to be empty
                let mut timeout = 10000;
                while timeout > 0 {
                    let status = inb(PS2_STATUS_PORT);
                    if status & PS2_STATUS_INPUT == 0 {
                        break;
                    }
                    timeout -= 1;
                }
                outb(PS2_DATA_PORT, cmd);
                outb(PS2_DATA_PORT, leds as u8);
            }
            reply.set_m_type(IN_SETLED);
            reply.set_u32(4, 0);
        }
        common::consts::NOTIFY_MESSAGE => {
            // Kernel IRQ1 notification: drain every pending scancode
            // from the PS/2 controller. No reply is generated.
            poll_keyboard();
            return None;
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}
