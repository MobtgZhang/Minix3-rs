//! GPT disk: a FAT32 ESP and an empty MINIX v3 filesystem.
//! MFS structures follow upstream minix/fs/mfs/{super,type,mfsdir}.h.
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

const SECTOR: u64 = 512;
const ESP_SIZE: u64 = 128 * 1024 * 1024;
const MINIX_SIZE: u64 = 32 * 1024 * 1024;
const ENTRY_BYTES: usize = 128 * 128;
const ESP_START: u64 = 2048;
const MFS_START: u64 = ESP_START + ESP_SIZE / SECTOR;
const DISK_SECTORS: u64 = MFS_START + MINIX_SIZE / SECTOR + 33;
// GUIDs stored in GPT mixed-endian byte order.
const ESP_GUID: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];
const MFS_GUID: [u8; 16] = [
    0x38, 0x2a, 0x1b, 0x48, 0x61, 0x05, 0x0b, 0x42, 0xb7, 0x2a, 0xf1, 0xc4, 0x98, 0x8e, 0xfc, 0x16,
];

pub fn build_gpt_image(_arch: &str, system: &Path, out: &Path) -> io::Result<()> {
    let mut disk = File::create(out)?;
    disk.set_len(DISK_SECTORS * SECTOR)?;
    let mut mbr = [0u8; 512];
    mbr[446 + 4] = 0xee;
    mbr[447..450].copy_from_slice(&[0, 2, 0]);
    mbr[451..454].fill(0xff);
    mbr[454..458].copy_from_slice(&1u32.to_le_bytes());
    mbr[458..462].copy_from_slice(&((DISK_SECTORS - 1) as u32).to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xaa]);
    write_at(&mut disk, 0, &mbr)?;
    let entries = partition_entries();
    write_at(&mut disk, 2 * SECTOR, &entries)?;
    write_at(&mut disk, (DISK_SECTORS - 33) * SECTOR, &entries)?;
    write_at(&mut disk, SECTOR, &gpt_header(false, &entries))?;
    write_at(
        &mut disk,
        (DISK_SECTORS - 1) * SECTOR,
        &gpt_header(true, &entries),
    )?;
    let esp = esp_image(system)?;
    write_at(&mut disk, ESP_START * SECTOR, &esp)?;
    make_minix_part(&mut disk, MFS_START * SECTOR)?;
    disk.sync_all()
}

fn partition_entries() -> [u8; ENTRY_BYTES] {
    let mut entries = [0; ENTRY_BYTES];
    for (slot, guid, first, count, name) in [
        (0, ESP_GUID, ESP_START, ESP_SIZE / SECTOR, "EFI System"),
        (1, MFS_GUID, MFS_START, MINIX_SIZE / SECTOR, "MINIX data"),
    ] {
        let entry = &mut entries[slot * 128..(slot + 1) * 128];
        entry[..16].copy_from_slice(&guid);
        // Stable image-local partition IDs, distinct from the disk ID.
        entry[16..32].copy_from_slice(&[
            0x62,
            0x39,
            0x81,
            0x32,
            0x64,
            0x17,
            0x41,
            0x48,
            0xb1,
            0xe2,
            0,
            0,
            0,
            0,
            0,
            slot as u8 + 1,
        ]);
        entry[32..40].copy_from_slice(&first.to_le_bytes());
        entry[40..48].copy_from_slice(&(first + count - 1).to_le_bytes());
        for (index, ch) in name.encode_utf16().enumerate() {
            entry[56 + 2 * index..58 + 2 * index].copy_from_slice(&ch.to_le_bytes());
        }
    }
    entries
}

fn gpt_header(backup: bool, entries: &[u8]) -> [u8; 512] {
    let mut header = [0; 512];
    header[..8].copy_from_slice(b"EFI PART");
    header[8..12].copy_from_slice(&0x10000u32.to_le_bytes());
    header[12..16].copy_from_slice(&92u32.to_le_bytes());
    let (current, other, table) = if backup {
        (DISK_SECTORS - 1, 1, DISK_SECTORS - 33)
    } else {
        (1, DISK_SECTORS - 1, 2)
    };
    for (offset, value) in [
        (24, current),
        (32, other),
        (40, 34),
        (48, DISK_SECTORS - 34),
        (72, table),
    ] {
        header[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    header[56..72].copy_from_slice(&[
        0x62, 0x39, 0x81, 0x32, 0x64, 0x17, 0x41, 0x48, 0xb1, 0xe2, 0, 0, 0, 0, 0, 0,
    ]);
    header[80..84].copy_from_slice(&128u32.to_le_bytes());
    header[84..88].copy_from_slice(&128u32.to_le_bytes());
    header[88..92].copy_from_slice(&crc32(entries).to_le_bytes());
    let checksum = crc32(&header[..92]);
    header[16..20].copy_from_slice(&checksum.to_le_bytes());
    header
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Also used as the ISO's El Torito boot image: identical filesystem paths.
pub fn esp_image(system: &Path) -> io::Result<Vec<u8>> {
    let mut esp = vec![0; ESP_SIZE as usize];
    {
        let mut cursor = io::Cursor::new(&mut esp);
        fatfs::format_volume(
            &mut cursor,
            fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat32),
        )?;
        let fs = fatfs::FileSystem::new(&mut cursor, fatfs::FsOptions::new())?;
        copy_tree(&fs.root_dir(), system)?;
        fs.unmount()?;
    }
    Ok(esp)
}

fn copy_tree<T: fatfs::ReadWriteSeek>(dir: &fatfs::Dir<'_, T>, source: &Path) -> io::Result<()> {
    let mut entries = std::fs::read_dir(source)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 FAT path"))?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&dir.create_dir(&name)?, &entry.path())?;
        } else if kind.is_file() {
            io::copy(&mut File::open(entry.path())?, &mut dir.create_file(&name)?)?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported FAT file type",
            ));
        }
    }
    Ok(())
}

// Use 1 KiB blocks, supported by both upstream MFS v3 and fsck.minix.
const MFS_BLOCK: usize = 1024;
const MFS_INODES: usize = 512;
const MFS_ZONES: usize = MINIX_SIZE as usize / MFS_BLOCK;
const IMAP_BLOCKS: usize = (MFS_INODES + 1).div_ceil(MFS_BLOCK * 8);
const ZMAP_BLOCKS: usize = MFS_ZONES.div_ceil(MFS_BLOCK * 8);
const INODE_START: usize = 2 + IMAP_BLOCKS + ZMAP_BLOCKS;
const FIRST_DATA: usize = INODE_START + (MFS_INODES * 64).div_ceil(MFS_BLOCK);

fn make_minix_part(disk: &mut File, offset: u64) -> io::Result<()> {
    // File::create + set_len guarantees an initially zeroed partition.
    let mut metadata = vec![0u8; (FIRST_DATA + 1) * MFS_BLOCK];
    let sb = &mut metadata[1024..1056];
    sb[0..4].copy_from_slice(&(MFS_INODES as u32).to_le_bytes());
    sb[6..8].copy_from_slice(&(IMAP_BLOCKS as u16).to_le_bytes());
    sb[8..10].copy_from_slice(&(ZMAP_BLOCKS as u16).to_le_bytes());
    sb[10..12].copy_from_slice(&(FIRST_DATA as u16).to_le_bytes());
    sb[14..16].copy_from_slice(&1u16.to_le_bytes()); // MFSFLAG_CLEAN
    sb[16..20].copy_from_slice(&i32::MAX.to_le_bytes());
    sb[20..24].copy_from_slice(&(MFS_ZONES as u32).to_le_bytes());
    sb[24..26].copy_from_slice(&0x4d5au16.to_le_bytes());
    sb[28..30].copy_from_slice(&(MFS_BLOCK as u16).to_le_bytes());
    sb[30] = 0; // Format sub-version, not the MFS major version (mkfs.mfs).
                // Reserve bitmap bit zero, the root inode/zone, and all out-of-range bits.
    bitmap(
        &mut metadata[2 * MFS_BLOCK..(2 + IMAP_BLOCKS) * MFS_BLOCK],
        MFS_INODES + 1,
    );
    bitmap(
        &mut metadata[(2 + IMAP_BLOCKS) * MFS_BLOCK..INODE_START * MFS_BLOCK],
        MFS_ZONES - FIRST_DATA + 1,
    );
    let root = &mut metadata[INODE_START * MFS_BLOCK..INODE_START * MFS_BLOCK + 64];
    root[..2].copy_from_slice(&0o40755u16.to_le_bytes());
    root[2..4].copy_from_slice(&2u16.to_le_bytes());
    root[8..12].copy_from_slice(&128u32.to_le_bytes());
    root[24..28].copy_from_slice(&(FIRST_DATA as u32).to_le_bytes());
    let directory = &mut metadata[FIRST_DATA * MFS_BLOCK..];
    directory[..4].copy_from_slice(&1u32.to_le_bytes());
    directory[4] = b'.';
    directory[64..68].copy_from_slice(&1u32.to_le_bytes());
    directory[68..70].copy_from_slice(b"..");
    write_at(disk, offset, &metadata)
}

fn bitmap(bytes: &mut [u8], valid_bits: usize) {
    bytes[0] = 3;
    for bit in valid_bits..bytes.len() * 8 {
        bytes[bit / 8] |= 1 << (bit % 8);
    }
}

fn write_at(file: &mut File, offset: u64, bytes: &[u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_ieee_check_vector() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn primary_and_backup_gpt_are_consistent() {
        let entries = partition_entries();
        let primary = gpt_header(false, &entries);
        let backup = gpt_header(true, &entries);
        for mut header in [primary, backup] {
            let checksum = u32::from_le_bytes(header[16..20].try_into().unwrap());
            header[16..20].fill(0);
            assert_eq!(checksum, crc32(&header[..92]));
            assert_eq!(
                u32::from_le_bytes(header[88..92].try_into().unwrap()),
                crc32(&entries)
            );
        }
        assert_eq!(&primary[24..32], &backup[32..40]);
        assert_eq!(&primary[32..40], &backup[24..32]);
        let last_data_lba = u64::from_le_bytes(entries[168..176].try_into().unwrap());
        assert!(last_data_lba < DISK_SECTORS - 33);
    }
}
