//! x86_64 CPU context.

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct X86_64Context {
    /// General-purpose registers.
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rax: u64,
    /// Saved RFLAGS.
    pub rflags: u64,
    /// Return address (will be popped by `ret`).
    pub rip: u64,
    /// User stack pointer.
    pub rsp: u64,
    /// Saved by hardware on entry.
    pub ss: u64,
}

impl X86_64Context {
    pub const fn empty() -> Self {
        Self {
            r15: 0, r14: 0, r13: 0, r12: 0, rbp: 0, rbx: 0,
            r11: 0, r10: 0, r9: 0, r8: 0, rcx: 0, rdx: 0,
            rsi: 0, rdi: 0, rax: 0, rflags: 0x202, rip: 0,
            rsp: 0, ss: 0,
        }
    }
}
