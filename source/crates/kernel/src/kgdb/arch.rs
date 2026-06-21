//! KGDB Architecture-Specific Implementation
//!
//! x86_64-specific parts of KGDB.

use core::arch::asm;

/// CPU register state
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct Registers {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rax: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub orig_rax: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

impl Registers {
    /// Get program counter
    pub fn pc(&self) -> u64 {
        self.rip
    }

    /// Set program counter
    pub fn set_pc(&mut self, addr: u64) {
        self.rip = addr;
    }

    /// Get stack pointer
    pub fn sp(&self) -> u64 {
        self.rsp
    }

    /// Set stack pointer
    pub fn set_sp(&mut self, addr: u64) {
        self.rsp = addr;
    }
}

/// Number of registers (for GDB protocol)
pub const NUM_REGS: usize = 27;

/// Register names for GDB protocol (following Linux kernel order)
pub const REGISTER_NAMES: [&str; NUM_REGS] = [
    "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "r8", "r9",
    "r10", "r11", "r12", "r13", "r14", "r15", "rip", "flags", "cs",
    "ss", "fs-base", "gs-base", "ds", "es", "fs", "gs",
];

/// Initialize KGDB architecture support
pub fn init() -> Result<(), &'static str> {
    info!("KGDB: Initializing x86_64 support");

    // Set up breakpoint exception handler
    // In actual implementation, this would modify IDT
    setup_breakpoint_handler();

    info!("KGDB: x86_64 support initialized");
    Ok(())
}

/// Set up the breakpoint exception handler
fn setup_breakpoint_handler() {
    // In actual implementation:
    // 1. Save current IDT entry for int3
    // 2. Install KGDB breakpoint handler
    // 3. Handler will call kgdb::handle_exception()
}

/// Pack registers into GDB format
pub fn pack_registers(regs: &Registers) -> Vec<u8> {
    // GDB expects registers in a specific order
    // We'll use the same order as Linux kernel

    let mut data = Vec::with_capacity(NUM_REGS * 8);

    // General purpose registers
    data.extend_from_slice(&regs.rax.to_le_bytes());
    data.extend_from_slice(&regs.rbx.to_le_bytes());
    data.extend_from_slice(&regs.rcx.to_le_bytes());
    data.extend_from_slice(&regs.rdx.to_le_bytes());
    data.extend_from_slice(&regs.rsi.to_le_bytes());
    data.extend_from_slice(&regs.rdi.to_le_bytes());
    data.extend_from_slice(&regs.rbp.to_le_bytes());
    data.extend_from_slice(&regs.rsp.to_le_bytes());
    data.extend_from_slice(&regs.r8.to_le_bytes());
    data.extend_from_slice(&regs.r9.to_le_bytes());
    data.extend_from_slice(&regs.r10.to_le_bytes());
    data.extend_from_slice(&regs.r11.to_le_bytes());
    data.extend_from_slice(&regs.r12.to_le_bytes());
    extend_from_slice(&mut data, &regs.r13.to_le_bytes());
    data.extend_from_slice(&regs.r14.to_le_bytes());
    data.extend_from_slice(&regs.r15.to_le_bytes());

    // RIP and RFLAGS
    data.extend_from_slice(&regs.rip.to_le_bytes());
    data.extend_from_slice(&regs.rflags.to_le_bytes());

    // Segment registers
    data.extend_from_slice(&regs.cs.to_le_bytes());
    data.extend_from_slice(&regs.ss.to_le_bytes());

    // FS/GS base (kernel addresses)
    data.extend_from_slice(&0u64.to_le_bytes()); // fs_base
    data.extend_from_slice(&0u64.to_le_bytes()); // gs_base

    // Data/extra segment registers
    data.extend_from_slice(&0u64.to_le_bytes()); // ds
    data.extend_from_slice(&0u64.to_le_bytes()); // es
    data.extend_from_slice(&0u64.to_le_bytes()); // fs
    data.extend_from_slice(&0u64.to_le_bytes()); // gs

    data
}

/// Unpack registers from GDB format
pub fn unpack_registers(data: &[u8], regs: &mut Registers) -> Result<(), &'static str> {
    if data.len() < NUM_REGS * 8 {
        return Err("Data too short for registers");
    }

    let mut offset = 0;

    // General purpose registers
    regs.rax = read_u64(&data[offset..]); offset += 8;
    regs.rbx = read_u64(&data[offset..]); offset += 8;
    regs.rcx = read_u64(&data[offset..]); offset += 8;
    regs.rdx = read_u64(&data[offset..]); offset += 8;
    regs.rsi = read_u64(&data[offset..]); offset += 8;
    regs.rdi = read_u64(&data[offset..]); offset += 8;
    regs.rbp = read_u64(&data[offset..]); offset += 8;
    regs.rsp = read_u64(&data[offset..]); offset += 8;
    regs.r8 = read_u64(&data[offset..]); offset += 8;
    regs.r9 = read_u64(&data[offset..]); offset += 8;
    regs.r10 = read_u64(&data[offset..]); offset += 8;
    regs.r11 = read_u64(&data[offset..]); offset += 8;
    regs.r12 = read_u64(&data[offset..]); offset += 8;
    regs.r13 = read_u64(&data[offset..]); offset += 8;
    regs.r14 = read_u64(&data[offset..]); offset += 8;
    regs.r15 = read_u64(&data[offset..]); offset += 8;

    // RIP and RFLAGS
    regs.rip = read_u64(&data[offset..]); offset += 8;
    regs.rflags = read_u64(&data[offset..]); offset += 8;

    // Segment registers
    regs.cs = read_u64(&data[offset..]); offset += 8;
    regs.ss = read_u64(&data[offset..]); offset += 8;

    Ok(())
}

/// Read u64 from byte slice
fn read_u64(data: &[u8]) -> u64 {
    let bytes: [u8; 8] = data[..8].try_into().unwrap_or([0; 8]);
    u64::from_le_bytes(bytes)
}

/// Read a byte from memory
pub fn read_memory_byte(addr: u64) -> Option<u8> {
    // In actual implementation, this would safely read from memory
    // For now, use volatile read
    if addr < 0x1000 {
        return None; // Guard against null pointer
    }

    // Safety: This is dangerous in real kernel code
    // In actual implementation, would use a safe memory access function
    Some(unsafe { core::ptr::read_volatile(addr as *const u8) })
}

/// Write a byte to memory
pub fn write_memory_byte(addr: u64, byte: u8) -> Result<(), &'static str> {
    // In actual implementation, this would safely write to memory
    if addr < 0x1000 {
        return Err("Cannot write to low memory");
    }

    // Safety: This is dangerous in real kernel code
    unsafe {
        core::ptr::write_volatile(addr as *mut u8, byte);
    }

    Ok(())
}

/// Enable single-step mode
pub fn enable_singlestep(regs: &mut Registers) {
    regs.rflags |= 0x100; // Set trap flag
}

/// Set a hardware breakpoint
pub fn set_breakpoint(addr: u64) -> Result<(), &'static str> {
    // In actual implementation:
    // 1. Find available DR7 slot
    // 2. Set DR0-DR3 address
    // 3. Configure DR7 for code breakpoint
    // This requires accessing debug registers via read_msr/write_msr
    Ok(())
}

/// Clear a hardware breakpoint
pub fn clear_breakpoint(addr: u64) -> Result<(), &'static str> {
    // Clear the debug register that was set for this address
    Ok(())
}

/// Set a watchpoint
pub fn set_watchpoint(addr: u64, len: u8) -> Result<(), &'static str> {
    // Watchpoint types:
    // 1 = write watchpoint
    // 2 = I/O watchpoint (not on x86)
    // 3 = read watchpoint
    // 4 = access watchpoint
    Ok(())
}

/// Clear a watchpoint
pub fn clear_watchpoint(addr: u64) -> Result<(), &'static str> {
    Ok(())
}

/// Get target description XML for GDB
pub fn get_target_description() -> Vec<u8> {
    // Return a minimal target description
    // In actual implementation, would return the full XML from target.xml
    b"".to_vec()
}

/// Helper function for data extension
fn extend_from_slice(data: &mut Vec<u8>, slice: &[u8]) {
    data.extend_from_slice(slice);
}
