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
const PAGE_SIZE: usize = 1 << PAGE_SHIFT;

/// Mask to extract offset within a 4 KiB page.
const PAGE_MASK: usize = (1 << PAGE_SHIFT) - 1;

// PTE bits (ARMv8-A page table entry format)
const PTE_VALID: u64 = 1 << 0;
const PTE_TYPE_BLOCK: u64 = 0b01; // Block descriptor, L1/L2 only
const PTE_TYPE_TABLE: u64 = 0b11; // Table descriptor, L0/L1/L2
const PTE_TYPE_PAGE: u64 = 0b11;  // Page descriptor, L3 only
const PTE_ACCESS: u64 = 1 << 10; // Access flag
const PTE_SH: u64 = 3 << 8; // Shareability (Inner Shareable)
const PTE_AP_RW_EL1: u64 = 0 << 6; // EL1 read/write, EL0 no access
const PTE_ATTR_IDX_NORMAL: u64 = 0 << 2; // MAIR_EL1 index 0 = normal cached memory
const PTE_ATTR_IDX_DEVICE: u64 = 1 << 2; // MAIR_EL1 index 1 = device memory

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
        "SCTLR_EL1" => asm!("msr sctlr_el1, {v}", v = in(reg) val, options(nostack, preserves_flags)),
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
///
/// Page tables are manipulated through *physical* pointers while the MMU is
/// still off, and the identity window maps all RAM afterwards. Never use the
/// upper-half `phys_to_virt` address here: TTBR1 has not been programmed yet.
fn alloc_table() -> Option<usize> {
    let phys = unsafe { crate::mm_phys_alloc() }?;
    let ptr = phys as *mut u64;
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

/// Map a single 4 KiB page. `pgd_phys` is the *physical* address of the PGD.
/// The kernel's identity window maps all RAM, so physical pointers remain
/// valid during and after MMU setup.
unsafe fn map_page(pgd_phys: usize, virt: usize, phys: usize, flags: u64) -> Result<(), &'static str> {
    let l0_idx = idx_level0(virt as u64);
    let l1_idx = idx_level1(virt as u64);
    let l2_idx = idx_level2(virt as u64);
    let l3_idx = idx_level3(virt as u64);

    // Level 0: walk to PUD
    let l0_pte = pte_ptr(pgd_phys, l0_idx);
    if !pte_is_valid(*l0_pte) {
        let l1_phys = alloc_table().ok_or("out of memory")?;
        *l0_pte = (l1_phys as u64) | PTE_TYPE_TABLE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL;

    }

    // Level 1: walk to PMD
    let l1_phys = (*l0_pte & 0xFFFF_FFFF_F000) as usize;
    let l1_pte = pte_ptr(l1_phys, l1_idx);
    if !pte_is_valid(*l1_pte) {
        let l2_phys = alloc_table().ok_or("out of memory")?;
        *l1_pte = (l2_phys as u64) | PTE_TYPE_TABLE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL;

    }

    // Level 2: walk to PT
    let l2_phys = (*l1_pte & 0xFFFF_FFFF_F000) as usize;
    let l2_pte = pte_ptr(l2_phys, l2_idx);
    if !pte_is_valid(*l2_pte) {
        let l3_phys = alloc_table().ok_or("out of memory")?;
        *l2_pte = (l3_phys as u64) | PTE_TYPE_TABLE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL;

    }

    // Level 3: install the final page table entry
    let l3_phys = (*l2_pte & 0xFFFF_FFFF_F000) as usize;
    let l3_pte = pte_ptr(l3_phys, l3_idx);
    if pte_is_valid(*l3_pte) {
        return Err("page already mapped");
    }
    // Page table entry for a 4 KiB page: physical base address [47:12] + attributes
    let entry = (phys as u64 & !PAGE_MASK as u64) | PTE_TYPE_PAGE | PTE_ACCESS | PTE_SH | PTE_AP_RW_EL1 | PTE_ATTR_IDX_NORMAL | flags;
    *l3_pte = entry;
    Ok(())
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Map a region of virtual memory to physical memory with the given flags.
/// `flags` are additional PTE bits (e.g. PTE_XN for no-execute).
pub unsafe fn map_region(virt: usize, phys: usize, size: usize, flags: u64) -> Result<(), &'static str> {
    let pgd_phys = (read_sysreg("TTBR1_EL1") & 0xFFFF_FFFF_F000) as usize;
    map_region_with_root(pgd_phys, virt, phys, size, flags)
}

/// Map a region using an explicit root table. Used during initial MMU setup
/// before TTBR1 has been programmed.
pub unsafe fn map_region_with_root(
    pgd_phys: usize,
    virt: usize,
    phys: usize,
    size: usize,
    flags: u64,
) -> Result<(), &'static str> {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;

    while cur_virt < end {
        let page_phys = phys + (cur_virt - virt);
        map_page(pgd_phys, cur_virt, page_phys, flags)?;
        cur_virt += 1 << PAGE_SHIFT;
    }
    Ok(())
}

/// Unmap a region of virtual memory. Frees empty intermediate tables.
pub unsafe fn unmap_region(virt: usize, size: usize) {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;
    let pgd_phys = (read_sysreg("TTBR1_EL1") & 0xFFFF_FFFF_F000) as usize;

    while cur_virt < end {
        let l3_idx = idx_level3(cur_virt as u64);
        let l2_idx = idx_level2(cur_virt as u64);
        let l1_idx = idx_level1(cur_virt as u64);
        let l0_idx = idx_level0(cur_virt as u64);

        let l0_pte = pte_ptr(pgd_phys, l0_idx);
        if !pte_is_valid(*l0_pte) { cur_virt += 1usize << 39; continue; }
        let l1_phys = (*l0_pte & 0xFFFF_FFFF_F000) as usize;
        let l1_pte = pte_ptr(l1_phys, l1_idx);
        if !pte_is_valid(*l1_pte) { cur_virt += 1usize << 30; continue; }
        let l2_phys = (*l1_pte & 0xFFFF_FFFF_F000) as usize;
        let l2_pte = pte_ptr(l2_phys, l2_idx);
        if !pte_is_valid(*l2_pte) { cur_virt += 1usize << 21; continue; }
        let l3_phys = (*l2_pte & 0xFFFF_FFFF_F000) as usize;
        let l3_pte = pte_ptr(l3_phys, l3_idx);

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
    // Attr0 = 0xFF: Normal, outer/inner write-back, read/write allocate.
    // PTE_ATTR_IDX_NORMAL selects attr0 for all RAM pages.
    write_sysreg(0x0000_0000_0000_00FFu64, "MAIR_EL1");

    // --- Allocate the PGD (root of both TTBR0 and TTBR1 page tables) ---
    // Build the page tables first, using physical pointers and an explicit
    // root, while the firmware page table still maps the running kernel.
    let pgd_phys = alloc_table().expect("failed to allocate PGD");
    let pgd_virt = super::phys_to_virt(pgd_phys);
    common::info!("paging: PGD @ phys={:#x}, virt={:#x}", pgd_phys, pgd_virt);

    // --- Map physical RAM ---
    // QEMU's AArch64 `virt` machine places RAM at 0x40000000, matching the
    // kernel's physical load address. Two windows are installed from the same
    // shared root table:
    //   TTBR0 (lower half) identity-maps RAM so the kernel image, its BSS
    //   (boot stack/heap), and the UEFI framebuffer stay reachable.
    //   TTBR1 (upper half) maps RAM at `phys_to_virt`, which is the address
    //   returned by the architecture's physical-memory helper for heap/page
    //   table accesses.
    const RAM_BASE: usize = 0x40000000;
    const RAM_WINDOW: usize = 1024 * 1024 * 1024; // 1 GiB covers QEMU RAM.
    // TTBR0 and TTBR1 share one root table. A lower-half VA and its TTBR1
    // alias (VA + 0xFFFF_0000_0000_0000) have the same bits [47:39], so the
    // same PTE maps both views. One identity mapping therefore serves both
    // the kernel image and `phys_to_virt()` accesses.
    map_region_with_root(pgd_phys, RAM_BASE, RAM_BASE, RAM_WINDOW, 0)
        .expect("failed to identity-map RAM");
    let upper = super::phys_to_virt(RAM_BASE);
    common::info!(
        "paging: mapped RAM identity=[{:#x},{:#x}) (TTBR1 alias [{:#x},{:#x}))",
        RAM_BASE,
        RAM_BASE + RAM_WINDOW,
        upper,
        upper + RAM_WINDOW
    );

    // The firmware identity map covers MMIO, but the kernel's new TTBR0
    // tree replaces it. Map the MMIO pages used by the console, GIC and RTC,
    // plus the PCIe ECAM region used for PCI config enumeration.
    const MMIO_PAGES: [(usize, usize); 4] = [
        (0x0800_0000, 0x0800_0000), // GIC distributor
        (0x0801_0000, 0x0801_0000), // GIC CPU interface
        (0x0900_0000, 0x0900_0000), // PL011 UART
        (0x0901_0000, 0x0901_0000), // PL031 RTC
    ];
    for (virt, phys) in MMIO_PAGES {
        map_region_with_root(pgd_phys, virt, phys, PAGE_SIZE, PTE_ATTR_IDX_DEVICE)
            .expect("failed to map MMIO page");
    }
    common::info!("paging: mapped MMIO pages (GIC, UART, RTC)");

    // Map the PCIe ECAM region for PCI config space enumeration.
    // With `highmem-ecam=off` QEMU's `virt` machine places the ECAM at
    // 0x3f000000; map 16 MiB to cover all buses/devices we might probe
    // (bus 0-15, dev 0-31, func 0-7).
    map_region_with_root(pgd_phys, 0x3f00_0000, 0x3f00_0000, 16 * 1024 * 1024, PTE_ATTR_IDX_DEVICE)
        .expect("failed to map PCIe ECAM");
    common::info!("paging: mapped PCIe ECAM at 0x3f00_0000 (+16 MiB)");

    // --- TCR_EL1 ---
    // T0SZ = 16 (lower half covers 2^48 bytes)
    // T1SZ = 16 (upper half starts at 0xFFFF_0000_0000_0000)
    // TG0 = 0b00, TG1 = 0b00 -> 4 KiB granule
    // SH0/SH1 = 0b11 -> inner shareable
    // ORGN0/ORGN1 = 0b11 -> outer write-back
    // IRGN0/IRGN1 = 0b11 -> inner write-back
    // IPS = 0b100 -> 48-bit physical address space
    let tcr = (16u64 << 0)
        | (16u64 << 16)
        | (0b00u64 << 14)
        | (0b00u64 << 30)
        | (0b11u64 << 12)
        | (0b11u64 << 28)
        | (0b11u64 << 10)
        | (0b11u64 << 26)
        | (0b11u64 << 8)
        | (0b11u64 << 24)
        | (0b100u64 << 32);
    write_sysreg(tcr, "TCR_EL1");
    common::info!("paging: TCR_EL1 = {:#018x}", tcr);

    // --- Install the fully populated root tables ---
    write_sysreg(pgd_phys as u64, "TTBR0_EL1");
    write_sysreg(pgd_phys as u64, "TTBR1_EL1");
    tlbi_vmalle1is();

    // --- Enable MMU via SCTLR_EL1 (firmware already enables it; make sure). ---
    // Also clear PAN (bit 22): EDK2 leaves it set, which traps every EL1
    // access to an EL0-accessible page. The kernel legitimately writes user
    // pages through user VAs (exec argv/stack seeding, COW copies), so PAN
    // must be off.
    let sctlr = read_sysreg("SCTLR_EL1");
    write_sysreg(sctlr & !(1 << 22) // PAN = privileged-access-never off
                      | (1 << 0)  // M = MMU enable
                      | (1 << 1)  // A = alignment check
                      | (1 << 2)  // C = data cache enable
                      | (1 << 12), // I = instruction cache enable
                 "SCTLR_EL1");
    isb();
    common::info!("paging: aarch64 MMU enabled (SCTLR_EL1 = {:#018x})", read_sysreg("SCTLR_EL1"));
}
