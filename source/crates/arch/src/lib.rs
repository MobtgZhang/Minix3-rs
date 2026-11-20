#![allow(missing_docs)]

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

// ---------------------------------------------------------------------------
// PCI configuration space access
// ---------------------------------------------------------------------------
//
// On x86 we use the legacy I/O ports 0xCF8/0xCFC. On other architectures we
// use ECAM (Enhanced Configuration Access Mechanism) via MMIO. On QEMU's
// `virt` machine the ECAM base differs per architecture: AArch64 0x3f000000
// (with `highmem-ecam=off`), RISC-V 0x30000000, LoongArch 0x20000000.

/// Read a 32-bit value from a PCI configuration register.
pub fn pci_cfg_read(bus: u8, dev: u8, func: u8, reg: u16) -> u32 {
    current::pci_cfg_read(bus, dev, func, reg)
}

/// Write a 32-bit value to a PCI configuration register.
pub fn pci_cfg_write(bus: u8, dev: u8, func: u8, reg: u16, val: u32) {
    current::pci_cfg_write(bus, dev, func, reg, val);
}

// Hook used by the architecture-specific paging code to allocate a
// physical frame. The actual allocator lives in the kernel and is
// wired up at init time; the kernel crate provides the strong
// `mm_phys_alloc` symbol, resolved at link time.
#[allow(non_snake_case)]
extern "Rust" {
    fn mm_phys_alloc() -> Option<usize>;
}

/// Architecture name used in boot logs.
pub fn name() -> &'static str {
    current::NAME
}

/// Late architecture initialization.
pub fn init() {
    current::init();
}

/// Wait for the next interrupt, then return so the caller can re-check the
/// run queues. (The scheduler's idle task calls this in a loop; a
/// non-returning idle would starve the run queues forever.)
pub fn idle() {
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
//
// #[inline(always)]: this wrapper must vanish at call sites. The riscv64
// backend is a naked `jr` into `switch_context` that preserves the LIVE
// `ra`/`sp` as the task's resume point, so the only `jalr` allowed in the
// chain is the caller's own call — an extra wrapper frame would poison the
// saved `Context.ra` with a `ret` into the wrapper's own epilogue (resume
// loop). See riscv64::mod context_switch.
#[inline(always)]
pub unsafe fn context_switch(prev: *mut context::Context, next: *const context::Context) {
    current::context_switch(prev, next)
}

/// Flush the TLB.
pub fn flush_tlb() {
    // Safety: flush_tlb is safe to call from anywhere
    current::flush_tlb();
}

/// Switch the active user address space to `root`.
///
/// On x86 this writes CR3. On AArch64 it writes TTBR0_EL1 (the user half);
/// on RISC-V it writes `satp`; on LoongArch it writes the lower page-table
/// root CSR. The kernel's own address space is architecture-provided (TTBR1
/// on AArch64, the DMW/upper table on LoongArch), so switching the user root
/// never unmaps kernel mappings.
pub fn write_page_table_root(root: u64) {
    current::write_page_table_root(root);
}

/// Set the kernel stack pointer used when the CPU traps from ring 3.
/// On x86_64 this is the TSS `rsp0` field; other architectures keep their
/// own trap-frame state and this is a no-op.
pub fn set_kernel_stack(top: u64) {
    current::set_kernel_stack(top);
}

/// Seed a context for the idle/kernel task.
pub fn set_kernel_context(ctx: &mut context::Context, entry: u64, stack_top: u64) {
    current::set_kernel_context(ctx, entry, stack_top);
}

/// Entry address stored in a context (ISA-neutral accessor).
pub fn context_entry(ctx: &context::Context) -> u64 {
    current::context_entry(ctx)
}

/// Stack pointer stored in a context (ISA-neutral accessor).
pub fn context_stack(ctx: &context::Context) -> u64 {
    current::context_stack(ctx)
}

/// Return the resume address used when a forked child re-enters user mode.
pub fn user_syscall_resume() -> u64 {
    current::user_syscall_resume()
}

/// Seed a fresh user context on a process kernel stack.
///
/// # Safety
/// `ctx` must belong to a process that is not currently running, and
/// `kstack` must point to a `kstack_size` byte kernel stack reserved for it.
pub unsafe fn seed_user_context(
    ctx: &mut context::Context,
    kstack: *mut u8,
    kstack_size: usize,
    entry: u64,
    user_sp: u64,
    argc: u64,
    argv_base: u64,
) {
    current::seed_user_context(ctx, kstack, kstack_size, entry, user_sp, argc, argv_base);
}

/// Map a fixed virtual address to a physical page.
pub fn fixmap_set(virt: usize, phys: usize) {
    current::fixmap_set(virt, phys);
}

/// Remove a fixed mapping.
pub fn fixmap_clear(virt: usize) {
    current::fixmap_clear(virt);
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
