//! Architecture-independent CPU utilities.

#![no_std]

/// Read the current instruction pointer (PC).
#[inline(always)]
pub fn read_ip() -> usize {
    let ip: usize;
    unsafe { core::arch::asm!("mov {}, rip", out(reg) ip, options(nomem, nostack, preserves_flags)) };
    ip
}

/// A barrier that prevents the compiler / CPU from reordering memory
/// accesses around it.
#[inline(always)]
pub fn memory_barrier() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
}

/// Compile-time fence – forces the compiler not to reorder.
#[inline(always)]
pub fn compiler_barrier() {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// A no-op instruction. Useful for the architecture-specific `asm.rs`
/// files to declare common no-op calls.
#[inline(always)]
pub fn nop() {
    core::hint::black_box(())
}
