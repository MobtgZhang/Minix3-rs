//! DevMan Protocol Definitions
//!
//! Defines message formats for communication between RS, drivers, and DevMan.

use common::Endpoint;

// ============================================================================
// Message Layouts
// ============================================================================

/// Layout for DEVMAN_ADD_DEV message
/// - m_type: DEVMAN_ADD_DEV
/// - [4..8]: grant_id (u32)
/// - [8..12]: grant_size (u32)
pub struct AddDevMsg;

impl AddDevMsg {
    pub const OFFSET_GRANT: usize = 4;
    pub const OFFSET_SIZE: usize = 8;
}

/// Layout for DEVMAN_BIND/UNBIND message
/// - m_type: DEVMAN_BIND or DEVMAN_UNBIND
/// - [4..8]: device_id (i32)
/// - [8..12]: driver_ep (Endpoint)
pub struct BindMsg;

impl BindMsg {
    pub const OFFSET_DEVICE_ID: usize = 4;
    pub const OFFSET_DRIVER: usize = 8;
}

/// Layout for DEVMAN_REPLY message
/// - m_type: DEVMAN_REPLY
/// - [4..8]: result (i32)
pub struct ReplyMsg;

impl ReplyMsg {
    pub const OFFSET_RESULT: usize = 4;
}

/// Layout for DEVMAN_GET_DEVICE message
/// - m_type: DEVMAN_GET_DEVICE
/// - [4..8]: device_id (i32)
/// Returns:
/// - [4..8]: device_id (i32)
/// - [8..12]: state (u32)
/// - [12..16]: owner (Endpoint)
/// - [16..20]: ref_count (u32)
pub struct GetDeviceMsg;

impl GetDeviceMsg {
    pub const OFFSET_DEVICE_ID: usize = 4;
    pub const OFFSET_STATE: usize = 8;
    pub const OFFSET_OWNER: usize = 12;
    pub const OFFSET_REFCOUNT: usize = 16;
}

/// Layout for DEVMAN_READ_EVENTS message
/// - m_type: DEVMAN_READ_EVENTS
/// Returns:
/// - [4..8]: event_len (u32)
/// - [8..64]: event data (up to 56 bytes)
pub struct ReadEventsMsg;

impl ReadEventsMsg {
    pub const OFFSET_LEN: usize = 4;
    pub const OFFSET_DATA: usize = 8;
}

// ============================================================================
// Device Info Serialization
// ============================================================================

/// Device information structure (serialized via grant)
#[derive(Clone, Debug)]
#[repr(C)]
pub struct DeviceInfo {
    pub parent_dev_id: i32,         // Parent device ID
    pub name_offset: u32,          // Offset to device name in buffer
    pub subsystem_offset: u32,     // Offset to subsystem name in buffer
    pub count: u32,               // Number of info entries
}

impl DeviceInfo {
    pub const SIZE: usize = 16;

    pub fn new(parent_id: i32, name_off: u32, subsys_off: u32, count: u32) -> Self {
        Self {
            parent_dev_id: parent_id,
            name_offset: name_off,
            subsystem_offset: subsys_off,
            count,
        }
    }
}

/// Device info entry
#[derive(Clone, Debug)]
#[repr(C)]
pub struct DeviceInfoEntry {
    pub entry_type: u32,          // 0=static, 1=dynamic
    pub name_offset: u32,        // Offset to entry name
    pub data_offset: u32,        // Offset to entry data
    pub req_nr: u32,            // Request number (for dynamic entries)
}

impl DeviceInfoEntry {
    pub const SIZE: usize = 16;
}
