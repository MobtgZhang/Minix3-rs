//! KGDB Protocol Implementation
//!
//! Implements the GDB Remote Serial Protocol for KGDB communication.

use core::convert::TryFrom;

/// GDB packet types
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GdbPacket {
    /// Empty response
    Empty,
    /// OK response
    Ok,
    /// Error response
    Error(u8),
    /// Generic response with data
    Response(Vec<u8>),
    /// Command data (incoming)
    Command {
        command: u8,
        data: Vec<u8>,
    },
}

impl GdbPacket {
    /// Get the command byte for incoming packets
    pub fn command(&self) -> GdbCommand {
        match self {
            GdbPacket::Command { command, data } => {
                GdbCommand::parse(*command, data)
            }
            _ => GdbCommand::Unknown(0),
        }
    }
}

/// GDB command types
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GdbCommand {
    /// Get all registers ('g')
    GetRegisters,
    /// Set all registers ('G')
    SetRegisters(Vec<u8>),
    /// Read memory ('m')
    ReadMemory(u64, usize),
    /// Write memory ('M')
    WriteMemory(u64, Vec<u8>),
    /// Write memory binary ('X')
    WriteMemoryBinary(u64, Vec<u8>),
    /// Continue ('c')
    Continue,
    /// Continue with signal ('C')
    ContinueWithSignal(u8),
    /// Step ('s')
    Step,
    /// Step with signal ('S')
    StepWithSignal(u8),
    /// Set thread ('T')
    SetThread(Vec<usize>),
    /// Query supported features ('qSupported')
    QuerySupported(Vec<u8>),
    /// Query Xfer:features:read ('qXfer:features:read:...')
    QueryXferFeatures(bool),
    /// Query thread info ('qThreadInfo')
    QueryThreadInfo,
    /// Query current thread ('qC')
    QueryCurrentThread,
    /// Query attached ('qAttached')
    QueryAttached,
    /// Query status ('?')
    QueryStatus,
    /// Breakpoint command ('Z')
    Breakpoint(u8, u64),
    /// Remove breakpoint ('z')
    RemoveBreakpoint(u8, u64),
    /// Restart ('R')
    Restart,
    /// Detach ('D')
    Detach,
    /// Unknown command
    Unknown(u8),
}

impl GdbCommand {
    /// Parse a GDB command from raw data
    pub fn parse(command: u8, data: &[u8]) -> Self {
        match command {
            b'g' => GdbCommand::GetRegisters,

            b'G' => GdbCommand::SetRegisters(data.to_vec()),

            b'm' => {
                // Read memory: m<addr>,<len>
                if let Some((addr_str, len_str)) = split_at_comma(data) {
                    if let (Ok(addr), Ok(len)) = (
                        parse_hex_u64(addr_str),
                        parse_hex_usize(len_str),
                    ) {
                        return GdbCommand::ReadMemory(addr, len);
                    }
                }
                GdbCommand::Unknown(command)
            }

            b'M' => {
                // Write memory: M<addr>,<len>:<data>
                if let Some((addr_len, data_part)) = split_at_colon(data) {
                    if let Some((addr_str, len_str)) = split_at_comma(addr_len) {
                        if let (Ok(addr), Ok(len)) = (
                            parse_hex_u64(addr_str),
                            parse_hex_usize(len_str),
                        ) {
                            if data_part.len() >= len {
                                return GdbCommand::WriteMemory(addr, data_part[..len].to_vec());
                            }
                        }
                    }
                }
                GdbCommand::Unknown(command)
            }

            b'X' => {
                // Write memory binary: X<addr>,<len>:<binary>
                if let Some((addr_len, data_part)) = split_at_colon(data) {
                    if let Some((addr_str, len_str)) = split_at_comma(addr_len) {
                        if let (Ok(addr), Ok(len)) = (
                            parse_hex_u64(addr_str),
                            parse_hex_usize(len_str),
                        ) {
                            if data_part.len() >= len {
                                return GdbCommand::WriteMemoryBinary(addr, data_part[..len].to_vec());
                            }
                        }
                    }
                }
                GdbCommand::Unknown(command)
            }

            b'c' => GdbCommand::Continue,

            b'C' => {
                // Continue with signal: C<sig>
                if !data.is_empty() {
                    if let Ok(sig) = parse_hex_u8(data) {
                        return GdbCommand::ContinueWithSignal(sig);
                    }
                }
                GdbCommand::Continue
            }

            b's' => GdbCommand::Step,

            b'S' => {
                // Step with signal: S<sig>
                if !data.is_empty() {
                    if let Ok(sig) = parse_hex_u8(data) {
                        return GdbCommand::StepWithSignal(sig);
                    }
                }
                GdbCommand::Step
            }

            b'T' => {
                // Set thread: T<thread>
                let threads: Vec<usize> = data
                    .split(|&b| b == b':')
                    .filter_map(|s| parse_hex_usize(s).ok())
                    .collect();
                GdbCommand::SetThread(threads)
            }

            b'q' => parse_query_command(data),

            b'Q' => GdbCommand::Unknown(command), // Unsupported set commands

            b'Z' => {
                // Insert breakpoint: Z<type>,<addr>,<kind>
                if let Some((type_addr, kind)) = split_at_comma(data) {
                    if let Some((type_str, addr_str)) = split_at_comma(type_addr) {
                        if let (Ok(bt), Ok(addr)) = (
                            parse_hex_u8(type_str),
                            parse_hex_u64(addr_str),
                        ) {
                            // Kind is optional, default to 1
                            let _kind = kind.first().and_then(|k| parse_hex_u64(&[*k]).ok()).unwrap_or(1);
                            return GdbCommand::Breakpoint(bt, addr);
                        }
                    }
                }
                GdbCommand::Unknown(command)
            }

            b'z' => {
                // Remove breakpoint: z<type>,<addr>,<kind>
                if let Some((type_addr, kind)) = split_at_comma(data) {
                    if let Some((type_str, addr_str)) = split_at_comma(type_addr) {
                        if let (Ok(bt), Ok(addr)) = (
                            parse_hex_u8(type_str),
                            parse_hex_u64(addr_str),
                        ) {
                            return GdbCommand::RemoveBreakpoint(bt, addr);
                        }
                    }
                }
                GdbCommand::Unknown(command)
            }

            b'R' => GdbCommand::Restart,

            b'D' => GdbCommand::Detach,

            b'?' => GdbCommand::QueryStatus,

            _ => GdbCommand::Unknown(command),
        }
    }
}

/// Parse query commands
fn parse_query_command(data: &[u8]) -> GdbCommand {
    if data.is_empty() {
        return GdbCommand::Unknown(b'q');
    }

    // Check for specific query types
    let query_str = core::str::from_utf8(data).unwrap_or("");

    if query_str.starts_with("Supported:") {
        // qSupported:features
        let features = data[10..].to_vec();
        return GdbCommand::QuerySupported(features);
    }

    if query_str.starts_with("Xfer:features:read:") {
        // qXfer:features:read:...
        let target = &data[b"Xfer:features:read:".len()..];
        let read = core::str::from_utf8(target)
            .map(|s| s.starts_with("target.xml"))
            .unwrap_or(false);
        return GdbCommand::QueryXferFeatures(read);
    }

    if query_str == "ThreadInfo" {
        return GdbCommand::QueryThreadInfo;
    }

    if query_str == "C" {
        return GdbCommand::QueryCurrentThread;
    }

    if query_str == "Attached" {
        return GdbCommand::QueryAttached;
    }

    GdbCommand::Unknown(b'q')
}

/// Split at first comma
fn split_at_comma(data: &[u8]) -> Option<(&[u8], &[u8])> {
    data.iter().position(|&b| b == b',').map(|pos| (&data[..pos], &data[pos + 1..]))
}

/// Split at first colon
fn split_at_colon(data: &[u8]) -> Option<(&[u8], &[u8])> {
    data.iter().position(|&b| b == b':').map(|pos| (&data[..pos], &data[pos + 1..]))
}

/// Parse hexadecimal u64
fn parse_hex_u64(data: &[u8]) -> Result<u64, core::num::ParseIntError> {
    let s = core::str::from_utf8(data).map_err(|_| core::num::IntErrorKind)?;;
    u64::from_str_radix(s, 16)
}

/// Parse hexadecimal usize
fn parse_hex_usize(data: &[u8]) -> Result<usize, core::num::ParseIntError> {
    let s = core::str::from_utf8(data).map_err(|_| core::num::IntErrorKind)?;
    usize::from_str_radix(s, 16)
}

/// Parse hexadecimal u8
fn parse_hex_u8(data: &[u8]) -> Result<u8, core::num::ParseIntError> {
    let s = core::str::from_utf8(data).map_err(|_| core::num::IntErrorKind)?;
    u8::from_str_radix(s, 16)
}

/// Convert byte to hex character
pub fn hex_digit(b: u8) -> u8 {
    match b {
        0..=9 => b'0' + b,
        10..=15 => b'a' + b - 10,
        _ => b'?',
    }
}

/// Convert hex character to byte value
pub fn from_hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Encode data as hex string
pub fn encode_hex(data: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(data.len() * 2);
    for &byte in data {
        result.push(hex_digit(byte >> 4));
        result.push(hex_digit(byte & 0x0F));
    }
    result
}

/// Decode hex string to bytes
pub fn decode_hex(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() % 2 != 0 {
        return None;
    }

    let mut result = Vec::with_capacity(data.len() / 2);
    for chunk in data.chunks(2) {
        let high = from_hex(chunk[0])?;
        let low = from_hex(chunk[1])?;
        result.push((high << 4) | low);
    }
    result
}
