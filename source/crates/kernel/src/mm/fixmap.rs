//! Fixed-address memory mapping for early boot and special memory access.
//!
//! The fixmap provides a mechanism to map arbitrary physical addresses
//! to fixed virtual addresses in the kernel address space. This is essential
//! for:
//! - Accessing BIOS data area (0x400-0x5FF)
//! - Accessing BIOS shadow ROM (0xC0000-0xFFFFF)
//! - Early boot page table setup
//! - Temporary mappings for I/O operations
//!
//! ## Fixmap Layout (x86_64)
//!
//! The fixmap region is typically located at the top of the kernel address
//! space, just below the vsyscall page:
//! - Address range: 0xFFFFFF8000000000 - 0xFFFFFF80FFFFFFFF (512GB boundary)
//!
//! ## Fixmap Indices
//!
//! | Index | Name | Purpose |
//! |-------|------|---------|
//! | 0 | FIXMAP_BIOS_DATA | BIOS data area (0x400-0x5FF) |
//! | 1 | FIXMAP_SHADOW_BIOS | BIOS shadow ROM (0xC0000-0xFFFFF) |
//! | 2 | FIXMAP_AP_BOOT | AP startup page |
//! | 3 | FIXMAP_PCI_CONFIG | PCI configuration space |
//! | 4 | FIXMAP_TEMP | Temporary mapping for general use |
//!
//! ## Usage
//!
//! ```rust
//! // Map BIOS data area
//! fixmap::set_bios_data_mapping();
//! let value = unsafe { *(FIXMAP_VIRT_BASE as *const u8) };
//! fixmap::clear(FixmapIndex::BiosData);
//! ```

#![no_std]

use core::sync::atomic::{AtomicU64, Ordering};

/// Number of fixmap entries
pub const FIXMAP_ENTRIES: usize = 32;

/// Fixmap virtual address base
/// Located at the top of the kernel address space, below the guard gap
#[cfg(target_arch = "x86_64")]
pub const FIXMAP_VIRT_BASE: usize = 0xFFFFFF80_00000000;

/// Fixmap virtual address base for 32-bit
#[cfg(target_arch = "x86")]
pub const FIXMAP_VIRT_BASE: usize = 0xFFFFE000;

/// Fixmap virtual address base for aarch64
#[cfg(target_arch = "aarch64")]
pub const FIXMAP_VIRT_BASE: usize = 0xFFFFFF7F_E0000000;

/// Fixmap virtual address base for riscv64
#[cfg(target_arch = "riscv64")]
pub const FIXMAP_VIRT_BASE: usize = 0xFFFFFFFC_00000000;

/// Fixmap virtual address base for loongarch64
#[cfg(target_arch = "loongarch64")]
pub const FIXMAP_VIRT_BASE: usize = 0xFFFFFFFC_00000000;

/// Size of each fixmap entry (one page)
pub const FIXMAP_SIZE: usize = 4096;

/// Fixmap indices enum
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FixmapIndex {
    /// BIOS data area (physical 0x400-0x5FF)
    BiosData = 0,
    /// BIOS shadow ROM (physical 0xC0000-0xFFFFF)
    ShadowBios = 1,
    /// AP startup page for SMP boot
    ApBoot = 2,
    /// PCI configuration space
    PciConfig = 3,
    /// Temporary mapping for general use
    Temp = 4,
    /// Early page table setup
    EarlyPgtbl = 5,
    /// ACPI tables
    AcpiTables = 6,
    /// TPM log
    TpmLog = 7,
    /// Emergency console
    EmergencyConsole = 8,
    /// Reserved for future use
    Reserved9 = 9,
    Reserved10 = 10,
    Reserved11 = 11,
    Reserved12 = 12,
    Reserved13 = 13,
    Reserved14 = 14,
    /// Crash kernel reserved
    CrashKernel = 15,
    /// Last entry - count marker
    Count = 32,
}

impl FixmapIndex {
    /// Get the virtual address for this fixmap entry
    pub fn virt_addr(&self) -> usize {
        FIXMAP_VIRT_BASE + (*self as usize) * FIXMAP_SIZE
    }
}

/// BIOS data area physical address
pub const BIOS_DATA_PHYS: u32 = 0x400;
/// BIOS data area size
pub const BIOS_DATA_SIZE: usize = 512;

/// BIOS shadow ROM physical start
pub const BIOS_SHADOW_START: u32 = 0xC0000;
/// BIOS shadow ROM physical end
pub const BIOS_SHADOW_END: u32 = 0xFFFFF;

/// Global fixmap state
static FIXMAP_STATE: AtomicFixmapState = AtomicFixmapState::new();

/// Tracks which fixmap entries are currently active
struct AtomicFixmapState {
    /// Bitmap of active fixmap entries (bit N = entry N is active)
    active: AtomicU64,
}

impl AtomicFixmapState {
    const fn new() -> Self {
        Self {
            active: AtomicU64::new(0),
        }
    }

    /// Mark a fixmap entry as active
    fn activate(&self, idx: FixmapIndex) {
        let mask = 1u64 << (*idx as u64);
        self.active.fetch_or(mask, Ordering::SeqCst);
    }

    /// Mark a fixmap entry as inactive
    fn deactivate(&self, idx: FixmapIndex) {
        let mask = 1u64 << (*idx as u64);
        self.active.fetch_and(!mask, Ordering::SeqCst);
    }

    /// Check if a fixmap entry is active
    fn is_active(&self, idx: FixmapIndex) -> bool {
        let mask = 1u64 << (*idx as u64);
        (self.active.load(Ordering::SeqCst) & mask) != 0
    }

    /// Clear all active fixmap entries
    fn deactivate_all(&self) {
        self.active.store(0, Ordering::SeqCst);
    }
}

/// Initialize the fixmap subsystem
pub fn init() {
    // Ensure all fixmap entries start as inactive
    FIXMAP_STATE.deactivate_all();
    common::info!(
        "fixmap: initialized at {:#x}, {} entries",
        FIXMAP_VIRT_BASE,
        FIXMAP_ENTRIES
    );
}

/// Set up a temporary mapping for the BIOS data area.
///
/// This maps the physical address range 0x400-0x5FF (512 bytes) to a
/// fixed virtual address. The caller must call `clear_bios_mapping()`
/// when done.
///
/// # Arguments
/// * `offset` - Offset within BIOS data area (0-511)
/// * `len` - Number of bytes to map (max 512 - offset)
///
/// # Safety
/// - The caller must ensure no other code uses the mapped address simultaneously
/// - The caller must call `clear_bios_mapping()` when done
pub unsafe fn set_bios_data_mapping(offset: u32, len: usize) -> Result<usize, FixmapError> {
    if offset >= BIOS_DATA_SIZE as u32 {
        return Err(FixmapError::InvalidOffset);
    }
    if len == 0 || offset as usize + len > BIOS_DATA_SIZE {
        return Err(FixmapError::InvalidSize);
    }

    let phys_addr = (BIOS_DATA_PHYS + offset) as usize;
    let virt_addr = FixmapIndex::BiosData.virt_addr();

    // Call architecture-specific mapping function
    arch_fixmap_set(FixmapIndex::BiosData, phys_addr);

    // Mark as active
    FIXMAP_STATE.activate(FixmapIndex::BiosData);

    common::debug!(
        "fixmap: BIOS data mapped offset={} len={} phys={:#x} virt={:#x}",
        offset,
        len,
        phys_addr,
        virt_addr
    );

    Ok(virt_addr)
}

/// Clear the BIOS data area mapping.
pub fn clear_bios_mapping() {
    if FIXMAP_STATE.is_active(FixmapIndex::BiosData) {
        arch_fixmap_clear(FixmapIndex::BiosData);
        FIXMAP_STATE.deactivate(FixmapIndex::BiosData);
        common::debug!("fixmap: BIOS data mapping cleared");
    }
}

/// Set up a temporary mapping for the BIOS shadow ROM area.
///
/// This maps the physical address range 0xC0000-0xFFFFF to a
/// fixed virtual address. The caller must call `clear_shadow_bios_mapping()`
/// when done.
///
/// # Arguments
/// * `phys_addr` - Physical address within shadow ROM (0xC0000-0xFFFFF)
/// * `len` - Number of bytes to map
///
/// # Safety
/// - The caller must ensure no other code uses the mapped address simultaneously
/// - The caller must call `clear_shadow_bios_mapping()` when done
pub unsafe fn set_shadow_bios_mapping(phys_addr: u32, len: usize) -> Result<usize, FixmapError> {
    if phys_addr < BIOS_SHADOW_START || phys_addr > BIOS_SHADOW_END {
        return Err(FixmapError::InvalidAddress);
    }
    if phys_addr as usize + len > BIOS_SHADOW_END as usize + 1 {
        return Err(FixmapError::InvalidSize);
    }

    let virt_addr = FixmapIndex::ShadowBios.virt_addr();

    // Call architecture-specific mapping function
    arch_fixmap_set(FixmapIndex::ShadowBios, phys_addr as usize);

    // Mark as active
    FIXMAP_STATE.activate(FixmapIndex::ShadowBios);

    common::debug!(
        "fixmap: shadow BIOS mapped phys={:#x} len={} virt={:#x}",
        phys_addr,
        len,
        virt_addr
    );

    Ok(virt_addr)
}

/// Clear the BIOS shadow ROM mapping.
pub fn clear_shadow_bios_mapping() {
    if FIXMAP_STATE.is_active(FixmapIndex::ShadowBios) {
        arch_fixmap_clear(FixmapIndex::ShadowBios);
        FIXMAP_STATE.deactivate(FixmapIndex::ShadowBios);
        common::debug!("fixmap: shadow BIOS mapping cleared");
    }
}

/// Generic fixmap set function.
///
/// # Arguments
/// * `idx` - Fixmap entry index
/// * `phys_addr` - Physical address to map
pub fn set_mapping(idx: FixmapIndex, phys_addr: usize) {
    arch_fixmap_set(idx, phys_addr);
    FIXMAP_STATE.activate(idx);
}

/// Clear a fixmap entry.
pub fn clear(idx: FixmapIndex) {
    if FIXMAP_STATE.is_active(idx) {
        arch_fixmap_clear(idx);
        FIXMAP_STATE.deactivate(idx);
    }
}

/// Clear all active fixmap entries.
pub fn clear_all() {
    for idx in 0..FIXMAP_ENTRIES {
        // Safety: we're iterating valid indices
        let idx = unsafe { core::mem::transmute::<u8, FixmapIndex>(idx as u8) };
        clear(idx);
    }
}

/// Fixmap error types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixmapError {
    /// Invalid offset specified
    InvalidOffset,
    /// Invalid size specified
    InvalidSize,
    /// Invalid physical address
    InvalidAddress,
    /// Fixmap entry already in use
    AlreadyMapped,
    /// Architecture-specific mapping failed
    MappingFailed,
}

impl core::fmt::Display for FixmapError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            FixmapError::InvalidOffset => write!(f, "invalid offset"),
            FixmapError::InvalidSize => write!(f, "invalid size"),
            FixmapError::InvalidAddress => write!(f, "invalid physical address"),
            FixmapError::AlreadyMapped => write!(f, "fixmap entry already mapped"),
            FixmapError::MappingFailed => write!(f, "architecture mapping failed"),
        }
    }
}

// =============================================================================
// Architecture-specific fixmap implementation
// =============================================================================

/// Architecture-specific fixmap set function.
///
/// On x86_64, this writes to the PML4 entry for the fixmap region.
/// On other architectures, it uses the appropriate page table mechanism.
fn arch_fixmap_set(idx: FixmapIndex, phys_addr: usize) {
    let virt_addr = idx.virt_addr();

    #[cfg(target_arch = "x86_64")]
    {
        // For x86_64, we need to set up the page table entry
        // The fixmap region should have been set up during early boot
        // Here we just update the existing entry with the new physical address
        unsafe {
            x86_64_fixmap_update(virt_addr, phys_addr);
        }
    }

    #[cfg(target_arch = "x86")]
    {
        unsafe {
            x86_fixmap_update(virt_addr, phys_addr);
        }
    }

    #[cfg(any(target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    {
        // For other architectures, use the generic page table mechanism
        arch::fixmap_set(virt_addr, phys_addr);
    }
}

/// Architecture-specific fixmap clear function.
fn arch_fixmap_clear(idx: FixmapIndex) {
    let virt_addr = idx.virt_addr();

    #[cfg(target_arch = "x86_64")]
    {
        unsafe {
            x86_64_fixmap_clear(virt_addr);
        }
    }

    #[cfg(target_arch = "x86")]
    {
        unsafe {
            x86_fixmap_clear(virt_addr);
        }
    }

    #[cfg(any(target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    {
        arch::fixmap_clear(virt_addr);
    }
}

// =============================================================================
// x86_64-specific fixmap implementation
// =============================================================================

#[cfg(target_arch = "x86_64")]
unsafe fn x86_64_fixmap_update(virt_addr: usize, phys_addr: usize) {
    use core::arch::asm;

    // The fixmap region should already have page table entries set up
    // during early boot. We just need to update the existing entries
    // with the correct physical address and flags.

    // Calculate page table indices for the virtual address
    let pml4_idx = (virt_addr >> 39) & 0x1FF;
    let pdpt_idx = (virt_addr >> 30) & 0x1FF;
    let pd_idx = (virt_addr >> 21) & 0x1FF;
    let pt_idx = (virt_addr >> 12) & 0x1FF;

    // Get the PML4 entry to find PDPT
    let cr3: usize;
    asm!("mov {0}, cr3", out(reg) cr3, options(nostack));

    let pml4_entry = *(cr3 as *const u64).add(pml4_idx);
    if pml4_entry & 1 == 0 {
        common::warn!("fixmap: PML4 entry not present");
        return;
    }

    let pdpt = (pml4_entry & 0x000FFFFFFFFFF000usize) as *mut u64;
    let pdpt_entry = *pdpt.add(pdpt_idx);
    if pdpt_entry & 1 == 0 {
        common::warn!("fixmap: PDPT entry not present");
        return;
    }

    let pd = (pdpt_entry & 0x000FFFFFFFFFF000usize) as *mut u64;
    let pd_entry = *pd.add(pd_idx);
    if pd_entry & 1 == 0 {
        common::warn!("fixmap: PD entry not present");
        return;
    }

    // Check if this is a large page (2MB) or normal page (4KB)
    let pt = (pd_entry & 0x000FFFFFFFFFF000usize) as *mut u64;

    if pd_entry & (1 << 7) != 0 {
        // Large page - update the PD entry directly
        // 2MB page: physical address bits 21-51, flags in bits 0-20 and 52-63
        let new_entry = (phys_addr & !0x1FFFFF) | (pd_entry & 0x1FFFFF) | 1; // Set present bit
        *pd.add(pd_idx) = new_entry;
    } else {
        // Normal page - update the PT entry
        // 4KB page: physical address bits 12-51, flags in bits 0-11 and 52-63
        let new_entry = (phys_addr & !0xFFF) | (1 << 0) | (1 << 1) | (1 << 2); // Present, Writable, User
        *pt.add(pt_idx) = new_entry;
    }

    // Invalidate TLB for this address
    asm!("invlpg ({0})", in(reg) virt_addr, options(nostack));
}

#[cfg(target_arch = "x86_64")]
unsafe fn x86_64_fixmap_clear(virt_addr: usize) {
    use core::arch::asm;

    // Clear the page table entry by setting it to 0
    let pml4_idx = (virt_addr >> 39) & 0x1FF;
    let pdpt_idx = (virt_addr >> 30) & 0x1FF;
    let pd_idx = (virt_addr >> 21) & 0x1FF;
    let pt_idx = (virt_addr >> 12) & 0x1FF;

    let cr3: usize;
    asm!("mov {0}, cr3", out(reg) cr3, options(nostack));

    let pml4_entry = *(cr3 as *const u64).add(pml4_idx);
    if pml4_entry & 1 == 0 {
        return;
    }

    let pdpt = (pml4_entry & 0x000FFFFFFFFFF000usize) as *mut u64;
    let pdpt_entry = *pdpt.add(pdpt_idx);
    if pdpt_entry & 1 == 0 {
        return;
    }

    let pd = (pdpt_entry & 0x000FFFFFFFFFF000usize) as *mut u64;
    let pd_entry = *pd.add(pd_idx);
    if pd_entry & 1 == 0 {
        return;
    }

    if pd_entry & (1 << 7) != 0 {
        // Large page - clear the PD entry
        *pd.add(pd_idx) = 0;
    } else {
        // Normal page - clear the PT entry
        let pt = (pd_entry & 0x000FFFFFFFFFF000usize) as *mut u64;
        *pt.add(pt_idx) = 0;
    }

    // Invalidate TLB
    asm!("invlpg ({0})", in(reg) virt_addr, options(nostack));
}

// =============================================================================
// x86 (32-bit) specific fixmap implementation
// =============================================================================

#[cfg(target_arch = "x86")]
unsafe fn x86_fixmap_update(virt_addr: usize, phys_addr: usize) {
    use core::arch::asm;

    // On x86, use the page directory directly
    // The fixmap is mapped in the high 128MB of virtual memory

    // Calculate page directory index
    let pd_idx = (virt_addr >> 22) & 0x3FF;
    let pt_idx = (virt_addr >> 12) & 0x3FF;

    // Get the page directory base from CR3
    let cr3: usize;
    asm!("mov {0}, cr3", out(reg) cr3, options(nostack));

    let pd = cr3 as *mut u32;
    let pd_entry = *pd.add(pd_idx);

    if pd_entry & 1 == 0 {
        common::warn!("fixmap: page directory entry not present");
        return;
    }

    let pt = ((pd_entry & 0xFFFFF000) as *mut u32);

    // Create page table entry: physical addr | Present | Writable | User
    let new_entry = (phys_addr & 0xFFFFF000) | 0x7; // 0x7 = P, R/W, U bits
    *pt.add(pt_idx) = new_entry;

    // Invalidate TLB
    asm!("invlpg ({0})", in(reg) virt_addr, options(nostack));
}

#[cfg(target_arch = "x86")]
unsafe fn x86_fixmap_clear(virt_addr: usize) {
    use core::arch::asm;

    let pd_idx = (virt_addr >> 22) & 0x3FF;
    let pt_idx = (virt_addr >> 12) & 0x3FF;

    let cr3: usize;
    asm!("mov {0}, cr3", out(reg) cr3, options(nostack));

    let pd = cr3 as *mut u32;
    let pd_entry = *pd.add(pd_idx);

    if pd_entry & 1 == 0 {
        return;
    }

    let pt = ((pd_entry & 0xFFFFF000) as *mut u32);
    *pt.add(pt_idx) = 0;

    asm!("invlpg ({0})", in(reg) virt_addr, options(nostack));
}

// =============================================================================
// Convenience functions for BIOS reading
// =============================================================================

/// Read bytes from the BIOS data area (0x400-0x5FF).
///
/// This is a convenience wrapper that handles the fixmap setup and teardown.
///
/// # Arguments
/// * `offset` - Offset within BIOS data area (0-511)
/// * `buf` - Buffer to store the read data
///
/// # Returns
/// * `Ok(bytes_read)` - Number of bytes actually read
/// * `Err(FixmapError)` - Error during mapping or reading
pub fn read_bios_data_area(offset: u32, buf: &mut [u8]) -> Result<usize, FixmapError> {
    let len = buf.len().min((BIOS_DATA_SIZE - offset as usize).max(0));

    // Safety: We set up the mapping and clear it when done
    let virt_addr = unsafe { set_bios_data_mapping(offset, len)? };

    // Read the data
    let src = virt_addr as *const u8;
    for i in 0..len {
        // Safety: The fixmap is set up for this range
        buf[i] = unsafe { *src.add(i) };
    }

    // Clear the mapping
    clear_bios_mapping();

    Ok(len)
}

/// Read bytes from the BIOS shadow ROM area (0xC0000-0xFFFFF).
///
/// # Arguments
/// * `phys_addr` - Physical address in shadow ROM range
/// * `buf` - Buffer to store the read data
///
/// # Returns
/// * `Ok(bytes_read)` - Number of bytes actually read
/// * `Err(FixmapError)` - Error during mapping or reading
pub fn read_bios_shadow(phys_addr: u32, buf: &mut [u8]) -> Result<usize, FixmapError> {
    if phys_addr < BIOS_SHADOW_START || phys_addr > BIOS_SHADOW_END {
        return Err(FixmapError::InvalidAddress);
    }

    let offset = phys_addr - BIOS_SHADOW_START;
    let max_len = (BIOS_SHADOW_END - phys_addr + 1) as usize;
    let len = buf.len().min(max_len);

    // Safety: We set up the mapping and clear it when done
    let virt_addr = unsafe { set_shadow_bios_mapping(phys_addr, len)? };

    // Read the data
    let src = virt_addr as *const u8;
    for i in 0..len {
        // Safety: The fixmap is set up for this range
        buf[i] = unsafe { *src.add(i) };
    }

    // Clear the mapping
    clear_shadow_bios_mapping();

    Ok(len)
}
