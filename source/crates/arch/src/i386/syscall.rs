//! i386 INT 0x80 system call handler.
//!
//! On i386, user-space invokes kernel services via the `int 0x80` instruction.
//! The calling convention is:
//!   eax = system call number
//!   ebx, ecx, edx, esi, edi, ebp = arguments (up to 6)
//!   eax = return value
//!
//! The syscall number space starts at 0 (defined by the kernel).

#![allow(dead_code)]

use core::arch::asm;

/// Syscall entry point – called from the IDT gate at vector 0x80.
/// The handler is invoked with interrupts enabled and the user-space
/// register context saved on the kernel stack by the CPU's interrupt
/// mechanism. The `syscall_entry` function is placed in the `.text` section
/// so its address can be loaded into the IDT.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn syscall_entry() {
    // We need to read the saved registers from the stack.
    // When the interrupt gate fires, the CPU pushes (in order):
    //   EFLAGS, CS, EIP, error code (if present)
    // The `pusha` instruction was NOT used, so registers are in their
    // natural positions. The syscall number is in EAX.
    //
    // For a minimal implementation, we just return -ENOSYS in EAX.
    // Full syscalls are dispatched by the kernel's syscall table.

    // Read EAX (syscall number) from the stack frame.
    // The CPU has already saved EFLAGS and CS; EIP was pushed by `int`.
    // The handler is invoked via `call`, so the return address is on the stack.
    //
    // A real implementation would switch to the kernel stack (from the TSS),
    // read the syscall number, look it up in a dispatch table, and call
    // the handler function. Here we implement the skeleton.

    // Save caller-saved registers.
    asm!(
        "push eax",
        options(nostack)
    );

    // Call the kernel syscall dispatcher.
    // The dispatcher will look at the syscall number in EAX and handle it.
    // We pass a pointer to the stack frame (where EAX is saved).
    let sp: u32;
    asm!("mov {v}, esp", v = out(reg) sp, options(nostack, preserves_flags));

    // Dispatch (placeholder – the kernel will fill this in).
    dispatch_syscall(sp);

    // Restore and return to user space via iret.
    asm!("pop eax", options(nostack));
    asm!("iretd", options(nomem, preserves_flags));
}

/// Dispatch a syscall given a pointer to the register frame on the stack.
unsafe fn dispatch_syscall(_sp: u32) {
    // In a real kernel this would:
    // 1. Read the syscall number from the saved EAX on the stack.
    // 2. Read arguments from the saved EBX, ECX, EDX, ESI, EDI, EBP.
    // 3. Look up the syscall in a dispatch table.
    // 4. Call the handler function.
    // 5. Write the return value back to the saved EAX.
    //
    // For now, return -ENOSYS (-38) in the saved EAX slot.
    // We do this by writing to the stack location where EAX was saved.
    let eax_ptr = (_sp - 4) as *mut u32;
    core::ptr::write_volatile(eax_ptr, !38u32 + 1); // -38 as signed 32-bit
}

/// Initialise the INT 0x80 syscall interface.
/// The IDT entry for vector 0x80 is already set up in `idt.rs`.
pub unsafe fn init() {
    common::info!("syscall: i386 INT 0x80 initialised");
}

/// Perform a system call from kernel space (used by kernel code to make calls).
/// This is a no-op on i386 since the kernel is in the same address space.
#[inline(always)]
pub fn kernel_syscall(nr: u32, _a0: usize, _a1: usize, _a2: usize) -> i32 {
    // The kernel can call directly into syscall handlers.
    // For now this is a placeholder.
    let _ = nr;
    0
}
