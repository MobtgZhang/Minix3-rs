//! Kernel Security Features
//!
//! This module provides security features for the kernel,
//! including:
//! - seccomp (system call filtering)
//! - Linux capabilities
//! - Address Space Layout Randomization (ASLR)
//! - Supervisor Mode Access Prevention (SMAP)
//! - Supervisor Mode Execution Prevention (SMEP)
//! - Kernel Page Table Isolation (KPTI)
//!
//! ## Integration
//!
//! This module integrates with:
//! - `priv_`: Privilege structure for IPC and kernel call permissions
//! - `ipc_filter`: IPC filtering for message-based access control



// ============================================================================
// Re-exports from submodules
// ============================================================================

// Privilege system
pub use crate::priv_::{
    Privilege, PrivilegeTable,
    PRIV_ID_NONE, PRIV_ID_KERNEL, PRIV_ID_VM, PRIV_ID_PM,
    PRIV_ID_VFS, PRIV_ID_RS, PRIV_ID_DEVMAN, PRIV_ID_INPUT,
    PRIV_ID_IPC, PRIV_ID_DS, PRIV_ID_NET, PRIV_ID_UPDATE,
    PRIV_ID_USER,
    NR_SYS_PROCS, NR_STATIC_PRIV_IDS, NR_IO_RANGE,
    NR_MEM_RANGE, NR_IRQ, NR_GRANT_ENTRIES, SYS_CALL_MASK_SIZE,
    PREEMPTIBLE, BILLABLE, DYN_PRIV_ID, SYS_PROC,
    CHECK_IO_PORT, CHECK_IRQ, CHECK_MEM,
    may_send_to, may_kcall, get_priv, get_priv_mut,
};

// IPC filtering
pub use crate::ipc_filter::{
    IpcFilter, IpcFilterElement,
    IPCF_NONE, IPCF_BLACKLIST, IPCF_WHITELIST,
    IPCF_MAX_ELEMENTS, IPCF_ANY,
    IPCF_TYPE_UNCOND, IPCF_TYPE_SOURCE, IPCF_TYPE_TYPE,
};

// Seccomp submodules
pub mod seccomp {
    pub use super::seccomp_mod::*;
    pub use super::seccomp_mod::{SeccompMode, SeccompAction, SeccompRule, SeccompArgConstraint};
}

// Capabilities submodules
pub mod cap {
    pub use super::cap_mod::*;
    pub use super::cap_mod::{Capability, CapabilitySet};
}

// ============================================================================
// Submodules
// ============================================================================

mod seccomp_mod;
mod cap_mod;

// ============================================================================
// Address Space Layout Randomization (ASLR)
// ============================================================================

/// ASLR configuration
#[derive(Debug, Clone)]
pub struct AslrConfig {
    pub enabled: bool,
    pub randomize_va_space: bool,
    pub stack_base_shift: u64,
    pub heap_base_shift: u64,
    pub mmap_base_shift: u64,
    pub vvar_base_shift: u64,
    pub vdso_base_shift: u64,
}

impl AslrConfig {
    pub fn new() -> Self {
        Self {
            enabled: true,
            randomize_va_space: true,
            stack_base_shift: 16,
            heap_base_shift: 16,
            mmap_base_shift: 16,
            vvar_base_shift: 8,
            vdso_base_shift: 8,
        }
    }

    /// Generate random shift value
    pub fn random_shift(&self, bits: u8) -> u64 {
        let rand = get_random_u64();
        rand & ((1 << bits) - 1)
    }

    /// Calculate randomized address
    pub fn randomize_addr(&self, base: u64, shift: u8) -> u64 {
        if !self.enabled {
            return base;
        }
        base.wrapping_add(self.random_shift(shift) << 12)
    }
}

/// Get random value from hardware RNG
fn get_random_u64() -> u64 {
    let val: u64;
    unsafe {
        core::arch::asm!(
            "rdrand %rax",
            out("rax") val,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
    val
}

// ============================================================================
// SMAP (Supervisor Mode Access Prevention)
// ============================================================================

pub mod smap {
    /// Check if SMAP is available
    pub fn available() -> bool {
        let cr4: u64;
        unsafe {
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
        }
        (cr4 >> 20) & 1 != 0
    }

    /// Enable SMAP
    pub fn enable() {
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 |= 1 << 20;
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
    }

    /// Disable SMAP
    pub fn disable() {
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 &= !(1 << 20);
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
    }

    /// Temporarily disable SMAP (for kernel access to user pages)
    pub fn disable_temporarily<R, F: FnOnce() -> R>(f: F) -> R {
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 &= !(1 << 20);
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
        
        let result = f();
        
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 |= 1 << 20;
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
        
        result
    }
}

// ============================================================================
// SMEP (Supervisor Mode Execution Prevention)
// ============================================================================

pub mod smep {
    /// Check if SMEP is available
    pub fn available() -> bool {
        let cr4: u64;
        unsafe {
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
        }
        (cr4 >> 20) & 1 != 0
    }

    /// Enable SMEP
    pub fn enable() {
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 |= 1 << 20;
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
    }

    /// Disable SMEP
    pub fn disable() {
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 &= !(1 << 20);
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
    }
}

// ============================================================================
// KPTI (Kernel Page Table Isolation)
// ============================================================================

/// KPTI state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KptiState {
    Disabled,
    Enabled,
    ForceEnabled,
}

pub mod kpti {
    use super::KptiState;

    /// Check if PCID is available (required for KPTI)
    pub fn available() -> bool {
        let cr4: u64;
        unsafe {
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
        }
        (cr4 >> 17) & 1 != 0
    }

    /// Enable KPTI
    pub fn enable() {
        unsafe {
            let mut cr4: u64;
            core::arch::asm!("mov %cr4, %rax", out("rax") cr4, options(att_syntax, nostack));
            cr4 |= 1 << 17;
            core::arch::asm!("mov %rax, %cr4", in("rax") cr4, options(att_syntax, nostack));
        }
    }

    /// Get current KPTI state
    pub fn state() -> KptiState {
        KptiState::Disabled
    }
}

// ============================================================================
// NX Bit (No-Execute Bit)
// ============================================================================

/// Check if NX bit is available
pub fn has_nx() -> bool {
    let edx_out: u32;
    unsafe {
        // ebx is reserved by LLVM, so it cannot be an asm operand: save it in
        // r8d around CPUID and restore it. Only the EDX output (NX bit 20)
        // is needed.
        core::arch::asm!(
            "mov r8d, ebx",
            "cpuid",
            "mov ebx, r8d",
            inout("eax") 1u32 => _,
            lateout("edx") edx_out,
            lateout("r8d") _, // mark r8d as clobbered scratch
            out("ecx") _,
            options(nostack)
        );
    }
    (edx_out >> 20) & 1 != 0
}

// ============================================================================
// User/Kernel Boundary Enforcement
// ============================================================================

/// User pointer validation
pub fn validate_user_ptr(ptr: u64, len: usize) -> bool {
    const TASK_SIZE: u64 = 0x00007FFFFFFFF000;
    
    if ptr >= TASK_SIZE {
        return false;
    }
    
    if ptr.checked_add(len as u64).is_none() {
        return false;
    }
    
    let end = ptr + len as u64;
    if end >= TASK_SIZE {
        return false;
    }
    
    true
}

/// Safe copy from user space
pub unsafe fn copy_from_user(dst: &mut [u8], src: u64) -> bool {
    if !validate_user_ptr(src, dst.len()) {
        return false;
    }
    
    let src_ptr = src as *const u8;
    for (i, byte) in dst.iter_mut().enumerate() {
        *byte = unsafe { core::ptr::read_volatile(src_ptr.add(i)) };
    }
    true
}

/// Safe copy to user space
pub unsafe fn copy_to_user(dst: u64, src: &[u8]) -> bool {
    if !validate_user_ptr(dst, src.len()) {
        return false;
    }
    
    let dst_ptr = dst as *mut u8;
    for (i, &byte) in src.iter().enumerate() {
        unsafe { core::ptr::write_volatile(dst_ptr.add(i), byte) };
    }
    true
}

// ============================================================================
// Initialization
// ============================================================================

/// Initialize all security features
pub fn init() {
    crate::priv_::init();
    seccomp_mod::init();
    cap_mod::init();
    
    if smap::available() {
        smap::enable();
        common::info!("security: SMAP enabled");
    }
    
    if smep::available() {
        smep::enable();
        common::info!("security: SMEP enabled");
    }
    
    common::info!("security: all security features initialized");
}
