//! Virtual Memory server (VM) – handles mmap/munmap/mprotect/brk/fork/exec.
//!
//! This server manages the per-process virtual address space. It keeps a
//! table of mapped regions and forwards requests to the kernel via
//! `SYS_VMCTL` and `SYS_GETINFO` syscalls.
//!
//! Message protocol (all messages are `RawMessage` / 64 bytes):
//! - `m_type`       = call number (VM_*)
//! - m_type offsets are used for call-specific arguments (see handlers below)

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { unsafe {
core::arch::asm!("hlt", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "aarch64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "riscv64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "loongarch64")]
        unsafe { unsafe {
core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags))
    }; }
    }
}

use bitflags::bitflags;
use common::error::Error;
use common::message::callnr::*;
use common::{Endpoint, RawMessage};
use common::{info, warn};
use libsys::syscall::kc::SYS_VMCTL;
use servers_common::run_server;

// ─── Constants ────────────────────────────────────────────────────────────────

/// VM server endpoint.
const VM_ENDPOINT: Endpoint = Endpoint::new(0x13);

/// Maximum number of memory regions per process.
const MAX_REGIONS: usize = 64;

/// Maximum number of processes tracked by VM.
const MAX_PROCESSES: usize = 256;

/// Default region size when length=0 (64 MiB).
const DEFAULT_REGION_SIZE: usize = 64 * 1024 * 1024;

/// Page size (must match `common::consts::PAGE_SIZE`).
const PAGE_SIZE: usize = 4096;

/// Round up to nearest page boundary.
const fn page_align(size: usize) -> usize {
    (size + PAGE_SIZE - 1) & !(PAGE_SIZE - 1)
}

/// User-space base address (architecture-dependent).
const USER_BASE: usize = {
    #[cfg(target_arch = "x86")]
    {
        0x4000_0000usize
    }
    #[cfg(target_arch = "x86_64")]
    {
        0x0000_4000_0000usize
    }
    #[cfg(target_arch = "aarch64")]
    {
        0x0000_4000_0000usize
    }
    #[cfg(target_arch = "riscv64")]
    {
        0x0000_4000_0000usize
    }
    #[cfg(target_arch = "loongarch64")]
    {
        0x0000_4000_0000usize
    }
    #[cfg(target_arch = "x86")]
    {
        0x0800_0000usize
    }
};

/// Top of user address space.
const USER_TOP: usize = USER_BASE + 0x4000_0000usize;

// ─── Region flags ─────────────────────────────────────────────────────────────

bitflags! {
    /// Memory region protection and type flags.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct RegionFlags: u32 {
        const READ     = 1 << 0;
        const WRITE    = 1 << 1;
        const EXEC     = 1 << 2;
        const GROWSDOWN  = 1 << 4;
        const GROWSEXTEND = 1 << 5;
        const SHARED   = 1 << 6;
        const PRIVATE  = 1 << 7;
        const FIXED    = 1 << 8;
        const ANONYMOUS = 1 << 9;
        const STACK    = 1 << 10;
        const TEXT     = 1 << 11;
        const DATA     = 1 << 12;
        const HEAP     = 1 << 13;
        const MMAP     = 1 << 14;
    }
}

impl RegionFlags {
    /// Convert mmap-style `prot` bits (PROT_READ/WRITE/EXEC) into RegionFlags.
    fn from_mmap_prot(prot: u32) -> Self {
        let mut flags = RegionFlags::empty();
        if prot & 0x1 != 0 {
            flags |= RegionFlags::READ;
        }
        if prot & 0x2 != 0 {
            flags |= RegionFlags::WRITE;
        }
        if prot & 0x4 != 0 {
            flags |= RegionFlags::EXEC;
        }
        flags
    }

    /// Convert mprotect-style `prot` bits into RegionFlags (subset).
    fn from_mprotect_prot(prot: u32) -> Self {
        Self::from_mmap_prot(prot)
    }

    /// Check if this region is writable.
    fn is_writable(&self) -> bool {
        self.contains(RegionFlags::WRITE)
    }
}

// ─── Region ──────────────────────────────────────────────────────────────────

/// A single mapped memory region in a process's address space.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Region {
    /// Start virtual address (page-aligned).
    pub start: usize,
    /// End virtual address (exclusive, page-aligned).
    pub end: usize,
    /// Protection and type flags.
    pub flags: RegionFlags,
    /// File offset (0 for anonymous mappings).
    pub offset: u64,
    /// Vnode index (0 for anonymous mappings).
    pub vnode_idx: u32,
    /// Reference count: fork increments, free/exit decrements, the region is
    /// released (unmapped) when it reaches zero.
    pub ref_count: u32,
}

impl Default for Region {
    fn default() -> Self {
        Self::empty()
    }
}

impl Region {
    /// Create an empty (inactive) region.
    const fn empty() -> Self {
        Self {
            start: 0,
            end: 0,
            flags: RegionFlags::empty(),
            offset: 0,
            vnode_idx: 0,
            ref_count: 0,
        }
    }

    /// Return the length of this region in bytes.
    #[inline]
    pub fn len(&self) -> usize {
        self.end.wrapping_sub(self.start)
    }

    /// Check whether this region is active (mapped).
    #[inline]
    pub fn is_active(&self) -> bool {
        self.start != 0 || self.end != 0
    }
}

// ─── Process VM state ────────────────────────────────────────────────────────

/// Per-process VM state tracked by the VM server.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ProcessVm {
    /// Program break (end of heap). 0 means uninitialized.
    pub brk: usize,
    /// Process endpoint.
    pub endpoint: Endpoint,
}

impl ProcessVm {
    const fn empty() -> Self {
        Self {
            brk: 0,
            endpoint: Endpoint::new(0),
        }
    }
}

// ─── Static state ─────────────────────────────────────────────────────────────

/// Region table: 64 entries per process (indexed by endpoint number % MAX_PROCESSES).
/// In the current single-process scaffold this is used as a flat table.
static mut REGIONS: [Region; MAX_REGIONS] = [Region::empty(); MAX_REGIONS];

/// Per-process VM state.
static mut PROCESSES: [ProcessVm; MAX_PROCESSES] = [ProcessVm::empty(); MAX_PROCESSES];

// ─── Helpers ────────────────────────────────────────────────────────────────

// ─── Syscall ABI ─────────────────────────────────────────────────────────────

/// Perform a raw kernel syscall. Used internally for SYS_VMCTL and SYS_GETINFO.
///
/// The ABI matches the Minix kernel syscall convention:
/// - x86_64: RAX = call number, RDI = pointer to args[6]
/// - x86:    EAX = call number, EBX = pointer to args[6]
/// - aarch64: X0 = call number, X1 = pointer to args[6]
/// - riscv64: A7 = call number, A0 = pointer to args[6]
/// - loongarch64: A7 = call number, A0 = pointer to args[6]
#[inline(always)]
fn raw_syscall(nr: u32, args: &[u64; 6]) -> i32 {
    let ret: i32;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        unsafe {
core::arch::asm!(
            "mov rax, {nr}",
            "mov rdi, {a}",
            "syscall",
            nr = in(reg) nr as u64,
            a = in(reg) args.as_ptr() as u64,
            lateout("rax") ret,
            options(nostack, preserves_flags)
        )
    };
    }
    #[cfg(target_arch = "x86")]
    unsafe {
        unsafe {
core::arch::asm!(
            "push ebx",
            "mov eax, {nr}",
            "mov ebx, {a}",
            "int 0x80",
            "pop ebx",
            nr = in(reg) nr as u32,
            a = in(reg) args.as_ptr() as u32,
            lateout("eax") ret,
            options(nostack, preserves_flags)
        )
    };
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        unsafe {
core::arch::asm!(
            "mov x0, {nr}",
            "mov x1, {a}",
            "svc #0",
            nr = in(reg) nr as u64,
            a = in(reg) args.as_ptr() as u64,
            lateout("x0") ret,
            options(nostack, preserves_flags)
        )
    };
    }
    #[cfg(target_arch = "riscv64")]
    unsafe {
        unsafe {
core::arch::asm!(
            "mv a0, {nr}",
            "mv a1, {a}",
            "ecall",
            nr = in(reg) nr as u64,
            a = in(reg) args.as_ptr() as u64,
            lateout("a0") ret,
            options(nostack, preserves_flags)
        )
    };
    }
    #[cfg(target_arch = "loongarch64")]
    unsafe {
        unsafe {
core::arch::asm!(
            "move $a7, {nr}",
            "move $a0, {a}",
            "syscall 0",
            nr = in(reg) nr as u64,
            a = in(reg) args.as_ptr() as u64,
            lateout("$a0") ret,
            options(nostack, preserves_flags)
        )
    };
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64")))]
    {
        let _ = (nr, args);
        ret = 0;
    }
    ret
}

/// Send a SYS_VMCTL call to the kernel.
/// `request` is the VMCTL sub-operation; `addr`/`len` are operation-specific.
fn vmctl_call(request: usize, addr: usize, len: usize) -> i32 {
    let args = [0u64, request as u64, addr as u64, len as u64, 0, 0];
    raw_syscall(SYS_VMCTL, &args)
}

/// Allocate the next free region slot.
fn alloc_region() -> Option<&'static mut Region> {
    unsafe {
        for r in REGIONS.iter_mut() {
            if !r.is_active() {
                return Some(r);
            }
        }
        None
    }
}

/// Find the region that contains (or starts at) the given address.
fn find_region(addr: usize) -> Option<&'static mut Region> {
    unsafe {
        for r in REGIONS.iter_mut() {
            if r.is_active() && addr >= r.start && addr < r.end {
                return Some(r);
            }
        }
        None
    }
}

/// Find the region that exactly starts at the given address.
fn find_region_at(addr: usize) -> Option<&'static mut Region> {
    unsafe {
        for r in REGIONS.iter_mut() {
            if r.is_active() && r.start == addr {
                return Some(r);
            }
        }
        None
    }
}

/// Find a gap of at least `size` bytes in the user address space.
/// Starts searching from `hint` if non-zero.
fn find_free_addr(hint: usize, size: usize) -> Option<usize> {
    let start = if hint != 0 { hint } else { USER_BASE };
    let end_limit = USER_TOP.saturating_sub(size);

    let mut cursor = page_align(start);

    // Scan through all regions looking for a gap
    let regions = unsafe { &mut REGIONS[..] };
    let mut starts: [usize; MAX_REGIONS] = [0; MAX_REGIONS];
    let mut count = 0;
    for r in regions.iter() {
        if r.is_active() {
            starts[count] = r.start;
            count += 1;
        }
    }
    starts[..count].sort_unstable();
    let sorted = &mut starts[..count];

    // Check gap before first region
    if cursor < sorted.first().copied().unwrap_or(USER_TOP) {
        let gap_end = sorted.first().copied().unwrap_or(end_limit + 1);
        if cursor + size <= gap_end {
            return Some(cursor);
        }
    }

    // Check gaps between regions
    for window in sorted.windows(2) {
        let after = page_align(window[0]);
        let before = window[1];
        if after < before && after >= cursor && after + size <= before {
            return Some(after);
        }
    }

    // Check gap after last region
    let last_end = sorted.last().copied().unwrap_or(USER_BASE);
    let after_last = page_align(last_end);
    if after_last >= cursor && after_last + size <= end_limit {
        return Some(after_last);
    }

    // No gap found – start from base if hint was 0
    if hint == 0 && USER_BASE + size <= end_limit {
        return Some(USER_BASE);
    }

    None
}

/// Deallocate (clear) a region.
fn free_region(r: &mut Region) {
    let _ = vmctl_call(/* VMCTL_UNMAP = */ 2, r.start, r.len());
    *r = Region::empty();
}

/// Drop one reference to a region. When the count reaches zero the region
/// is unmapped and its slot released; callers still holding a reference
/// (e.g. a forked child) keep the mapping alive.
fn drop_region(r: &mut Region) {
    if r.ref_count == 0 {
        *r = Region::empty();
        return;
    }
    r.ref_count -= 1;
    if r.ref_count == 0 {
        let _ = vmctl_call(/* VMCTL_UNMAP = */ 2, r.start, r.len());
        *r = Region::empty();
    }
}

/// Clear all regions (used on exec and exit), dropping this process's
/// reference on each. Regions shared with other processes (e.g. forked
/// children) survive until their reference count reaches zero.
fn clear_all_regions() {
    unsafe {
        for r in REGIONS.iter_mut() {
            if r.is_active() {
                drop_region(r);
            }
        }
    }
}

/// Copy all regions from parent to child (used on fork).
/// Returns the number of regions copied, or a negative errno on failure.
fn copy_regions_to_child() -> isize {
    let mut count = 0isize;
    unsafe {
        for r in REGIONS.iter_mut() {
            if !r.is_active() {
                continue;
            }
            // Find a free slot in the parent table (same table in scaffold)
            // and register with kernel via VMCTL
            let result = vmctl_call(
                /* VMCTL_MAP = */ 1,
                r.start,
                r.len(),
            );
            if result < 0 {
                warn!("vm: fork copy region failed: {}", result);
                return result as isize;
            }
            // Fork shares the parent's regions with the child: one more
            // reference per copied region.
            r.ref_count = r.ref_count.saturating_add(1);
            count += 1;
        }
    }
    count
}

/// Register a new region with the kernel via SYS_VMCTL.
fn kernel_map(start: usize, len: usize, flags: RegionFlags) -> i32 {
    vmctl_call(/* VMCTL_MAP = */ 1, start, len)
}

/// Unregister a region from the kernel via SYS_VMCTL.
fn kernel_unmap(start: usize, len: usize) -> i32 {
    vmctl_call(/* VMCTL_UNMAP = */ 2, start, len)
}

/// Update protection of an existing mapped region via SYS_VMCTL.
fn kernel_protect(start: usize, len: usize, flags: RegionFlags) -> i32 {
    // Encode flags in the len field using a sub-request pattern.
    // Real Minix uses a separate VMCTL_SETMAPPINGS or similar mechanism.
    // Here we pass the writable bit in the high bits of len.
    let encoded_len = len | ((flags.is_writable() as usize) << 31);
    vmctl_call(/* VMCTL_PROTECT = */ 3, start, encoded_len)
}

// ─── Server entry point ─────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("vm: VM server starting (endpoint {:?})", VM_ENDPOINT);

    // Initialize brk for the init process to just past the data segment base.
    // Real Minix queries the kernel for the actual end of the loaded image.
    // Here we use a safe default just above USER_BASE.
    unsafe {
        PROCESSES[0] = ProcessVm {
            brk: USER_BASE + 0x1000,
            endpoint: Endpoint::new(0),
        };
    }

    run_server(handle)
}

// ─── Message handlers ────────────────────────────────────────────────────────

/// Main message dispatch.
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();

    // Route VM_* calls
    match call {
        // ── VM_MAP (0x200) ────────────────────────────────────────────────
        // Add a memory mapping and return the address.
        // Message layout:
        //   m_type       = VM_MAP (0x200)
        //   offset  4-7  = length in bytes
        //   offset  8-11 = mmap flags (MAP_ANONYMOUS, MAP_FIXED, ...)
        //   offset 12-15 = file descriptor / vnode index
        //   offset 16-19 = file offset
        //   offset 20-23 = protection bits (PROT_READ/WRITE/EXEC)
        //   offset 24-27 = hint address (upper 32 bits on 64-bit, or 0)
        //   offset 28-31 = hint address (lower 32 bits)
        VM_MAP => {
            handle_vm_map(msg, &mut reply);
        }

        // ── VM_UNMAP / VM_MUNMAP (0x201) ──────────────────────────────────
        // Remove a memory mapping.
        // Message layout:
        //   offset 4-7  = address
        //   offset 8-11 = length
        VM_UNMAP | VM_MUNMAP => {
            handle_vm_unmap(msg, &mut reply);
        }

        // ── VM_MPROTECT (0x202) ──────────────────────────────────────────
        // Change protection of a memory region.
        // Message layout:
        //   offset 4-7  = address
        //   offset 8-11 = length
        //   offset 12-15 = new protection bits
        VM_MPROTECT => {
            handle_vm_mprotect(msg, &mut reply);
        }

        // ── VM_BRK (0x203) ───────────────────────────────────────────────
        // Set the program break (heap end).
        // Message layout:
        //   offset 4-7  = new break value
        // Reply: offset 4-7 = actual break value (may differ from requested)
        VM_BRK => {
            handle_vm_brk(msg, &mut reply);
        }

        // ── VM_REMAP (0x204) ──────────────────────────────────────────────
        // Remap a region (used for stack expansion).
        // Message layout:
        //   offset 4-7  = address
        //   offset 8-11 = old_length
        //   offset 12-15 = new_length
        //   offset 16-19 = flags
        VM_REMAP => {
            handle_vm_remap(msg, &mut reply);
        }

        // ── VM_SHM_ALLOCATE (0x205) ───────────────────────────────────────
        // Allocate shared memory.
        // Message layout:
        //   offset 4-7  = length
        //   offset 8-11 = flags
        // Reply: offset 4-7 = address
        VM_SHM_ALLOCATE => {
            handle_vm_shm_allocate(msg, &mut reply);
        }

        // ── VM_SHM_UNMAP (0x206) ───────────────────────────────────────────
        // Free shared memory.
        // Message layout:
        //   offset 4-7  = address
        //   offset 8-11 = length
        VM_SHM_UNMAP => {
            handle_vm_shm_unmap(msg, &mut reply);
        }

        // ── VM_GETPHYS (0x207) ────────────────────────────────────────────
        // Query the physical address for a virtual address.
        // Message layout:
        //   offset 4-7  = virtual address
        // Reply: offset 4-7 = physical address
        //        offset 8-11 = flags / length
        VM_GETPHYS => {
            handle_vm_getphys(msg, &mut reply);
        }

        // ── VM_GETREF (0x208) ──────────────────────────────────────────────
        // Get reference count on a mapped region.
        // Message layout:
        //   offset 4-7  = virtual address
        // Reply: offset 4-7 = reference count
        VM_GETREF => {
            handle_vm_getref(msg, &mut reply);
        }

        // ── VM_SET_REFCOUNT (0x209) ───────────────────────────────────────
        // Set reference count on a mapped region.
        // Message layout:
        //   offset 4-7  = virtual address
        //   offset 8-11 = refcount delta (or absolute)
        VM_SET_REFCOUNT => {
            handle_vm_set_refcount(msg, &mut reply);
        }

        // ── VM_WILLEXIT (0x20A) ───────────────────────────────────────────
        // Called just before a process exits – clean up its regions.
        // Message layout:
        //   offset 4-7  = process endpoint
        VM_WILLEXIT => {
            handle_vm_willexit(msg, &mut reply);
        }

        // ── VM_EXIT (0x20B) ───────────────────────────────────────────────
        // Acknowledge process exit – no-op in the scaffold (VM_WILLEXIT does cleanup).
        VM_EXIT => {
            handle_vm_exit(msg, &mut reply);
        }

        // ── VM_FORK (0x20C) ───────────────────────────────────────────────
        // Set up VM for a newly forked child process.
        // Message layout:
        //   offset 4-7  = child endpoint
        //   offset 8-11 = parent endpoint
        // Reply: offset 4-7 = 0 on success, negative errno otherwise
        VM_FORK => {
            handle_vm_fork(msg, &mut reply);
        }

        // ── VM_EXEC_NEWMEM (0x20D) ───────────────────────────────────────
        // New exec: clear old regions and install new ones from ELF layout.
        // Message layout:
        //   offset 4-7  = process endpoint
        //   offset 8-11 = text start
        //   offset 12-15 = text size
        //   offset 16-19 = data start
        //   offset 20-23 = data size
        //   offset 24-27 = bss start
        //   offset 28-31 = bss size
        //   offset 32-35 = entry point
        VM_EXEC_NEWMEM => {
            handle_vm_exec_newmem(msg, &mut reply);
        }

        // ── VM_EXEC_UPDATE (0x20E) ─────────────────────────────────────────
        // After exec: update text region permissions (make text RO).
        // Message layout:
        //   offset 4-7  = text start
        //   offset 8-11 = text end
        VM_EXEC_UPDATE => {
            handle_vm_exec_update(msg, &mut reply);
        }

        // ── VM_INFO (0x20F) ───────────────────────────────────────────────
        // Return VM server info (region table snapshot, etc.).
        // Message layout:
        //   offset 4-7  = output buffer address
        //   offset 8-11 = output buffer size
        // Reply: offset 4-7 = number of bytes written
        VM_INFO => {
            handle_vm_info(msg, &mut reply);
        }

        // ── VM_QUERY (0x210) ──────────────────────────────────────────────
        // Query region info for a given address.
        // Message layout:
        //   offset 4-7  = virtual address
        // Reply: offset 4-7 = region start
        //        offset 8-11 = region end
        //        offset 12-15 = region flags
        VM_QUERY => {
            handle_vm_query(msg, &mut reply);
        }

        // ── VM_CLEAR (0x211) ──────────────────────────────────────────────
        // Clear all regions for a process (called after exec).
        // Message layout:
        //   offset 4-7  = process endpoint
        VM_CLEAR => {
            handle_vm_clear(msg, &mut reply);
        }

        // ── VM_MADVISE (0x212) ─────────────────────────────────────────────
        // Advise kernel about usage pattern (MADV_* constants).
        // Message layout:
        //   offset 4-7  = address
        //   offset 8-11 = length
        //   offset 12-15 = advice (MADV_DONTNEED, MADV_WILLNEED, etc.)
        VM_MADVISE => {
            handle_vm_madvise(msg, &mut reply);
        }

        // ── Unknown ───────────────────────────────────────────────────────
        _ => {
            warn!("vm: unhandled call 0x{:08x}", call);
            reply.set_m_type(Error::NoSys as u32);
        }
    }

    Some(reply)
}

// ─── Individual call handlers ────────────────────────────────────────────────

fn handle_vm_map(msg: &RawMessage, reply: &mut RawMessage) {
    let length = msg.get_u32(4) as usize;
    let _mmap_flags = msg.get_u32(8);
    let vnode_idx = msg.get_u32(12);
    let file_offset = msg.get_u64(16);
    let prot = msg.get_u32(20);

    // Reconstruct hint address from two u32 fields (handles 32-bit callers
    // on 64-bit systems and 64-bit callers uniformly).
    let hint_hi = msg.get_u32(24) as usize;
    let hint_lo = msg.get_u32(28) as usize;
    #[cfg(target_pointer_width = "64")]
    let hint = ((hint_hi as usize) << 32) | hint_lo;
    #[cfg(target_pointer_width = "32")]
    let hint = hint_lo;

    let actual_len = if length == 0 {
        DEFAULT_REGION_SIZE
    } else {
        page_align(length)
    };

    let flags = RegionFlags::from_mmap_prot(prot);
    let is_fixed = (prot & 0x10) != 0; // MAP_FIXED

    let addr = if is_fixed && hint != 0 {
        page_align(hint)
    } else {
        match find_free_addr(hint, actual_len) {
            Some(a) => a,
            None => {
                warn!("vm: VM_MAP no free address for size={:#x}", actual_len);
                reply.set_m_type(VM_MAP);
                reply.set_u32(4, Error::NoMem.errno() as u32);
                reply.set_u64(8, 0);
                return;
            }
        }
    };

    // Allocate a region slot
    let r = match alloc_region() {
        Some(r) => r,
        None => {
            warn!("vm: VM_MAP no free region slots");
            reply.set_m_type(VM_MAP);
            reply.set_u32(4, Error::NoMem.errno() as u32);
            reply.set_u64(8, 0);
            return;
        }
    };

    r.start = addr;
    r.end = addr + actual_len;
    r.flags = flags;
    r.offset = file_offset;
    r.vnode_idx = vnode_idx;

    // Notify the kernel so it can update page tables
    let _ = kernel_map(addr, actual_len, flags);

    info!(
        "vm: VM_MAP addr={:#010x} len={:#x} prot={:#x} flags={:?}",
        addr, actual_len, prot, flags
    );

    reply.set_m_type(VM_MAP);
    reply.set_u32(4, 0);
    reply.set_u64(8, addr as u64);
}

fn handle_vm_unmap(msg: &RawMessage, reply: &mut RawMessage) {
    let addr = msg.get_u32(4) as usize;
    let _len = msg.get_u32(8) as usize;

    let r = match find_region_at(addr) {
        Some(r) => r,
        None => {
            reply.set_m_type(VM_UNMAP);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return;
        }
    };

    let len = r.len();
    drop_region(r);

    info!("vm: VM_UNMAP addr={:#010x} len={:#x}", addr, len);

    reply.set_m_type(VM_UNMAP);
    reply.set_u32(4, 0);
}

fn handle_vm_mprotect(msg: &RawMessage, reply: &mut RawMessage) {
    let addr = msg.get_u32(4) as usize;
    let len = msg.get_u32(8) as usize;
    let prot = msg.get_u32(12);

    let r = match find_region_at(addr) {
        Some(r) => r,
        None => {
            reply.set_m_type(VM_MPROTECT);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return;
        }
    };

    r.flags = RegionFlags::from_mprotect_prot(prot);

    let _ = kernel_protect(addr, page_align(len), r.flags);

    info!(
        "vm: VM_MPROTECT addr={:#010x} len={:#x} prot={:#x}",
        addr, len, prot
    );

    reply.set_m_type(VM_MPROTECT);
    reply.set_u32(4, 0);
}

fn handle_vm_brk(msg: &RawMessage, reply: &mut RawMessage) {
    let new_brk = msg.get_u32(4) as usize;

    // In the scaffold we simply acknowledge the brk request.
    // A real implementation would verify the range is valid and not
    // overlapping existing regions.
    unsafe {
        if PROCESSES[0].brk == 0 {
            PROCESSES[0].brk = USER_BASE + 0x1000;
        }
        let current = PROCESSES[0].brk;

        // Grow or shrink the heap region
        if new_brk > current {
            // Extend: find or create a HEAP region
            if let Some(r) = find_region_at(current) {
                r.end = new_brk;
            } else if let Some(r) = alloc_region() {
                *r = Region {
                    start: current,
                    end: new_brk,
                    flags: RegionFlags::HEAP | RegionFlags::READ | RegionFlags::WRITE,
                    offset: 0,
                    vnode_idx: 0,
                    ref_count: 1,
                };
                let _ = kernel_map(current, new_brk - current, RegionFlags::READ | RegionFlags::WRITE);
            }
        } else if new_brk < current && new_brk >= USER_BASE {
            // Shrink: truncate the last heap region
            if let Some(r) = find_region_at(new_brk) {
                let old_len = r.len();
                r.end = new_brk;
                let _ = kernel_unmap(new_brk, old_len);
            }
        }

        PROCESSES[0].brk = if new_brk > current { new_brk } else { current };
    }

    info!("vm: VM_BRK new_brk={:#010x}", new_brk);

    reply.set_m_type(VM_BRK);
    reply.set_u32(4, 0);
    reply.set_u64(8, unsafe { PROCESSES[0].brk as u64 });
}

fn handle_vm_remap(msg: &RawMessage, reply: &mut RawMessage) {
    let _addr = msg.get_u32(4) as usize;
    let _old_len = msg.get_u32(8) as usize;
    let _new_len = msg.get_u32(12) as usize;
    let _flags = msg.get_u32(16);

    // In the scaffold, remap is a no-op that returns the original address.
    // Real Minix can move mappings to a new address.
    info!("vm: VM_REMAP addr={:#010x}", _addr);

    reply.set_m_type(VM_REMAP);
    reply.set_u32(4, 0);
    reply.set_u64(8, _addr as u64);
}

fn handle_vm_shm_allocate(msg: &RawMessage, reply: &mut RawMessage) {
    let length = msg.get_u32(4) as usize;
    let _flags = msg.get_u32(8);

    let actual_len = if length == 0 { DEFAULT_REGION_SIZE } else { page_align(length) };

    let addr = match find_free_addr(0, actual_len) {
        Some(a) => a,
        None => {
            reply.set_m_type(VM_SHM_ALLOCATE);
            reply.set_u32(4, Error::NoMem.errno() as u32);
            reply.set_u64(8, 0);
            return;
        }
    };

    let r = match alloc_region() {
        Some(r) => r,
        None => {
            reply.set_m_type(VM_SHM_ALLOCATE);
            reply.set_u32(4, Error::NoMem.errno() as u32);
            reply.set_u64(8, 0);
            return;
        }
    };

    *r = Region {
        start: addr,
        end: addr + actual_len,
        flags: RegionFlags::SHARED | RegionFlags::READ | RegionFlags::WRITE,
        offset: 0,
        vnode_idx: 0,
        ref_count: 1,
    };

    let _ = kernel_map(addr, actual_len, r.flags);

    info!(
        "vm: VM_SHM_ALLOCATE addr={:#010x} len={:#x}",
        addr, actual_len
    );

    reply.set_m_type(VM_SHM_ALLOCATE);
    reply.set_u32(4, 0);
    reply.set_u64(8, addr as u64);
}

fn handle_vm_shm_unmap(msg: &RawMessage, reply: &mut RawMessage) {
    let addr = msg.get_u32(4) as usize;
    let _len = msg.get_u32(8) as usize;

    let r = match find_region_at(addr) {
        Some(r) => r,
        None => {
            reply.set_m_type(VM_SHM_UNMAP);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return;
        }
    };

    let len = r.len();
    drop_region(r);

    info!("vm: VM_SHM_UNMAP addr={:#010x} len={:#x}", addr, len);

    reply.set_m_type(VM_SHM_UNMAP);
    reply.set_u32(4, 0);
}

fn handle_vm_getphys(msg: &RawMessage, reply: &mut RawMessage) {
    let vaddr = msg.get_u32(4) as usize;

    // In the single-address-space scaffold, identity mapping applies.
    // A real implementation would walk the page tables.
    let paddr = vaddr;

    info!("vm: VM_GETPHYS vaddr={:#010x} -> paddr={:#010x}", vaddr, paddr);

    reply.set_m_type(VM_GETPHYS);
    reply.set_u32(4, 0);
    reply.set_u64(8, paddr as u64);
    reply.set_u64(16, PAGE_SIZE as u64);
}

fn handle_vm_getref(msg: &RawMessage, reply: &mut RawMessage) {
    let addr = msg.get_u32(4) as usize;

    // Get reference count on a mapped region.
    let r = match find_region_at(addr) {
        Some(r) => r,
        None => {
            reply.set_m_type(VM_GETREF);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            reply.set_u64(8, 0);
            return;
        }
    };

    reply.set_m_type(VM_GETREF);
    reply.set_u32(4, 0);
    reply.set_u64(8, r.ref_count as u64);
}

fn handle_vm_set_refcount(msg: &RawMessage, reply: &mut RawMessage) {
    let addr = msg.get_u32(4) as usize;
    let delta = msg.get_u32(8) as i32;

    // Set (adjust) reference count on a mapped region. A positive delta adds
    // references (e.g. fork), a negative delta removes them (e.g. exit or
    // unmap). When the count reaches zero the region is released.
    let r = match find_region_at(addr) {
        Some(r) => r,
        None => {
            reply.set_m_type(VM_SET_REFCOUNT);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
            return;
        }
    };

    let new_count = if delta >= 0 {
        r.ref_count.saturating_add(delta as u32)
    } else {
        r.ref_count.saturating_sub((-delta) as u32)
    };
    r.ref_count = new_count;

    if new_count == 0 {
        let len = r.len();
        let _ = vmctl_call(/* VMCTL_UNMAP = */ 2, r.start, len);
        *r = Region::empty();
    }

    reply.set_m_type(VM_SET_REFCOUNT);
    reply.set_u32(4, 0);
    reply.set_u64(8, new_count as u64);
}

fn handle_vm_willexit(msg: &RawMessage, reply: &mut RawMessage) {
    let _ep = msg.get_u32(4);

    // Clean up all regions belonging to the exiting process.
    // In the scaffold, all processes share the same region table.
    clear_all_regions();

    info!("vm: VM_WILLEXIT ep={}", _ep);

    reply.set_m_type(VM_WILLEXIT);
    reply.set_u32(4, 0);
}

fn handle_vm_exit(msg: &RawMessage, reply: &mut RawMessage) {
    let _ep = msg.get_u32(4);

    info!("vm: VM_EXIT ep={}", _ep);

    reply.set_m_type(VM_EXIT);
    reply.set_u32(4, 0);
}

fn handle_vm_fork(msg: &RawMessage, reply: &mut RawMessage) {
    let child_ep = Endpoint::new(msg.get_u32(4));
    let _parent_ep = Endpoint::new(msg.get_u32(8));

    // Inherit parent's regions into the child.
    // The kernel has already copied the parent's page tables.
    // VM just needs to register the child's process slot.
    let slot = (child_ep.0 as usize) % MAX_PROCESSES;
    unsafe {
        PROCESSES[slot] = ProcessVm {
            brk: PROCESSES[0].brk,
            endpoint: child_ep,
        };
    }

    // Copy regions to child
    let count = copy_regions_to_child();

    info!(
        "vm: VM_FORK child={:?} regions_copied={}",
        child_ep, count
    );

    reply.set_m_type(VM_FORK);
    reply.set_u32(4, if count >= 0 { 0 } else { count as u32 });
}

fn handle_vm_exec_newmem(msg: &RawMessage, reply: &mut RawMessage) {
    let _ep = msg.get_u32(4);
    let text_start = msg.get_u32(8) as usize;
    let text_size = msg.get_u32(12) as usize;
    let data_start = msg.get_u32(16) as usize;
    let data_size = msg.get_u32(20) as usize;
    let bss_start = msg.get_u32(24) as usize;
    let bss_size = msg.get_u32(28) as usize;
    let _entry = msg.get_u32(32) as usize;

    // Clear all existing regions first
    clear_all_regions();

    // Install text segment (RX)
    if text_size > 0 {
        if let Some(r) = alloc_region() {
            *r = Region {
                start: page_align(text_start),
                end: page_align(text_start + text_size),
                flags: RegionFlags::TEXT | RegionFlags::READ | RegionFlags::EXEC,
                offset: 0,
                vnode_idx: 0,
                ref_count: 1,
            };
            let _ = kernel_map(r.start, r.len(), r.flags);
        }
    }

    // Install data segment (RW)
    if data_size > 0 {
        if let Some(r) = alloc_region() {
            *r = Region {
                start: page_align(data_start),
                end: page_align(data_start + data_size),
                flags: RegionFlags::DATA | RegionFlags::READ | RegionFlags::WRITE,
                offset: 0,
                vnode_idx: 0,
                ref_count: 1,
            };
            let _ = kernel_map(r.start, r.len(), r.flags);
        }
    }

    // Install BSS (anonymous, RW)
    if bss_size > 0 {
        if let Some(r) = alloc_region() {
            *r = Region {
                start: page_align(bss_start),
                end: page_align(bss_start + bss_size),
                flags: RegionFlags::DATA | RegionFlags::READ | RegionFlags::WRITE | RegionFlags::ANONYMOUS,
                offset: 0,
                vnode_idx: 0,
                ref_count: 1,
            };
            let _ = kernel_map(r.start, r.len(), r.flags);
        }
    }

    // Reset brk to just after BSS
    let new_brk = bss_start.saturating_add(bss_size);
    unsafe {
        PROCESSES[0].brk = page_align(new_brk);
    }

    info!(
        "vm: VM_EXEC_NEWMEM text={:#010x}+{:#x} data={:#010x}+{:#x} bss={:#010x}+{:#x}",
        text_start, text_size, data_start, data_size, bss_start, bss_size
    );

    reply.set_m_type(VM_EXEC_NEWMEM);
    reply.set_u32(4, 0);
}

fn handle_vm_exec_update(msg: &RawMessage, reply: &mut RawMessage) {
    let text_start = msg.get_u32(4) as usize;
    let text_end = msg.get_u32(8) as usize;

    // Make the text segment read-only (remove WRITE and EXEC flags).
    // After exec, the text should be RX (read + execute, no write).
    if let Some(r) = find_region_at(text_start) {
        if r.start == text_start && r.end <= text_end {
            r.flags.remove(RegionFlags::WRITE);
            r.flags.remove(RegionFlags::EXEC);
            r.flags |= RegionFlags::READ;
            let _ = kernel_protect(r.start, r.len(), r.flags);
        }
    }

    info!(
        "vm: VM_EXEC_UPDATE text={:#010x}-{:#010x}",
        text_start, text_end
    );

    reply.set_m_type(VM_EXEC_UPDATE);
    reply.set_u32(4, 0);
}

fn handle_vm_info(msg: &RawMessage, reply: &mut RawMessage) {
    let _buf_addr = msg.get_u32(4) as usize;
    let _buf_size = msg.get_u32(8) as usize;

    // In the scaffold, VM_INFO returns basic statistics.
    // A real implementation would copy region info into the user's buffer.
    let active_regions = unsafe { REGIONS.iter().filter(|r| r.is_active()).count() };

    info!(
        "vm: VM_INFO active_regions={} USER_BASE={:#010x}",
        active_regions, USER_BASE
    );

    reply.set_m_type(VM_INFO);
    reply.set_u32(4, 0);
    reply.set_u32(8, active_regions as u32);
}

fn handle_vm_query(msg: &RawMessage, reply: &mut RawMessage) {
    let vaddr = msg.get_u32(4) as usize;

    match find_region(vaddr) {
        Some(r) => {
            reply.set_m_type(VM_QUERY);
            reply.set_u32(4, 0);
            reply.set_u64(8, r.start as u64);
            reply.set_u64(16, r.end as u64);
            reply.set_u32(24, r.flags.bits());
        }
        None => {
            reply.set_m_type(VM_QUERY);
            reply.set_u32(4, Error::NoEnt.errno() as u32);
        }
    }
}

fn handle_vm_clear(msg: &RawMessage, reply: &mut RawMessage) {
    let _ep = msg.get_u32(4);

    // Clear all regions (used after exec to reset the address space).
    clear_all_regions();

    // Reset brk
    unsafe {
        PROCESSES[0].brk = 0;
    }

    info!("vm: VM_CLEAR ep={}", _ep);

    reply.set_m_type(VM_CLEAR);
    reply.set_u32(4, 0);
}

fn handle_vm_madvise(msg: &RawMessage, reply: &mut RawMessage) {
    let _addr = msg.get_u32(4) as usize;
    let _len = msg.get_u32(8) as usize;
    let advice = msg.get_u32(12);

    // MADV_* advice is noted but has no effect in the scaffold.
    // Real implementations would hint to the kernel about
    // readahead, write-behind, etc.
    info!("vm: VM_MADVISE addr={:#010x} len={:#x} advice={:#x}", _addr, _len, advice);

    reply.set_m_type(VM_MADVISE);
    reply.set_u32(4, 0);
}

// New modules for VM phase 1
mod region;
mod process;
mod pagefault;
mod forkexit;
mod shared;
mod filemap;
