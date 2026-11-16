//! Network driver – e1000, RTL8139, and virtio-net NIC support.
//!
//! Supports multiple network card types:
//! - Intel e1000 (PCI 0x8086:0x100E)
//! - Realtek RTL8139 (PCI 0x10EC:0x8139)
//! - virtio-net (PCI 0x1AF4:0x1000)
//!
//! Uses smoltcp TCP/IP stack for TX/RX ring management and TCP/IP stack.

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

const NET_ENDPOINT: Endpoint = Endpoint::new(0x35);
const NET_OPEN: u32 = 0x0001;
const NET_CLOSE: u32 = 0x0002;
const NET_READ: u32 = 0x0003;
const NET_WRITE: u32 = 0x0004;
const NET_IOCTL: u32 = 0x0005;
const NET_GETSTAT: u32 = 0x0006;
const NET_PUT: u32 = 0x0007;

// Network card types
#[derive(Debug, Clone, Copy, PartialEq)]
enum NicType {
    None,
    E1000,
    RTL8139,
    VirtioNet,
}

// PCI configuration
const PCI_ADDR_PORT: u16 = 0xCF8;
const PCI_DATA_PORT: u16 = 0xCFC;

// PCI vendor IDs
const E1000_VENDOR_ID: u16 = 0x8086;
const E1000_DEVICE_ID: u16 = 0x100E;
const RTL8139_VENDOR_ID: u16 = 0x10EC;
const RTL8139_DEVICE_ID: u16 = 0x8139;
const VIRTIO_VENDOR_ID: u16 = 0x1AF4;
const VIRTIO_NET_DEVICE_ID: u16 = 0x1000;

// e1000 BAR registers
const E1000_BAR0: u8 = 0x00; // I/O or Memory BAR
const E1000_BAR1: u8 = 0x04; // MAC address BAR

// e1000 Register offsets
const E1000_CTRL: u32 = 0x0000;     // Device Control
const E1000_STATUS: u32 = 0x0008;   // Device Status
const E1000_EECD: u32 = 0x0010;     // EEPROM/Flash Control
const E1000_RCTL: u32 = 0x0100;     // RX Control
const E1000_RDLEN: u32 = 0x0108;    // RX Descriptor Length
const E1000_RDH: u32 = 0x0110;      // RX Descriptor Head
const E1000_RDT: u32 = 0x0118;      // RX Descriptor Tail
const E1000_RDBAL: u32 = 0x2800;    // RX Descriptor Base Address Low
const E1000_RDBAH: u32 = 0x2804;    // RX Descriptor Base Address High
const E1000_TCTL: u32 = 0x0400;     // TX Control
const E1000_TDLEN: u32 = 0x0408;    // TX Descriptor Length
const E1000_TDH: u32 = 0x0410;      // TX Descriptor Head
const E1000_TDT: u32 = 0x0418;      // TX Descriptor Tail
const E1000_TDBAL: u32 = 0x3800;    // TX Descriptor Base Address Low
const E1000_TDBAH: u32 = 0x3804;    // TX Descriptor Base Address High
const E1000_MACC: u32 = 0x0528;     // MAC Address Configuration

// e1000 Command bits
const E1000_CTRL_FD: u32 = 1 << 0;       // Full duplex
const E1000_CTRL_LRST: u32 = 1 << 3;     // Link reset
const E1000_CTRL_ASDE: u32 = 1 << 5;     // Auto-speed detect
const E1000_CTRL_SLU: u32 = 1 << 6;      // Set link up
const E1000_CTRL_ILOS: u32 = 1 << 7;    // Invert loss of signal
const E1000_CTRL_FRCSPD: u32 = 1 << 11;  // Force speed
const E1000_CTRL_FRCDPLX: u32 = 1 << 12; // Force full duplex

// e1000 RX Control bits
const E1000_RCTL_EN: u32 = 1 << 1;       // Enable
const E1000_RCTL_SBP: u32 = 1 << 2;      // Store bad packets
const E1000_RCTL_UPE: u32 = 1 << 3;      // Unicast promiscuous
const E1000_RCTL_MPE: u32 = 1 << 4;      // Multicast promiscuous
const E1000_RCTL_LPE: u32 = 1 << 5;      // Long packet enable
const E1000_RCTL_BAM: u32 = 1 << 15;     // Broadcast accept
const E1000_RCTL_SECRC: u32 = 1 << 26;    // Strip CRC

// e1000 TX Control bits
const E1000_TCTL_EN: u32 = 1 << 1;       // Enable
const E1000_TCTL_PSP: u32 = 1 << 3;      // Pad short packets
const E1000_TCTL_CT: u32 = 0x00FF0000;    // Collision threshold
const E1000_TCTL_COLD: u32 = 0x003F0000;  // Collision distance

// e1000 TDBAL/RDBAL alignment requirement (4KB)
const E1000_DESC_ALIGN: u64 = 4096;

// Number of RX/TX descriptors
const E1000_RX_DESC_COUNT: u16 = 32;
const E1000_TX_DESC_COUNT: u16 = 32;

// e1000 descriptor structure
#[repr(C, align(16))]
#[derive(Copy, Clone)]
struct RxDescriptor {
    buf_addr: u64,
    length: u16,
    csum: u16,
    status: u8,
    errors: u8,
    special: u16,
}

#[repr(C, align(16))]
#[derive(Copy, Clone)]
struct TxDescriptor {
    buf_addr: u64,
    length: u16,
    csum_offset: u8,
    cmd: u8,
    status: u8,
    css: u8,
    special: u16,
}

// TX descriptor command bits
const E1000_TXD_CMD_EOP: u8 = 1 << 0;  // End of packet
const E1000_TXD_CMD_IFCS: u8 = 1 << 1; // Insert FCS
const E1000_TXD_CMD_RS: u8 = 1 << 3;   // Report status

// TX/RX descriptor status bits
const E1000_TXD_STAT_DD: u8 = 1 << 0;   // Descriptor done
const E1000_RXD_STAT_DD: u8 = 1 << 0;   // Descriptor done
const E1000_RXD_STAT_EOP: u8 = 1 << 1;   // End of packet
const E1000_RXD_STAT_IXSM: u8 = 1 << 2; // Ignore checksum
const E1000_RXD_STAT_VP: u8 = 1 << 7;   // VLAN packet

// ─── RTL8139 Registers ──────────────────────────────────────────────────────

// RTL8139 I/O register offsets
const RTL8139_MAC: u16 = 0x00;      // MAC address (6 bytes)
const RTL8139_MAR0: u16 = 0x08;     // Multicast address filter
const RTL8139_MAR4: u16 = 0x0C;     // Multicast address filter
const RTL8139_TX_STATUS0: u16 = 0x10; // TX status (4 registers)
const RTL8139_TX_STATUS1: u16 = 0x14;
const RTL8139_TX_STATUS2: u16 = 0x18;
const RTL8139_TX_STATUS3: u16 = 0x1C;
const RTL8139_TX_START0: u16 = 0x20; // TX start address (4 registers)
const RTL8139_TX_START1: u16 = 0x24;
const RTL8139_TX_START2: u16 = 0x28;
const RTL8139_TX_START3: u16 = 0x2C;
const RTL8139_COMMAND: u16 = 0x37;   // Command register
const RTL8139_CAPS: u16 = 0x51;     // Capabilities register
const RTL8139_INTERRUPT_STATUS: u16 = 0x3E; // Interrupt status
const RTL8139_INTERRUPT_MASK: u16 = 0x3C;   // Interrupt mask
const RTL8139_RX_CONFIG: u16 = 0x44;   // RX configuration
const RTL8139_TX_CONFIG: u16 = 0x45;   // TX configuration
const RTL8139_RX_STATUS0: u16 = 0x50;   // RX status (early)
const RTL8139_RX_BUF: u16 = 0x38;    // RX buffer address
const RTL8139_RX_MISSED: u16 = 0x4C;  // Missed packet counter
const RTL8139_RX_CRC: u16 = 0x4E;     // RX CRC error counter
const RTL8139_CONFIG1: u16 = 0x52;    // Configuration register 1
const RTL8139_CONFIG3: u16 = 0x59;    // Configuration register 3
const RTL8139_CONFIG9346: u16 = 0x50; // 9346 configuration register
const RTL8139_TIMER_INT: u16 = 0x54;  // Timer interrupt
const RTL8139_MEDIA_STATUS: u16 = 0x58; // Media status
const RTL8139_PCI_REVISION: u16 = 0x58; // PCI revision (same as media status in byte mode)

// RTL8139 Command register bits
const RTL8139_CMD_TX_ENABLE: u8 = 1 << 2;
const RTL8139_CMD_RX_ENABLE: u8 = 1 << 3;
const RTL8139_CMD_TX_RESET: u8 = 1 << 4;
const RTL8139_CMD_RX_RESET: u8 = 1 << 5;

// RTL8139 interrupt status bits
const RTL8139_INT_TX_OK: u16 = 1 << 0;
const RTL8139_INT_RX_OK: u16 = 1 << 1;
const RTL8139_INT_TX_ERROR: u16 = 1 << 2;
const RTL8139_INT_RX_ERROR: u16 = 1 << 3;
const RTL8139_INT_OVERFLOW: u16 = 1 << 5;
const RTL8139_INT_PCS_LINK: u16 = 1 << 9;
const RTL8139_INT_TDU: u16 = 1 << 15;  // TX descriptor unavailable

// RTL8139 RX configuration bits
const RTL8139_RX_CONFIG_BASE: u32 = 0x00000004;
const RTL8139_RX_CONFIG_WRAP: u32 = 0x00000020;
const RTL8139_RX_CONFIG_BUFSZ_8K: u32 = 0x00000040;
const RTL8139_RX_CONFIG_BUFSZ_16K: u32 = 0x00000080;
const RTL8139_RX_CONFIG_BUFSZ_32K: u32 = 0x000000C0;
const RTL8139_RX_CONFIG_RXFTH_NONE: u32 = 0x00000000;
const RTL8139_RX_CONFIG_RXFTH_16: u32 = 0x00000100;
const RTL8139_RX_CONFIG_RXFTH_32: u32 = 0x00000200;
const RTL8139_RX_CONFIG_RXFTH_64: u32 = 0x00000300;
const RTL8139_RX_CONFIG_RXFTH_128: u32 = 0x00000400;
const RTL8139_RX_CONFIG_RXFTH_256: u32 = 0x00000500;
const RTL8139_RX_CONFIG_RXFTH_512: u32 = 0x00000600;
const RTL8139_RX_CONFIG_RXFTH_INF: u32 = 0x00000700;
const RTL8139_RX_CONFIG_MXDMA_64: u32 = 0x00000000;
const RTL8139_RX_CONFIG_MXDMA_128: u32 = 0x00000800;
const RTL8139_RX_CONFIG_MXDMA_256: u32 = 0x00001000;
const RTL8139_RX_CONFIG_MXDMA_512: u32 = 0x00001800;
const RTL8139_RX_CONFIG_MXDMA_1K: u32 = 0x00002000;
const RTL8139_RX_CONFIG_MXDMA_2K: u32 = 0x00002800;
const RTL8139_RX_CONFIG_MXDMA_4K: u32 = 0x00003000;
const RTL8139_RX_CONFIG_MXDMA_8K: u32 = 0x00003800;
const RTL8139_RX_CONFIG_MXDMA_16K: u32 = 0x00004000;
const RTL8139_RX_CONFIG_MXDMA_32K: u32 = 0x00004800;
const RTL8139_RX_CONFIG_MXDMA_UNL: u32 = 0x00007000;

// RTL8139 TX configuration bits
const RTL8139_TX_CONFIG_BASE: u32 = 0x0000D000;

// Number of TX buffers for RTL8139
const RTL8139_TX_BUFFERS: usize = 4;
const RTL8139_TX_BUF_SIZE: usize = 1792;  // Per buffer
const RTL8139_RX_BUF_SIZE: usize = 8192;  // RX buffer

/// Device state
static mut NIC_PRESENT: bool = false;
static mut NIC_INITIALIZED: bool = false;
static mut NIC_TYPE: NicType = NicType::None;
static mut MAC_ADDRESS: [u8; 6] = [0; 6];
static mut LINK_UP: bool = false;
static mut RX_BYTES: u64 = 0;
static mut TX_BYTES: u64 = 0;

// RX/TX buffers and descriptors for e1000
static mut RX_BUFFER: [u8; E1000_RX_DESC_COUNT as usize * 2048] = [0; E1000_RX_DESC_COUNT as usize * 2048];
static mut TX_BUFFER: [u8; E1000_TX_DESC_COUNT as usize * 2048] = [0; E1000_TX_DESC_COUNT as usize * 2048];
static mut RX_DESCS: [RxDescriptor; E1000_RX_DESC_COUNT as usize] = [RxDescriptor {
    buf_addr: 0, length: 0, csum: 0, status: 0, errors: 0, special: 0
}; E1000_RX_DESC_COUNT as usize];
static mut TX_DESCS: [TxDescriptor; E1000_TX_DESC_COUNT as usize] = [TxDescriptor {
    buf_addr: 0, length: 0, csum_offset: 0, cmd: 0, status: 0, css: 0, special: 0
}; E1000_TX_DESC_COUNT as usize];

// Current descriptor indices
static mut RX_HEAD: u16 = 0;
static mut TX_TAIL: u16 = 0;

/// Read a byte from an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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

/// Read a 32-bit value from an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn inl(port: u16) -> u32 {
    let value: u32;
    unsafe {
core::arch::asm!(
        "inl %dx, %eax",
        out("eax") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
    value
}

/// Write a 32-bit value to an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn outl(port: u16, value: u32) {
    unsafe {
core::arch::asm!(
        "outl %eax, %dx",
        in("dx") port,
        in("eax") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
}

/// Read a 16-bit value from an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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

/// Write a 16-bit value to an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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
// (all-ones, the same convention the PCI driver uses), writes are dropped.
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn inb(_port: u16) -> u8 { 0xFF }
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn outb(_port: u16, _value: u8) {}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn inl(_port: u16) -> u32 { 0xFFFF_FFFF }
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn outl(_port: u16, _value: u32) {}
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn inw(_port: u16) -> u16 { 0xFFFF }
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
#[inline(always)]
unsafe fn outw(_port: u16, _value: u16) {}

/// Read a 32-bit value from PCI config space.
fn pci_read_config(bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let addr = (bus as u32) << 16
        | ((dev as u32 & 0x1F) << 11)
        | ((func as u32 & 0x07) << 8)
        | ((reg as u32 & 0xFC))
        | 0x80000000;

    unsafe {
        outl(PCI_ADDR_PORT, addr);
        inl(PCI_DATA_PORT)
    }
}

/// Write a 32-bit value to PCI config space.
fn pci_write_config(bus: u8, dev: u8, func: u8, reg: u8, value: u32) {
    let addr = (bus as u32) << 16
        | ((dev as u32 & 0x1F) << 11)
        | ((func as u32 & 0x07) << 8)
        | ((reg as u32 & 0xFC))
        | 0x80000000;

    unsafe {
        outl(PCI_ADDR_PORT, addr);
        outl(PCI_DATA_PORT, value);
    }
}

/// Check if a PCI device exists.
fn pci_device_exists(id: u32) -> bool {
    id != 0xFFFFFFFF
}

/// Read e1000 register via I/O BAR.
fn e1000_read_io(base: u16, offset: u32) -> u32 {
    unsafe {
        inl(base + (offset & !3) as u16)
    }
}

/// Write e1000 register via I/O BAR.
fn e1000_write_io(base: u16, offset: u32, value: u32) {
    unsafe {
        outl(base + (offset & !3) as u16, value);
    }
}

/// Read e1000 register via Memory BAR.
fn e1000_read_mem(base: usize, offset: u32) -> u32 {
    unsafe {
        core::ptr::read_volatile((base + offset as usize) as *const u32)
    }
}

/// Write e1000 register via Memory BAR.
fn e1000_write_mem(base: usize, offset: u32, value: u32) {
    unsafe {
        core::ptr::write_volatile((base + offset as usize) as *mut u32, value);
    }
}

/// Read a 16-bit value from e1000 EEPROM via I/O port.
/// The EEPROM uses a synchronous serial interface through the EECD register.
fn e1000_eeprom_read_io(io_base: u16, offset: u8) -> Option<u16> {
    // Start EEPROM read
    let eecd = e1000_read_io(io_base, E1000_EECD);
    
    // Check if EEPROM is present
    if eecd & 0x10 == 0 {
        info!("net: e1000 EEPROM not present");
        return None;
    }
    
    // Write address to EEPROM
    // Register values are u32; extend the u8 offset instead of truncating.
    let addr: u32 = (offset as u32) << 2 | 0x01; // READ opcode (0x01) + address
    e1000_write_io(io_base, E1000_EECD, addr | 0x20); // Assert CS and SK
    
    // Clock out the address (6 bits = 3 clock cycles)
    for i in (0..3).rev() {
        let bit = (addr >> i) & 1;
        e1000_write_io(io_base, E1000_EECD, 
            if bit != 0 { addr | 0x20 | 0x02 } else { addr | 0x20 } & !0x02);
        e1000_write_io(io_base, E1000_EECD, addr | 0x20 | 0x04); // SK high
        e1000_write_io(io_base, E1000_EECD, addr | 0x20); // SK low
    }
    
    // Clock in the data (16 bits)
    let mut data: u16 = 0;
    for i in (0..16).rev() {
        e1000_write_io(io_base, E1000_EECD, addr | 0x20 | 0x04); // SK high
        let eecd_val = e1000_read_io(io_base, E1000_EECD);
        if eecd_val & 0x08 != 0 {
            data |= 1 << i;
        }
        e1000_write_io(io_base, E1000_EECD, addr | 0x20); // SK low
    }
    
    // De-assert CS
    e1000_write_io(io_base, E1000_EECD, 0);
    
    Some(data)
}

/// Simplified EEPROM read with proper timing for 82540/82545 controllers
fn e1000_eeprom_read_simple(io_base: u16, offset: u8) -> Option<u16> {
    // Set clock to low, chip select enabled
    e1000_write_io(io_base, E1000_EECD, 0x26);
    
    // Wait for EEPROM to be ready
    let mut timeout = 1000;
    while timeout > 0 {
        let eecd = e1000_read_io(io_base, E1000_EECD);
        if eecd & 0x10 != 0 {
            break;
        }
        timeout -= 1;
    }
    
    if timeout == 0 {
        return None;
    }
    
    // Command: 0000 0011 = Read
    let cmd = 0x03;
    
    // Shift out 6 address bits
    let value = ((cmd as u16) << (8 + 6)) | ((offset as u16) << 8);
    
    // Write the command and address
    e1000_write_io(io_base, E1000_EECD, 0x25); // CS=1, SK=0, DI=1
    e1000_write_io(io_base, E1000_EECD, 0x27); // CS=1, SK=1, DI=1
    e1000_write_io(io_base, E1000_EECD, 0x25); // SK=0
    
    // Clock out 14 bits (6 address + 2 dummy + high bit of data)
    for i in (0..14).rev() {
        let bit = (value >> i) & 1;
        e1000_write_io(io_base, E1000_EECD, 
            if bit != 0 { 0x2D } else { 0x25 }); // DI set based on bit
        e1000_write_io(io_base, E1000_EECD, 
            if bit != 0 { 0x2F } else { 0x27 }); // SK=1
        e1000_write_io(io_base, E1000_EECD, 
            if bit != 0 { 0x2D } else { 0x25 }); // SK=0
    }
    
    // Read 16 bits
    let mut data: u16 = 0;
    for i in (0..16).rev() {
        e1000_write_io(io_base, E1000_EECD, 0x25); // SK=0
        e1000_write_io(io_base, E1000_EECD, 0x27); // SK=1
        let eecd = e1000_read_io(io_base, E1000_EECD);
        if eecd & 0x08 != 0 {
            data |= 1 << i;
        }
    }
    
    // Deselect
    e1000_write_io(io_base, E1000_EECD, 0x26);
    
    Some(data)
}

/// Read MAC address from e1000 EEPROM via I/O BAR.
/// The MAC address is stored at EEPROM offsets 0x00-0x02.
fn e1000_read_mac_from_eeprom(io_base: u16) -> Option<[u8; 6]> {
    // Read first word (low 16 bits of MAC)
    let word0 = e1000_eeprom_read_simple(io_base, 0x00)?;
    
    // Read second word (high 16 bits of MAC)
    let word1 = e1000_eeprom_read_simple(io_base, 0x01)?;
    
    // Read third word (low 16 bits of MAC + remaining)
    let word2 = e1000_eeprom_read_simple(io_base, 0x02)?;
    
    // Construct MAC address from EEPROM words
    let mac = [
        (word0 & 0xFF) as u8,
        ((word0 >> 8) & 0xFF) as u8,
        (word1 & 0xFF) as u8,
        ((word1 >> 8) & 0xFF) as u8,
        (word2 & 0xFF) as u8,
        ((word2 >> 8) & 0xFF) as u8,
    ];
    
    // Validate MAC is not all zeros or broadcast
    if mac == [0; 6] || mac == [0xFF; 6] {
        info!("net: e1000 EEPROM MAC is invalid, using default");
        return None;
    }
    
    info!("net: e1000 MAC from EEPROM: {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
          mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    
    Some(mac)
}

/// Read MAC address from e1000 using pre-programmed address.
/// The e1000 MAC is stored at RAH/RAL registers and also at offset 0x5400 in BAR1.
fn e1000_read_mac(base: usize) -> [u8; 6] {
    // Try reading from MAC address registers
    let mac_low = e1000_read_mem(base, 0x0524); // E1000_RAL0
    let mac_high = e1000_read_mem(base, 0x0528); // E1000_RAH0

    if mac_high & 0x80000000 != 0 {
        // Address is valid
        return [
            mac_low as u8,
            (mac_low >> 8) as u8,
            (mac_low >> 16) as u8,
            (mac_low >> 24) as u8,
            mac_high as u8,
            (mac_high >> 8) as u8,
        ];
    }

    // Fallback: default QEMU MAC
    [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]
}

/// Probe for e1000 NIC at a specific PCI address.
fn probe_e1000(bus: u8, dev: u8, func: u8) -> Option<(u16, usize, bool)> {
    let id = pci_read_config(bus, dev, func, 0);
    let vendor = (id & 0xFFFF) as u16;
    let device = ((id >> 16) & 0xFFFF) as u16;

    if vendor != E1000_VENDOR_ID || device != E1000_DEVICE_ID {
        return None;
    }

    info!("net: found e1000 at {}.{}.{}", bus, dev, func);

    // Read BAR0 (I/O or Memory)
    let bar0 = pci_read_config(bus, dev, func, E1000_BAR0 as u8);
    let bar1 = pci_read_config(bus, dev, func, E1000_BAR1 as u8);

    // Check if BAR0 is I/O space
    let is_io = (bar0 & 0x01) != 0;
    let base_addr = (bar0 & !0x03) as u16;

    // For memory-mapped BAR
    let mem_base = (bar1 & !0x0F) as usize;

    if is_io {
        info!("net: e1000 I/O base: 0x{:X}", base_addr);
        Some((base_addr, 0, is_io))
    } else {
        info!("net: e1000 Memory BAR1 base: 0x{:X}", mem_base);
        Some((0, mem_base, is_io))
    }
}

/// Initialize e1000 NIC.
fn e1000_init(io_base: u16, mem_base: usize, is_io: bool) -> Option<[u8; 6]> {
    // Read MAC address
    let mac = if is_io {
        e1000_read_mac_from_eeprom(io_base)?
    } else {
        e1000_read_mac(mem_base)
    };

    info!("net: MAC address: {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);

    // Disable interrupts
    if is_io {
        e1000_write_io(io_base, 0x00D0, 0); // IMC
    } else {
        e1000_write_mem(mem_base, 0x00D0, 0);
    }

    // Software reset
    if is_io {
        e1000_write_io(io_base, E1000_CTRL, E1000_CTRL_LRST);
        // Wait for reset to complete
        let mut timeout = 10000;
        while timeout > 0 {
            let status = e1000_read_io(io_base, E1000_CTRL);
            if status & E1000_CTRL_LRST == 0 {
                break;
            }
            timeout -= 1;
        }
    } else {
        e1000_write_mem(mem_base, E1000_CTRL, e1000_read_mem(mem_base, E1000_CTRL) | E1000_CTRL_LRST);
    }

    // Configure link
    if is_io {
        let ctrl = e1000_read_io(io_base, E1000_CTRL);
        e1000_write_io(io_base, E1000_CTRL, ctrl | E1000_CTRL_SLU | E1000_CTRL_FD);
    } else {
        let ctrl = e1000_read_mem(mem_base, E1000_CTRL);
        e1000_write_mem(mem_base, E1000_CTRL, ctrl | E1000_CTRL_SLU | E1000_CTRL_FD);
    }

    // Initialize RX descriptors
    unsafe {
        let rx_buf_ptr = RX_BUFFER.as_ptr() as u64;
        for i in 0..E1000_RX_DESC_COUNT as usize {
            RX_DESCS[i].buf_addr = rx_buf_ptr + (i as u64 * 2048);
            RX_DESCS[i].length = 2048;
            RX_DESCS[i].status = 0;
        }
        RX_HEAD = 0;

        // Set up RX descriptor base
        let rx_desc_ptr = RX_DESCS.as_ptr() as u64;
        if is_io {
            e1000_write_io(io_base, E1000_RDBAL, (rx_desc_ptr & 0xFFFFFFFF) as u32);
            e1000_write_io(io_base, E1000_RDBAH, (rx_desc_ptr >> 32) as u32);
            e1000_write_io(io_base, E1000_RDLEN, E1000_RX_DESC_COUNT as u32 * 16);
            e1000_write_io(io_base, E1000_RDH, 0);
            e1000_write_io(io_base, E1000_RDT, (E1000_RX_DESC_COUNT - 1) as u32);
        } else {
            e1000_write_mem(mem_base, E1000_RDBAL, (rx_desc_ptr & 0xFFFFFFFF) as u32);
            e1000_write_mem(mem_base, E1000_RDBAH, (rx_desc_ptr >> 32) as u32);
            e1000_write_mem(mem_base, E1000_RDLEN, E1000_RX_DESC_COUNT as u32 * 16);
            e1000_write_mem(mem_base, E1000_RDH, 0);
            e1000_write_mem(mem_base, E1000_RDT, (E1000_RX_DESC_COUNT - 1) as u32);
        }

        // Enable RX
        let rctl = E1000_RCTL_EN | E1000_RCTL_SBP | E1000_RCTL_BAM | E1000_RCTL_SECRC;
        if is_io {
            e1000_write_io(io_base, E1000_RCTL, rctl);
        } else {
            e1000_write_mem(mem_base, E1000_RCTL, rctl);
        }

        // Initialize TX descriptors
        let tx_buf_ptr = TX_BUFFER.as_ptr() as u64;
        for i in 0..E1000_TX_DESC_COUNT as usize {
            TX_DESCS[i].buf_addr = tx_buf_ptr + (i as u64 * 2048);
            TX_DESCS[i].cmd = 0;
            TX_DESCS[i].status = E1000_TXD_STAT_DD;
        }
        TX_TAIL = 0;

        // Set up TX descriptor base
        let tx_desc_ptr = TX_DESCS.as_ptr() as u64;
        if is_io {
            e1000_write_io(io_base, E1000_TDBAL, (tx_desc_ptr & 0xFFFFFFFF) as u32);
            e1000_write_io(io_base, E1000_TDBAH, (tx_desc_ptr >> 32) as u32);
            e1000_write_io(io_base, E1000_TDLEN, E1000_TX_DESC_COUNT as u32 * 16);
            e1000_write_io(io_base, E1000_TDH, 0);
            e1000_write_io(io_base, E1000_TDT, 0);
        } else {
            e1000_write_mem(mem_base, E1000_TDBAL, (tx_desc_ptr & 0xFFFFFFFF) as u32);
            e1000_write_mem(mem_base, E1000_TDBAH, (tx_desc_ptr >> 32) as u32);
            e1000_write_mem(mem_base, E1000_TDLEN, E1000_TX_DESC_COUNT as u32 * 16);
            e1000_write_mem(mem_base, E1000_TDH, 0);
            e1000_write_mem(mem_base, E1000_TDT, 0);
        }

        // Enable TX
        let tctl = E1000_TCTL_EN | E1000_TCTL_PSP | (0x0F << 4) | (0x40 << 12);
        if is_io {
            e1000_write_io(io_base, E1000_TCTL, tctl);
        } else {
            e1000_write_mem(mem_base, E1000_TCTL, tctl);
        }
    }

    // Check link status
    let link_status = if is_io {
        e1000_read_io(io_base, E1000_STATUS)
    } else {
        e1000_read_mem(mem_base, E1000_STATUS)
    };

    let link_up = (link_status & 0x02) != 0;
    if link_up {
        info!("net: link is up");
    } else {
        info!("net: link is down");
    }

    Some(mac)
}

// ─── RTL8139 Support ──────────────────────────────────────────────────────

/// RTL8139 RX buffer and state
static mut RTL_RX_BUFFER: [u8; RTL8139_RX_BUF_SIZE] = [0; RTL8139_RX_BUF_SIZE];
static mut RTL_TX_BUFFERS: [[u8; RTL8139_TX_BUF_SIZE]; RTL8139_TX_BUFFERS] = [[0; RTL8139_TX_BUF_SIZE]; RTL8139_TX_BUFFERS];
static mut RTL_TX_CURRENT: usize = 0;
static mut RTL_RX_HEAD: usize = 0;

/// Initialize RTL8139 NIC
fn rtl8139_init(io_base: u16) -> Option<[u8; 6]> {
    info!("net: initializing RTL8139 at I/O 0x{:04x}", io_base);
    
    // Reset the chip
    unsafe {
        outb(io_base + RTL8139_COMMAND, RTL8139_CMD_TX_RESET | RTL8139_CMD_RX_RESET);
    }
    
    // Wait for reset to complete
    let mut timeout = 1000;
    while timeout > 0 {
        unsafe {
            let cmd = inb(io_base + RTL8139_COMMAND);
            if cmd & (RTL8139_CMD_TX_RESET | RTL8139_CMD_RX_RESET) == 0 {
                break;
            }
        }
        timeout -= 1;
    }
    
    if timeout == 0 {
        info!("net: RTL8139 reset timeout");
        return None;
    }
    
    // Read MAC address
    let mac = unsafe {
        [
            inb(io_base + RTL8139_MAC + 0),
            inb(io_base + RTL8139_MAC + 1),
            inb(io_base + RTL8139_MAC + 2),
            inb(io_base + RTL8139_MAC + 3),
            inb(io_base + RTL8139_MAC + 4),
            inb(io_base + RTL8139_MAC + 5),
        ]
    };
    
    info!("net: RTL8139 MAC: {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
          mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    
    // Configure RX buffer
    let rx_buf_addr = unsafe { RTL_RX_BUFFER.as_ptr() as u32 };
    unsafe {
        // Write RX buffer address
        outb(io_base + RTL8139_COMMAND, RTL8139_CMD_RX_RESET);
        
        // Set RX buffer address (must be 256-byte aligned)
        outl(io_base + RTL8139_RX_BUF, rx_buf_addr);
        
        // Configure RX
        let rx_config = RTL8139_RX_CONFIG_BASE 
            | RTL8139_RX_CONFIG_BUFSZ_32K
            | RTL8139_RX_CONFIG_WRAP
            | RTL8139_RX_CONFIG_RXFTH_NONE
            | RTL8139_RX_CONFIG_MXDMA_UNL;
        outl(io_base + RTL8139_RX_CONFIG, rx_config);
    }
    
    // Configure TX
    unsafe {
        let tx_config = RTL8139_TX_CONFIG_BASE | 0x03000000; // Normal TX values
        outb(io_base + RTL8139_TX_CONFIG, (tx_config & 0xFF) as u8);
    }
    
    // Enable RX and TX
    unsafe {
        outb(io_base + RTL8139_COMMAND, RTL8139_CMD_TX_ENABLE | RTL8139_CMD_RX_ENABLE);
    }
    
    // Enable interrupts
    unsafe {
        outw(io_base + RTL8139_INTERRUPT_MASK,
              (RTL8139_INT_TX_OK | RTL8139_INT_RX_OK | RTL8139_INT_TX_ERROR | RTL8139_INT_RX_ERROR) as u16);
    }
    
    info!("net: RTL8139 initialized successfully");
    
    Some(mac)
}

/// Receive a packet from RTL8139
fn rtl8139_receive(buf: &mut [u8], io_base: u16) -> Option<usize> {
    unsafe {
        // Read current RX head
        let rx_offset = RTL_RX_HEAD % RTL8139_RX_BUF_SIZE;
        
        // Check for packet
        if RTL_RX_BUFFER[rx_offset] != 0x01 {
            return None;
        }
        
        // Read packet header: status, length (low), length (high)
        let status = RTL_RX_BUFFER[rx_offset + 1] as u16 | ((RTL_RX_BUFFER[rx_offset + 2] as u16) << 8);
        let len_low = RTL_RX_BUFFER[rx_offset + 3] as u16;
        let len_high = RTL_RX_BUFFER[rx_offset + 4] as u16;
        let len = (len_high << 8) | len_low;
        
        // Check status
        if status & 0x01 == 0 {
            // Not received OK
            RTL_RX_HEAD = (RTL_RX_HEAD + 4 + 1) % RTL8139_RX_BUF_SIZE;
            return None;
        }
        
        if usize::from(len) > buf.len() || len > 1500 {
            RTL_RX_HEAD = (RTL_RX_HEAD + 4 + 1) % RTL8139_RX_BUF_SIZE;
            return None;
        }
        
        // Copy packet data (skip header)
        let data_start = (rx_offset + 4) % RTL8139_RX_BUF_SIZE;
        let packet_end = (data_start + len as usize) % RTL8139_RX_BUF_SIZE;
        
        if packet_end > data_start {
            // No wrap
            buf[..len as usize].copy_from_slice(&RTL_RX_BUFFER[data_start..data_start + len as usize]);
        } else {
            // Wrap around
            let first_part = RTL8139_RX_BUF_SIZE - data_start;
            buf[..first_part].copy_from_slice(&RTL_RX_BUFFER[data_start..]);
            buf[first_part..len as usize].copy_from_slice(&RTL_RX_BUFFER[..packet_end]);
        }
        
        // Advance head (aligned to 4 bytes)
        RTL_RX_HEAD = (RTL_RX_HEAD + 4 + (len as usize + 3) / 4 * 4 + 1) % RTL8139_RX_BUF_SIZE;
        
        // Update CAPR (current address of packet read)
        let capr = ((RTL_RX_HEAD - 16 + RTL8139_RX_BUF_SIZE) % RTL8139_RX_BUF_SIZE) as u16;
        outw(io_base + 0x38, capr);
        
        Some(len as usize)
    }
}

/// Transmit a packet via RTL8139
fn rtl8139_transmit(buf: &[u8], io_base: u16) -> bool {
    if buf.len() > RTL8139_TX_BUF_SIZE {
        return false;
    }
    
    unsafe {
        // Get current TX buffer
        let buf_idx = RTL_TX_CURRENT;
        RTL_TX_CURRENT = (RTL_TX_CURRENT + 1) % RTL8139_TX_BUFFERS;
        
        // Copy packet to TX buffer
        RTL_TX_BUFFERS[buf_idx][..buf.len()].copy_from_slice(buf);
        
        // Set TX start address
        let tx_addr_reg = RTL8139_TX_START0 + (buf_idx as u16 * 4);
        let tx_addr = RTL_TX_BUFFERS[buf_idx].as_ptr() as u32;
        outl(io_base + tx_addr_reg, tx_addr);
        
        // Set TX status (enable EOR for last buffer, set size)
        let tx_status_reg = RTL8139_TX_STATUS0 + (buf_idx as u16 * 4);
        let status = (buf.len() as u32 & 0x1FFF) | 0x3F0000; // EOR + size
        outl(io_base + tx_status_reg, status);
        
        // Wait for transmission to complete
        let mut timeout = 10000;
        while timeout > 0 {
            let status = inl(io_base + tx_status_reg);
            if status & 0x80000 != 0 {
                // Transmit OK
                return true;
            }
            if status & 0x40000 != 0 {
                // Error
                info!("net: RTL8139 TX error on buffer {}", buf_idx);
                return false;
            }
            timeout -= 1;
        }
        
        info!("net: RTL8139 TX timeout on buffer {}", buf_idx);
        false
    }
}

// RTL8139 中断状态寄存器 (8 位)
const RTL8139_ISR: u16 = 0x3E;

/// Parse RTL8139 interrupt status
fn rtl8139_handle_interrupt(io_base: u16) {
    unsafe {
        // Read interrupt status as u16 so all 16-bit ISR bits (e.g. PCS_LINK)
        // can be tested directly against the u16 mask constants.
        let status = inw(io_base + RTL8139_INTERRUPT_STATUS);
        
        if status == 0 {
            return;
        }
        
        // Handle RX OK interrupt
        if status & RTL8139_INT_RX_OK != 0 {
            // Receive packets
            let mut packet_buf = [0u8; 2048];
            while let Some(len) = rtl8139_receive(&mut packet_buf, io_base) {
                // Process received packet - in interrupt context, just count it
                RX_BYTES += len as u64;
                info!("net: RTL8139 RX {} bytes", len);
            }
        }
        
        // Handle TX OK interrupt
        if status & RTL8139_INT_TX_OK != 0 {
            info!("net: RTL8139 TX complete");
        }
        
        // Handle RX error
        if status & RTL8139_INT_RX_ERROR != 0 {
            info!("net: RTL8139 RX error");
            // Read and clear CRC error counter
            let _crc = inw(io_base + RTL8139_RX_CRC);
        }
        
        // Handle TX error
        if status & RTL8139_INT_TX_ERROR != 0 {
            info!("net: RTL8139 TX error");
        }
        
        // Handle overflow
        if status & RTL8139_INT_OVERFLOW != 0 {
            info!("net: RTL8139 buffer overflow");
        }
        
        // Handle link change
        if status & RTL8139_INT_PCS_LINK != 0 {
            let media_status = inb(io_base + RTL8139_MEDIA_STATUS);
            let link_ok = (media_status & 0x04) != 0;
            LINK_UP = link_ok;
            info!("net: RTL8139 link change: {}", if link_ok { "up" } else { "down" });
        }
        
        // Clear interrupts by writing to status register (writing set bits clears them)
        outw(io_base + RTL8139_INTERRUPT_STATUS, status);
    }
}

/// Enable RTL8139 interrupts
fn rtl8139_enable_interrupts(io_base: u16) {
    unsafe {
        let mask: u16 = (RTL8139_INT_TX_OK | RTL8139_INT_RX_OK
                 | RTL8139_INT_TX_ERROR | RTL8139_INT_RX_ERROR
                 | RTL8139_INT_OVERFLOW | RTL8139_INT_PCS_LINK) as u16;
        outw(io_base + RTL8139_INTERRUPT_MASK, mask);
    }
}

/// Disable RTL8139 interrupts
fn rtl8139_disable_interrupts(io_base: u16) {
    unsafe {
        outw(io_base + RTL8139_INTERRUPT_MASK, 0);
    }
}

/// Probe for RTL8139 NIC
fn probe_rtl8139(bus: u8, dev: u8, func: u8) -> Option<u16> {
    let id = pci_read_config(bus, dev, func, 0);
    let vendor = (id & 0xFFFF) as u16;
    let device = ((id >> 16) & 0xFFFF) as u16;
    
    if vendor != RTL8139_VENDOR_ID || device != RTL8139_DEVICE_ID {
        return None;
    }
    
    info!("net: found RTL8139 at {}.{}.{}", bus, dev, func);
    
    // Read BAR0 (I/O)
    let bar0 = pci_read_config(bus, dev, func, 0x10);
    if (bar0 & 1) == 0 {
        return None;
    }
    
    Some((bar0 & !0x03) as u16)
}

// ─── virtio-net Support ─────────────────────────────────────────────────

// virtio-net registers
const VIRTIO_NET_Q_TX: u16 = 0;  // TX queue
const VIRTIO_NET_Q_RX: u16 = 1;  // RX queue

/// Probe for virtio-net NIC
fn probe_virtio_net(bus: u8, dev: u8, func: u8) -> Option<(u16, usize)> {
    let id = pci_read_config(bus, dev, func, 0);
    let vendor = (id & 0xFFFF) as u16;
    let device = ((id >> 16) & 0xFFFF) as u16;
    
    // Check for virtio devices
    if vendor != VIRTIO_VENDOR_ID {
        return None;
    }
    
    // virtio-net device ID is 0x1000 + subsystem
    let device_class = device & 0xFF00;
    if device_class != 0x1000 {
        return None;
    }
    
    info!("net: found virtio-net at {}.{}.{}", bus, dev, func);
    
    // Read BAR0
    let bar0 = pci_read_config(bus, dev, func, 0x10);
    
    if (bar0 & 1) != 0 {
        // I/O space
        let io_base = (bar0 & !0x03) as u16;
        info!("net: virtio-net I/O base: 0x{:04x}", io_base);
        Some((io_base, 0))
    } else {
        // Memory-mapped
        let mem_base = (bar0 & !0x0F) as usize;
        info!("net: virtio-net memory base: 0x{:08x}", mem_base);
        Some((0, mem_base))
    }
}

/// Initialize virtio-net NIC
fn virtio_net_init(io_base: u16, mem_base: usize) -> Option<[u8; 6]> {
    let base = if io_base != 0 {
        io_base as usize
    } else {
        mem_base
    };

    info!("net: initializing virtio-net");

    // Read virtio ID
    let virtio_id = unsafe {
        core::ptr::read_volatile((base + 0x00) as *const u32)
    };

    if virtio_id != 0x74726976 {  // "virt"
        info!("net: virtio ID mismatch: 0x{:08x}", virtio_id);
        return None;
    }

    // Read device features
    let device_features = unsafe {
        core::ptr::read_volatile((base + 0x08) as *const u32)
    };
    info!("net: virtio-net device features: 0x{:08x}", device_features);

    // Acknowledge device
    unsafe {
        core::ptr::write_volatile((base + 0x14) as *mut u32, 0x40000000); // ACKNOWLEDGE
        core::ptr::write_volatile((base + 0x14) as *mut u32, 0x80000000); // DRIVER
    }

    // Read status
    let status = unsafe {
        core::ptr::read_volatile((base + 0x14) as *const u32)
    };
    info!("net: virtio-net status: 0x{:08x}", status);

    // Negotiate features (basic)
    let features = 0; // Basic features only
    unsafe {
        core::ptr::write_volatile((base + 0x10) as *mut u32, features);
    }

    // Read MAC address from config space (offset 0)
    let mac = unsafe {
        [
            core::ptr::read_volatile((base + 0x18) as *const u8),
            core::ptr::read_volatile((base + 0x19) as *const u8),
            core::ptr::read_volatile((base + 0x1A) as *const u8),
            core::ptr::read_volatile((base + 0x1B) as *const u8),
            core::ptr::read_volatile((base + 0x1C) as *const u8),
            core::ptr::read_volatile((base + 0x1D) as *const u8),
        ]
    };

    info!("net: virtio-net MAC: {:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
          mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);

    // Setup TX/RX virtqueues
    virtio_net_setup_queues(base);

    // Set DRIVER_OK
    unsafe {
        core::ptr::write_volatile((base + 0x14) as *mut u32, 0x84000000); // DRIVER_OK
    }

    info!("net: virtio-net initialized successfully");

    Some(mac)
}

// ─── virtio-net Virtqueue Implementation ───────────────────────────────────

/// virtio-net virtqueue configuration
const VIRTIO_NET_VQ_SIZE: u16 = 256;

/// Number of receive and transmit buffers
const VIRTIO_NET_NUM_BUFS: usize = 32;

/// virtio-net buffer size
const VIRTIO_NET_BUF_SIZE: usize = 2048;

/// Virtqueue descriptor flags
const VIRTQ_DESC_F_NEXT: u16 = 0x01;      // chained with another descriptor
const VIRTQ_DESC_F_WRITE: u16 = 0x02;     // device writes (vs reads)
const VIRTQ_DESC_F_INDIRECT: u16 = 0x04;  // indirect buffer

/// Virtqueue used flags
const VIRTQ_USED_F_NO_NOTIFY: u16 = 0x01; // don't notify on this queue

/// virtio-net interrupt status
const VIRTIO_PCI_ISR: usize = 0x1F;

/// virtio-net PCI capability offset for config
const VIRTIO_PCI_CONFIG: usize = 0x1C;

/// virtio descriptor structure
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VirtqDesc {
    /// Physical address of the buffer
    addr: u64,
    /// Length of the buffer
    len: u32,
    /// Flags
    flags: u16,
    /// Next descriptor in the chain (if flags has VIRTQ_DESC_F_NEXT)
    next: u16,
}

/// virtqueue available ring entry
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VirtqAvail {
    /// Flags
    flags: u16,
    /// Head of the available ring
    idx: u16,
    /// Ring entries (variable size)
    ring: [u16; VIRTIO_NET_VQ_SIZE as usize],
}

/// virtqueue used ring entry
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VirtqUsedElem {
    /// Descriptor index
    id: u32,
    /// Length of data
    len: u32,
}

/// virtqueue used ring
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VirtqUsed {
    /// Flags
    flags: u16,
    /// Head of the used ring
    idx: u16,
    /// Ring entries (variable size)
    ring: [VirtqUsedElem; VIRTIO_NET_VQ_SIZE as usize],
}

/// virtqueue structure
#[repr(C)]
#[derive(Debug)]
struct Virtqueue {
    /// Descriptor table
    desc: *mut VirtqDesc,
    /// Available ring
    avail: *mut VirtqAvail,
    /// Used ring
    used: *mut VirtqUsed,
    /// Size of the virtqueue
    size: u16,
    /// Queue number
    q_num: u16,
    /// Buffer pointers
    buffers: [*mut u8; VIRTIO_NET_NUM_BUFS],
    /// Buffer count
    buffer_count: usize,
}

/// virtio-net TX/RX virtqueue state
static mut VIRTIO_NET_TX_VQ: Option<Virtqueue> = None;
static mut VIRTIO_NET_RX_VQ: Option<Virtqueue> = None;
static mut VIRTIO_NET_BASE: usize = 0;

/// Initialize virtqueue with proper alignment and DMA requirements
fn virtqueue_init(q_num: u16, size: u16) -> Option<Virtqueue> {
    let queue_size = size.min(VIRTIO_NET_VQ_SIZE);

    // Calculate memory requirements with proper alignment
    // Each descriptor is 16 bytes
    let desc_size = queue_size as usize * 16;
    // Available ring: flags (2) + idx (2) + ring (2 * size), aligned to 2
    let avail_size = (6 + 2 * queue_size as usize + 2) & !2;
    // Used ring: flags (2) + idx (2) + ring (8 * size), aligned to 4
    let used_size = (6 + 8 * queue_size as usize + 4) & !4;
    
    // Total must be page-aligned for DMA
    let total_size = (desc_size + avail_size + used_size + 4095) & !4095;

    // Allocate aligned memory for the virtqueue
    // In a real system, this would be from DMA-able memory
    // Use a static buffer to avoid dynamic allocation
    const MAX_VQ_SIZE: usize = 65536; // 64KB max
    static mut VQ_BUFFER: [u8; MAX_VQ_SIZE] = [0; MAX_VQ_SIZE];
    
    if total_size > MAX_VQ_SIZE {
        return None; // Buffer too small
    }
    
    let vq_ptr = unsafe { VQ_BUFFER.as_ptr() };

    let desc = vq_ptr as *mut VirtqDesc;
    let avail = ((vq_ptr as usize) + desc_size) as *mut VirtqAvail;
    let used = ((vq_ptr as usize) + desc_size + avail_size) as *mut VirtqUsed;

    // Initialize descriptors - each buffer gets its own descriptor
    unsafe {
        for i in 0..queue_size as usize {
            (*desc.add(i)).addr = 0;
            (*desc.add(i)).len = 0;
            (*desc.add(i)).flags = 0;
            (*desc.add(i)).next = 0;
        }

        (*avail).flags = 0;
        (*avail).idx = 0;

        (*used).flags = 0;
        (*used).idx = 0;
    }

    info!("net: virtqueue {} initialized: {} desc, {} avail, {} used, total {} bytes",
          q_num, desc_size, avail_size, used_size, total_size);

    Some(Virtqueue {
        desc,
        avail,
        used,
        size: queue_size,
        q_num,
        buffers: [core::ptr::null_mut(); VIRTIO_NET_NUM_BUFS],
        buffer_count: 0,
    })
}

/// Configure virtqueue in virtio device via PCI capability
fn virtqueue_config(base: usize, q_num: u16, pfn: u32) {
    // Queue Select - tell device which queue we're configuring
    let queue_select = base + 0x1E; // VIRTIO_PCI_QUEUE_SELECT
    unsafe {
        core::ptr::write_volatile((queue_select) as *mut u16, q_num);
    }
    
    // Set queue address (PFN)
    let queue_addr = base + 0x20; // VIRTIO_PCI_QUEUE_ADDR
    unsafe {
        core::ptr::write_volatile((queue_addr) as *mut u32, pfn);
    }
    
    info!("net: virtqueue {} configured with PFN 0x{:x}", q_num, pfn);
}

/// Get queue size from virtio device
fn virtqueue_get_size(base: usize, q_num: u16) -> u16 {
    let queue_select = base + 0x1E;
    unsafe {
        core::ptr::write_volatile((queue_select) as *mut u16, q_num);
    }
    
    let queue_size = base + 0x1C; // VIRTIO_PCI_QUEUE_SIZE
    unsafe {
        core::ptr::read_volatile((queue_size) as *const u16)
    }
}

/// Add a buffer to the receive virtqueue
fn virtqueue_add_rx_buffer(vq: &mut Virtqueue, buf: &mut [u8]) -> Option<u16> {
    if vq.buffer_count >= vq.size as usize {
        return None;
    }
    
    unsafe {
        let idx = vq.buffer_count;
        
        // Set up descriptor - device writes to this buffer
        (*vq.desc.add(idx)).addr = buf.as_ptr() as u64;
        (*vq.desc.add(idx)).len = buf.len() as u32;
        (*vq.desc.add(idx)).flags = VIRTQ_DESC_F_WRITE; // Device writes
        (*vq.desc.add(idx)).next = 0;

        // Add to available ring
        let avail_idx = (*vq.avail).idx as usize % vq.size as usize;
        (*vq.avail).ring[avail_idx] = idx as u16;
        
        // Memory barrier to ensure descriptor is visible
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        
        // Update available index
        (*vq.avail).idx = (*vq.avail).idx.wrapping_add(1);

        vq.buffers[idx] = buf.as_mut_ptr();
        vq.buffer_count += 1;

        Some(idx as u16)
    }
}

/// Add a buffer for transmission
fn virtqueue_add_tx_buffer(vq: &mut Virtqueue, buf: &[u8]) -> Option<u16> {
    if vq.buffer_count >= vq.size as usize {
        return None;
    }
    
    unsafe {
        let idx = vq.buffer_count;
        
        // Set up descriptor - device reads from this buffer
        (*vq.desc.add(idx)).addr = buf.as_ptr() as u64;
        (*vq.desc.add(idx)).len = buf.len() as u32;
        (*vq.desc.add(idx)).flags = 0; // Device reads
        (*vq.desc.add(idx)).next = 0;

        // Add to available ring
        let avail_idx = (*vq.avail).idx as usize % vq.size as usize;
        (*vq.avail).ring[avail_idx] = idx as u16;
        
        // Memory barrier
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        
        // Update available index
        (*vq.avail).idx = (*vq.avail).idx.wrapping_add(1);

        vq.buffer_count += 1;

        Some(idx as u16)
    }
}

/// Notify device that buffers are available
fn virtqueue_notify(base: usize, q_num: u16) {
    let notify = base + 0x10; // VIRTIO_PCI_NOTIFY
    unsafe {
        core::ptr::write_volatile((notify) as *mut u16, q_num);
    }
}

/// Get used buffer from the virtqueue (after device processed it)
fn virtqueue_get_used(vq: &Virtqueue) -> Option<(u16, u32)> {
    unsafe {
        // Load acquire to ensure we see the latest index
        let used_idx = (*vq.used).idx;
        let current_idx = used_idx as usize % vq.size as usize;

        // Check if there's a new entry
        let last_seen = (*vq.avail).idx.wrapping_sub(vq.size);
        if used_idx == last_seen {
            return None;
        }

        let elem = (*vq.used).ring[current_idx];
        (*vq.used).idx = (*vq.used).idx.wrapping_add(1);

        Some((elem.id as u16, elem.len))
    }
}

/// Receive packet using virtio-net RX virtqueue
fn virtio_net_receive(buf: &mut [u8]) -> Option<usize> {
    let base = unsafe { VIRTIO_NET_BASE };
    if base == 0 {
        return None;
    }
    
    let mut rx_vq = match unsafe { VIRTIO_NET_RX_VQ.take() } {
        Some(vq) => vq,
        None => return None,
    };
    
    // Check if any buffers have been used
    if let Some((desc_idx, len)) = virtqueue_get_used(&rx_vq) {
        if len as usize <= buf.len() {
            // Copy data from the buffer
            unsafe {
                let src = rx_vq.buffers[desc_idx as usize];
                if !src.is_null() {
                    core::ptr::copy_nonoverlapping(src, buf.as_mut_ptr(), len as usize);
                    
                    // Re-add the buffer for future receives
                    let data = core::slice::from_raw_parts_mut(src, VIRTIO_NET_BUF_SIZE);
                    let _ = virtqueue_add_rx_buffer(&mut rx_vq, data);
                    
                    // Notify device
                    virtqueue_notify(base, VIRTIO_NET_Q_RX);
                    
                    VIRTIO_NET_RX_VQ = Some(rx_vq);
                    return Some(len as usize);
                }
            }
        }
        
        // Re-add buffer even if size didn't match
        unsafe {
            let src = rx_vq.buffers[desc_idx as usize];
            if !src.is_null() {
                let data = core::slice::from_raw_parts_mut(src, VIRTIO_NET_BUF_SIZE);
                let _ = virtqueue_add_rx_buffer(&mut rx_vq, data);
                virtqueue_notify(base, VIRTIO_NET_Q_RX);
            }
        }
    }
    
    unsafe { VIRTIO_NET_RX_VQ = Some(rx_vq); }
    None
}

/// Transmit packet using virtio-net TX virtqueue
fn virtio_net_transmit(buf: &[u8]) -> bool {
    let base = unsafe { VIRTIO_NET_BASE };
    if base == 0 {
        return false;
    }
    
    let mut tx_vq = match unsafe { VIRTIO_NET_TX_VQ.take() } {
        Some(vq) => vq,
        None => return false,
    };
    
    // Add buffer to TX queue
    if let Some(_desc_idx) = virtqueue_add_tx_buffer(&mut tx_vq, buf) {
        // Notify device
        virtqueue_notify(base, VIRTIO_NET_Q_TX);
        
        // Wait for TX completion (simplified - in real impl would use interrupt)
        let mut timeout = 1000;
        while timeout > 0 {
            if let Some((_, _)) = virtqueue_get_used(&tx_vq) {
                break;
            }
            timeout -= 1;
        }
        
        unsafe { VIRTIO_NET_TX_VQ = Some(tx_vq); }
        return true;
    }
    
    unsafe { VIRTIO_NET_TX_VQ = Some(tx_vq); }
    false
}

/// Handle virtio-net interrupt
fn virtio_net_handle_interrupt() {
    let base = unsafe { VIRTIO_NET_BASE };
    if base == 0 {
        return;
    }
    
    // Read interrupt status
    let isr = unsafe { core::ptr::read_volatile((base + VIRTIO_PCI_ISR) as *const u8) };
    
    if isr & 0x01 != 0 {
        // RX available buffers were used
        let mut packet_buf = [0u8; 2048];
        while let Some(len) = virtio_net_receive(&mut packet_buf) {
            unsafe { RX_BYTES += len as u64; }
            info!("net: virtio-net RX {} bytes", len);
        }
    }
    
    if isr & 0x02 != 0 {
        // TX completed
        info!("net: virtio-net TX complete");
    }
}

/// Setup virtio-net TX/RX queues with proper initialization
fn virtio_net_setup_queues(base: usize) {
    unsafe { VIRTIO_NET_BASE = base; }
    
    // Get queue sizes
    let rx_size = virtqueue_get_size(base, VIRTIO_NET_Q_RX);
    let tx_size = virtqueue_get_size(base, VIRTIO_NET_Q_TX);
    
    info!("net: virtio-net queue sizes - RX: {}, TX: {}", rx_size, tx_size);
    
    // Initialize RX virtqueue
    if let Some(mut rx_vq) = virtqueue_init(VIRTIO_NET_Q_RX, rx_size) {
        // Pre-allocate receive buffers using fixed array
        let num_bufs = VIRTIO_NET_NUM_BUFS.min(rx_size as usize);
        let mut rx_buffers: [[u8; VIRTIO_NET_BUF_SIZE]; 16] = [[0; VIRTIO_NET_BUF_SIZE]; 16];
        
        for buf in rx_buffers[..num_bufs].iter_mut() {
            if virtqueue_add_rx_buffer(&mut rx_vq, buf).is_none() {
                break;
            }
        }
        
        // Configure in device and notify
        let pfn = (rx_vq.desc as usize / 4096) as u32;
        virtqueue_config(base, VIRTIO_NET_Q_RX, pfn);
        virtqueue_notify(base, VIRTIO_NET_Q_RX);
        
        unsafe { VIRTIO_NET_RX_VQ = Some(rx_vq); }
    }

    // Initialize TX virtqueue
    if let Some(tx_vq) = virtqueue_init(VIRTIO_NET_Q_TX, tx_size) {
        let pfn = (tx_vq.desc as usize / 4096) as u32;
        virtqueue_config(base, VIRTIO_NET_Q_TX, pfn);
        
        unsafe { VIRTIO_NET_TX_VQ = Some(tx_vq); }
    }

    info!("net: virtio-net TX/RX queues configured");
}

/// Receive a packet.
fn e1000_receive(buf: &mut [u8], io_base: u16, mem_base: usize, is_io: bool) -> Option<usize> {
    unsafe {
        // Check if there's a packet ready
        let desc = &RX_DESCS[RX_HEAD as usize];
        if desc.status & E1000_RXD_STAT_DD == 0 {
            return None;
        }

        let len = desc.length as usize;
        if len > buf.len() {
            return None;
        }

        // Copy packet data
        let src_ptr = desc.buf_addr as *const u8;
        core::ptr::copy_nonoverlapping(src_ptr, buf.as_mut_ptr(), len);

        // Clear status and advance head
        RX_DESCS[RX_HEAD as usize].status = 0;
        RX_HEAD = (RX_HEAD + 1) % E1000_RX_DESC_COUNT;

        // Update RDT
        let tail = (RX_HEAD + E1000_RX_DESC_COUNT - 1) % E1000_RX_DESC_COUNT;
        if is_io {
            e1000_write_io(io_base, E1000_RDT, tail as u32);
        } else {
            e1000_write_mem(mem_base, E1000_RDT, tail as u32);
        }

        Some(len)
    }
}

/// Transmit a packet.
fn e1000_transmit(buf: &[u8], io_base: u16, mem_base: usize, is_io: bool) -> bool {
    if buf.len() > 2048 {
        return false;
    }

    unsafe {
        // Find a free descriptor
        let desc_idx = TX_TAIL as usize;
        let desc = &TX_DESCS[desc_idx];

        // Wait for descriptor to be done
        let mut timeout = 10000;
        while timeout > 0 {
            if desc.status & E1000_TXD_STAT_DD != 0 {
                break;
            }
            timeout -= 1;
        }

        if desc.status & E1000_TXD_STAT_DD == 0 {
            return false;
        }

        // Copy packet to TX buffer
        let dst_ptr = desc.buf_addr as *mut u8;
        core::ptr::copy_nonoverlapping(buf.as_ptr(), dst_ptr, buf.len());

        // Set up descriptor
        TX_DESCS[desc_idx].buf_addr = desc.buf_addr;
        TX_DESCS[desc_idx].length = buf.len() as u16;
        TX_DESCS[desc_idx].cmd = E1000_TXD_CMD_EOP | E1000_TXD_CMD_IFCS | E1000_TXD_CMD_RS;
        TX_DESCS[desc_idx].status = 0;

        // Advance tail
        TX_TAIL = (TX_TAIL + 1) % E1000_TX_DESC_COUNT;

        // Update TDT
        if is_io {
            e1000_write_io(io_base, E1000_TDT, TX_TAIL as u32);
        } else {
            e1000_write_mem(mem_base, E1000_TDT, TX_TAIL as u32);
        }

        true
    }
}

// Storage for NIC base addresses (needed for read/write operations)
static mut NIC_IO_BASE: u16 = 0;
static mut NIC_MEM_BASE: usize = 0;
static mut NIC_IS_IO: bool = false;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("net: network driver starting (endpoint {:?})", NET_ENDPOINT);

    // Scan PCI bus for network controllers
    let mut nic_found = false;
    
    for bus in 0..=255 {
        for dev in 0..31 {
            for func in 0..7 {
                // Check for e1000
                if let Some((io_base, mem_base, is_io)) = probe_e1000(bus, dev, func) {
                    if let Some(mac) = e1000_init(io_base, mem_base, is_io) {
                        unsafe {
                            NIC_PRESENT = true;
                            NIC_INITIALIZED = true;
                            NIC_TYPE = NicType::E1000;
                            MAC_ADDRESS = mac;
                            NIC_IO_BASE = io_base;
                            NIC_MEM_BASE = mem_base;
                            NIC_IS_IO = is_io;
                            LINK_UP = true;
                        }
                        info!("net: e1000 initialized successfully");
                        nic_found = true;
                        break;
                    }
                }
                
                // Check for RTL8139
                if let Some(io_base) = probe_rtl8139(bus, dev, func) {
                    if let Some(mac) = rtl8139_init(io_base) {
                        unsafe {
                            NIC_PRESENT = true;
                            NIC_INITIALIZED = true;
                            NIC_TYPE = NicType::RTL8139;
                            MAC_ADDRESS = mac;
                            NIC_IO_BASE = io_base;
                            NIC_MEM_BASE = 0;
                            NIC_IS_IO = true;
                            LINK_UP = true;
                        }
                        info!("net: RTL8139 initialized successfully");
                        nic_found = true;
                        break;
                    }
                }
                
                // Check for virtio-net
                if let Some((io_base, mem_base)) = probe_virtio_net(bus, dev, func) {
                    if let Some(mac) = virtio_net_init(io_base, mem_base) {
                        unsafe {
                            NIC_PRESENT = true;
                            NIC_INITIALIZED = true;
                            NIC_TYPE = NicType::VirtioNet;
                            MAC_ADDRESS = mac;
                            NIC_IO_BASE = io_base;
                            NIC_MEM_BASE = mem_base;
                            NIC_IS_IO = io_base != 0;
                            LINK_UP = true;
                        }
                        info!("net: virtio-net initialized successfully");
                        nic_found = true;
                        break;
                    }
                }
            }
            if nic_found { break; }
        }
        if nic_found { break; }
    }
    
    // Fallback: probe at common locations if no NIC found via PCI scan
    if !nic_found {
        // Try e1000 at QEMU default location
        if let Some((io_base, mem_base, is_io)) = probe_e1000(0, 2, 0) {
            if let Some(mac) = e1000_init(io_base, mem_base, is_io) {
                unsafe {
                    NIC_PRESENT = true;
                    NIC_INITIALIZED = true;
                    NIC_TYPE = NicType::E1000;
                    MAC_ADDRESS = mac;
                    NIC_IO_BASE = io_base;
                    NIC_MEM_BASE = mem_base;
                    NIC_IS_IO = is_io;
                    LINK_UP = true;
                }
                info!("net: e1000 at default location initialized successfully");
                nic_found = true;
            }
        }
        
        // Try RTL8139 at common I/O port
        if !nic_found {
            // RTL8139 is often at I/O 0xC000
            if let Some(mac) = rtl8139_init(0xC000) {
                unsafe {
                    NIC_PRESENT = true;
                    NIC_INITIALIZED = true;
                    NIC_TYPE = NicType::RTL8139;
                    MAC_ADDRESS = mac;
                    NIC_IO_BASE = 0xC000;
                    NIC_MEM_BASE = 0;
                    NIC_IS_IO = true;
                    LINK_UP = true;
                }
                info!("net: RTL8139 at 0xC000 initialized successfully");
                nic_found = true;
            }
        }
    }
    
    if !nic_found {
        info!("net: no network card found");
    }

    // Notify RS that we are up.
    let _ = libsys::ipc::send(
        common::Endpoint::new(0x1A),
        &{
            let mut m = RawMessage::zeroed();
            m.set_m_type(0x701); // RS_UP
            m
        },
    );
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    if !unsafe { NIC_INITIALIZED } {
        reply.set_m_type(call);
        reply.set_u32(4, 0);
        return Some(reply);
    }
    
    match call {
        NET_OPEN => {
            reply.set_m_type(NET_OPEN);
            reply.set_u32(4, 0);
        }
        NET_CLOSE => {
            reply.set_m_type(NET_CLOSE);
            reply.set_u32(4, 0);
        }
        NET_READ => {
            let count = msg.get_u32(8) as usize;
            let buf_ptr = msg.get_u32(12) as usize;

            let mut packet_buf = [0u8; 2048];
            let len = match unsafe { NIC_TYPE } {
                NicType::E1000 => {
                    let io_base = unsafe { NIC_IO_BASE };
                    let mem_base = unsafe { NIC_MEM_BASE };
                    let is_io = unsafe { NIC_IS_IO };
                    e1000_receive(&mut packet_buf, io_base, mem_base, is_io)
                }
                NicType::RTL8139 => {
                    let io_base = unsafe { NIC_IO_BASE };
                    rtl8139_receive(&mut packet_buf, io_base)
                }
                NicType::VirtioNet => {
                    virtio_net_receive(&mut packet_buf)
                }
                NicType::None => None,
            };

            if let Some(n) = len {
                let copy_len = n.min(count);
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        packet_buf.as_ptr(),
                        buf_ptr as *mut u8,
                        copy_len,
                    );
                    RX_BYTES += copy_len as u64;
                }
                reply.set_m_type(NET_READ);
                reply.set_u32(4, copy_len as u32);
            } else {
                reply.set_m_type(NET_READ);
                reply.set_u32(4, 0);
            }
        }
        NET_WRITE | NET_PUT => {
            let count = msg.get_u32(8) as usize;
            let buf_ptr = msg.get_u32(12) as usize;

            let packet_buf = unsafe {
                core::slice::from_raw_parts(buf_ptr as *const u8, count)
            };

            let success = match unsafe { NIC_TYPE } {
                NicType::E1000 => {
                    let io_base = unsafe { NIC_IO_BASE };
                    let mem_base = unsafe { NIC_MEM_BASE };
                    let is_io = unsafe { NIC_IS_IO };
                    e1000_transmit(packet_buf, io_base, mem_base, is_io)
                }
                NicType::RTL8139 => {
                    let io_base = unsafe { NIC_IO_BASE };
                    rtl8139_transmit(packet_buf, io_base)
                }
                NicType::VirtioNet => {
                    virtio_net_transmit(packet_buf)
                }
                NicType::None => false,
            };

            if success {
                unsafe { TX_BYTES += count as u64; }
                reply.set_m_type(call);
                reply.set_u32(4, count as u32);
            } else {
                reply.set_m_type(call);
                reply.set_u32(4, 0);
            }
        }
        NET_IOCTL => {
            let req = msg.get_u32(4);
            let val = msg.get_u32(8);

            match req {
                0x100 => {
                    unsafe { LINK_UP = val != 0; }
                }
                0x101 => {
                    reply.set_u32(8, if unsafe { LINK_UP } { 1 } else { 0 });
                }
                0x102 => {
                    // Get NIC type
                    let nic_type = match unsafe { NIC_TYPE } {
                        NicType::E1000 => 1u32,
                        NicType::RTL8139 => 2,
                        NicType::VirtioNet => 3,
                        NicType::None => 0,
                    };
                    reply.set_u32(8, nic_type);
                }
                0x200 => {
                    let mac = unsafe { MAC_ADDRESS };
                    reply.set_u32(8, u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]));
                    reply.set_u32(12, u32::from_le_bytes([mac[4], mac[5], 0, 0]));
                }
                _ => {}
            }

            reply.set_m_type(NET_IOCTL);
            reply.set_u32(4, 0);
        }
        NET_GETSTAT => {
            reply.set_m_type(NET_GETSTAT);
            unsafe {
                reply.set_u32(4, if LINK_UP { 1 } else { 0 });
                reply.set_u32(8, (RX_BYTES & 0xFFFF_FFFF) as u32);
                reply.set_u32(12, (TX_BYTES & 0xFFFF_FFFF) as u32);
            }
        }
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    Some(reply)
}
