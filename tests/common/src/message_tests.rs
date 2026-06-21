//! Tests for RawMessage type.

use common::{Endpoint, RawMessage};

/// Test message creation
#[test]
fn test_message_zeroed() {
    let msg = RawMessage::zeroed();

    // All bytes should be zero
    for byte in &msg.data {
        assert_eq!(*byte, 0);
    }

    // m_type should be 0
    assert_eq!(msg.m_type(), 0);
}

/// Test setting and getting message type
#[test]
fn test_message_m_type() {
    let mut msg = RawMessage::zeroed();

    // Set message type
    msg.set_m_type(42);
    assert_eq!(msg.m_type(), 42);

    // Set different message type
    msg.set_m_type(0xFFFF_FF00);
    assert_eq!(msg.m_type(), 0xFFFF_FF00);
}

/// Test u8 payload operations
#[test]
fn test_message_u8_operations() {
    let mut msg = RawMessage::zeroed();

    // Set and get u8 values
    msg.set_u8(0, 42);
    assert_eq!(msg.get_u8(0), 42);

    msg.set_u8(10, 255);
    assert_eq!(msg.get_u8(10), 255);

    msg.set_u8(55, 0);
    assert_eq!(msg.get_u8(55), 0);
}

/// Test u16 payload operations
#[test]
fn test_message_u16_operations() {
    let mut msg = RawMessage::zeroed();

    // Set and get u16 values
    msg.set_u16(0, 0x1234);
    assert_eq!(msg.get_u16(0), 0x1234);

    msg.set_u16(10, 0xABCD);
    assert_eq!(msg.get_u16(10), 0xABCD);

    // Test boundary
    msg.set_u16(54, 0xFFFF);
    assert_eq!(msg.get_u16(54), 0xFFFF);
}

/// Test u32 payload operations
#[test]
fn test_message_u32_operations() {
    let mut msg = RawMessage::zeroed();

    // Set and get u32 values
    msg.set_u32(0, 0x12345678);
    assert_eq!(msg.get_u32(0), 0x12345678);

    msg.set_u32(10, 0xDEADBEEF);
    assert_eq!(msg.get_u32(10), 0xDEADBEEF);

    // Test boundary (52 bytes from offset 4 = last 8 bytes of payload)
    msg.set_u32(52, 0xFFFFFFFF);
    assert_eq!(msg.get_u32(52), 0xFFFFFFFF);
}

/// Test u64 payload operations
#[test]
fn test_message_u64_operations() {
    let mut msg = RawMessage::zeroed();

    // Set and get u64 values at offset 0 (payload bytes 4-11)
    msg.set_u64(0, 0x12345678_9ABCDEF0);
    assert_eq!(msg.get_u64(0), 0x12345678_9ABCDEF0);

    // Reading u32 at offset 0 should give lower 32 bits
    assert_eq!(msg.get_u32(0), 0x9ABCDEF0);

    // Test at different offset
    msg.set_u64(20, 0xDEADBEEF_CAFE1234);
    assert_eq!(msg.get_u64(20), 0xDEADBEEF_CAFE1234);
}

/// Test bytes read/write operations
#[test]
fn test_message_bytes_operations() {
    let mut msg = RawMessage::zeroed();

    // Write bytes
    let data = [1u8, 2, 3, 4, 5];
    msg.write_bytes(0, &data);

    // Read bytes back
    let mut read_buf = [0u8; 5];
    msg.read_bytes(0, &mut read_buf);

    assert_eq!(data, read_buf);

    // Test at different offset
    let data2 = [10u8, 20, 30, 40, 50, 60];
    msg.write_bytes(20, &data2);

    let mut read_buf2 = [0u8; 6];
    msg.read_bytes(20, &mut read_buf2);
    assert_eq!(data2, read_buf2);
}

/// Test bytes operations with truncation
#[test]
fn test_message_bytes_truncation() {
    let mut msg = RawMessage::zeroed();

    // Write more data than available space
    let large_data = [0u8; 100];
    msg.write_bytes(0, &large_data);

    // Should only write MSG_SIZE - 4 bytes
    // First 4 bytes are m_type header
    let mut read_buf = [0u8; 64];
    msg.read_bytes(0, &mut read_buf);

    // Payload area should be zeros
    // (first 4 bytes of data array are for m_type, rest are payload)
}

/// Test message copy
#[test]
fn test_message_copy() {
    let mut msg1 = RawMessage::zeroed();
    msg1.set_m_type(42);
    msg1.set_u32(0, 0xDEADBEEF);

    let msg2 = msg1; // Copy

    assert_eq!(msg1.m_type(), msg2.m_type());
    assert_eq!(msg1.get_u32(0), msg2.get_u32(0));
}

/// Test message clone
#[test]
fn test_message_clone() {
    let mut msg1 = RawMessage::zeroed();
    msg1.set_m_type(42);
    msg1.set_u64(0, 0x12345678_9ABCDEF0);

    let msg2 = msg1.clone();

    assert_eq!(msg1.m_type(), msg2.m_type());
    assert_eq!(msg1.get_u64(0), msg2.get_u64(0));

    // Modify original, clone should be unchanged
    msg1.set_m_type(100);
    assert_eq!(msg2.m_type(), 42);
}

/// Test message debug formatting
#[test]
fn test_message_debug() {
    let msg = RawMessage::zeroed();
    let debug = format!("{:?}", msg);

    // Should contain m_type info
    assert!(debug.contains("m_type"));
    assert!(debug.contains("bytes"));
}

/// Test default message
#[test]
fn test_message_default() {
    let msg = RawMessage::default();

    // Should be same as zeroed
    assert_eq!(msg.m_type(), 0);
    for byte in &msg.data {
        assert_eq!(*byte, 0);
    }
}

/// Test payload pointer
#[test]
fn test_payload_ptr() {
    let mut msg = RawMessage::zeroed();

    // Payload starts at byte 4 (after m_type)
    let ptr = msg.payload_ptr();

    // Write through pointer
    unsafe {
        *ptr = 42;
    }

    // Should be at offset 0 in payload (which is byte 4 overall)
    assert_eq!(msg.get_u8(0), 42);
}

/// Test message with endpoint
#[test]
fn test_message_with_endpoint() {
    let mut msg = RawMessage::zeroed();
    let ep = Endpoint::new(42);

    // Store endpoint as u32 in payload
    let ep_val: u32 = ep.into();
    msg.set_u32(0, ep_val);

    // Retrieve and compare
    let retrieved_ep = Endpoint::new(msg.get_u32(0));
    assert_eq!(ep, retrieved_ep);
}

/// Test message type enum conversion
#[test]
fn test_message_type_conversion() {
    use common::message::MessageType;

    // Test known message types
    assert_eq!(MessageType::from(0), MessageType::None);
    assert_eq!(MessageType::from(0xFFFF_FF00), MessageType::Notify);
    assert_eq!(MessageType::from(0xFFFF_FF01), MessageType::HardIntr);
    assert_eq!(MessageType::from(0xFFFF_FF02), MessageType::Sig);
    assert_eq!(MessageType::from(0xFFFF_FF03), MessageType::Message);
    assert_eq!(MessageType::from(0xFFFF_FF04), MessageType::NoMessage);
}

/// Test message alignment
#[test]
fn test_message_alignment() {
    use core::mem;

    // RawMessage should be aligned to 8 bytes
    assert_eq!(mem::align_of::<RawMessage>(), 8);

    // Size should be exactly MSG_SIZE
    assert_eq!(mem::size_of::<RawMessage>(), 64);
}

/// Test message type boundary conditions
#[test]
fn test_message_boundary() {
    let mut msg = RawMessage::zeroed();

    // Write at the very end of payload
    msg.set_u8(55, 255);
    assert_eq!(msg.get_u8(55), 255);

    // Write u32 at last valid position
    msg.set_u32(52, 0x12345678);
    assert_eq!(msg.get_u32(52), 0x12345678);
}
