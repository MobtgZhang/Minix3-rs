//! Portable kernel-console fallback for non-x86 architectures.
//!
//! The x86 console reads PS/2 scancodes and drives VGA text mode. On other
//! architectures the architecture crate owns serial/framebuffer output; an
//! input path must be wired through the platform interrupt controller later.

pub fn init() {
    common::info!("kconsole: no platform keyboard driver on this ISA");
}

pub fn key(_scancode: u8) {}

pub fn translate_char(_scancode: u8) -> Option<u8> {
    None
}

pub fn read_scancode() -> Option<u8> {
    None
}
