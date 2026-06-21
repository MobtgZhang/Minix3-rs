//! Kernel serial console abstraction.

#![no_std]

/// Write a string to the kernel console (currently the UART).
pub fn write_str(s: &str) {
    for b in s.bytes() {
        super::console_putc(b);
    }
}

/// Write a decimal number.
pub fn write_dec(mut n: u64) {
    if n == 0 {
        super::console_putc(b'0');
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
        super::console_putc(buf[i]);
    }
}

/// Write a hexadecimal number with 0x prefix.
pub fn write_hex(mut n: u64) {
    super::console_putc(b'0');
    super::console_putc(b'x');
    if n == 0 {
        super::console_putc(b'0');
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
        super::console_putc(buf[i]);
    }
}
