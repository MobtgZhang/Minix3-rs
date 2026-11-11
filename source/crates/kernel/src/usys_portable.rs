//! Portable user-syscall fallback for non-x86 architectures.
//!
//! The real int-0x80/svc/ecall/SYSCALL ABI is x86-specific in `usys.rs`.
//! On other architectures, user-mode spawn is not yet wired, so the kernel
//! keeps its built-in console path and these functions are safe no-ops.

pub fn spawn_init() -> Option<usize> {
    common::warn!("usys: ring-3 init is not implemented on this ISA");
    None
}

pub fn wake_console_waiter() {}

pub fn console_pending() -> bool {
    false
}

pub fn console_user_mode() -> bool {
    false
}

pub fn console_input(_ch: u8) {}

pub fn brk_of(_slot: usize) -> u64 {
    0
}

pub fn brk_base_of(_slot: usize) -> u64 {
    0
}

pub fn note_death(_slot: usize) {}

pub fn init_console_fds(_slot: usize) {}
