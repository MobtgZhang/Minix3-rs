//! LoongArch64 paging.
//!
//! The kernel runs identity-mapped (VA == PA) inside DMW0 — the VSEG0
//! direct-map window covering every canonical lower-half address — enabled
//! for PLV0 only, so ring-3 VAs never hit the window and always translate
//! through the page tables (PGDH/PGDL + hardware PTW).  DMW1 mirrors physical
//! memory into the VSEG8 window (0x8000_0000_0000_0000) for `phys_to_virt`.
//!
//! DMW encoding (CSR 0x180/0x181, LoongArch spec / QEMU cpu-csr.h):
//!   bits[3:0]  PLV0..PLV3 access-enable bits
//!   bits[5:4]  MAT (0 = SUC, 1 = CC, 2 = WUC)
//!   bits[63:60] VSEG (virtual segment selector)

use core::ptr;

use crate::current;

/// MAT = Coherent Cached.
const DMW_MAT_CC: u64 = 0b01 << 4;
/// PLV0 access allowed.
const DMW_PLV0: u64 = 1 << 0;

/// DMW0 value: VSEG0 (VA < 2^60), PLV0-only, CC.
const DMW0_VALUE: u64 = DMW_PLV0 | DMW_MAT_CC;
/// DMW1 value: VSEG8 (VA 0x8000_0000_0000_0000), PLV0-only, CC.
const DMW1_VALUE: u64 = (0x8u64 << 60) | DMW_PLV0 | DMW_MAT_CC;

/// DMW1 virtual base: physical memory direct-mapped here.
pub const DMW1_VBASE: usize = 0x8000_0000_0000_0000;
/// Size of a DMW window (one VSEG = 2^60 bytes).
const DMW_WINDOW_SIZE: usize = 1usize << 60;

/// Program the two direct-map windows.
pub unsafe fn init() {
    super::asm::write_dmw0(DMW0_VALUE);
    super::asm::write_dmw1(DMW1_VALUE);
    common::info!(
        "paging: DMW0={:#x} (VSEG0 PLV0 CC) DMW1={:#x} (VSEG8 PLV0 CC); user VAs are \
         VSEG15 via PGDH+PTW",
        DMW0_VALUE,
        DMW1_VALUE
    );
}

/// Page size in bytes.
pub fn page_size() -> usize {
    4096
}

/// Translate a physical address to its direct-map virtual address (DMW1).
pub fn phys_to_virt(p: usize) -> usize {
    p + DMW1_VBASE
}

/// Translate a direct-map virtual address back to its physical address.
pub fn virt_to_phys(v: usize) -> usize {
    v - DMW1_VBASE
}

/// Translate a virtual address lying in either direct-map window to its
/// physical address. Returns `None` outside both windows.
pub fn translate(v: usize) -> Option<usize> {
    if v >= DMW1_VBASE && v < DMW1_VBASE + DMW_WINDOW_SIZE {
        Some(v - DMW1_VBASE)
    } else if v < DMW_WINDOW_SIZE {
        Some(v)
    } else {
        None
    }
}

/// Read a 64-bit value from physical address `p` through the direct map.
pub unsafe fn read_phys64(p: usize) -> u64 {
    // Safety: `p` must be a valid, 8-byte-aligned physical address within
    // direct-mapped RAM.
    unsafe { ptr::read_volatile(phys_to_virt(p) as *const u64) }
}

/// Write a 64-bit value to physical address `p` through the direct map.
pub unsafe fn write_phys64(p: usize, val: u64) {
    // Safety: `p` must be a valid, 8-byte-aligned physical address within
    // direct-mapped RAM.
    unsafe { ptr::write_volatile(phys_to_virt(p) as *mut u64, val) }
}

/// "Walk" a virtual address: for a direct-mapped kernel this is just the
/// identity translation through the DMW windows.
pub fn walk(virt: usize) -> Option<usize> {
    translate(virt)
}

/// Allocate a physical page frame (delegates to the kernel allocator).
pub fn paging_alloc() -> Option<usize> {
    current::paging_alloc()
}

// ---------------------------------------------------------------------------
// Mapped-region page tables (fixmap / virtio MMIO windows)
//
// The fixmap VSEG (0xFFFFFFFC_00000000) lies outside both DMW windows, so
// its pages translate through the mapped page tables — the same PGDH/PGDL
// + hardware-PTW walk the user half uses. Non-leaf entries are raw
// next-table physical addresses (see `table_pte` in the kernel's pmap);
// the PTW geometry programmed in `init_ptw` is 9 bits per level at VA
// shifts 12/21/30/39, i.e. the same layout as the x86 4-level table, so
// the index math matches the kernel's `get_page_indices`.
// ---------------------------------------------------------------------------

/// Leaf TLBENTRY for a kernel-only (PLV0) writable page, MAT = CC:
/// V (bit 0) + D (bit 1) + P (bit 7) + W (bit 8), with A/D pre-set so the
/// hardware walker skips its read-modify-write of the PTE. PLV bits [3:2]
/// stay clear, making the page inaccessible to ring 3.
pub const KERNEL_RW_LEAF: u64 = (1 << 0) | (1 << 1) | (1 << 7) | (1 << 8) | (0b01 << 4);

/// Flag-bit mask for non-leaf entries: anything outside the physical
/// address field would corrupt the next-table address the PTW reads.
const TABLE_PA_MASK: u64 = 0x000F_FFFF_FFFF_F000;

fn idx_pt(va: usize) -> usize { (va >> 12) & 0x1FF }
fn idx_pmd(va: usize) -> usize { (va >> 21) & 0x1FF }
fn idx_pud(va: usize) -> usize { (va >> 30) & 0x1FF }
fn idx_pgd(va: usize) -> usize { (va >> 39) & 0x1FF }

/// Allocate a zeroed page-table frame (identity-mapped through DMW0).
fn alloc_table() -> Option<usize> {
    let phys = current::paging_alloc()?;
    unsafe {
        core::ptr::write_bytes(phys as *mut u8, 0, 4096);
    }
    Some(phys)
}

/// Get-or-create the non-leaf entry `idx` in the table at `table_pa`,
/// returning the next-level table's physical address.
///
/// # Safety
/// `table_pa` must be a zeroed table frame (identity-mapped); the caller
/// serialises concurrent walkers (single-CPU bring-up).
unsafe fn get_or_create_table(table_pa: usize, idx: usize) -> Result<usize, &'static str> {
    let ptr = unsafe { (table_pa as *mut u64).add(idx) };
    let e = unsafe { *ptr };
    if e != 0 {
        return Ok((e & TABLE_PA_MASK) as usize);
    }
    let t = alloc_table().ok_or("paging: out of memory for page table")?;
    unsafe { *ptr = t as u64 & TABLE_PA_MASK };
    Ok(t)
}

/// Map one 4 KiB page through the shared PTW root.
///
/// # Safety
/// The root must be programmed (`init_ptw`); single-CPU bring-up means no
/// concurrent walkers race the table writes.
unsafe fn map_page(root_pa: usize, virt: usize, phys: usize, leaf: u64) -> Result<(), &'static str> {
    let pud = unsafe { get_or_create_table(root_pa, idx_pgd(virt))? };
    let pmd = unsafe { get_or_create_table(pud, idx_pud(virt))? };
    let pt = unsafe { get_or_create_table(pmd, idx_pmd(virt))? };
    let pte_ptr = unsafe { (pt as *mut u64).add(idx_pt(virt)) };
    if unsafe { *pte_ptr } != 0 {
        return Err("paging: virtual address already mapped");
    }
    unsafe { *pte_ptr = ((phys as u64) & TABLE_PA_MASK) | leaf };
    Ok(())
}

/// Map a virtual region page-by-page through the shared PTW root.
/// `leaf_flags` are raw TLBENTRY bits (see `KERNEL_RW_LEAF`).
///
/// # Safety
/// Single-CPU bring-up: no concurrent table walkers.
pub unsafe fn map_region(
    virt: usize,
    phys: usize,
    size: usize,
    leaf_flags: u64,
) -> Result<(), &'static str> {
    let root_pa = super::get_cr3() as usize;
    if root_pa == 0 {
        return Err("paging: PTW root not initialised");
    }
    let mut cur = virt & !0xFFF;
    let end = virt + size;
    while cur < end {
        unsafe { map_page(root_pa, cur, phys + (cur - virt), leaf_flags)? };
        cur += 4096;
    }
    // The hardware walker may have cached negative translations for these
    // VAs; drop everything rather than tracking single pages.
    unsafe { super::asm::invtlb_all() };
    Ok(())
}

/// Unmap a virtual region (zero the leaf entries; intermediate tables are
/// kept — fixmap pages come and go, the table frames are few).
///
/// # Safety
/// Single-CPU bring-up: no concurrent table walkers.
pub unsafe fn unmap_region(virt: usize, size: usize) {
    let root_pa = super::get_cr3() as usize;
    if root_pa == 0 {
        return;
    }
    let mut cur = virt & !0xFFF;
    let end = virt + size;
    while cur < end {
        unsafe {
            let pud_e = *(root_pa as *const u64).add(idx_pgd(cur));
            if pud_e != 0 {
                let pud = (pud_e & TABLE_PA_MASK) as usize;
                let pmd_e = *(pud as *const u64).add(idx_pud(cur));
                if pmd_e != 0 {
                    let pmd = (pmd_e & TABLE_PA_MASK) as usize;
                    let pt_e = *(pmd as *const u64).add(idx_pmd(cur));
                    if pt_e != 0 {
                        let pt = (pt_e & TABLE_PA_MASK) as usize;
                        *(pt as *mut u64).add(idx_pt(cur)) = 0;
                    }
                }
            }
        }
        cur += 4096;
    }
    unsafe { super::asm::invtlb_all() };
}
