//! x86_64 Global Descriptor Table.


use core::mem::size_of;

#[derive(Copy, Clone, Debug)]
#[repr(C, packed)]
struct GdtEntry {
    limit_low: u16,
    base_low: u16,
    base_mid: u8,
    access: u8,
    granularity: u8,
    base_high: u8,
}

#[repr(C, packed)]
struct GdtPtr {
    limit: u16,
    base: u64,
}

/// x86-64 Task State Segment. Field offsets are fixed by hardware — `rsp0`
/// begins at byte 4, which is not 8-byte aligned — so the 64-bit entries are
/// stored as `u32` halves; a `repr(C)` struct with `u64` fields would place
/// `rsp0` at offset 8 and the CPU would read garbage for its kernel stack.
#[repr(C, align(16))]
struct Tss {
    reserved0: u32, // bytes 0-3
    rsp0_lo: u32,   // bytes 4-7
    rsp0_hi: u32,   // bytes 8-11
    rsp1_lo: u32,
    rsp1_hi: u32,
    rsp2_lo: u32,
    rsp2_hi: u32,
    reserved1: u32, // bytes 28-31
    ist1_lo: u32,
    ist1_hi: u32,
    ist2_lo: u32,
    ist2_hi: u32,
    ist3_lo: u32,
    ist3_hi: u32,
    ist4_lo: u32,
    ist4_hi: u32,
    ist5_lo: u32,
    ist5_hi: u32,
    ist6_lo: u32,
    ist6_hi: u32,
    ist7_lo: u32,
    ist7_hi: u32,
    reserved2: u32, // bytes 88-91
    iomap_base: u16,
}

const GDT_ENTRIES: usize = 7;
#[link_section = ".gdt"]
static mut GDT: [GdtEntry; GDT_ENTRIES] = [
    GdtEntry { limit_low: 0, base_low: 0, base_mid: 0, access: 0, granularity: 0, base_high: 0 },
    // 0x08: kernel 64-bit code
    GdtEntry { limit_low: 0xFFFF, base_low: 0, base_mid: 0, access: 0x9A, granularity: 0xAF, base_high: 0 },
    // 0x10: kernel data
    GdtEntry { limit_low: 0xFFFF, base_low: 0, base_mid: 0, access: 0x92, granularity: 0xCF, base_high: 0 },
    // 0x18: user 64-bit code
    GdtEntry { limit_low: 0xFFFF, base_low: 0, base_mid: 0, access: 0xFA, granularity: 0xAF, base_high: 0 },
    // 0x20: user data
    GdtEntry { limit_low: 0xFFFF, base_low: 0, base_mid: 0, access: 0xF2, granularity: 0xCF, base_high: 0 },
    // 0x28: TSS low
    GdtEntry { limit_low: 0, base_low: 0, base_mid: 0, access: 0x89, granularity: 0x40, base_high: 0 },
    // 0x30: TSS high
    GdtEntry { limit_low: 0, base_low: 0, base_mid: 0, access: 0, granularity: 0, base_high: 0 },
];

#[link_section = ".tss"]
static mut TSS: Tss = Tss {
    reserved0: 0,
    rsp0_lo: 0, rsp0_hi: 0,
    rsp1_lo: 0, rsp1_hi: 0,
    rsp2_lo: 0, rsp2_hi: 0,
    reserved1: 0,
    ist1_lo: 0, ist1_hi: 0,
    ist2_lo: 0, ist2_hi: 0,
    ist3_lo: 0, ist3_hi: 0,
    ist4_lo: 0, ist4_hi: 0,
    ist5_lo: 0, ist5_hi: 0,
    ist6_lo: 0, ist6_hi: 0,
    ist7_lo: 0, ist7_hi: 0,
    reserved2: 0,
    iomap_base: 0,
};

#[link_section = ".gdt_ptr"]
static mut GDT_PTR: GdtPtr = GdtPtr { limit: 0, base: 0 };

/// Install the GDT and TSS.
pub unsafe fn init() {
    let tss_ptr = &raw const TSS as u64;
    let tss_size = (size_of::<Tss>() - 1) as u16;
    GDT[5].limit_low = tss_size;
    GDT[5].base_low = tss_ptr as u16;
    GDT[5].base_mid = (tss_ptr >> 16) as u8;
    GDT[5].base_high = (tss_ptr >> 24) as u8;
    let tss_hi = tss_ptr >> 32;
    GDT[6].limit_low = tss_hi as u16;
    GDT[6].base_low = (tss_hi >> 16) as u16;

    GDT_PTR.limit = (GDT_ENTRIES * size_of::<GdtEntry>() - 1) as u16;
    GDT_PTR.base = &raw const GDT as u64;

    super::asm::lgdt(&raw const GDT_PTR as *const u8);

    // Far jump to reload CS, then reload the data segments.
    // The far return pops exactly (RIP, CS), so the sequence pushes
    // exactly two qwords: the new CS and the return address. Anything
    // extra pushed here would be *never popped* and would shift the
    // stack for the rest of `init()`.
    core::arch::asm!(
        "push 0x08",
        "lea rax, [rip + 2f]",
        "push rax",
        "retfq",
        "2:",
        "mov ax, 0x10",
        "mov ds, ax",
        "mov es, ax",
        "mov fs, ax",
        "mov gs, ax",
        "mov ss, ax",
        options(preserves_flags)
    );

    super::asm::ltr(0x28);
}

/// Set the kernel stack used by ring 0.
pub fn set_rsp0(stack_top: u64) {
    unsafe {
        // rsp0 spans bytes 4-11 of the TSS (see the layout note above).
        core::ptr::write_volatile(&raw mut TSS.rsp0_lo as *mut u32, stack_top as u32);
        core::ptr::write_volatile(&raw mut TSS.rsp0_hi as *mut u32, (stack_top >> 32) as u32);
    }
}
