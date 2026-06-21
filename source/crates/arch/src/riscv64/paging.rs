//! RISC-V Sv48 virtual memory.
//!
//! Implements 4-level page tables for Sv48 (48-bit virtual addresses,
//! 4 KiB pages). The entry format is the standard RISC-V Sv48 PTE:
//! - Bit 0:   V (valid)
//! - Bit 1:   R (read)
//! - Bit 2:   W (write)
//! - Bit 3:   X (execute)
//! - Bit 4:   U (user access)
//! - Bit 5:   G (global)
//! - Bit 6:   A (accessed)
//! - Bit 7:   D (dirty)
//! - Bits 10: RSW (reserved for software)
//! - Bits 63:54: RSW
//! - Bits 53:10: PPN (physical page number)

#![allow(dead_code)]

use core::arch::asm;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Number of entries per page table (2^9).
const PTE_COUNT: usize = 512;

/// Size of each level page table (4096 bytes = one page).
const TABLE_SIZE: usize = PTE_COUNT * 8;

/// Page offset mask (12 bits for 4 KiB pages).
const PAGE_MASK: usize = (1 << 12) - 1;

// Sv48 PTE bits
const PTE_V:     u64 = 1 << 0;  // Valid
const PTE_R:     u64 = 1 << 1;  // Read
const PTE_W:     u64 = 1 << 2;  // Write
const PTE_X:     u64 = 1 << 3;  // Execute
const PTE_U:     u64 = 1 << 4;  // User-accessible
const PTE_G:     u64 = 1 << 5;  // Global
const PTE_A:     u64 = 1 << 6;  // Accessed
const PTE_D:     u64 = 1 << 7;  // Dirty

/// PTE flags for a writable, readable, accessed kernel page (no execute).
const PTE_KERNEL_RW: u64 = PTE_V | PTE_R | PTE_W | PTE_A;
/// PTE flags for a readable kernel page (no write, no execute).
const PTE_KERNEL_RO: u64 = PTE_V | PTE_R | PTE_A;

// ---------------------------------------------------------------------------
// Inline helpers
// ---------------------------------------------------------------------------

#[inline(always)]
unsafe fn set_satp(val: u64) {
    // satp.ppn = physical page number of root; satp.mode = 8 (Sv48)
    asm!("csrw satp, {v}", v = in(reg) val, options(nostack, preserves_flags));
    asm!("sfence.vma", options(nostack, preserves_flags));
}

#[inline(always)]
unsafe fn read_satp() -> u64 {
    let v: u64;
    asm!("csrr {v}, satp", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn sfence() {
    asm!("sfence.vma", options(nostack, preserves_flags));
}

#[inline(always)]
fn pte_ptr(table_virt: usize, idx: usize) -> *mut u64 {
    (table_virt + idx * 8) as *mut u64
}

#[inline(always)]
fn pte_is_valid(pte: u64) -> bool {
    (pte & PTE_V) != 0
}

// ---------------------------------------------------------------------------
// Level indices
// ---------------------------------------------------------------------------

fn idx_l0(va: u64) -> usize { ((va as usize) >> 39) & 0x1FF }
fn idx_l1(va: u64) -> usize { ((va as usize) >> 30) & 0x1FF }
fn idx_l2(va: u64) -> usize { ((va as usize) >> 21) & 0x1FF }
fn idx_l3(va: u64) -> usize { ((va as usize) >> 12) & 0x1FF }

// ---------------------------------------------------------------------------
// Physical frame allocation (via weak symbol)
// ---------------------------------------------------------------------------

fn alloc_table() -> Option<usize> {
    let phys = crate::mm_phys_alloc()?;
    let virt = super::phys_to_virt(phys);
    unsafe {
        core::ptr::write_bytes(virt as *mut u64, 0, PTE_COUNT);
    }
    Some(phys)
}

// ---------------------------------------------------------------------------
// Page table walking
// ---------------------------------------------------------------------------

unsafe fn get_or_create_table_entry(
    pgd_virt: usize,
    level: usize,
    idx: usize,
) -> Result<usize, &'static str> {
    let ptr = pte_ptr(pgd_virt, idx);
    if pte_is_valid(*ptr) {
        // Already points to a sub-table; extract its physical address and convert to virt.
        Ok((*ptr & !0x3FF) as usize)
    } else {
        // Allocate a new sub-table.
        let phys = alloc_table().ok_or("out of memory")?;
        let virt = super::phys_to_virt(phys);
        // Set PTE as a pointer to the next-level table.
        *ptr = (phys as u64) | PTE_V;
        common::info!("  paging: Sv48 L{}[{}] → table @ {:#x}", level, idx, phys);
        Ok(virt)
    }
}

unsafe fn map_page(pgd_virt: usize, virt: usize, phys: usize, flags: u64) -> Result<(), &'static str> {
    let l0_idx = idx_l0(virt as u64);
    let l1_idx = idx_l1(virt as u64);
    let l2_idx = idx_l2(virt as u64);
    let l3_idx = idx_l3(virt as u64);

    // Walk L0 → L1 → L2 → L3
    let l1_virt = get_or_create_table_entry(pgd_virt, 0, l0_idx)?;
    let l2_virt = get_or_create_table_entry(l1_virt, 1, l1_idx)?;
    let l3_virt = get_or_create_table_entry(l2_virt, 2, l2_idx)?;

    let l3_ptr = pte_ptr(l3_virt, l3_idx);
    if pte_is_valid(*l3_ptr) {
        return Err("page already mapped");
    }
    // Final-level PTE: PPN of the physical frame + read/write flags.
    let entry = ((phys as u64) & !(PAGE_MASK as u64)) | flags;
    *l3_ptr = entry;
    Ok(())
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Map a virtual region to a physical region with the given PTE flags.
pub unsafe fn map_region(virt: usize, phys: usize, size: usize, flags: u64) -> Result<(), &'static str> {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;
    // Read the current SATP to find the PGD root virtual address.
    let satp = read_satp();
    let pgd_phys = (satp & 0xFFFF_FFFF_F000) as usize;
    let pgd_virt = super::phys_to_virt(pgd_phys);

    while cur_virt < end {
        let page_phys = phys + (cur_virt - virt);
        map_page(pgd_virt, cur_virt, page_phys, flags)?;
        cur_virt += 1 << 12;
    }
    Ok(())
}

/// Unmap a virtual region.
pub unsafe fn unmap_region(virt: usize, size: usize) {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;
    let satp = read_satp();
    let pgd_phys = (satp & 0xFFFF_FFFF_F000) as usize;
    let pgd_virt = super::phys_to_virt(pgd_phys);

    while cur_virt < end {
        let l3_idx = idx_l3(cur_virt as u64);
        let l2_idx = idx_l2(cur_virt as u64);
        let l1_idx = idx_l1(cur_virt as u64);
        let l0_idx = idx_l0(cur_virt as u64);

        let l0_ptr = pte_ptr(pgd_virt, l0_idx);
        if !pte_is_valid(*l0_ptr) { cur_virt += 1usize << 39; continue; }
        let l1_virt = super::phys_to_virt((*l0_ptr & !0x3FF) as usize);
        let l1_ptr = pte_ptr(l1_virt, l1_idx);
        if !pte_is_valid(*l1_ptr) { cur_virt += 1usize << 30; continue; }
        let l2_virt = super::phys_to_virt((*l1_ptr & !0x3FF) as usize);
        let l2_ptr = pte_ptr(l2_virt, l2_idx);
        if !pte_is_valid(*l2_ptr) { cur_virt += 1usize << 21; continue; }
        let l3_virt = super::phys_to_virt((*l2_ptr & !0x3FF) as usize);
        let l3_ptr = pte_ptr(l3_virt, l3_idx);

        if pte_is_valid(*l3_ptr) {
            *l3_ptr = 0; // invalidate
        }
        cur_virt += 1 << 12;
    }
    sfence();
}

/// Initialise Sv48 virtual memory for RISC-V.
///
/// Sets up a 4-level page table, identity-maps the kernel region, and
/// enables the MMU by writing satp with mode = 8 (Sv48).
pub unsafe fn init() {
    common::info!("paging: riscv64 init (Sv48, 4-level, 4 KiB)");

    // Allocate the root PGD.
    let pgd_phys = alloc_table().expect("failed to allocate PGD");
    let pgd_virt = super::phys_to_virt(pgd_phys);
    common::info!("paging: PGD @ phys={:#x}, virt={:#x}", pgd_phys, pgd_virt);

    // Identity-map kernel memory.
    // Kernel base (e.g. 0x8020_0000). Map 64 MiB as an example.
    let kernel_base = super::kernel_phys_base();
    let kernel_size = 64 * 1024 * 1024;
    map_region(kernel_base, kernel_base, kernel_size, PTE_KERNEL_RW)
        .expect("failed to map kernel region");
    common::info!(
        "paging: identity-mapped kernel {:#x}..{:#x}",
        kernel_base,
        kernel_base + kernel_size
    );

    // Compute PPN of the root: physical address >> 12.
    let satp_ppn = (pgd_phys >> 12) as u64;
    // Sv48 mode = 8.
    let satp_val = (8u64 << 60) | satp_ppn;

    common::info!("paging: writing satp = {:#018x}", satp_val);
    set_satp(satp_val);

    common::info!("paging: riscv64 Sv48 MMU enabled");
}
