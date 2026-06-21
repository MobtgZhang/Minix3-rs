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

#![no_main]

pub mod boot;
pub mod crashdump;
pub mod exec;
pub mod intr;
pub mod ipc;
pub mod ipc_filter;
pub mod kernel_missing;  // Missing syscall implementations
pub mod log;
pub mod mm;
pub mod panic;
pub mod priv_;
pub mod proc;
pub mod safecopy;
pub mod security;
pub mod smp;
pub mod smp_idt;
pub mod syscall;
pub mod trace;
pub mod vmrequest;       // VMREQUEST handling for page faults
pub mod sprofile;        // Performance profiling support
pub mod vdevio;         // Device I/O vector support
pub mod watchdog;        // NMI watchdog support
pub mod table;           // Boot image table

// Debugging support modules
#[cfg(feature = "kgdb")]
pub mod kgdb;

#[cfg(feature = "kdb")]
pub mod kdb;

use boot::BootInfo;

extern "Rust" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

/// Kernel entry point – invoked by the bootloader after exiting UEFI
/// boot services.
///
/// # Safety
/// Must be called exactly once, on the BSP, with a valid `BootInfo`.
#[no_mangle]
pub unsafe extern "C" fn _start(boot_info: &'static BootInfo) -> ! {
    crate::log::install();
    common::info!("Minix3-Rust 0.1.0 kernel booting on {}", arch::name());

    // 1. Bring up the architecture (GDT/IDT, paging, syscall entry,
    //    timer, serial console).
    arch::init();

    // 2. Physical / virtual memory, kernel heap.
    mm::init(boot_info);

    // 2b. Initialize fixmap for special memory access (BIOS, etc.)
    mm::fixmap::init();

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
        common::info!("kernel: initializing SMP...");
        smp::init();
        
        // Enumerate available CPUs
        let cpu_count = smp::enumerate_cpus();
        common::info!("kernel: detected {} CPU(s)", cpu_count);
        
        // Start application processors if more than 1 CPU detected
        if cpu_count > 1 {
            // Get kernel page table root (CR3)
            let pgdir = arch::get_cr3();
            // Get kernel entry point for AP startup
            let kernel_entry = arch::get_kernel_entry();
            
            common::info!("kernel: starting APs with pgdir={:#x}, entry={:#x}", 
                         pgdir, kernel_entry);
            
            smp::init_with_aps(pgdir, kernel_entry);
        }
        
        common::info!("kernel: SMP initialization complete, {} CPU(s) online", 
                      smp::get_cpu_count());
    }

    common::info!("kernel: initialization complete; entering scheduler");
    proc::schedule::run()
}
