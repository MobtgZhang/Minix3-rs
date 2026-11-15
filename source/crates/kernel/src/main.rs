//! Kernel executable entry point.
//!
//! The microkernel implementation lives in the `kernel` library; this
//! thin binary provides the process entry symbol the bootloader jumps to.
//! The bootloader invokes `_start(&BootInfo)` using the architecture's
//! native C calling convention, so the pointer arrives in `rdi` (x86),
//! `x0` (AArch64), `a0` (RISC-V) or `$a0` (LoongArch).
//!
//! Linking: `kernel.ld` places the image at the per-architecture RAM base (see
//! `arch::kernel_phys_base`). The kernel runs on the UEFI identity map
//! captured in `BootInfo` until `arch::init()` installs its own MMU.
//!
//! The firmware stack is small (it was sized for UEFI apps), so the entry
//! code switches to a dedicated kernel stack before calling into Rust code.

#![no_std]
#![no_main]

/// Boot stack (also the initial BSP kernel stack). Lives in `.bss`.
const BOOT_STACK_SIZE: usize = 1024 * 1024;
static mut BOOT_STACK: [u8; BOOT_STACK_SIZE] = [0; BOOT_STACK_SIZE];

/// Aligned top of the boot stack.
fn boot_stack_top() -> usize {
    let top = unsafe { (&raw mut BOOT_STACK as *mut u8).add(BOOT_STACK_SIZE) as usize };
    top & !0xF
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[no_mangle]
pub extern "C" fn _start(boot_info: &'static common::boot_info::BootInfo) -> ! {
    // SAFETY: called once on the BSP before any other kernel code runs;
    // the stack is static and the bootloader never returns here.
    unsafe {
        let stack_top = boot_stack_top();
        #[cfg(target_arch = "x86_64")]
        {
            core::arch::asm!(
                // The firmware hands over with IF in an unknown state; keep
                // interrupts off until the kernel's own IRQ plumbing is up.
                "cli",
                "mov rsp, {sp}",
                "xor rbp, rbp",
                "call {entry}",
                sp = in(reg) stack_top,
                entry = in(reg) kernel::kmain as *const () as usize,
                in("rdi") boot_info as *const _ as usize,
                options(noreturn)
            );
        }
        #[cfg(target_arch = "x86")]
        {
            core::arch::asm!(
                "cli",
                "mov esp, {sp}",
                "call {entry}",
                sp = in(reg) stack_top,
                entry = in(reg) kernel::kmain as *const () as usize,
                options(noreturn)
            );
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
pub extern "C" fn _start(boot_info: &'static common::boot_info::BootInfo) -> ! {
    unsafe {
        let stack_top = boot_stack_top();
        core::arch::asm!(
            "mov sp, {sp}",
            "mov x29, xzr",
            "br {entry}",
            sp = in(reg) stack_top,
            entry = in(reg) kernel::kmain as *const () as usize,
            in("x0") boot_info as *const _ as usize,
            options(noreturn)
        );
    }
}

#[cfg(target_arch = "riscv64")]
#[no_mangle]
pub extern "C" fn _start(boot_info: &'static common::boot_info::BootInfo) -> ! {
    unsafe {
        let stack_top = boot_stack_top();
        core::arch::asm!(
            "mv sp, {sp}",
            "jr {entry}",
            sp = in(reg) stack_top,
            entry = in(reg) kernel::kmain as *const () as usize,
            in("a0") boot_info as *const _ as usize,
            options(noreturn)
        );
    }
}

#[cfg(target_arch = "loongarch64")]
#[no_mangle]
pub extern "C" fn _start(boot_info: &'static common::boot_info::BootInfo) -> ! {
    unsafe {
        let stack_top = boot_stack_top();
        core::arch::asm!(
            "move $sp, {sp}",
            "move $a0, {arg}",
            "jr {entry}",
            sp = in(reg) stack_top,
            arg = in(reg) boot_info as *const _ as usize,
            entry = in(reg) kernel::kmain as *const () as usize,
            options(noreturn)
        );
    }
}
