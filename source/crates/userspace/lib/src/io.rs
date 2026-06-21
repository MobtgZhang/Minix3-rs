//! I/O utilities for userspace programs

/// Write string to stdout
pub fn puts(s: &str) {
    for c in s.bytes() {
        putchar(c);
    }
}

/// Write single character to stdout
pub fn putchar(c: u8) {
    let _ = c;
}

/// Write string with newline
pub fn putsn(s: &str) {
    puts(s);
    putchar(b'\n');
}

/// Read single character from stdin
pub fn getchar() -> u8 {
    0
}
