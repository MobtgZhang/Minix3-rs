//! LoongArch64 `syscall` instruction entry point.
//!
//! LoongArch kernel ABI (registers):
//!   $a7  = syscall number
//!   $a0..$a5 = arguments (up to 6)
//!   $a0 = return value
//!
//! The `syscall` instruction raises a synchronous exception (exception code
//! 11, Syscall). This entry saves the argument registers, calls the common
//! kernel dispatcher `syscall_dispatch(call_nr, args) -> i32`, replies in
//! $a0, advances $era past the `syscall` instruction, and executes `ertn`.
//!
//! # Hardware assumptions (not verified on real silicon)
//!
//! * Exception code 11 is `Syscall`; `ertn` returns to `$era`, which points
//!   at the faulting `syscall` instruction, so software must advance `$era`
//!   by 4 (one instruction) before returning.
//! * CSR 0x6 is `$era` (matches [`super::asm`] conventions in this crate).

extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn syscall_entry() {
    core::arch::asm!(
        // Save the six argument registers in a scratch area on the stack.
        // Layout: [sp+0]=a0 ... [sp+40]=a5, [sp+48]=era, [sp+56]=prmd,
        //         [sp+64]=usp (user sp).
        "addi.d $sp, $sp, -72",
        "st.d $a0, $sp, 0",
        "st.d $a1, $sp, 8",
        "st.d $a2, $sp, 16",
        "st.d $a3, $sp, 24",
        "st.d $a4, $sp, 32",
        "st.d $a5, $sp, 40",
        // Advance $era past `syscall` and save it for fork() to use.
        "csrrd $t0, 0x6",
        "addi.d $t0, $t0, 4",
        "st.d $t0, $sp, 48",
        // Save $prmd.
        "csrrd $t0, 0x4",
        "st.d $t0, $sp, 56",
        // Save user sp (sp before decrement = user sp + 72).
        "addi.d $t0, $sp, 72",
        "st.d $t0, $sp, 64",
        // Syscall ABI: $a7 = call number, $a0..$a5 = arguments.
        "move $t0, $a7",
        "move $a0, $t0",
        "move $a1, $sp",
        "bl {d}",
        // Return value is in $a0. Restore era/prmd, then ertn.
        "ld.d $t0, $sp, 48",
        "csrwr $t0, 0x6",
        "ld.d $t1, $sp, 56",
        "csrwr $t1, 0x4",
        "addi.d $sp, $sp, 72",   // restore user sp
        "ertn",
        d = sym syscall_dispatch,
        options(noreturn)
    );
}

/// Install the `syscall` exception vector (EENTRY) and enable the Syscall
/// exception. The vector setup itself lives in `super::asm`/trap init.
pub unsafe fn init() {
    super::asm::write_eentry(syscall_entry as *const () as u64);
    common::info!("syscall: loongarch64 syscall entry installed");
}
