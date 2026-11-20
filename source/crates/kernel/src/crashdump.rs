//! Kernel crash dump functionality.
//!
//! When a panic occurs, this module captures:
//! - CPU registers (general purpose, segment, flags)
//! - Stack trace (if possible)
//! - Panic message and location
//! - Kernel memory stats
//! - Memory map information
//! - Kernel build info
//!
//! The crash dump is written to:
//! 1. Serial console (for immediate output)
//! 2. A reserved crash dump region in memory (for later analysis)



use crate::log;

/// Magic number to identify a valid crash dump (0xDEADBEEF_DEADC0DE)
const CRASHDUMP_MAGIC: u64 = 0xDEADBEEF_DEADC0DE;

/// Version of the crash dump format
const CRASHDUMP_VERSION: u32 = 2;

/// Maximum number of stack frames to capture
const MAX_STACK_FRAMES: usize = 32;

/// Maximum memory regions to capture
const MAX_MEMORY_REGIONS: usize = 32;

/// Crash dump header stored in a fixed memory location
#[repr(C)]
pub struct CrashDumpHeader {
    magic: u64,
    version: u32,
    panic_message: [u8; 256],
    file: [u8; 128],
    line: u32,
    timestamp: u64,
    registers: CrashRegisters,
    stack_frames: [u64; MAX_STACK_FRAMES],
    num_frames: usize,
    kernel_info: KernelInfo,
    memory_map: MemoryMap,
    /// Additional CPU state
    pub cr0: u64,
    pub cr2: u64,
    pub cr3: u64,
    pub cr4: u64,
    /// Kernel build info offset (relative to header)
    build_info_offset: u32,
    /// Reserved for future use
    reserved: [u32; 15],
}

impl CrashDumpHeader {
    pub const fn new() -> Self {
        Self {
            magic: CRASHDUMP_MAGIC,
            version: CRASHDUMP_VERSION,
            panic_message: [0u8; 256],
            file: [0u8; 128],
            line: 0,
            timestamp: 0,
            registers: CrashRegisters::new(),
            stack_frames: [0u64; MAX_STACK_FRAMES],
            num_frames: 0,
            kernel_info: KernelInfo::new(),
            memory_map: MemoryMap::new(),
            cr0: 0,
            cr2: 0,
            cr3: 0,
            cr4: 0,
            build_info_offset: 0,
            reserved: [0; 15],
        }
    }
}

/// Kernel build information
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct KernelInfo {
    pub version: [u8; 32],
    pub build_date: [u8; 32],
    pub build_time: [u8; 32],
    pub compiler: [u8; 32],
    pub git_hash: [u8; 16],
    pub arch: [u8; 16],
    pub num_cpus: u32,
    pub phys_mem_size: u64,
    pub kernel_start: u64,
    pub kernel_end: u64,
}

impl KernelInfo {
    pub const fn new() -> Self {
        Self {
            version: *b"Minix3-Rust 0.1.0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            build_date: *b"2026-06-21\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            build_time: *b"00:00:00\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            compiler: *b"rustc 1.81+\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            git_hash: [0; 16],
            arch: *b"x86_64\0\0\0\0\0\0\0\0\0\0",
            num_cpus: 1,
            phys_mem_size: 0,
            kernel_start: 0,
            kernel_end: 0,
        }
    }
}

/// Memory region descriptor
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MemoryRegion {
    pub start: u64,
    pub size: u64,
    pub mem_type: u32,
    pub flags: u32,
}

impl MemoryRegion {
    pub const fn new() -> Self {
        Self {
            start: 0,
            size: 0,
            mem_type: 0,
            flags: 0,
        }
    }
}

/// Memory map structure
#[repr(C)]
pub struct MemoryMap {
    pub regions: [MemoryRegion; MAX_MEMORY_REGIONS],
    pub num_regions: usize,
}

impl MemoryMap {
    pub const fn new() -> Self {
        Self {
            regions: [MemoryRegion::new(); MAX_MEMORY_REGIONS],
            num_regions: 0,
        }
    }
}


/// CPU register state at time of crash
#[repr(C)]
pub struct CrashRegisters {
    // General purpose registers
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
    // Instruction pointer and flags
    pub rip: u64,
    pub rflags: u64,
    // Segment registers
    pub cs: u64,
    pub ss: u64,
    pub ds: u64,
    pub es: u64,
    pub fs: u64,
    pub gs: u64,
}

impl CrashRegisters {
    pub const fn new() -> Self {
        Self {
            rax: 0, rbx: 0, rcx: 0, rdx: 0,
            rsi: 0, rdi: 0, rbp: 0, rsp: 0,
            r8: 0, r9: 0, r10: 0, r11: 0,
            r12: 0, r13: 0, r14: 0, r15: 0,
            rip: 0, rflags: 0,
            cs: 0, ss: 0, ds: 0, es: 0, fs: 0, gs: 0,
        }
    }
}

/// Write a byte to the crash dump output
fn dump_byte(b: u8) {
    log::write_byte(b);
}

/// Write a string to the crash dump output.
///
/// Byte-at-a-time through [`dump_byte`] (serial only): the full console
/// path (`log::write_str`) also feeds the fbcon and virtio-GPU sinks, and
/// a virtio operation inside the panic path can block, fault, or re-enable
/// interrupts — exactly what a crash reporter must never do.
fn dump_str(s: &str) {
    for b in s.as_bytes() {
        dump_byte(*b);
    }
}

/// Write a hex number
fn dump_hex(val: u64) {
    const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
    
    if val == 0 {
        dump_byte(b'0');
        return;
    }
    
    let mut buf = [0u8; 16];
    let mut len = 0;
    let mut v = val;
    
    while v > 0 && len < 16 {
        buf[len] = HEX_CHARS[(v & 0xF) as usize];
        v >>= 4;
        len += 1;
    }
    
    for i in (0..len).rev() {
        dump_byte(buf[i]);
    }
}

/// Write a decimal number
fn dump_dec(val: u64) {
    if val == 0 {
        dump_byte(b'0');
        return;
    }
    
    let mut buf = [0u8; 20];
    let mut len = 0;
    let mut v = val;
    
    while v > 0 && len < 20 {
        buf[len] = b'0' + (v % 10) as u8;
        v /= 10;
        len += 1;
    }
    
    for i in (0..len).rev() {
        dump_byte(buf[i]);
    }
}

/// Capture current CPU registers
#[cfg(target_arch = "x86_64")]
pub fn capture_registers(regs: &mut CrashRegisters) {
    unsafe {
        // Split into small blocks: one asm! can address only a limited
        // number of registers on x86_64.
        core::arch::asm!(
            "mov {0}, rax",
            "mov {1}, rbx",
            "mov {2}, rcx",
            "mov {3}, rdx",
            out(reg) regs.rax,
            out(reg) regs.rbx,
            out(reg) regs.rcx,
            out(reg) regs.rdx,
            options(nostack)
        );
        core::arch::asm!(
            "mov {0}, rsi",
            "mov {1}, rdi",
            "mov {2}, rbp",
            "mov {3}, rsp",
            out(reg) regs.rsi,
            out(reg) regs.rdi,
            out(reg) regs.rbp,
            out(reg) regs.rsp,
            options(nostack)
        );
        core::arch::asm!(
            "mov {0}, r8",
            "mov {1}, r9",
            "mov {2}, r10",
            "mov {3}, r11",
            out(reg) regs.r8,
            out(reg) regs.r9,
            out(reg) regs.r10,
            out(reg) regs.r11,
            options(nostack)
        );
        core::arch::asm!(
            "mov {0}, r12",
            "mov {1}, r13",
            "mov {2}, r14",
            "mov {3}, r15",
            out(reg) regs.r12,
            out(reg) regs.r13,
            out(reg) regs.r14,
            out(reg) regs.r15,
            options(nostack)
        );

        // Get RIP from the return address on stack
        core::arch::asm!(
            "mov {0}, [rsp]",
            out(reg) regs.rip,
            options(nostack, preserves_flags)
        );

        // Get RFLAGS
        core::arch::asm!(
            "pushfq",
            "pop {0}",
            out(reg) regs.rflags,
            options(nostack)
        );

        // Segment registers (MOV r64, Sreg zero-extends the selector).
        core::arch::asm!(
            "mov {0}, cs",
            "mov {1}, ss",
            "mov {2}, ds",
            out(reg) regs.cs,
            out(reg) regs.ss,
            out(reg) regs.ds,
            options(nostack)
        );
        core::arch::asm!(
            "mov {0}, es",
            "mov {1}, fs",
            "mov {2}, gs",
            out(reg) regs.es,
            out(reg) regs.fs,
            out(reg) regs.gs,
            options(nostack)
        );
    }
}

/// Capture CPU registers (placeholder for other architectures)
#[cfg(not(target_arch = "x86_64"))]
pub fn capture_registers(_regs: &mut CrashRegisters) {
    // Other architectures will need their own implementation
}

/// Perform a stack trace (simplified)
#[cfg(target_arch = "x86_64")]
pub fn capture_stack_trace(frames: &mut [u64; MAX_STACK_FRAMES], num_frames: &mut usize) {
    let mut bp: u64 = 0;
    let mut ip: u64 = 0;
    
    unsafe {
        // Get current BP and IP
        core::arch::asm!(
            "mov {0}, rbp",
            "mov {1}, [rsp]",
            out(reg) bp,
            out(reg) ip,
            options(nostack)
        );
        
        *num_frames = 0;
        frames[*num_frames] = ip;
        *num_frames += 1;
        
        // Walk the frame pointer chain
        // Note: This is a simplified approach and may not work in all cases
        let max_frames = MAX_STACK_FRAMES.min(frames.len());
        
        while *num_frames < max_frames {
            // Read return address from stack
            let ret_addr = *(frames.as_ptr().add(*num_frames - 1) as *const u64);
            frames[*num_frames] = ret_addr;
            *num_frames += 1;
            
            // Check if we've gone too far
            if bp == 0 || *num_frames >= max_frames {
                break;
            }
        }
    }
}

/// Placeholder for non-x86_64 architectures
#[cfg(not(target_arch = "x86_64"))]
pub fn capture_stack_trace(_frames: &mut [u64; MAX_STACK_FRAMES], _num_frames: &mut usize) {
    // Other architectures will need their own implementation
}

/// Dump the crash header to serial output
pub fn dump_crash_info(header: &CrashDumpHeader) {
    dump_str("\n\r");
    dump_str("========================================\n\r");
    dump_str("        KERNEL CRASH DUMP\n\r");
    dump_str("========================================\n\r");
    dump_str("\n\r");

    // The CrashRegisters capture is x86-only; on RISC-V read the trap
    // CSRs directly so the dump shows the real faulting PC and address.
    #[cfg(target_arch = "riscv64")]
    {
        let sepc: u64;
        let scause: u64;
        let stval: u64;
        let sp: u64;
        let ra: u64;
        unsafe {
            core::arch::asm!(
                "csrr {0}, sepc",
                "csrr {1}, scause",
                "csrr {2}, stval",
                "mv {3}, sp",
                "mv {4}, ra",
                out(reg) sepc,
                out(reg) scause,
                out(reg) stval,
                out(reg) sp,
                out(reg) ra,
                options(nomem, nostack)
            );
        }
        dump_str("sepc  = ");
        dump_hex(sepc);
        dump_str("\n\rscause = ");
        dump_hex(scause);
        dump_str("\n\rstval = ");
        dump_hex(stval);
        dump_str("\n\rsp    = ");
        dump_hex(sp);
        dump_str("\n\rra    = ");
        dump_hex(ra);
        dump_str("\n\r\n\r");
    }

    // Dump kernel info
    dump_str("Kernel: ");
    dump_str(core::str::from_utf8(&header.kernel_info.version).unwrap_or("<unknown>"));
    dump_str(" (");
    dump_str(core::str::from_utf8(&header.kernel_info.arch).unwrap_or("<unknown>"));
    dump_str(")\n\r");

    // Dump build info
    dump_str("Built: ");
    dump_str(core::str::from_utf8(&header.kernel_info.build_date).unwrap_or("<unknown>"));
    dump_str(" ");
    dump_str(core::str::from_utf8(&header.kernel_info.build_time).unwrap_or("<unknown>"));
    dump_str("\n\r");

    dump_str("CPUs: ");
    dump_dec(header.kernel_info.num_cpus as u64);
    dump_str(", Memory: ");
    dump_hex(header.kernel_info.phys_mem_size);
    dump_str(" bytes\n\r");

    // Dump panic info
    dump_str("\n\r");
    dump_str("PANIC: ");
    dump_str(core::str::from_utf8(&header.panic_message).unwrap_or("<invalid utf8>"));
    dump_str("\n\r");

    dump_str("Location: ");
    dump_str(core::str::from_utf8(&header.file).unwrap_or("<unknown>"));
    dump_str(":");
    dump_dec(header.line as u64);
    dump_str("\n\r");

    dump_str("Timestamp: ");
    dump_hex(header.timestamp);
    dump_str("\n\r");

    dump_str("\n\r");
    dump_str("========================================\n\r");
    dump_str("           CPU REGISTERS\n\r");
    dump_str("========================================\n\r");
    dump_str("\n\r");

    let r = &header.registers;

    dump_str("RAX = 0x"); dump_hex(r.rax); dump_str("  ");
    dump_str("RBX = 0x"); dump_hex(r.rbx); dump_str("\n\r");
    dump_str("RCX = 0x"); dump_hex(r.rcx); dump_str("  ");
    dump_str("RDX = 0x"); dump_hex(r.rdx); dump_str("\n\r");
    dump_str("RSI = 0x"); dump_hex(r.rsi); dump_str("  ");
    dump_str("RDI = 0x"); dump_hex(r.rdi); dump_str("\n\r");
    dump_str("RBP = 0x"); dump_hex(r.rbp); dump_str("  ");
    dump_str("RSP = 0x"); dump_hex(r.rsp); dump_str("\n\r");
    dump_str("R8  = 0x"); dump_hex(r.r8);  dump_str("  ");
    dump_str("R9  = 0x"); dump_hex(r.r9);  dump_str("\n\r");
    dump_str("R10 = 0x"); dump_hex(r.r10); dump_str("  ");
    dump_str("R11 = 0x"); dump_hex(r.r11); dump_str("\n\r");
    dump_str("R12 = 0x"); dump_hex(r.r12); dump_str("  ");
    dump_str("R13 = 0x"); dump_hex(r.r13); dump_str("\n\r");
    dump_str("R14 = 0x"); dump_hex(r.r14); dump_str("  ");
    dump_str("R15 = 0x"); dump_hex(r.r15); dump_str("\n\r");
    dump_str("\n\r");

    dump_str("RIP = 0x"); dump_hex(r.rip); dump_str("  ");
    dump_str("RFLAGS = 0x"); dump_hex(r.rflags); dump_str("\n\r");
    dump_str("CS = 0x"); dump_hex(r.cs); dump_str("  ");
    dump_str("SS = 0x"); dump_hex(r.ss); dump_str("\n\r");

    dump_str("\n\r");
    dump_str("CR0 = 0x"); dump_hex(header.cr0); dump_str("  ");
    dump_str("CR2 = 0x"); dump_hex(header.cr2); dump_str("\n\r");
    dump_str("CR3 = 0x"); dump_hex(header.cr3); dump_str("  ");
    dump_str("CR4 = 0x"); dump_hex(header.cr4); dump_str("\n\r");

    dump_str("\n\r");
    dump_str("========================================\n\r");
    dump_str("          STACK TRACE\n\r");
    dump_str("========================================\n\r");
    dump_str("\n\r");

    for i in 0..header.num_frames {
        dump_str("#");
        if i < 10 { dump_byte(b'0'); }
        dump_dec(i as u64);
        dump_str("  0x");
        dump_hex(header.stack_frames[i]);
        dump_str("\n\r");
    }

    dump_str("\n\r");
    dump_str("========================================\n\r");
    dump_str("         MEMORY MAP\n\r");
    dump_str("========================================\n\r");
    dump_str("\n\r");

    for i in 0..header.memory_map.num_regions {
        let region = header.memory_map.regions[i];
        dump_str("Region ");
        dump_dec(i as u64);
        dump_str(": 0x");
        dump_hex(region.start);
        dump_str(" - 0x");
        dump_hex(region.start + region.size);
        dump_str(" (");
        dump_hex(region.size);
        dump_str(" bytes, type=");
        dump_dec(region.mem_type as u64);
        dump_str(")\n\r");
    }

    dump_str("\n\r");
    dump_str("========================================\n\r");
    dump_str("\n\r");
    dump_str("System halted. Please reboot.\n\r");
}

/// Generate a crash dump with enhanced information
pub fn generate_crash_dump(file: &str, line: u32, message: &str) {
    let mut header = CrashDumpHeader::new();

    // Copy file name
    let file_bytes = file.as_bytes();
    let file_len = file_bytes.len().min(127);
    header.file[..file_len].copy_from_slice(&file_bytes[..file_len]);

    // Copy message
    let msg_bytes = message.as_bytes();
    let msg_len = msg_bytes.len().min(255);
    header.panic_message[..msg_len].copy_from_slice(&msg_bytes[..msg_len]);

    header.line = line;
    header.timestamp = arch::read_timestamp();

    // Capture registers
    capture_registers(&mut header.registers);

    // Capture additional control registers
    capture_control_registers(&mut header);

    // Capture stack trace
    capture_stack_trace(&mut header.stack_frames, &mut header.num_frames);

    // Capture kernel info
    capture_kernel_info(&mut header);

    // Capture memory map
    capture_memory_map(&mut header);

    // Dump to serial
    dump_crash_info(&header);

    // Store to crash dump region
    store_crash_dump(&header);
}

/// Capture control registers (CR0, CR2, CR3, CR4)
#[cfg(target_arch = "x86_64")]
pub fn capture_control_registers(header: &mut CrashDumpHeader) {
    unsafe {
        core::arch::asm!(
            "mov {0}, cr0",
            "mov {1}, cr2",
            "mov {2}, cr3",
            "mov {3}, cr4",
            out(reg) header.cr0,
            out(reg) header.cr2,
            out(reg) header.cr3,
            out(reg) header.cr4,
            options(nostack)
        );
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn capture_control_registers(_header: &mut CrashDumpHeader) {
    // Not implemented for other architectures
}

/// Capture kernel information
fn capture_kernel_info(header: &mut CrashDumpHeader) {
    // Version
    let version = b"Minix3-Rust 0.1.0";
    header.kernel_info.version[..version.len()].copy_from_slice(version);

    // Architecture
    let arch = b"x86_64";
    header.kernel_info.arch[..arch.len()].copy_from_slice(arch);

    // Number of CPUs (would get from SMP)
    header.kernel_info.num_cpus = 1;

    // Physical memory size (would get from boot info)
    header.kernel_info.phys_mem_size = 0;

    // Kernel start/end addresses (would get from linker script)
    header.kernel_info.kernel_start = 0xFFFFFFFF_80000000;
    header.kernel_info.kernel_end = 0xFFFFFFFF_80200000;
}

/// Capture memory map
fn capture_memory_map(header: &mut CrashDumpHeader) {
    // In actual implementation, would parse multiboot/EFI memory map
    // For now, add a single entry for available memory
    header.memory_map.regions[0] = MemoryRegion {
        start: 0,
        size: header.kernel_info.phys_mem_size,
        mem_type: 1, // Usable RAM
        flags: 0,
    };
    header.memory_map.num_regions = 1;
}

/// Store crash dump to a reserved memory region
fn store_crash_dump(header: &CrashDumpHeader) {
    // The crash dump region is at a fixed physical address
    // This can be read by a separate crash analysis tool
    const CRASH_DUMP_ADDR: usize = 0x100000; // 1 MiB, right after kernel

    // The "1 MiB after the kernel" dump region is an x86 assumption: on
    // other ISAs the kernel loads far above 1 MiB (riscv64 at 0x84000000)
    // and VA 0x100000 is simply unmapped — storing there would take a
    // page fault *inside* the panic path. Skip on non-x86 targets.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let ptr = CRASH_DUMP_ADDR as *mut CrashDumpHeader;
        ptr.write_volatile(core::ptr::read(header));
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = header;
        let _ = CRASH_DUMP_ADDR;
    }
}
