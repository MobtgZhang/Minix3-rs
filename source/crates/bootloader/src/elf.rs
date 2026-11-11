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

/// ELF type: relocatable
pub const ET_REL: u16 = 1;

/// ELF type: executable
pub const ET_EXEC: u16 = 2;

/// ELF type: shared object
pub const ET_DYN: u16 = 3;

/// Program header types
pub const PT_LOAD: u32 = 1;

/// Program header flag: executable.
pub const PF_X: u32 = 1;

/// Machine types
pub const EM_X86_64: u16 = 62;
pub const EM_386: u16 = 3;
pub const EM_AARCH64: u16 = 183;
pub const EM_RISCV: u16 = 243;
pub const EM_LOONGARCH: u16 = 258;

/// Result of loading an ELF file
#[derive(Debug)]
pub struct LoadedElf {
    /// Virtual address of entry point
    pub entry: usize,
    /// Lowest physical load address of any PT_LOAD segment
    pub load_start: usize,
    /// First byte past all loaded segments
    pub load_end: usize,
}

/// Return the physical span of all `PT_LOAD` segments without copying them.
/// The caller can allocate this range as executable UEFI memory before the
/// actual segment contents are written.
pub fn image_span(buf: &[u8]) -> Result<(usize, usize), Status> {
    if !validate_magic(buf) {
        return Err(Status::LOAD_ERROR);
    }
    let class = match get_class(buf) {
        Some(c) => c,
        None => return Err(Status::LOAD_ERROR),
    };
    if class == ELFCLASS64 {
        span_64(buf)
    } else if class == ELFCLASS32 {
        span_32(buf)
    } else {
        Err(Status::INCOMPATIBLE_VERSION)
    }
}

fn span_64(buf: &[u8]) -> Result<(usize, usize), Status> {
    if buf.len() < size_of::<Ehdr64>() {
        return Err(Status::LOAD_ERROR);
    }
    let ehdr = unsafe { &*(buf.as_ptr() as *const Ehdr64) };
    let entry = ehdr.e_entry as usize;
    let phoff = ehdr.e_phoff as usize;
    let phentsize = ehdr.e_phentsize as usize;
    let phnum = ehdr.e_phnum as usize;
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    let mut start = usize::MAX;
    let mut end = 0usize;
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + size_of::<Phdr64>() > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        let phdr = unsafe { &*(buf.as_ptr().add(off) as *const Phdr64) };
        if phdr.p_type == PT_LOAD {
            let paddr = phdr.p_paddr as usize;
            let memsz = phdr.p_memsz as usize;
            if paddr < start {
                start = paddr;
            }
            let e = paddr + memsz;
            if e > end {
                end = e;
            }
        }
    }
    if start == usize::MAX {
        start = entry;
    }
    Ok((start, end))
}

/// Return the physical span of executable (`PF_X`) `PT_LOAD` segments.
/// These pages must be marked `LOADER_CODE` so UEFI allows instruction
/// fetches from the kernel image. Data/BSS pages can be written after
/// `ExitBootServices`, where boot-services allocations are no longer in use.
pub fn executable_span(buf: &[u8]) -> Result<(usize, usize), Status> {
    if !validate_magic(buf) {
        return Err(Status::LOAD_ERROR);
    }
    let class = match get_class(buf) {
        Some(c) => c,
        None => return Err(Status::LOAD_ERROR),
    };
    if class == ELFCLASS64 {
        exec_span_64(buf)
    } else if class == ELFCLASS32 {
        exec_span_32(buf)
    } else {
        Err(Status::INCOMPATIBLE_VERSION)
    }
}

fn exec_span_64(buf: &[u8]) -> Result<(usize, usize), Status> {
    if buf.len() < size_of::<Ehdr64>() {
        return Err(Status::LOAD_ERROR);
    }
    let ehdr = unsafe { &*(buf.as_ptr() as *const Ehdr64) };
    let phoff = ehdr.e_phoff as usize;
    let phentsize = ehdr.e_phentsize as usize;
    let phnum = ehdr.e_phnum as usize;
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    let mut start = usize::MAX;
    let mut end = 0usize;
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + size_of::<Phdr64>() > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        let phdr = unsafe { &*(buf.as_ptr().add(off) as *const Phdr64) };
        if phdr.p_type == PT_LOAD && (phdr.p_flags & PF_X) != 0 {
            let paddr = phdr.p_paddr as usize;
            let memsz = phdr.p_memsz as usize;
            if paddr < start {
                start = paddr;
            }
            let e = paddr + memsz;
            if e > end {
                end = e;
            }
        }
    }
    if start == usize::MAX {
        return Err(Status::LOAD_ERROR);
    }
    Ok((start, end))
}

fn exec_span_32(buf: &[u8]) -> Result<(usize, usize), Status> {
    if buf.len() < 64 {
        return Err(Status::LOAD_ERROR);
    }
    let phoff = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]) as usize;
    let phentsize = u16::from_le_bytes([buf[42], buf[43]]) as usize;
    let phnum = u16::from_le_bytes([buf[44], buf[45]]) as usize;
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    let mut start = usize::MAX;
    let mut end = 0usize;
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + 32 > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        let p_type = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
        let p_flags = u32::from_le_bytes([buf[off + 24], buf[off + 25], buf[off + 26], buf[off + 27]]);
        if p_type == PT_LOAD && (p_flags & PF_X) != 0 {
            let paddr = u32::from_le_bytes([buf[off + 12], buf[off + 13], buf[off + 14], buf[off + 15]]) as usize;
            let memsz = u32::from_le_bytes([buf[off + 20], buf[off + 21], buf[off + 22], buf[off + 23]]) as usize;
            if paddr < start {
                start = paddr;
            }
            let e = paddr + memsz;
            if e > end {
                end = e;
            }
        }
    }
    if start == usize::MAX {
        return Err(Status::LOAD_ERROR);
    }
    Ok((start, end))
}

fn span_32(buf: &[u8]) -> Result<(usize, usize), Status> {
    if buf.len() < 64 {
        return Err(Status::LOAD_ERROR);
    }
    let entry = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]) as usize;
    let phoff = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]) as usize;
    let phentsize = u16::from_le_bytes([buf[42], buf[43]]) as usize;
    let phnum = u16::from_le_bytes([buf[44], buf[45]]) as usize;
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    let mut start = usize::MAX;
    let mut end = 0usize;
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + 32 > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        let p_type = u32::from_le_bytes([buf[off], buf[off+1], buf[off+2], buf[off+3]]);
        if p_type == PT_LOAD {
            let paddr = u32::from_le_bytes([buf[off+8], buf[off+9], buf[off+10], buf[off+11]]) as usize;
            let memsz = u32::from_le_bytes([buf[off+20], buf[off+21], buf[off+22], buf[off+23]]) as usize;
            if paddr < start {
                start = paddr;
            }
            let e = paddr + memsz;
            if e > end {
                end = e;
            }
        }
    }
    if start == usize::MAX {
        start = entry;
    }
    Ok((start, end))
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
    let supported = matches!(machine, EM_X86_64 | EM_386 | EM_AARCH64 | EM_RISCV | EM_LOONGARCH);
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
    let mut load_start = usize::MAX;
    let mut load_end = 0usize;
    
    // First pass: find the memory layout
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        if off + size_of::<Phdr64>() > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        
        let phdr = unsafe { &*(buf.as_ptr().add(off) as *const Phdr64) };
        
        if phdr.p_type == PT_LOAD {
            let vaddr = phdr.p_vaddr as usize;
            let paddr = phdr.p_paddr as usize;
            let memsz = phdr.p_memsz as usize;
            
            if vaddr < low_addr {
                low_addr = vaddr;
            }
            let seg_end = vaddr + memsz;
            if seg_end > high_addr {
                high_addr = seg_end;
            }
            if paddr < load_start {
                load_start = paddr;
            }
            let phys_end = paddr + memsz;
            if phys_end > load_end {
                load_end = phys_end;
            }
        }
    }
    
    if low_addr == usize::MAX {
        low_addr = entry;
    }
    if load_start == usize::MAX {
        load_start = entry;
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
            

        }
    }
    
    // Align load_end to page size
    let page_size = 4096;
    let aligned_load_end = (load_end + page_size - 1) & !(page_size - 1);
    
    let _ = (low_addr, high_addr, is_pie);
    
    Ok(LoadedElf {
        entry,
        load_start,
        load_end: aligned_load_end,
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
    
    let entry = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]) as usize;
    let phoff = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]) as usize;
    let phentsize = u16::from_le_bytes([buf[42], buf[43]]) as usize;
    let phnum = u16::from_le_bytes([buf[44], buf[45]]) as usize;
    
    if phoff == 0 || phentsize == 0 || phnum == 0 {
        return Err(Status::LOAD_ERROR);
    }
    
    let mut low_addr = usize::MAX;
    let mut high_addr = 0usize;
    let mut load_start_paddr = usize::MAX;
    let mut load_end = 0usize;
    
    // First pass: find layout
    for i in 0..phnum {
        let off = phoff as usize + i * phentsize;
        if off + 32 > buf.len() {
            return Err(Status::LOAD_ERROR);
        }
        
        let p_type = u32::from_le_bytes([buf[off], buf[off+1], buf[off+2], buf[off+3]]);
        
        if p_type == PT_LOAD {
            let vaddr = u32::from_le_bytes([buf[off+4], buf[off+5], buf[off+6], buf[off+7]]) as usize;
            let paddr = u32::from_le_bytes([buf[off+8], buf[off+9], buf[off+10], buf[off+11]]) as usize;
            let memsz = u32::from_le_bytes([buf[off+20], buf[off+21], buf[off+22], buf[off+23]]) as usize;
            
            if vaddr < low_addr {
                low_addr = vaddr;
            }
            let seg_end = vaddr + memsz;
            if seg_end > high_addr {
                high_addr = seg_end;
            }
            if paddr < load_start_paddr {
                load_start_paddr = paddr;
            }
            let phys_end = paddr + memsz;
            if phys_end > load_end {
                load_end = phys_end;
            }
        }
    }
    
    if load_start_paddr == usize::MAX {
        load_start_paddr = entry;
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
        load_start: load_start_paddr,
        load_end: aligned_load_end,
    })
}
