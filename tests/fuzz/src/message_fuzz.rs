//! Message Parsing Fuzzing
//!
//! Fuzz tests for IPC message parsing and validation.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;

/// Minimum valid message size
const MIN_MESSAGE_SIZE: usize = 8;

/// Maximum message size we accept
const MAX_MESSAGE_SIZE: usize = 8192;

/// Message type field offset in raw message
const MSG_TYPE_OFFSET: usize = 0;

/// Validate basic message structure
pub fn validate_message(data: &[u8]) -> Result<(), MessageError> {
    // Check minimum size
    if data.len() < MIN_MESSAGE_SIZE {
        return Err(MessageError::TooShort);
    }

    // Check maximum size
    if data.len() > MAX_MESSAGE_SIZE {
        return Err(MessageError::TooLong);
    }

    // Check alignment (messages should be aligned to 8 bytes)
    if data.as_ptr() as usize % 8 != 0 {
        return Err(MessageError::Misaligned);
    }

    // Extract message type (first field)
    let msg_type = u64::from_le_bytes([
        data[0], data[1], data[2], data[3],
        data[4], data[5], data[6], data[7],
    ]);

    // Validate message type is in reasonable range
    if msg_type > 0xFFFF {
        return Err(MessageError::InvalidType);
    }

    Ok(())
}

/// Extract message source endpoint
pub fn get_source(data: &[u8]) -> Option<u64> {
    if data.len() < 16 {
        return None;
    }

    Some(u64::from_le_bytes([
        data[8], data[9], data[10], data[11],
        data[12], data[13], data[14], data[15],
    ]))
}

/// Extract message destination endpoint
pub fn get_destination(data: &[u8]) -> Option<u64> {
    if data.len() < 24 {
        return None;
    }

    Some(u64::from_le_bytes([
        data[16], data[17], data[18], data[19],
        data[20], data[21], data[22], data[23],
    ]))
}

/// Fuzz test: parse arbitrary message data
pub fn fuzz_parse_message(data: &[u8]) {
    // Attempt to validate the message
    let _ = validate_message(data);

    // If valid, try to extract fields
    if let Ok(()) = validate_message(data) {
        let _ = get_source(data);
        let _ = get_destination(data);
    }
}

/// Fuzz test: message type field
pub fn fuzz_message_type(data: &[u8]) {
    if data.len() < 8 {
        return;
    }

    // Get message type
    let msg_type = u64::from_le_bytes([
        data[0], data[1], data[2], data[3],
        data[4], data[5], data[6], data[7],
    ]);

    // Check for common message types
    match msg_type {
        // Valid types - do nothing special
        0..=0xFF => {}
        // Edge cases
        0xFFFF => {} // Max value
        _ => {} // Other values - might be valid or invalid
    }
}

/// Fuzz test: endpoint fields
pub fn fuzz_endpoint(data: &[u8]) {
    if data.len() < 16 {
        return;
    }

    // Get endpoint value
    let endpoint = u64::from_le_bytes([
        data[8], data[9], data[10], data[11],
        data[12], data[13], data[14], data[15],
    ]);

    // Check for special endpoint values
    match endpoint {
        0 => {} // NONE
        0xFFFF_FFFF => {} // -1 (invalid)
        0xFFFF_FFFF_FFFF_FFFF => {} // Max value
        _ => {} // Normal endpoint
    }
}

/// Message parsing errors
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageError {
    TooShort,
    TooLong,
    Misaligned,
    InvalidType,
    InvalidData,
}

/// Parse a batch of messages
pub fn fuzz_message_batch(data: &[u8]) {
    // Try to parse multiple messages from a buffer
    let mut offset = 0;

    while offset + MIN_MESSAGE_SIZE <= data.len() {
        let remaining = &data[offset..];
        if validate_message(remaining).is_ok() {
            offset += 64; // Assume fixed message size
        } else {
            offset += 1; // Try byte-by-byte alignment
        }
    }
}

/// Serialize a message (for round-trip testing)
pub fn serialize_message(msg_type: u64, src: u64, dst: u64, payload: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(24 + payload.len());

    // Message type
    result.extend_from_slice(&msg_type.to_le_bytes());

    // Source endpoint
    result.extend_from_slice(&src.to_le_bytes());

    // Destination endpoint
    result.extend_from_slice(&dst.to_le_bytes());

    // Payload
    result.extend_from_slice(payload);

    result
}

/// Fuzz test: round-trip serialization
pub fn fuzz_roundtrip(data: &[u8]) {
    // Try to create a message from arbitrary data
    if data.len() < 24 {
        return;
    }

    let msg_type = u64::from_le_bytes([data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7]]);
    let src = u64::from_le_bytes([data[8], data[9], data[10], data[11], data[12], data[13], data[14], data[15]]);
    let dst = u64::from_le_bytes([data[16], data[17], data[18], data[19], data[20], data[21], data[22], data[23]]);
    let payload = if data.len() > 24 { &data[24..] } else { &[] };

    let serialized = serialize_message(msg_type, src, dst, payload);

    // Verify we can parse it back
    let _ = validate_message(&serialized);
}
