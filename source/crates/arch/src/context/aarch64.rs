//! AArch64 CPU context.

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct Aarch64Context {
    /// x0..x29
    pub gpr: [u64; 30],
    /// Link register
    pub lr: u64,
    /// Saved program counter (ELR_EL1)
    pub elr: u64,
    /// Saved program state (SPSR_EL1)
    pub spsr: u64,
    /// Stack pointer (SP_EL0)
    pub sp: u64,
    /// Frame pointer (x29 alias)
    pub fp: u64,
    /// Program counter alias
    pub pc: u64,
    /// Callee-saved low halves of v8..v15, preserved at a kernel task switch.
    pub simd: [u64; 8],
    /// Floating-point control register.
    pub fpcr: u64,
}

impl Aarch64Context {
    pub const fn empty() -> Self {
        Self {
            gpr: [0; 30],
            lr: 0,
            elr: 0,
            spsr: 0,
            sp: 0,
            fp: 0,
            pc: 0,
            simd: [0; 8],
            fpcr: 0,
        }
    }
}
