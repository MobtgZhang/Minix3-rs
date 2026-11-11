//! USB Mass Storage Class Driver
//!
//! This module implements a USB Mass Storage Class (MSC) driver.
//! It supports USB flash drives, external hard drives, and card readers.
//!
//! # Features
//!
//! - Bulk-only transport (BOT) protocol
//! - SCSI command translation
//! - Multiple LUNs support
//! - Read/Write operations
//! - Device hot-plug support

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

mod usb_msc;
mod scsi_translator;
mod bulkonly;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use usb_msc::UsbMscDevice;
use bulkonly::BulkOnlyTransport;

/// USB Storage endpoint
pub const USB_STORAGE_ENDPOINT: Endpoint = Endpoint::new(0x62);

/// USB Storage operations
const USB_STOR_OP_INIT: u32 = 0x0001;
const USB_STOR_OP_READ: u32 = 0x0002;
const USB_STOR_OP_WRITE: u32 = 0x0003;
const USB_STOR_OP_SYNC: u32 = 0x0004;
const USB_STOR_OP_GET_INFO: u32 = 0x0005;
const USB_STOR_OP_EJECT: u32 = 0x0006;

/// Maximum number of USB storage devices
const MAX_USB_STOR_DEVICES: usize = 8;

/// USB Storage state
struct UsbStorState {
    /// Connected devices
    devices: [Option<UsbMscDevice>; MAX_USB_STOR_DEVICES],
    /// Number of devices
    device_count: usize,
    /// Is initialized
    initialized: bool,
}

impl UsbStorState {
    pub const fn new() -> Self {
        Self {
            devices: [const { None }; MAX_USB_STOR_DEVICES],
            device_count: 0,
            initialized: false,
        }
    }
    
    /// Add a device
    fn add_device(&mut self, device: UsbMscDevice) -> Option<usize> {
        for i in 0..MAX_USB_STOR_DEVICES {
            if self.devices[i].is_none() {
                self.devices[i] = Some(device);
                self.device_count += 1;
                return Some(i);
            }
        }
        None
    }
    
    /// Remove a device
    fn remove_device(&mut self, idx: usize) -> bool {
        if idx >= MAX_USB_STOR_DEVICES {
            return false;
        }
        if self.devices[idx].is_some() {
            self.devices[idx] = None;
            self.device_count -= 1;
            return true;
        }
        false
    }
}

static mut USB_STOR_STATE: UsbStorState = UsbStorState::new();

/// Initialize USB Storage driver
fn usb_stor_init() {
    info!("usb_storage: USB Mass Storage driver initializing");
    
    unsafe {
        USB_STOR_STATE = UsbStorState::new();
        
        // Scan for USB storage devices
        let count = scan_devices();
        info!("usb_storage: found {} devices", count);
        
        USB_STOR_STATE.initialized = count > 0;
    }
}

/// Scan for USB storage devices
fn scan_devices() -> usize {
    let mut count = 0;
    
    unsafe {
        // In real implementation, would scan USB bus for mass storage devices
        // USB Mass Storage devices have:
        // - Class code 0x08 (Mass Storage)
        // - Subclass codes: 0x00-0x06
        // - Protocol codes: 0x00 (CBI), 0x01 (BOT), 0x50 (BBB)
        
        // For now, we just return 0 as we don't have actual USB hardware
        // In real implementation:
        // for each USB device:
        //   if device.class == 0x08:
        //     init_device(device)
    }
    
    count
}

/// Add a new device
fn add_device(device: UsbMscDevice) -> Option<usize> {
    unsafe {
        let idx = USB_STOR_STATE.add_device(device);
        if idx.is_some() {
            info!("usb_storage: device added at index {}", idx.unwrap());
        }
        idx
    }
}

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    match call {
        USB_STOR_OP_INIT => {
            usb_stor_init();
            reply.set_m_type(USB_STOR_OP_INIT);
            reply.set_u32(4, if unsafe { USB_STOR_STATE.initialized } { 1 } else { 0 });
            reply.set_u32(8, unsafe { USB_STOR_STATE.device_count as u32 });
        }
        
        USB_STOR_OP_READ => {
            let device_idx = msg.get_u32(4) as usize;
            let lba = msg.get_u64(8);
            let count = msg.get_u32(16) as usize;
            let buf_ptr = msg.get_u32(20) as usize;
            
            if device_idx >= MAX_USB_STOR_DEVICES {
                reply.set_m_type(USB_STOR_OP_READ);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = USB_STOR_STATE.devices[device_idx] {
                    let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, count);
                    match device.read(lba, buf) {
                        Ok(n) => {
                            reply.set_m_type(USB_STOR_OP_READ);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(USB_STOR_OP_READ);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(USB_STOR_OP_READ);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        USB_STOR_OP_WRITE => {
            let device_idx = msg.get_u32(4) as usize;
            let lba = msg.get_u64(8);
            let count = msg.get_u32(16) as usize;
            let buf_ptr = msg.get_u32(20) as usize;
            
            if device_idx >= MAX_USB_STOR_DEVICES {
                reply.set_m_type(USB_STOR_OP_WRITE);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = USB_STOR_STATE.devices[device_idx] {
                    let buf = core::slice::from_raw_parts(buf_ptr as *const u8, count);
                    match device.write(lba, buf) {
                        Ok(n) => {
                            reply.set_m_type(USB_STOR_OP_WRITE);
                            reply.set_u32(4, n as u32);
                        }
                        Err(e) => {
                            reply.set_m_type(USB_STOR_OP_WRITE);
                            reply.set_u32(4, 0xFFFFFFFF);
                            reply.set_u32(8, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(USB_STOR_OP_WRITE);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        USB_STOR_OP_SYNC => {
            let device_idx = msg.get_u32(4) as usize;
            
            if device_idx >= MAX_USB_STOR_DEVICES {
                reply.set_m_type(USB_STOR_OP_SYNC);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = USB_STOR_STATE.devices[device_idx] {
                    match device.sync() {
                        Ok(_) => {
                            reply.set_m_type(USB_STOR_OP_SYNC);
                            reply.set_u32(4, 0);
                        }
                        Err(e) => {
                            reply.set_m_type(USB_STOR_OP_SYNC);
                            reply.set_u32(4, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(USB_STOR_OP_SYNC);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
                }
            }
        }
        
        USB_STOR_OP_GET_INFO => {
            let device_idx = msg.get_u32(4) as usize;
            
            if device_idx >= MAX_USB_STOR_DEVICES {
                reply.set_m_type(USB_STOR_OP_GET_INFO);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref device) = USB_STOR_STATE.devices[device_idx] {
                    reply.set_m_type(USB_STOR_OP_GET_INFO);
                    reply.set_u64(8, device.block_count());
                    reply.set_u32(16, device.block_size());
                    reply.set_u64(24, device.capacity());
                    reply.set_u32(32, device.removable() as u32);
                } else {
                    reply.set_m_type(USB_STOR_OP_GET_INFO);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        USB_STOR_OP_EJECT => {
            let device_idx = msg.get_u32(4) as usize;
            
            if device_idx >= MAX_USB_STOR_DEVICES {
                reply.set_m_type(USB_STOR_OP_EJECT);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut device) = USB_STOR_STATE.devices[device_idx] {
                    match device.eject() {
                        Ok(_) => {
                            USB_STOR_STATE.remove_device(device_idx);
                            reply.set_m_type(USB_STOR_OP_EJECT);
                            reply.set_u32(4, 0);
                        }
                        Err(e) => {
                            reply.set_m_type(USB_STOR_OP_EJECT);
                            reply.set_u32(4, e as u32);
                        }
                    }
                } else {
                    reply.set_m_type(USB_STOR_OP_EJECT);
                    reply.set_u32(4, Error::NoEnt.errno() as u32);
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
    info!("usb_storage: USB Mass Storage driver starting (endpoint {:?})", USB_STORAGE_ENDPOINT);
    usb_stor_init();
    run_server(handle)
}
