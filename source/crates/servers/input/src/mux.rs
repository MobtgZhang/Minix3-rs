//! Input Multiplexer
//!
//! Handles keyboard and mouse multiplexing between devices and applications.

use common::Endpoint;

use crate::constants::*;
use crate::buffer::InputEvent;
use crate::device::InputDeviceManager;

// ============================================================================
// Mux Types
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MuxType {
    Keyboard,
    Mouse,
}

// ============================================================================
// Input Multiplexer
// ============================================================================

pub struct InputMux {
    // Track mux state if needed
}

impl InputMux {
    pub const fn new() -> Self {
        Self {}
    }

    /// Determine which multiplexer to use for an event
    pub fn get_mux_type(device_minor: u32) -> Option<MuxType> {
        if device_minor >= FIRST_KBD_MINOR && device_minor <= LAST_KBD_MINOR {
            Some(MuxType::Keyboard)
        } else if device_minor >= FIRST_MOUSE_MINOR && device_minor <= LAST_MOUSE_MINOR {
            Some(MuxType::Mouse)
        } else {
            None
        }
    }

    /// Get the mux minor for a type
    pub fn get_mux_minor(mux_type: MuxType) -> u32 {
        match mux_type {
            MuxType::Keyboard => KBDMUX_MINOR,
            MuxType::Mouse => MOUSEMUX_MINOR,
        }
    }

    /// Check if event should go to mux
    pub fn should_mux(device_minor: u32, device_opened: bool, mux_opened: bool) -> bool {
        // If device is opened, don't mux
        if device_opened {
            return false;
        }
        // If mux is opened, always mux
        if mux_opened {
            return true;
        }
        // Otherwise, default to no muxing (will forward to TTY)
        false
    }

    /// Route an event to the appropriate destination
    pub fn route_event(
        &self,
        device_minor: u32,
        device_opened: bool,
        mux_opened: bool,
        _device_manager: &InputDeviceManager,
    ) -> EventDestination {
        if device_opened {
            // Route to specific device
            EventDestination::Device(device_minor)
        } else if mux_opened {
            // Route to multiplexer
            if let Some(mux_type) = Self::get_mux_type(device_minor) {
                EventDestination::Mux(Self::get_mux_minor(mux_type))
            } else {
                EventDestination::Tty
            }
        } else {
            // Default: forward to TTY
            EventDestination::Tty
        }
    }
}

// ============================================================================
// Event Destination
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventDestination {
    /// Send to specific device buffer
    Device(u32),
    /// Send to multiplexer
    Mux(u32),
    /// Forward to TTY
    Tty,
    /// Send to both device and mux
    Both { device: u32, mux: u32 },
}
