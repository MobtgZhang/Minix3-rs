//! DevMan Server Constants

use common::Endpoint;

/// DevMan Server endpoint
pub const DEVMAN_ENDPOINT: Endpoint = Endpoint::new(0x1D);

// ============================================================================
// Message Types
// ============================================================================

// Device management
pub const DEVMAN_ADD_DEV: u32 = 0x2000;
pub const DEVMAN_DEL_DEV: u32 = 0x2001;
pub const DEVMAN_BIND: u32 = 0x2002;
pub const DEVMAN_UNBIND: u32 = 0x2003;
pub const DEVMAN_GET_DEVICE: u32 = 0x2004;
pub const DEVMAN_REPLY: u32 = 0x2005;

// Event handling
pub const DEVMAN_READ_EVENTS: u32 = 0x2010;

// ============================================================================
// Device Constants
// ============================================================================

// Maximum devices
pub const MAX_DEVICES: usize = 256;

// Device name limits
pub const MAX_DEVICE_NAME: usize = 64;
pub const MAX_DEVICE_PATH: usize = 256;

// Event buffer size
pub const MAX_EVENTS: usize = 64;

// ============================================================================
// RS Endpoint (for validation)
// ============================================================================

pub const RS_PROC_NR: Endpoint = Endpoint::new(0x1A);
