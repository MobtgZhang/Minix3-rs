//! i386 PAE paging.
//!
//! Physical Address Extension (PAE) provides 36-bit physical addressing on
//! 32-bit x86. It uses a 3-level page table structure:
//!   CR3 → Page Directory Pointer Table (PDPT, 4 entries × 8 bytes)
//!        → Page Directory (PD, 512 entries × 8 bytes, 2 MiB each)
//!        → Page Table (PT, 512 entries × 8 bytes, 4 KiB each, optional 4K pages)
//!
//! This implementation uses 4 KiB pages via PT entries for fine-grained
//! control. PDPE and PDE entries must have the PS (page size) bit = 0.
//!
//! The page table entries follow the standard 32-bit PAE format:
//!   Bits 63:39 – Reserved (must be 0)
//!   Bits 38:32 – Extended bits (bits 35:32 of physical address)
//!   Bits 31:12 – Physical base address (4 KiB aligned)
//!   Bits 11:9  – Available for OS
//!   Bit  8     – Global (ignored)
//!   Bit  7     – PAT (typically 0)
//!   Bit  6     – Dirty (D)
//!   Bit  5     – Accessed (A)
//!   Bit  4     – Cache disable (CD)
//!   Bit  3     – Write-through (WT)
//!   Bit  2     – User/Supervisor (U/S) – 0 = supervisor only
//!   Bit  1     – Read/Write (R/W) – 0 = read-only
//!   Bit  0     – Present (P)

#![allow(dead_code)]

use core::arch::asm;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Number of entries per table (2^9 = 512).
const PTE_COUNT: usize = 512;

/// Size of one page table (4096 bytes = one page).
const TABLE_SIZE: usize = PTE_COUNT * 8;

/// Page offset mask (12 bits).
const PAGE_MASK: usize = 0xFFF;

// PAE PTE bits
const PAE_P:  u64 = 1 << 0; // Present
const PAE_RW: u64 = 1 << 1; // Read/Write
const PAE_US: u64 = 1 << 2; // User/Supervisor
const PAE_PWT: u64 = 1 << 3; // Write-through
const PAE_PCD: u64 = 1 << 4; // Cache disable
const PAE_A:   u64 = 1 << 5; // Accessed
const PAE_D:   u64 = 1 << 6; // Dirty
const PAE_PS:  u64 = 1 << 7; // Page size (must be 0 for PT entries here)
const PAE_G:   u64 = 1 << 8; // Global

// ---------------------------------------------------------------------------
// Inline helpers
// ---------------------------------------------------------------------------

#[inline(always)]
unsafe fn write_cr3(val: u32) {
    asm!("mov cr3, {v}", v = in(reg) val, options(nostack, preserves_flags));
}

#[inline(always)]
unsafe fn read_cr3() -> u32 {
    let v: u32;
    asm!("mov {v}, cr3", v = out(reg) v, options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
unsafe fn flush_tlb() {
    let cr3 = read_cr3();
    write_cr3(cr3);
}

fn pte_ptr(table_virt: usize, idx: usize) -> *mut u64 {
    (table_virt + idx * 8) as *mut u64
}

#[inline(always)]
fn pte_is_valid(pte: u64) -> bool {
    (pte & PAE_P) != 0
}

// ---------------------------------------------------------------------------
// Level indices for PAE (4 KiB pages)
// ---------------------------------------------------------------------------

// PDPT index: bits [31:30] of VA
fn pdpt_idx(va: u32) -> usize { ((va as usize) >> 30) & 0x3 }
// Page directory index: bits [29:21] of VA
fn pd_idx(va: u32) -> usize { ((va as usize) >> 21) & 0x1FF }
// Page table index: bits [20:12] of VA
fn pt_idx(va: u32) -> usize { ((va as usize) >> 12) & 0x1FF }

// ---------------------------------------------------------------------------
// Physical frame allocation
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

unsafe fn get_or_create_pd(
    pdpt_virt: usize,
    pdpt_entry: usize,
) -> Result<usize, &'static str> {
    let ptr = pte_ptr(pdpt_virt, pdpt_entry);
    if pte_is_valid(*ptr) {
        Ok((*ptr & !0xFFF) as usize)
    } else {
        let pd_phys = alloc_table().ok_or("out of memory")?;
        let pd_virt = super::phys_to_virt(pd_phys);
        // PDPE: present, not a big page (PS=0), rw, user
        *ptr = pd_phys as u64 | PAE_P | PAE_RW | PAE_US;
        common::info!("  paging: PDPT[{}] → PD @ {:#x}", pdpt_entry, pd_phys);
        Ok(pd_virt)
    }
}

unsafe fn get_or_create_pt(
    pd_virt: usize,
    pd_entry: usize,
) -> Result<usize, &'static str> {
    let ptr = pte_ptr(pd_virt, pd_entry);
    if pte_is_valid(*ptr) {
        Ok((*ptr & !0xFFF) as usize)
    } else {
        let pt_phys = alloc_table().ok_or("out of memory")?;
        let pt_virt = super::phys_to_virt(pt_phys);
        // PDE: present, not a big page (PS=0), rw, user
        *ptr = pt_phys as u64 | PAE_P | PAE_RW | PAE_US;
        common::info!("  paging: PD[{}] → PT @ {:#x}", pd_entry, pt_phys);
        Ok(pt_virt)
    }
}

unsafe fn map_page(
    pdpt_virt: usize,
    virt: usize,
    phys: usize,
    flags: u64,
) -> Result<(), &'static str> {
    let pdpt_i = pdpt_idx(virt as u32);
    let pd_i   = pd_idx(virt as u32);
    let pt_i   = pt_idx(virt as u32);

    let pd_virt = get_or_create_pd(pdpt_virt, pdpt_i)?;
    let pt_virt = get_or_create_pt(pd_virt, pd_i)?;

    let pte = pte_ptr(pt_virt, pt_i);
    if pte_is_valid(*pte) {
        return Err("page already mapped");
    }
    // PTE: physical frame base [38:12] + present + read/write + flags
    let entry = ((phys as u64) & !(PAGE_MASK as u64))
        | PAE_P | PAE_RW | PAE_US | flags;
    *pte = entry;
    Ok(())
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Map a virtual region to physical memory with the given flags.
pub unsafe fn map_region(
    virt: usize,
    phys: usize,
    size: usize,
    flags: u64,
) -> Result<(), &'static str> {
    let mut cur = virt & !PAGE_MASK;
    let end = virt + size;
    // Get PDPT virtual address from CR3.
    let cr3_val = read_cr3();
    let pdpt_phys = (cr3_val & 0xFFFFF000) as usize;
    let pdpt_virt = super::phys_to_virt(pdpt_phys);

    while cur < end {
        let page_phys = phys + (cur - virt);
        map_page(pdpt_virt, cur, page_phys, flags)?;
        cur += 1 << 12;
    }
    Ok(())
}

/// Unmap a virtual region.
pub unsafe fn unmap_region(virt: usize, size: usize) {
    let mut cur = virt & !PAGE_MASK;
    let end = virt + size;
    let cr3_val = read_cr3();
    let pdpt_virt = super::phys_to_virt((cr3_val & 0xFFFFF000) as usize);

    while cur < end {
        let pdpt_i = pdpt_idx(cur as u32);
        let pd_i   = pd_idx(cur as u32);
        let pt_i   = pt_idx(cur as u32);

        let pdpt_ptr = pte_ptr(pdpt_virt, pdpt_i);
        if !pte_is_valid(*pdpt_ptr) { cur += 1usize << 30; continue; }
        let pd_virt = super::phys_to_virt((*pdpt_ptr & !0xFFF) as usize);
        let pd_ptr = pte_ptr(pd_virt, pd_i);
        if !pte_is_valid(*pd_ptr) { cur += 1usize << 21; continue; }
        let pt_virt = super::phys_to_virt((*pd_ptr & !0xFFF) as usize);
        let pte = pte_ptr(pt_virt, pt_i);
        if pte_is_valid(*pte) {
            *pte = 0;
        }
        cur += 1 << 12;
    }
    flush_tlb();
}

/// Initialise PAE paging.
///
/// Allocates a PDPT, sets CR4.PAE, writes CR3, and enables the MMU.
/// The kernel region is identity-mapped.
pub unsafe fn init() {
    common::info!("paging: i386 PAE init (3-level, 4 KiB pages)");

    // --- Allocate the PDPT (root) ---
    let pdpt_phys = alloc_table().expect("failed to allocate PDPT");
    let pdpt_virt = super::phys_to_virt(pdpt_phys);
    common::info!("paging: PDPT @ phys={:#x}, virt={:#x}", pdpt_phys, pdpt_virt);

    // --- Identity-map kernel region via PDPT[0] and PDPT[1] ---
    // The kernel occupies 0x0000_0000..0x8000_0000 (low 2 GiB).
    // PDPT[0] covers VAs 0x0000_0000..0x7FFF_FFFF (upper half of low 2 GiB).
    // PDPT[1] covers VAs 0x8000_0000..0xFFFF_FFFF (user space, lazily allocated).
    // We identity-map the first 64 MiB of the kernel region (0x0000_0000).
    // Actually, identity-map from 0x4000_0000 (kernel base) for the next 64 MiB.

    let kernel_base = super::kernel_phys_base();
    let kernel_size = 64 * 1024 * 1024;
    map_region(kernel_base, kernel_base, kernel_size, 0u64)
        .expect("failed to identity-map kernel region");
    common::info!(
        "paging: identity-mapped kernel {:#x}..{:#x}",
        kernel_base,
        kernel_base + kernel_size
    );

    // --- Enable PAE in CR4 ---
    let cr4: u32;
    asm!("mov {v}, cr4", v = out(reg) cr4, options(nomem, nostack, preserves_flags));
    asm!("or cr4, {v}", v = in(reg) 0x20u32, options(nostack, preserves_flags));

    // --- Write CR3 with the PDPT physical address (bits 31:12) ---
    let cr3_val = pdpt_phys as u32;
    write_cr3(cr3_val);
    common::info!("paging: CR3 = {:#010x}", cr3_val);

    // --- Enable paging in CR0 (PG bit) ---
    let cr0: u32;
    asm!("mov {v}, cr0", v = out(reg) cr0, options(nomem, nostack, preserves_flags));
    asm!(
        "or cr0, {v}",
        v = in(reg) (1u32 << 31) | (1u32 << 16), // PG=1, WP=1 (write protect)
        options(nostack, preserves_flags)
    );

    common::info!("paging: i386 PAE MMU enabled");
}
