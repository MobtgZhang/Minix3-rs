//! x86_64 SYSCALL/SYSRET entry point.
//!
//! The MSR configuration lives here; the actual `dispatch` routine is
//! implemented in the kernel crate (`kernel::syscall::dispatch`)
//! and resolved at link time.


use core::arch::asm;

extern "C" {
    fn syscall_dispatch(call_nr: u32, args: *const u64) -> i32;
}

#[link_section = ".text"]
#[no_mangle]
pub unsafe extern "C" fn syscall_entry() {
    asm!(
        "push rcx",
        "push rdx",
        "push rsi",
        "push rdi",
        "push r8",
        "push r9",
        "push r10",
        "push r11",
        // Syscall ABI:
        //   RAX = call number
        //   RDI, RSI, RDX, R10, R8, R9 = args
        "mov rdi, rax",
        "mov rax, rdi",
        "mov rsi, rdi",
        "mov rdx, rsi",
        "mov rcx, rdx",
        "mov r8, r10",
        "mov r9, r8",
        "call {dispatch}",
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdi",
        "pop rsi",
        "pop rdx",
        "pop rcx",
        "sysretq",
        dispatch = sym syscall_dispatch,
        options(noreturn)
    );
}

/// Configure the IA32_STAR / IA32_LSTAR / IA32_FMASK MSRs and switch
/// CS/SS to use the SYSCALL/SYSRET selectors.
pub unsafe fn init() {
    let star: u64 = 0x0018_0010;
    let lstar = syscall_entry as u64;
    let fmask: u64 = 0x200;
    super::asm::wrmsr(0xC000_0081, star);
    super::asm::wrmsr(0xC000_0082, lstar);
    super::asm::wrmsr(0xC000_0084, fmask);
}
