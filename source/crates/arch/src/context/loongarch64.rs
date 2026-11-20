//! LoongArch64 CPU context.

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct LoongArchContext {
    pub ra: u64,
    pub sp: u64,
    pub gp: u64,
    pub tp: u64,
    pub t0: u64,
    pub t1: u64,
    pub t2: u64,
    pub t3: u64,
    pub t4: u64,
    pub t5: u64,
    pub t6: u64,
    pub t7: u64,
    pub t8: u64,
    pub s0: u64,
    pub s1: u64,
    pub s2: u64,
    pub s3: u64,
    pub s4: u64,
    pub s5: u64,
    pub s6: u64,
    pub s7: u64,
    pub s8: u64,
    pub a0: u64,
    pub a1: u64,
    pub a2: u64,
    pub a3: u64,
    pub a4: u64,
    pub a5: u64,
    pub a6: u64,
    pub a7: u64,
    pub era: u64,
    pub prmd: u64,
    pub esp: u64,
    /// Link-register alias. LoongArch has a single $ra; this mirrors it so
    /// generic code that reads `ctx.lr` (as on AArch64) sees the return
    /// address. Appended last so `switch_context`'s fixed offsets for the
    /// leading fields stay valid.
    pub lr: u64,
}

impl LoongArchContext {
    pub const fn empty() -> Self {
        Self {
            ra: 0, sp: 0, gp: 0, tp: 0,
            t0: 0, t1: 0, t2: 0, t3: 0, t4: 0, t5: 0, t6: 0, t7: 0, t8: 0,
            s0: 0, s1: 0, s2: 0, s3: 0, s4: 0, s5: 0, s6: 0, s7: 0, s8: 0,
            a0: 0, a1: 0, a2: 0, a3: 0, a4: 0, a5: 0, a6: 0, a7: 0,
            era: 0, prmd: 0, esp: 0, lr: 0,
        }
    }
}
