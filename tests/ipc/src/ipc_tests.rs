//! Tests for IPC message passing primitives.
//!
//! These tests focus on the message structure and basic operations
//! that can be tested without internal state access.

use common::{consts::NR_PROCS, Endpoint, RawMessage};

/// Test endpoint ranges for IPC
#[test]
fn test_ipc_endpoint_ranges() {
    // Valid endpoint range
    for ep in 0u32..32 {
        let endpoint = Endpoint::new(ep);
        assert!(endpoint.is_valid() || ep == 0);
    }

    // System endpoints should be valid
    assert!(Endpoint::new(NR_PROCS as u32 - 1).is_valid());
}

/// Test message slot creation
#[test]
fn test_message_slot_creation() {
    let msg = RawMessage::zeroed();

    // All bytes should be zero
    assert_eq!(msg.m_type(), 0);

    // Set message type
    let mut msg2 = RawMessage::zeroed();
    msg2.set_m_type(42);
    assert_eq!(msg2.m_type(), 42);
}

/// Test message type constants
#[test]
fn test_message_types() {
    use common::message::MessageType;

    // Verify message types
    assert_eq!(MessageType::from(0), MessageType::None);
    assert_eq!(MessageType::from(0xFFFF_FF00), MessageType::Notify);
    assert_eq!(MessageType::from(0xFFFF_FF01), MessageType::HardIntr);
}

/// Test IPC buffer sizes
#[test]
fn test_ipc_buffer_sizes() {
    use common::consts::{MSG_PAYLOAD_SIZE, MSG_SIZE};

    // Total message size should be 64 bytes
    assert_eq!(MSG_SIZE, 64);

    // Payload should be 56 bytes (64 - 8 for header)
    assert_eq!(MSG_PAYLOAD_SIZE, 56);

    // Message should fit exactly
    assert_eq!(MSG_SIZE, core::mem::size_of::<RawMessage>());
}

/// Test message payload operations
#[test]
fn test_message_payload() {
    let mut msg = RawMessage::zeroed();

    // Store endpoint in payload
    let ep = Endpoint::new(42);
    let ep_val: u32 = ep.into();
    msg.set_u32(0, ep_val);

    // Retrieve
    let retrieved = msg.get_u32(0);
    assert_eq!(retrieved, 42);

    // Store multiple values
    msg.set_u64(8, 0xDEADBEEF_CAFE1234);
    msg.set_u32(16, 0x12345678);

    assert_eq!(msg.get_u64(8), 0xDEADBEEF_CAFE1234);
    assert_eq!(msg.get_u32(16), 0x12345678);
}

/// Test IPC call numbers
#[test]
fn test_ipc_call_numbers() {
    use common::message::callnr;

    // PM IPC calls
    assert_eq!(callnr::PM_FORK, 0x002);
    assert_eq!(callnr::PM_EXIT, 0x001);
    assert_eq!(callnr::PM_WAIT4, 0x003);

    // VFS IPC calls
    assert_eq!(callnr::VFS_READ, 0x100);
    assert_eq!(callnr::VFS_WRITE, 0x101);
    assert_eq!(callnr::VFS_OPEN, 0x103);

    // VM IPC calls
    assert_eq!(callnr::VM_MAP, 0x200);
    assert_eq!(callnr::VM_UNMAP, 0x201);
}

/// Test notify message format
#[test]
fn test_notify_message() {
    use common::consts::NOTIFY_MESSAGE;

    // Notify type is in high range
    assert!(NOTIFY_MESSAGE >= 0xFFFF_FF00);

    // Create notify message
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(NOTIFY_MESSAGE);

    assert_eq!(msg.m_type(), NOTIFY_MESSAGE);
}

/// Test IPC flags
#[test]
fn test_ipc_flags() {
    use common::message::ipc_flags;

    // Non-blocking flag
    assert_eq!(ipc_flags::NON_BLOCKING, 0x01);

    // Allow any flag
    assert_eq!(ipc_flags::ALLOW_ANY, 0x02);

    // Send and receive atomically
    assert_eq!(ipc_flags::SEND_RECV, 0x04);
}

/// Test mount flags (related to IPC for filesystem)
#[test]
fn test_mount_flags() {
    use common::message::mount_flags;

    assert_eq!(mount_flags::MS_RDONLY, 1 << 0);
    assert_eq!(mount_flags::MS_NOSUID, 1 << 1);
    assert_eq!(mount_flags::MS_NODEV, 1 << 2);
    assert_eq!(mount_flags::MS_NOEXEC, 1 << 3);
    assert_eq!(mount_flags::MS_REMOUNT, 1 << 4);
}

/// Test empty message construction helper
#[test]
fn test_empty_message_helper() {
    use common::message::empty_message;

    let msg = empty_message(42);
    assert_eq!(msg.m_type(), 42);

    // All payload should be zero
    for i in 4..64 {
        assert_eq!(msg.data[i], 0);
    }
}

/// Test message copy semantics
#[test]
fn test_message_copy() {
    let mut msg1 = RawMessage::zeroed();
    msg1.set_m_type(100);
    msg1.set_u32(0, 0xDEADBEEF);

    // Copy
    let msg2 = msg1;
    assert_eq!(msg2.m_type(), 100);
    assert_eq!(msg2.get_u32(0), 0xDEADBEEF);

    // Independent modification
    let mut msg3 = RawMessage::zeroed();
    msg3.set_m_type(200);
    assert_ne!(msg3.m_type(), msg2.m_type());
}

/// Test message with endpoint destinations
#[test]
fn test_endpoint_destinations() {
    use common::consts::{ANY_ENDPOINT, CLOCK_ENDPOINT, NO_ENDPOINT, SYSTEM_ENDPOINT};

    // System endpoints
    assert!(Endpoint::new(SYSTEM_ENDPOINT).is_kernel());
    assert!(Endpoint::new(CLOCK_ENDPOINT).is_kernel());

    // ANY endpoint
    assert!(Endpoint::new(ANY_ENDPOINT).is_valid());

    // NO endpoint
    assert!(Endpoint::new(NO_ENDPOINT).is_valid());
}

/// Test NR_PROCS related to IPC
#[test]
fn test_ipc_process_limit() {
    // NR_PROCS determines number of possible endpoints
    assert_eq!(NR_PROCS, 256);

    // User endpoints (non-system)
    let max_user_ep = (NR_PROCS - 1) as u32;
    let system_endpoint: u32 = 0xFFFF_FFFE;
    assert!(max_user_ep < system_endpoint);
}
