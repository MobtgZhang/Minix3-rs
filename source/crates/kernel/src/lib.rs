//! Minix3-Rust microkernel.
//!
//! The kernel is `no_std` and `no_main` (the entry point is exposed as
//! `_start(boot_info)` and invoked by the bootloader). It implements:
//!
//! * Memory management (frame allocator, kernel heap, page tables)
//! * Process table and round-robin scheduling
//! * Synchronous IPC (send / receive / sendrec) with notifications
//! * System-call dispatch to user-mode servers
//! * SMP multi-core support (when feature "smp" is enabled)
//! * KGDB remote debugging support (when feature "kgdb" is enabled)
//! * KDB built-in debugger (when feature "kdb" is enabled)
//!
//! All architecture-specific code lives in the `arch` crate; this
//! file never uses `cfg(target_arch)` directly. Use `arch::init()`,
//! `arch::current::*`, etc.

#![no_std]
#![no_main]

// The kernel uses Rust's allocation containers (Vec, Box, ...) backed by
// the kernel heap initialized in `mm::heap`.
extern crate alloc;

pub mod boot;
pub mod crashdump;
pub mod exec;
pub mod fault;   // ring-3 fault/IRQ hooks (page fault, timer, keyboard)
pub mod fbcon;
pub mod intr;
pub mod ipc;
pub mod ipc_filter;
pub mod kernel_missing;  // Missing syscall implementations
pub mod log;
pub mod mm;
pub mod panic;
pub mod priv_;
pub mod proc;
pub mod rootfs;  // cpio initramfs → in-kernel ramfs (ring-3 root fs)
pub mod safecopy;
pub mod syscall;
pub mod trace;
pub mod vmrequest;       // VMREQUEST handling for page faults
pub mod sprofile;        // Performance profiling support
pub mod vdevio;         // Device I/O vector support
pub mod watchdog;        // NMI watchdog support
pub mod table;           // Boot image table
pub mod gpu;             // GPU driver framework (virtio-gpu first)

// x86-only hardware/ABI modules. Other architectures use the portable
// implementations below instead of pretending an x86 ISA exists.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
pub mod security;   // SMAP/SMEP/KPTI/CPUID are x86 CPU features

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
pub mod kconsole;   // PS/2 scancodes + VGA text mode
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[path = "kconsole_portable.rs"]
pub mod kconsole;
mod keyboard;

// virtio-input (keyboard) polling driver for the non-x86 consoles.
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
pub mod virtinput;

pub mod usys;       // ring-3 syscall ABI (all architectures)

#[cfg(all(feature = "smp", any(target_arch = "x86_64", target_arch = "x86")))]
pub mod smp;
#[cfg(all(feature = "smp", not(any(target_arch = "x86_64", target_arch = "x86"))))]
#[path = "smp_portable.rs"]
pub mod smp;

#[cfg(all(feature = "smp", any(target_arch = "x86_64", target_arch = "x86")))]
pub mod smp_idt;    // APIC IPI vectors

// Debugging support modules
#[cfg(feature = "kgdb")]
pub mod kgdb;

#[cfg(feature = "kdb")]
pub mod kdb;

use boot::BootInfo;

/// Read the NUL-terminated kernel command line handed over by the
/// bootloader (`BootInfo.cmdline_addr`, in the UEFI loader pool — RAM,
/// so it is reachable through the identity map). Returns "" when absent.
fn read_cmdline(boot_info: &BootInfo) -> &'static str {
    if boot_info.cmdline_addr == 0 {
        return "";
    }
    // SAFETY: the bootloader NUL-terminates the string and guarantees the
    // pool memory stays reserved for the kernel's lifetime.
    let ptr = boot_info.cmdline_addr as *const u8;
    let mut len = 0usize;
    unsafe {
        while len < 256 && *ptr.add(len) != 0 {
            len += 1;
        }
        let bytes = core::slice::from_raw_parts(ptr, len);
        match core::str::from_utf8(bytes) {
            Ok(s) => s,
            Err(_) => "",
        }
    }
}

/// Kernel entry point – invoked by the `kernel` binary's `_start`,
/// which the bootloader jumps to after exiting UEFI boot services.
///
/// # Safety
/// Must be called exactly once, on the BSP, with a valid `BootInfo`.
pub unsafe extern "C" fn kmain(boot_info: &'static BootInfo) -> ! {
    // 0. Kernel heap FIRST: the global allocator is a gateway that
    //    fails (returns null) until `heap::init()`, so every allocator
    //    consumer (paging, phys, fbcon) must run after this point.
    mm::heap::init();

    // 0b. Early framebuffer console. The kernel runs on the UEFI identity
    //    map, so the BootInfo framebuffer is directly writable even before
    //    arch::init(). After this, every log line also lands on screen.
    crate::fbcon::init(boot_info);

    let cmdline = read_cmdline(boot_info);
    if cmdline.split_whitespace().any(|option| option == "loglevel=7") {
        common::log::set_max_level(common::Level::Debug);
        crate::log::set_console_level(common::Level::Debug);
    }
    crate::log::install();
    common::info!("Minix3-Rust 0.1.0 kernel booting on {}", arch::name());
    common::debug!("kernel: boot command line: {cmdline}");

    // 1. Physical / virtual memory and the kernel heap. This must run
    //    before architecture paging, because AArch64/RISC-V build their
    //    root page tables from frames supplied by the physical allocator.
    mm::init(boot_info);

    // 2. Bring up the architecture (GDT/IDT, paging, syscall entry,
    //    timer, serial console). Paging may replace the active kernel
    //    page-table root, so record it again for the scheduler.
    arch::init();
    crate::mm::pmap::set_kernel_pt(arch::get_cr3());

    // 2b. Initialize fixmap for special memory access (BIOS, etc.)
    mm::fixmap::init();

    // 2c. On non-x86 architectures the UEFI GOP is often Blt-only (no
    //     linear framebuffer), so fbcon cannot draw to screen. Initialise
    //     the GPU driver framework and register virtio-gpu so the kernel
    //     can display output on the QEMU display.
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    {
        match gpu::register_driver(alloc::boxed::Box::new(gpu::VirtioGpu::new())) {
            Ok(()) => common::info!("gpu: virtio-gpu registered"),
            Err(e) => common::warn!("gpu: virtio-gpu init failed: {:?}", e),
        }
    }

    // 3. Process table.
    proc::init(boot_info);

    // 3a. Initialize TSS with I/O permission bitmap
    proc::tss::init();

    // 4. Interrupt routing.
    intr::init();

    // 5. IPC bookkeeping.
    ipc::init();

    // 5b. Initialize missing syscall handlers
    kernel_missing::init();

    // 5c. Initialize VMREQUEST subsystem
    vmrequest::init();

    // 6. Initialize SMP (multi-core support) if enabled
    #[cfg(feature = "smp")]
    {
        // Minimal kernel command line handling: the boot menu entries may
        // carry `nosmp` (disable SMP entirely) or `smp` (attempt AP
        // bring-up). Default: LAPIC + CPU enumeration online, no AP start.
        let no_smp = cmdline.split_whitespace().any(|w| w == "nosmp");
        let want_aps = cmdline.split_whitespace().any(|w| w == "smp");

        if no_smp {
            common::info!("kernel: SMP disabled by command line (nosmp)");
        } else {
            common::info!("kernel: initializing SMP...");
            smp::init();

            // Enumerate available CPUs
            let cpu_count = smp::enumerate_cpus();
            common::info!("kernel: detected {} CPU(s)", cpu_count);

            if cpu_count > 1 && want_aps {
                // Get kernel page table root (CR3)
                let pgdir = arch::get_cr3();
                // Get kernel entry point for AP startup
                let kernel_entry = arch::get_kernel_entry();

                common::info!(
                    "kernel: starting APs with pgdir={:#x}, entry={:#x}",
                    pgdir,
                    kernel_entry
                );

                smp::init_with_aps(pgdir, kernel_entry);
            } else if cpu_count > 1 {
                common::info!(
                    "kernel: {} AP CPU(s) detected; pass `smp` on the command \
                     line to attempt AP bring-up",
                    cpu_count - 1
                );
            }

            common::info!(
                "kernel: SMP initialization complete, {} CPU(s) online",
                smp::get_cpu_count()
            );
        }
    }

    common::info!("kernel: initialization complete; entering scheduler");

    // 7. Unpack the initramfs into the in-kernel root filesystem. All
    //    ring-3 file access resolves through it.
    if boot_info.initrd_addr != 0 && boot_info.initrd_size != 0 {
        match rootfs::init_from_initrd(boot_info.initrd_addr, boot_info.initrd_size as usize) {
            Ok(n) => common::info!("rootfs: {} nodes from initrd at {:#x}", n, boot_info.initrd_addr),
            Err(()) => common::warn!("rootfs: failed to parse initrd"),
        }
    } else {
        common::warn!("rootfs: no initrd supplied by the bootloader");
    }

    // Interactive kernel console (keyboard echo + builtin commands) on
    // the visible display; printed after the boot log so the prompt is
    // the last thing on screen.
    crate::kconsole::init();

    // 8. Spawn the first ring-3 process (/sbin/uinit). If it fails, the
    //    kernel console remains interactive as a fallback.
    match usys::spawn_init() {
        Some(slot) => common::info!("boot: ring-3 init online in slot {}", slot),
        None => common::warn!("boot: could not spawn ring-3 init; staying on kconsole"),
    }
    // From here on the visible consoles only mirror WARN and ERROR; the
    // serial line keeps the configured log level. Kernel chatter (fork/exec/exit
    // bookkeeping) would otherwise interleave with the interactive
    // shell's output and make it unreadable.
    crate::log::set_console_level(common::Level::Warn);

    proc::schedule::run()
}
