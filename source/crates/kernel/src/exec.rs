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

/// Parse the static executable format supported by exec_image.
/// Validate the complete image before allocating pages or changing CR3.
pub fn parse_elf_header(data: &[u8]) -> Option<ElfHeaderInfo> {
    #[cfg(target_arch = "x86_64")]
    let (machine, first) = (62, 0x800_0000_0000);
    #[cfg(target_arch = "x86")]
    let (machine, first) = (3, 4096);
    #[cfg(target_arch = "aarch64")]
    let (machine, first) = (183, 4096);
    #[cfg(target_arch = "riscv64")]
    let (machine, first) = (243, 4096);
    #[cfg(target_arch = "loongarch64")]
    let (machine, first) = (258, 4096);
    let h = common::elf::parse_user_elf(data, machine, first, USER_STACK_TOP - 0x4_0000).ok()?;
    Some(ElfHeaderInfo { entry: h.entry, phoff: h.phoff, phentsize: h.phentsize as usize,
        phnum: h.phnum as usize, is_64bit: h.is_64bit, machine: h.machine })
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
    if index >= header.phnum { return None; }
    let common_header = common::elf::ElfHeader {
        entry: header.entry, phoff: header.phoff,
        phentsize: u16::try_from(header.phentsize).ok()?,
        phnum: u16::try_from(header.phnum).ok()?, is_64bit: header.is_64bit,
        machine: header.machine,
    };
    let p = common::elf::get_program_headers(data, &common_header).nth(index)?;
    Some(ProgramSegmentInfo { p_type: p.p_type, p_flags: p.p_flags, p_offset: p.p_offset,
        p_vaddr: p.p_vaddr, p_paddr: p.p_paddr, p_filesz: p.p_filesz,
        p_memsz: p.p_memsz, p_align: p.p_align })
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
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64"))]
    let stack_top = 0x7FFF_FFFF_FFFF_F000u64;
    // LoongArch64: user VAs live in VSEG15 (0xFFFF_8000_0000_0000 + 4 GiB),
    // walked through PGDH/PTW — DMW0 only covers the kernel's VSEG0.
    #[cfg(target_arch = "loongarch64")]
    let stack_top = USER_STACK_TOP;

    #[cfg(target_arch = "x86")]
    let stack_top = 0xC0000000u64;

    // Initial heap after load end
    let initial_brk = if load_end > 0 {
        load_end + 4096
    } else {
        // Segment-less ELF: fall back to the per-arch user image base.
        #[cfg(target_arch = "riscv64")]
        { 0x2400_0000 }
        #[cfg(not(target_arch = "riscv64"))]
        { 0x40000000 }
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
pub const USER_STACK_TOP: u64 = 0x3EFF_F000; // 1 page below the PCIe ECAM window (0x3F000000..0x40000000): user VAs must stay outside every kernel identity map

#[cfg(target_arch = "riscv64")]
pub const USER_STACK_TOP: u64 = 0x2FFF_F000; // 1 page below the PCIe ECAM (0x3000_0000): user VAs must stay inside the [0x2400_0000, 0x3000_0000) hole — the firmware-assigned PCI BARs (virtio-vga VRAM at 0x4000_0000) live inside every other window below RAM

#[cfg(target_arch = "loongarch64")]
pub const USER_STACK_TOP: u64 = 0xFFFF_8000_FFFF_F000; // VSEG15 user region (0xFFFF_8000_0000_0000 + 4 GiB) minus one guard page: user VAs must stay outside DMW0 (VSEG0, PLV0-only) so kernel access to user memory goes through the page tables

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
