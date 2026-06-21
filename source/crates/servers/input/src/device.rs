//! Input Device Management

#![no_std]

extern crate alloc;

use common::Endpoint;
use crate::constants::*;
use crate::buffer::{RingBuffer, InputEvent};

// ============================================================================
// Input Device
// ============================================================================

#[derive(Clone, Debug)]
pub struct InputDevice {
    pub minor: u32,
    pub owner: Endpoint,
    pub device_id: u32,
    pub buffer: RingBuffer,
    pub opened: bool,
}

impl InputDevice {
    pub fn new(minor: u32) -> Self {
        Self {
            minor,
            owner: Endpoint::new(0),
            device_id: 0,
            buffer: RingBuffer::new(),
            opened: false,
        }
    }
}

// ============================================================================
// Device Manager
// ============================================================================

pub struct InputDeviceManager {
    devices: [Option<InputDevice>; INPUT_DEV_MAX],
    next_id: u32,
}

impl InputDeviceManager {
    pub const fn new() -> Self {
        Self {
            devices: [None; INPUT_DEV_MAX],
            next_id: 1,
        }
    }

    pub fn register_device(&mut self, minor: u32) -> usize {
        for (i, slot) in self.devices.iter_mut().enumerate() {
            if slot.is_none() {
                let mut device = InputDevice::new(minor);
                device.device_id = self.next_id;
                self.next_id += 1;
                *slot = Some(device);
                return i;
            }
        }
        INPUT_DEV_MAX
    }

    pub fn add_event(&mut self, device_id: usize, page: u16, code: u16, value: i32) {
        for device in &mut self.devices {
            if let Some(ref mut d) = device {
                if d.device_id == device_id as u32 {
                    let event = InputEvent::new(page, code, value, 0, device_id as u16);
                    d.buffer.push(event);
                    return;
                }
            }
        }
    }

    pub fn get_device(&self, device_id: u32) -> Option<&InputDevice> {
        for device in &self.devices {
            if let Some(ref d) = device {
                if d.device_id == device_id {
                    return Some(d);
                }
            }
        }
        None
    }
}
