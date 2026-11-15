//! Checked ELF64 → PE32+ conversion for UEFI boot binaries.
//!
//! The Rust toolchain has no `riscv64gc-unknown-uefi` or
//! `loongarch64-unknown-uefi` target, so the bootloader for those
//! architectures is linked as a statically allocated ELF64
//! (`riscv64gc-unknown-none-elf` / `loongarch64-unknown-none`) and
//! wrapped here into a real PE32+ image that an EDK2 UEFI loader can
//! dispatch. The approach follows the one used by the nt61-core
//! project (`tools/elf_to_pe.rs` plus the ELF relocation walk in its
//! build tool), re-implemented as a single checked conversion:
//!
//! * PE headers are written from scratch — the broken zero-header
//!   output of GNU `objcopy -O pei-<arch>` and the subsequent
//!   in-place header patching it forces are avoided entirely.
//! * PT_LOAD pages become PE sections. Segments sharing a hardware
//!   page share its union of permissions; overlapping ELF memory
//!   ranges are rejected. Linked virtual addresses are preserved, so
//!   the code does not need to be re-based at load time.
//! * Every absolute 64-bit word the linker resolved (`R_RISCV_64` /
//!   `R_RISCV_RELATIVE`, `R_LARCH_64`, non-zero `.got` slots) becomes
//!   an `IMAGE_REL_BASED_DIR64` base-relocation entry in a real
//!   `.reloc` section. PC-relative records must never become PE
//!   fixups: both ISAs derive those from the runtime instruction
//!   address.
//!
//! This does not translate ELF code or its ABI — the input must be a
//! freestanding `no_std` UEFI application built from the same crate.

use std::collections::BTreeSet;
use std::fmt;

const PAGE: u64 = 0x1000;
const HEADERS: usize = 0x1000;
const COFF: usize = 0x84;
const OPT: usize = COFF + 20;
const SECTIONS: usize = OPT + 0xf0;
const MAX_OUTPUT: usize = 512 * 1024 * 1024;

const PE_MACHINE_RISCV64: u16 = 0x5064;
const PE_MACHINE_LOONGARCH64: u16 = 0x6264;

const ELF_MACHINE_RISCV64: u16 = 243;
const ELF_MACHINE_LOONGARCH64: u16 = 258;

/// PE32+ base-relocation type for absolute 64-bit words.
const IMAGE_REL_BASED_DIR64: u16 = 10;
/// COFF Characteristics: EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE. The
/// DLL bit must stay clear — UEFI §2.1.4.3 forbids it for EFI
/// applications.
const COFF_CHARACTERISTICS: u16 = 0x0022;
/// OptionalHeader DllCharacteristics: DYNAMIC_BASE, set only when the
/// image carries base relocations.
const DYNAMIC_BASE: u16 = 0x0040;
/// IMAGE_SUBSYSTEM_EFI_APPLICATION.
const SUBSYSTEM_EFI_APPLICATION: u16 = 0x000A;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineIds {
    pub pe_machine: u16,
    pub elf_machine: u16,
    /// ELF relocation types whose resolved values are absolute 64-bit
    /// words that must be rebased by a PE `IMAGE_REL_BASED_DIR64`
    /// fixup when the image is loaded away from its preferred base.
    /// Everything else (PC-relative instruction records in
    /// particular) must be left alone.
    pub absolute_reloc_types: &'static [u64],
}

/// Mapping from the build-script architecture name to the ELF/PE
/// machine identifiers and the set of absolute relocation types.
pub fn machine_ids_for(arch: &str) -> Option<MachineIds> {
    let ids = match arch {
        // riscv64: R_RISCV_64, R_RISCV_RELATIVE
        "riscv64" => (PE_MACHINE_RISCV64, ELF_MACHINE_RISCV64, &[2u64, 3u64] as &[u64]),
        // loongarch64: R_LARCH_64. The ISA has no RELATIVE record;
        // PC-relative pcalau12i pairs are fully resolved at link time.
        "loongarch64" => (
            PE_MACHINE_LOONGARCH64,
            ELF_MACHINE_LOONGARCH64,
            &[2u64] as &[u64],
        ),
        _ => return None,
    };
    Some(MachineIds {
        pe_machine: ids.0,
        elf_machine: ids.1,
        absolute_reloc_types: ids.2,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    /// Unsupported `arch` name given to [`convert`].
    UnsupportedArchitecture(String),
    /// The input is not a little-endian static ELF64 executable for
    /// the requested architecture, or its layout cannot be turned
    /// into a valid PE32+ image.
    NotUsableImage(String),
    /// The ELF and PE image would exceed the tool's size limit.
    ImageTooLarge,
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConvertError::UnsupportedArchitecture(arch) => {
                write!(f, "unsupported architecture: {arch}")
            }
            ConvertError::NotUsableImage(what) => write!(f, "not a usable UEFI image: {what}"),
            ConvertError::ImageTooLarge => write!(f, "image exceeds the 512 MiB size limit"),
        }
    }
}

impl std::error::Error for ConvertError {}

fn u16_at(bytes: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(off..off.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32_at(bytes: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(off..off.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn u64_at(bytes: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(off..off.checked_add(8)?)?.try_into().ok()?,
    ))
}
fn put16(bytes: &mut [u8], off: usize, value: u16) {
    bytes[off..off + 2].copy_from_slice(&value.to_le_bytes());
}
fn put32(bytes: &mut [u8], off: usize, value: u32) {
    bytes[off..off + 4].copy_from_slice(&value.to_le_bytes());
}
fn put64(bytes: &mut [u8], off: usize, value: u64) {
    bytes[off..off + 8].copy_from_slice(&value.to_le_bytes());
}
fn align(value: u64, alignment: u64) -> Option<u64> {
    Some(value.checked_add(alignment.checked_sub(1)?)? & !(alignment - 1))
}
fn as32(value: u64) -> Option<u32> {
    value.try_into().ok()
}

struct Segment {
    va: u64,
    end: u64,
    offset: usize,
    filesz: usize,
    flags: u32,
}
struct Section {
    va: u64,
    end: u64,
    flags: u32,
    data: Vec<u8>,
}

/// One ELF section header, limited to the fields the relocation and
/// GOT walks need.
#[derive(Clone)]
struct ElfSection {
    name: String,
    sh_type: u32,
    sh_flags: u64,
    sh_addr: u64,
    sh_offset: u64,
    sh_size: u64,
    /// sh_info: for SHT_RELA sections, the index of the target section.
    sh_info: u32,
}

struct ElfView<'a> {
    bytes: &'a [u8],
    entry: u64,
    ids: MachineIds,
    segments: Vec<Segment>,
    sections: Vec<ElfSection>,
}

/// Parse and validate the ELF headers. Returns `None` for a structurally
/// valid file whose program headers are unusable, `Some(Err)` with a
/// reason for shape errors, and `Some(Ok)` on success.
fn parse_elf<'a>(
    bytes: &'a [u8],
    arch: &str,
) -> Option<Result<ElfView<'a>, ConvertError>> {
    let ids = machine_ids_for(arch)?;
    let bad = |what: String| Some(Err(ConvertError::NotUsableImage(what)));
    if bytes.len() < 64
        || bytes.get(..7) != Some(&b"\x7fELF\x02\x01\x01"[..])
        || u16_at(bytes, 16) != Some(2) // ET_EXEC
        || u16_at(bytes, 18) != Some(ids.elf_machine)
        || u32_at(bytes, 20) != Some(1) // little-endian ELF
        || u16_at(bytes, 52) != Some(64)
    {
        return bad(format!(
            "input is not a little-endian static ELF64 executable for {arch}"
        ));
    }
    let entry = u64_at(bytes, 24).unwrap_or(0);
    let phoff = usize::try_from(u64_at(bytes, 32).unwrap_or(u64::MAX)).ok()?;
    let phsize = usize::from(u16_at(bytes, 54).unwrap_or(0));
    let phnum = usize::from(u16_at(bytes, 56).unwrap_or(0));
    let phend = phoff.checked_add(phnum.checked_mul(phsize)?)?;
    if phsize < 56 || phoff < 64 || phnum == 0 || phend > bytes.len() {
        return bad("invalid ELF program header table".to_string());
    }
    let mut segments = Vec::new();
    for i in 0..phnum {
        let off = phoff + i * phsize;
        if u32_at(bytes, off) != Some(1) {
            continue; // not PT_LOAD
        }
        let flags = u32_at(bytes, off + 4).unwrap_or(0);
        let file_off = usize::try_from(u64_at(bytes, off + 8).unwrap_or(u64::MAX)).ok()?;
        let va = u64_at(bytes, off + 16).unwrap_or(0);
        let filesz = usize::try_from(u64_at(bytes, off + 32).unwrap_or(u64::MAX)).ok()?;
        let memsz = u64_at(bytes, off + 40).unwrap_or(0);
        if filesz as u64 > memsz || file_off.checked_add(filesz)? > bytes.len() {
            return bad("PT_LOAD segment exceeds the input file".to_string());
        }
        if memsz == 0 {
            continue;
        }
        let end = va.checked_add(memsz)?;
        segments.push(Segment {
            va,
            end,
            offset: file_off,
            filesz,
            flags,
        });
    }
    segments.sort_by_key(|s| s.va);
    if segments.is_empty()
        || segments.windows(2).any(|s| s[0].end > s[1].va)
        || !segments
            .iter()
            .any(|s| s.flags & 1 != 0 && entry >= s.va && entry < s.va + s.filesz as u64)
    {
        return bad(format!(
            "entry point 0x{entry:x} is not inside an executable, file-backed PT_LOAD segment"
        ));
    }

    // Section header table (needed for the relocation and GOT walks;
    // an image stripped down to program headers simply yields none).
    let mut sections = Vec::new();
    let shoff = usize::try_from(u64_at(bytes, 40).unwrap_or(u64::MAX)).ok()?;
    let shentsize = usize::from(u16_at(bytes, 58).unwrap_or(0));
    let shnum = usize::from(u16_at(bytes, 60).unwrap_or(0));
    let shstrndx = usize::from(u16_at(bytes, 62).unwrap_or(0));
    if shentsize >= 64
        && shnum > 0
        && shstrndx < shnum
        && shoff.checked_add(shnum.checked_mul(shentsize)?)? <= bytes.len()
    {
        let sh_at = |index: usize| -> Option<&[u8]> {
            Some(bytes.get(shoff + index * shentsize..shoff + (index + 1) * shentsize)?)
        };
        let str_hdr = sh_at(shstrndx)?;
        let str_off = usize::try_from(u64_at(str_hdr, 24).unwrap_or(u64::MAX)).ok()?;
        let str_size = usize::try_from(u64_at(str_hdr, 32).unwrap_or(0)).ok()?;
        let strtab = bytes.get(str_off..str_off.checked_add(str_size)?)?;
        let name_at = |name_off: usize| -> String {
            strtab
                .get(name_off..)
                .and_then(|raw| raw.split(|&b| b == 0).next())
                .and_then(|raw| core::str::from_utf8(raw).ok())
                .unwrap_or("")
                .to_string()
        };
        for index in 0..shnum {
            let Some(hdr) = sh_at(index) else { break };
            sections.push(ElfSection {
                name: name_at(u32_at(hdr, 0).unwrap_or(u32::MAX) as usize),
                sh_type: u32_at(hdr, 4).unwrap_or(0),
                sh_flags: u64_at(hdr, 8).unwrap_or(0),
                sh_addr: u64_at(hdr, 16).unwrap_or(0),
                sh_offset: u64_at(hdr, 24).unwrap_or(0),
                sh_size: u64_at(hdr, 32).unwrap_or(0),
                sh_info: u32_at(hdr, 44).unwrap_or(0),
            });
        }
    }
    Some(Ok(ElfView {
        bytes,
        entry,
        ids,
        segments,
        sections,
    }))
}

/// Collect the RVAs of every file-backed absolute 64-bit word that
/// must be rebased by the PE loader when the image is not loaded at
/// its preferred base. `None` means the walk hit an internal
/// inconsistency (malformed section table).
fn absolute_relocation_rvas(elf: &ElfView<'_>, image_base: u64) -> Option<Vec<u32>> {
    let mut rvas: BTreeSet<u32> = BTreeSet::new();

    // 1. Statically kept relocation records (--emit-relocs). Records
    //    for non-allocated targets (debug info) are irrelevant.
    for section in &elf.sections {
        if section.sh_type != 4 || !section.name.starts_with(".rela.") {
            continue; // SHT_RELA named .rela.<target>
        }
        let Some(target) = elf.sections.get(section.sh_info as usize) else {
            continue;
        };
        // Only file-backed allocated sections carry image data whose
        // 64-bit words must move with the image. NOBITS (.bss)
        // targets hold zeros in the file, so a DIR64 fixup there
        // would compute delta instead of value + delta — skip them.
        if target.sh_type != 1 || target.sh_flags & 0x2 == 0 {
            continue;
        }
        let rela_off = usize::try_from(section.sh_offset).ok()?;
        let rela_size = usize::try_from(section.sh_size).ok()?;
        let entries = rela_size / 24;
        for entry in 0..entries {
            let off = rela_off.checked_add(entry.checked_mul(24)?)?;
            let r_offset = u64_at(elf.bytes, off)?;
            let info = u64_at(elf.bytes, off + 8)?;
            if !elf.ids.absolute_reloc_types.contains(&(info & 0xffff_ffff)) {
                continue;
            }
            let target_end = target.sh_addr.checked_add(target.sh_size)?;
            if r_offset < target.sh_addr
                || r_offset.checked_add(8)? > target_end
                || r_offset < image_base
            {
                continue;
            }
            rvas.insert(u32::try_from(r_offset - image_base).ok()?);
        }
    }

    // 2. GOT slots resolved to link-time absolute addresses. A static
    //    non-PIE link emits no relocation record for them, so the
    //    record walk above cannot see them. Every non-zero slot holds
    //    an address inside this image by definition of the GOT; zero
    //    slots (weak undefined symbols) and values below the image
    //    base are left untouched.
    for section in &elf.sections {
        if section.sh_type != 1 || section.sh_flags & 0x2 == 0 {
            continue;
        }
        if !(section.name == ".got" || section.name == ".got.plt") {
            continue;
        }
        let slots = usize::try_from(section.sh_size / 8).unwrap_or(0);
        for slot in 0..slots {
            let off = usize::try_from(section.sh_offset).ok()? + slot * 8;
            let value = u64_at(elf.bytes, off)?;
            // Zero slots hold weak undefined symbols and must not be
            // rebased; the comparison also covers values below the
            // image base when the image itself is linked at 0.
            if value == 0 || value < image_base {
                continue;
            }
            rvas.insert(u32::try_from(section.sh_addr + slot as u64 * 8 - image_base).ok()?);
        }
    }

    Some(rvas.into_iter().collect())
}

/// Convert a statically linked little-endian ELF64 into a PE32+ UEFI
/// application. Malformed, overlapping or oversized inputs are
/// rejected; the output keeps the ELF's linked virtual addresses.
pub fn convert(elf: &[u8], arch: &str) -> Result<Vec<u8>, ConvertError> {
    let Some(parsed) = parse_elf(elf, arch) else {
        return Err(ConvertError::UnsupportedArchitecture(arch.to_string()));
    };
    let view = parsed?;
    build_pe(&view).ok_or(ConvertError::ImageTooLarge)
}

/// Everything after header validation. `None` marks an arithmetic
/// overflow of the output image; specific consistency failures carry
/// their own error paths.
fn build_pe(elf: &ElfView<'_>) -> Option<Vec<u8>> {
    // PE ImageBase is 64 KiB aligned. Reserving one header page below
    // the first segment keeps every linked VA unchanged and keeps the
    // first section clear of the PE headers at RVA 0.
    let image_base = (elf.segments[0].va & !(PAGE - 1)).checked_sub(PAGE)? & !0xffff;

    // Merge PT_LOAD segments page by page. Segments sharing a
    // hardware page become one PE section with the union of their
    // permissions; distinct pages become distinct sections.
    let mut sections: Vec<Section> = Vec::new();
    for seg in &elf.segments {
        let page_va = seg.va & !(PAGE - 1);
        let page_end = align(seg.end, PAGE)?;
        let overlap = sections.last().is_some_and(|s| page_va < s.end);
        if !overlap {
            sections.push(Section {
                va: page_va,
                end: page_end,
                flags: seg.flags,
                data: Vec::new(),
            });
        }
        let section = sections.last_mut()?;
        section.end = section.end.max(page_end);
        section.flags |= seg.flags;
        if seg.filesz != 0 {
            let data_off = usize::try_from(seg.va.checked_sub(section.va)?).ok()?;
            let data_end = data_off.checked_add(seg.filesz)?;
            if data_end > MAX_OUTPUT {
                return None;
            }
            section.data.resize(data_end, 0);
            section.data[data_off..data_end]
                .copy_from_slice(&elf.bytes[seg.offset..seg.offset + seg.filesz]);
        }
    }
    let first_rva = sections.first()?.va.checked_sub(image_base)?;
    if first_rva < HEADERS as u64 {
        // The first section would sit inside the PE headers; link the
        // ELF at a base one page above the intended PE ImageBase
        // (`--image-base=<base> + 0x1000`).
        return None;
    }
    if sections.is_empty() {
        return None;
    }

    let size_of_image = as32(sections.last()?.end.checked_sub(image_base)?)?;
    let mut file_size = HEADERS;
    let mut raw_sizes = Vec::new();
    for section in &sections {
        let size = usize::try_from(align(section.data.len() as u64, PAGE)?).ok()?;
        file_size = file_size.checked_add(size)?;
        raw_sizes.push(size);
    }

    // One section header is reserved for the appended `.reloc`
    // section, and the whole header area must stay inside one page.
    let header_len = SECTIONS.checked_add(sections.len().checked_add(1)?.checked_mul(40)?)?;
    if header_len > HEADERS || file_size > MAX_OUTPUT {
        return None;
    }

    let mut pe = vec![0u8; file_size];
    pe[..2].copy_from_slice(b"MZ");
    put32(&mut pe, 0x3c, 0x80);
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    put16(&mut pe, COFF, elf.ids.pe_machine);
    put16(&mut pe, COFF + 2, sections.len().try_into().ok()?);
    put16(&mut pe, COFF + 16, 0xf0);
    put16(&mut pe, COFF + 18, COFF_CHARACTERISTICS);
    put16(&mut pe, OPT, 0x20b);
    let entry_rva = as32(elf.entry.checked_sub(image_base)?)?;
    put32(&mut pe, OPT + 0x10, entry_rva);
    let base_of_code = as32(
        sections
            .iter()
            .find(|s| s.flags & 1 != 0)
            .map(|s| s.va - image_base)?,
    )?;
    put32(&mut pe, OPT + 0x14, base_of_code);
    put64(&mut pe, OPT + 0x18, image_base);
    put32(&mut pe, OPT + 0x20, PAGE as u32);
    put32(&mut pe, OPT + 0x24, PAGE as u32);
    for field in [0x28, 0x2c, 0x30] {
        put16(&mut pe, OPT + field, 6);
        put16(&mut pe, OPT + field + 2, 1);
    }
    put32(&mut pe, OPT + 0x38, size_of_image);
    put32(&mut pe, OPT + 0x3c, HEADERS as u32);
    put16(&mut pe, OPT + 0x44, SUBSYSTEM_EFI_APPLICATION);
    // DllCharacteristics: DYNAMIC_BASE only when base relocations
    // exist (the directory index itself is filled in later).
    put16(&mut pe, OPT + 0x46, DYNAMIC_BASE);
    for (off, value) in [
        (0x48, 0x100000),
        (0x50, 0x1000),
        (0x58, 0x100000),
        (0x60, 0x1000),
    ] {
        put64(&mut pe, OPT + off, value);
    }
    put32(&mut pe, OPT + 0x6c, 16);

    let mut raw_off = HEADERS;
    let mut code_size = 0u32;
    let mut data_size = 0u32;
    let mut bss_size = 0u32;
    for (i, section) in sections.iter().enumerate() {
        let hdr = SECTIONS + i * 40;
        let raw_size = u32::try_from(raw_sizes[i]).ok()?;
        let mem_size = as32(section.end - section.va)?;
        let name: &[u8] = if section.flags & 1 != 0 {
            b".text"
        } else if section.flags & 2 != 0 {
            b".data"
        } else {
            b".rdata"
        };
        pe[hdr..hdr + name.len()].copy_from_slice(name);
        put32(&mut pe, hdr + 8, mem_size);
        put32(&mut pe, hdr + 12, as32(section.va - image_base)?);
        put32(&mut pe, hdr + 16, raw_size);
        put32(
            &mut pe,
            hdr + 20,
            if raw_size == 0 {
                0
            } else {
                raw_off.try_into().ok()?
            },
        );
        let mut characteristics = if section.flags & 1 != 0 {
            0x20 // IMAGE_SCN_CNT_CODE
        } else if raw_size == 0 {
            0x80 // IMAGE_SCN_CNT_UNINITIALIZED_DATA (.bss only)
        } else {
            0x40 // IMAGE_SCN_CNT_INITIALIZED_DATA
        };
        if section.flags & 4 != 0 {
            characteristics |= 0x4000_0000; // IMAGE_SCN_MEM_READ
        }
        if section.flags & 2 != 0 {
            characteristics |= 0x8000_0000; // IMAGE_SCN_MEM_WRITE
        }
        if section.flags & 1 != 0 {
            characteristics |= 0x2000_0000; // IMAGE_SCN_MEM_EXECUTE
        }
        put32(&mut pe, hdr + 36, characteristics);
        pe[raw_off..raw_off + section.data.len()].copy_from_slice(&section.data);
        raw_off += raw_sizes[i];
        if section.flags & 1 != 0 {
            code_size = code_size.checked_add(raw_size)?;
        } else {
            data_size = data_size.checked_add(raw_size)?;
        }
        bss_size = bss_size.checked_add(mem_size.saturating_sub(raw_size))?;
    }
    put32(&mut pe, OPT + 4, code_size);
    put32(&mut pe, OPT + 8, data_size);
    put32(&mut pe, OPT + 12, bss_size);

    // Base relocations. Every fixup must address a full 8-byte word
    // inside mapped section memory, otherwise the PE loader would
    // corrupt neighbouring instructions or data.
    let mut relocations = absolute_relocation_rvas(elf, image_base)?;
    if !relocations.is_empty() {
        let count = u16::from_le_bytes(pe[COFF + 2..COFF + 4].try_into().ok()?);
        relocations.sort_unstable();
        relocations.dedup();
        let ranges: Vec<(u64, u64)> = sections
            .iter()
            .map(|s| Some((s.va.checked_sub(image_base)?, s.end.checked_sub(image_base)?)))
            .collect::<Option<Vec<_>>>()?;
        for &rva in relocations.iter() {
            let start = u64::from(rva);
            let in_mapped = ranges
                .iter()
                .any(|&(lo, hi)| start >= lo && start.checked_add(8).is_some_and(|v| v <= hi));
            if !in_mapped {
                return None;
            }
        }
        let mut data = Vec::new();
        let mut i = 0;
        while i < relocations.len() {
            let page = u64::from(relocations[i]) & !0xfff;
            let block = data.len();
            data.extend_from_slice(&page.to_le_bytes());
            data.extend_from_slice(&0u32.to_le_bytes());
            while i < relocations.len() && u64::from(relocations[i]) & !0xfff == page {
                data.extend_from_slice(
                    &(IMAGE_REL_BASED_DIR64 << 12 | (relocations[i] & 0xfff) as u16).to_le_bytes(),
                );
                i += 1;
            }
            if (data.len() - block) % 4 != 0 {
                data.extend_from_slice(&0u16.to_le_bytes());
            }
            let size = u32::try_from(data.len() - block).ok()?;
            put32(&mut data, block + 4, size);
        }

        // The `.reloc` section is appended after every mapped section
        // so it never shares a page with image data.
        let rva = align(ranges.iter().map(|r| r.1).max()?, PAGE)?;
        let image_end = align(rva.checked_add(data.len() as u64)?, PAGE)?;
        let raw_off = usize::try_from(align(pe.len() as u64, PAGE)?).ok()?;
        let raw_size = usize::try_from(align(data.len() as u64, PAGE)?).ok()?;
        let final_size = raw_off.checked_add(raw_size)?;
        if final_size > MAX_OUTPUT {
            return None;
        }
        let image_size = as32(image_end)?;
        let reloc_rva = as32(rva)?;
        let raw_off32 = u32::try_from(raw_off).ok()?;
        let raw_size32 = u32::try_from(raw_size).ok()?;
        let data_size = u32::try_from(data.len()).ok()?;
        let new_count = u16::try_from(count.checked_add(1)?).ok()?;

        // All fallible validation is above; commit the new section atomically.
        pe.resize(final_size, 0);
        pe[raw_off..raw_off + data.len()].copy_from_slice(&data);
        let hdr = SECTIONS + usize::from(count) * 40;
        pe[hdr..hdr + 40].fill(0);
        pe[hdr..hdr + 6].copy_from_slice(b".reloc");
        put32(&mut pe, hdr + 8, data_size);
        put32(&mut pe, hdr + 12, reloc_rva);
        put32(&mut pe, hdr + 16, raw_size32);
        put32(&mut pe, hdr + 20, raw_off32);
        put32(&mut pe, hdr + 36, 0x4200_0040); // INITIALIZED_DATA | DISCARDABLE | READ
        put16(&mut pe, COFF + 2, new_count);
        let chars = u16::from_le_bytes(pe[COFF + 18..COFF + 20].try_into().ok()?) & !1;
        put16(&mut pe, COFF + 18, chars);
        let initialized = u32::from_le_bytes(pe[OPT + 8..OPT + 12].try_into().ok()?)
            .checked_add(raw_size32)?;
        put32(&mut pe, OPT + 8, initialized);
        put32(&mut pe, OPT + 0x38, image_size);
        // BaseRelocationTable data directory (index 5) at OPT + 0x98.
        put32(&mut pe, OPT + 0x98, reloc_rva);
        put32(&mut pe, OPT + 0x9c, data_size);
    }
    Some(pe)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assemble a minimal, structurally valid little-endian ELF64 with
    /// the given machine type: three PT_LOAD segments (R rodata,
    /// R+X text, RW data with a .bss tail), a `.rela.data` section
    /// holding one absolute 64-bit record, and a two-slot `.got`.
    pub(super) fn synthetic_elf(elf_machine: u16) -> Vec<u8> {
        const PH_OFF: u64 = 64;
        const PH_SIZE: u64 = 56;
        let base = 0x10000u64; // linked VA of the first LOAD
        let rodata_va = base;
        let rodata_off = 0x1000u64;
        let rodata_size = 0x100u64;
        let text_va = base + 0x1000;
        let text_off = rodata_off + rodata_size; // 0x1100
        let text_size = 0x200u64;
        let data_va = base + 0x2000;
        let data_off = text_off + text_size; // 0x1300
        let data_size = 0x40u64;
        let bss_size = 0x80u64;
        let got_off = data_off + data_size; // 0x1340
        let got_size = 0x10u64;
        let rela_off = got_off + got_size; // 0x1350
        let rela_size = 24u64;
        let sh_off = rela_off + rela_size; // 0x1368
        let shstr_off = sh_off + 7 * 64;
        let file_len = shstr_off + 96;

        let mut e = vec![0u8; file_len as usize];
        e[0..4].copy_from_slice(b"\x7fELF");
        e[4] = 2; // ELFCLASS64
        e[5] = 1; // little-endian
        e[6] = 1;
        put16(&mut e, 16, 2); // ET_EXEC
        put16(&mut e, 18, elf_machine);
        put32(&mut e, 20, 1);
        put64(&mut e, 24, text_va + 0x10); // entry inside .text
        put64(&mut e, 32, PH_OFF);
        put16(&mut e, 52, 64);
        put16(&mut e, 54, 56);
        put16(&mut e, 56, 3);
        put64(&mut e, 40, sh_off);
        put16(&mut e, 58, 64);
        put16(&mut e, 60, 7);
        put16(&mut e, 62, 6); // .shstrtab index

        // Program headers: PF_X=1, PF_W=2, PF_R=4.
        let mut ph = |index: usize, va: u64, off: u64, filesz: u64, memsz: u64, flags: u32| {
            let o = (PH_OFF + index as u64 * PH_SIZE) as usize;
            put32(&mut e, o, 1); // PT_LOAD
            put32(&mut e, o + 4, flags);
            put64(&mut e, o + 8, off);
            put64(&mut e, o + 16, va);
            put64(&mut e, o + 32, filesz);
            put64(&mut e, o + 40, memsz);
        };
        ph(0, rodata_va, rodata_off, rodata_size, rodata_size, 4);
        ph(1, text_va, text_off, text_size, text_size, 5);
        ph(2, data_va, data_off, data_size + got_size, data_size + bss_size, 6);

        // .data word targeted by the relocation record: an absolute
        // pointer into .rodata.
        put64(&mut e, data_off as usize, rodata_va + 0x20);
        // .got: slot 0 = zero (weak undefined), slot 1 = absolute address.
        put64(&mut e, (got_off + 8) as usize, text_va);

        // One R_RISCV_64-style record at .data offset 0 (type 2).
        let rela = rela_off as usize;
        put64(&mut e, rela, data_va); // r_offset
        put64(&mut e, rela + 8, (0 << 32) | 2); // r_info: symbol 0, type 2

        // Section headers: NULL, .data, .got, .rela.data, .text,
        // .rodata, .shstrtab.
        let names = "\0.data\0.got\0.rela.data\0.text\0.rodata\0.shstrtab\0";
        let shstr_len = names.len() as u64;
        e[(shstr_off as usize)..(shstr_off + shstr_len) as usize].copy_from_slice(names.as_bytes());
        let mut sh = |index: usize, name_off: u32, sh_type: u32, flags: u64, addr: u64, offset: u64, size: u64, info: u32| {
            let o = (sh_off + index as u64 * 64) as usize;
            put32(&mut e, o, name_off);
            put32(&mut e, o + 4, sh_type);
            put64(&mut e, o + 8, flags);
            put64(&mut e, o + 16, addr);
            put64(&mut e, o + 24, offset);
            put64(&mut e, o + 32, size);
            put64(&mut e, o + 40, 0); // link
            put32(&mut e, o + 44, info);
        };
        sh(0, 0, 0, 0, 0, 0, 0, 0);
        sh(1, 1, 1, 0x2 | 0x3, data_va, data_off, data_size, 0); // .data WA
        sh(2, 7, 1, 0x2 | 0x3, data_va + data_size, got_off, got_size, 0); // .got WA
        sh(3, 12, 4, 0, 0, rela_off, rela_size, 1); // .rela.data -> .data
        sh(4, 23, 1, 0x2 | 0x4, text_va, text_off, text_size, 0); // .text AX
        sh(5, 29, 1, 0x2, rodata_va, rodata_off, rodata_size, 0); // .rodata A
        sh(6, 37, 3, 0, 0, shstr_off, shstr_len, 0);
        e
    }

    fn word(pe: &[u8], off: usize) -> u64 {
        u64::from_le_bytes(pe[off..off + 8].try_into().unwrap())
    }
    fn u16v(pe: &[u8], off: usize) -> u16 {
        u16::from_le_bytes(pe[off..off + 2].try_into().unwrap())
    }
    fn u32v(pe: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(pe[off..off + 4].try_into().unwrap())
    }

    #[test]
    fn converts_synthetic_riscv64_elf() {
        let elf = synthetic_elf(ELF_MACHINE_RISCV64);
        let pe = convert(&elf, "riscv64").expect("conversion succeeds");
        assert_eq!(&pe[..2], b"MZ");
        assert_eq!(u32v(&pe, 0x3c), 0x80);
        assert_eq!(&pe[0x80..0x84], b"PE\0\0");
        assert_eq!(u16v(&pe, COFF), PE_MACHINE_RISCV64);
        assert_eq!(u16v(&pe, COFF + 18), COFF_CHARACTERISTICS);
        assert_eq!(u16v(&pe, OPT), 0x20b);
        assert_eq!(u16v(&pe, OPT + 0x44), SUBSYSTEM_EFI_APPLICATION);

        // ImageBase: one header page below the first LOAD page.
        let image_base = word(&pe, OPT + 0x18);
        assert_eq!(image_base, (0x10000u64 - 0x1000) & !0xffff);
        // Entry stays at its linked VA, expressed as an RVA.
        assert_eq!(u32v(&pe, OPT + 0x10), 0x11010);
        // Sections: .rdata, .text, .data (+bss tail), .reloc.
        let section_count = usize::from(u16v(&pe, COFF + 2));
        assert_eq!(section_count, 4);
        let names: Vec<Vec<u8>> = (0..section_count)
            .map(|i| pe[SECTIONS + i * 40..SECTIONS + i * 40 + 6].to_vec())
            .collect();
        let trimmed: Vec<&[u8]> = names
            .iter()
            .map(|n| &n[..n.iter().position(|&b| b == 0).unwrap_or(n.len())])
            .collect();
        assert_eq!(trimmed[0], b".rdata");
        assert_eq!(trimmed[1], b".text");
        assert_eq!(trimmed[2], b".data");
        assert_eq!(trimmed[3], b".reloc");
        // .data: file-backed .data plus a .bss virtual tail.
        assert_eq!(u32v(&pe, SECTIONS + 2 * 40 + 8), 0x1000); // VirtualSize
        assert_eq!(u32v(&pe, SECTIONS + 2 * 40 + 16), 0x1000); // SizeOfRawData
        // Relocation directory populated; two fixups are expected: the
        // .rela.data word and the non-zero .got slot.
        let reloc_hdr = SECTIONS + 3 * 40;
        let reloc_rva = u32v(&pe, reloc_hdr + 12);
        let raw = u32v(&pe, reloc_hdr + 20) as usize;
        let data_size = u32v(&pe, reloc_hdr + 8) as usize;
        assert_eq!(reloc_rva, u32v(&pe, OPT + 0x98));
        assert_eq!(data_size as u32, u32v(&pe, OPT + 0x9c));
        let block = &pe[raw..raw + data_size];
        let entries: Vec<u32> = (8..data_size)
            .step_by(2)
            .map(|o| u16v(block, o))
            .filter(|&e| e != 0)
            .map(|e| (u32v(block, 0) & !0xfff) | u32::from(e & 0xfff))
            .collect();
        assert_eq!(entries, vec![0x12000, 0x12048]);
    }

    #[test]
    fn loongarch64_machine_is_used() {
        let elf = synthetic_elf(ELF_MACHINE_LOONGARCH64);
        let pe = convert(&elf, "loongarch64").expect("conversion succeeds");
        assert_eq!(u16v(&pe, COFF), PE_MACHINE_LOONGARCH64);
    }

    #[test]
    fn machine_mismatch_is_rejected() {
        let elf = synthetic_elf(ELF_MACHINE_LOONGARCH64);
        assert_eq!(
            convert(&elf, "riscv64").unwrap_err(),
            ConvertError::NotUsableImage(
                "input is not a little-endian static ELF64 executable for riscv64".to_string()
            )
        );
    }

    #[test]
    fn unknown_architecture_is_rejected() {
        let elf = synthetic_elf(ELF_MACHINE_RISCV64);
        assert_eq!(
            convert(&elf, "mips64").unwrap_err(),
            ConvertError::UnsupportedArchitecture("mips64".to_string())
        );
    }

    #[test]
    fn entry_outside_executable_segment_is_rejected() {
        let mut elf = synthetic_elf(ELF_MACHINE_RISCV64);
        put64(&mut elf, 24, 0x10000 + 0x20); // inside .rodata, not .text
        assert!(convert(&elf, "riscv64").is_err());
    }

    #[test]
    fn truncated_header_is_rejected() {
        let elf = synthetic_elf(ELF_MACHINE_RISCV64);
        assert!(convert(&elf[..40], "riscv64").is_err());
        assert!(convert(&[], "riscv64").is_err());
    }
}

