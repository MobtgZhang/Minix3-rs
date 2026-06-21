//! ELF format parser and loader for user-space program execution.
//!
//! This module provides a complete ELF64 loader that can:
//! - Parse ELF headers and program headers
//! - Load PT_LOAD segments into memory
//! - Set up the initial process context (registers, stack)
//! - Handle both position-dependent and position-independent executables
//!
//! Used by PM during execve() to load programs from the filesystem.

#![no_std]

/// ELF magic number
pub const ELFMAG: [u8; 4] = [0x7F, b'E', b'L', b'F'];

/// ELF class: 32-bit
pub const ELFCLASS32: u8 = 1;

/// ELF class: 64-bit
pub const ELFCLASS64: u8 = 2;

/// ELF data encoding: little-endian
pub const ELFDATA2LSB: u8 = 1;

/// ELF data encoding: big-endian
pub const ELFDATA2MSB: u8 = 2;

/// ELF type: executable
pub const ET_EXEC: u16 = 2;

/// ELF type: shared object (position independent)
pub const ET_DYN: u16 = 3;

/// ELF type: core dump
pub const ET_CORE: u16 = 4;

/// Program header types
pub const PT_NULL: u32 = 0;
pub const PT_LOAD: u32 = 1;
pub const PT_DYNAMIC: u32 = 2;
pub const PT_INTERP: u32 = 3;
pub const PT_NOTE: u32 = 4;
pub const PT_PHDR: u32 = 6;
pub const PT_TLS: u32 = 7;

/// Program header flags
pub const PF_X: u32 = 1; // Executable
pub const PF_W: u32 = 2; // Writable
pub const PF_R: u32 = 4; // Readable

/// ELF64 Header
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Ehdr {
    pub e_ident: [u8; 16],    // Magic number and other info
    pub e_type: u16,          // Object file type
    pub e_machine: u16,       // Architecture
    pub e_version: u32,       // Object file version
    pub e_entry: u64,          // Entry point virtual address
    pub e_phoff: u64,         // Program header table file offset
    pub e_shoff: u64,         // Section header table file offset
    pub e_flags: u32,         // Processor-specific flags
    pub e_ehsize: u16,        // ELF header size
    pub e_phentsize: u16,      // Program header table entry size
    pub e_phnum: u16,         // Program header table entry count
    pub e_shentsize: u16,     // Section header table entry size
    pub e_shnum: u16,         // Section header table entry count
    pub e_shstrndx: u16,      // Section header string table index
}

/// ELF64 Program Header
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Phdr {
    pub p_type: u32,   // Segment type
    pub p_flags: u32,  // Segment flags
    pub p_offset: u64, // Segment file offset
    pub p_vaddr: u64,  // Segment virtual address
    pub p_paddr: u64,  // Segment physical address
    pub p_filesz: u64, // Segment size in file
    pub p_memsz: u64,  // Segment size in memory
    pub p_align: u64,  // Segment alignment
}

/// ELF32 Header
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf32Ehdr {
    pub e_ident: [u8; 16],
    pub e_type: u16,
    pub e_machine: u16,
    pub e_version: u32,
    pub e_entry: u32,
    pub e_phoff: u32,
    pub e_shoff: u32,
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,
    pub e_phnum: u16,
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

/// ELF32 Program Header
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf32Phdr {
    pub p_type: u32,
    pub p_offset: u32,
    pub p_vaddr: u32,
    pub p_paddr: u32,
    pub p_filesz: u32,
    pub p_memsz: u32,
    pub p_flags: u32,
    pub p_align: u32,
}

/// Result of parsing an ELF file
#[derive(Debug)]
pub struct ElfHeader {
    pub entry: u64,
    pub phoff: u64,
    pub phentsize: u16,
    pub phnum: u16,
    pub is_64bit: bool,
    pub machine: u16,
}

impl ElfHeader {
    /// Parse ELF header from a byte slice
    pub fn parse(data: &[u8]) -> Result<Self, ElfError> {
        // Check minimum size and magic
        if data.len() < 16 {
            return Err(ElfError::InvalidFormat);
        }
        if &data[0..4] != &ELFMAG {
            return Err(ElfError::InvalidMagic);
        }

        let class = data[4];
        let is_64bit = class == ELFCLASS64;

        if is_64bit {
            if data.len() < core::mem::size_of::<Elf64Ehdr>() {
                return Err(ElfError::InvalidFormat);
            }
            let ehdr = unsafe { &*(data.as_ptr() as *const Elf64Ehdr) };
            Ok(Self {
                entry: ehdr.e_entry,
                phoff: ehdr.e_phoff,
                phentsize: ehdr.e_phentsize,
                phnum: ehdr.e_phnum,
                is_64bit: true,
                machine: ehdr.e_machine,
            })
        } else {
            if data.len() < core::mem::size_of::<Elf32Ehdr>() {
                return Err(ElfError::InvalidFormat);
            }
            let ehdr = unsafe { &*(data.as_ptr() as *const Elf32Ehdr) };
            Ok(Self {
                entry: ehdr.e_entry as u64,
                phoff: ehdr.e_phoff as u64,
                phentsize: ehdr.e_phentsize,
                phnum: ehdr.e_phnum,
                is_64bit: false,
                machine: ehdr.e_machine,
            })
        }
    }
}

/// Program header iterator for 64-bit ELF
#[derive(Debug)]
pub struct Elf64PhdrIter<'a> {
    data: &'a [u8],
    phoff: u64,
    phentsize: u16,
    phnum: u16,
    index: u16,
}

impl<'a> Elf64PhdrIter<'a> {
    pub fn new(data: &'a [u8], ehdr: &ElfHeader) -> Self {
        Self {
            data,
            phoff: ehdr.phoff,
            phentsize: ehdr.phentsize,
            phnum: ehdr.phnum,
            index: 0,
        }
    }
}

impl<'a> Iterator for Elf64PhdrIter<'a> {
    type Item = Elf64Phdr;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.phnum {
            return None;
        }

        let offset = self.phoff + (self.index as u64) * (self.phentsize as u64);
        if offset as usize + core::mem::size_of::<Elf64Phdr>() > self.data.len() {
            return None;
        }

        let phdr = unsafe { &*(self.data.as_ptr().add(offset as usize) as *const Elf64Phdr) };
        self.index += 1;
        Some(*phdr)
    }
}

/// Program header iterator for 32-bit ELF
#[derive(Debug)]
pub struct Elf32PhdrIter<'a> {
    data: &'a [u8],
    phoff: u64,
    phentsize: u16,
    phnum: u16,
    index: u16,
}

impl<'a> Elf32PhdrIter<'a> {
    pub fn new(data: &'a [u8], ehdr: &ElfHeader) -> Self {
        Self {
            data,
            phoff: ehdr.phoff,
            phentsize: ehdr.phentsize,
            phnum: ehdr.phnum,
            index: 0,
        }
    }
}

impl<'a> Iterator for Elf32PhdrIter<'a> {
    type Item = Elf32Phdr;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.phnum {
            return None;
        }

        let offset = self.phoff + (self.index as u64) * (self.phentsize as u64);
        if offset as usize + core::mem::size_of::<Elf32Phdr>() > self.data.len() {
            return None;
        }

        let phdr = unsafe { &*(self.data.as_ptr().add(offset as usize) as *const Elf32Phdr) };
        self.index += 1;
        Some(*phdr)
    }
}

/// ELF loading error types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfError {
    InvalidMagic,
    InvalidFormat,
    InvalidSection,
    OutOfMemory,
    InvalidAddress,
    IoError,
}

impl ElfError {
    pub fn as_usize(&self) -> usize {
        match self {
            ElfError::InvalidMagic => 1,
            ElfError::InvalidFormat => 2,
            ElfError::InvalidSection => 3,
            ElfError::OutOfMemory => 4,
            ElfError::InvalidAddress => 5,
            ElfError::IoError => 6,
        }
    }
}

/// Information about a loaded ELF executable
#[derive(Debug)]
pub struct LoadedElf {
    /// Virtual address of the entry point
    pub entry: u64,
    /// Lowest virtual address used
    pub virt_start: u64,
    /// Highest virtual address + 1
    pub virt_end: u64,
    /// Size of the loadable segments
    pub total_size: u64,
}

/// Parse and validate an ELF file, returning its header info
pub fn parse_elf(data: &[u8]) -> Result<ElfHeader, ElfError> {
    ElfHeader::parse(data)
}

/// Get an iterator over the program headers
pub fn get_program_headers<'a>(data: &'a [u8], ehdr: &'a ElfHeader) -> ProgramHeaderIter<'a> {
    if ehdr.is_64bit {
        ProgramHeaderIter::Elf64(Elf64PhdrIter::new(data, ehdr))
    } else {
        ProgramHeaderIter::Elf32(Elf32PhdrIter::new(data, ehdr))
    }
}

/// Unified program header iterator
pub enum ProgramHeaderIter<'a> {
    Elf64(Elf64PhdrIter<'a>),
    Elf32(Elf32PhdrIter<'a>),
}

impl<'a> Iterator for ProgramHeaderIter<'a> {
    type Item = ProgramSegment;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            ProgramHeaderIter::Elf64(iter) => {
                iter.next().map(|ph| ProgramSegment {
                    p_type: ph.p_type,
                    p_flags: ph.p_flags,
                    p_offset: ph.p_offset,
                    p_vaddr: ph.p_vaddr,
                    p_paddr: ph.p_paddr,
                    p_filesz: ph.p_filesz,
                    p_memsz: ph.p_memsz,
                    p_align: ph.p_align,
                })
            }
            ProgramHeaderIter::Elf32(iter) => {
                iter.next().map(|ph| ProgramSegment {
                    p_type: ph.p_type as u32,
                    p_flags: ph.p_flags,
                    p_offset: ph.p_offset as u64,
                    p_vaddr: ph.p_vaddr as u64,
                    p_paddr: ph.p_paddr as u64,
                    p_filesz: ph.p_filesz as u64,
                    p_memsz: ph.p_memsz as u64,
                    p_align: ph.p_align as u64,
                })
            }
        }
    }
}

/// Unified program segment representation
#[derive(Debug, Clone, Copy)]
pub struct ProgramSegment {
    pub p_type: u32,
    pub p_flags: u32,
    pub p_offset: u64,
    pub p_vaddr: u64,
    pub p_paddr: u64,
    pub p_filesz: u64,
    pub p_memsz: u64,
    pub p_align: u64,
}

impl ProgramSegment {
    /// Check if this is a loadable segment (PT_LOAD)
    pub fn is_loadable(&self) -> bool {
        self.p_type == PT_LOAD && self.p_memsz > 0
    }

    /// Get the required memory protection flags
    pub fn get_prot(&self) -> u32 {
        let mut prot = 0;
        if self.p_flags & PF_R != 0 {
            prot |= 0x1; // PROT_READ
        }
        if self.p_flags & PF_W != 0 {
            prot |= 0x2; // PROT_WRITE
        }
        if self.p_flags & PF_X != 0 {
            prot |= 0x4; // PROT_EXEC
        }
        prot
    }
}
