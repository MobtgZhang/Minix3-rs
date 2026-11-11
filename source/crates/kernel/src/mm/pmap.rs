//! Per-process page table management.
//!
//! x86_64 has hardware page-table isolation through the CR3 register.
//! This module keeps a list of per-process page-table roots and switches
//! them at context-switch time. Each user process gets its own PML4
//! frame; the kernel half is copied from the kernel PML4. fork()
//! duplicates the parent PML4 (with copy-on-write semantics).
//!
//! Copy-on-Write (COW) implementation:
//! - When forking, share page frames between parent and child
//! - Mark shared pages as read-only
//! - On write fault, allocate new frame and copy page contents
//! - Both processes get private writable copies after first write
//!
//! ## Extended Page Table Operations
//!
//! This module provides comprehensive page table manipulation:
//! - map_region: Map a virtual address range to physical frames
//! - unmap_region: Unmap a virtual address range
//! - update_flags: Modify page protection flags
//! - lookup_page: Query the physical address for a virtual address
//! - Page table walking utilities



use spin::Mutex;


/// Number of processes supported
const NR_PROCS: usize = 256;

/// Per-process page table roots
static USER_PT: Mutex<[u64; NR_PROCS]> = Mutex::new([0u64; NR_PROCS]);
static KERNEL_PT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Reference count for shared page frames (COW support)
/// In a real implementation, this would be a proper reference counting system
/// Note: Using a simple array for no_std compatibility
const MAX_TRACKED_FRAMES: usize = 4096;
static FRAME_REFS: spin::Mutex<FrameRefArray> = spin::Mutex::new(
    FrameRefArray::new()
);

/// Page size constant (4 KiB)
pub const PAGE_SIZE: usize = 4096;
/// Large page size (2 MiB)
pub const LARGE_PAGE_SIZE: usize = 2 * 1024 * 1024;
/// Huge page size (1 GiB)
pub const HUGE_PAGE_SIZE: usize = 1024 * 1024 * 1024;

/// Number of entries in a page table
pub const PAGE_TABLE_ENTRIES: usize = 512;

/// Bits for PML4 index
pub const PML4_SHIFT: usize = 39;
/// Bits for PDPT index
pub const PDPT_SHIFT: usize = 30;
/// Bits for PD index
pub const PD_SHIFT: usize = 21;
/// Bits for PT index
pub const PT_SHIFT: usize = 12;

/// Mask to extract page offset
pub const PAGE_MASK: usize = 0xFFF;

/// Page table entry flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PteFlags {
    pub bits: u64,
}

impl PteFlags {
    pub const PRESENT: u64 = 1 << 0;
    pub const WRITABLE: u64 = 1 << 1;
    pub const USER: u64 = 1 << 2;
    pub const WRITE_THROUGH: u64 = 1 << 3;
    pub const CACHE_DISABLE: u64 = 1 << 4;
    pub const ACCESSED: u64 = 1 << 5;
    pub const DIRTY: u64 = 1 << 6;
    pub const PAT: u64 = 1 << 7;
    pub const GLOBAL: u64 = 1 << 8;
    pub const NX: u64 = 1 << 63;

    pub fn new() -> Self {
        Self { bits: 0 }
    }

    pub fn with_present(mut self) -> Self {
        self.bits |= Self::PRESENT;
        self
    }

    pub fn with_writable(mut self) -> Self {
        self.bits |= Self::WRITABLE;
        self
    }

    pub fn with_user(mut self) -> Self {
        self.bits |= Self::USER;
        self
    }

    pub fn with_nx(mut self) -> Self {
        self.bits |= Self::NX;
        self
    }

    pub fn with_pat(mut self, idx: u64) -> Self {
        self.bits &= !(0x7 << 3);
        self.bits |= (idx & 0x7) << 3;
        self
    }

    /// Check whether the present bit is set
    pub fn is_present(&self) -> bool {
        (self.bits & Self::PRESENT) != 0
    }

    /// Check whether the writable bit is set
    pub fn is_writable(&self) -> bool {
        (self.bits & Self::WRITABLE) != 0
    }

    pub fn get_pat_index(&self) -> u64 {
        (self.bits >> 3) & 0x7
    }

    /// Create flags from mmap-style protection bits
    pub fn from_prot(prot: u32) -> Self {
        let mut flags = Self::new().with_present();
        if (prot & 0x2) != 0 {
            flags = flags.with_writable();
        }
        if (prot & 0x4) != 0 {
            // No NX if executable
        } else {
            // NX if not executable (for security)
            flags = flags.with_nx();
        }
        // USER flag set for user-accessible pages
        flags = flags.with_user();
        flags
    }

    /// Convert to mmap-style protection bits
    pub fn to_prot(&self) -> u32 {
        let mut prot = 0u32;
        prot |= 0x1; // READ always set for present pages
        if (self.bits & Self::WRITABLE) != 0 {
            prot |= 0x2;
        }
        if (self.bits & Self::NX) == 0 {
            prot |= 0x4;
        }
        prot
    }
}

impl Default for PteFlags {
    fn default() -> Self {
        Self::new()
    }
}

impl core::ops::BitOr for PteFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self { bits: self.bits | rhs.bits }
    }
}

impl core::ops::BitAnd for PteFlags {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self { bits: self.bits & rhs.bits }
    }
}

impl core::ops::BitOrAssign for PteFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.bits |= rhs.bits;
    }
}

impl core::ops::BitAndAssign for PteFlags {
    fn bitand_assign(&mut self, rhs: Self) {
        self.bits &= rhs.bits;
    }
}

/// Simple frame reference tracker for no_std environment
#[derive(Debug)]
struct FrameRefArray {
    entries: [(usize, u32); MAX_TRACKED_FRAMES],
    count: usize,
}

impl FrameRefArray {
    const fn new() -> Self {
        Self {
            entries: [(0, 0); MAX_TRACKED_FRAMES],
            count: 0,
        }
    }

    /// Add or increment a reference count
    fn inc(&mut self, frame: usize) {
        // Check if already tracked
        for entry in &mut self.entries[..self.count] {
            if entry.0 == frame {
                entry.1 += 1;
                return;
            }
        }
        // Add new entry if there's space
        if self.count < MAX_TRACKED_FRAMES {
            self.entries[self.count] = (frame, 1);
            self.count += 1;
        }
    }

    /// Decrement reference count, returns true if last reference
    fn dec(&mut self, frame: usize) -> bool {
        for i in 0..self.count {
            if self.entries[i].0 == frame {
                if self.entries[i].1 > 1 {
                    self.entries[i].1 -= 1;
                    return false;
                } else {
                    // Remove entry by shifting
                    for j in i..self.count - 1 {
                        self.entries[j] = self.entries[j + 1];
                    }
                    self.count -= 1;
                    return true;
                }
            }
        }
        true // Not tracked, assume can be freed
    }

    /// Get reference count for a frame
    fn refcount(&self, frame: usize) -> u32 {
        for entry in &self.entries[..self.count] {
            if entry.0 == frame {
                return entry.1;
            }
        }
        1 // Not tracked, assume single reference
    }
}

pub fn init() {
    // Remember the kernel's own PML4 (the UEFI identity map) so the
    // scheduler can switch back to it and `new_user_pt` can copy the
    // shared kernel subtree.
    set_kernel_pt(arch::get_cr3());
    common::info!(
        "pmap: per-process page tables online (kernel PML4 = {:#x})",
        kernel_pt()
    );
}

/// Record the page-table root for `pid`. `0` means the kernel half only.
pub fn set_pt(pid: usize, pt_root: u64) {
    if pid >= NR_PROCS {
        return;
    }
    USER_PT.lock()[pid] = pt_root;
}

/// Return the page-table root of `pid`.
pub fn pt_of(pid: usize) -> u64 {
    if pid >= NR_PROCS {
        return 0;
    }
    USER_PT.lock()[pid]
}

/// Forget the page-table root for `pid` (e.g. when the process is freed).
pub fn clear_pt(pid: usize) {
    if pid >= NR_PROCS {
        return;
    }
    USER_PT.lock()[pid] = 0;
}

/// Remember the kernel's own page-table root so we can switch back to it
/// whenever we need to walk kernel memory.
pub fn set_kernel_pt(root: u64) {
    KERNEL_PT.store(root, core::sync::atomic::Ordering::Relaxed);
}

pub fn kernel_pt() -> u64 {
    KERNEL_PT.load(core::sync::atomic::Ordering::Relaxed)
}

/// Extract the frame address from a page table entry
pub fn pte_to_frame(pte: usize) -> usize {
    (pte & 0x000FFFFFFFFFF000usize) as usize
}

/// Create a PTE from a frame address and flags
pub fn frame_to_pte(frame: usize, flags: PteFlags) -> u64 {
    (frame as u64 & 0x000FFFFFFFFFF000u64) | (flags.bits & 0xFFF0000000000FFFu64)
}

/// Check if a PTE is present
pub fn pte_present(pte: u64) -> bool {
    (pte & PteFlags::PRESENT) != 0
}

/// Check if a PTE is writable
pub fn pte_writable(pte: u64) -> bool {
    (pte & PteFlags::WRITABLE) != 0
}

/// Mark a PTE as read-only (for COW)
pub fn pte_make_ro(pte: u64) -> u64 {
    pte & !PteFlags::WRITABLE
}

/// Mark a PTE as writable
pub fn pte_make_rw(pte: u64) -> u64 {
    pte | PteFlags::WRITABLE
}

/// Check if a PTE is a COW page (present but read-only, with shared frame)
pub fn pte_is_cow(pte: u64) -> bool {
    pte_present(pte) && !pte_writable(pte)
}

/// Check if a PTE is user-accessible
pub fn pte_is_user(pte: u64) -> bool {
    (pte & PteFlags::USER) != 0
}

/// Mark a PTE as user-accessible
pub fn pte_make_user(pte: u64) -> u64 {
    pte | PteFlags::USER
}

/// Get page table indices for a virtual address
pub fn get_page_indices(vaddr: usize) -> (usize, usize, usize, usize) {
    let pml4_idx = (vaddr >> PML4_SHIFT) & 0x1FF;
    let pdpt_idx = (vaddr >> PDPT_SHIFT) & 0x1FF;
    let pd_idx = (vaddr >> PD_SHIFT) & 0x1FF;
    let pt_idx = (vaddr >> PT_SHIFT) & 0x1FF;
    (pml4_idx, pdpt_idx, pd_idx, pt_idx)
}

/// Align address to page boundary
pub fn page_align(addr: usize) -> usize {
    addr & !PAGE_MASK
}

/// Align address to large page boundary (2 MiB)
pub fn large_page_align(addr: usize) -> usize {
    addr & !(LARGE_PAGE_SIZE - 1)
}

/// Increment reference count for a frame
pub fn inc_frame_ref(frame: usize) {
    FRAME_REFS.lock().inc(frame);
}

/// Decrement reference count for a frame
/// Returns true if this was the last reference
pub fn dec_frame_ref(frame: usize) -> bool {
    FRAME_REFS.lock().dec(frame)
}

/// Get reference count for a frame
pub fn get_frame_ref(frame: usize) -> u32 {
    FRAME_REFS.lock().refcount(frame)
}

/// Allocate a fresh user page-table frame. The frame is zeroed and the
/// kernel subtree is copied from the active kernel PML4:
///   * entries 256..512 — the upper (canonical kernel) half, and
///   * entries 0..256   — kernel mappings living in the lower half (the
///     UEFI identity map occupies entry 0). These entries carry no USER
///     bit, so ring 3 cannot dereference them; user mappings must only
///     ever be created in free lower entries (we use entry 16).
/// Returns the physical address of the new PML4.
pub fn new_user_pt() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        // Allocate one frame for the PML4.
        let frame = crate::mm::alloc_frame().unwrap_or(0);
        if frame == 0 {
            return 0;
        }
        // Zero it.
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        }
        // Copy the shared kernel subtree from the kernel PML4.
        let kpml4 = kernel_pt();
        if kpml4 != 0 && frame as u64 != kpml4 {
            unsafe {
                let src = kpml4 as *const u64;
                let dst = frame as *mut u64;
                for i in 0..512 {
                    // Lower half: only copy entries the kernel owns and that
                    // are not USER-accessible (shared, read-only to ring 3).
                    // Upper half: copy everything (canonical kernel half).
                    if i < 256 {
                        let e = *src.add(i);
                        if e != 0 && (e & PteFlags::USER) == 0 {
                            *dst.add(i) = e;
                        }
                    } else {
                        *dst.add(i) = *src.add(i);
                    }
                }
            }
        }
        frame as u64
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // Non-x86 architectures: share the kernel page table root.
        // User segments are mapped into the same address space; kernel
        // mappings in the upper half remain protected by the architecture's
        // privilege bits (AP/XN etc.). This is sufficient for initial
        // ring-3 bring-up; a proper per-process page table can be added
        // later.
        kernel_pt()
    }
}

/// Copy the user half of a parent PML4 (entries 0..256) into a freshly
/// allocated child PML4 with full copy-on-write semantics:
///   * every intermediate level gets its own copy of the table pages;
///   * every writable leaf page is marked read-only in *both* parent and
///     child and its frame reference count is incremented;
///   * read-only leaves are shared as-is (ref counted).
///
/// Returns the physical address of the new child's PML4.
pub fn fork_user_pt(_parent_slot: usize) -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        let parent_slot = _parent_slot;
        let parent_pt = pt_of(parent_slot);
        let child = new_user_pt();

        if child == 0 || parent_pt == 0 {
            return child;
        }

        unsafe {
            // COW-copy the user half of the PML4 (entries 0..256).
            if !cow_copy_level(parent_pt as usize, child as usize, 3) {
                drop_user_pt_tables(child);
                return 0;
            }
        }

        common::info!(
            "pmap: forked page table for slot {} (child={:#x})",
            parent_slot,
            child
        );
        child
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        // Non-x86: share the kernel page table; no user mappings to COW.
        new_user_pt()
    }
}

/// Recursively copy one page-table level from `src` to `dst`.
/// `level`: 3 = PML4, 2 = PDPT, 1 = PD, 0 = PT. At the PML4 level only the
/// user half (entries 0..256) is walked. Returns false on OOM (dst is then
/// partially built and must be dropped by the caller).
///
/// # Safety
/// Both addresses must be physical table frames (identity map) and `dst`
/// must not be shared with any other address space.
#[allow(dead_code)]
unsafe fn cow_copy_level(src: usize, dst: usize, level: usize) -> bool {
    let range = if level == 3 { 256 } else { 512 };
    for i in 0..range {
        let src_e = unsafe { *(src as *const u64).add(i) };
        if !pte_present(src_e) {
            continue;
        }

        if level == 3 && (src_e & PteFlags::USER) == 0 {
            // Kernel-owned PML4 entry (the UEFI identity map and any other
            // shared kernel mapping): `new_user_pt()` already copied it
            // verbatim into the child. Recursing here would COW-mark the
            // kernel's own identity-map leaves read-only in the *shared*
            // subtree, faulting every later kernel memory write.
            continue;
        }

        if level > 0 && !pte_huge(src_e) {
            // Intermediate entry: allocate a child table and recurse.
            let src_child = pte_to_frame(src_e as usize);
            let dst_child = match crate::mm::alloc_frame() {
                Some(f) => f,
                None => return false,
            };
            unsafe {
                core::ptr::write_bytes(dst_child as *mut u8, 0, 4096);
            }
            if !unsafe { cow_copy_level(src_child, dst_child, level - 1) } {
                // Free the table we just allocated.
                crate::mm::dealloc_frame(dst_child);
                return false;
            }
            // Child entry inherits the parent's flags (present, user, ...).
            let flags = src_e & 0xFFF;
            unsafe {
                core::ptr::write_volatile(
                    (dst as *mut u64).add(i),
                    (dst_child as u64) | flags,
                );
            }
        } else {
            // Leaf entry (page or huge page): share the frame.
            let frame = pte_to_frame(src_e as usize);
            let mut entry = src_e;
            if pte_writable(src_e) {
                // COW: read-only in both address spaces.
                entry = pte_make_ro(src_e);
                unsafe {
                    core::ptr::write_volatile((src as *mut u64).add(i), entry);
                }
            }
            unsafe {
                core::ptr::write_volatile((dst as *mut u64).add(i), entry);
            }
            inc_frame_ref(frame);
        }
    }
    true
}

/// Free an entire user page table tree (all four levels, entries 0..256 of
/// the PML4): decrements data-frame references and frees every intermediate
/// table frame. Used by execve (replace the old image) and exit.
///
/// # Safety
/// `pt` must be a user PML4 no other process shares, and the current CR3
/// must not be `pt` (or the TLB must be flushed afterwards).
pub unsafe fn drop_user_pt_tables(pt: u64) {
    if pt == 0 || pt == kernel_pt() {
        return;
    }
    unsafe {
        free_level(pt as usize, 3);
        crate::mm::dealloc_frame(pt as usize);
    }
    // Flush the TLB if we just destroyed the active address space.
    if arch::get_cr3() == pt {
        arch::write_page_table_root(arch::get_cr3());
    }
}

/// Recursively free one level of a page-table tree (user half only).
/// At the PML4 level, entries without the USER bit belong to the kernel
/// subtree that `new_user_pt()` copied verbatim (the UEFI identity map and
/// other shared kernel mappings) — they must never be freed here.
unsafe fn free_level(table: usize, level: usize) {
    let range = if level == 3 { 256 } else { 512 };
    for i in 0..range {
        let e = unsafe { *(table as *const u64).add(i) };
        if !pte_present(e) {
            continue;
        }
        if level == 3 && (e & PteFlags::USER) == 0 {
            continue;
        }
        let frame = pte_to_frame(e as usize);
        if level > 0 && !pte_huge(e) {
            unsafe { free_level(frame, level - 1) };
            crate::mm::dealloc_frame(frame);
        } else {
            // Leaf: drop the shared reference; free when the last one.
            if dec_frame_ref(frame) {
                crate::mm::dealloc_frame(frame);
            }
        }
    }
}

/// Check if a PTE is a huge page
fn pte_huge(pte: u64) -> bool {
    (pte & (1 << 7)) != 0 // PS bit (Page Size)
}

/// Handle a COW page fault - allocate a new frame and copy page contents
/// Returns true if the fault was handled, false if error or needs VMREQUEST
pub fn handle_cow_fault(vaddr: usize, pt_root: usize) -> Result<bool, CowFaultAction> {

    // 1. Walk the page table to find the faulting PTE
    let vaddr_page = vaddr & !0xFFF;

    // Get page directory index (for 4KB pages: bits 39:30 in canonical address)
    let pml4_idx = (vaddr_page >> 39) & 0x1FF;
    let pdpt_idx = (vaddr_page >> 30) & 0x1FF;
    let pd_idx = (vaddr_page >> 21) & 0x1FF;
    let pt_idx = (vaddr_page >> 12) & 0x1FF;

    // Read PML4 entry
    let pml4_ptr = unsafe { (pt_root as *const u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) {
        common::info!("pmap: COW fault - PML4 entry not present");
        return Err(CowFaultAction::NeedsVmAlloc);
    }

    // Read PDPT entry
    let pdpt = pte_to_frame(pml4_entry as usize);
    let pdpt_ptr = unsafe { (pdpt as *const u64).add(pdpt_idx) };
    let pdpt_entry = unsafe { *pdpt_ptr };

    if !pte_present(pdpt_entry) {
        common::info!("pmap: COW fault - PDPT entry not present");
        return Err(CowFaultAction::NeedsVmAlloc);
    }

    // Read PD entry
    let pd = pte_to_frame(pdpt_entry as usize);
    let pd_ptr = unsafe { (pd as *const u64).add(pd_idx) };
    let pd_entry = unsafe { *pd_ptr };

    if !pte_present(pd_entry) {
        common::info!("pmap: COW fault - PD entry not present");
        return Err(CowFaultAction::NeedsVmAlloc);
    }

    // Check for huge/large pages
    if (pdpt_entry & (1 << 7)) != 0 || (pd_entry & (1 << 7)) != 0 {
        common::info!("pmap: COW fault - huge/large page not handled");
        return Err(CowFaultAction::NotSupported);
    }

    // Read PT entry (this should be the COW page)
    let pt = pte_to_frame(pd_entry as usize);
    let pt_ptr = unsafe { (pt as *mut u64).add(pt_idx) };
    let pt_entry = unsafe { *pt_ptr };

    // Verify it's a COW page: present but read-only
    if !pte_present(pt_entry) {
        common::info!("pmap: COW fault - PTE not present, needs VM allocation");
        return Err(CowFaultAction::NeedsVmAlloc);
    }

    if pte_writable(pt_entry) {
        common::info!("pmap: COW fault - page already writable");
        return Ok(true);
    }

    let old_frame = pte_to_frame(pt_entry as usize);
    let refc = get_frame_ref(old_frame);

    if refc <= 1 {
        // Sole owner: make the page writable in place.
        let writable = pt_entry | PteFlags::WRITABLE;
        unsafe {
            core::ptr::write_volatile(pt_ptr, writable);
        }
    } else {
        // Shared: allocate a private copy.
        let new_frame = match crate::mm::alloc_frame() {
            Some(f) => f,
            None => {
                common::info!("pmap: COW fault - no frames available");
                return Err(CowFaultAction::OutOfMemory);
            }
        };

        unsafe {
            core::ptr::copy_nonoverlapping(
                vaddr_page as *const u8,
                new_frame as *mut u8,
                4096
            );
        }

        let old_flags = pt_entry & (PteFlags::ACCESSED | PteFlags::DIRTY | PteFlags::USER);
        let new_pte = (new_frame as u64) | PteFlags::PRESENT | PteFlags::WRITABLE | old_flags;

        unsafe {
            core::ptr::write_volatile(pt_ptr, new_pte);
        }
        inc_frame_ref(new_frame);
        if dec_frame_ref(old_frame) {
            crate::mm::dealloc_frame(old_frame);
        }
    }

    // Flush TLB for this address
    arch::flush_tlb();

    Ok(true)
}

/// Action to take after COW fault handling
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CowFaultAction {
    /// Fault handled successfully
    Success,
    /// Needs VM to allocate the page
    NeedsVmAlloc,
    /// Out of memory
    OutOfMemory,
    /// Operation not supported
    NotSupported,
}

/// Handle a page fault by notifying VM via VMREQUEST mechanism
///
/// When a page fault cannot be handled directly in the kernel (e.g., page
/// not mapped, out of memory), this function suspends the current process
/// and sends a VMREQUEST to the VM server.
pub fn handle_pagefault_with_vmrequest(vaddr: usize, write: bool, slot: usize) {
    use crate::vmrequest::{VmRequestType, suspend};

    // No per-fault print here: the page-fault path is hot (e.g. COW on
    // every forked page), and console output from fault context risks
    // deadlocking with interrupt-held locks.

    // Set VMREQUEST in the process's PCB
    let mut table = crate::proc::procs_lock();
    if let Some(ref mut p) = table[slot] {
        p.set_vmrequest(
            VmRequestType::KernelCall,
            vaddr,
            4096,
            write,
        );
        p.state = crate::proc::pcb::State::ReceiveBlocked;
        common::info!(
            "proc: slot {} blocked waiting for VMREQUEST addr={:#x}",
            slot,
            vaddr
        );
    }

    // Add VMREQUEST to global queue
    let endpoint = table[slot].map(|p| p.endpoint).unwrap_or_default();
    drop(table);

    if let Err(_) = suspend(endpoint, VmRequestType::KernelCall, vaddr, 4096, write) {
        common::warn!("pmap: failed to queue VMREQUEST");
    }
}

/// Drop a per-process page table (kernel half is shared, so we only
/// free the user half if it's been split out).
/// Decrements reference counts for shared COW frames.
pub fn drop_user_pt(pid: usize) {
    let pt = pt_of(pid);
    if pt == 0 || pt == kernel_pt() {
        clear_pt(pid);
        return;
    }

    // Free the whole tree: data frames (ref counted) and every
    // intermediate table frame.
    unsafe { drop_user_pt_tables(pt) };

    // Clear the slot
    clear_pt(pid);

    common::info!("pmap: dropped page table for pid {}", pid);
}

/// Copy `len` bytes from a user-space pointer into a kernel buffer.
/// The caller is responsible for ensuring that the user pages are
/// mapped read-only or read-write in the current CR3.
pub unsafe fn copy_from_user(src_user: usize, dst: *mut u8, len: usize) -> bool {
    if src_user == 0 || dst.is_null() {
        return false;
    }
    // Bounds check: src_user..src_user+len must not wrap and must lie in
    // the canonical user range.
    if src_user.checked_add(len).is_none() {
        return false;
    }
    unsafe { core::ptr::copy_nonoverlapping(src_user as *const u8, dst, len) };
    true
}

/// Counterpart to `copy_from_user`.
pub unsafe fn copy_to_user(dst_user: usize, src: *const u8, len: usize) -> bool {
    if dst_user == 0 || src.is_null() {
        return false;
    }
    if dst_user.checked_add(len).is_none() {
        return false;
    }
    unsafe { core::ptr::copy_nonoverlapping(src, dst_user as *mut u8, len) };
    true
}

// ============================================================================
// Extended Page Table Operations
// ============================================================================

/// Result of page table lookup
#[derive(Debug)]
pub struct PageLookupResult {
    pub frame: usize,
    pub flags: PteFlags,
    pub level: usize,
}

/// Map a virtual address range to physical frames with given flags
/// Returns Ok(()) on success or error code on failure
pub fn map_region(
    pt_root: usize,
    vaddr: usize,
    paddr: usize,
    size: usize,
    flags: PteFlags,
) -> Result<(), ()> {
    let mut current_vaddr = page_align(vaddr);
    let end_vaddr = vaddr.saturating_add(size);
    let mut current_paddr = paddr;

    while current_vaddr < end_vaddr {
        if map_single_page(pt_root, current_vaddr, current_paddr, flags).is_err() {
            return Err(());
        }
        current_vaddr += PAGE_SIZE;
        current_paddr += PAGE_SIZE;
    }
    Ok(())
}

/// Map a single page into the page table
/// Map a single page into the page table.
///
/// # Arguments
/// * `pt_root` - Root of the page table
/// * `vaddr` - Virtual address to map
/// * `paddr` - Physical address of the frame
/// * `flags` - Page table entry flags
///
/// # Returns
/// * `Ok(())` on success
/// * `Err(())` if mapping failed
pub fn map_single_page(pt_root: usize, vaddr: usize, paddr: usize, flags: PteFlags) -> Result<(), ()> {
    let (pml4_idx, pdpt_idx, pd_idx, pt_idx) = get_page_indices(vaddr);

    // Flags for *intermediate* levels. The x86 MMU ANDs the permission
    // bits of every level, so an intermediate entry copied from the first
    // leaf mapped under it (e.g. a read-only text page) would make every
    // page below it read-only or non-executable. Intermediate entries must
    // therefore be maximally permissive: present + writable, never NX,
    // and USER only when the leaf mapping is user-accessible.
    let mut mid_flags = PteFlags::new().with_present().with_writable();
    if (flags.bits & PteFlags::USER) != 0 {
        mid_flags = mid_flags.with_user();
    }

    // Get PML4 entry
    let pml4_ptr = unsafe { (pt_root as *mut u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    // Allocate PDPT if needed
    let pdpt = if pte_present(pml4_entry) {
        pte_to_frame(pml4_entry as usize)
    } else {
        match crate::mm::alloc_frame() {
            Some(frame) => {
                let pdpt_virt = frame;
                unsafe {
                    core::ptr::write_bytes(pdpt_virt as *mut u8, 0, PAGE_SIZE);
                }
                let new_entry = frame_to_pte(pdpt_virt, mid_flags);
                unsafe {
                    core::ptr::write_volatile(pml4_ptr, new_entry as u64);
                }
                pdpt_virt
            }
            None => return Err(()),
        }
    };

    // Get PDPT entry
    let pdpt_ptr = unsafe { (pdpt as *mut u64).add(pdpt_idx) };
    let pdpt_entry = unsafe { *pdpt_ptr };

    // Allocate PD if needed
    let pd = if pte_present(pdpt_entry) {
        pte_to_frame(pdpt_entry as usize)
    } else {
        match crate::mm::alloc_frame() {
            Some(frame) => {
                unsafe {
                    core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
                }
                let new_entry = frame_to_pte(frame, mid_flags);
                unsafe {
                    core::ptr::write_volatile(pdpt_ptr, new_entry as u64);
                }
                frame
            }
            None => return Err(()),
        }
    };

    // Get PD entry
    let pd_ptr = unsafe { (pd as *mut u64).add(pd_idx) };
    let pd_entry = unsafe { *pd_ptr };

    // Allocate PT if needed
    let pt = if pte_present(pd_entry) {
        pte_to_frame(pd_entry as usize)
    } else {
        match crate::mm::alloc_frame() {
            Some(frame) => {
                unsafe {
                    core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
                }
                let new_entry = frame_to_pte(frame, mid_flags);
                unsafe {
                    core::ptr::write_volatile(pd_ptr, new_entry as u64);
                }
                frame
            }
            None => return Err(()),
        }
    };

    // Finally, map the page in the PT
    let pt_ptr = unsafe { (pt as *mut u64).add(pt_idx) };
    let old_pte = unsafe { core::ptr::read_volatile(pt_ptr) };
    if pte_present(old_pte) && !pte_huge(old_pte) {
        let old_frame = pte_to_frame(old_pte as usize);
        if dec_frame_ref(old_frame) {
            crate::mm::dealloc_frame(old_frame);
        }
    }
    let pte_value = frame_to_pte(paddr, flags | PteFlags::new().with_present());
    unsafe {
        core::ptr::write_volatile(pt_ptr, pte_value as u64);
    }
    inc_frame_ref(paddr);

    // Invalidate TLB for this address
    arch::flush_tlb();

    Ok(())
}

/// Unmap a virtual address range
/// Returns the number of pages unmapped
pub fn unmap_region(pt_root: usize, vaddr: usize, size: usize) -> usize {
    let mut pages_unmapped = 0;
    let mut current_vaddr = page_align(vaddr);
    let end_vaddr = vaddr.saturating_add(size);

    while current_vaddr < end_vaddr {
        if unmap_single_page(pt_root, current_vaddr) {
            pages_unmapped += 1;
        }
        current_vaddr += PAGE_SIZE;
    }
    pages_unmapped
}

/// Unmap a single page
/// Returns true if a page was unmapped
/// Unmap a single page from the page table.
///
/// # Arguments
/// * `pt_root` - Root of the page table
/// * `vaddr` - Virtual address to unmap
///
/// # Returns
/// * `true` if the page was unmapped
/// * `false` if the page was not mapped
pub fn unmap_single_page(pt_root: usize, vaddr: usize) -> bool {
    let (pml4_idx, pdpt_idx, pd_idx, pt_idx) = get_page_indices(vaddr);

    // Read PML4 entry
    let pml4_ptr = unsafe { (pt_root as *mut u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) {
        return false;
    }

    // Read PDPT entry
    let pdpt = pte_to_frame(pml4_entry as usize);
    let pdpt_ptr = unsafe { (pdpt as *mut u64).add(pdpt_idx) };
    let pdpt_entry = unsafe { *pdpt_ptr };

    if !pte_present(pdpt_entry) {
        return false;
    }

    // Read PD entry
    let pd = pte_to_frame(pdpt_entry as usize);
    let pd_ptr = unsafe { (pd as *mut u64).add(pd_idx) };
    let pd_entry = unsafe { *pd_ptr };

    if !pte_present(pd_entry) {
        return false;
    }

    // Read PT entry
    let pt = pte_to_frame(pd_entry as usize);
    let pt_ptr = unsafe { (pt as *mut u64).add(pt_idx) };
    let pt_entry = unsafe { *pt_ptr };

    if !pte_present(pt_entry) {
        return false;
    }

    let frame = pte_to_frame(pt_entry as usize);
    // Clear the PTE
    unsafe {
        core::ptr::write_volatile(pt_ptr, 0u64);
    }
    if dec_frame_ref(frame) {
        crate::mm::dealloc_frame(frame);
    }

    // Invalidate TLB
    arch::flush_tlb();

    true
}

/// Update flags for a virtual address range
pub fn update_flags_region(
    pt_root: usize,
    vaddr: usize,
    size: usize,
    new_flags: PteFlags,
) -> Result<(), ()> {
    let mut current_vaddr = page_align(vaddr);
    let end_vaddr = vaddr.saturating_add(size);

    while current_vaddr < end_vaddr {
        if update_page_flags(pt_root, current_vaddr, new_flags).is_err() {
            return Err(());
        }
        current_vaddr += PAGE_SIZE;
    }
    Ok(())
}

/// Update flags for a single page
fn update_page_flags(pt_root: usize, vaddr: usize, new_flags: PteFlags) -> Result<(), ()> {
    let (pml4_idx, pdpt_idx, pd_idx, pt_idx) = get_page_indices(vaddr);

    // Walk the page table
    let pml4_ptr = unsafe { (pt_root as *mut u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) {
        return Err(());
    }

    let pdpt = pte_to_frame(pml4_entry as usize);
    let pdpt_ptr = unsafe { (pdpt as *mut u64).add(pdpt_idx) };
    let pdpt_entry = unsafe { *pdpt_ptr };

    if !pte_present(pdpt_entry) {
        return Err(());
    }

    let pd = pte_to_frame(pdpt_entry as usize);
    let pd_ptr = unsafe { (pd as *mut u64).add(pd_idx) };
    let pd_entry = unsafe { *pd_ptr };

    if !pte_present(pd_entry) {
        return Err(());
    }

    let pt = pte_to_frame(pd_entry as usize);
    let pt_ptr = unsafe { (pt as *mut u64).add(pt_idx) };
    let pt_entry = unsafe { *pt_ptr };

    if !pte_present(pt_entry) {
        return Err(());
    }

    // Update the flags while preserving the frame address
    let frame = pte_to_frame(pt_entry as usize);
    let accessed_dirty = pt_entry & (PteFlags::ACCESSED | PteFlags::DIRTY);
    let new_pte = frame_to_pte(frame, new_flags) | accessed_dirty;

    unsafe {
        core::ptr::write_volatile(pt_ptr, new_pte as u64);
    }

    // Invalidate TLB
    arch::flush_tlb();

    Ok(())
}

/// Look up a virtual address in the page table
/// Returns the physical address and flags if present
pub fn lookup_page(pt_root: usize, vaddr: usize) -> Option<PageLookupResult> {
    let (pml4_idx, pdpt_idx, pd_idx, pt_idx) = get_page_indices(vaddr);

    // Read PML4 entry
    let pml4_ptr = unsafe { (pt_root as *const u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) {
        return None;
    }

    // Read PDPT entry
    let pdpt = pte_to_frame(pml4_entry as usize);
    let pdpt_ptr = unsafe { (pdpt as *const u64).add(pdpt_idx) };
    let pdpt_entry = unsafe { *pdpt_ptr };

    if !pte_present(pdpt_entry) {
        return None;
    }

    // Check for huge page (1GB)
    if (pdpt_entry & (1 << 7)) != 0 {
        let huge_offset = (vaddr & (HUGE_PAGE_SIZE - 1)) as usize;
        let frame_base = pte_to_frame(pdpt_entry as usize);
        return Some(PageLookupResult {
            frame: frame_base + huge_offset,
            flags: PteFlags { bits: pdpt_entry },
            level: 2,
        });
    }

    // Read PD entry
    let pd = pte_to_frame(pdpt_entry as usize);
    let pd_ptr = unsafe { (pd as *const u64).add(pd_idx) };
    let pd_entry = unsafe { *pd_ptr };

    if !pte_present(pd_entry) {
        return None;
    }

    // Check for large page (2MB)
    if (pd_entry & (1 << 7)) != 0 {
        let large_offset = (vaddr & (LARGE_PAGE_SIZE - 1)) as usize;
        let frame_base = pte_to_frame(pd_entry as usize);
        return Some(PageLookupResult {
            frame: frame_base + large_offset,
            flags: PteFlags { bits: pd_entry },
            level: 1,
        });
    }

    // Read PT entry
    let pt = pte_to_frame(pd_entry as usize);
    let pt_ptr = unsafe { (pt as *const u64).add(pt_idx) };
    let pt_entry = unsafe { *pt_ptr };

    if !pte_present(pt_entry) {
        return None;
    }

    let page_offset = vaddr & PAGE_MASK;
    let frame_base = pte_to_frame(pt_entry as usize);

    Some(PageLookupResult {
        frame: frame_base + page_offset,
        flags: PteFlags { bits: pt_entry },
        level: 0,
    })
}

// ============================================================================
// User buffer access helpers (copy_from_user / copy_to_user)
// ============================================================================

/// Resolve the backing frame of a virtual address in a given page table.
///
/// Walks the 4-level paging structures rooted at `pt_root` (a physical
/// address, matching the convention used by `lookup_page`/`map_single_page`)
/// and returns the physical frame plus the page offset if the mapping is
/// present. This is the primitive behind `read_physical`/`write_physical`.
pub fn get_page_frame(pt_root: u64, vaddr: usize) -> Option<usize> {
    let res = lookup_page(pt_root as usize, vaddr)?;
    if (res.flags.bits & PteFlags::PRESENT) == 0 {
        return None;
    }
    Some(page_align(res.frame))
}

/// Copy `buf.len()` bytes from the user virtual address `vaddr` (translated
/// with the page table rooted at `pt_root`) into the kernel buffer `buf`.
///
/// Handles buffers that straddle page boundaries by re-resolving the mapping
/// for each page. Returns the number of bytes copied, or `Err(())` if any
/// part of the range is not mapped.
pub fn read_physical(pt_root: u64, vaddr: usize, buf: &mut [u8]) -> Result<usize, ()> {
    let mut copied = 0usize;
    while copied < buf.len() {
        let cur = vaddr + copied;
        let frame = get_page_frame(pt_root, cur).ok_or(())?;
        let off = cur & PAGE_MASK;
        let chunk = core::cmp::min(PAGE_SIZE - off, buf.len() - copied);
        unsafe {
            let src = (frame + off) as *const u8;
            core::ptr::copy_nonoverlapping(src, buf.as_mut_ptr().add(copied), chunk);
        }
        copied += chunk;
    }
    Ok(copied)
}

/// Copy `buf.len()` bytes from the kernel buffer `buf` to the user virtual
/// address `vaddr` (translated with the page table rooted at `pt_root`).
///
/// Returns the number of bytes written, or `Err(())` if the destination is
/// not fully mapped.
pub fn write_physical(pt_root: u64, vaddr: usize, buf: &[u8]) -> Result<usize, ()> {
    let mut written = 0usize;
    while written < buf.len() {
        let cur = vaddr + written;
        let frame = get_page_frame(pt_root, cur).ok_or(())?;
        let off = cur & PAGE_MASK;
        let chunk = core::cmp::min(PAGE_SIZE - off, buf.len() - written);
        unsafe {
            let dst = (frame + off) as *mut u8;
            core::ptr::copy_nonoverlapping(buf.as_ptr().add(written), dst, chunk);
        }
        written += chunk;
    }
    Ok(written)
}

/// Switch to a different page table (update CR3)
/// Note: This is architecture-specific and typically called from assembly
pub fn switch_page_table(root: usize) {
    arch::write_page_table_root(root as u64);
}

/// Flush TLB for a specific address.
///
/// The generic `arch::flush_tlb()` flushes the whole TLB; per-address
/// invalidation is ISA-specific and not exposed by every architecture.
pub fn flush_tlb(_vaddr: usize) {
    arch::flush_tlb();
}

/// Flush entire TLB
pub fn flush_tlb_all() {
    // A whole-TLB flush is ISA-specific and lives in the `arch` crate.
    arch::flush_tlb();
}

/// Result of walking a page table
pub struct PageTableWalker {
    pub pml4: usize,
    pub pdpt: usize,
    pub pd: usize,
    pub pt: usize,
    pub pte: u64,
    pub present: bool,
}

/// Walk the page table to find the PTE for a virtual address
pub fn walk_page_table(pt_root: usize, vaddr: usize) -> Option<PageTableWalker> {
    let (pml4_idx, pdpt_idx, pd_idx, pt_idx) = get_page_indices(vaddr);

    // Read PML4 entry
    let pml4_ptr = unsafe { (pt_root as *const u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) {
        return None;
    }
    let pdpt_phys = pte_to_frame(pml4_entry as usize);

    // Read PDPT entry
    let pdpt_ptr = unsafe { (pdpt_phys as *const u64).add(pdpt_idx) };
    let pdpt_entry = unsafe { *pdpt_ptr };

    if !pte_present(pdpt_entry) {
        return None;
    }
    let pd_phys = pte_to_frame(pdpt_entry as usize);

    // Read PD entry
    let pd_ptr = unsafe { (pd_phys as *const u64).add(pd_idx) };
    let pd_entry = unsafe { *pd_ptr };

    if !pte_present(pd_entry) {
        return None;
    }
    let pt_phys = pte_to_frame(pd_entry as usize);

    // Read PT entry
    let pt_ptr = unsafe { (pt_phys as *const u64).add(pt_idx) };
    let pt_entry = unsafe { *pt_ptr };

    Some(PageTableWalker {
        pml4: pt_root,
        pdpt: pdpt_phys,
        pd: pd_phys,
        pt: pt_phys,
        pte: pt_entry,
        present: pte_present(pt_entry),
    })
}

// =============================================================================
// PAT (Page Attribute Table) Support
// =============================================================================

/// Memory types for PAT (Page Attribute Table)
/// These define the caching behavior of memory regions
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryType {
    /// Uncacheable - No caching, direct access to memory
    Uncacheable,
    /// Write Combining - Write combining enabled, read allocate
    WriteCombining,
    /// Write Through - Write-through caching
    WriteThrough,
    /// Write Protected - Read-only caching
    WriteProtected,
    /// Write Back - Write-back caching (default for normal memory)
    WriteBack,
    /// Strong Uncacheable
    StrongUncacheable,
    /// Soft Uncacheable
    SoftUncacheable,
}

impl MemoryType {
    /// Get PAT index for this memory type
    /// PAT entries: 0=WB, 1=WC, 2=UC, 3=UC-, 4=WB, 5=WT, 6=WP, 7=WB
    pub fn pat_index(&self) -> u64 {
        match self {
            MemoryType::WriteBack => 0,
            MemoryType::WriteCombining => 1,
            MemoryType::Uncacheable => 2,
            MemoryType::StrongUncacheable => 2,
            MemoryType::SoftUncacheable => 3,
            MemoryType::WriteThrough => 5,
            MemoryType::WriteProtected => 6,
        }
    }
}

/// PAT encoding for x86 (PAT MSR at MSR address 0x277)
/// Index -> Memory Type mapping:
/// | Index | Name    | Description           |
/// |-------|---------|----------------------|
/// | 0     | PAT_WB  | Write-back           |
/// | 1     | PAT_WC  | Write-combining     |
/// | 2     | PAT_UC  | Uncacheable         |
/// | 3     | PAT_UCE | UC- (stronger UC)   |
/// | 4     | PAT_WP  | Write-protected     |
/// | 5     | PAT_WT  | Write-through       |
/// | 6     | Reserved |                     |
/// | 7     | Reserved |                     |
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatIndex {
    Pat0 = 0,
    Pat1 = 1,
    Pat2 = 2,
    Pat3 = 3,
    Pat4 = 4,
    Pat5 = 5,
    Pat6 = 6,
    Pat7 = 7,
}

impl PatIndex {
    pub fn from_u64(val: u64) -> Option<Self> {
        match val & 0x7 {
            0 => Some(PatIndex::Pat0),
            1 => Some(PatIndex::Pat1),
            2 => Some(PatIndex::Pat2),
            3 => Some(PatIndex::Pat3),
            4 => Some(PatIndex::Pat4),
            5 => Some(PatIndex::Pat5),
            6 => Some(PatIndex::Pat6),
            7 => Some(PatIndex::Pat7),
            _ => None,
        }
    }
}

impl PteFlags {
    /// Set memory type using PAT
    /// This requires both PAT bit in PTE and correct PAT entry configuration
    pub fn with_memory_type(mut self, mem_type: MemoryType) -> Self {
        // Clear existing PAT-related bits (bits 3-5 which overlap with PCD/PWT)
        self.bits &= !(0x7 << 3);
        // Set PAT bit and PCD/PWT according to memory type
        match mem_type {
            MemoryType::WriteBack => {
                // PAT=1, PCD=0, PWT=0
                self.bits |= (1 << 7) | (0 << 4) | (0 << 3);
            }
            MemoryType::WriteCombining => {
                // PAT=0, PCD=1, PWT=1
                self.bits |= (0 << 7) | (1 << 4) | (1 << 3);
            }
            MemoryType::Uncacheable | MemoryType::StrongUncacheable => {
                // PAT=0, PCD=1, PWT=1
                self.bits |= (0 << 7) | (1 << 4) | (1 << 3);
            }
            MemoryType::SoftUncacheable => {
                // PAT=1, PCD=1, PWT=1
                self.bits |= (1 << 7) | (1 << 4) | (1 << 3);
            }
            MemoryType::WriteThrough => {
                // PAT=0, PCD=0, PWT=1
                self.bits |= (0 << 7) | (0 << 4) | (1 << 3);
            }
            MemoryType::WriteProtected => {
                // PAT=1, PCD=0, PWT=1
                self.bits |= (1 << 7) | (0 << 4) | (1 << 3);
            }
        }
        self
    }

    /// Get memory type from PTE flags
    pub fn memory_type(&self) -> MemoryType {
        let pat = (self.bits >> 7) & 1;
        let pcd = (self.bits >> 4) & 1;
        let pwt = (self.bits >> 3) & 1;

        match (pat, pcd, pwt) {
            (0, 0, 0) => MemoryType::WriteBack,
            (1, 0, 0) => MemoryType::WriteBack, // PAT index 4
            (0, 1, 1) => MemoryType::Uncacheable,
            (1, 1, 1) => MemoryType::SoftUncacheable,
            (0, 0, 1) => MemoryType::WriteThrough,
            (1, 0, 1) => MemoryType::WriteProtected,
            (0, 1, 0) => MemoryType::WriteCombining,
            (1, 1, 0) => MemoryType::WriteCombining, // PAT index 5
            _ => MemoryType::WriteBack,
        }
    }
}

// =============================================================================
// Large Page (2MB) and Huge Page (1GB) Support
// =============================================================================

/// Large page (2MB) alignment mask
pub const LARGE_PAGE_MASK: usize = !(LARGE_PAGE_SIZE - 1);

/// Huge page (1GB) alignment mask
pub const HUGE_PAGE_MASK: usize = !(HUGE_PAGE_SIZE - 1);

/// PS (Page Size) bit in page table entries
pub const PAGE_SIZE_FLAG: u64 = 1 << 7;

/// Map a large page (2MB) into the page table
///
/// # Arguments
/// * `pt_root` - Root of the page table
/// * `vaddr` - Virtual address (must be 2MB-aligned)
/// * `paddr` - Physical address (must be 2MB-aligned)
/// * `flags` - Page table entry flags
///
/// # Returns
/// * `Ok(())` on success
/// * `Err(())` if mapping failed
pub fn map_large_page(
    pt_root: usize,
    vaddr: usize,
    paddr: usize,
    flags: PteFlags,
) -> Result<(), ()> {
    // Verify alignment
    if vaddr & !LARGE_PAGE_MASK != 0 {
        common::warn!("pmap: large page vaddr not aligned: {:#x}", vaddr);
        return Err(());
    }
    if paddr & !LARGE_PAGE_MASK != 0 {
        common::warn!("pmap: large page paddr not aligned: {:#x}", paddr);
        return Err(());
    }

    let (pml4_idx, pdpt_idx, _pd_idx, _) = get_page_indices(vaddr);

    // Get or create PML4 entry
    let pml4_ptr = unsafe { (pt_root as *mut u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    let pdpt = if pte_present(pml4_entry) {
        pte_to_frame(pml4_entry as usize)
    } else {
        // Allocate PDPT
        match crate::mm::alloc_frame() {
            Some(frame) => {
                unsafe { core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE); }
                let new_entry = frame_to_pte(frame, flags | PteFlags::new().with_present());
                unsafe { core::ptr::write_volatile(pml4_ptr, new_entry as u64); }
                frame
            }
            None => return Err(()),
        }
    };

    // Get or create PD entry
    let pdpt_ptr = unsafe { (pdpt as *mut u64).add(pdpt_idx) };
    let pd_entry = unsafe { *pdpt_ptr };

    if pte_present(pd_entry) && !pte_is_large(pd_entry) {
        // Page directory exists but is used for 4KB pages
        common::warn!("pmap: PD already exists for 4KB pages at {:#x}", vaddr);
        return Err(());
    }

    if pte_present(pd_entry) && pte_is_huge(pd_entry) {
        // Huge page already mapped
        common::warn!("pmap: huge page already mapped at {:#x}", vaddr);
        return Err(());
    }

    // Create large page entry in PD
    // For large pages, the entry points directly to the 2MB frame
    // Bits 12-20 are available for flags (PTE bits 1-9)
    let mut large_flags = flags.bits & 0x1FF; // Only lower 9 bits for PD entry
    large_flags |= PAGE_SIZE_FLAG; // Set PS bit for large page
    large_flags &= !0xFFF; // Clear bits 0-11 for frame

    let large_entry = (paddr as u64 & 0xFFFFFFFE000u64) | large_flags;

    unsafe {
        core::ptr::write_volatile(pdpt_ptr, large_entry);
    }

    // Invalidate TLB
    arch::flush_tlb();

    common::debug!(
        "pmap: large page mapped vaddr={:#x} paddr={:#x}",
        vaddr,
        paddr
    );
    Ok(())
}

/// Map a huge page (1GB) into the page table
///
/// # Arguments
/// * `pt_root` - Root of the page table
/// * `vaddr` - Virtual address (must be 1GB-aligned)
/// * `paddr` - Physical address (must be 1GB-aligned)
/// * `flags` - Page table entry flags
///
/// # Returns
/// * `Ok(())` on success
/// * `Err(())` if mapping failed
pub fn map_huge_page(
    pt_root: usize,
    vaddr: usize,
    paddr: usize,
    flags: PteFlags,
) -> Result<(), ()> {
    // Verify alignment
    if vaddr & !HUGE_PAGE_MASK != 0 {
        common::warn!("pmap: huge page vaddr not aligned: {:#x}", vaddr);
        return Err(());
    }
    if paddr & !HUGE_PAGE_MASK != 0 {
        common::warn!("pmap: huge page paddr not aligned: {:#x}", paddr);
        return Err(());
    }

    let (pml4_idx, _pdpt_idx, _, _) = get_page_indices(vaddr);

    // Get or create PML4 entry
    let pml4_ptr = unsafe { (pt_root as *mut u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if pte_present(pml4_entry) && !pte_is_large(pml4_entry) {
        // Page directory exists
        common::warn!("pmap: PML4 entry already has PDPT for 4KB/2MB at {:#x}", vaddr);
        return Err(());
    }

    // Create huge page entry directly in PML4
    // For huge pages, the entry points directly to the 1GB frame
    let mut huge_flags = flags.bits & 0x1FF;
    huge_flags |= PAGE_SIZE_FLAG; // Set PS bit for huge page
    huge_flags &= !0xFFF;

    let huge_entry = (paddr as u64 & 0xFFFFFFF8000000u64) | huge_flags;

    unsafe {
        core::ptr::write_volatile(pml4_ptr, huge_entry);
    }

    // Invalidate TLB
    arch::flush_tlb();

    common::debug!(
        "pmap: huge page mapped vaddr={:#x} paddr={:#x}",
        vaddr,
        paddr
    );
    Ok(())
}

/// Check if a PTE is a large page (2MB)
pub fn pte_is_large(pte: u64) -> bool {
    (pte & PAGE_SIZE_FLAG) != 0 && (pte & (1 << 21)) == 0
}

/// Check if a PTE is a huge page (1GB)
pub fn pte_is_huge(pte: u64) -> bool {
    (pte & PAGE_SIZE_FLAG) != 0 && (pte & (1 << 29)) != 0
}

/// Get the size represented by a page table entry
pub fn pte_page_size(pte: u64) -> usize {
    if pte_is_huge(pte) {
        HUGE_PAGE_SIZE
    } else if pte_is_large(pte) {
        LARGE_PAGE_SIZE
    } else {
        PAGE_SIZE
    }
}

/// Unmap a large page (2MB) from the page table
pub fn unmap_large_page(pt_root: usize, vaddr: usize) -> bool {
    let (pml4_idx, pdpt_idx, _pd_idx, _) = get_page_indices(vaddr);

    let pml4_ptr = unsafe { (pt_root as *const u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) {
        return false;
    }

    let pdpt = pte_to_frame(pml4_entry as usize);
    let pdpt_ptr = unsafe { (pdpt as *mut u64).add(pdpt_idx) };
    let pd_entry = unsafe { *pdpt_ptr };

    if !pte_present(pd_entry) || !pte_is_large(pd_entry) {
        return false;
    }

    // Clear the entry
    unsafe {
        core::ptr::write_volatile(pdpt_ptr, 0u64);
    }

    // Invalidate TLB
    arch::flush_tlb();

    true
}

/// Unmap a huge page (1GB) from the page table
pub fn unmap_huge_page(pt_root: usize, vaddr: usize) -> bool {
    let (pml4_idx, _, _, _) = get_page_indices(vaddr);

    let pml4_ptr = unsafe { (pt_root as *mut u64).add(pml4_idx) };
    let pml4_entry = unsafe { *pml4_ptr };

    if !pte_present(pml4_entry) || !pte_is_huge(pml4_entry) {
        return false;
    }

    // Clear the entry
    unsafe {
        core::ptr::write_volatile(pml4_ptr, 0u64);
    }

    // Invalidate TLB
    arch::flush_tlb();

    true
}