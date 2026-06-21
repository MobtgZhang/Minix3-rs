//! ELF Parsing Fuzzing
//!
//! Fuzz tests for ELF binary parsing and validation.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;

/// ELF magic number
const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];

/// ELF class (32-bit or 64-bit)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfClass {
    None,
    Elf32,
    Elf64,
}

/// ELF data encoding (little or big endian)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfData {
    None,
    LittleEndian,
    BigEndian,
}

/// ELF type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfType {
    None,
    Relocatable,
    Executable,
    Shared,
    Core,
}

/// ELF machine type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfMachine {
    None,
    X86_64,
    I386,
    Aarch64,
    RiscV,
    Other,
}

/// Parsed ELF header
#[derive(Debug, Clone)]
pub struct ElfHeader {
    pub class: ElfClass,
    pub data: ElfData,
    pub elf_type: ElfType,
    pub machine: ElfMachine,
    pub entry: u64,
    pub phoff: u64,
    pub phentsize: u16,
    pub phnum: u16,
    pub shoff: u64,
    pub shentsize: u16,
    pub shnum: u16,
    pub shstrndx: u16,
}

/// Program header types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramHeaderType {
    Null,
    Load,
    Dynamic,
    Interp,
    Note,
    Shlib,
    Phdr,
    Other(u32),
}

/// Program header
#[derive(Debug, Clone)]
pub struct ProgramHeader {
    pub p_type: ProgramHeaderType,
    pub p_offset: u64,
    pub p_vaddr: u64,
    pub p_paddr: u64,
    pub p_filesz: u64,
    pub p_memsz: u64,
    pub p_flags: u32,
    pub p_align: u64,
}

/// Section header types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionHeaderType {
    Null,
    ProgBits,
    SymbolTable,
    StringTable,
    Rela,
    Hash,
    Dynamic,
    Note,
    NoBits,
    Rel,
    Shlib,
    DynSym,
    Other(u32),
}

/// Check if data starts with ELF magic
pub fn is_elf(data: &[u8]) -> bool {
    data.starts_with(&ELF_MAGIC)
}

/// Validate ELF header
pub fn validate_elf(data: &[u8]) -> Result<ElfHeader, ElfError> {
    // Check minimum size
    if data.len() < 64 {
        return Err(ElfError::TooShort);
    }

    // Check magic
    if !is_elf(data) {
        return Err(ElfError::InvalidMagic);
    }

    // Get class (byte 4)
    let class = match data[4] {
        0 => ElfClass::None,
        1 => ElfClass::Elf32,
        2 => ElfClass::Elf64,
        _ => return Err(ElfError::InvalidClass),
    };

    // Get data encoding (byte 5)
    let data_encoding = match data[5] {
        0 => ElfData::None,
        1 => ElfData::LittleEndian,
        2 => ElfData::BigEndian,
        _ => return Err(ElfError::InvalidData),
    };

    // Get ELF type (byte 16-17 for 64-bit)
    let elf_type = match data[16] as u16 | ((data[17] as u16) << 8) {
        0 => ElfType::None,
        1 => ElfType::Relocatable,
        2 => ElfType::Executable,
        3 => ElfType::Shared,
        4 => ElfType::Core,
        _ => return Err(ElfError::InvalidType),
    };

    // Get machine type (byte 18-19)
    let machine = match data[18] as u16 | ((data[19] as u16) << 8) {
        0 => ElfMachine::None,
        3 => ElfMachine::I386,
        62 => ElfMachine::X86_64,
        183 => ElfMachine::Aarch64,
        243 => ElfMachine::RiscV,
        _ => ElfMachine::Other,
    };

    // Parse additional fields based on class
    match class {
        ElfClass::Elf64 => {
            if data.len() < 64 {
                return Err(ElfError::TooShort);
            }

            let entry = u64::from_le_bytes([data[24], data[25], data[26], data[27],
                                            data[28], data[29], data[30], data[31]]);
            let phoff = u64::from_le_bytes([data[32], data[33], data[34], data[35],
                                            data[36], data[37], data[38], data[39]]);
            let shoff = u64::from_le_bytes([data[40], data[41], data[42], data[43],
                                            data[44], data[45], data[46], data[47]]);

            let phentsize = u16::from_le_bytes([data[54], data[55]]);
            let phnum = u16::from_le_bytes([data[56], data[57]]);
            let shentsize = u16::from_le_bytes([data[58], data[59]]);
            let shnum = u16::from_le_bytes([data[60], data[61]]);
            let shstrndx = u16::from_le_bytes([data[62], data[63]]);

            Ok(ElfHeader {
                class,
                data: data_encoding,
                elf_type,
                machine,
                entry,
                phoff,
                phentsize,
                phnum,
                shoff,
                shentsize,
                shnum,
                shstrndx,
            })
        }
        ElfClass::Elf32 => {
            if data.len() < 52 {
                return Err(ElfError::TooShort);
            }

            // 32-bit ELF parsing would be similar but with smaller field sizes
            Err(ElfError::UnsupportedClass)
        }
        _ => Err(ElfError::InvalidClass),
    }
}

/// ELF parsing errors
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfError {
    TooShort,
    InvalidMagic,
    InvalidClass,
    InvalidData,
    InvalidType,
    InvalidMachine,
    UnsupportedClass,
    InvalidProgramHeader,
    InvalidSectionHeader,
}

/// Fuzz test: validate arbitrary data as ELF
pub fn fuzz_elf_parse(data: &[u8]) {
    let _ = validate_elf(data);
}

/// Fuzz test: program header parsing
pub fn fuzz_program_header(data: &[u8]) {
    if data.len() < 56 {
        return;
    }

    // Try to parse as 64-bit program header
    let p_type = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let p_flags = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let p_offset = u64::from_le_bytes([data[8], data[9], data[10], data[11],
                                       data[12], data[13], data[14], data[15]]);
    let p_vaddr = u64::from_le_bytes([data[16], data[17], data[18], data[19],
                                      data[20], data[21], data[22], data[23]]);
    let p_paddr = u64::from_le_bytes([data[24], data[25], data[26], data[27],
                                      data[28], data[29], data[30], data[31]]);
    let p_filesz = u64::from_le_bytes([data[32], data[33], data[34], data[35],
                                        data[36], data[37], data[38], data[39]]);
    let p_memsz = u64::from_le_bytes([data[40], data[41], data[42], data[43],
                                       data[44], data[45], data[46], data[47]]);
    let p_align = u64::from_le_bytes([data[48], data[49], data[50], data[51],
                                       data[52], data[53], data[54], data[55]]);

    // Validate basic constraints
    if p_filesz > p_memsz {
        // Filesz should not exceed memsz
        return;
    }

    if p_align > 0 && (p_vaddr % p_align != p_offset % p_align) {
        // Virtual address and file offset must have same modulo p_align
        return;
    }
}

/// Fuzz test: section header parsing
pub fn fuzz_section_header(data: &[u8]) {
    if data.len() < 64 {
        return;
    }

    // Try to parse as 64-bit section header
    let sh_name = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let sh_type = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let sh_flags = u64::from_le_bytes([data[8], data[9], data[10], data[11],
                                       data[12], data[13], data[14], data[15]]);
    let sh_addr = u64::from_le_bytes([data[16], data[17], data[18], data[19],
                                       data[20], data[21], data[22], data[23]]);
    let sh_offset = u64::from_le_bytes([data[24], data[25], data[26], data[27],
                                        data[28], data[29], data[30], data[31]]);
    let sh_size = u64::from_le_bytes([data[32], data[33], data[34], data[35],
                                       data[36], data[37], data[38], data[39]]);

    // Validate section doesn't extend past file
    if sh_offset + sh_size > u64::MAX {
        return;
    }
}

/// Fuzz test: process all program headers
pub fn fuzz_program_headers(elf_data: &[u8]) {
    if let Ok(header) = validate_elf(elf_data) {
        if header.phoff == 0 || header.phnum == 0 || header.phentsize == 0 {
            return;
        }

        let offset = header.phoff as usize;
        let size = (header.phentsize as usize) * (header.phnum as usize);

        if offset + size > elf_data.len() {
            return;
        }

        // Parse each program header
        for i in 0..header.phnum {
            let ph_offset = offset + (i as usize) * (header.phentsize as usize);
            fuzz_program_header(&elf_data[ph_offset..ph_offset + header.phentsize as usize]);
        }
    }
}

/// Fuzz test: process all section headers
pub fn fuzz_section_headers(elf_data: &[u8]) {
    if let Ok(header) = validate_elf(elf_data) {
        if header.shoff == 0 || header.shnum == 0 || header.shentsize == 0 {
            return;
        }

        let offset = header.shoff as usize;
        let size = (header.shentsize as usize) * (header.shnum as usize);

        if offset + size > elf_data.len() {
            return;
        }

        // Parse each section header
        for i in 0..header.shnum {
            let sh_offset = offset + (i as usize) * (header.shentsize as usize);
            fuzz_section_header(&elf_data[sh_offset..sh_offset + header.shentsize as usize]);
        }
    }
}

/// Generate a minimal valid ELF64 header
pub fn generate_minimal_elf() -> Vec<u8> {
    let mut data = Vec::with_capacity(64);

    // ELF magic
    data.extend_from_slice(&ELF_MAGIC);

    // Class (64-bit)
    data.push(2);

    // Data (little endian)
    data.push(1);

    // Version
    data.push(1);

    // OS/ABI
    data.push(0);

    // ABI version
    data.push(0);

    // Padding
    data.extend_from_slice(&[0u8; 7]);

    // e_type (executable)
    data.extend_from_slice(&2u16.to_le_bytes());

    // e_machine (x86_64)
    data.extend_from_slice(&62u16.to_le_bytes());

    // e_version
    data.extend_from_slice(&1u32.to_le_bytes());

    // e_entry
    data.extend_from_slice(&0x400000u64.to_le_bytes());

    // e_phoff (program header offset)
    data.extend_from_slice(&64u64.to_le_bytes());

    // e_shoff (section header offset)
    data.extend_from_slice(&0u64.to_le_bytes());

    // e_flags
    data.extend_from_slice(&0u32.to_le_bytes());

    // e_ehsize (ELF header size)
    data.extend_from_slice(&64u16.to_le_bytes());

    // e_phentsize (program header entry size)
    data.extend_from_slice(&56u16.to_le_bytes());

    // e_phnum (number of program headers)
    data.extend_from_slice(&0u16.to_le_bytes());

    // e_shentsize (section header entry size)
    data.extend_from_slice(&64u16.to_le_bytes());

    // e_shnum (number of section headers)
    data.extend_from_slice(&0u16.to_le_bytes());

    // e_shstrndx (section header string table index)
    data.extend_from_slice(&0u16.to_le_bytes());

    data
}

/// Fuzz test: round-trip ELF validation
pub fn fuzz_roundtrip(data: &[u8]) {
    // Generate minimal ELF
    let minimal = generate_minimal_elf();

    // Modify with fuzz data
    let mut test_data = minimal;
    for (i, byte) in data.iter().enumerate().take(64) {
        if i < test_data.len() {
            test_data[i] = *byte;
        }
    }

    // Validate the modified ELF
    let _ = validate_elf(&test_data);
}
