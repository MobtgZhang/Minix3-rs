//! i386 Global Descriptor Table.
//!
//! Adapts the x86_64 GDT for 32-bit protected mode:
//! - 8-byte GDT entries (no 64-bit base split)
//! - Standard flat selectors: 0x08 (kernel code), 0x10 (kernel data), 0x1B (user code), 0x23 (user data)
//! - A minimal 16-byte TSS for ring 0 stack switching

#![allow(dead_code)]

use core::mem::size_of;

use super::asm::{lgdt, ltr};

/// GDT entry – 8 bytes on i386 (2-byte limit, 4-byte base, 1-byte access, 1-byte granularity).
#[derive(Copy, Clone, Debug)]
#[repr(C, packed)]
struct GdtEntry {
    limit_low:  u16,
    base_low:   u16,
    base_mid:   u8,
    access:     u8,
    granularity: u8,
    base_high:  u8,
}

/// GDT pointer – passed to LGDT.
#[repr(C, packed)]
struct GdtPtr {
    limit: u16,
    base:  u32,
}

/// i386 TSS – simplified, 16 bytes (just enough for esp0 / TSS selector loading).
#[repr(C, packed)]
struct Tss16 {
    prev:   u16,
    esp0:   u32,
    ss0:    u16,
    _reserved: u16,
}

#[link_section = ".gdt"]
static mut GDT: [GdtEntry; 7] = [
    // 0x00: null descriptor
    GdtEntry { limit_low: 0, base_low: 0, base_mid: 0, access: 0, granularity: 0, base_high: 0 },
    // 0x08: kernel code (base=0, limit=0xFFFFF, DPL=0, present, exec/read, 32-bit)
    GdtEntry {
        limit_low:  0xFFFF,
        base_low:   0x0000,
        base_mid:   0x00,
        access:     0x9A, // present=1, DPL=0, S=1, type=0x0A (code, conforming=0, readable=1, accessed=0)
        granularity: 0xCF, // G=1, DB=1 (32-bit), L=0, limit_high=0xF
        base_high:  0x00,
    },
    // 0x10: kernel data (base=0, limit=0xFFFFF, DPL=0, present, read/write, 32-bit)
    GdtEntry {
        limit_low:  0xFFFF,
        base_low:   0x0000,
        base_mid:   0x00,
        access:     0x92, // present=1, DPL=0, S=1, type=0x02 (data, expand-down=0, writable=1, accessed=0)
        granularity: 0xCF,
        base_high:  0x00,
    },
    // 0x18: user code (base=0, limit=0xFFFFF, DPL=3, present, exec/read)
    GdtEntry {
        limit_low:  0xFFFF,
        base_low:   0x0000,
        base_mid:   0x00,
        access:     0xFA, // DPL=3
        granularity: 0xCF,
        base_high:  0x00,
    },
    // 0x20: user data (base=0, limit=0xFFFFF, DPL=3, present, read/write)
    GdtEntry {
        limit_low:  0xFFFF,
        base_low:   0x0000,
        base_mid:   0x00,
        access:     0xF2, // DPL=3
        granularity: 0xCF,
        base_high:  0x00,
    },
    // 0x28: TSS (16-bit, busy=0, DPL=0, present)
    GdtEntry {
        limit_low:  (size_of::<Tss16>() - 1) as u16,
        base_low:   0x0000,
        base_mid:   0x00,
        access:     0x89, // type=0x09 (32-bit TSS, busy=0)
        granularity: 0x40, // G=0, DB=0 (16-bit)
        base_high:  0x00,
    },
    // 0x30: TSS high dword (base bits 24..31)
    GdtEntry {
        limit_low:  0x0000,
        base_low:   0x0000,
        base_mid:   0x00,
        access:     0x00,
        granularity: 0x00,
        base_high:  0x00,
    },
];

#[link_section = ".tss"]
static mut TSS: Tss16 = Tss16 {
    prev: 0,
    esp0: 0,
    ss0: 0x10,
    _reserved: 0,
};

#[link_section = ".gdt_ptr"]
static mut GDT_PTR: GdtPtr = GdtPtr { limit: 0, base: 0 };

/// Install the GDT and TSS, then perform a far jump to reload the segment registers.
pub unsafe fn init() {
    let tss_addr = &raw const TSS as usize;

    // Fill in the TSS base address in the TSS descriptor (entry 5).
    GDT[5].base_low  = (tss_addr & 0xFFFF) as u16;
    GDT[5].base_mid  = ((tss_addr >> 16) & 0xFF) as u8;
    GDT[5].base_high = ((tss_addr >> 24) & 0xFF) as u8;
    // Limit is already set statically.

    // Write the TSS base into the high entry (bits 24..31 of the 32-bit base).
    GDT[6].base_high = ((tss_addr >> 24) & 0xFF) as u8;

    // Set up the GDT pointer.
    GDT_PTR.limit = (GDT.len() * size_of::<GdtEntry>() - 1) as u16;
    GDT_PTR.base  = &raw const GDT as u32;

    lgdt(&raw const GDT_PTR as *const u8);

    // Far jump to reload CS with the kernel code selector (0x08).
    core::arch::asm!(
        "push 0x08",
        "push 2f",
        "retf",
        "2:",
        // Reload all data segment registers with kernel data selector 0x10.
        "mov ax, 0x10",
        "mov ds, ax",
        "mov es, ax",
        "mov fs, ax",
        "mov gs, ax",
        "mov ss, ax",
        options(preserves_flags)
    );

    // Load the task register with the TSS selector (0x28).
    ltr(0x28);

    common::info!("gdt: i386 GDT installed ({} entries)", GDT.len());
}

/// Set the kernel stack pointer (ESP0) for ring 0.
pub fn set_rsp0(esp: u32) {
    unsafe {
        // TSS layout (packed): prev @0, esp0 @2, ss0 @6, reserved @8.
        let esp0_ptr: *mut u32 = (&raw mut TSS as *mut u8).add(2) as *mut u32;
        core::ptr::write_unaligned(esp0_ptr, esp);
    }
}
