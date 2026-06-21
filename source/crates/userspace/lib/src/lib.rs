//! Common utilities for Minix3-Rust userspace programs

#![no_std]

pub mod io;
pub mod tty;
pub mod parse;

/// Exit codes
pub const EXIT_SUCCESS: i32 = 0;
pub const EXIT_FAILURE: i32 = 1;
pub const EXIT_NOTFOUND: i32 = 127;
pub const EXIT_NOEXEC: i32 = 126;
pub const EXIT_AUTHFAIL: i32 = 125;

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

/// Print error message to stderr
pub fn error(msg: &str) {
    puts("error: ");
    puts(msg);
    putchar(b'\n');
}

/// Print usage message
pub fn usage(prog: &str, msg: &str) {
    puts("Usage: ");
    puts(prog);
    putchar(b' ');
    puts(msg);
    putchar(b'\n');
}
