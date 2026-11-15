//! Bounds-checked, unaligned-safe parsing of little-endian ELF32/ELF64.
//!
//! KernelImage and parse_user_elf validate the static executables supported by
//! the bootloader and current exec path. Mapping, copying and context setup
//! belong to their callers; dynamic linking is not implemented here.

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
    pub e_ident: [u8; 16], // Magic number and other info
    pub e_type: u16,       // Object file type
    pub e_machine: u16,    // Architecture
    pub e_version: u32,    // Object file version
    pub e_entry: u64,      // Entry point virtual address
    pub e_phoff: u64,      // Program header table file offset
    pub e_shoff: u64,      // Section header table file offset
    pub e_flags: u32,      // Processor-specific flags
    pub e_ehsize: u16,     // ELF header size
    pub e_phentsize: u16,  // Program header table entry size
    pub e_phnum: u16,      // Program header table entry count
    pub e_shentsize: u16,  // Section header table entry size
    pub e_shnum: u16,      // Section header table entry count
    pub e_shstrndx: u16,   // Section header string table index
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
    /// Parse a little-endian executable and validate all program headers.
    /// No memory is loaded and no alignment of the input slice is required.
    pub fn parse(data: &[u8]) -> Result<Self, ElfError> {
        if data.len() < 16 {
            return Err(ElfError::InvalidFormat);
        }
        if data[..4] != ELFMAG {
            return Err(ElfError::InvalidMagic);
        }
        if data[5] != ELFDATA2LSB || data[6] != 1 {
            return Err(ElfError::InvalidFormat);
        }
        let (header, ehsize, expected_ehsize, expected_phsize) = match data[4] {
            ELFCLASS64 => {
                let h: Elf64Ehdr = read_record(data, 0).ok_or(ElfError::InvalidFormat)?;
                if !matches!(h.e_type, ET_EXEC | ET_DYN) || h.e_version != 1 {
                    return Err(ElfError::InvalidFormat);
                }
                (
                    Self {
                        entry: h.e_entry,
                        phoff: h.e_phoff,
                        phentsize: h.e_phentsize,
                        phnum: h.e_phnum,
                        is_64bit: true,
                        machine: h.e_machine,
                    },
                    h.e_ehsize,
                    64,
                    56,
                )
            }
            ELFCLASS32 => {
                let h: Elf32Ehdr = read_record(data, 0).ok_or(ElfError::InvalidFormat)?;
                if !matches!(h.e_type, ET_EXEC | ET_DYN) || h.e_version != 1 {
                    return Err(ElfError::InvalidFormat);
                }
                (
                    Self {
                        entry: u64::from(h.e_entry),
                        phoff: u64::from(h.e_phoff),
                        phentsize: h.e_phentsize,
                        phnum: h.e_phnum,
                        is_64bit: false,
                        machine: h.e_machine,
                    },
                    h.e_ehsize,
                    52,
                    32,
                )
            }
            _ => return Err(ElfError::InvalidFormat),
        };
        if ehsize != expected_ehsize {
            return Err(ElfError::InvalidFormat);
        }
        if header.phnum != 0 {
            let table_size = u64::from(header.phnum) * u64::from(header.phentsize);
            let table_end = header
                .phoff
                .checked_add(table_size)
                .ok_or(ElfError::InvalidFormat)?;
            if header.phentsize != expected_phsize
                || header.phoff < u64::from(ehsize)
                || table_end > data.len() as u64
            {
                return Err(ElfError::InvalidFormat);
            }
        }
        for segment in get_program_headers(data, &header) {
            if segment.p_type != PT_LOAD {
                continue;
            }
            let file_end = segment
                .p_offset
                .checked_add(segment.p_filesz)
                .ok_or(ElfError::InvalidSection)?;
            if segment.p_filesz > segment.p_memsz
                || file_end > data.len() as u64
                || segment.p_vaddr.checked_add(segment.p_memsz).is_none()
                || segment.p_paddr.checked_add(segment.p_memsz).is_none()
            {
                return Err(ElfError::InvalidSection);
            }
            let align = segment.p_align;
            if align > 1
                && (!align.is_power_of_two() || segment.p_vaddr % align != segment.p_offset % align)
            {
                return Err(ElfError::InvalidSection);
            }
        }
        Ok(header)
    }
}

/// Copy a plain ELF record out of a possibly unaligned input slice.
/// This stays private: callers only use integer-only ELF header types.
fn read_record<T: Copy>(data: &[u8], offset: usize) -> Option<T> {
    let end = offset.checked_add(core::mem::size_of::<T>())?;
    let record = data.get(offset..end)?;
    // SAFETY: the range contains a full record; the callers use repr(C)
    // structures containing only integers, for which every bit pattern is valid.
    Some(unsafe { core::ptr::read_unaligned(record.as_ptr().cast::<T>()) })
}

fn program_offset(phoff: u64, phentsize: u16, index: u16) -> Option<usize> {
    let offset = phoff.checked_add(u64::from(index) * u64::from(phentsize))?;
    usize::try_from(offset).ok()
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

        if self.phentsize as usize != core::mem::size_of::<Elf64Phdr>() {
            return None;
        }
        let offset = program_offset(self.phoff, self.phentsize, self.index)?;
        let phdr = read_record(self.data, offset)?;
        self.index += 1;
        Some(phdr)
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

        if self.phentsize as usize != core::mem::size_of::<Elf32Phdr>() {
            return None;
        }
        let offset = program_offset(self.phoff, self.phentsize, self.index)?;
        let phdr = read_record(self.data, offset)?;
        self.index += 1;
        Some(phdr)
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
            ProgramHeaderIter::Elf64(iter) => iter.next().map(|ph| ProgramSegment {
                p_type: ph.p_type,
                p_flags: ph.p_flags,
                p_offset: ph.p_offset,
                p_vaddr: ph.p_vaddr,
                p_paddr: ph.p_paddr,
                p_filesz: ph.p_filesz,
                p_memsz: ph.p_memsz,
                p_align: ph.p_align,
            }),
            ProgramHeaderIter::Elf32(iter) => iter.next().map(|ph| ProgramSegment {
                p_type: ph.p_type as u32,
                p_flags: ph.p_flags,
                p_offset: ph.p_offset as u64,
                p_vaddr: ph.p_vaddr as u64,
                p_paddr: ph.p_paddr as u64,
                p_filesz: ph.p_filesz as u64,
                p_memsz: ph.p_memsz as u64,
                p_align: ph.p_align as u64,
            }),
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

/// A fully validated, identity-mapped kernel executable.
///
/// Kernel images must be static ET_EXEC files for the selected machine.
/// Relocatable/PIE images require relocation processing that this loader does
/// not provide. Validation finishes before the firmware services are exited.
pub struct KernelImage<'a> {
    data: &'a [u8],
    header: ElfHeader,
    start: u64,
    end: u64,
}

impl<'a> KernelImage<'a> {
    pub fn parse(data: &'a [u8], machine: u16) -> Result<Self, ElfError> {
        let header = parse_elf(data)?;
        if header.machine != machine
            || data[16..18] != ET_EXEC.to_le_bytes()
            || header.is_64bit != (machine != 3)
        {
            return Err(ElfError::InvalidFormat);
        }
        let mut start = u64::MAX;
        let mut end = 0;
        let mut executable_entry = false;
        for (index, segment) in get_program_headers(data, &header).enumerate() {
            if !segment.is_loadable() {
                continue;
            }
            if segment.p_vaddr != segment.p_paddr || segment.p_paddr == 0 {
                return Err(ElfError::InvalidAddress);
            }
            let segment_end = segment
                .p_paddr
                .checked_add(segment.p_memsz)
                .ok_or(ElfError::InvalidAddress)?;
            // Overlapping segments can overwrite code or zero another segment's data.
            for previous in get_program_headers(data, &header).take(index) {
                if previous.is_loadable()
                    && segment.p_paddr < previous.p_paddr + previous.p_memsz
                    && previous.p_paddr < segment_end
                {
                    return Err(ElfError::InvalidSection);
                }
            }
            if segment.p_flags & PF_X != 0
                && header.entry >= segment.p_vaddr
                && header.entry < segment.p_vaddr + segment.p_filesz
            {
                executable_entry = true;
            }
            start = start.min(segment.p_paddr & !4095);
            end = end.max(
                segment_end
                    .checked_add(4095)
                    .ok_or(ElfError::InvalidAddress)?
                    & !4095,
            );
        }
        if start == u64::MAX || !executable_entry {
            return Err(ElfError::InvalidAddress);
        }
        usize::try_from(end).map_err(|_| ElfError::InvalidAddress)?;
        Ok(Self {
            data,
            header,
            start,
            end,
        })
    }

    /// Physical pages that must be reserved before any segment is copied.
    pub fn physical_span(&self) -> (u64, u64) {
        (self.start, self.end)
    }

    pub fn entry(&self) -> u64 {
        self.header.entry
    }

    /// The exact bytes validated by `parse`, retained for the loader.
    pub fn bytes(&self) -> &'a [u8] {
        self.data
    }

    pub fn segments(&self) -> ProgramHeaderIter<'_> {
        get_program_headers(self.data, &self.header)
    }
}

/// Validate the static user executable supported by the current exec path.
/// Bounds are exclusive of the stack and shared kernel mappings.
pub fn parse_user_elf(
    data: &[u8],
    machine: u16,
    user_start: u64,
    user_end: u64,
) -> Result<ElfHeader, ElfError> {
    let header = parse_elf(data)?;
    if !header.is_64bit || header.machine != machine || data[16..18] != ET_EXEC.to_le_bytes() {
        return Err(ElfError::InvalidFormat);
    }
    let mut entry_valid = false;
    let mut mapped_bytes = 0u64;
    for (index, segment) in get_program_headers(data, &header).enumerate() {
        if matches!(segment.p_type, PT_INTERP | PT_DYNAMIC) {
            return Err(ElfError::InvalidFormat);
        }
        if !segment.is_loadable() {
            continue;
        }
        let start = segment.p_vaddr & !4095;
        let end = segment
            .p_vaddr
            .checked_add(segment.p_memsz)
            .and_then(|end| end.checked_add(4095))
            .ok_or(ElfError::InvalidAddress)?
            & !4095;
        if start < user_start || end > user_end || start >= end {
            return Err(ElfError::InvalidAddress);
        }
        mapped_bytes = mapped_bytes
            .checked_add(end - start)
            .ok_or(ElfError::InvalidAddress)?;
        // Bound both page-table work and allocation for hostile sparse images.
        if mapped_bytes > 256 * 1024 * 1024 {
            return Err(ElfError::OutOfMemory);
        }
        for previous in get_program_headers(data, &header).take(index) {
            if previous.is_loadable() {
                let previous_start = previous.p_vaddr & !4095;
                let previous_end = previous
                    .p_vaddr
                    .checked_add(previous.p_memsz)
                    .and_then(|end| end.checked_add(4095))
                    .ok_or(ElfError::InvalidAddress)?
                    & !4095;
                if start < previous_end && previous_start < end {
                    return Err(ElfError::InvalidSection);
                }
            }
        }
        if segment.p_flags & PF_X != 0
            && header.entry >= segment.p_vaddr
            && header.entry < segment.p_vaddr + segment.p_filesz
        {
            entry_valid = true;
        }
    }
    if !entry_valid {
        return Err(ElfError::InvalidAddress);
    }
    Ok(header)
}
