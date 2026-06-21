//! Tests for ELF parser.

use common::elf::*;

/// Test ELF magic number
#[test]
fn test_elf_magic() {
    assert_eq!(ELFMAG, [0x7F, b'E', b'L', b'F']);
}

/// Test ELF class constants
#[test]
fn test_elf_class() {
    assert_eq!(ELFCLASS32, 1);
    assert_eq!(ELFCLASS64, 2);
}

/// Test ELF data encoding constants
#[test]
fn test_elf_data() {
    assert_eq!(ELFDATA2LSB, 1);
    assert_eq!(ELFDATA2MSB, 2);
}

/// Test ELF type constants
#[test]
fn test_elf_type() {
    assert_eq!(ET_EXEC, 2);
    assert_eq!(ET_DYN, 3);
    assert_eq!(ET_CORE, 4);
}

/// Test program header type constants
#[test]
fn test_phdr_types() {
    assert_eq!(PT_NULL, 0);
    assert_eq!(PT_LOAD, 1);
    assert_eq!(PT_DYNAMIC, 2);
    assert_eq!(PT_INTERP, 3);
    assert_eq!(PT_NOTE, 4);
    assert_eq!(PT_PHDR, 6);
    assert_eq!(PT_TLS, 7);
}

/// Test program header flag constants
#[test]
fn test_phdr_flags() {
    assert_eq!(PF_X, 1); // Executable
    assert_eq!(PF_W, 2); // Writable
    assert_eq!(PF_R, 4); // Readable
}

/// Test ELF header parsing with invalid data
#[test]
fn test_parse_invalid_magic() {
    // Need at least 16 bytes for magic check
    let mut invalid_data = [0u8; 16];
    invalid_data[0..4].copy_from_slice(&[0x00, 0x00, 0x00, 0x00]);
    let result = ElfHeader::parse(&invalid_data);
    assert!(result.is_err());
    assert_eq!(result.unwrap_err(), ElfError::InvalidMagic);
}

/// Test ELF header parsing with too short data
#[test]
fn test_parse_too_short() {
    let short_data = [0x7F, b'E', b'L', b'F', 0x01]; // Only 5 bytes
    let result = ElfHeader::parse(&short_data);
    assert!(result.is_err());
    // Short data returns InvalidFormat before magic check
    assert_eq!(result.unwrap_err(), ElfError::InvalidFormat);
}

/// Test ELF header parsing with valid 64-bit header
#[test]
fn test_parse_valid_64bit() {
    // Create a minimal valid ELF64 header
    let mut data = vec![0u8; 64];
    data[0..4].copy_from_slice(&ELFMAG); // Magic
    data[4] = ELFCLASS64; // 64-bit
    data[5] = ELFDATA2LSB; // Little-endian
    data[6] = 1; // Version
    data[7] = 0; // OS/ABI

    let result = ElfHeader::parse(&data);
    assert!(result.is_ok());

    let header = result.unwrap();
    assert!(header.is_64bit);

    // Check machine based on target
    // Machine is platform dependent, just verify it's set
}

/// Test ELF header parsing with 32-bit header
#[test]
fn test_parse_valid_32bit() {
    // Create a minimal valid ELF32 header
    let mut data = vec![0u8; 52];
    data[0..4].copy_from_slice(&ELFMAG); // Magic
    data[4] = ELFCLASS32; // 32-bit
    data[5] = ELFDATA2LSB; // Little-endian
    data[6] = 1; // Version
    data[7] = 0; // OS/ABI

    let result = ElfHeader::parse(&data);
    assert!(result.is_ok());

    let header = result.unwrap();
    assert!(!header.is_64bit);
}

/// Test program segment loadable check
#[test]
fn test_segment_is_loadable() {
    let loadable = ProgramSegment {
        p_type: PT_LOAD,
        p_flags: PF_R | PF_W | PF_X,
        p_offset: 0,
        p_vaddr: 0x400000,
        p_paddr: 0,
        p_filesz: 0x1000,
        p_memsz: 0x1000,
        p_align: 0x1000,
    };

    assert!(loadable.is_loadable());

    // Non-loadable (PT_NULL)
    let non_loadable = ProgramSegment {
        p_type: PT_NULL,
        p_flags: 0,
        p_offset: 0,
        p_vaddr: 0,
        p_paddr: 0,
        p_filesz: 0,
        p_memsz: 0,
        p_align: 0,
    };

    assert!(!non_loadable.is_loadable());

    // PT_LOAD but with zero memsz
    let zero_size = ProgramSegment {
        p_type: PT_LOAD,
        p_flags: PF_R,
        p_offset: 0,
        p_vaddr: 0x400000,
        p_paddr: 0,
        p_filesz: 0,
        p_memsz: 0,
        p_align: 0x1000,
    };

    assert!(!zero_size.is_loadable());
}

/// Test program segment protection flags
#[test]
fn test_segment_get_prot() {
    // Read only
    let read_only = ProgramSegment {
        p_type: PT_LOAD,
        p_flags: PF_R,
        p_offset: 0,
        p_vaddr: 0,
        p_paddr: 0,
        p_filesz: 0,
        p_memsz: 0,
        p_align: 0,
    };
    assert_eq!(read_only.get_prot(), 0x1); // PROT_READ

    // Read write
    let read_write = ProgramSegment {
        p_type: PT_LOAD,
        p_flags: PF_R | PF_W,
        p_offset: 0,
        p_vaddr: 0,
        p_paddr: 0,
        p_filesz: 0,
        p_memsz: 0,
        p_align: 0,
    };
    assert_eq!(read_write.get_prot(), 0x1 | 0x2); // PROT_READ | PROT_WRITE

    // Read write execute
    let rwx = ProgramSegment {
        p_type: PT_LOAD,
        p_flags: PF_R | PF_W | PF_X,
        p_offset: 0,
        p_vaddr: 0,
        p_paddr: 0,
        p_filesz: 0,
        p_memsz: 0,
        p_align: 0,
    };
    assert_eq!(rwx.get_prot(), 0x1 | 0x2 | 0x4); // PROT_READ | PROT_WRITE | PROT_EXEC
}

/// Test ELF error conversion
#[test]
fn test_elf_error_as_usize() {
    assert_eq!(ElfError::InvalidMagic.as_usize(), 1);
    assert_eq!(ElfError::InvalidFormat.as_usize(), 2);
    assert_eq!(ElfError::InvalidSection.as_usize(), 3);
    assert_eq!(ElfError::OutOfMemory.as_usize(), 4);
    assert_eq!(ElfError::InvalidAddress.as_usize(), 5);
    assert_eq!(ElfError::IoError.as_usize(), 6);
}

/// Test ELF header structure sizes
#[test]
fn test_elf_struct_sizes() {
    // These are compile-time assertions
    assert_eq!(core::mem::size_of::<Elf64Ehdr>(), 64);
    assert_eq!(core::mem::size_of::<Elf64Phdr>(), 56);
    assert_eq!(core::mem::size_of::<Elf32Ehdr>(), 52);
    assert_eq!(core::mem::size_of::<Elf32Phdr>(), 32);
}

/// Test parse_elf function
#[test]
fn test_parse_elf_function() {
    // Invalid data
    let result = parse_elf(&[0x00, 0x00, 0x00, 0x00]);
    assert!(result.is_err());
}

/// Test get_program_headers function
#[test]
fn test_get_program_headers() {
    // Create minimal valid ELF64
    let mut data = vec![0u8; 64];
    data[0..4].copy_from_slice(&ELFMAG);
    data[4] = ELFCLASS64;
    data[5] = ELFDATA2LSB;
    data[6] = 1;

    let header = parse_elf(&data).unwrap();
    let mut headers = get_program_headers(&data, &header);

    // Should have no headers (phnum is 0 in our minimal header)
    assert!(headers.next().is_none());
}

/// Test LoadedElf structure
#[test]
fn test_loaded_elf_structure() {
    let loaded = LoadedElf {
        entry: 0x401000,
        virt_start: 0x400000,
        virt_end: 0x402000,
        total_size: 0x2000,
    };

    assert_eq!(loaded.entry, 0x401000);
    assert_eq!(loaded.virt_start, 0x400000);
    assert_eq!(loaded.virt_end - loaded.virt_start, loaded.total_size);
}
