//! VM Process state module.
//!
//! This module tracks per-process VM state.

use common::Endpoint;

/// Maximum processes
pub const MAX_VMPROC: usize = 256;

/// VM process flags
pub const VMF_INUSE: u32 = 0x01;
pub const VMF_BRK_SET: u32 = 0x02;
pub const VMFEXEC: u32 = 0x04;

/// VM process structure
#[derive(Debug, Clone, Copy)]
pub struct VmProc {
    pub endpoint: Endpoint,
    pub flags: u32,
    pub brk: usize,
    pub start: usize,
    pub total_memory: usize,
    pub minor_faults: u32,
    pub major_faults: u32,
}

impl VmProc {
    pub const fn empty() -> Self {
        Self {
            endpoint: Endpoint::new(0),
            flags: 0,
            brk: 0,
            start: 0,
            total_memory: 0,
            minor_faults: 0,
            major_faults: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.endpoint.raw() != 0 && (self.flags & VMF_INUSE) != 0
    }

    pub fn inc_minor_faults(&mut self) {
        self.minor_faults += 1;
    }

    pub fn inc_major_faults(&mut self) {
        self.major_faults += 1;
    }
}

/// Process table
static mut VMPROCS: [VmProc; MAX_VMPROC] = [VmProc::empty(); MAX_VMPROC];

/// Global memory statistics
static mut VM_TOTAL: usize = 0;
static mut VM_TOTAL_MAX: usize = 0;

/// Get process by endpoint.
pub fn get_vmproc(ep: Endpoint) -> Option<&'static VmProc> {
    let idx = (ep.raw() as usize) % MAX_VMPROC;
    unsafe {
        if VMPROCS[idx].endpoint == ep && VMPROCS[idx].is_active() {
            Some(&VMPROCS[idx])
        } else {
            None
        }
    }
}

/// Get mutable process by endpoint.
pub fn get_vmproc_mut(ep: Endpoint) -> Option<&'static mut VmProc> {
    let idx = (ep.raw() as usize) % MAX_VMPROC;
    unsafe {
        if VMPROCS[idx].endpoint == ep && VMPROCS[idx].is_active() {
            Some(&mut VMPROCS[idx])
        } else {
            None
        }
    }
}

/// Allocate VM process slot.
pub fn alloc_vmproc(ep: Endpoint) -> Option<&'static mut VmProc> {
    let idx = (ep.raw() as usize) % MAX_VMPROC;
    unsafe {
        let proc = &mut VMPROCS[idx];
        if proc.endpoint.raw() == 0 || (proc.flags & VMF_INUSE) == 0 {
            *proc = VmProc::empty();
            proc.endpoint = ep;
            proc.flags = VMF_INUSE;
            Some(proc)
        } else {
            None
        }
    }
}

/// Free VM process slot.
pub fn free_vmproc(ep: Endpoint) {
    let idx = (ep.raw() as usize) % MAX_VMPROC;
    unsafe {
        if VMPROCS[idx].endpoint == ep {
            VM_TOTAL = VM_TOTAL.saturating_sub(VMPROCS[idx].total_memory);
            VMPROCS[idx] = VmProc::empty();
        }
    }
}

/// Add memory to process total.
pub fn add_memory(ep: Endpoint, size: usize) {
    if let Some(proc) = get_vmproc_mut(ep) {
        proc.total_memory += size;
        unsafe {
            VM_TOTAL += size;
            if VM_TOTAL > VM_TOTAL_MAX {
                VM_TOTAL_MAX = VM_TOTAL;
            }
        }
    }
}

/// Remove memory from process total.
pub fn remove_memory(ep: Endpoint, size: usize) {
    if let Some(proc) = get_vmproc_mut(ep) {
        proc.total_memory = proc.total_memory.saturating_sub(size);
        unsafe {
            VM_TOTAL = VM_TOTAL.saturating_sub(size);
        }
    }
}

/// Get total memory usage.
pub fn get_total_memory() -> usize {
    unsafe { VM_TOTAL }
}

/// Get max memory usage.
pub fn get_max_memory() -> usize {
    unsafe { VM_TOTAL_MAX }
}
