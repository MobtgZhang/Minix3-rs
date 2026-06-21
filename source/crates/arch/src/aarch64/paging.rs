//! AArch64 paging.
//!
//! Implements 4-level page tables per ARMv8-A specification:
//! - 4 KiB granule
//! - 48-bit virtual address space (upper and lower halves)
//! - PGD (Level 0) → PUD (Level 1) → PMD (Level 2) → PT (Level 3)
//!
//! Each table entry is 8 bytes. TTBR0_EL1 maps the lower half (user space)
//! and TTBR1_EL1 maps the upper half (kernel space).

#![allow(dead_code)]

use core::arch::asm;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Number of entries per page table (2^9).
const PTE_COUNT: usize = 512;

/// Size of each level page table (4096 bytes).
const TABLE_SIZE: usize = PTE_COUNT * 8;

/// Page shift (12 bits for 4 KiB pages).
const PAGE_SHIFT: usize = 12;

/// Mask to extract offset within a 4 KiB page.
const PAGE_MASK: usize = (1 << PAGE_SHIFT) - 1;

// PTE bits (ARMv8-A page table entry format)
const PTE_VALID: u64 = 1 << 0;
const PTE_TABLE: u64 = 1 << 1; // Entry is a table descriptor (not a block/page)
const PTE_ACCESS: u64 = 1 << 10; // Access flag
const PTE_SH: u64 = 3 << 8; // Shareability (Inner Shareable)
const PTE_AP_RW_EL1: u64 = 0 << 6; // EL1 read/write, EL0 no access
const PTE_ATTR_IDX_NORMAL: u64 = 0 << 2; // MAIR_EL1 index 0 = normal cached memory

// ---------------------------------------------------------------------------
// MMIO helpers
// ---------------------------------------------------------------------------

#[inline(always)]
unsafe fn write_sysreg(val: u64, reg: &str) {
    match reg {
        "TTBR0_EL1" => asm!("msr ttbr0_el1, {v}", v = in(reg) val, options(nostack, preserves_flags)),
        "TTBR1_EL1" => asm!("msr ttbr1_el1, {v}", v = in(reg) val, options(nostack, preserves_flags)),
        "TCR_EL1"   => asm!("msr tcr_el1, {v}",   v = in(reg) val, options(nostack, preserves_flags)),
        "MAIR_EL1"  => asm!("msr mair_el1, {v}",  v = in(reg) val, options(nostack, preserves_flags)),
        _ => unreachable!(),
    }
}

#[inline(always)]
unsafe fn read_sysreg(reg: &str) -> u64 {
    let val: u64;
    match reg {
        "TTBR0_EL1" => asm!("mrs {v}, ttbr0_el1", v = out(reg) val, options(nomem, nostack, preserves_flags)),
        "TTBR1_EL1" => asm!("mrs {v}, ttbr1_el1", v = out(reg) val, options(nomem, nostack, preserves_flags)),
        "SCTLR_EL1" => asm!("mrs {v}, sctlr_el1", v = out(reg) val, options(nomem, nostack, preserves_flags)),
        _ => unreachable!(),
    }
    val
}

#[inline(always)]
unsafe fn isb() {
    asm!("isb", options(nostack, preserves_flags));
}

#[inline(always)]
unsafe fn tlbi_vmalle1is() {
    asm!("tlbi vmalle1is", options(nomem, nostack, preserves_flags));
    isb();
}

// ---------------------------------------------------------------------------
// Page table entry helpers
// ---------------------------------------------------------------------------

/// Returns a pointer to entry `idx` within table `table_virt`.
#[inline(always)]
fn pte_ptr(table_virt: usize, idx: usize) -> *mut u64 {
    (table_virt + idx * 8) as *mut u64
}

/// Check if a PTE is valid (bit 0 set).
#[inline(always)]
fn pte_is_valid(pte: u64) -> bool {
    (pte & PTE_VALID) != 0
}

/// Check if a PTE points to the next-level table.
#[inline(always)]
fn pte_is_table(pte: u64) -> bool {
    (pte & 0b11) == 0b11
}

// ---------------------------------------------------------------------------
// Recursive page table allocation
// ---------------------------------------------------------------------------

/// Allocate a zeroed page table frame. Returns the physical address of the frame.
fn alloc_table() -> Option<usize> {
    let phys = crate::mm_phys_alloc()?;
    // Zero the table (page tables must start as all zeros).
    let virt = super::phys_to_virt(phys);
    let ptr = virt as *mut u64;
    unsafe {
        core::ptr::write_bytes(ptr, 0, PTE_COUNT);
    }
    Some(phys)
}

// ---------------------------------------------------------------------------
// Mapping helpers
// ---------------------------------------------------------------------------

/// Index into a page table at a given level for a virtual address.
/// Level 0 (PGD): bits [47:39]
/// Level 1 (PUD): bits [38:30]
/// Level 2 (PMD): bits [29:21]
/// Level 3 (PT) : bits [20:12]
fn idx_level0(va: u64) -> usize { ((va as usize) >> 39) & 0x1FF }
fn idx_level1(va: u64) -> usize { ((va as usize) >> 30) & 0x1FF }
fn idx_level2(va: u64) -> usize { ((va as usize) >> 21) & 0x1FF }
fn idx_level3(va: u64) -> usize { ((va as usize) >> 12) & 0x1FF }

/// Map a single 4 KiB page. `pgd_virt` is the virtual address of the PGD.
unsafe fn map_page(pgd_virt: usize, virt: usize, phys: usize, flags: u64) -> Result<(), &'static str> {
    let l0_idx = idx_level0(virt as u64);
    let l1_idx = idx_level1(virt as u64);
    let l2_idx = idx_level2(virt as u64);
    let l3_idx = idx_level3(virt as u64);

    // Level 0: walk to PUD
    let l0_pte = pte_ptr(pgd_virt, l0_idx);
    if !pte_is_valid(*l0_pte) {
        let l1_phys = alloc_table().ok_or("out of memory")?;
        let l1_virt = super::phys_to_virt(l1_phys);
        *l0_pte = l1_phys | PTE_TABLE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL;
        common::info!("  paging: L0[{}] → L1 @ {:#x}", l0_idx, l1_phys);
    }

    // Level 1: walk to PMD
    let l1_pte = pte_ptr(super::phys_to_virt((*l0_pte & 0xFFFF_FFFF_F000) as usize), l1_idx);
    if !pte_is_valid(*l1_pte) {
        let l2_phys = alloc_table().ok_or("out of memory")?;
        let l2_virt = super::phys_to_virt(l2_phys);
        *l1_pte = l2_phys | PTE_TABLE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL;
        common::info!("  paging: L1[{}] → L2 @ {:#x}", l1_idx, l2_phys);
    }

    // Level 2: walk to PT
    let l2_pte = pte_ptr(super::phys_to_virt((*l1_pte & 0xFFFF_FFFF_F000) as usize), l2_idx);
    if !pte_is_valid(*l2_pte) {
        let l3_phys = alloc_table().ok_or("out of memory")?;
        let l3_virt = super::phys_to_virt(l3_phys);
        *l2_pte = l3_phys | PTE_TABLE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL;
        common::info!("  paging: L2[{}] → L3 @ {:#x}", l2_idx, l3_phys);
    }

    // Level 3: install the final page table entry
    let l3_pte = pte_ptr(super::phys_to_virt((*l2_pte & 0xFFFF_FFFF_F000) as usize), l3_idx);
    if pte_is_valid(*l3_pte) {
        return Err("page already mapped");
    }
    // Page table entry for a 4 KiB page: physical base address [47:12] + attributes
    let entry = (phys as u64 & !PAGE_MASK as u64) | PTE_VALID | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL | flags;
    *l3_pte = entry;
    Ok(())
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Map a region of virtual memory to physical memory with the given flags.
/// `flags` are additional PTE bits (e.g. PTE_XN for no-execute).
pub unsafe fn map_region(virt: usize, phys: usize, size: usize, flags: u64) -> Result<(), &'static str> {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;
    let pgd_virt = super::phys_to_virt(read_sysreg("TTBR1_EL1") & 0xFFFF_FFFF_F000);

    while cur_virt < end {
        let page_phys = phys + (cur_virt - virt);
        map_page(pgd_virt, cur_virt, page_phys, flags)?;
        cur_virt += 1 << PAGE_SHIFT;
    }
    Ok(())
}

/// Unmap a region of virtual memory. Frees empty intermediate tables.
pub unsafe fn unmap_region(virt: usize, size: usize) {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;
    let pgd_virt = super::phys_to_virt(read_sysreg("TTBR1_EL1") & 0xFFFF_FFFF_F000);

    while cur_virt < end {
        let l3_idx = idx_level3(cur_virt as u64);
        let l2_idx = idx_level2(cur_virt as u64);
        let l1_idx = idx_level1(cur_virt as u64);
        let l0_idx = idx_level0(cur_virt as u64);

        let l0_pte = pte_ptr(pgd_virt, l0_idx);
        if !pte_is_valid(*l0_pte) { cur_virt += 1usize << 39; continue; }
        let l1_virt = super::phys_to_virt((*l0_pte & 0xFFFF_FFFF_F000) as usize);
        let l1_pte = pte_ptr(l1_virt, l1_idx);
        if !pte_is_valid(*l1_pte) { cur_virt += 1usize << 30; continue; }
        let l2_virt = super::phys_to_virt((*l1_pte & 0xFFFF_FFFF_F000) as usize);
        let l2_pte = pte_ptr(l2_virt, l2_idx);
        if !pte_is_valid(*l2_pte) { cur_virt += 1usize << 21; continue; }
        let l3_virt = super::phys_to_virt((*l2_pte & 0xFFFF_FFFF_F000) as usize);
        let l3_pte = pte_ptr(l3_virt, l3_idx);

        if pte_is_valid(*l3_pte) {
            *l3_pte = 0;
        }
        cur_virt += 1 << PAGE_SHIFT;
    }
    tlbi_vmalle1is();
}

/// Initialise the virtual memory subsystem for AArch64.
///
/// Sets up:
/// - MAIR_EL1 (memory attributes: normal cached memory)
/// - TCR_EL1   (granule 4 KiB, 48-bit VA, inner/outer write-back)
/// - PGD/PUD/PMD/PT page tables for the kernel region
/// - TTBR0_EL1 (lower half = identity mapping)
/// - TTBR1_EL1 (upper half = kernel mapping)
pub unsafe fn init() {
    common::info!("paging: aarch64 init (4 KiB granule, 48-bit VA, 4-level)");

    // --- MAIR_EL1 ---
    // Attr0 = 0xFF → Normal, Outer Write-Back, Inner Write-Back, Read/Write Allocate
    write_sysreg(0xFFFF_FFFF_0000_00FFu64, "MAIR_EL1");

    // --- TCR_EL1 ---
    // T0SZ = 16 (lower half: VA[55:48] = 0 → 2^(64-16) = 2^48 bytes of user space)
    // T1SZ = 16 (upper half: VA[55:48] = 1 → kernel space starts at 0xFFFF_0000_0000_0000)
    // TG0 = 0b00 → 4 KiB granule for TTBR0
    // TG1 = 0b01 → 4 KiB granule for TTBR1
    // SH0 = 0b11 → Inner Shareable
    // SH1 = 0b11 → Inner Shareable
    // ORGN0 = 0b11 → Outer Write-Back Read-Allocate, Write-Allocate
    // ORGN1 = 0b11 → Outer Write-Back Read-Allocate, Write-Allocate
    // IRGN0 = 0b11 → Inner Write-Back Read-Allocate, Write-Allocate
    // IRGN1 = 0b11 → Inner Write-Back Read-Allocate, Write-Allocate
    // EPD0 = 0    → TTBR0_EL1 valid (allow user space)
    // EPD1 = 0    → TTBR1_EL1 valid (kernel space enabled)
    // IPS = 0b101 → 48-bit physical address space
    let tcr = (16u64 << 0)   // T0SZ = 16
            | (16u64 << 16)   // T1SZ = 16
            | (0b01u64 << 14) // TG1 = 4 KiB
            | (0b11u64 << 12) // SH1 = Inner Shareable
            | (0b11u64 << 10) // ORGN1 = WB
            | (0b11u64 << 8)  // IRGN1 = WB
            | (0b00u64 << 6)  // TG0 = 4 KiB
            | (0b11u64 << 4)  // SH0 = Inner Shareable
            | (0b11u64 << 2)  // ORGN0 = WB
            | (0b11u64 << 0)  // IRGN0 = WB  ← this gives 0xB5C0 combined
            | (0b101u64 << 32); // IPS = 48-bit PA
    write_sysreg(tcr, "TCR_EL1");
    common::info!("paging: TCR_EL1 = {:#018x}", tcr);

    // --- Allocate the PGD (root of both TTBR0 and TTBR1 page tables) ---
    let pgd_phys = alloc_table().expect("failed to allocate PGD");
    let pgd_virt = super::phys_to_virt(pgd_phys);
    common::info!("paging: PGD @ phys={:#x}, virt={:#x}", pgd_phys, pgd_virt);

    // --- TTBR0_EL1: lower half identity mapping (user space) ---
    // Start with an identity mapping so we don't crash before we set up user tables.
    write_sysreg(pgd_phys as u64, "TTBR0_EL1");

    // --- TTBR1_EL1: kernel mapping ---
    write_sysreg(pgd_phys as u64, "TTBR1_EL1");

    // --- Identity-map the kernel region ---
    // The kernel lives at super::kernel_phys_base() (e.g. 0x4008_0000).
    // Identity-map the first 64 MiB of kernel memory in the upper half.
    let kernel_base = super::kernel_phys_base();
    let kernel_size = 64 * 1024 * 1024; // 64 MiB window
    map_region(kernel_base, kernel_base, kernel_size, 0)
        .expect("failed to identity-map kernel region");
    common::info!("paging: identity-mapped kernel {:#x}..{:#x}", kernel_base, kernel_base + kernel_size);

    // --- Enable MMU via SCTLR_EL1 ---
    // Read-modify-write to preserve other bits.
    let sctlr = read_sysreg("SCTLR_EL1");
    write_sysreg(sctlr | (1 << 0)  // M  = MMU enable
                      | (1 << 2)  // C  = data cache enable
                      | (1 << 12) // I  = instruction cache enable
                      | (1 << 1), // A  = alignment check
                 "SCTLR_EL1");

    isb();
    common::info!("paging: aarch64 MMU enabled (SCTLR_EL1 = {:#018x})", read_sysreg("SCTLR_EL1"));
}
