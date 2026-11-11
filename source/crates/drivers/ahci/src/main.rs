//! AHCI (Advanced Host Controller Interface) SATA Driver
//!
//! This driver implements the AHCI 1.0 specification for SATA storage devices.
//! It supports:
//! - SATA AHCI controllers (Intel, AMD, etc.)
//! - PIO and DMA transfer modes
//! - Native Command Queuing (NCQ)
//! - Hot-plug detection
//! - Port multipliers
//!
//! # AHCI Architecture
//!
//! - Host Controller manages multiple ports
//! - Each port connects to one SATA device
//! - FIS (Frame Information Structure) is used for communication
//! - DMA is used for data transfers

#![no_std]
#![no_main]
#![allow(dead_code)]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

mod hba;
mod port;
mod fis;
mod command;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use hba::{AhciController, AHCI_CONTROLLER};
use port::{AhciPort, PortType};

/// AHCI Driver endpoint
pub const AHCI_ENDPOINT: Endpoint = Endpoint::new(0x36);

/// AHCI Driver Operations
const AHCI_INIT: u32 = 0x0001;
const AHCI_READ: u32 = 0x0002;
const AHCI_WRITE: u32 = 0x0003;
const AHCI_IDENTIFY: u32 = 0x0004;
const AHCI_FLUSH: u32 = 0x0005;
const AHCI_GET_INFO: u32 = 0x0006;
const AHCI_RESET: u32 = 0x0007;
const AHCI_PORT_INIT: u32 = 0x0008;

/// Number of ports supported
const MAX_PORTS: usize = 32;

/// Device information
#[derive(Debug, Clone)]
struct DeviceInfo {
    /// Device type (SATA, SATAPI, SMB, SEMB, PortMultiplier)
    port_type: u8,
    /// Serial ATA device signature
    signature: u32,
    /// Device present flag
    present: bool,
    /// LBA sectors count
    lba_sectors: u64,
    /// Sector size
    sector_size: u32,
    /// Device model name
    model: [u8; 40],
    /// Device serial number
    serial: [u8; 20],
    /// Device revision
    revision: [u8; 8],
}

impl DeviceInfo {
    /// Constant constructor used for the static device array.
    const fn new() -> Self {
        Self {
            port_type: 0,
            signature: 0,
            present: false,
            lba_sectors: 0,
            sector_size: 512,
            model: [0; 40],
            serial: [0; 20],
            revision: [0; 8],
        }
    }
}

impl Default for DeviceInfo {
    fn default() -> Self {
        Self {
            port_type: 0,
            signature: 0,
            present: false,
            lba_sectors: 0,
            sector_size: 512,
            model: [0; 40],
            serial: [0; 20],
            revision: [0; 8],
        }
    }
}

/// Global device info array
static mut DEVICES: [DeviceInfo; MAX_PORTS] = [const { DeviceInfo::new() }; MAX_PORTS];

/// Initialize AHCI controller
fn ahci_init() {
    info!("ahci: initializing AHCI controller");
    
    unsafe {
        // Try to detect AHCI controller
        if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
            if controller.init() {
                info!("ahci: controller initialized successfully");
                
                // Scan all ports
                for i in 0..MAX_PORTS {
                    if let Some(port) = controller.port(i) {
                        if port.is_present() {
                            let port_type = port.get_port_type();
                            info!("ahci: port {} present, type: {:?}", i, port_type);
                            
                            DEVICES[i].present = true;
                            DEVICES[i].port_type = port_type as u8;
                            DEVICES[i].signature = port.read_signature();
                            
                            // Configure port
                            if port.configure() {
                                info!("ahci: port {} configured", i);
                                
                                // Read device identity
                                let mut identity = [0u16; 256];
                                if port.identify(&mut identity) {
                                    parse_identity(i, &identity);
                                }
                            }
                        }
                    }
                }
            } else {
                info!("ahci: no AHCI controller found");
            }
        }
    }
}

/// Parse ATA IDENTIFY device data
fn parse_identity(port_idx: usize, identity: &[u16; 256]) {
    unsafe {
        // Word 0: General configuration
        let config = identity[0];
        
        // Word 1-20: Model name (word-swapped ASCII)
        for i in 0..20 {
            let w = identity[27 + i];
            DEVICES[port_idx].model[i * 2] = (w >> 8) as u8;
            DEVICES[port_idx].model[i * 2 + 1] = w as u8;
        }
        
        // Word 10-19: Serial number
        for i in 0..10 {
            let w = identity[10 + i];
            DEVICES[port_idx].serial[i * 2] = (w >> 8) as u8;
            DEVICES[port_idx].serial[i * 2 + 1] = w as u8;
        }
        
        // Word 23-26: Firmware revision
        for i in 0..4 {
            let w = identity[23 + i];
            DEVICES[port_idx].revision[i * 2] = (w >> 8) as u8;
            DEVICES[port_idx].revision[i * 2 + 1] = w as u8;
        }
        
        // Check if LBA supported (word 49, bit 9)
        if identity[49] & (1 << 9) != 0 {
            // Word 60-61: Total LBA sectors (28-bit)
            let lba_low = identity[60] as u64;
            let lba_high = identity[61] as u64;
            DEVICES[port_idx].lba_sectors = lba_low | (lba_high << 16);
        }
        
        // Check if 48-bit LBA supported (word 83, bit 10)
        if identity[83] & (1 << 10) != 0 {
            // Word 100-103: Total LBA sectors (48-bit)
            DEVICES[port_idx].lba_sectors = 
                (identity[100] as u64) |
                ((identity[101] as u64) << 16) |
                ((identity[102] as u64) << 32) |
                ((identity[103] as u64) << 48);
        }
        
        // Word 106: Sector size
        if identity[106] & (1 << 12) != 0 {
            // Sector size is not 512
            // Words 117-118 contain the sector size
            DEVICES[port_idx].sector_size = identity[117] as u32;
        }
        
        info!("ahci: device {} - {} sectors",
              port_idx, DEVICES[port_idx].lba_sectors);
    }
}

/// Read sectors from device
fn ahci_read(port_idx: usize, lba: u64, count: u32, buffer: usize) -> Result<u32, Error> {
    if port_idx >= MAX_PORTS {
        return Err(Error::Inval);
    }
    
    if !unsafe { DEVICES[port_idx].present } {
        return Err(Error::NoEnt);
    }
    
    let sector_size = unsafe { DEVICES[port_idx].sector_size } as usize;
    let total_bytes = (count as usize).min(sector_size * 256); // Limit to 256 sectors max
    
    let buf_ptr = buffer as *mut u8;
    let mut remaining = total_bytes;
    let mut current_lba = lba;
    
    while remaining > 0 {
        let sectors_to_read = ((remaining / sector_size) as u32).min(128); // Max 128 sectors per command
        
        unsafe {
            if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
                if let Some(port) = controller.port(port_idx) {
                    let result = port.read_sectors(current_lba, sectors_to_read, buf_ptr);
                    if result < 0 {
                        return Err(Error::Io);
                    }
                    remaining -= result as usize;
                    current_lba += sectors_to_read as u64;
                } else {
                    return Err(Error::NoEnt);
                }
            } else {
                return Err(Error::NoEnt);
            }
        }
    }
    
    Ok(total_bytes as u32)
}

/// Write sectors to device
fn ahci_write(port_idx: usize, lba: u64, count: u32, buffer: usize) -> Result<u32, Error> {
    if port_idx >= MAX_PORTS {
        return Err(Error::Inval);
    }
    
    if !unsafe { DEVICES[port_idx].present } {
        return Err(Error::NoEnt);
    }
    
    let sector_size = unsafe { DEVICES[port_idx].sector_size } as usize;
    let total_bytes = (count as usize).min(sector_size * 256);
    
    let buf_ptr = buffer as *const u8;
    let mut remaining = total_bytes;
    let mut current_lba = lba;
    
    while remaining > 0 {
        let sectors_to_write = ((remaining / sector_size) as u32).min(128);
        
        unsafe {
            if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
                if let Some(port) = controller.port(port_idx) {
                    let result = port.write_sectors(current_lba, sectors_to_write, buf_ptr);
                    if result < 0 {
                        return Err(Error::Io);
                    }
                    remaining -= result as usize;
                    current_lba += sectors_to_write as u64;
                } else {
                    return Err(Error::NoEnt);
                }
            } else {
                return Err(Error::NoEnt);
            }
        }
    }
    
    Ok(total_bytes as u32)
}

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    match call {
        AHCI_INIT => {
            ahci_init();
            reply.set_m_type(AHCI_INIT);
            reply.set_u32(4, 0);
        }
        
        AHCI_READ => {
            let port_idx = msg.get_u32(4) as usize;
            let lba_low = msg.get_u32(8) as u64;
            let lba_high = msg.get_u32(12) as u64;
            let lba = lba_low | (lba_high << 32);
            let count = msg.get_u32(16);
            let buffer = msg.get_u32(20) as usize;
            
            match ahci_read(port_idx, lba, count, buffer) {
                Ok(bytes_read) => {
                    reply.set_m_type(AHCI_READ);
                    reply.set_u32(4, bytes_read);
                }
                Err(e) => {
                    reply.set_m_type(AHCI_READ);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, e as u32);
                }
            }
        }
        
        AHCI_WRITE => {
            let port_idx = msg.get_u32(4) as usize;
            let lba_low = msg.get_u32(8) as u64;
            let lba_high = msg.get_u32(12) as u64;
            let lba = lba_low | (lba_high << 32);
            let count = msg.get_u32(16);
            let buffer = msg.get_u32(20) as usize;
            
            match ahci_write(port_idx, lba, count, buffer) {
                Ok(bytes_written) => {
                    reply.set_m_type(AHCI_WRITE);
                    reply.set_u32(4, bytes_written);
                }
                Err(e) => {
                    reply.set_m_type(AHCI_WRITE);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, e as u32);
                }
            }
        }
        
        AHCI_IDENTIFY => {
            let port_idx = msg.get_u32(4) as usize;
            let buffer = msg.get_u32(8) as usize;
            
            if port_idx >= MAX_PORTS || !unsafe { DEVICES[port_idx].present } {
                reply.set_m_type(AHCI_IDENTIFY);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
                    if let Some(port) = controller.port(port_idx) {
                        let identity_buf = buffer as *mut u16;
                        let identity = core::slice::from_raw_parts_mut(identity_buf, 256);
                        if port.identify(identity) {
                            reply.set_m_type(AHCI_IDENTIFY);
                            reply.set_u32(4, 0);
                        } else {
                            reply.set_m_type(AHCI_IDENTIFY);
                            reply.set_u32(4, 0xFFFFFFFF);
                        }
                    } else {
                        reply.set_m_type(AHCI_IDENTIFY);
                        reply.set_u32(4, 0xFFFFFFFF);
                    }
                } else {
                    reply.set_m_type(AHCI_IDENTIFY);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        AHCI_FLUSH => {
            let port_idx = msg.get_u32(4) as usize;
            
            if port_idx >= MAX_PORTS || !unsafe { DEVICES[port_idx].present } {
                reply.set_m_type(AHCI_FLUSH);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
                    if let Some(port) = controller.port(port_idx) {
                        if port.flush_cache() {
                            reply.set_m_type(AHCI_FLUSH);
                            reply.set_u32(4, 0);
                        } else {
                            reply.set_m_type(AHCI_FLUSH);
                            reply.set_u32(4, 0xFFFFFFFF);
                        }
                    } else {
                        reply.set_m_type(AHCI_FLUSH);
                        reply.set_u32(4, 0xFFFFFFFF);
                    }
                } else {
                    reply.set_m_type(AHCI_FLUSH);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        AHCI_GET_INFO => {
            let port_idx = msg.get_u32(4) as usize;
            
            if port_idx >= MAX_PORTS {
                reply.set_m_type(AHCI_GET_INFO);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                let dev = &DEVICES[port_idx];
                reply.set_m_type(AHCI_GET_INFO);
                reply.set_u32(4, if dev.present { 1 } else { 0 });
                reply.set_u32(8, dev.port_type as u32);
                reply.set_u32(12, (dev.lba_sectors & 0xFFFFFFFF) as u32);
                reply.set_u32(16, ((dev.lba_sectors >> 32) & 0xFFFFFFFF) as u32);
                reply.set_u32(20, dev.sector_size);
            }
        }
        
        AHCI_RESET => {
            unsafe {
                if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
                    if controller.reset() {
                        reply.set_m_type(AHCI_RESET);
                        reply.set_u32(4, 0);
                    } else {
                        reply.set_m_type(AHCI_RESET);
                        reply.set_u32(4, 0xFFFFFFFF);
                    }
                } else {
                    reply.set_m_type(AHCI_RESET);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        AHCI_PORT_INIT => {
            let port_idx = msg.get_u32(4) as usize;
            
            if port_idx >= MAX_PORTS {
                reply.set_m_type(AHCI_PORT_INIT);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(controller) = AHCI_CONTROLLER.lock().as_mut() {
                    if let Some(port) = controller.port(port_idx) {
                        if port.configure() {
                            reply.set_m_type(AHCI_PORT_INIT);
                            reply.set_u32(4, 0);
                        } else {
                            reply.set_m_type(AHCI_PORT_INIT);
                            reply.set_u32(4, 0xFFFFFFFF);
                        }
                    } else {
                        reply.set_m_type(AHCI_PORT_INIT);
                        reply.set_u32(4, 0xFFFFFFFF);
                    }
                } else {
                    reply.set_m_type(AHCI_PORT_INIT);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    
    Some(reply)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("ahci: AHCI SATA driver starting (endpoint {:?})", AHCI_ENDPOINT);
    
    // Initialize AHCI controller
    ahci_init();
    
    // Notify RS that we are up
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
