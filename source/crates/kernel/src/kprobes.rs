//! Kernel Probes (kprobes) Implementation
//!
//! Kprobes provides a mechanism to dynamically break into any kernel routine
//! and collect debugging information non-disruptively.
//!
//! # Features
//!
//! - Kprobe: breakpoint at any kernel address
//! - Kretprobe: probe function return
//! - Jprobe: probe function entry with parameter access
//! - Register-based probes for x86_64

#![no_std]

use spin::Mutex;

/// Maximum number of kprobes
const MAX_KPROBES: usize = 64;

/// Maximum number of kretprobes
const MAX_KRETPROBES: usize = 64;

/// Probe flags
#[derive(Debug, Clone, Copy)]
pub struct ProbeFlags {
    /// Probe is active
    pub active: bool,
    /// Single-step mode
    pub single_step: bool,
    /// Save registers
    pub save_regs: bool,
}

impl ProbeFlags {
    pub const fn new() -> Self {
        Self {
            active: false,
            single_step: true,
            save_regs: true,
        }
    }
}

/// Kprobe types
#[derive(Debug, Clone, Copy)]
pub enum KprobeType {
    /// Breakpoint probe
    Kprobe,
    /// Return probe
    Kretprobe,
    /// Jump probe
    Jprobe,
}

/// Kprobe handler function type
pub type KprobeHandler = fn(&KprobeData);

/// Kprobe data passed to handler
#[derive(Debug)]
pub struct KprobeData {
    /// Address where probe hit
    pub address: u64,
    /// Saved registers
    pub regs: KprobeRegisters,
    /// User data
    pub data: *mut u8,
}

/// CPU registers for x86_64
#[derive(Debug, Clone, Copy)]
pub struct KprobeRegisters {
    /// General purpose registers
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    pub rsp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    /// Instruction pointer
    pub rip: u64,
    /// Stack pointer at probe point
    pub user_rsp: u64,
    /// Flags register
    pub rflags: u64,
}

impl KprobeRegisters {
    pub const fn new() -> Self {
        Self {
            rax: 0, rbx: 0, rcx: 0, rdx: 0,
            rsi: 0, rdi: 0, rbp: 0, rsp: 0,
            r8: 0, r9: 0, r10: 0, r11: 0,
            r12: 0, r13: 0, r14: 0, r15: 0,
            rip: 0,
            user_rsp: 0,
            rflags: 0,
        }
    }
    
    /// Get argument by index (x86_64 calling convention)
    pub fn get_arg(&self, idx: u8) -> u64 {
        match idx {
            0 => self.rdi,
            1 => self.rsi,
            2 => self.rdx,
            3 => self.rcx,
            4 => self.r8,
            5 => self.r9,
            _ => 0,
        }
    }
    
    /// Get return address
    pub fn get_return_addr(&self) -> u64 {
        unsafe {
            core::ptr::read_volatile((self.rsp) as *const u64)
        }
    }
}

/// Kprobe structure
#[derive(Debug)]
pub struct Kprobe {
    /// Probe address
    pub address: u64,
    /// Probe handler
    pub handler: Option<KprobeHandler>,
    /// Pre-handler (called before original instruction)
    pub pre_handler: Option<KprobeHandler>,
    /// Post-handler (called after original instruction)
    pub post_handler: Option<KprobeHandler>,
    /// Fault handler (called if fault occurs)
    pub fault_handler: Option<KprobeHandler>,
    /// Probe flags
    pub flags: ProbeFlags,
    /// Original instruction bytes
    pub original_bytes: [u8; 16],
    /// Number of original bytes saved
    pub orig_len: usize,
    /// User data
    pub data: *mut u8,
}

impl Kprobe {
    pub const fn new() -> Self {
        Self {
            address: 0,
            handler: None,
            pre_handler: None,
            post_handler: None,
            fault_handler: None,
            flags: ProbeFlags::new(),
            original_bytes: [0; 16],
            orig_len: 0,
            data: core::ptr::null_mut(),
        }
    }
    
    /// Check if probe is registered
    pub fn is_registered(&self) -> bool {
        self.address != 0
    }
}

/// Kretprobe (return probe) structure
#[derive(Debug)]
pub struct Kretprobe {
    /// Target function address
    pub target: u64,
    /// Return handler
    pub handler: Option<fn(u64)>,
    /// Data area for return values
    pub data: KretprobeData,
    /// Max instances
    pub max_instances: usize,
}

impl Kretprobe {
    pub const fn new() -> Self {
        Self {
            target: 0,
            handler: None,
            data: KretprobeData::new(),
            max_instances: 1,
        }
    }
}

/// Kretprobe data for tracking return addresses
#[derive(Debug)]
pub struct KretprobeData {
    /// Return address stack
    return_addrs: [u64; 8],
    /// Current depth
    depth: usize,
    /// Instance count
    instances: usize,
}

impl KretprobeData {
    pub const fn new() -> Self {
        Self {
            return_addrs: [0; 8],
            depth: 0,
            instances: 0,
        }
    }
    
    /// Push return address
    pub fn push_return(&mut self, addr: u64) -> bool {
        if self.depth < 8 {
            self.return_addrs[self.depth] = addr;
            self.depth += 1;
            self.instances += 1;
            true
        } else {
            false
        }
    }
    
    /// Pop return address
    pub fn pop_return(&mut self) -> Option<u64> {
        if self.depth > 0 {
            self.depth -= 1;
            Some(self.return_addrs[self.depth])
        } else {
            None
        }
    }
    
    /// Check if stack is full
    pub fn is_full(&self) -> bool {
        self.depth >= 8
    }
}

/// Probe result
#[derive(Debug, Clone, Copy)]
pub enum ProbeResult {
    /// Probe handled successfully
    Handled,
    /// Probe skipped
    Skipped,
    /// Fault occurred
    Fault,
}

/// Probe error
#[derive(Debug)]
pub enum ProbeError {
    /// No memory
    NoMem,
    /// Already registered
    AlreadyRegistered,
    /// Not found
    NotFound,
    /// Invalid address
    InvalidAddr,
    /// Too many probes
    TooMany,
}

/// Kprobe manager
pub struct KprobeManager {
    /// Active kprobes
    kprobes: [Option<Kprobe>; MAX_KPROBES],
    /// Active kretprobes
    kretprobes: [Option<Kretprobe>; MAX_KRETPROBES],
    /// Probe count
    kprobe_count: usize,
    /// Kretprobe count
    kretprobe_count: usize,
}

impl KprobeManager {
    pub const fn new() -> Self {
        Self {
            kprobes: [None; MAX_KPROBES],
            kretprobes: [None; MAX_KRETPROBES],
            kprobe_count: 0,
            kretprobe_count: 0,
        }
    }
    
    /// Register a kprobe
    pub fn register_kprobe(&mut self, addr: u64, pre_handler: KprobeHandler,
                          post_handler: Option<KprobeHandler>,
                          data: *mut u8) -> Result<usize, ProbeError> {
        // Find a free slot
        let slot = self.find_free_kprobe_slot()?;
        
        // Create kprobe
        let mut kprobe = Kprobe::new();
        kprobe.address = addr;
        kprobe.pre_handler = Some(pre_handler);
        kprobe.post_handler = post_handler;
        kprobe.data = data;
        kprobe.flags.active = true;
        
        // Save original instruction bytes
        // In a real implementation, this would read from actual memory
        kprobe.original_bytes = [0x90; 16]; // NOP as placeholder
        kprobe.orig_len = 1;
        
        // Install the probe
        self.install_kprobe(&mut kprobe)?;
        
        self.kprobes[slot] = Some(kprobe);
        self.kprobe_count += 1;
        
        Ok(slot)
    }
    
    /// Unregister a kprobe
    pub fn unregister_kprobe(&mut self, addr: u64) -> Result<(), ProbeError> {
        for slot in 0..MAX_KPROBES {
            if let Some(ref mut kprobe) = self.kprobes[slot] {
                if kprobe.address == addr {
                    // Remove the probe
                    self.remove_kprobe(kprobe)?;
                    self.kprobes[slot] = None;
                    self.kprobe_count -= 1;
                    return Ok(());
                }
            }
        }
        Err(ProbeError::NotFound)
    }
    
    /// Register a kretprobe
    pub fn register_kretprobe(&mut self, addr: u64, handler: fn(u64),
                               data: *mut u8) -> Result<usize, ProbeError> {
        let slot = self.find_free_kretprobe_slot()?;
        
        let mut kretprobe = Kretprobe::new();
        kretprobe.target = addr;
        kretprobe.handler = Some(handler);
        kretprobe.data.data = *data as _;
        kretprobe.max_instances = 1;
        
        // Create kprobe at function entry
        let entry_slot = self.register_kprobe(addr, 
            |data| {
                // Pre-handler: save return address
                let ret_addr = data.regs.get_return_addr();
                let kret = &mut KRETPROBE_DATA.lock();
                let _ = kret.push_return(ret_addr);
            },
            None, data)?;
        
        // Store the kprobe slot in kretprobe
        kretprobe.data.return_addrs[0] = entry_slot as u64;
        
        self.kretprobes[slot] = Some(kretprobe);
        self.kretprobe_count += 1;
        
        Ok(slot)
    }
    
    /// Unregister a kretprobe
    pub fn unregister_kretprobe(&mut self, addr: u64) -> Result<(), ProbeError> {
        for slot in 0..MAX_KRETPROBES {
            if let Some(ref kretprobe) = self.kretprobes[slot] {
                if kretprobe.target == addr {
                    // Unregister the entry kprobe
                    self.unregister_kprobe(addr)?;
                    self.kretprobes[slot] = None;
                    self.kretprobe_count -= 1;
                    return Ok(());
                }
            }
        }
        Err(ProbeError::NotFound)
    }
    
    /// Handle a probe hit
    pub fn handle_probe(&self, regs: &KprobeRegisters) -> ProbeResult {
        let addr = regs.rip;
        
        // Find matching kprobe
        for kprobe in self.kprobes.iter().flatten() {
            if kprobe.address == addr {
                // Call pre-handler
                if let Some(handler) = kprobe.pre_handler {
                    let data = KprobeData {
                        address: addr,
                        regs: *regs,
                        data: kprobe.data,
                    };
                    handler(&data);
                }
                
                // Call main handler
                if let Some(handler) = kprobe.handler {
                    let data = KprobeData {
                        address: addr,
                        regs: *regs,
                        data: kprobe.data,
                    };
                    handler(&data);
                }
                
                return ProbeResult::Handled;
            }
        }
        
        ProbeResult::Skipped
    }
    
    /// Handle a return probe
    pub fn handle_return_probe(&self, regs: &KprobeRegisters) -> ProbeResult {
        let addr = regs.rip;
        
        for kretprobe in self.kretprobes.iter().flatten() {
            if kretprobe.target == addr {
                // Get saved return address
                let kret = unsafe { &mut *KRETPROBE_DATA.as_ptr() };
                if let Some(ret_addr) = kret.pop_return() {
                    // Call return handler
                    if let Some(handler) = kretprobe.handler {
                        handler(ret_addr);
                    }
                }
                
                return ProbeResult::Handled;
            }
        }
        
        ProbeResult::Skipped
    }
    
    /// Find a free kprobe slot
    fn find_free_kprobe_slot(&self) -> Result<usize, ProbeError> {
        for slot in 0..MAX_KPROBES {
            if self.kprobes[slot].is_none() {
                return Ok(slot);
            }
        }
        Err(ProbeError::TooMany)
    }
    
    /// Find a free kretprobe slot
    fn find_free_kretprobe_slot(&self) -> Result<usize, ProbeError> {
        for slot in 0..MAX_KRETPROBES {
            if self.kretprobes[slot].is_none() {
                return Ok(slot);
            }
        }
        Err(ProbeError::TooMany)
    }
    
    /// Install a kprobe (replace instruction with breakpoint)
    fn install_kprobe(&self, kprobe: &Kprobe) -> Result<(), ProbeError> {
        // In a real implementation, this would:
        // 1. Save original instruction bytes
        // 2. Replace first instruction with INT3 or breakpoint
        // 3. Set up single-step handling
        Ok(())
    }
    
    /// Remove a kprobe (restore original instruction)
    fn remove_kprobe(&self, kprobe: &Kprobe) -> Result<(), ProbeError> {
        // In a real implementation, this would:
        // 1. Restore original instruction bytes
        // 2. Clear breakpoint
        Ok(())
    }
    
    /// Get probe count
    pub fn probe_count(&self) -> (usize, usize) {
        (self.kprobe_count, self.kretprobe_count)
    }
}

/// Global kprobe manager
pub static KPROBE_MANAGER: Mutex<KprobeManager> = Mutex::new(KprobeManager::new());

/// Global kretprobe data
pub static KRETPROBE_DATA: Mutex<KretprobeData> = Mutex::new(KretprobeData::new());

// Public API functions

/// Register a kprobe at a specific address
pub fn register_kprobe(addr: u64, pre_handler: KprobeHandler,
                      post_handler: Option<KprobeHandler>) -> Result<usize, ProbeError> {
    let mut manager = KPROBE_MANAGER.lock();
    manager.register_kprobe(addr, pre_handler, post_handler, core::ptr::null_mut())
}

/// Unregister a kprobe
pub fn unregister_kprobe(addr: u64) -> Result<(), ProbeError> {
    let mut manager = KPROBE_MANAGER.lock();
    manager.unregister_kprobe(addr)
}

/// Register a kretprobe at a function
pub fn register_kretprobe(addr: u64, handler: fn(u64)) -> Result<usize, ProbeError> {
    let mut manager = KPROBE_MANAGER.lock();
    manager.register_kretprobe(addr, handler, core::ptr::null_mut())
}

/// Unregister a kretprobe
pub fn unregister_kretprobe(addr: u64) -> Result<(), ProbeError> {
    let mut manager = KPROBE_MANAGER.lock();
    manager.unregister_kretprobe(addr)
}

/// Handle probe exception
pub fn kprobe_handler(regs: &KprobeRegisters) -> ProbeResult {
    let manager = KPROBE_MANAGER.lock();
    manager.handle_probe(regs)
}

/// Handle return probe exception
pub fn kretprobe_handler(regs: &KprobeRegisters) -> ProbeResult {
    let manager = KPROBE_MANAGER.lock();
    manager.handle_return_probe(regs)
}

/// Check if any probe is registered at address
pub fn has_probe(addr: u64) -> bool {
    let manager = KPROBE_MANAGER.lock();
    for kprobe in manager.kprobes.iter().flatten() {
        if kprobe.address == addr {
            return true;
        }
    }
    false
}

/// Disable all probes temporarily
pub fn disable_probes() {
    let mut manager = KPROBE_MANAGER.lock();
    for kprobe in manager.kprobes.iter_mut().flatten() {
        kprobe.flags.active = false;
    }
}

/// Enable all probes
pub fn enable_probes() {
    let mut manager = KPROBE_MANAGER.lock();
    for kprobe in manager.kprobes.iter_mut().flatten() {
        kprobe.flags.active = true;
    }
}

/// Get probe statistics
pub fn get_probe_stats() -> (usize, usize, usize, usize) {
    let manager = KPROBE_MANAGER.lock();
    let kprobes_active = manager.kprobes.iter().flatten().count();
    let kretprobes_active = manager.kretprobes.iter().flatten().count();
    (kprobes_active, MAX_KPROBES, kretprobes_active, MAX_KRETPROBES)
}
