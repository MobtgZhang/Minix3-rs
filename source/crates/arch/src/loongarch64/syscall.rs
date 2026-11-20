//! Install the common LoongArch interrupt and exception entry.

pub unsafe fn init() {
    unsafe {
        core::arch::asm!(
            "csrxchg {enable}, {mask}, 0x2",
            enable = inout(reg) 1u64 => _,
            mask = in(reg) 1u64,
            options(nostack),
        );
        super::asm::write_ecfg(super::asm::read_ecfg() & (1 << 11));
        super::asm::write_eentry(super::usermode::trap_entry as *const () as u64);
    }
}
