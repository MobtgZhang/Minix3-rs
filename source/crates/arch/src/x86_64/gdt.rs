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

#[repr(C, align(16))]
struct Tss {
    reserved0: u32,
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    reserved1: u64,
    ist1: u64,
    ist2: u64,
    ist3: u64,
    ist4: u64,
    ist5: u64,
    ist6: u64,
    ist7: u64,
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

#[link_section = ".gdt"]
static mut GDT: [GdtEntry; 7] = [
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
    rsp0: 0, rsp1: 0, rsp2: 0,
    reserved1: 0,
    ist1: 0, ist2: 0, ist3: 0, ist4: 0,
    ist5: 0, ist6: 0, ist7: 0,
    reserved2: 0,
    reserved3: 0,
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

    GDT_PTR.limit = (GDT.len() * size_of::<GdtEntry>() - 1) as u16;
    GDT_PTR.base = &raw const GDT as u64;

    super::asm::lgdt(&raw const GDT_PTR as *const u8);

    // Far jump to reload CS, then reload the data segments.
    core::arch::asm!(
        "push 0x10",
        "push rsp",
        "pushfq",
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
    unsafe { core::ptr::write_volatile(&mut TSS.rsp0, stack_top) }
}
