//! Architecture abstraction layer for Minix3-Rust.
//!
//! This crate is the **single source of truth** for all architecture
//! specific code. The rest of the kernel and user-mode components depend
//! on this crate and treat the underlying ISA as an implementation detail.
//!
//! # Design
//!
//! ```text
//! +-------------------+       +-----------------------------+
//! | kernel / servers  |  -->  |  arch (this crate)          |
//! +-------------------+       |  - trait Arch               |
//!                             |  - impl per ISA             |
//!                             |  - shared helpers           |
//!                             +-----------------------------+
//!                                          |
//!                                          v
//!                    +-----+   +-----+   +-----+   +-----+   +-----+
//!                    |x86_64|  |i386|  |aarch64| |riscv64| |loongarch64|
//!                    +-----+   +-----+   +-----+   +-----+   +-----+
//! ```
//!
//! Every architecture supplies:
//!
//! * A `pub fn init()` – set up GDT/IDT, page tables, exception vectors.
//! * A `pub fn idle() -> !` – park the CPU in a low-power wait loop.
//! * A `pub fn halt() -> !` – unrecoverable stop.
//! * A `pub fn enable_irqs()`, `disable_irqs()` pair.
//! * A `pub fn serial_putc(b: u8)` – kernel console output.
//! * A `pub fn read_timestamp() -> u64` – monotonic time source.
//! * A `pub fn context_switch(prev, next)` – low-level switch.
//! * A `pub unsafe fn syscall_entry()` – user→kernel transition.
//!
//! The `Arch` trait gathers all of these into a single virtual table so
//! generic code (e.g. the scheduler) can be arch-agnostic.

#![no_std]

pub mod shared;
pub mod context;
pub mod cpu;
pub mod interrupt;
pub mod serial;
pub mod timer;

#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86")]
pub mod i386;
#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "riscv64")]
pub mod riscv64;
#[cfg(target_arch = "loongarch64")]
pub mod loongarch64;

/// Hook used by the architecture-specific paging code to allocate a
/// physical frame. The actual allocator lives in the kernel and is
/// wired up at init time. The default implementation returns `None`;
/// the kernel can override it via a weak symbol.
#[allow(non_snake_case)]
#[no_mangle]
pub extern "Rust" fn mm_phys_alloc() -> Option<usize> {
    None
}

/// Architecture name used in boot logs.
pub fn name() -> &'static str {
    current::NAME
}

/// Late architecture initialization.
pub fn init() {
    current::init();
}

/// Enter the scheduler idle loop. Never returns.
pub fn idle() -> ! {
    current::idle()
}

/// Halt the CPU. Never returns.
pub fn halt() -> ! {
    current::halt()
}

/// Re-enable hardware interrupts.
pub fn enable_irqs() {
    current::enable_irqs();
}

/// Disable hardware interrupts and return the previous state.
pub fn disable_irqs() -> bool {
    current::disable_irqs()
}

/// Restore the previous IRQ state.
pub fn restore_irqs(was_enabled: bool) {
    current::restore_irqs(was_enabled);
}

/// Send one byte to the kernel console.
pub fn console_putc(b: u8) {
    current::console_putc(b);
}

/// Read a monotonic timestamp counter.
pub fn read_timestamp() -> u64 {
    current::read_timestamp()
}

/// Spin for `n` microseconds. Used by drivers during init only.
pub fn delay_us(us: u64) {
    current::delay_us(us)
}

/// Switch from one thread context to another.
///
/// # Safety
/// `prev` and `next` must point to valid, aligned `Context` storage. On
/// return, `prev` contains the state of the outgoing thread and the CPU
/// is now running `next`.
pub unsafe fn context_switch(prev: *mut context::Context, next: *const context::Context) {
    current::context_switch(prev, next)
}

/// Flush the TLB.
pub fn flush_tlb() {
    // Safety: flush_tlb is safe to call from anywhere
    current::flush_tlb();
}

/// Get current CR3 value (page table root)
pub fn get_cr3() -> u64 {
    current::get_cr3()
}

/// Get kernel entry point address
pub fn get_kernel_entry() -> u64 {
    current::get_kernel_entry()
}

/// Architecture-specific implementation selected by `cfg(target_arch)`.
///
/// Each submodule (`x86_64`, `i386`, `aarch64`, `riscv64`, `loongarch64`)
/// exports the same surface area, so the rest of the codebase can call
/// through it without `#[cfg]` blocks.
#[cfg(target_arch = "x86_64")]
pub mod current {
    pub use super::x86_64::*;
    pub const NAME: &str = "x86_64";
}

#[cfg(target_arch = "x86")]
pub mod current {
    pub use super::i386::*;
    pub const NAME: &str = "i386";
}

#[cfg(target_arch = "aarch64")]
pub mod current {
    pub use super::aarch64::*;
    pub const NAME: &str = "aarch64";
}

#[cfg(target_arch = "riscv64")]
pub mod current {
    pub use super::riscv64::*;
    pub const NAME: &str = "riscv64";
}

#[cfg(target_arch = "loongarch64")]
pub mod current {
    pub use super::loongarch64::*;
    pub const NAME: &str = "loongarch64";
}
