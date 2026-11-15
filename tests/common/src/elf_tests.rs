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
    data[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
    data[20..24].copy_from_slice(&1u32.to_le_bytes());
    data[52..54].copy_from_slice(&64u16.to_le_bytes());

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
    data[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
    data[20..24].copy_from_slice(&1u32.to_le_bytes());
    data[40..42].copy_from_slice(&52u16.to_le_bytes());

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
    data[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
    data[20..24].copy_from_slice(&1u32.to_le_bytes());
    data[52..54].copy_from_slice(&64u16.to_le_bytes());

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

fn executable64() -> Vec<u8> {
    let mut data = vec![0; 128];
    data[..4].copy_from_slice(&ELFMAG);
    data[4] = ELFCLASS64;
    data[5] = ELFDATA2LSB;
    data[6] = 1;
    data[16..18].copy_from_slice(&ET_EXEC.to_le_bytes());
    data[18..20].copy_from_slice(&62u16.to_le_bytes());
    data[20..24].copy_from_slice(&1u32.to_le_bytes());
    data[24..32].copy_from_slice(&0x100000u64.to_le_bytes());
    data[32..40].copy_from_slice(&64u64.to_le_bytes());
    data[52..54].copy_from_slice(&64u16.to_le_bytes());
    data[54..56].copy_from_slice(&56u16.to_le_bytes());
    data[56..58].copy_from_slice(&1u16.to_le_bytes());
    data[64..68].copy_from_slice(&PT_LOAD.to_le_bytes());
    data[68..72].copy_from_slice(&(PF_R | PF_X).to_le_bytes());
    data[72..80].copy_from_slice(&120u64.to_le_bytes());
    data[80..88].copy_from_slice(&0x100000u64.to_le_bytes());
    data[88..96].copy_from_slice(&0x100000u64.to_le_bytes());
    data[96..104].copy_from_slice(&8u64.to_le_bytes());
    data[104..112].copy_from_slice(&4096u64.to_le_bytes());
    data
}

#[test]
fn rejects_unknown_class_endian_version_and_type() {
    for (offset, value) in [(4, 0), (4, 3), (5, ELFDATA2MSB), (6, 0), (16, 1), (20, 0)] {
        let mut data = executable64();
        data[offset] = value;
        assert!(
            parse_elf(&data).is_err(),
            "accepted invalid byte at {offset}"
        );
    }
}

#[test]
fn rejects_truncated_and_overflowing_program_tables() {
    let mut data = executable64();
    data[54..56].copy_from_slice(&1u16.to_le_bytes());
    assert!(parse_elf(&data).is_err());
    let mut data = executable64();
    data[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(parse_elf(&data).is_err());
    let mut data = executable64();
    data.truncate(119);
    assert!(parse_elf(&data).is_err());
}

#[test]
fn rejects_segment_bounds_before_loading() {
    for (offset, value) in [
        (72, u64::MAX),
        (96, 4097),
        (80, u64::MAX),
        (88, u64::MAX),
        (112, 3),
    ] {
        let mut data = executable64();
        data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        assert!(
            parse_elf(&data).is_err(),
            "accepted bad segment field at {offset}"
        );
    }
}

#[test]
fn parses_unaligned_elf_without_creating_unaligned_references() {
    let data = executable64();
    let mut storage = vec![0; data.len() + 1];
    storage[1..].copy_from_slice(&data);
    let header = parse_elf(&storage[1..]).unwrap();
    let segment = get_program_headers(&storage[1..], &header).next().unwrap();
    assert_eq!(segment.p_paddr, 0x100000);
    assert_eq!(segment.p_filesz, 8);
}

#[test]
fn manually_constructed_header_cannot_overflow_iterator() {
    let data = executable64();
    let header = ElfHeader {
        entry: 0,
        phoff: u64::MAX,
        phentsize: 56,
        phnum: 2,
        is_64bit: true,
        machine: 62,
    };
    assert!(get_program_headers(&data, &header).next().is_none());
}

#[test]
fn kernel_image_validates_all_four_machine_types() {
    for machine in [62u16, 183, 243, 258] {
        let mut data = executable64();
        data[18..20].copy_from_slice(&machine.to_le_bytes());
        let image = KernelImage::parse(&data, machine).unwrap();
        assert_eq!(image.physical_span(), (0x100000, 0x101000));
        assert_eq!(image.entry(), 0x100000);
        assert!(KernelImage::parse(&data, machine + 1).is_err());
    }
}

#[test]
fn kernel_image_rejects_pie_nonidentity_and_nonexecutable_entry() {
    for (offset, value) in [(16, ET_DYN as u64), (80, 0x200000), (24, 0x100100), (88, 0)] {
        let mut data = executable64();
        if offset == 16 {
            data[16..18].copy_from_slice(&(value as u16).to_le_bytes());
        } else {
            data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        assert!(KernelImage::parse(&data, 62).is_err());
    }
}

#[test]
fn user_image_rejects_kernel_addresses_pie_and_nonexecutable_entry() {
    let data = executable64();
    assert!(parse_user_elf(&data, 62, 0x100000, 0x200000).is_ok());
    assert!(parse_user_elf(&data, 62, 0x200000, 0x300000).is_err());
    assert!(parse_user_elf(&data, 183, 0x100000, 0x200000).is_err());
    let mut pie = data.clone();
    pie[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
    assert!(parse_user_elf(&pie, 62, 0x100000, 0x200000).is_err());
    let mut invalid = data.clone();
    invalid[68..72].copy_from_slice(&PF_R.to_le_bytes());
    assert!(parse_user_elf(&invalid, 62, 0x100000, 0x200000).is_err());
    let mut interpreter = data;
    interpreter[64..68].copy_from_slice(&PT_INTERP.to_le_bytes());
    assert!(parse_user_elf(&interpreter, 62, 0x100000, 0x200000).is_err());
}

#[test]
fn user_image_rejects_overlapping_pages_and_excessive_allocation() {
    let mut data = executable64();
    data.resize(184, 0);
    data[56..58].copy_from_slice(&2u16.to_le_bytes());
    data[72..80].copy_from_slice(&176u64.to_le_bytes());
    let second = data[64..120].to_vec();
    data[120..176].copy_from_slice(&second);
    assert!(parse_user_elf(&data, 62, 0x100000, 0x200000).is_err());
    data[56..58].copy_from_slice(&1u16.to_le_bytes());
    data[104..112].copy_from_slice(&(512u64 * 1024 * 1024).to_le_bytes());
    assert_eq!(
        parse_user_elf(&data, 62, 0x100000, 0x40000000).unwrap_err(),
        ElfError::OutOfMemory
    );
}
