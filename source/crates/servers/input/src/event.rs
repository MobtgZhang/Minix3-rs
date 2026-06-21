//! Event Handler
//!
//! Processes input events and routes them to appropriate destinations.

use common::Endpoint;

use crate::constants::*;
use crate::buffer::InputEvent;
use crate::device::InputDeviceManager;
use crate::mux::InputMux;

/// TTY endpoint for event forwarding
const TTY_ENDPOINT: Endpoint = Endpoint::new(0x32);

/// Maximum LED state
const MAX_LEDS: usize = 4;

/// LED state
pub struct LedState {
    pub num: bool,
    pub caps: bool,
    pub scroll: bool,
    pub compose: bool,
}

impl LedState {
    pub const fn new() -> Self {
        Self {
            num: false,
            caps: false,
            scroll: false,
            compose: false,
        }
    }

    pub fn to_mask(&self) -> u32 {
        let mut mask = 0u32;
        if self.num { mask |= 1 << LED_NUML as u32; }
        if self.caps { mask |= 1 << LED_CAPSL as u32; }
        if self.scroll { mask |= 1 << LED_SCROLLL as u32; }
        if self.compose { mask |= 1 << LED_COMPOSE as u32; }
        mask
    }

    pub fn from_mask(mask: u32) -> Self {
        Self {
            num: (mask & (1 << LED_NUML as u32)) != 0,
            caps: (mask & (1 << LED_CAPSL as u32)) != 0,
            scroll: (mask & (1 << LED_SCROLLL as u32)) != 0,
            compose: (mask & (1 << LED_COMPOSE as u32)) != 0,
        }
    }
}

/// Event Handler
pub struct EventHandler {
    led_state: LedState,
    mux: InputMux,
}

impl EventHandler {
    pub const fn new() -> Self {
        Self {
            led_state: LedState::new(),
            mux: InputMux::new(),
        }
    }

    /// Process an input event from a driver
    pub fn process_event(
        &self,
        device_id: usize,
        event: InputEvent,
        _driver_ep: Endpoint,
    ) {
        // The actual routing is done in main.rs
        // This function handles any preprocessing if needed
        let _ = device_id;
        let _ = event;
    }

    /// Set LED state
    pub fn set_leds(&mut self, mask: u32) {
        self.led_state = LedState::from_mask(mask);
    }

    /// Get current LED state
    pub fn get_leds(&self) -> u32 {
        self.led_state.to_mask()
    }

    /// Toggle Num Lock
    pub fn toggle_num_lock(&mut self) {
        self.led_state.num = !self.led_state.num;
    }

    /// Toggle Caps Lock
    pub fn toggle_caps_lock(&mut self) {
        self.led_state.caps = !self.led_state.caps;
    }

    /// Toggle Scroll Lock
    pub fn toggle_scroll_lock(&mut self) {
        self.led_state.scroll = !self.led_state.scroll;
    }

    /// Check if key should be affected by Caps Lock
    pub fn apply_caps_lock(&self, key: u16, value: i32) -> i32 {
        if value != 1 {
            return value;
        }

        // Only apply to letter keys
        if key >= 0x1E && key <= 0x3A {
            if self.led_state.caps {
                // Toggle case
                if key >= 0x1E && key <= 0x26 {
                    // A-Z -> a-z range
                    return (key - 0x1E + 0x20) as i32;
                } else if key >= 0x2E && key <= 0x3A {
                    // a-z -> A-Z range
                    return (key - 0x20) as i32;
                }
            }
        }

        value
    }

    /// Forward event to TTY
    pub fn forward_to_tty(&self, event: &InputEvent) {
        // In a real implementation, this would send a message to TTY
        let _ = event;
        info!("input: forwarding event to TTY");
    }

    /// Notify selector that data is available
    pub fn notify_selector(&self, _minor: u32, _selector: Endpoint) {
        // In a real implementation, this would send a select reply
        let _ = (self, _minor, _selector);
    }

    /// Get the mux handler
    pub fn get_mux(&self) -> &InputMux {
        &self.mux
    }

    /// Get LED state reference
    pub fn get_led_state(&self) -> &LedState {
        &self.led_state
    }
}
