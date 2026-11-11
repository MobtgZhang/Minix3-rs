//! GPT disk image builder (ESP + Minix data partition).
//!
//! Produces a GPT disk image with:
//! - Protective MBR (LBA 0)
//! - GPT Header (LBA 1)
//! - GPT Partition Entries (LBA 2–33, 128 × 128-byte entries)
//! - EFI System Partition (ESP) – 32 MiB FAT32
//! - Minix data partition – 32 MiB (v3 superblock stub)

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

const SECTOR: u64 = 512;
const ESP_SIZE: u64 = 128 * 1024 * 1024;  // 128 MiB (kernel + servers + fonts)
const MINIX_SIZE: u64 = 32 * 1024 * 1024; // 32 MiB

/// Total disk size in bytes.
fn disk_size() -> u64 {
    2048 * SECTOR       // LBA 0-2047: MBR + reserved (1 MiB alignment)
    + ESP_SIZE          // ESP
    + MINIX_SIZE        // Minix data partition
}

/// Build a disk image (MBR partition table) from the system root tree.
///
/// Layout (1 MiB alignment, maximum firmware compatibility):
///   LBA 0            MBR
///   LBA 2048         EFI System Partition (FAT, type 0xEF)
///   ...              Minix data partition (type 0x83)
pub fn build_gpt_image(
    _arch: &str,
    system: &Path,
    out: &Path,
) -> std::io::Result<()> {
    let total = disk_size();

    let mut f = File::create(out)?;
    f.set_len(total)?;

    // ── MBR with two primary partitions ─────────────────────────────
    let mbr = make_mbr();
    write_at(&mut f, 0, &mbr)?;

    // ── EFI System Partition (FAT) ──────────────────────────────────
    eprintln!(
        "[image] formatting ESP at LBA {} ({} MiB) from {}",
        esp_part_start() / SECTOR,
        ESP_SIZE / 1024 / 1024,
        system.display()
    );
    make_esp_fat32(&mut f, esp_part_start(), system)?;
    eprintln!("[image] ESP populated");

    // ── Minix v3 partition ──────────────────────────────────────────
    make_minix_part(&mut f, minix_part_start(), MINIX_SIZE)?;
    eprintln!("[image] Minix partition written");

    f.sync_all()?;
    Ok(())
}

/// MBR partition table with an ESP and a Minix data partition.
fn make_mbr() -> [u8; 512] {
    let mut mbr = [0u8; 512];

    // Disk signature (optional but conventional).
    mbr[440..444].copy_from_slice(&0x4D33_5258u32.to_le_bytes());

    let mut entry = |slot: usize, ptype: u8, start_lba: u64, sectors: u64| {
        let off = 446 + slot * 16;
        mbr[off] = 0x00; // not active
        // CHS start/end: 0xFE 0xFF 0xFF (LBA addressed).
        mbr[off + 1] = 0xFE;
        mbr[off + 2] = 0xFF;
        mbr[off + 3] = 0xFF;
        mbr[off + 4] = ptype;
        mbr[off + 5] = 0xFE;
        mbr[off + 6] = 0xFF;
        mbr[off + 7] = 0xFF;
        mbr[off + 8..off + 12].copy_from_slice(&(start_lba as u32).to_le_bytes());
        mbr[off + 12..off + 16].copy_from_slice(&(sectors.min(0xFFFF_FFFF) as u32).to_le_bytes());
    };

    entry(0, 0xEF, esp_part_start() / SECTOR, ESP_SIZE / SECTOR);
    entry(1, 0x83, minix_part_start() / SECTOR, MINIX_SIZE / SECTOR);

    mbr[510] = 0x55;
    mbr[511] = 0xAA;
    mbr
}

// ─── Partition boundaries ────────────────────────────────────────────────────

fn esp_part_start() -> u64 { 2048 * SECTOR }

fn minix_part_start() -> u64 { esp_part_start() + ESP_SIZE }

// ─── MBR ──────────────────────────────────────────────────────────────────

// ─── GPT Header ────────────────────────────────────────────────────────────

/// Backup GPT header (points back to the primary).
/// CRC32 (IEEE 802.3), as required by the UEFI GPT specification.
// ─── Partition Entries ───────────────────────────────────────────────────────

// ─── FAT32 ESP ─────────────────────────────────────────────────────────────

fn make_esp_fat32(f: &mut File, offset: u64, system: &Path) -> std::io::Result<()> {
    // Build the ESP in memory with `fatfs`, then place it in the image.
    let mut esp = vec![0u8; ESP_SIZE as usize];
    {
        let mut cur = std::io::Cursor::new(&mut esp);
        fatfs::format_volume(&mut cur, fatfs::FormatVolumeOptions::new())?;
        let fs = fatfs::FileSystem::new(&mut cur, fatfs::FsOptions::new())?;
        copy_tree(&fs.root_dir(), system)?;
        fs.unmount()?;
    }
    write_at(f, offset, &esp)
}

/// Recursively copy a host directory tree into a FAT directory.
fn copy_tree<T: fatfs::ReadWriteSeek>(dir: &fatfs::Dir<'_, T>, src: &Path) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(src)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let path = entry.path();
        let ft = entry.file_type()?;
        if ft.is_dir() {
            let sub = dir.create_dir(&name)?;
            copy_tree(&sub, &path)?;
        } else if ft.is_file() {
            let mut file = dir.create_file(&name)?;
            let data = std::fs::read(&path)?;
            file.write_all(&data)?;
        }
    }
    Ok(())
}

// ─── Minix v3 partition ────────────────────────────────────────────────────

fn make_minix_part(f: &mut File, offset: u64, size: u64) -> std::io::Result<()> {
    // Zero out the partition first.
    let zero_block = vec![0u8; 1024 * 1024]; // 1 MiB zeroed region.
    write_at(f, offset, &zero_block)?;

    // ── Minix v3 superblock at offset 1024 within the partition ────────
    let mut sb = [0u8; 64];

    // s_ninodes (4 bytes LE) at offset 0.
    write_u32(&mut sb[0..4], 4096);

    // s_zones (4 bytes LE) at offset 4.
    let zone_count = (size / 1024) as u32;
    write_u32(&mut sb[4..8], zone_count);

    // s_imap_blocks (4 bytes LE) at offset 8.
    write_u32(&mut sb[8..12], 1);

    // s_zmap_blocks (4 bytes LE) at offset 12.
    write_u32(&mut sb[12..16], 1);

    // s_firstdatazone (4 bytes LE) at offset 16.
    write_u32(&mut sb[16..20], 3);

    // s_log_zone_size (4 bytes LE) at offset 20 = 0 (block size = 1 KB).
    write_u32(&mut sb[20..24], 0);

    // s_max_file_size (8 bytes LE) at offset 24.
    write_u64(&mut sb[24..32], 0x7FFF_FFFF_FFFF_FFFF);

    // s_magic (2 bytes LE) at offset 40 = 0x4D5A (Minix v3).
    sb[40] = 0x5A;
    sb[41] = 0x4D;

    // s_state (4 bytes LE) at offset 44 = 1 (VALID_FS).
    write_u32(&mut sb[44..48], 1);

    // Write superblock at byte 1024.
    write_at(f, offset + 1024, &sb)?;

    // ── Inode bitmap at byte 2048 ──────────────────────────────────────
    let mut imap = [0u8; 1024];
    imap[0] = 0x01; // inode 0 is always allocated (root)
    write_at(f, offset + 2048, &imap)?;

    // ── Zone bitmap at byte 3072 ───────────────────────────────────────
    let mut zmap = [0u8; 1024];
    zmap[0] = 0x01; // zone 0 is reserved
    write_at(f, offset + 3072, &zmap)?;

    Ok(())
}

// ─── Utility ───────────────────────────────────────────────────────────────

fn write_at(f: &mut File, offset: u64, data: &[u8]) -> std::io::Result<()> {
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(data)?;
    Ok(())
}

fn write_u32(buf: &mut [u8], val: u32) {
    buf.copy_from_slice(&val.to_le_bytes());
}

fn write_u64(buf: &mut [u8], val: u64) {
    buf.copy_from_slice(&val.to_le_bytes());
}
