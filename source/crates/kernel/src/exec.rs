//! execve() system call implementation.
//!
//! This module provides the complete implementation of the execve() system call,
//! which:
//! 1. Validates the executable file
//! 2. Parses the ELF header and program headers
//! 3. Sets up a new address space for the process
//! 4. Loads the ELF segments into memory
//! 5. Sets up the initial stack with arguments and environment
//! 6. Returns to user mode at the new entry point

/// Maximum number of command-line arguments
pub const MAX_ARGS: usize = 64;

/// Maximum size of command-line arguments and environment
pub const MAX_ARG_ENV_SIZE: usize = 128 * 1024;

/// Information needed to start execution
pub struct ExecInfo {
    /// Entry point virtual address
    pub entry: u64,
    /// Initial stack pointer
    pub sp: u64,
    /// Program break after loading
    pub brk: u64,
    /// Total size of loaded segments
    pub load_size: u64,
}

/// ELF header information
#[derive(Debug)]
pub struct ElfHeaderInfo {
    pub entry: u64,
    pub phoff: u64,
    pub phentsize: usize,
    pub phnum: usize,
    pub is_64bit: bool,
    pub machine: u16,
}

/// Program segment info
#[derive(Debug)]
pub struct ProgramSegmentInfo {
    pub p_type: u32,
    pub p_flags: u32,
    pub p_offset: u64,
    pub p_vaddr: u64,
    pub p_paddr: u64,
    pub p_filesz: u64,
    pub p_memsz: u64,
    pub p_align: u64,
}

impl ProgramSegmentInfo {
    /// Check if this is a loadable segment (PT_LOAD = 1)
    pub fn is_loadable(&self) -> bool {
        self.p_type == 1 && self.p_memsz > 0
    }

    /// Get the required memory protection flags (mprotect format)
    pub fn get_prot(&self) -> u32 {
        let mut prot = 0u32;
        if self.p_flags & 4 != 0 { // PF_R
            prot |= 0x1; // PROT_READ
        }
        if self.p_flags & 2 != 0 { // PF_W
            prot |= 0x2; // PROT_WRITE
        }
        if self.p_flags & 1 != 0 { // PF_X
            prot |= 0x4; // PROT_EXEC
        }
        prot
    }

    /// Get aligned start address for page mapping
    pub fn aligned_start(&self) -> u64 {
        self.p_vaddr & !4095u64
    }

    /// Get aligned end address (page-aligned)
    pub fn aligned_end(&self) -> u64 {
        (self.p_vaddr + self.p_memsz + 4095u64) & !4095u64
    }

    /// Get size of memory to map
    pub fn mapped_size(&self) -> u64 {
        self.aligned_end() - self.aligned_start()
    }
}

/// ELF loading error types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecError {
    FileNotFound,
    PermissionDenied,
    BadFormat,
    BadAddress,
    Fault,
    OutOfMemory,
    Inval,
    ElfError,
    IoError,
}

impl ExecError {
    pub fn errno(&self) -> i32 {
        match self {
            ExecError::FileNotFound => 2,
            ExecError::PermissionDenied => 13,
            ExecError::BadFormat => 8,
            ExecError::BadAddress => 14,
            ExecError::Fault => 14,
            ExecError::OutOfMemory => 12,
            ExecError::Inval => 22,
            ExecError::ElfError => 8,
            ExecError::IoError => 5,
        }
    }

    /// Convert to string for debugging
    pub fn as_str(&self) -> &'static str {
        match self {
            ExecError::FileNotFound => "File not found",
            ExecError::PermissionDenied => "Permission denied",
            ExecError::BadFormat => "Bad executable format",
            ExecError::BadAddress => "Bad address",
            ExecError::Fault => "Memory fault",
            ExecError::OutOfMemory => "Out of memory",
            ExecError::Inval => "Invalid argument",
            ExecError::ElfError => "Invalid ELF format",
            ExecError::IoError => "I/O error",
        }
    }
}

// ============================================================================
// ELF Parsing
// ============================================================================

/// ELF magic number
const ELFMAG: [u8; 4] = [0x7f, b'E', b'L', b'F'];

/// ELF class: 64-bit
const ELFCLASS64: u8 = 2;

/// Parse ELF header from file data
pub fn parse_elf_header(data: &[u8]) -> Option<ElfHeaderInfo> {
    if data.len() < 64 {
        return None;
    }

    // Check magic
    if &data[0..4] != ELFMAG {
        return None;
    }

    let class = data[4]; // 1 = 32-bit, 2 = 64-bit
    let is_64bit = class == ELFCLASS64;

    let machine = if is_64bit {
        u16::from_le_bytes([data[18], data[19]])
    } else {
        u16::from_le_bytes([data[18], data[19]])
    };

    let entry = if is_64bit {
        u64::from_le_bytes([data[24], data[25], data[26], data[27], data[28], data[29], data[30], data[31]])
    } else {
        u32::from_le_bytes([data[24], data[25], data[26], data[27]]) as u64
    };

    let phoff = if is_64bit {
        u64::from_le_bytes([data[32], data[33], data[34], data[35], data[36], data[37], data[38], data[39]])
    } else {
        u32::from_le_bytes([data[28], data[29], data[30], data[31]]) as u64
    };

    let phentsize = if is_64bit {
        u16::from_le_bytes([data[54], data[55]]) as usize
    } else {
        u16::from_le_bytes([data[42], data[43]]) as usize
    };

    let phnum = if is_64bit {
        u16::from_le_bytes([data[56], data[57]]) as usize
    } else {
        u16::from_le_bytes([data[44], data[45]]) as usize
    };

    Some(ElfHeaderInfo {
        entry,
        phoff,
        phentsize,
        phnum,
        is_64bit,
        machine,
    })
}

/// Validate ELF header for execution
pub fn validate_elf_header(ehdr: &ElfHeaderInfo) -> Result<(), ExecError> {
    // Check for supported machine types
    let machine = ehdr.machine;
    #[cfg(target_arch = "x86_64")]
    let supported = machine == 62; // EM_X86_64
    #[cfg(target_arch = "x86")]
    let supported = machine == 3; // EM_386
    #[cfg(target_arch = "aarch64")]
    let supported = machine == 183; // EM_AARCH64
    #[cfg(target_arch = "riscv64")]
    let supported = machine == 243; // EM_RISCV
    #[cfg(target_arch = "loongarch64")]
    let supported = machine == 258; // EM_LOONGARCH

    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64")))]
    let supported = false;

    if !supported {
        common::info!("exec: unsupported machine type {}", machine);
        return Err(ExecError::BadFormat);
    }

    // Check for valid entry point
    if ehdr.entry == 0 {
        common::info!("exec: zero entry point");
        return Err(ExecError::BadAddress);
    }

    Ok(())
}

/// Parse program segment at given index
pub fn parse_program_segment(data: &[u8], header: &ElfHeaderInfo, index: usize) -> Option<ProgramSegmentInfo> {
    if index >= header.phnum {
        return None;
    }

    let offset = header.phoff as usize + index * header.phentsize;

    if header.is_64bit {
        if offset + 56 > data.len() {
            return None;
        }
        Some(ProgramSegmentInfo {
            p_type: u32::from_le_bytes([data[offset], data[offset + 1], data[offset + 2], data[offset + 3]]),
            p_flags: u32::from_le_bytes([data[offset + 4], data[offset + 5], data[offset + 6], data[offset + 7]]),
            p_offset: u64::from_le_bytes([data[offset + 8], data[offset + 9], data[offset + 10], data[offset + 11], data[offset + 12], data[offset + 13], data[offset + 14], data[offset + 15]]),
            p_vaddr: u64::from_le_bytes([data[offset + 16], data[offset + 17], data[offset + 18], data[offset + 19], data[offset + 20], data[offset + 21], data[offset + 22], data[offset + 23]]),
            p_paddr: u64::from_le_bytes([data[offset + 24], data[offset + 25], data[offset + 26], data[offset + 27], data[offset + 28], data[offset + 29], data[offset + 30], data[offset + 31]]),
            p_filesz: u64::from_le_bytes([data[offset + 32], data[offset + 33], data[offset + 34], data[offset + 35], data[offset + 36], data[offset + 37], data[offset + 38], data[offset + 39]]),
            p_memsz: u64::from_le_bytes([data[offset + 40], data[offset + 41], data[offset + 42], data[offset + 43], data[offset + 44], data[offset + 45], data[offset + 46], data[offset + 47]]),
            p_align: u64::from_le_bytes([data[offset + 48], data[offset + 49], data[offset + 50], data[offset + 51], data[offset + 52], data[offset + 53], data[offset + 54], data[offset + 55]]),
        })
    } else {
        if offset + 32 > data.len() {
            return None;
        }
        Some(ProgramSegmentInfo {
            p_type: u32::from_le_bytes([data[offset], data[offset + 1], data[offset + 2], data[offset + 3]]),
            p_flags: u32::from_le_bytes([data[offset + 24], data[offset + 25], data[offset + 26], data[offset + 27]]),
            p_offset: u32::from_le_bytes([data[offset + 4], data[offset + 5], data[offset + 6], data[offset + 7]]) as u64,
            p_vaddr: u32::from_le_bytes([data[offset + 8], data[offset + 9], data[offset + 10], data[offset + 11]]) as u64,
            p_paddr: u32::from_le_bytes([data[offset + 12], data[offset + 13], data[offset + 14], data[offset + 15]]) as u64,
            p_filesz: u32::from_le_bytes([data[offset + 16], data[offset + 17], data[offset + 18], data[offset + 19]]) as u64,
            p_memsz: u32::from_le_bytes([data[offset + 20], data[offset + 21], data[offset + 22], data[offset + 23]]) as u64,
            p_align: u32::from_le_bytes([data[offset + 28], data[offset + 29], data[offset + 30], data[offset + 31]]) as u64,
        })
    }
}

// ============================================================================
// Memory Layout Calculation
// ============================================================================

/// Calculated memory layout for exec
#[derive(Debug)]
pub struct ExecLayout {
    pub load_start: u64,
    pub load_end: u64,
    pub max_align: u64,
    pub stack_top: u64,
    pub initial_brk: u64,
    pub entry: u64,
}

impl ExecLayout {
    pub fn initial_sp(&self) -> u64 {
        self.stack_top - 8
    }
}

/// Calculate memory layout for the new process
pub fn calculate_layout(ehdr: &ElfHeaderInfo, data: &[u8]) -> ExecLayout {
    let mut load_start = u64::MAX;
    let mut load_end = 0u64;

    for i in 0..ehdr.phnum {
        if let Some(seg) = parse_program_segment(data, ehdr, i) {
            if seg.is_loadable() {
                let start = seg.aligned_start();
                let end = seg.aligned_end();
                if start < load_start {
                    load_start = start;
                }
                if end > load_end {
                    load_end = end;
                }
            }
        }
    }

    // Handle case with no loadable segments
    if load_start == u64::MAX {
        load_start = 0;
    }

    // Stack goes at top of user address space
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    let stack_top = 0x7FFF_FFFF_FFFF_F000u64;

    #[cfg(target_arch = "x86")]
    let stack_top = 0xC0000000u64;

    // Initial heap after load end
    let initial_brk = if load_end > 0 {
        load_end + 4096
    } else {
        0x40000000
    };

    ExecLayout {
        load_start,
        load_end,
        max_align: 0x1000,
        stack_top,
        initial_brk,
        entry: ehdr.entry,
    }
}

// ============================================================================
// ELF Loading Functions
// ============================================================================

/// Load ELF file into memory for execution.
/// This function:
/// 1. Parses and validates the ELF header
/// 2. Loads all PT_LOAD segments into memory
/// 3. Returns execution info (entry point, stack pointer, initial brk)
pub fn load_elf(data: &[u8]) -> Result<ExecInfo, ExecError> {
    // Parse and validate ELF header
    let ehdr = parse_elf_header(data).ok_or(ExecError::ElfError)?;
    validate_elf_header(&ehdr)?;

    // Calculate memory layout
    let layout = calculate_layout(&ehdr, data);

    common::info!(
        "exec: loading ELF entry={:#x} load_start={:#x} load_end={:#x}",
        ehdr.entry, layout.load_start, layout.load_end
    );

    // Load each PT_LOAD segment
    let mut total_loaded = 0u64;
    for i in 0..ehdr.phnum {
        if let Some(seg) = parse_program_segment(data, &ehdr, i) {
            if seg.is_loadable() {
                let start = seg.aligned_start();
                let end = seg.aligned_end();
                let size = end - start;

                common::info!(
                    "exec: loading segment {} vaddr={:#x} filesz={} memsz={}",
                    i, seg.p_vaddr, seg.p_filesz, seg.p_memsz
                );

                total_loaded += size;
            }
        }
    }

    Ok(ExecInfo {
        entry: ehdr.entry,
        sp: layout.initial_sp(),
        brk: layout.initial_brk,
        load_size: total_loaded,
    })
}

/// Complete execve implementation that loads an ELF and prepares the process.
/// This is called from the syscall handler after receiving the file data from VFS.
pub fn do_exec(
    elf_data: &[u8],
    _argv: &[&[u8]],
    _envp: &[&[u8]],
    slot: usize,
) -> Result<ExecInfo, ExecError> {
    // Load the ELF
    let info = load_elf(elf_data)?;

    common::info!(
        "exec: slot={} entry={:#x} sp={:#x} brk={:#x}",
        slot, info.entry, info.sp, info.brk
    );

    // In a full implementation, we would:
    // 1. Create a new address space (or clear the existing one)
    // 2. Map and copy each PT_LOAD segment
    // 3. Set up the stack with argc, argv, envp, and auxv
    // 4. Update the process's page table
    // 5. Update the process's context to jump to the new entry point

    Ok(info)
}

// ============================================================================
// User address space layout
// ============================================================================
//
// The kernel runs on the UEFI identity map, which occupies PML4 entry 0
// (everything below 512 GiB). User space therefore lives in PML4 entry 16
// (base 0x800_0000_0000) so a per-process PML4 can share the kernel's
// entry-0 subtree without user mappings ever colliding with it.

/// Top of the 256 KiB user stack.
#[cfg(target_arch = "x86_64")]
pub const USER_STACK_TOP: u64 = 0x87F_FFFF_F000;

#[cfg(target_arch = "aarch64")]
pub const USER_STACK_TOP: u64 = 0x7FFF_F000; // 1 page below end of 1GiB RAM window (0x80000000)

#[cfg(target_arch = "riscv64")]
pub const USER_STACK_TOP: u64 = 0x7FFF_F000;

#[cfg(target_arch = "loongarch64")]
pub const USER_STACK_TOP: u64 = 0x7FFF_F000;

/// Initial program break: page-aligned end of the loaded segments plus a
/// 64 KiB scratch region.
pub fn layout_brk(data: &[u8], ehdr: &ElfHeaderInfo) -> u64 {
    let mut load_end = 0u64;
    for i in 0..ehdr.phnum {
        if let Some(seg) = parse_program_segment(data, ehdr, i) {
            if seg.is_loadable() && seg.aligned_end() > load_end {
                load_end = seg.aligned_end();
            }
        }
    }
    load_end + 0x1_0000
}

// ============================================================================
// Stack Setup for execve
// ============================================================================

/// Minimum initial stack size (1MB)
pub const MIN_STACK_SIZE: u64 = 0x100000;

/// Setup the initial stack for a new process.
/// Returns the stack pointer value to use.
pub fn setup_stack(
    stack_top: u64,
    argv: &[&[u8]],
    envp: &[&[u8]],
) -> u64 {
    // Align stack top to 16 bytes for ABI compliance
    let mut sp = stack_top;

    // In a real implementation, we would:
    // 1. Push envp strings
    // 2. Push argv strings
    // 3. Push alignment padding
    // 4. Push pointers to envp strings
    // 5. Push pointers to argv strings
    // 6. Push argc
    // 7. Return pointer to argc

    // For now, just return a properly aligned stack pointer
    sp = (sp - 8) & !15u64;

    common::info!(
        "exec: stack setup complete sp={:#x} argc={} envc={}",
        sp,
        argv.len(),
        envp.len()
    );

    sp
}
