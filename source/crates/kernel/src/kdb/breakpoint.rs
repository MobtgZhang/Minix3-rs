//! KDB Breakpoint Management

use spin::RwLock;

/// Maximum number of breakpoints
pub const MAX_BREAKPOINTS: usize = 16;

/// Breakpoint types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakpointType {
    /// Execute breakpoint (int3)
    Execute,
    /// Write watchpoint
    Write,
    /// Read watchpoint
    Read,
    /// Access watchpoint (read or write)
    Access,
}

/// Breakpoint structure
#[derive(Debug, Clone)]
pub struct Breakpoint {
    /// Whether this breakpoint is enabled
    pub enabled: bool,
    /// Breakpoint type
    pub bp_type: u8,
    /// Address
    pub address: u64,
    /// Original instruction bytes (for execute breakpoints)
    pub original_bytes: [u8; 8],
    /// Flags
    pub flags: u32,
}

impl Default for Breakpoint {
    fn default() -> Self {
        Self {
            enabled: false,
            bp_type: 0,
            address: 0,
            original_bytes: [0; 8],
            flags: 0,
        }
    }
}

/// Breakpoint table
pub static BREAKPOINTS: [RwLock<Breakpoint>; MAX_BREAKPOINTS] = [
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
    RwLock::new(Breakpoint::default()),
];

/// Initialize breakpoint subsystem
pub fn init() -> Result<(), &'static str> {
    info!("KDB: Initializing breakpoint subsystem");

    // Clear all breakpoints
    for bp in BREAKPOINTS.iter() {
        *bp.write() = Breakpoint::default();
    }

    info!("KDB: Breakpoint subsystem initialized");
    Ok(())
}

/// Set an execute breakpoint
pub fn set(addr: u64) -> Result<usize, &'static str> {
    set_typed(addr, 0)
}

/// Set a typed breakpoint
pub fn set_typed(addr: u64, bp_type: u8) -> Result<usize, &'static str> {
    // Find an empty slot
    for (i, bp) in BREAKPOINTS.iter().enumerate() {
        let mut lock = bp.write();
        if !lock.enabled {
            // Save original bytes
            let original = read_memory_bytes(addr);

            // Write breakpoint instruction (int3 = 0xCC on x86)
            write_memory_byte(addr, 0xCC);

            // Update breakpoint
            *lock = Breakpoint {
                enabled: true,
                bp_type,
                address: addr,
                original_bytes: original,
                flags: 0,
            };

            return Ok(i);
        }
    }

    Err("No free breakpoint slots")
}

/// Enable a breakpoint
pub fn enable(id: usize) -> Result<(), &'static str> {
    if id >= MAX_BREAKPOINTS {
        return Err("Invalid breakpoint ID");
    }

    let mut bp = BREAKPOINTS[id].write();
    if !bp.enabled {
        // Re-enable by writing breakpoint instruction
        write_memory_byte(bp.address, 0xCC);
        bp.enabled = true;
    }

    Ok(())
}

/// Disable a breakpoint
pub fn disable(id: usize) -> Result<(), &'static str> {
    if id >= MAX_BREAKPOINTS {
        return Err("Invalid breakpoint ID");
    }

    let mut bp = BREAKPOINTS[id].write();
    if bp.enabled {
        // Restore original bytes
        for (i, &byte) in bp.original_bytes.iter().enumerate() {
            if byte != 0 {
                write_memory_byte(bp.address + i as u64, byte);
            }
        }
        bp.enabled = false;
    }

    Ok(())
}

/// Delete a breakpoint
pub fn delete(id: usize) {
    if id < MAX_BREAKPOINTS {
        let mut bp = BREAKPOINTS[id].write();
        if bp.enabled {
            // Restore original bytes
            for (i, &byte) in bp.original_bytes.iter().enumerate() {
                if byte != 0 {
                    write_memory_byte(bp.address + i as u64, byte);
                }
            }
        }
        *bp = Breakpoint::default();
    }
}

/// Clear all breakpoints
pub fn clear_all() {
    for i in 0..MAX_BREAKPOINTS {
        delete(i);
    }
}

/// Handle a breakpoint exception
pub fn handle_breakpoint_exception(regs: &mut super::arch::Registers) -> bool {
    let addr = regs.rip;

    // Check if this is our breakpoint
    for bp in BREAKPOINTS.iter() {
        let lock = bp.read();
        if lock.enabled && lock.address == addr {
            // This is our breakpoint
            // Step over the breakpoint instruction
            regs.rip = addr;

            // Restore original byte temporarily
            let original = lock.original_bytes[0];
            write_memory_byte(addr, original);

            // Single step
            regs.rflags |= 0x100; // Set trap flag

            // Re-install breakpoint
            write_memory_byte(addr, 0xCC);

            return true;
        }
    }

    // Not our breakpoint, might be a debug exception
    false
}

/// Read memory bytes safely
fn read_memory_bytes(addr: u64) -> [u8; 8] {
    let mut bytes = [0u8; 8];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = read_memory_byte(addr + i as u64);
    }
    bytes
}

/// Read a single byte from memory
fn read_memory_byte(addr: u64) -> u8 {
    // In actual implementation, would safely read from memory
    // For now, use volatile read
    if addr < 0x1000 {
        return 0;
    }
    unsafe { core::ptr::read_volatile(addr as *const u8) }
}

/// Write a single byte to memory
fn write_memory_byte(addr: u64, byte: u8) {
    // In actual implementation, would safely write to memory
    if addr < 0x1000 {
        return;
    }
    unsafe { core::ptr::write_volatile(addr as *mut u8, byte) };
}
