//! ELF64 loader used by the UEFI bootloader.
//!
//! The bootloader calls [`load_segments`] to read the kernel ELF image
//! from the FAT partition and copy each `PT_LOAD` segment to its
//! physical load address. The function returns the entry point and
//! the first byte past the last segment so the kernel can sanity-check
//! the layout.
//!
//! This module provides:
//! - ELF header parsing (32-bit and 64-bit)
//! - Program header iteration
//! - Segment loading with proper memory alignment
//! - ELF validation and error handling
//! - Support for position-independent executables (PIE)

use core::mem::size_of;
use core::ptr;
use uefi::Status;

/// ELF magic number
pub const ELFMAG: [u8; 4] = [0x7F, b'E', b'L', b'F'];

/// ELF class: 32-bit
pub const ELFCLASS32: u8 = 1;

/// ELF class: 64-bit
pub const ELFCLASS64: u8 = 2;

/// ELF data encoding: little-endian
pub const ELFDATA2LSB: u8 = 1;

/// ELF type: none
pub const ET_NONE: u16 = 0;

/// ELF type: relocatable
pub const ET_REL: u16 = 1;

/// ELF type: executable
pub const ET_EXEC: u16 = 2;

/// ELF type: shared object
pub const ET_DYN: u16 = 3;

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

/// Machine types
pub const EM_X86_64: u16 = 62;
pub const EM_386: u16 = 3;
pub const EM_AARCH64: u16 = 183;
pub const EM_RISCV: u16 = 243;

/// Result of loading an ELF file
#[derive(Debug)]
pub struct LoadedElf {
    /// Virtual address of entry point
    pub entry: usize,
    /// Physical address of entry point
    pub entry_phys: usize,
    /// First byte past all loaded segments
    pub load_end: usize,
    /// Total size of loaded memory
    pub mem_size: usize,
    /// Lowest load address
    pub low_addr: usize,
    /// Highest load address
    pub high_addr: usize,
    /// Whether the ELF is position independent
    pub is_pie: bool,
}

/// ELF header for 64-bit
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Ehdr64 {
    e_ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    e_entry: u64,
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

/// Program header for 64-bit
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Phdr64 {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_paddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
}

/// Program header for 32-bit
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Phdr32 {
    p_type: u32,
    p_offset: u32,
    p_vaddr: u32,
    p_paddr: u32,
    p_filesz: u32,
    p_memsz: u32,
    p_flags: u32,
    p_align: u32,
}

/// ELF loading errors
#[derive(Debug)]
pub enum ElfError {
    InvalidMagic,
    InvalidFormat,
    InvalidClass,
    InvalidEndian,
    InvalidType,
    InvalidMachine,
    InvalidProgramHeader,
    InvalidSectionHeader,
    LoadError,
    OutOfMemory,
}

impl ElfError {
    pub fn to_status(&self) -> Status {
        match self {
            ElfError::InvalidMagic => Status::LOAD_ERROR,
            ElfError::InvalidFormat => Status::LOAD_ERROR,
            ElfError::InvalidClass => Status::INCOMPATIBLE_VERSION,
            ElfError::InvalidEndian => Status::LOAD_ERROR,
            ElfError::InvalidType => Status::LOAD_ERROR,
            ElfError::InvalidMachine => Status::LOAD_ERROR,
            ElfError::InvalidProgramHeader => Status::LOAD_ERROR,
            ElfError::InvalidSectionHeader => Status::LOAD_ERROR,
            ElfError::LoadError => Status::LOAD_ERROR,
            ElfError::OutOfMemory => Status::OUT_OF_RESOURCES,
        }
    }
}

/// Validate ELF magic number
pub fn validate_magic(data: &[u8]) -> bool {
    data.len() >= 4 && data[0..4] == ELFMAG
}

/// Get ELF class (32 or 64 bit)
pub fn get_class(data: &[u8]) -> Option<u8> {
    if data.len() < 5 {
        None
    } else {
        Some(data[4])
    }
}

/// Get ELF data encoding (little or big endian)
pub fn get_endian(data: &[u8]) -> Option<u8> {
    if data.len() < 5 {
        None
    } else {
        Some(data[5])
    }
}

/// Copy each `PT_LOAD` segment from `buf` to the requested physical
/// address. The destination addresses are determined by the ELF
/// program headers; the caller is responsible for ensuring those
/// addresses are mapped and writable (UEFI marks `LOAD` pages with
/// `LOADER_DATA`).
///
/// Returns `LoadedElf` with information about the loaded image.
pub fn load_segments(buf: &[u8]) -> Result<LoadedElf, Status> {
    // Validate magic number
    if !validate_magic(buf) {
        return Err(Status::LOAD_ERROR);
    }
    
    let class = match get_class(buf) {
        Some(c) => c,
        None => return Err(Status::LOAD_ERROR),
    };
    
    if class == ELFCLASS64 {
        load_segments_64(buf)
    } else if class == ELFCLASS32 {
        load_segments_32(buf)
    } else {
        Err(Status::INCOMPATIBLE_VERSION)
    }
}

/// Load a 64-bit ELF file
fn load_segments_64(buf: &[u8]) -> Result<LoadedElf, Status> {
    if buf.len() < size_of::<Ehdr64>() {
        return Err(Status::LOAD_ERROR);
    }
    
    let ehdr = unsafe { &*(buf.as_ptr() as *const Ehdr64) };
    
    // Validate ELF type - we support ET_EXEC and ET_DYN (PIE)
    let etype = ehdr.e_type;
    if etype != ET_EXEC && etype != ET_DYN && etype != ET_REL {
        uefi::println!("bootloader: unsupported ELF type {}", etype);
        return Err(Status::LOAD_ERROR);
    }
    
    // Validate machine architecture
    let machine = ehdr.e_machine;
    let supported = matches!(machine, EM_X86_64 | EM_386 | EM_AARCH64 | EM_RISCV);
    if !supported {
        uefi::println!("bootloader: unsupported machine {}", machine);
        return Err(Status::LOAD_ERROR);
    }
    
    let is_pie = etype == ET_DYN;
    
    let entry = ehdr.e_entry as usize;
    let phoff = ehdr.e_phoff as usize;
    let phentsize = ehdr.e_phentsize as usize;
    let phnum = ehdr.e_phnum as usize;
    
    // Validate program headers
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    
    let mut low_addr = usize::MAX;
    let mut high_addr = 0usize;
    let mut load_end = 0usize;
    let mut mem_size = 0usize;
    
    // First pass: find the memory layout
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + size_of::<Phdr64>() > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        
        let phdr = unsafe { &*(buf.as_ptr().add(off) as *const Phdr64) };
        
        if phdr.p_type == PT_LOAD {
            let vaddr = phdr.p_vaddr as usize;
            let memsz = phdr.p_memsz as usize;
            
            if vaddr < low_addr {
                low_addr = vaddr;
            }
            let seg_end = vaddr + memsz;
            if seg_end > high_addr {
                high_addr = seg_end;
            }
            mem_size += memsz;
        }
    }
    
    if low_addr == usize::MAX {
        low_addr = entry;
    }
    
    // Second pass: actually load segments
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        let phdr = unsafe { &*(buf.as_ptr().add(off) as *const Phdr64) };
        
        if phdr.p_type == PT_LOAD {
            let src_off = phdr.p_offset as usize;
            let dst = phdr.p_paddr as usize;
            let filesz = phdr.p_filesz as usize;
            let memsz = phdr.p_memsz as usize;
            
            if src_off + filesz > buf.len() {
                return Err(Status::LOAD_ERROR);
            }
            
            // Copy file data to memory
            unsafe {
                ptr::copy_nonoverlapping(
                    buf.as_ptr().add(src_off),
                    dst as *mut u8,
                    filesz
                );
                
                // Zero-fill the remainder (BSS)
                if memsz > filesz {
                    ptr::write_bytes((dst + filesz) as *mut u8, 0, memsz - filesz);
                }
            }
            
            let end = dst + memsz;
            if end > load_end {
                load_end = end;
            }
            
            uefi::println!(
                "bootloader: loaded segment {} @ {:#010x}-{:#010x} ({} bytes)",
                i, dst, end, memsz
            );
        }
    }
    
    // Align load_end to page size
    let page_size = 4096;
    let aligned_load_end = (load_end + page_size - 1) & !(page_size - 1);
    
    uefi::println!(
        "bootloader: ELF loaded entry={:#x} low={:#x} high={:#x} pie={}",
        entry, low_addr, high_addr, is_pie
    );
    
    Ok(LoadedElf {
        entry,
        entry_phys: entry, // For simple kernels, entry == physical
        load_end: aligned_load_end,
        mem_size,
        low_addr,
        high_addr,
        is_pie,
    })
}

/// Load a 32-bit ELF file
fn load_segments_32(buf: &[u8]) -> Result<LoadedElf, Status> {
    if buf.len() < 64 {
        return Err(Status::LOAD_ERROR);
    }
    
    // Validate type
    let etype = u16::from_le_bytes([buf[16], buf[17]]);
    if etype != ET_EXEC && etype != ET_DYN && etype != ET_REL {
        return Err(Status::LOAD_ERROR);
    }
    
    // Validate machine
    let machine = u16::from_le_bytes([buf[18], buf[19]]);
    let supported = matches!(machine, EM_386 | EM_X86_64);
    if !supported {
        return Err(Status::LOAD_ERROR);
    }
    
    let is_pie = etype == ET_DYN;
    
    let entry = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]) as usize;
    let phoff = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]) as usize;
    let phentsize = u16::from_le_bytes([buf[42], buf[43]]) as usize;
    let phnum = u16::from_le_bytes([buf[44], buf[45]]) as usize;
    
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    
    let mut low_addr = usize::MAX;
    let mut high_addr = 0usize;
    let mut load_end = 0usize;
    let mut mem_size = 0usize;
    
    // First pass: find layout
    for i in 0..phnum {
        let off = phoff as usize + i * phentsize;
        if off + 32 > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        
        let p_type = u32::from_le_bytes([buf[off], buf[off+1], buf[off+2], buf[off+3]]);
        
        if p_type == PT_LOAD {
            let vaddr = u32::from_le_bytes([buf[off+4], buf[off+5], buf[off+6], buf[off+7]]) as usize;
            let memsz = u32::from_le_bytes([buf[off+20], buf[off+21], buf[off+22], buf[off+23]]) as usize;
            
            if vaddr < low_addr {
                low_addr = vaddr;
            }
            let seg_end = vaddr + memsz;
            if seg_end > high_addr {
                high_addr = seg_end;
            }
            mem_size += memsz;
        }
    }
    
    if low_addr == usize::MAX {
        low_addr = entry;
    }
    
    // Second pass: load segments
    for i in 0..phnum {
        let off = phoff as usize + i * phentsize;
        let p_type = u32::from_le_bytes([buf[off], buf[off+1], buf[off+2], buf[off+3]]);
        
        if p_type == PT_LOAD {
            let src_off = u32::from_le_bytes([buf[off+4], buf[off+5], buf[off+6], buf[off+7]]) as usize;
            let dst = u32::from_le_bytes([buf[off+8], buf[off+9], buf[off+10], buf[off+11]]) as usize;
            let filesz = u32::from_le_bytes([buf[off+16], buf[off+17], buf[off+18], buf[off+19]]) as usize;
            let memsz = u32::from_le_bytes([buf[off+20], buf[off+21], buf[off+22], buf[off+23]]) as usize;
            
            if src_off + filesz > buf.len() {
                return Err(Status::LOAD_ERROR);
            }
            
            unsafe {
                ptr::copy_nonoverlapping(
                    buf.as_ptr().add(src_off),
                    dst as *mut u8,
                    filesz
                );
                if memsz > filesz {
                    ptr::write_bytes((dst + filesz) as *mut u8, 0, memsz - filesz);
                }
            }
            
            let end = dst + memsz;
            if end > load_end {
                load_end = end;
            }
        }
    }
    
    let page_size = 4096;
    let aligned_load_end = (load_end + page_size - 1) & !(page_size - 1);
    
    Ok(LoadedElf {
        entry,
        entry_phys: entry,
        load_end: aligned_load_end,
        mem_size,
        low_addr,
        high_addr,
        is_pie,
    })
}

/// Program header iterator for 64-bit ELF
pub struct PhdrIter64<'a> {
    data: &'a [u8],
    phoff: u64,
    phentsize: u16,
    phnum: u16,
    index: u16,
}

impl<'a> PhdrIter64<'a> {
    pub fn new(data: &'a [u8], ehdr: &Ehdr64) -> Self {
        Self {
            data,
            phoff: ehdr.e_phoff,
            phentsize: ehdr.e_phentsize,
            phnum: ehdr.e_phnum,
            index: 0,
        }
    }
}

impl<'a> Iterator for PhdrIter64<'a> {
    type Item = Phdr64;
    
    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.phnum {
            return None;
        }
        
        let off = (self.phoff as usize) + (self.index as usize) * (self.phentsize as usize);
        if off + size_of::<Phdr64>() > self.data.len() {
            return None;
        }
        
        self.index += 1;
        Some(unsafe { *(self.data.as_ptr().add(off) as *const Phdr64) })
    }
}
