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
// The kernel runs on the identity map (it is linked at its physical
// base), so kernel mappings must be executable. PTE_A/D are pre-set so
// the first fetch after `csrw satp` cannot fault on them.
const PTE_KERNEL_RW: u64 = PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D;

// Device MMIO windows: readable/writable, never executable, never
// user-accessible.
const PTE_DEV_RW: u64 = PTE_V | PTE_R | PTE_W | PTE_A | PTE_D;
/// PTE flags for a readable kernel page (no write, no execute).
const PTE_KERNEL_RO: u64 = PTE_V | PTE_R | PTE_A;

// ---------------------------------------------------------------------------
// Inline helpers
// ---------------------------------------------------------------------------

#[inline(always)]
unsafe fn set_satp(val: u64) {
    // satp.ppn = physical page number of root; satp.mode = 9 (Sv48;
    // note 8 is Sv39, a 3-level table).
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
    let phys = unsafe { crate::mm_phys_alloc() }?;
    // Page tables are built through physical pointers before/while `satp`
    // is programmed. The identity mapping makes those addresses usable
    // once Sv48 is enabled.
    unsafe {
        core::ptr::write_bytes(phys as *mut u64, 0, PTE_COUNT);
    }
    Some(phys)
}

// ---------------------------------------------------------------------------
// Page table walking
// ---------------------------------------------------------------------------

unsafe fn get_or_create_table_entry(
    pgd_phys: usize,
    level: usize,
    idx: usize,
) -> Result<usize, &'static str> {
    let ptr = pte_ptr(pgd_phys, idx);
    if pte_is_valid(*ptr) {
        // Recover the sub-table's physical address. RISC-V PTEs store the
        // PPN (PA >> 12) in bits [53:10] — NOT the raw address like x86.
        Ok(((*ptr >> 10) << 12) as usize)
    } else {
        // Allocate a new sub-table.
        let phys = alloc_table().ok_or("out of memory")?;
        // Set PTE as a pointer to the next-level table: PPN in [53:10] + V.
        *ptr = (((phys as u64) >> 12) << 10) | PTE_V;
        common::info!("  paging: Sv48 L{}[{}] → table @ {:#x}", level, idx, phys);
        Ok(phys)
    }
}

unsafe fn map_page(pgd_phys: usize, virt: usize, phys: usize, flags: u64) -> Result<(), &'static str> {
    let l0_idx = idx_l0(virt as u64);
    let l1_idx = idx_l1(virt as u64);
    let l2_idx = idx_l2(virt as u64);
    let l3_idx = idx_l3(virt as u64);

    // Walk L0 → L1 → L2 → L3
    let l1_phys = get_or_create_table_entry(pgd_phys, 0, l0_idx)?;
    let l2_phys = get_or_create_table_entry(l1_phys, 1, l1_idx)?;
    let l3_phys = get_or_create_table_entry(l2_phys, 2, l2_idx)?;

    let l3_ptr = pte_ptr(l3_phys, l3_idx);
    if pte_is_valid(*l3_ptr) {
        return Err("page already mapped");
    }
    // Final-level PTE: RISC-V encodes PPN = PA >> 12 in bits [53:10]
    // (unlike x86, whose PTE holds the address directly).
    let entry = (((phys as u64) >> 12) << 10) | flags;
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
    // Read the current SATP to find the physical PGD root.
    let satp = read_satp();
    let pgd_phys = ((satp & ((1u64 << 44) - 1)) << 12) as usize;

    while cur_virt < end {
        let page_phys = phys + (cur_virt - virt);
        map_page(pgd_phys, cur_virt, page_phys, flags)?;
        cur_virt += 1 << 12;
    }
    Ok(())
}

/// Unmap a virtual region.
pub unsafe fn unmap_region(virt: usize, size: usize) {
    let mut cur_virt = virt & !PAGE_MASK;
    let end = virt + size;
    let satp = read_satp();
    let pgd_phys = ((satp & ((1u64 << 44) - 1)) << 12) as usize;

    while cur_virt < end {
        let l3_idx = idx_l3(cur_virt as u64);
        let l2_idx = idx_l2(cur_virt as u64);
        let l1_idx = idx_l1(cur_virt as u64);
        let l0_idx = idx_l0(cur_virt as u64);

        let l0_ptr = pte_ptr(pgd_phys, l0_idx);
        if !pte_is_valid(*l0_ptr) { cur_virt += 1usize << 39; continue; }
        let l1_phys = ((*l0_ptr >> 10) << 12) as usize;
        let l1_ptr = pte_ptr(l1_phys, l1_idx);
        if !pte_is_valid(*l1_ptr) { cur_virt += 1usize << 30; continue; }
        let l2_phys = ((*l1_ptr >> 10) << 12) as usize;
        let l2_ptr = pte_ptr(l2_phys, l2_idx);
        if !pte_is_valid(*l2_ptr) { cur_virt += 1usize << 21; continue; }
        let l3_phys = ((*l2_ptr >> 10) << 12) as usize;
        let l3_ptr = pte_ptr(l3_phys, l3_idx);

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
/// enables the MMU by writing satp with mode = 9 (Sv48).
pub unsafe fn init() {
    common::info!("paging: riscv64 init (Sv48, 4-level, 4 KiB)");

    // Allocate the root PGD.
    let pgd_phys = alloc_table().expect("failed to allocate PGD");
    common::info!("paging: PGD @ phys={:#x}", pgd_phys);

    // Build both windows before `satp` is programmed. `map_page` works with
    // physical pointers, so an unset `satp` cannot poison the root.
    const RAM_BASE: usize = 0x80000000;
    const RAM_WINDOW: usize = 1024 * 1024 * 1024; // 1 GiB covers QEMU RAM.

    let mut cur = RAM_BASE;
    while cur < RAM_BASE + RAM_WINDOW {
        map_page(pgd_phys, cur, cur, PTE_KERNEL_RW)
            .expect("failed to identity-map RAM");
        cur += 1 << 12;
    }

    let upper = super::phys_to_virt(RAM_BASE);
    cur = upper;
    while cur < upper + RAM_WINDOW {
        map_page(pgd_phys, cur, cur - upper + RAM_BASE, PTE_KERNEL_RW)
            .expect("failed to map RAM in the upper window");
        cur += 1 << 12;
    }

    // QEMU `virt` peripherals the kernel touches once the MMU is on: the
    // PLIC (0x0c00_0000..0x0c40_0000), the peripheral block holding the
    // 16550 UART, the virtio MMIO slots and the RTC (0x1000_0000..0x1010_1000),
    // the PCIe ECAM (bus 0-7) and the virtio-vga BARs (BAR0 is an 8 MiB
    // VRAM aperture at 0x4000_0000 holding the GOP framebuffer the
    // bootloader recorded in BootInfo::fb; BAR2/BAR4 are the device's
    // modern virtio-pci registers at 0x4081_0000).  Without these mappings
    // the first serial/console output after `csrw satp` would take a store
    // page fault and silently lock the kernel up.
    for &(dev_base, dev_end) in &[
        (0x0c00_0000_usize, 0x0c40_0000_usize), // PLIC
        (0x1000_0000_usize, 0x1010_1000_usize), // UART + virtio + RTC
        (0x3000_0000_usize, 0x3080_0000_usize), // PCIe ECAM (bus 0-7)
        (0x4000_0000_usize, 0x4082_0000_usize), // virtio-vga VRAM + registers
    ] {
        cur = dev_base;
        while cur < dev_end {
            map_page(pgd_phys, cur, cur, PTE_DEV_RW)
                .expect("failed to identity-map an MMIO window");
            cur += 1 << 12;
        }
    }

    common::info!(
        "paging: mapped RAM identity=[{:#x},{:#x}) and upper=[{:#x},{:#x})",
        RAM_BASE,
        RAM_BASE + RAM_WINDOW,
        upper,
        upper + RAM_WINDOW
    );

    // Compute PPN of the root: physical address >> 12.
    let satp_ppn = (pgd_phys >> 12) as u64;
    // Sv48 mode = 9 (MODE 8 would be Sv39, a 3-level table — using it
    // with this 4-level root makes every translation fault).
    let satp_val = (9u64 << 60) | satp_ppn;

    common::info!("paging: writing satp = {:#018x}", satp_val);
    set_satp(satp_val);
    common::info!("paging: riscv64 Sv48 MMU enabled");
}
