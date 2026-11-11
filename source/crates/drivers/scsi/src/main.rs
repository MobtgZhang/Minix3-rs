//! SCSI (Small Computer System Interface) Driver
//!
//! This module implements a SCSI host adapter driver for Minix3.
//! SCSI is a standard protocol for communication between computers
//! and peripheral devices.
//!
//! # Features
//!
//! - SCSI command execution
//! - Device discovery (Inquiry)
//! - Read/Write operations
//! - Sense data handling
//! - Multiple LUN support

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

mod scsi_cmd;
mod scsi_device;
mod scsi_host;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use scsi_cmd::ScsiDeviceType;
use scsi_device::ScsiDevice;
use scsi_host::ScsiHost;

/// SCSI endpoint
pub const SCSI_ENDPOINT: Endpoint = Endpoint::new(0x60);

/// SCSI operations
const SCSI_OP_INQUIRY: u32 = 0x0001;
const SCSI_OP_READ: u32 = 0x0002;
const SCSI_OP_WRITE: u32 = 0x0003;
const SCSI_OP_TEST_UNIT_READY: u32 = 0x0004;
const SCSI_OP_REQUEST_SENSE: u32 = 0x0005;
const SCSI_OP_READ_CAPACITY: u32 = 0x0006;
const SCSI_OP_SYNC: u32 = 0x0007;
const SCSI_OP_INIT: u32 = 0x0008;
const SCSI_OP_DEVICE_INFO: u32 = 0x0009;

/// Maximum number of SCSI devices
const MAX_SCSI_DEVICES: usize = 16;
/// Maximum number of LUNs per target
const MAX_LUNS: usize = 8;

/// SCSI target ID
#[derive(Debug, Clone, Copy)]
pub struct ScsiTargetId {
    /// Bus number
    pub bus: u8,
    /// Target ID
    pub target: u8,
    /// Logical Unit Number
    pub lun: u8,
}

impl ScsiTargetId {
    pub fn new(bus: u8, target: u8, lun: u8) -> Self {
        Self { bus, target, lun }
    }
}

/// SCSI request block
#[derive(Debug)]
struct ScsiRequest {
    /// Request ID
    pub id: u32,
    /// Target ID
    pub target: ScsiTargetId,
    /// Command buffer
    pub cmd: [u8; 16],
    /// Command length
    pub cmd_len: u8,
    /// Data buffer
    pub data_ptr: usize,
    /// Data length
    pub data_len: usize,
    /// Direction (0=none, 1=in, 2=out)
    pub direction: u8,
    /// Timeout in ms
    pub timeout: u32,
    /// Status
    pub status: i32,
}

impl ScsiRequest {
    pub fn new(id: u32, target: ScsiTargetId) -> Self {
        Self {
            id,
            target,
            cmd: [0; 16],
            cmd_len: 0,
            data_ptr: 0,
            data_len: 0,
            direction: 0,
            timeout: 5000,
            status: 0,
        }
    }
}

/// SCSI state
struct ScsiState {
    /// Host adapter
    host: Option<ScsiHost>,
    /// Connected devices
    devices: [Option<ScsiDevice>; MAX_SCSI_DEVICES],
    /// Pending requests
    request_id: u32,
    /// Is initialized
    initialized: bool,
}

impl ScsiState {
    pub const fn new() -> Self {
        Self {
            host: None,
            devices: [const { None }; MAX_SCSI_DEVICES],
            request_id: 0,
            initialized: false,
        }
    }
    
    /// Allocate a device slot
    fn alloc_device(&mut self) -> Option<usize> {
        for i in 0..MAX_SCSI_DEVICES {
            if self.devices[i].is_none() {
                return Some(i);
            }
        }
        None
    }
    
    /// Register a device
    fn register_device(&mut self, device: ScsiDevice) -> Option<usize> {
        if let Some(slot) = self.alloc_device() {
            self.devices[slot] = Some(device);
            Some(slot)
        } else {
            None
        }
    }
    
    /// Get next request ID
    fn next_request_id(&mut self) -> u32 {
        self.request_id += 1;
        self.request_id
    }
}

static mut SCSI_STATE: ScsiState = ScsiState::new();

/// Initialize SCSI subsystem
fn scsi_init() {
    info!("scsi: SCSI subsystem initializing");
    
    unsafe {
        SCSI_STATE = ScsiState::new();
        
        // Initialize host adapter
        let mut host = ScsiHost::new();
        
        if host.probe().is_ok() {
            SCSI_STATE.host = Some(host);
            
            // Scan for devices
            let count = scan_devices();
            info!("scsi: found {} devices", count);
            
            SCSI_STATE.initialized = true;
        } else {
            info!("scsi: no SCSI host adapter found");
        }
    }
}

/// Scan for SCSI devices
fn scan_devices() -> usize {
    let mut count = 0;
    
    unsafe {
        // Scan all possible target IDs
        for target in 0..8 {
            for lun in 0..MAX_LUNS {
                let target_id = ScsiTargetId::new(0, target as u8, lun as u8);
                
                // Try INQUIRY command
                if let Some(device) = probe_device(target_id) {
                    if let Some(slot) = SCSI_STATE.register_device(device) {
                        info!("scsi: device at slot {}: target={}, lun={}", 
                              slot, target, lun);
                        count += 1;
                    }
                }
            }
        }
    }
    
    count
}

/// Probe a single device
fn probe_device(target: ScsiTargetId) -> Option<ScsiDevice> {
    // Create inquiry buffer
    let mut inquiry_buf = [0u8; 36];
    
    // Build INQUIRY command
    let mut cmd = [0u8; 16];
    cmd[0] = 0x12; // INQUIRY
    cmd[1] = (target.lun & 0x1F) << 5; // LUN in bits 5-7
    cmd[2] = 0; // Page code
    cmd[3] = 0; // Reserved
    cmd[4] = 36; // Allocation length
    cmd[5] = 0; // Control
    
    // In real implementation, would send command via host adapter
    // For now, return None as we don't have actual hardware
    
    // Check response
    if inquiry_buf[0] != 0 {
        let device_type = ScsiDeviceType::from_u8(inquiry_buf[0] & 0x1F);
        let vendor = &inquiry_buf[8..16];
        let product = &inquiry_buf[16..32];
        
        Some(ScsiDevice::new(target, device_type, vendor, product))
    } else {
        None
    }
}

/// Execute SCSI command
fn execute_command(target: ScsiTargetId, cmd: &[u8], data_ptr: usize, 
                   data_len: usize, direction: u8) -> Result<usize, Error> {
    unsafe {
        if let Some(ref mut host) = SCSI_STATE.host {
            host.execute(target, cmd, data_ptr, data_len, direction)
        } else {
            Err(Error::NoDev)
        }
    }
}

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    match call {
        SCSI_OP_INIT => {
            scsi_init();
            reply.set_m_type(SCSI_OP_INIT);
            reply.set_u32(4, if unsafe { SCSI_STATE.initialized } { 1 } else { 0 });
        }
        
        SCSI_OP_INQUIRY => {
            let device_idx = msg.get_u32(4) as usize;
            let buf_ptr = msg.get_u32(8) as usize;
            let buf_len = msg.get_u32(12) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_INQUIRY);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = SCSI_STATE.devices[device_idx] {
                    let buf = unsafe {
                        core::slice::from_raw_parts_mut(buf_ptr as *mut u8, buf_len.min(36))
                    };
                    match device.inquiry(buf) {
                        Ok(n) => {
                            reply.set_m_type(SCSI_OP_INQUIRY);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(SCSI_OP_INQUIRY);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(SCSI_OP_INQUIRY);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        SCSI_OP_READ => {
            let device_idx = msg.get_u32(4) as usize;
            let lba = msg.get_u64(8);
            let count = msg.get_u32(16) as usize;
            let buf_ptr = msg.get_u32(20) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_READ);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = SCSI_STATE.devices[device_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, count);
                    match device.read(lba, buf) {
                        Ok(n) => {
                            reply.set_m_type(SCSI_OP_READ);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(SCSI_OP_READ);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(SCSI_OP_READ);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        SCSI_OP_WRITE => {
            let device_idx = msg.get_u32(4) as usize;
            let lba = msg.get_u64(8);
            let count = msg.get_u32(16) as usize;
            let buf_ptr = msg.get_u32(20) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_WRITE);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = SCSI_STATE.devices[device_idx] {
                    let buf = core::slice::from_raw_parts(buf_ptr as *const u8, count);
                    match device.write(lba, buf) {
                        Ok(n) => {
                            reply.set_m_type(SCSI_OP_WRITE);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(SCSI_OP_WRITE);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(SCSI_OP_WRITE);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        SCSI_OP_TEST_UNIT_READY => {
            let device_idx = msg.get_u32(4) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_TEST_UNIT_READY);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = SCSI_STATE.devices[device_idx] {
                    match device.test_ready() {
                        Ok(_) => {
                            reply.set_m_type(SCSI_OP_TEST_UNIT_READY);
                            reply.set_u32(4, 0);
                        }
                        Err(e) => {
                            reply.set_m_type(SCSI_OP_TEST_UNIT_READY);
                            reply.set_u32(4, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(SCSI_OP_TEST_UNIT_READY);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        SCSI_OP_READ_CAPACITY => {
            let device_idx = msg.get_u32(4) as usize;
            let buf_ptr = msg.get_u32(8) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_READ_CAPACITY);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = SCSI_STATE.devices[device_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, 8);
                    match device.read_capacity(buf) {
                        Ok(n) => {
                            reply.set_m_type(SCSI_OP_READ_CAPACITY);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(SCSI_OP_READ_CAPACITY);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(SCSI_OP_READ_CAPACITY);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        SCSI_OP_SYNC => {
            let device_idx = msg.get_u32(4) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_SYNC);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = SCSI_STATE.devices[device_idx] {
                    match device.sync() {
                        Ok(_) => {
                            reply.set_m_type(SCSI_OP_SYNC);
                            reply.set_u32(4, 0);
                        }
                        Err(e) => {
                            reply.set_m_type(SCSI_OP_SYNC);
                            reply.set_u32(4, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(SCSI_OP_SYNC);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        SCSI_OP_DEVICE_INFO => {
            let device_idx = msg.get_u32(4) as usize;
            
            if device_idx >= MAX_SCSI_DEVICES {
                reply.set_m_type(SCSI_OP_DEVICE_INFO);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref device) = SCSI_STATE.devices[device_idx] {
                    reply.set_m_type(SCSI_OP_DEVICE_INFO);
                    reply.set_u32(4, device.target().bus as u32);
                    reply.set_u32(8, device.target().target as u32);
                    reply.set_u32(12, device.target().lun as u32);
                    reply.set_u32(16, device.device_type() as u32);
                } else {
                    reply.set_m_type(SCSI_OP_DEVICE_INFO);
                    reply.set_m_type(SCSI_OP_DEVICE_INFO);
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
    info!("scsi: SCSI driver starting (endpoint {:?})", SCSI_ENDPOINT);
    scsi_init();
    run_server(handle)
}
