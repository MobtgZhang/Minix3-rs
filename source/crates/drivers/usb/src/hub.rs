//! USB Hub Driver and Class-Specific Drivers
//!
//! This module provides:
//! - USB Hub class driver implementation
//! - HID (Human Interface Device) driver
//! - Mass Storage class driver
//! - Communication Device Class driver

#![allow(dead_code)]

use alloc::vec::Vec;

use common::error::Error;

/// Hub status and change bits
#[derive(Debug, Clone, Copy)]
pub struct HubStatus {
    pub local_power: bool,
    pub over_current: bool,
    pub port_connected: bool,
    pub port_enabled: bool,
    pub port_suspend: bool,
    pub port_over_current: bool,
    pub port_reset: bool,
    pub port_power: bool,
}

impl HubStatus {
    pub fn from_w_value(value: u16) -> Self {
        Self {
            local_power: (value & 0x0001) != 0,
            over_current: (value & 0x0002) != 0,
            port_connected: (value & 0x0001) != 0,
            port_enabled: (value & 0x0002) != 0,
            port_suspend: (value & 0x0004) != 0,
            port_over_current: (value & 0x0008) != 0,
            port_reset: (value & 0x0010) != 0,
            port_power: (value & 0x0100) != 0,
        }
    }
}

/// Hub descriptor structure
#[derive(Debug)]
#[repr(C)]
pub struct HubDescriptor {
    pub b_desc_length: u8,
    pub b_descriptor_type: u8,
    pub b_nbr_ports: u8,
    pub w_hub_characteristics: [u8; 2],
    pub b_pwr_on_2_pwr_good: u8,
    pub b_hub_ctrl_current: u8,
    pub b_removable: [u8; 1],
    pub b_pwr_ctl: [u8; 1],
}

impl HubDescriptor {
    /// Get number of ports
    pub fn num_ports(&self) -> u8 {
        self.b_nbr_ports
    }

    /// Check if compound device
    pub fn is_compound(&self) -> bool {
        (self.w_hub_characteristics[1] & 0x04) != 0
    }

    /// Get power switching mode
    pub fn power_switching_mode(&self) -> u8 {
        (self.w_hub_characteristics[0] >> 1) & 0x03
    }

    /// Check if global power switching
    pub fn is_global_switching(&self) -> bool {
        self.power_switching_mode() == 0
    }

    /// Check if individual power switching
    pub fn is_individual_switching(&self) -> bool {
        self.power_switching_mode() == 1
    }

    /// Check if no power switching
    pub fn is_no_switching(&self) -> bool {
        self.power_switching_mode() == 2
    }

    /// Check if protected
    pub fn is_protected(&self) -> bool {
        (self.w_hub_characteristics[0] & 0x40) != 0
    }

    /// Get indicator support
    pub fn indicator_support(&self) -> u8 {
        (self.w_hub_characteristics[1] >> 1) & 0x03
    }

    /// Get TT think time
    pub fn tt_think_time(&self) -> u8 {
        (self.w_hub_characteristics[1] >> 3) & 0x03
    }
}

/// Hub port states
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HubPortState {
    Disconnected,
    Connected,
    Enabled,
    Suspended,
    Resetting,
    Disabled,
}

/// Hub class driver
#[derive(Debug)]
pub struct HubDriver {
    pub num_ports: u8,
    pub power_mask: u8,
    pub status: HubStatus,
    pub port_states: Vec<HubPortState>,
}

impl HubDriver {
    pub fn new(num_ports: u8) -> Self {
        let mut port_states = Vec::new();
        for _ in 0..num_ports {
            port_states.push(HubPortState::Disconnected);
        }

        Self {
            num_ports,
            power_mask: 0,
            status: HubStatus::from_w_value(0),
            port_states,
        }
    }

    /// Get hub descriptor
    pub fn get_descriptor(&self) -> HubDescriptor {
        HubDescriptor {
            b_desc_length: 9,
            b_descriptor_type: 0x29,
            b_nbr_ports: self.num_ports,
            w_hub_characteristics: [0x00, 0x00], // Global power switching, no over-current
            b_pwr_on_2_pwr_good: 50, // 100ms
            b_hub_ctrl_current: 0,
            b_removable: [0x00],
            b_pwr_ctl: [0xFF], // All ports powered
        }
    }

    /// Get port status
    pub fn get_port_status(&self, port: u8) -> HubStatus {
        if (port as usize) < self.port_states.len() {
            HubStatus::from_w_value(match self.port_states[port as usize] {
                HubPortState::Connected => 0x0001,
                HubPortState::Enabled => 0x0003,
                HubPortState::Suspended => 0x0007,
                HubPortState::Resetting => 0x0011,
                HubPortState::Disabled => 0x0101,
                HubPortState::Disconnected => 0,
            })
        } else {
            HubStatus::from_w_value(0)
        }
    }
}

// ─── HID Driver ───────────────────────────────────────────────────────────

/// HID item types
#[derive(Debug, Clone, Copy)]
pub enum HidItemType {
    Main,
    Global,
    Local,
    Reserved,
}

/// HID item tags
#[derive(Debug, Clone, Copy)]
pub enum HidItemTag {
    // Main items
    Input,
    Output,
    Feature,
    Collection,
    EndCollection,
    // Global items
    UsagePage,
    LogicalMinimum,
    LogicalMaximum,
    PhysicalMinimum,
    PhysicalMaximum,
    UnitExponent,
    Unit,
    ReportSize,
    ReportId,
    ReportCount,
    Push,
    Pop,
    // Local items
    Usage,
    UsageMinimum,
    UsageMaximum,
    DesignatorIndex,
    DesignatorMinimum,
    DesignatorMaximum,
    StringIndex,
    StringMinimum,
    StringMaximum,
    Delimiter,
    Unknown(u8),
}

/// HID Report types
#[derive(Debug, Clone, Copy)]
pub enum HidReportType {
    Input,
    Output,
    Feature,
}

/// HID Report item
#[derive(Debug)]
pub struct HidReportItem {
    pub item_type: HidItemType,
    pub tag: HidItemTag,
    pub data: u32,
    pub size: u8,
}

impl HidReportItem {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let (&prefix, payload) = data.split_first()?;
        if prefix == 0xfe {
            return None;
        }
        let size = if prefix & 3 == 3 {
            4
        } else {
            usize::from(prefix & 3)
        };
        let mut value = [0u8; 4];
        value[..size].copy_from_slice(payload.get(..size)?);
        let item_type = match (prefix >> 2) & 3 {
            0 => HidItemType::Main,
            1 => HidItemType::Global,
            2 => HidItemType::Local,
            _ => HidItemType::Reserved,
        };
        use HidItemTag::*;
        use HidItemType::*;
        let tag = match (item_type, prefix >> 4) {
            (Main, 8) => Input,
            (Main, 9) => Output,
            (Main, 10) => Collection,
            (Main, 11) => Feature,
            (Main, 12) => EndCollection,
            (Global, 0) => UsagePage,
            (Global, 1) => LogicalMinimum,
            (Global, 2) => LogicalMaximum,
            (Global, 3) => PhysicalMinimum,
            (Global, 4) => PhysicalMaximum,
            (Global, 5) => UnitExponent,
            (Global, 6) => Unit,
            (Global, 7) => ReportSize,
            (Global, 8) => ReportId,
            (Global, 9) => ReportCount,
            (Global, 10) => Push,
            (Global, 11) => Pop,
            (Local, 0) => Usage,
            (Local, 1) => UsageMinimum,
            (Local, 2) => UsageMaximum,
            (Local, 3) => DesignatorIndex,
            (Local, 4) => DesignatorMinimum,
            (Local, 5) => DesignatorMaximum,
            (Local, 7) => StringIndex,
            (Local, 8) => StringMinimum,
            (Local, 9) => StringMaximum,
            (Local, 10) => Delimiter,
            (_, tag) => Unknown(tag),
        };

        Some(Self {
            item_type,
            tag,
            data: u32::from_le_bytes(value),
            size: size as u8,
        })
    }
}

/// HID device state
#[derive(Debug)]
pub struct HidDevice {
    pub device_address: u8,
    pub interface_number: u8,
    pub report_size: u16,
    pub idle_duration: u8,
    pub protocol: u8, // 0 = Boot, 1 = Report
    pub report_descriptor: Vec<u8>,
}

impl HidDevice {
    pub fn new(address: u8, interface: u8) -> Self {
        Self {
            device_address: address,
            interface_number: interface,
            report_size: 64,
            idle_duration: 0,
            protocol: 1,
            report_descriptor: Vec::new(),
        }
    }

    /// Get HID descriptor
    pub fn get_descriptor(&self) -> HidDescriptor {
        HidDescriptor {
            bcd_hid: 0x0111, // HID 1.11
            b_country_code: 0,
            b_num_descriptors: 1,
            b_report_desc_type: 0x22, // Report descriptor type
            w_report_desc_length: self.report_descriptor.len() as u16,
            b_phys_desc_type: 0,
            w_phys_desc_length: 0,
        }
    }
}

/// HID Descriptor
#[derive(Debug)]
#[repr(C)]
pub struct HidDescriptor {
    pub bcd_hid: u16,
    pub b_country_code: u8,
    pub b_num_descriptors: u8,
    pub b_report_desc_type: u8,
    pub w_report_desc_length: u16,
    pub b_phys_desc_type: u8,
    pub w_phys_desc_length: u16,
}

/// HID boot protocol commands
pub const HID_GET_REPORT: u8 = 0x01;
pub const HID_GET_IDLE: u8 = 0x02;
pub const HID_GET_PROTOCOL: u8 = 0x03;
pub const HID_SET_REPORT: u8 = 0x09;
pub const HID_SET_IDLE: u8 = 0x0A;
pub const HID_SET_PROTOCOL: u8 = 0x0B;

// ─── Mass Storage Driver ─────────────────────────────────────────────────

/// Mass storage device state
#[derive(Debug)]
pub struct MsdDevice {
    pub device_address: u8,
    pub interface_number: u8,
    pub bulk_in_endpoint: u8,
    pub bulk_out_endpoint: u8,
    pub max_lun: u8,
    pub sense_data: [u8; 18],
    pub sense_valid: bool,
}

impl MsdDevice {
    pub fn new(address: u8, interface: u8) -> Self {
        Self {
            device_address: address,
            interface_number: interface,
            bulk_in_endpoint: 0x81, // IN endpoint 1
            bulk_out_endpoint: 0x01, // OUT endpoint 1
            max_lun: 0,
            sense_data: [0; 18],
            sense_valid: false,
        }
    }

    /// Initialize the mass storage device
    pub fn init(&mut self) -> Result<(), i32> {
        Err(Error::NoSys.errno())
    }

    /// Perform SCSI inquiry
    pub fn inquiry(&mut self, _: u8) -> Result<Vec<u8>, i32> {
        Err(Error::NoSys.errno())
    }

    /// Perform SCSI test unit ready
    pub fn test_unit_ready(&mut self) -> Result<bool, i32> {
        Err(Error::NoSys.errno())
    }

    /// Perform SCSI read capacity
    pub fn read_capacity(&mut self) -> Result<(u32, u32), i32> {
        Err(Error::NoSys.errno())
    }

    /// Get sense data
    pub fn request_sense(&mut self) -> Result<Vec<u8>, i32> {
        Err(Error::NoSys.errno())
    }
}

/// Command Block Wrapper (CBW)
#[derive(Debug)]
#[repr(C)]
pub struct MsdCbw {
    pub signature: u32,       // 0x43425355 ('USBC')
    pub tag: u32,            // Matches CSW tag
    pub data_length: u32,    // Data transfer length
    pub flags: u8,           // Direction (bit 7: 0=out, 1=in)
    pub lun: u8,            // Logical Unit Number
    pub cdb_length: u8,     // Length of CDB (6, 10, or 16)
    pub cdb: [u8; 16],     // Command Descriptor Block
}

impl MsdCbw {
    pub fn new(tag: u32, data_length: u32, direction_in: bool, lun: u8, cdb: &[u8]) -> Self {
        Self {
            signature: 0x43425355,
            tag,
            data_length,
            flags: if direction_in { 0x80 } else { 0x00 },
            lun,
            cdb_length: cdb.len() as u8,
            cdb: {
                let mut arr = [0u8; 16];
                arr[..cdb.len()].copy_from_slice(cdb);
                arr
            },
        }
    }
}

/// Command Status Wrapper (CSW)
#[derive(Debug)]
#[repr(C)]
pub struct MsdCsw {
    pub signature: u32,     // 0x53425355 ('USBS')
    pub tag: u32,           // Matches CBW tag
    pub data_residue: u32,  // Remaining data not transferred
    pub status: u8,         // 0=Passed, 1=Failed, 2=Phase Error
}

impl MsdCsw {
    pub fn success() -> Self {
        Self {
            signature: 0x53425355,
            tag: 0,
            data_residue: 0,
            status: 0,
        }
    }

    pub fn is_success(&self) -> bool {
        self.signature == 0x53425355 && self.status == 0
    }
}

// ─── CDC (Communication Device Class) Driver ──────────────────────────────

/// CDC device state
#[derive(Debug)]
pub struct CdcDevice {
    pub device_address: u8,
    pub interface_control: u8,
    pub interface_data: u8,
    pub notification_endpoint: u8,
    pub bulk_in_endpoint: u8,
    pub bulk_out_endpoint: u8,
    pub line_coding: LineCoding,
}

impl CdcDevice {
    pub fn new(address: u8) -> Self {
        Self {
            device_address: address,
            interface_control: 0,
            interface_data: 0,
            notification_endpoint: 0x81,
            bulk_in_endpoint: 0x82,
            bulk_out_endpoint: 0x03,
            line_coding: LineCoding::default(),
        }
    }
}

/// Line coding structure (for serial communication)
#[derive(Debug, Clone, Copy, Default)]
pub struct LineCoding {
    pub dw_dte_rate: u32,     // Data terminal rate in bits per second
    pub b_char_format: u8,    // Stop bits (0=1, 1=1.5, 2=2)
    pub b_parity_type: u8,    // Parity (0=None, 1=Odd, 2=Even, 3=Mark, 4=Space)
    pub b_data_bits: u8,      // Data bits (5, 6, 7, 8, or 16)
}

impl LineCoding {
    pub fn new(rate: u32, stop_bits: u8, parity: u8, data_bits: u8) -> Self {
        Self {
            dw_dte_rate: rate,
            b_char_format: stop_bits,
            b_parity_type: parity,
            b_data_bits: data_bits,
        }
    }

    pub fn serial_9600() -> Self {
        Self::new(9600, 0, 0, 8)
    }
}

/// CDC class requests
pub const CDC_SEND_ENCAPSULATED: u8 = 0x00;
pub const CDC_GET_ENCAPSULATED: u8 = 0x01;
pub const CDC_SET_COMM_FEATURE: u8 = 0x02;
pub const CDC_GET_COMM_FEATURE: u8 = 0x03;
pub const CDC_CLEAR_COMM_FEATURE: u8 = 0x04;
pub const CDC_SET_LINE_CODING: u8 = 0x20;
pub const CDC_GET_LINE_CODING: u8 = 0x21;
pub const CDC_SET_CONTROL_LINE_STATE: u8 = 0x22;
pub const CDC_SEND_BREAK: u8 = 0x23;

// ─── Printer Class ────────────────────────────────────────────────────────

/// Printer device state
#[derive(Debug)]
pub struct PrinterDevice {
    pub device_address: u8,
    pub interface_number: u8,
    pub bidirectional: bool,
}

impl PrinterDevice {
    pub fn new(address: u8, interface: u8) -> Self {
        Self {
            device_address: address,
            interface_number: interface,
            bidirectional: false,
        }
    }
}

/// Printer class requests
pub const PRINTER_GET_DEVICE_ID: u8 = 0x00;
pub const PRINTER_GET_PORT_STATUS: u8 = 0x01;
pub const PRINTER_SOFT_RESET: u8 = 0x02;

/// Printer status
#[derive(Debug, Clone, Copy)]
pub struct PrinterStatus {
    pub selected: bool,
    pub paper_empty: bool,
    pub not_error: bool,
}

impl PrinterStatus {
    pub fn from_byte(byte: u8) -> Self {
        Self {
            selected: (byte & 0x10) != 0,
            paper_empty: (byte & 0x20) != 0,
            not_error: (byte & 0x08) != 0,
        }
    }

    pub fn to_byte(&self) -> u8 {
        let mut byte = 0u8;
        if self.selected { byte |= 0x10; }
        if self.paper_empty { byte |= 0x20; }
        if self.not_error { byte |= 0x08; }
        byte
    }
}
