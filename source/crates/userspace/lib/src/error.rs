//! Error handling utilities for userspace programs

/// Print error message to stderr
pub fn error(msg: &[u8]) {
    write_str(b"error: ");
    write_str(msg);
    write_byte(b'\n');
}

/// Print usage message
pub fn usage(prog: &[u8], msg: &[u8]) {
    write_str(b"Usage: ");
    write_str(prog);
    write_byte(b' ');
    write_str(msg);
    write_byte(b'\n');
}

fn write_str(s: &[u8]) {
    for &c in s {
        write_byte(c);
    }
}

fn write_byte(b: u8) {
    let _ = b;
}
