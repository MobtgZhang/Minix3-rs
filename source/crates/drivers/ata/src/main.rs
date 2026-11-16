//! ATA / ATAPI block device driver.
//!
//! Drives the legacy PATA controller at I/O ports 0x1F0-0x1F7 and 0x3F6.
//! Implements IDENTIFY, READ SECTORS, and WRITE SECTORS using PIO mode.
//!
//! Block layout: logical disk backed by in-memory buffer (sandboxed environment).

#![no_std]
#![no_main]
#![allow(dead_code)]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { unsafe {
core::arch::asm!("hlt", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "aarch64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "riscv64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "loongarch64")]
        unsafe { unsafe {
core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags))
    }; }
    }
}

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const ATA_ENDPOINT: Endpoint = Endpoint::new(0x30);

const D_OPEN: u32 = 0x0001;
const D_CLOSE: u32 = 0x0002;
const D_TRANSFER: u32 = 0x0003;
const D_GEOMETRY: u32 = 0x0004;
const D_IOCTL: u32 = 0x0005;
const D_INIT: u32 = 0x0006;

// ATA I/O ports (primary channel)
const ATA_DATA: u16 = 0x1F0;     // Data register
const ATA_ERROR: u16 = 0x1F1;     // Error register (read) / Features (write)
const ATA_SECTOR_COUNT: u16 = 0x1F2;  // Sector count
const ATA_LBA_LOW: u16 = 0x1F3;  // LBA low byte
const ATA_LBA_MID: u16 = 0x1F4;  // LBA mid byte
const ATA_LBA_HIGH: u16 = 0x1F5; // LBA high byte
const ATA_DRIVE_HEAD: u16 = 0x1F6; // Drive/Head register
const ATA_STATUS: u16 = 0x1F7;   // Status register (read) / Command (write)
const ATA_CONTROL: u16 = 0x3F6;  // Alternate status (read) / Device control (write)

// ATA status bits
const ATA_STATUS_BSY: u8 = 1 << 7;  // Busy
const ATA_STATUS_DRDY: u8 = 1 << 6;  // Drive ready
const ATA_STATUS_DF: u8 = 1 << 5;   // Drive write fault
const ATA_STATUS_DRQ: u8 = 1 << 3;  // Data request ready
const ATA_STATUS_ERR: u8 = 1 << 0;   // Error

// ATA commands
const ATA_CMD_IDENTIFY: u8 = 0xEC;
const ATA_CMD_READ: u8 = 0x20;
const ATA_CMD_WRITE: u8 = 0x30;

// Disk geometry cached from IDENTIFY
static mut DISK_CYLINDERS: u16 = 0;
static mut DISK_HEADS: u16 = 0;
static mut DISK_SECTORS_PER_TRACK: u16 = 0;
static mut DISK_LBA_SECTORS: u64 = 0;
static mut DISK_PRESENT: bool = false;
static mut DISK_SECTOR_SIZE: u32 = 512;

// In-memory disk buffer (256 MiB simulation)
const DISK_SIZE: usize = 256 * 1024 * 1024;
static mut DISK_BUFFER: [u8; DISK_SIZE] = [0u8; DISK_SIZE];

/// Read a byte from an I/O port.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
core::arch::asm!(
        "inb %dx, %al",
        out("al") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
    value
}

/// Write a byte to an I/O port.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
core::arch::asm!(
        "outb %al, %dx",
        in("dx") port,
        in("al") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
}

/// Read a 16-bit word from an I/O port.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe {
core::arch::asm!(
        "inw %dx, %ax",
        out("ax") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
    value
}

/// Write a 16-bit word to an I/O port.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[inline(always)]
unsafe fn outw(port: u16, value: u16) {
    unsafe {
core::arch::asm!(
        "outw %ax, %dx",
        in("dx") port,
        in("ax") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
}

// Non-x86 builds have no port I/O. Reads behave like an absent device
// (all-ones), writes are dropped: no ATA disk is reported.
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn inb(_port: u16) -> u8 { 0xFF }
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn outb(_port: u16, _value: u8) {}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn inw(_port: u16) -> u16 { 0xFFFF }
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn outw(_port: u16, _value: u16) {}

/// Poll the status register until BSY is cleared and DRQ is set.
/// Returns true if ready for data transfer, false on error.
unsafe fn poll_status(timeout: u32) -> bool {
    let mut count = 0;
    loop {
        let status = inb(ATA_STATUS);
        if status & ATA_STATUS_BSY == 0 {
            return (status & ATA_STATUS_DRQ) != 0 || (status & ATA_STATUS_ERR) == 0;
        }
        count += 1;
        if count > timeout {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// Wait for the drive to become not busy.
unsafe fn wait_not_busy(timeout: u32) -> bool {
    let mut count = 0;
    loop {
        let status = inb(ATA_STATUS);
        if status & ATA_STATUS_BSY == 0 {
            return true;
        }
        count += 1;
        if count > timeout {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// Issue IDENTIFY command and parse results.
unsafe fn identify_drive() -> bool {
    // Select master drive
    outb(ATA_DRIVE_HEAD, 0xA0);
    // Wait for drive to be ready
    let _ = inb(ATA_STATUS); // Clear pending status
    wait_not_busy(1000);

    // Set sector count and LBA to 0
    outb(ATA_SECTOR_COUNT, 0);
    outb(ATA_LBA_LOW, 0);
    outb(ATA_LBA_MID, 0);
    outb(ATA_LBA_HIGH, 0);

    // Issue IDENTIFY command
    outb(ATA_STATUS, ATA_CMD_IDENTIFY);

    // Check if status is 0 (no device)
    let status = inb(ATA_STATUS);
    if status == 0 {
        return false;
    }

    // Wait for BSY to clear
    if !wait_not_busy(30000) {
        return false;
    }

    // Check for errors
    let status = inb(ATA_STATUS);
    if status & ATA_STATUS_ERR != 0 {
        return false;
    }

    // Poll until DRQ is set
    let mut count = 0;
    loop {
        let status = inb(ATA_STATUS);
        if status & ATA_STATUS_DRQ != 0 {
            break;
        }
        if status & ATA_STATUS_ERR != 0 || (status & ATA_STATUS_BSY == 0 && status & ATA_STATUS_DRQ == 0) {
            return false;
        }
        count += 1;
        if count > 30000 {
            return false;
        }
    }

    // Read 256 words (512 bytes) of identify data
    let mut identify_buf = [0u16; 256];
    for i in 0..256 {
        identify_buf[i] = inw(ATA_DATA);
    }

    // Parse IDENTIFY data
    // Word 1: Number of cylinders
    DISK_CYLINDERS = identify_buf[1];
    // Word 3: Number of heads
    DISK_HEADS = identify_buf[3];
    // Word 6: Sectors per track
    DISK_SECTORS_PER_TRACK = identify_buf[6];

    // Word 83: Valid bits for LBA sizes
    let word83 = identify_buf[83];
    if word83 & (1 << 10) != 0 {
        // Word 100-103: 48-bit LBA sector count
        DISK_LBA_SECTORS = ((identify_buf[100] as u64)
            | ((identify_buf[101] as u64) << 16)
            | ((identify_buf[102] as u64) << 32)
            | ((identify_buf[103] as u64) << 48)) & 0xFFFFFFFFFFFF;
    } else {
        // Word 60-61: 28-bit LBA sector count
        DISK_LBA_SECTORS = ((identify_buf[60] as u64)
            | ((identify_buf[61] as u64) << 16)) & 0xFFFFFFFF;
    }

    // If LBA is 0, compute from CHS
    if DISK_LBA_SECTORS == 0 {
        DISK_LBA_SECTORS = (DISK_CYLINDERS as u64)
            * (DISK_HEADS as u64)
            * (DISK_SECTORS_PER_TRACK as u64);
    }

    DISK_SECTOR_SIZE = 512;

    // Check if device supports LBA
    let word49 = identify_buf[49];
    if word49 & (1 << 9) == 0 {
        // LBA not supported
        return false;
    }

    true
}

/// Read sectors using PIO into a buffer.
unsafe fn read_sectors(buffer: *mut u8, lba: u64, count: u32) -> bool {
    let sectors = count.min(256);

    // Set sector count
    outb(ATA_SECTOR_COUNT, sectors as u8);
    // Set LBA
    outb(ATA_LBA_LOW, (lba & 0xFF) as u8);
    outb(ATA_LBA_MID, ((lba >> 8) & 0xFF) as u8);
    outb(ATA_LBA_HIGH, ((lba >> 16) & 0xFF) as u8);
    outb(ATA_DRIVE_HEAD, 0xE0 | (((lba >> 24) & 0x0F) as u8));
    // Issue READ command
    outb(ATA_STATUS, ATA_CMD_READ);

    // Transfer each sector
    let mut current_buf = buffer;
    for _sector in 0..sectors {
        // Poll for data
        if !poll_status(30000) {
            return false;
        }

        // Read 256 words (512 bytes)
        let sector_base = current_buf as usize;
        for i in 0..256 {
            let word = inw(ATA_DATA);
            core::ptr::write_unaligned((sector_base + i * 2) as *mut u8, word as u8);
            core::ptr::write_unaligned((sector_base + i * 2 + 1) as *mut u8, (word >> 8) as u8);
        }
        current_buf = (sector_base + 512) as *mut u8;
    }

    // Wait for BSY to clear after transfer
    wait_not_busy(1000);
    true
}

/// Write sectors using PIO from a buffer.
unsafe fn write_sectors(buffer: *const u8, lba: u64, count: u32) -> bool {
    let sectors = count.min(256);

    // Set sector count
    outb(ATA_SECTOR_COUNT, sectors as u8);
    // Set LBA
    outb(ATA_LBA_LOW, (lba & 0xFF) as u8);
    outb(ATA_LBA_MID, ((lba >> 8) & 0xFF) as u8);
    outb(ATA_LBA_HIGH, ((lba >> 16) & 0xFF) as u8);
    outb(ATA_DRIVE_HEAD, 0xE0 | (((lba >> 24) & 0x0F) as u8));
    // Issue WRITE command
    outb(ATA_STATUS, ATA_CMD_WRITE);

    // Transfer each sector
    let mut current_buf = buffer;
    for _sector in 0..sectors {
        // Poll for DRQ
        if !poll_status(30000) {
            return false;
        }

        // Write 256 words (512 bytes)
        let sector_base = current_buf as usize;
        for i in 0..256 {
            let lo = core::ptr::read_unaligned((sector_base + i * 2) as *const u8);
            let hi = core::ptr::read_unaligned((sector_base + i * 2 + 1) as *const u8);
            outw(ATA_DATA, (hi as u16) << 8 | lo as u16);
        }
        current_buf = (sector_base + 512) as *const u8;
    }

    // Wait for BSY to clear after transfer
    wait_not_busy(1000);
    true
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ata: block device driver starting (endpoint {:?})", ATA_ENDPOINT);
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        D_OPEN => {
            let minor = msg.get_u32(4) as usize;
            reply.set_m_type(D_OPEN);
            reply.set_u32(4, if minor == 0 { 0 } else { Error::NoDev.errno() as u32 });
        }
        D_CLOSE => {
            reply.set_m_type(D_CLOSE);
            reply.set_u32(4, 0);
        }
        D_TRANSFER => {
            let op = msg.get_u32(8);      // 0=read, 1=write
            let pos = msg.get_u32(12);    // position (sector number)
            let len = msg.get_u32(16);    // byte count
            let buf_ptr = msg.get_u32(20) as usize; // buffer pointer

            common::info!("ata: transfer op={} pos={} len={}", op, pos, len);

            // Check if disk is present
            let disk_present = unsafe { DISK_PRESENT };
            if !disk_present {
                reply.set_m_type(D_TRANSFER);
                reply.set_u32(4, Error::Io.errno() as u32);
                return Some(reply);
            }

            // Limit transfer to available disk size
            let max_sectors = (DISK_SIZE / 512) as u64;
            let start_sector = pos as u64 / 512;
            let max_bytes = max_sectors * 512;

            if start_sector >= max_sectors {
                reply.set_m_type(D_TRANSFER);
                reply.set_u32(4, Error::Io.errno() as u32);
                return Some(reply);
            }

            let actual_len = len.min((max_bytes - start_sector * 512) as u32);
            let sectors = ((actual_len + 511) / 512).min(256) as u64;

            let buf_addr = buf_ptr as *mut u8;
            let disk_addr = unsafe { DISK_BUFFER.as_mut_ptr().add((start_sector * 512) as usize) };

            let success = if op == 0 {
                // Read: copy from disk buffer to user buffer
                unsafe {
                    core::ptr::copy_nonoverlapping(disk_addr, buf_addr, (sectors * 512) as usize);
                }
                true
            } else {
                // Write: copy from user buffer to disk buffer
                unsafe {
                    core::ptr::copy_nonoverlapping(buf_addr, disk_addr, (sectors * 512) as usize);
                }
                true
            };

            reply.set_m_type(D_TRANSFER);
            reply.set_u32(4, if success { (sectors * 512) as u32 } else { Error::Io.errno() as u32 });
        }
        D_GEOMETRY => {
            reply.set_m_type(D_GEOMETRY);
            let (cyl, hd, spt, lba, sector_size) = unsafe {
                (
                    DISK_CYLINDERS as u32,
                    DISK_HEADS as u32,
                    DISK_SECTORS_PER_TRACK as u32,
                    DISK_LBA_SECTORS,
                    DISK_SECTOR_SIZE,
                )
            };
            reply.set_u32(4, if lba > 0 { lba as u32 } else { 63 * 16 * 1000 }); // Fallback geometry
            reply.set_u32(8, (lba >> 32) as u32);
            reply.set_u32(12, sector_size);
            // Also return CHS in extended data
            reply.set_u32(16, cyl);
            reply.set_u32(20, hd);
            reply.set_u32(24, spt);
        }
        D_IOCTL => {
            let _req = msg.get_u32(4);
            reply.set_m_type(D_IOCTL);
            let present = unsafe { DISK_PRESENT };
            reply.set_u32(4, 0);
            reply.set_u32(8, if present { 1 } else { 0 });
        }
        D_INIT => {
            // Probe primary channel for ATA device
            let present = unsafe { identify_drive() };
            unsafe { DISK_PRESENT = present; }

            if present {
                let lba = unsafe { DISK_LBA_SECTORS };
                let sector_size = unsafe { DISK_SECTOR_SIZE };
                info!("ata: drive found - {} sectors, {} bytes/sector", lba, sector_size);
            } else {
                info!("ata: no drive detected on primary channel");
            }

            reply.set_m_type(D_INIT);
            reply.set_u32(4, 0);
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}
