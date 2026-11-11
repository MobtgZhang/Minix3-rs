//! i386 INT 0x80 system call handler.
//!
//! On i386, user-space invokes kernel services via the `int 0x80` instruction.
//! The calling convention is:
//!   eax = system call number
//!   ebx, ecx, edx, esi, edi, ebp = arguments (up to 6)
//!   eax = return value
//!
//! The syscall number space starts at 0 (defined by the kernel).
//!
//! The IDT trap gate at vector 0x80 (installed by `idt.rs`) pushes SS/ESP/
//! EFLAGS/CS/EIP and transfers to `syscall_entry` with the user general
//! registers still intact, so the number and arguments can be read straight
//! from the registers and forwarded to the common kernel dispatcher
//! `syscall_dispatch(call_nr, args) -> i32`. The return value is written
//! back into EAX before `iretd` (performed by the IDT handler in `idt.rs`).

use core::arch::asm;

extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

/// Syscall entry point – called from the IDT gate at vector 0x80.
#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn syscall_entry() {
    // User registers are still intact on entry via the interrupt gate.
    let nr: u32;
    let a0: u32;
    let a1: u32;
    let a2: u32;
    let a3: u32;
    let a4: u32;
    let a5: u32;
    asm!(
        "mov {nr}, eax",
        "mov {a0}, ebx",
        "mov {a1}, ecx",
        "mov {a2}, edx",
        "mov {a3}, esi",
        "mov {a4}, edi",
        "mov {a5}, ebp",
        nr = out(reg) nr,
        a0 = out(reg) a0,
        a1 = out(reg) a1,
        a2 = out(reg) a2,
        a3 = out(reg) a3,
        a4 = out(reg) a4,
        a5 = out(reg) a5,
        options(nostack, preserves_flags)
    );

    let args: [u64; 6] = [
        a0 as u64, a1 as u64, a2 as u64, a3 as u64, a4 as u64, a5 as u64,
    ];
    let ret: i32 = syscall_dispatch(nr, args.as_ptr());

    // Write the return value back into EAX; `idt.rs::syscall_handler`
    // follows this call with `iretd`, returning to user space.
    asm!("mov eax, {0}", in(reg) ret, options(nostack, preserves_flags));
}

/// Initialise the INT 0x80 syscall interface.
/// The IDT entry for vector 0x80 is already set up in `idt.rs`.
pub unsafe fn init() {
    common::info!("syscall: i386 INT 0x80 initialised");
}

/// Perform a system call from kernel space (used by kernel code to make
/// calls). Dispatches to the common syscall dispatcher with up to three
/// arguments; remaining arguments are zero.
#[inline(always)]
pub fn kernel_syscall(nr: u32, a0: usize, a1: usize, a2: usize) -> i32 {
    let args: [u64; 6] = [a0 as u64, a1 as u64, a2 as u64, 0, 0, 0];
    unsafe { syscall_dispatch(nr, args.as_ptr()) }
}
