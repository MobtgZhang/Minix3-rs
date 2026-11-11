//! VMREQUEST - Virtual Memory Request handling for kernel operations.
//!
//! This module implements the VMREQUEST mechanism that handles page faults
//! and memory requests during kernel operations. When the kernel attempts
//! to access a process's memory and encounters a page fault, it suspends
//! the operation and sends a request to the VM server.
//!
//! Reference: C Minix kernel/proc.c vm_suspend(), system/do_vmctl.c

use spin::Mutex;
use common::Endpoint;

/// Maximum number of pending VM requests
pub const MAX_VMREQUESTS: usize = 64;

/// VM request types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmRequestType {
    /// No request
    None = 0,
    /// Kernel call suspended (waiting for VM)
    KernelCall = 1,
    /// Message delivery suspended
    DeliverMsg = 2,
    /// Memory mapping request
    Map = 3,
}

/// VM request flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmRequestFlags {
    /// VM request is pending
    pub pending: bool,
    /// VM has been notified
    pub vm_notified: bool,
    /// Request is being restarted
    pub restarting: bool,
}

impl VmRequestFlags {
    /// Create the default (empty) flags, usable in const contexts.
    pub const fn new() -> Self {
        Self {
            pending: false,
            vm_notified: false,
            restarting: false,
        }
    }
}

impl Default for VmRequestFlags {
    fn default() -> Self {
        Self::new()
    }
}

/// A VM request entry
#[derive(Debug, Clone)]
pub struct VmRequestEntry {
    /// Request type
    pub type_: VmRequestType,
    /// Requesting process endpoint
    pub requestor: Endpoint,
    /// Linear address involved
    pub linaddr: usize,
    /// Length of the request
    pub length: usize,
    /// Write flag (true = write, false = read)
    pub write_flag: bool,
    /// Request flags
    pub flags: VmRequestFlags,
}

impl VmRequestEntry {
    pub const fn new() -> Self {
        Self {
            type_: VmRequestType::None,
            requestor: Endpoint::new(0),
            linaddr: 0,
            length: 0,
            write_flag: false,
            flags: VmRequestFlags::new(),
        }
    }

    /// Reset the request entry
    pub fn reset(&mut self) {
        self.type_ = VmRequestType::None;
        self.requestor = Endpoint::new(0);
        self.linaddr = 0;
        self.length = 0;
        self.write_flag = false;
        self.flags = VmRequestFlags::default();
    }

    /// Check if this request is active
    pub fn is_active(&self) -> bool {
        self.type_ != VmRequestType::None
    }
}

impl Default for VmRequestEntry {
    fn default() -> Self {
        Self::new()
    }
}

/// VM request global state
pub struct VmRequestState {
    /// Array of pending VM requests
    requests: Mutex<[VmRequestEntry; MAX_VMREQUESTS]>,
    /// Head of the request list (for processing order)
    head: Mutex<usize>,
    /// Tail of the request list
    tail: Mutex<usize>,
    /// VM inhibition flag
    vm_inhibited: Mutex<bool>,
}

impl VmRequestState {
    pub const fn new() -> Self {
        Self {
            requests: Mutex::new([const { VmRequestEntry::new() }; MAX_VMREQUESTS]),
            head: Mutex::new(0),
            tail: Mutex::new(0),
            vm_inhibited: Mutex::new(false),
        }
    }

    /// Initialize the VM request subsystem
    pub fn init(&self) {
        common::info!(
            "vmrequest: subsystem online (max_requests={})",
            MAX_VMREQUESTS
        );
    }

    /// Add a new VM request
    pub fn add_request(
        &self,
        requestor: Endpoint,
        type_: VmRequestType,
        linaddr: usize,
        length: usize,
        write_flag: bool,
    ) -> Result<(), ()> {
        let mut requests = self.requests.lock();
        let mut tail = self.tail.lock();

        // Find a free slot
        let start = *tail;
        let mut found = false;
        let mut idx = start;

        for _ in 0..MAX_VMREQUESTS {
            if !requests[idx].is_active() {
                requests[idx] = VmRequestEntry {
                    type_,
                    requestor,
                    linaddr,
                    length,
                    write_flag,
                    flags: VmRequestFlags {
                        pending: true,
                        vm_notified: false,
                        restarting: false,
                    },
                };
                found = true;
                break;
            }
            idx = (idx + 1) % MAX_VMREQUESTS;
            if idx == start {
                break;
            }
        }

        if found {
            *tail = (idx + 1) % MAX_VMREQUESTS;
            common::debug!(
                "vmrequest: added request type={:?} for {:?} addr={:#x}",
                type_,
                requestor,
                linaddr
            );
            Ok(())
        } else {
            common::warn!("vmrequest: no free slots for new request");
            Err(())
        }
    }

    /// Mark a process as VMREQUEST suspended
    /// 
    /// This is called when a kernel operation needs to access process memory
    /// that is not currently mapped. The process is suspended until VM
    /// handles the request and responds.
    pub fn suspend_process(
        &self,
        requestor: Endpoint,
        type_: VmRequestType,
        linaddr: usize,
        length: usize,
        write_flag: bool,
    ) -> Result<(), ()> {
        self.add_request(requestor, type_, linaddr, length, write_flag)
    }

    /// Get the next pending VM request (for VM to process)
    pub fn get_next_request(&self) -> Option<(usize, VmRequestEntry)> {
        let requests = self.requests.lock();
        let head = *self.head.lock();

        for i in 0..MAX_VMREQUESTS {
            let idx = (head + i) % MAX_VMREQUESTS;
            if requests[idx].is_active() && requests[idx].flags.pending {
                return Some((idx, requests[idx].clone()));
            }
        }
        None
    }

    /// Clear a VM request by index
    pub fn clear_request(&self, idx: usize) {
        if idx >= MAX_VMREQUESTS {
            return;
        }
        let mut requests = self.requests.lock();
        requests[idx].reset();
        common::debug!("vmrequest: cleared request at index {}", idx);
    }

    /// Clear all VM requests for a process
    pub fn clear_process_requests(&self, endpoint: Endpoint) {
        let mut requests = self.requests.lock();
        for req in requests.iter_mut() {
            if req.requestor == endpoint {
                req.reset();
            }
        }
        common::debug!("vmrequest: cleared all requests for {:?}", endpoint);
    }

    /// Mark request as notified to VM
    pub fn notify_vm(&self, idx: usize) {
        if idx >= MAX_VMREQUESTS {
            return;
        }
        let mut requests = self.requests.lock();
        if requests[idx].is_active() {
            requests[idx].flags.vm_notified = true;
        }
    }

    /// Check if there are pending VM requests
    pub fn has_pending(&self) -> bool {
        let requests = self.requests.lock();
        for req in requests.iter() {
            if req.is_active() && req.flags.pending {
                return true;
            }
        }
        false
    }

    /// Get the number of pending VM requests
    pub fn pending_count(&self) -> usize {
        let requests = self.requests.lock();
        let mut count = 0;
        for req in requests.iter() {
            if req.is_active() && req.flags.pending {
                count += 1;
            }
        }
        count
    }

    /// Set VM inhibition flag
    pub fn set_vm_inhibited(&self, inhibited: bool) {
        *self.vm_inhibited.lock() = inhibited;
        common::info!(
            "vmrequest: VM inhibition {}",
            if inhibited { "set" } else { "cleared" }
        );
    }

    /// Check if VM is inhibited
    pub fn is_vm_inhibited(&self) -> bool {
        *self.vm_inhibited.lock()
    }

    /// Restart a process after VM request is fulfilled
    /// 
    /// This is called when VM has handled the page fault and the
    /// process can continue execution.
    pub fn restart_process(&self, endpoint: Endpoint) -> bool {
        let mut requests = self.requests.lock();
        
        for req in requests.iter_mut() {
            if req.requestor == endpoint && req.flags.pending {
                req.flags.pending = false;
                req.flags.restarting = true;
                common::debug!(
                    "vmrequest: restarting {:?} addr={:#x}",
                    endpoint,
                    req.linaddr
                );
                return true;
            }
        }
        false
    }

    /// Mark restart as complete
    pub fn finish_restart(&self, endpoint: Endpoint) {
        let mut requests = self.requests.lock();
        for req in requests.iter_mut() {
            if req.requestor == endpoint {
                req.reset();
                return;
            }
        }
    }
}

impl Default for VmRequestState {
    fn default() -> Self {
        Self::new()
    }
}

// Global VM request state
static VMREQUEST_STATE: VmRequestState = VmRequestState::new();

/// Initialize the VM request subsystem
pub fn init() {
    VMREQUEST_STATE.init();
}

/// Get the global VM request state
pub fn state() -> &'static VmRequestState {
    &VMREQUEST_STATE
}

/// Suspend the current process due to a VM request
/// 
/// When the kernel needs to access a process's memory that is not
/// currently mapped, this function suspends the process and queues
/// a VM request. The process will be resumed once VM handles the
/// page fault.
/// 
/// # Arguments
/// * `requestor` - The process endpoint requesting memory access
/// * `type_` - Type of VM request
/// * `linaddr` - Linear address that caused the fault
/// * `length` - Length of memory region needed
/// * `write_flag` - Whether this is a write operation
pub fn suspend(
    requestor: Endpoint,
    type_: VmRequestType,
    linaddr: usize,
    length: usize,
    write_flag: bool,
) -> Result<(), ()> {
    VMREQUEST_STATE.suspend_process(requestor, type_, linaddr, length, write_flag)
}

/// Resume a process after VM request completion
/// 
/// Called by the VM server once it has handled the page fault
/// and the memory is now accessible.
pub fn resume(endpoint: Endpoint) -> bool {
    VMREQUEST_STATE.restart_process(endpoint)
}

/// Handle a page fault during kernel operation
/// 
/// This function is called when the kernel encounters a page fault
/// while accessing a process's memory. It creates a VMREQUEST and
/// suspends the process until VM can map the page.
/// 
/// # Arguments
/// * `requestor` - Process whose memory was being accessed
/// * `fault_addr` - Address that caused the fault
/// * `write` - Whether the fault was due to a write access
/// 
/// # Returns
/// * `Ok(())` if the request was queued successfully
/// * `Err(())` if the request queue is full
pub fn handle_kernel_pagefault(
    requestor: Endpoint,
    fault_addr: usize,
    write: bool,
) -> Result<(), ()> {
    if VMREQUEST_STATE.is_vm_inhibited() {
        common::warn!(
            "vmrequest: page fault at {:#x} but VM inhibited",
            fault_addr
        );
        return Err(());
    }

    let length = 4096; // Page size
    suspend(
        requestor,
        VmRequestType::KernelCall,
        fault_addr,
        length,
        write,
    )
}

/// Notify the VM server about pending requests
/// 
/// This function is called when the kernel wants to notify VM about
/// pending requests. It returns the next request that should be processed.
pub fn notify_vm_next() -> Option<(usize, VmRequestEntry)> {
    if let Some((idx, req)) = VMREQUEST_STATE.get_next_request() {
        VMREQUEST_STATE.notify_vm(idx);
        Some((idx, req))
    } else {
        None
    }
}

/// Get current VM inhibition status
pub fn is_inhibited() -> bool {
    VMREQUEST_STATE.is_vm_inhibited()
}

/// Set VM inhibition flag
pub fn set_inhibited(inhibited: bool) {
    VMREQUEST_STATE.set_vm_inhibited(inhibited)
}
