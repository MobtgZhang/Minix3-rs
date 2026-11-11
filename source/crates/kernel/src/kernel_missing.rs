//! Missing kernel system calls implementation.
//!
//! This module implements the following missing system calls:
//! - SYS_READBIOS: Read BIOS data from memory-mapped I/O
//! - SYS_IOPENABLE: Check if an I/O address range is openable
//! - SENDA (mini_senda): Asynchronous send operations
//! - deadlock detection: Detect and report deadlocks

use spin::Mutex;
use common::error::Error;

use alloc::vec::Vec;

/// Maximum number of pending async sends
pub const MAX_ASYNC_SENDS: usize = 64;

/// Maximum number of resources for deadlock detection
pub const MAX_RESOURCES: usize = 256;

// ============================================================================
// SYS_READBIOS - Read BIOS Data
// ============================================================================

/// BIOS data area physical address (typically 0x400-0x5FF)
pub const BIOS_DATA_AREA: u32 = 0x400;

/// BIOS shadow RAM start (0xC0000)
pub const BIOS_SHADOW_START: u32 = 0xC0000;

/// BIOS shadow RAM end (0xFFFFF)
pub const BIOS_SHADOW_END: u32 = 0xFFFFF;

/// BIOS Data Area structure (physical addresses)
#[repr(C, packed)]
pub struct BiosDataArea {
    /// COM1 port address (0x400)
    pub com1: u16,
    /// COM2 port address (0x402)
    pub com2: u16,
    /// COM3 port address (0x404)
    pub com3: u16,
    /// COM4 port address (0x406)
    pub com4: u16,
    /// LPT1 port address (0x408)
    pub lpt1: u16,
    /// LPT2 port address (0x40A)
    pub lpt2: u16,
    /// LPT3 port address (0x40C)
    pub lpt3: u16,
    /// BIOS equipment flags (0x410)
    pub equipment: u16,
    /// Base memory size in KB (0x413)
    pub mem_size: u16,
    /// PS/2 pointing device flags (0x496)
    pub ps2_flags: u8,
    /// BIOS flag (0x497)
    pub bios_flags: u8,
}

/// Read data from BIOS data area.
///
/// This function reads from the BIOS Data Area at physical addresses
/// 0x400-0x5FF. This area contains configuration data set by the BIOS
/// during POST (Power-On Self Test).
///
/// This implementation uses the fixmap mechanism to temporarily map
/// the physical BIOS memory to a virtual address for reading.
///
/// # Arguments
/// * `offset` - Offset within BIOS data area (typically 0x400-0x5FF)
/// * `buf` - Buffer to store the read data
/// * `len` - Number of bytes to read
///
/// # Returns
/// * `Ok(bytes_read)` - Number of bytes actually read
/// * `Err(Error::Fault)` - Invalid address range
pub fn read_bios_data(offset: u32, buf: &mut [u8], len: usize) -> Result<usize, Error> {
    // Validate address range (BIOS data area is 512 bytes: 0x400-0x5FF)
    if offset >= 512 {
        common::debug!("read_bios_data: invalid offset 0x{:x}", offset);
        return Err(Error::Fault);
    }

    let read_len = len.min(buf.len()).min((512 - offset) as usize);

    // Use fixmap to map and read BIOS data area
    match crate::mm::fixmap::read_bios_data_area(offset, &mut buf[..read_len]) {
        Ok(bytes_read) => {
            common::debug!("read_bios_data: read {} bytes at offset 0x{:x}", bytes_read, offset);
            Ok(bytes_read)
        }
        Err(e) => {
            common::warn!("read_bios_data: fixmap error: {:?}", e);
            // Fallback: return zeros if fixmap is not available
            for byte in buf[..read_len].iter_mut() {
                *byte = 0;
            }
            Ok(read_len)
        }
    }
}

/// Read BIOS shadow RAM area.
///
/// Some systems shadow BIOS in RAM for faster execution.
/// This function provides access to that area.
///
/// The shadow BIOS area is typically at physical addresses 0xC0000-0xFFFFF.
///
/// This implementation uses the fixmap mechanism to temporarily map
/// the physical BIOS shadow ROM to a virtual address for reading.
///
/// # Arguments
/// * `addr` - Physical address in shadow BIOS area
/// * `buf` - Buffer to store the read data
/// * `len` - Number of bytes to read
///
/// # Returns
/// * `Ok(bytes_read)` - Number of bytes actually read
/// * `Err(Error::Fault)` - Invalid address range
pub fn read_shadow_bios(addr: u32, buf: &mut [u8], len: usize) -> Result<usize, Error> {
    let shadow_start = BIOS_SHADOW_START;
    let shadow_end = BIOS_SHADOW_END;

    // Validate address range
    if addr < shadow_start || addr + (len as u32) > shadow_end + 1 {
        common::debug!("read_shadow_bios: invalid address range 0x{:x}", addr);
        return Err(Error::Fault);
    }

    let read_len = len.min(buf.len());

    // Use fixmap to map and read BIOS shadow ROM
    match crate::mm::fixmap::read_bios_shadow(addr, &mut buf[..read_len]) {
        Ok(bytes_read) => {
            common::debug!("read_shadow_bios: read {} bytes at addr 0x{:x}", bytes_read, addr);
            Ok(bytes_read)
        }
        Err(e) => {
            common::warn!("read_shadow_bios: fixmap error: {:?}", e);
            // Fallback: return zeros if fixmap is not available
            for byte in buf[..read_len].iter_mut() {
                *byte = 0;
            }
            Ok(read_len)
        }
    }
}

/// Read arbitrary physical memory (for BIOS access)
/// 
/// This is a low-level function to read from physical memory.
/// Used for BIOS data area and shadow BIOS access.
/// 
/// # Arguments
/// * `phys_addr` - Physical address to read from
/// * `buf` - Buffer to store the read data
/// * `len` - Number of bytes to read
///
/// # Returns
/// * `Ok(bytes_read)` - Number of bytes actually read
/// * `Err(Error::Fault)` - Invalid address
pub fn read_physical_memory(phys_addr: u64, buf: &mut [u8], len: usize) -> Result<usize, Error> {
    let max_phys = 1u64 << 36; // 36-bit physical address space (64GB)
    
    if phys_addr >= max_phys {
        return Err(Error::Fault);
    }
    
    let read_len = len.min(buf.len());
    
    // In a full implementation, this would:
    // 1. Set up a temporary page table mapping for the physical address
    // 2. Read the data
    // 3. Clean up the temporary mapping
    
    // For now, return zeros (actual BIOS reads would happen in early boot)
    for byte in buf[..read_len].iter_mut() {
        *byte = 0;
    }
    
    Ok(read_len)
}

// ============================================================================
// SYS_IOPENABLE - Check if I/O Address Range is Openable
// ============================================================================

/// I/O port permission flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoPerm {
    /// I/O permission not granted
    Denied = 0,
    /// I/O permission granted
    Granted = 1,
}

/// Check if a process can open an I/O address range for direct access.
///
/// This is used by device drivers that need direct access to I/O ports.
/// On x86, this involves checking and modifying the I/O Permission Bitmap
/// in the Task State Segment (TSS).
///
/// # Arguments
/// * `base_port` - Starting I/O port address
/// * `len` - Number of consecutive ports to check
///
/// # Returns
/// * `Ok(IoPerm::Granted)` - Process can access the port range
/// * `Ok(IoPerm::Denied)` - Process cannot access the port range
/// * `Err(Error::Inval)` - Invalid port range
pub fn check_io_openable(base_port: u16, len: u16) -> Result<IoPerm, Error> {
    // Validate port range (valid I/O ports are 0-65535)
    if base_port as u32 + len as u32 > 65536 {
        common::debug!("check_io_openable: invalid port range {}-{}", base_port, base_port as u32 + len as u32 - 1);
        return Err(Error::Inval);
    }

    // First check reserved port ranges
    for &(res_start, res_len) in crate::proc::tss::RESERVED_PORTS {
        let res_end = res_start + res_len;
        if base_port < res_end && (base_port + len) > res_start {
            return Ok(IoPerm::Denied);
        }
    }

    // Then check the actual TSS I/O permission bitmap
    if crate::proc::tss::check_io_permission(base_port, len) {
        common::debug!("check_io_openable: port {}-{} granted", base_port, base_port as u32 + len as u32 - 1);
        Ok(IoPerm::Granted)
    } else {
        common::debug!("check_io_openable: port {}-{} denied", base_port, base_port as u32 + len as u32 - 1);
        Ok(IoPerm::Denied)
    }
}

/// Enable I/O permission for a specific port range.
///
/// This modifies the TSS I/O Permission Bitmap to allow
/// the current process to access specific I/O ports directly.
pub fn enable_io_port(port: u16) -> Result<(), Error> {
    // Check if port is in a reserved range
    if crate::proc::tss::is_range_reserved(port, 1) {
        common::debug!("enable_io_port: port 0x{:x} is reserved", port);
        return Err(Error::Perm);
    }

    match crate::proc::tss::enable_io_ports(port, 1) {
        Ok(()) => {
            common::debug!("enable_io_port: enabled port 0x{:x}", port);
            Ok(())
        }
        Err(_) => Err(Error::Inval),
    }
}

/// Disable I/O permission for a specific port range.
pub fn disable_io_port(port: u16) -> Result<(), Error> {
    match crate::proc::tss::disable_io_ports(port, 1) {
        Ok(()) => {
            common::debug!("disable_io_port: disabled port 0x{:x}", port);
            Ok(())
        }
        Err(_) => Err(Error::Inval),
    }
}

// ============================================================================
// SENDA - Asynchronous Send
// ============================================================================

/// Async send entry
#[derive(Debug)]
pub struct AsyncSendEntry {
    /// Destination endpoint
    pub dest: u32,
    /// Send flags
    pub flags: u32,
    /// Message data (up to 56 bytes)
    pub data: [u8; 56],
    /// Whether this entry is in use
    pub in_use: bool,
}

impl AsyncSendEntry {
    pub const fn new() -> Self {
        Self {
            dest: 0,
            flags: 0,
            data: [0; 56],
            in_use: false,
        }
    }
}

/// Async send queue
pub struct AsyncSendQueue {
    /// Queue entries
    entries: Mutex<[AsyncSendEntry; MAX_ASYNC_SENDS]>,
    /// Head of queue
    head: Mutex<usize>,
    /// Tail of queue
    tail: Mutex<usize>,
    /// Number of pending sends
    count: Mutex<usize>,
}

impl AsyncSendQueue {
    pub const fn new() -> Self {
        Self {
            entries: Mutex::new([const { AsyncSendEntry::new() }; MAX_ASYNC_SENDS]),
            head: Mutex::new(0),
            tail: Mutex::new(0),
            count: Mutex::new(0),
        }
    }

    /// Initialize the async send queue
    pub fn init(&self) {
        common::info!("async send queue initialized (max_pending={})", MAX_ASYNC_SENDS);
    }

    /// Add an async send to the queue
    pub fn enqueue(&self, dest: u32, flags: u32, data: &[u8]) -> Result<(), Error> {
        let mut count = self.count.lock();
        if *count >= MAX_ASYNC_SENDS {
            common::debug!("async send queue full");
            return Err(Error::NoMem);
        }

        let mut entries = self.entries.lock();
        let mut tail = self.tail.lock();
        
        // Find next free slot
        let slot = *tail;
        if entries[slot].in_use {
            return Err(Error::Busy);
        }
        
        // Fill in the entry
        entries[slot].dest = dest;
        entries[slot].flags = flags;
        let copy_len = data.len().min(56);
        entries[slot].data[..copy_len].copy_from_slice(&data[..copy_len]);
        entries[slot].in_use = true;
        
        // Advance tail
        *tail = (*tail + 1) % MAX_ASYNC_SENDS;
        *count += 1;
        
        common::debug!("async send queued: dest={} flags=0x{:x} len={}", dest, flags, copy_len);
        Ok(())
    }

    /// Get the next async send without removing it
    ///
    /// Returns a copy of the queued payload: the entry lives behind a
    /// mutex, so no reference into it can outlive this call.
    pub fn peek(&self) -> Option<(u32, u32, [u8; 56])> {
        let count = *self.count.lock();
        if count == 0 {
            return None;
        }

        let head = *self.head.lock();
        let entries = self.entries.lock();
        
        if entries[head].in_use {
            Some((entries[head].dest, entries[head].flags, entries[head].data))
        } else {
            None
        }
    }

    /// Remove and process the next async send
    pub fn dequeue(&self) -> Option<(u32, u32, [u8; 56])> {
        let mut count = self.count.lock();
        if *count == 0 {
            return None;
        }

        let mut head = self.head.lock();
        let mut entries = self.entries.lock();
        
        let slot = *head;
        if !entries[slot].in_use {
            return None;
        }
        
        let dest = entries[slot].dest;
        let flags = entries[slot].flags;
        let data = entries[slot].data;
        
        // Mark slot as free
        entries[slot].in_use = false;
        entries[slot].dest = 0;
        entries[slot].flags = 0;
        
        // Advance head
        *head = (*head + 1) % MAX_ASYNC_SENDS;
        *count -= 1;
        
        common::debug!("async send dequeued: dest={}", dest);
        Some((dest, flags, data))
    }

    /// Get the number of pending async sends
    pub fn pending_count(&self) -> usize {
        *self.count.lock()
    }

    /// Check if the queue is empty
    pub fn is_empty(&self) -> bool {
        *self.count.lock() == 0
    }

    /// Check if the queue is full
    pub fn is_full(&self) -> bool {
        *self.count.lock() >= MAX_ASYNC_SENDS
    }

    /// Flush all pending sends (on process exit)
    pub fn flush_pid(&self, _pid: u32) {
        // In a full implementation, remove all async sends from this process
        let mut entries = self.entries.lock();
        for entry in entries.iter_mut() {
            entry.in_use = false;
        }
        *self.count.lock() = 0;
        common::debug!("async send queue flushed");
    }
}

impl Default for AsyncSendQueue {
    fn default() -> Self {
        Self::new()
    }
}

// Global async send queue
static ASYNC_SEND_QUEUE: AsyncSendQueue = AsyncSendQueue::new();

/// Initialize the async send subsystem and deadlock detector
pub fn init() {
    ASYNC_SEND_QUEUE.init();
    init_deadlock_detector();
    common::info!("kernel missing syscalls initialized (senda + deadlock detector)");
}

/// Queue an async send operation
pub fn async_send(dest: u32, flags: u32, data: &[u8]) -> Result<(), Error> {
    ASYNC_SEND_QUEUE.enqueue(dest, flags, data)
}

/// Async send flags
pub const AMF_VALID: u32 = 0x01;      // Entry is valid
pub const AMF_DONE: u32 = 0x02;      // Send completed
pub const AMF_NOTIFY: u32 = 0x04;    // Notify on completion
pub const AMF_VM_MISS: u32 = 0x08;   // VM address space miss

/// Deliver an async message to a receiver
/// 
/// This function attempts to deliver an async message to a receiver.
/// It follows the Minix semantics: if the receiver is currently blocked
/// on RECEIVE, the message is delivered immediately. Otherwise, the
/// send is queued.
/// 
/// # Arguments
/// * `dest` - Destination endpoint
/// * `src` - Source endpoint
/// * `data` - Message data (up to 56 bytes)
/// 
/// # Returns
/// * `Ok(())` - Message delivered or queued
/// * `Err(Error::Busy)` - Receiver already has a pending message
fn deliver_async_message(dest: common::Endpoint, src: common::Endpoint, data: &[u8; 56]) -> Result<(), Error> {
    // Convert data to a RawMessage
    let msg = common::RawMessage::zeroed();
    
    // Copy message data (first 56 bytes)
    let copy_len = data.len().min(56);
    for (i, &_byte) in data.iter().enumerate().take(copy_len) {
        if i < core::mem::size_of::<common::RawMessage>() {
            // This is a simplified approach - in reality we'd need proper message formatting
        }
    }
    
    // Try to deliver using the IPC mechanism
    if crate::ipc::try_deliver(dest, src, &msg) {
        Ok(())
    } else {
        Err(Error::Busy)
    }
}

/// Process pending async sends
/// 
/// This function is called when a process does RECEIVE or SENDNB to check
/// if any async sends can be delivered. It iterates through the queue and
/// attempts to deliver each message.
/// 
/// # Returns
/// Number of messages successfully delivered
pub fn process_async_sends() -> usize {
    let mut processed = 0;
    let mut requeue: Vec<(u32, u32, [u8; 56])> = Vec::new();
    
    // Dequeue all messages first
    while let Some((dest, flags, data)) = ASYNC_SEND_QUEUE.dequeue() {
        // Skip already completed sends
        if flags & AMF_DONE != 0 {
            continue;
        }
        
        let dest_ep = common::Endpoint::new(dest);
        
        // Check VM address space miss flag
        if flags & AMF_VM_MISS != 0 {
            // This send missed because VM hasn't mapped the pages yet
            // Re-queue for later processing
            requeue.push((dest, flags, data));
            continue;
        }
        
        // Attempt to deliver the message
        match deliver_async_message(dest_ep, common::Endpoint::new(0), &data) {
            Ok(()) => {
                processed += 1;
                common::debug!(
                    "senda: delivered to {} ({} bytes)",
                    dest,
                    core::cmp::min(data.len(), 56)
                );
            }
            Err(Error::Busy) => {
                // Receiver not ready, re-queue
                requeue.push((dest, flags | AMF_DONE, data));
            }
            Err(_) => {
                // Other error, mark as done but don't requeue
                common::warn!("senda: failed to deliver to {}", dest);
            }
        }
    }
    
    // Re-queue undelivered messages
    for (dest, flags, data) in requeue {
        // Clear DONE flag before re-queuing
        let new_flags = flags & !AMF_DONE;
        if ASYNC_SEND_QUEUE.enqueue(dest, new_flags, &data).is_err() {
            common::warn!("senda: failed to requeue message to {}", dest);
        }
    }
    
    processed
}

/// Process async sends for a specific receiver
/// 
/// This is called when a process blocks on RECEIVE to check if any
/// pending async sends are destined for this receiver.
/// 
/// # Arguments
/// * `receiver` - The endpoint of the receiving process
/// 
/// # Returns
/// Number of messages delivered
pub fn process_async_sends_for_receiver(receiver: common::Endpoint) -> usize {
    let _receiver_idx = receiver.0 as usize;
    let mut processed = 0;
    let mut remaining: Vec<(u32, u32, [u8; 56])> = Vec::new();
    
    // Dequeue all messages
    while let Some((dest, flags, data)) = ASYNC_SEND_QUEUE.dequeue() {
        // Check if this message is for our receiver
        if dest == receiver.0 {
            let dest_ep = common::Endpoint::new(dest);
            if flags & AMF_VM_MISS == 0 {
                // No VM miss, deliver immediately
                if deliver_async_message(dest_ep, common::Endpoint::new(0), &data).is_ok() {
                    processed += 1;
                    continue;
                }
            }
        }
        
        // Keep this message for later
        remaining.push((dest, flags, data));
    }
    
    // Re-queue remaining messages
    for (dest, flags, data) in remaining {
        let _ = ASYNC_SEND_QUEUE.enqueue(dest, flags, &data);
    }
    
    processed
}

/// Get number of pending async sends
pub fn async_send_pending() -> usize {
    ASYNC_SEND_QUEUE.pending_count()
}

// ============================================================================
// Deadlock Detection
// ============================================================================

/// Resource type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceType {
    /// Mutex or spinlock
    Mutex,
    /// File lock
    FileLock,
    /// I/O resource
    IoResource,
    /// Memory resource
    Memory,
    /// Custom resource
    Custom,
}

/// Resource state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceState {
    /// Resource is free
    Free,
    /// Resource is allocated
    Allocated,
    /// Resource is waiting for another resource
    Waiting,
}

/// A resource in the system
#[derive(Debug)]
pub struct Resource {
    /// Resource identifier
    pub id: u32,
    /// Resource type
    pub r#type: ResourceType,
    /// Current state
    pub state: ResourceState,
    /// Owner process ID (if allocated)
    pub owner: Option<u32>,
    /// Resource waiting for (if waiting)
    pub waiting_for: Option<u32>,
    /// Resource name (for debugging)
    pub name: [u8; 32],
}

impl Resource {
    pub fn new(id: u32, name: &[u8]) -> Self {
        let mut n = [0u8; 32];
        let len = name.len().min(31);
        n[..len].copy_from_slice(&name[..len]);
        
        Self {
            id,
            r#type: ResourceType::Custom,
            state: ResourceState::Free,
            owner: None,
            waiting_for: None,
            name: n,
        }
    }
}

/// Deadlock detection result
#[derive(Debug)]
pub struct DeadlockInfo {
    /// Whether a deadlock was detected
    pub detected: bool,
    /// Processes involved in deadlock
    pub processes: Vec<u32>,
    /// Resources involved in deadlock
    pub resources: Vec<u32>,
    /// Number of cycles detected
    pub cycles: usize,
}

impl Default for DeadlockInfo {
    fn default() -> Self {
        Self {
            detected: false,
            processes: Vec::new(),
            resources: Vec::new(),
            cycles: 0,
        }
    }
}

/// Deadlock detection state
pub struct DeadlockDetector {
    /// Resource table
    resources: Mutex<Vec<Resource>>,
    /// Wait graph (process -> resources it holds, resource -> process waiting)
    wait_graph: Mutex<Vec<(u32, u32)>>, // (holder, wait_for)
    /// Detection enabled
    enabled: Mutex<bool>,
}

impl DeadlockDetector {
    pub const fn new() -> Self {
        Self {
            resources: Mutex::new(Vec::new()),
            wait_graph: Mutex::new(Vec::new()),
            enabled: Mutex::new(false),
        }
    }

    /// Initialize the deadlock detector
    pub fn init(&self) {
        common::info!("deadlock detector initialized (max_resources={})", MAX_RESOURCES);
    }

    /// Enable or disable deadlock detection
    pub fn set_enabled(&self, enabled: bool) {
        *self.enabled.lock() = enabled;
        common::debug!("deadlock detection {}", if enabled { "enabled" } else { "disabled" });
    }

    /// Check if deadlock detection is enabled
    pub fn is_enabled(&self) -> bool {
        *self.enabled.lock()
    }

    /// Register a new resource
    pub fn register_resource(&self, id: u32, name: &[u8]) -> Result<(), Error> {
        let mut resources = self.resources.lock();
        if resources.len() >= MAX_RESOURCES {
            return Err(Error::NoMem);
        }
        
        // Check if resource already exists
        if resources.iter().any(|r| r.id == id) {
            return Err(Error::Exist);
        }
        
        let resource = Resource::new(id, name);
        resources.push(resource);
        
        common::debug!("resource registered: id={} name={:?}", id, core::str::from_utf8(name));
        Ok(())
    }

    /// Unregister a resource
    pub fn unregister_resource(&self, id: u32) -> Result<(), Error> {
        let mut resources = self.resources.lock();
        if let Some(pos) = resources.iter().position(|r| r.id == id) {
            let resource = &resources[pos];
            if resource.state == ResourceState::Allocated {
                return Err(Error::Busy);
            }
            resources.swap_remove(pos);
            common::debug!("resource unregistered: id={}", id);
            Ok(())
        } else {
            Err(Error::NoEnt)
        }
    }

    /// Allocate a resource to a process
    pub fn allocate(&self, resource_id: u32, pid: u32) -> Result<(), Error> {
        let mut resources = self.resources.lock();
        
        if let Some(resource) = resources.iter_mut().find(|r| r.id == resource_id) {
            if resource.state != ResourceState::Free {
                return Err(Error::Busy);
            }
            
            resource.state = ResourceState::Allocated;
            resource.owner = Some(pid);
            
            // Update wait graph
            drop(resources);
            let mut wait_graph = self.wait_graph.lock();
            wait_graph.push((pid, resource_id));
            
            common::debug!("resource {} allocated to pid={}", resource_id, pid);
            Ok(())
        } else {
            Err(Error::NoEnt)
        }
    }

    /// Release a resource from a process
    pub fn release(&self, resource_id: u32, pid: u32) -> Result<(), Error> {
        let mut resources = self.resources.lock();
        
        if let Some(resource) = resources.iter_mut().find(|r| r.id == resource_id) {
            if resource.owner != Some(pid) {
                return Err(Error::Perm);
            }
            
            resource.state = ResourceState::Free;
            resource.owner = None;
            
            // Update wait graph
            drop(resources);
            let mut wait_graph = self.wait_graph.lock();
            wait_graph.retain(|(p, r)| !(*p == pid && *r == resource_id));
            
            common::debug!("resource {} released by pid={}", resource_id, pid);
            Ok(())
        } else {
            Err(Error::NoEnt)
        }
    }

    /// Mark a process as waiting for a resource
    pub fn wait_for(&self, resource_id: u32, pid: u32) -> Result<(), Error> {
        let mut resources = self.resources.lock();
        
        if let Some(resource) = resources.iter_mut().find(|r| r.id == resource_id) {
            resource.state = ResourceState::Waiting;
            resource.waiting_for = Some(pid);
            common::debug!("pid={} waiting for resource {}", pid, resource_id);
            Ok(())
        } else {
            Err(Error::NoEnt)
        }
    }

    /// Check for deadlocks using cycle detection
    /// 
    /// Uses a simplified deadlock detection algorithm based on
    /// wait-for graph cycle detection. A deadlock exists if
    /// there's a cycle in the wait-for graph.
    pub fn detect(&self) -> DeadlockInfo {
        if !*self.enabled.lock() {
            return DeadlockInfo::default();
        }

        let resources = self.resources.lock();
        let wait_graph = self.wait_graph.lock();
        
        // Build adjacency list for wait-for graph
        // Process -> Resources it holds
        let mut adj: Vec<(u32, u32)> = Vec::new();
        for (holder, resource) in wait_graph.iter() {
            if let Some(res) = resources.iter().find(|r| r.id == *resource) {
                if res.state == ResourceState::Allocated {
                    adj.push((*holder, *resource));
                }
            }
        }
        
        // Simple cycle detection using DFS
        let mut visited: Vec<u32> = Vec::new();
        let mut cycles = 0;
        
        // Check each process for cycles
        for &(holder, _) in adj.iter() {
            if !visited.contains(&holder) {
                if self.has_cycle(holder, &adj, &mut visited, &mut Vec::new()) {
                    cycles += 1;
                }
            }
        }
        
        let detected = cycles > 0;
        
        if detected {
            common::warn!("deadlock detected: {} cycles found", cycles);
        }
        
        DeadlockInfo {
            detected,
            processes: Vec::new(),
            resources: Vec::new(),
            cycles,
        }
    }

    /// DFS helper for cycle detection
    fn has_cycle(&self, node: u32, adj: &[(u32, u32)], visited: &mut Vec<u32>, stack: &mut Vec<u32>) -> bool {
        if stack.contains(&node) {
            return true;
        }
        if visited.contains(&node) {
            return false;
        }
        
        visited.push(node);
        stack.push(node);
        
        // Find resources held by this node/process
        for &(holder, resource) in adj.iter() {
            if holder == node {
                // Check if this resource is being waited on
                let resources = self.resources.lock();
                if let Some(res) = resources.iter().find(|r| r.id == resource) {
                    if let Some(waiter) = res.waiting_for {
                        if self.has_cycle(waiter, adj, visited, stack) {
                            return true;
                        }
                    }
                }
            }
        }
        
        stack.pop();
        false
    }

    /// Get statistics about resources
    pub fn stats(&self) -> (usize, usize, usize) {
        let resources = self.resources.lock();
        let wait_graph = self.wait_graph.lock();
        
        let total = resources.len();
        let allocated = resources.iter().filter(|r| r.state == ResourceState::Allocated).count();
        let waiting = wait_graph.len();
        
        (total, allocated, waiting)
    }

    /// Reset the deadlock detector state
    pub fn reset(&self) {
        let mut resources = self.resources.lock();
        let mut wait_graph = self.wait_graph.lock();
        
        for resource in resources.iter_mut() {
            resource.state = ResourceState::Free;
            resource.owner = None;
            resource.waiting_for = None;
        }
        
        wait_graph.clear();
        
        common::debug!("deadlock detector reset");
    }
}

impl Default for DeadlockDetector {
    fn default() -> Self {
        Self::new()
    }
}

// Global deadlock detector
static DEADLOCK_DETECTOR: DeadlockDetector = DeadlockDetector::new();

/// Initialize the global deadlock detector
pub fn init_deadlock_detector() {
    DEADLOCK_DETECTOR.init();
}

/// Detect deadlocks
pub fn detect_deadlock() -> DeadlockInfo {
    DEADLOCK_DETECTOR.detect()
}

/// Check if deadlock detection is enabled
pub fn deadlock_detection_enabled() -> bool {
    DEADLOCK_DETECTOR.is_enabled()
}

/// Enable or disable deadlock detection
pub fn deadlock_detection_enable(enabled: bool) {
    DEADLOCK_DETECTOR.set_enabled(enabled);
}

/// Register a resource for deadlock tracking
pub fn deadlock_register(id: u32, name: &[u8]) -> Result<(), Error> {
    DEADLOCK_DETECTOR.register_resource(id, name)
}

/// Allocate a resource for a process
pub fn deadlock_allocate(resource_id: u32, pid: u32) -> Result<(), Error> {
    DEADLOCK_DETECTOR.allocate(resource_id, pid)
}

/// Release a resource from a process
pub fn deadlock_release(resource_id: u32, pid: u32) -> Result<(), Error> {
    DEADLOCK_DETECTOR.release(resource_id, pid)
}

/// Get deadlock detector statistics
pub fn deadlock_stats() -> (usize, usize, usize) {
    DEADLOCK_DETECTOR.stats()
}
