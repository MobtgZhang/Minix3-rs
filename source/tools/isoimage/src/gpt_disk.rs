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
const ESP_SIZE: u64 = 32 * 1024 * 1024;   // 32 MiB
const MINIX_SIZE: u64 = 32 * 1024 * 1024; // 32 MiB
const GPT_HEADER_LBA: u64 = 1;
const GPT_ENTRIES_LBA: u64 = 2;
const GPT_ENTRY_COUNT: usize = 128;
const GPT_ENTRY_SIZE: usize = 128;
const FIRST_USABLE_LBA: u64 = 34;

/// Total disk size in bytes.
fn disk_size() -> u64 {
    SECTOR                 // LBA 0: protective MBR
    + SECTOR              // LBA 1: GPT header
    + 32 * SECTOR        // LBA 2-33: GPT partition entries
    + ESP_SIZE            // ESP
    + MINIX_SIZE         // Minix data partition
}

/// Build a GPT disk image from the system root tree.
pub fn build_gpt_image(
    _arch: &str,
    _system: &Path,
    out: &Path,
) -> std::io::Result<()> {
    let total = disk_size();

    let mut f = File::create(out)?;
    f.set_len(total)?;

    // ── Protective MBR ────────────────────────────────────────────────
    let mbr = make_protective_mbr(total / SECTOR);
    write_at(&mut f, 0, &mbr)?;

    // ── GPT Header ────────────────────────────────────────────────────
    let gpt_hdr = make_gpt_header(total / SECTOR);
    write_at(&mut f, SECTOR, &gpt_hdr)?;

    // ── GPT Partition Entries ─────────────────────────────────────────
    let mut entries = vec![0u8; GPT_ENTRY_COUNT * GPT_ENTRY_SIZE];

    // Entry 0: EFI System Partition (type EF00).
    make_esp_entry(ESP_PART_START, ESP_SIZE / SECTOR, &mut entries[..GPT_ENTRY_SIZE]);

    // Entry 1: Minix data partition (type 8080).
    make_minix_entry(MINIX_PART_START, MINIX_SIZE / SECTOR, &mut entries[GPT_ENTRY_SIZE..2 * GPT_ENTRY_SIZE]);

    write_at(&mut f, GPT_ENTRIES_LBA * SECTOR, &entries)?;

    // ── EFI System Partition (FAT32) ────────────────────────────────
    make_esp_fat32(&mut f, ESP_PART_START)?;

    // ── Minix v3 partition ───────────────────────────────────────────
    make_minix_part(&mut f, MINIX_PART_START, MINIX_SIZE)?;

    f.sync_all()?;
    Ok(())
}

// ─── Partition boundaries ────────────────────────────────────────────────────

fn esp_part_start() -> u64 { 34 * SECTOR }
fn minix_part_start() -> u64 { esp_part_start() + ESP_SIZE }

// ─── MBR ──────────────────────────────────────────────────────────────────

fn make_protective_mbr(total_sectors: u64) -> [u8; 512] {
    let mut mbr = [0u8; 512];
    // Boot signature.
    mbr[510] = 0x55;
    mbr[511] = 0xAA;

    // Partition entry 0: Protective MBR partition.
    mbr[0] = 0x00; // not bootable from MBR side
    mbr[4] = 0xEE; // EFI Protective partition type
    // Starting LBA = 1
    mbr[8] = 1;
    // Size = min(total_sectors, 0xFFFFFFFF)
    let size = total_sectors.min(0xFFFF_FFFF);
    mbr[12] = (size & 0xFF) as u8;
    mbr[13] = ((size >> 8) & 0xFF) as u8;
    mbr[14] = ((size >> 16) & 0xFF) as u8;
    mbr[15] = ((size >> 24) & 0xFF) as u8;

    mbr
}

// ─── GPT Header ────────────────────────────────────────────────────────────

fn make_gpt_header(total_sectors: u64) -> [u8; 512] {
    let mut h = [0u8; 512];

    // Signature "EFI PART" at offset 0.
    h[0..8].copy_from_slice(b"EFI PART");

    // Revision 2.0 at offset 8.
    h[8] = 2; h[9] = 0; h[10] = 0; h[11] = 0;

    // Header size = 92 at offset 12.
    h[12] = 92; h[13] = 0; h[14] = 0; h[15] = 0;

    // CRC32 of header (0 for now) at offset 16.
    h[20] = 0; h[21] = 0; h[22] = 0; h[23] = 0;

    // Current LBA = 1 at offset 24.
    write_u64(&mut h[24..32], 1);

    // Backup LBA = last sector at offset 32.
    let backup_lba = total_sectors - 1;
    write_u64(&mut h[32..40], backup_lba);

    // First usable LBA at offset 40.
    write_u64(&mut h[40..48], FIRST_USABLE_LBA);

    // Last usable LBA at offset 48.
    let last_usable = FIRST_USABLE_LBA
        + ESP_SIZE / SECTOR
        + MINIX_SIZE / SECTOR
        - 1;
    write_u64(&mut h[48..56], last_usable);

    // Disk GUID at offset 56 (16 bytes) – zeroed.

    // Partition entry LBA at offset 72.
    write_u64(&mut h[72..80], GPT_ENTRIES_LBA);

    // Number of partition entries at offset 80.
    write_u32(&mut h[80..84], GPT_ENTRY_COUNT as u32);

    // Size of partition entry at offset 84.
    write_u32(&mut h[84..88], GPT_ENTRY_SIZE as u32);

    // CRC of partition array at offset 88 (0 for now).

    h
}

// ─── Partition Entries ───────────────────────────────────────────────────────

fn make_esp_entry(start_lba: u64, sectors: u64, buf: &mut [u8]) {
    // Type GUID for EFI System Partition (EF00).
    // Standard GUID: 28732AC1-1FF8-D211-BA4B-00A0C93EC93B
    // But for simplicity we use the Microsoft Basic Data partition GUID
    // and mark it as ESP in the attributes.
    // Actually, use the true ESP GUID bytes (little-endian).
    let esp_guid = [
        0xC1, 0x2A, 0x73, 0x28, // first 4 bytes of type GUID (LE)
        0xF8, 0x1F, 0x11, 0xD2,
        0xBA, 0x4B, 0x00, 0xA0,
        0xC9, 0x3E, 0xC9, 0x3B,
    ];
    buf[0..16].copy_from_slice(&esp_guid);

    // Unique partition GUID (zeros).
    // (Could use a random GUID in a full implementation.)

    // Start LBA at offset 32.
    write_u64(&mut buf[32..40], start_lba / SECTOR);

    // Last LBA at offset 40.
    write_u64(&mut buf[40..48], start_lba / SECTOR + sectors - 1);

    // Attribute flags: bit 0 = required partition, bit 2 = ESP.
    write_u64(&mut buf[48..56], 0x0000_0000_0000_0002);

    // Partition name (UTF-16LE, 36 code units).
    let name = "EFI System Partition";
    let utf16: Vec<u8> = name
        .encode_utf16()
        .take(35)
        .flat_map(|c| c.to_le_bytes())
        .collect();
    buf[56..56 + utf16.len()].copy_from_slice(&utf16);
}

fn make_minix_entry(start_lba: u64, sectors: u64, buf: &mut [u8]) {
    // Type GUID for Minix (Linux/Minix filesystem type 0x8080).
    // We use the Linux filesystem GUID.
    let linux_guid = [
        0x00, 0x53, 0x4E, 0x4C, // "NSL\0" → actually use 0x0FC63DAF
        0xAF, 0x63, 0xFC, 0x0F,
        0x84, 0x85, 0x9E, 0x5D,
        0x44, 0x5B, 0x44, 0xB5,
    ];
    buf[0..16].copy_from_slice(&linux_guid);

    // Start LBA at offset 32.
    write_u64(&mut buf[32..40], start_lba / SECTOR);

    // Last LBA at offset 40.
    write_u64(&mut buf[40..48], start_lba / SECTOR + sectors - 1);

    // Attributes.
    write_u64(&mut buf[48..56], 0);

    // Partition name.
    let name = "Minix Data";
    let utf16: Vec<u8> = name
        .encode_utf16()
        .take(35)
        .flat_map(|c| c.to_le_bytes())
        .collect();
    buf[56..56 + utf16.len()].copy_from_slice(&utf16);
}

// ─── FAT32 ESP ─────────────────────────────────────────────────────────────

fn make_esp_fat32(f: &mut File, offset: u64) -> std::io::Result<()> {
    let esp_bytes = ESP_SIZE as usize;
    let mut esp = vec![0u8; esp_bytes];

    // ── BPB (BIOS Parameter Block) – bytes 0–87 ────────────────────────
    // Jump boot (3 bytes).
    esp[0] = 0xEB; esp[1] = 0xFE; esp[2] = 0x90;
    // OEM name.
    esp[3..11].copy_from_slice(b"MSWIN4.1");
    // Bytes per sector (2 bytes LE).
    esp[11] = 0x00; esp[12] = 0x02; // 512
    // Sectors per cluster (1 byte).
    esp[13] = 1;
    // Reserved sectors (2 bytes LE).
    esp[14] = 1; esp[15] = 0;
    // Number of FATs.
    esp[16] = 2;
    // Root entries (2 bytes LE) = 0 for FAT32.
    esp[17] = 0; esp[18] = 0;
    // Total sectors 16-bit (2 bytes LE) = 0 for FAT32.
    esp[19] = 0; esp[20] = 0;
    // Media descriptor.
    esp[21] = 0xF8;
    // FAT size 16-bit (2 bytes LE) = 0 for FAT32.
    esp[22] = 0; esp[23] = 0;
    // Sectors per track.
    esp[24] = 63; esp[25] = 0;
    // Number of heads.
    esp[26] = 255; esp[27] = 0;
    // Hidden sectors.
    esp[28] = 0; esp[29] = 0; esp[30] = 0; esp[31] = 0;
    // Total sectors 32-bit (4 bytes LE).
    let total_sec = esp_bytes as u32 / 512;
    esp[32] = (total_sec & 0xFF) as u8;
    esp[33] = ((total_sec >> 8) & 0xFF) as u8;
    esp[34] = ((total_sec >> 16) & 0xFF) as u8;
    esp[35] = ((total_sec >> 24) & 0xFF) as u8;

    // ── FAT32 Extended BPB – bytes 36–87 ──────────────────────────────
    // FAT32 size (4 bytes LE) = number of sectors per FAT.
    let fat32_size = 0x1000u32; // 4096 sectors = 2 MiB
    esp[36] = (fat32_size & 0xFF) as u8;
    esp[37] = ((fat32_size >> 8) & 0xFF) as u8;
    esp[38] = ((fat32_size >> 16) & 0xFF) as u8;
    esp[39] = ((fat32_size >> 24) & 0xFF) as u8;
    // Extended flags.
    esp[40] = 0; esp[41] = 0;
    // FS version (2 bytes).
    esp[42] = 0; esp[43] = 0;
    // Root cluster (4 bytes LE).
    esp[44] = 2; esp[45] = 0; esp[46] = 0; esp[47] = 0;
    // FSInfo sector (2 bytes LE) = 1.
    esp[48] = 1; esp[49] = 0;
    // Backup boot sector (2 bytes LE) = 6.
    esp[50] = 6; esp[51] = 0;
    // Reserved.
    esp[52..64].copy_from_slice(&[0u8; 12]);
    // Drive number.
    esp[64] = 0x80;
    // Reserved (FAT32).
    esp[65] = 0;
    // Boot signature.
    esp[66] = 0x29;
    // Volume ID.
    esp[67] = 0x78; esp[68] = 0x56; esp[69] = 0x34; esp[70] = 0x12;
    // Volume label.
    esp[71..82].copy_from_slice(b"NO NAME    ");
    // FS type.
    esp[82..90].copy_from_slice(b"FAT32   ");

    // ── Boot code / signature ───────────────────────────────────────────
    esp[510] = 0x55;
    esp[511] = 0xAA;

    // ── Copy boot sector to backup at sector 6 ─────────────────────────
    let backup = 6 * 512;
    if backup + 512 <= esp_bytes {
        esp[backup..backup + 512].copy_from_slice(&esp[..512]);
        esp[backup + 510] = 0x55;
        esp[backup + 511] = 0xAA;
    }

    // ── FSInfo sector (sector 1) ──────────────────────────────────────
    // FSInfo signature "RRaA".
    esp[512] = 0x52; esp[513] = 0x52; esp[514] = 0x41; esp[515] = 0x41;
    // Free cluster count (unknown = 0xFFFFFFFF).
    esp[516..520].copy_from_slice(&0xFFFF_FFFF_u32.to_le_bytes());
    // Next free cluster hint.
    esp[520..524].copy_from_slice(&0xFFFF_FFFF_u32.to_le_bytes());
    // Trail signature "rrAa".
    esp[508] = 0x72; esp[509] = 0x72; esp[510] = 0x41; esp[511] = 0x41;

    // Write ESP image to the file.
    write_at(f, offset, &esp)?;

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
