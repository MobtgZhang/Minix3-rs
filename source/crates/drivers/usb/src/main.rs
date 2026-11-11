//! USB Driver Framework
//!
//! This module provides a USB host controller driver framework supporting:
//! - UHCI (Universal Host Controller Interface)
//! - OHCI (Open Host Controller Interface)
//! - EHCI (Enhanced Host Controller Interface)
//! - xHCI (eXtensible Host Controller Interface)
//!
//! # USB Architecture
//!
//! USB follows a tiered star topology with:
//! - USB Host Controller (root hub)
//! - Hubs (intermediate devices)
//! - Functions (end devices)
//!
//! Communication uses pipes between host endpoints and device endpoints.

#![no_std]
#![no_main]
#![allow(dead_code)]

extern crate alloc;

// EHCI/HCI structures use `Vec` for transfer lists; long-lived server needs a
// free-list heap.
use alloc::vec::Vec;
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

fn init_allocator() {
    unsafe {
        let base = core::ptr::addr_of_mut!(HEAP_SPACE) as *mut MaybeUninit<u8>;
        ALLOC.lock().init(base.cast::<u8>(), HEAP_SIZE);
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

mod controller;
mod hub;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

pub const USB_ENDPOINT: Endpoint = Endpoint::new(0x36);

// USB constants
pub const USB_REQUEST_TYPE_DIR_IN: u8 = 1 << 7;
pub const USB_REQUEST_TYPE_DIR_OUT: u8 = 0;
pub const USB_REQUEST_TYPE_TYPE_STANDARD: u8 = 0 << 5;
pub const USB_REQUEST_TYPE_TYPE_CLASS: u8 = 1 << 5;
pub const USB_REQUEST_TYPE_TYPE_VENDOR: u8 = 2 << 5;
pub const USB_REQUEST_TYPE_TYPE_RESERVED: u8 = 3 << 5;

pub const USB_REQUEST_TYPE_RECIP_DEVICE: u8 = 0;
pub const USB_REQUEST_TYPE_RECIP_INTERFACE: u8 = 1;
pub const USB_REQUEST_TYPE_RECIP_ENDPOINT: u8 = 2;
pub const USB_REQUEST_TYPE_RECIP_OTHER: u8 = 3;

// Standard USB requests
pub const USB_REQ_GET_STATUS: u8 = 0;
pub const USB_REQ_CLEAR_FEATURE: u8 = 1;
pub const USB_REQ_SET_FEATURE: u8 = 3;
pub const USB_REQ_SET_ADDRESS: u8 = 5;
pub const USB_REQ_GET_DESCRIPTOR: u8 = 6;
pub const USB_REQ_SET_DESCRIPTOR: u8 = 7;
pub const USB_REQ_GET_CONFIGURATION: u8 = 8;
pub const USB_REQ_SET_CONFIGURATION: u8 = 9;
const USB_REQ_GET_INTERFACE: u8 = 10;
const USB_REQ_SET_INTERFACE: u8 = 11;
const USB_REQ_SYNCH_FRAME: u8 = 12;

// USB descriptors types
pub const USB_DESC_TYPE_DEVICE: u8 = 1;
pub const USB_DESC_TYPE_CONFIG: u8 = 2;
const USB_DESC_TYPE_STRING: u8 = 3;
pub const USB_DESC_TYPE_INTERFACE: u8 = 4;
pub const USB_DESC_TYPE_ENDPOINT: u8 = 5;
const USB_DESC_TYPE_DEVICE_QUALIFIER: u8 = 6;
const USB_DESC_TYPE_OTHER_SPEED_CONFIG: u8 = 7;
const USB_DESC_TYPE_INTERFACE_POWER: u8 = 8;
const USB_DESC_TYPE_OTG: u8 = 9;
const USB_DESC_TYPE_DEBUG: u8 = 10;
const USB_DESC_TYPE_INTERFACE_ASSOC: u8 = 11;

// USB transfer types
pub const USB_XFER_CONTROL: u8 = 0;
pub const USB_XFER_ISOCHRONOUS: u8 = 1;
pub const USB_XFER_BULK: u8 = 2;
pub const USB_XFER_INTERRUPT: u8 = 3;

// USB speeds
pub const USB_SPEED_LOW: u8 = 0;
pub const USB_SPEED_FULL: u8 = 1;
pub const USB_SPEED_HIGH: u8 = 2;
pub const USB_SPEED_SUPER: u8 = 3;

// USB packet IDs
const USB_PID_OUT: u8 = 0xE1;
const USB_PID_ACK: u8 = 0xD2;
const USB_PID_DATA0: u8 = 0xC3;
const USB_PID_STALL: u8 = 0x1E;
const USB_PID_IN: u8 = 0x96;
const USB_PID_NACK: u8 = 0x5A;
const USB_PID_DATA1: u8 = 0x87;
const USB_PID_PRE: u8 = 0x3C;
const USB_PID_ERR: u8 = 0x78;
const USB_PID_SPLIT: u8 = 0xF9;
const USB_PID_PING: u8 = 0xB4;
const USB_PID_RESERVED: u8 = 0xF0;

// PCI configuration for USB controllers
const PCI_CLASS_USB: u8 = 0x0C;
const PCI_SUBCLASS_USB: u8 = 0x03;
const PCI_PROG_IF_UHCI: u8 = 0x00;
const PCI_PROG_IF_OHCI: u8 = 0x10;
const PCI_PROG_IF_EHCI: u8 = 0x20;
const PCI_PROG_IF_XHCI: u8 = 0x30;

// PCI ports for UHCI
const PCI_USB_UHCI_BASE: u16 = 0xC000;

// ─── USB Structures ───────────────────────────────────────────────────────

/// USB Device Address
#[derive(Debug, Clone, Copy, Default)]
pub struct UsbDeviceAddr {
    pub port: u8,
    pub device: u8,
    pub speed: u8,
}

impl UsbDeviceAddr {
    pub fn new(port: u8, device: u8, speed: u8) -> Self {
        Self { port, device, speed }
    }

    pub fn default_addr() -> Self {
        Self { port: 0, device: 1, speed: USB_SPEED_HIGH }
    }
}

/// USB Setup packet (8 bytes)
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct UsbSetup {
    pub bm_request_type: u8,
    pub b_request: u8,
    pub w_value: [u8; 2],
    pub w_index: [u8; 2],
    pub w_length: [u8; 2],
}

impl UsbSetup {
    pub fn new(request_type: u8, request: u8, value: u16, index: u16, length: u16) -> Self {
        Self {
            bm_request_type: request_type,
            b_request: request,
            w_value: value.to_le_bytes(),
            w_index: index.to_le_bytes(),
            w_length: length.to_le_bytes(),
        }
    }

    pub fn value(&self) -> u16 {
        u16::from_le_bytes(self.w_value)
    }

    pub fn index(&self) -> u16 {
        u16::from_le_bytes(self.w_index)
    }

    pub fn length(&self) -> u16 {
        u16::from_le_bytes(self.w_length)
    }

    pub fn direction_in(&self) -> bool {
        (self.bm_request_type & USB_REQUEST_TYPE_DIR_IN) != 0
    }

    pub fn recipient(&self) -> u8 {
        self.bm_request_type & 0x1F
    }
}

/// USB Device Descriptor (18 bytes)
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct UsbDeviceDesc {
    pub b_length: u8,
    pub b_descriptor_type: u8,
    pub bcd_usb: [u8; 2],
    pub b_device_class: u8,
    pub b_device_subclass: u8,
    pub b_device_protocol: u8,
    pub b_max_packet_size0: u8,
    pub id_vendor: [u8; 2],
    pub id_product: [u8; 2],
    pub bcd_device: [u8; 2],
    pub i_manufacturer: u8,
    pub i_product: u8,
    pub i_serial_number: u8,
    pub b_num_configurations: u8,
}

impl UsbDeviceDesc {
    pub fn vendor_id(&self) -> u16 {
        u16::from_le_bytes(self.id_vendor)
    }

    pub fn product_id(&self) -> u16 {
        u16::from_le_bytes(self.id_product)
    }

    pub fn usb_version(&self) -> u16 {
        u16::from_le_bytes(self.bcd_usb)
    }

    pub fn device_version(&self) -> u16 {
        u16::from_le_bytes(self.bcd_device)
    }

    pub fn max_packet_size(&self) -> u8 {
        self.b_max_packet_size0
    }

    pub fn num_configurations(&self) -> u8 {
        self.b_num_configurations
    }
}

/// USB Configuration Descriptor
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct UsbConfigDesc {
    pub b_length: u8,
    pub b_descriptor_type: u8,
    pub w_total_length: [u8; 2],
    pub b_num_interfaces: u8,
    pub b_configuration_value: u8,
    pub i_configuration: u8,
    pub bm_attributes: u8,
    pub b_max_power: u8,
}

impl UsbConfigDesc {
    pub fn total_length(&self) -> u16 {
        u16::from_le_bytes(self.w_total_length)
    }

    pub fn num_interfaces(&self) -> u8 {
        self.b_num_interfaces
    }

    pub fn configuration_value(&self) -> u8 {
        self.b_configuration_value
    }

    pub fn max_power(&self) -> u8 {
        self.b_max_power
    }

    pub fn self_powered(&self) -> bool {
        (self.bm_attributes & 0x40) != 0
    }

    pub fn remote_wakeup(&self) -> bool {
        (self.bm_attributes & 0x20) != 0
    }
}

/// USB Interface Descriptor
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct UsbInterfaceDesc {
    pub b_length: u8,
    pub b_descriptor_type: u8,
    pub b_interface_number: u8,
    pub b_alternate_setting: u8,
    pub b_num_endpoints: u8,
    pub b_interface_class: u8,
    pub b_interface_subclass: u8,
    pub b_interface_protocol: u8,
    pub i_interface: u8,
}

impl UsbInterfaceDesc {
    pub fn interface_number(&self) -> u8 {
        self.b_interface_number
    }

    pub fn alternate_setting(&self) -> u8 {
        self.b_alternate_setting
    }

    pub fn num_endpoints(&self) -> u8 {
        self.b_num_endpoints
    }

    pub fn interface_class(&self) -> u8 {
        self.b_interface_class
    }

    pub fn interface_subclass(&self) -> u8 {
        self.b_interface_subclass
    }

    pub fn interface_protocol(&self) -> u8 {
        self.b_interface_protocol
    }
}

/// USB Endpoint Descriptor
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct UsbEndpointDesc {
    pub b_length: u8,
    pub b_descriptor_type: u8,
    pub b_endpoint_address: u8,
    pub bm_attributes: u8,
    pub w_max_packet_size: [u8; 2],
    pub b_interval: u8,
}

impl UsbEndpointDesc {
    pub fn endpoint_address(&self) -> u8 {
        self.b_endpoint_address
    }

    pub fn endpoint_number(&self) -> u8 {
        self.b_endpoint_address & 0x0F
    }

    pub fn direction_in(&self) -> bool {
        (self.b_endpoint_address & 0x80) != 0
    }

    pub fn max_packet_size(&self) -> u16 {
        u16::from_le_bytes(self.w_max_packet_size)
    }

    pub fn transfer_type(&self) -> u8 {
        self.bm_attributes & 0x03
    }

    pub fn interval(&self) -> u8 {
        self.b_interval
    }
}

/// USB Transfer Request Block
#[derive(Debug)]
pub struct UsbRequest {
    pub device: u8,
    pub endpoint: u8,
    pub transfer_type: u8,
    pub direction_in: bool,
    pub max_packet_size: u16,
    pub setup: Option<UsbSetup>,
    pub data: Option<Vec<u8>>,
    pub callback: Option<fn(UsbResult)>,
    pub timeout: u32,
}

/// USB Transfer Result
#[derive(Debug)]
pub struct UsbResult {
    pub status: i32,
    pub bytes_transferred: usize,
    pub actual_length: usize,
}

impl UsbResult {
    pub fn success(bytes: usize) -> Self {
        Self {
            status: 0,
            bytes_transferred: bytes,
            actual_length: bytes,
        }
    }

    pub fn error(err: i32) -> Self {
        Self {
            status: err,
            bytes_transferred: 0,
            actual_length: 0,
        }
    }
}

// ─── USB Hub ─────────────────────────────────────────────────────────────

/// USB Hub Descriptor
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct UsbHubDesc {
    pub b_desc_length: u8,
    pub b_descriptor_type: u8,
    pub b_nbr_ports: u8,
    pub w_hub_characteristics: [u8; 2],
    pub b_pwr_on_2_pwr_good: u8,
    pub b_hub_ctrl_current: u8,
    pub b_removable: u8,
    pub b_pwr_ctl: u8,
}

impl UsbHubDesc {
    pub fn num_ports(&self) -> u8 {
        self.b_nbr_ports
    }

    pub fn power_on_delay(&self) -> u8 {
        self.b_pwr_on_2_pwr_good
    }
}

// ─── USB Device ────────────────────────────────────────────────────────────

/// USB Device
#[derive(Debug)]
pub struct UsbDevice {
    pub address: u8,
    pub port: u8,
    pub speed: u8,
    pub max_packet_size: u8,
    pub device_desc: Option<UsbDeviceDesc>,
    pub config_desc: Option<UsbConfigDesc>,
    pub interface_desc: Option<UsbInterfaceDesc>,
    pub endpoints: Vec<UsbEndpointDesc>,
    pub vendor_id: u16,
    pub product_id: u16,
}

impl UsbDevice {
    pub fn new(address: u8, port: u8, speed: u8) -> Self {
        Self {
            address,
            port,
            speed,
            max_packet_size: 8,
            device_desc: None,
            config_desc: None,
            interface_desc: None,
            endpoints: Vec::new(),
            vendor_id: 0,
            product_id: 0,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.config_desc.is_some()
    }
}

/// USB Driver State
struct UsbState {
    controller_type: ControllerType,
    base_io: u16,
    devices: [Option<UsbDevice>; 128],
    next_address: u8,
    present: bool,
}

impl UsbState {
    pub const fn new() -> Self {
        Self {
            controller_type: ControllerType::None,
            base_io: 0,
            devices: [const { None }; 128],
            next_address: 2,
            present: false,
        }
    }

    fn alloc_address(&mut self) -> Option<u8> {
        if self.next_address < 128 {
            let addr = self.next_address;
            self.next_address += 1;
            Some(addr)
        } else {
            None
        }
    }

    fn device(&self, address: u8) -> Option<&UsbDevice> {
        if address < 128 {
            self.devices[address as usize].as_ref()
        } else {
            None
        }
    }

    fn device_mut(&mut self, address: u8) -> Option<&mut UsbDevice> {
        if address < 128 {
            self.devices[address as usize].as_mut()
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControllerType {
    None,
    Uhci,
    Ohci,
    Ehci,
    Xhci,
}

// ─── I/O Port Operations ─────────────────────────────────────────────────

/// Read from I/O port
#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        core::arch::asm!(
            "inb %dx, %al",
            out("al") value,
            in("dx") port,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
    value
}

#[inline(always)]
unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe {
        core::arch::asm!(
            "inw %dx, %ax",
            out("ax") value,
            in("dx") port,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
    value
}

#[inline(always)]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
        core::arch::asm!(
            "outb %al, %dx",
            in("dx") port,
            in("al") value,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
}

#[inline(always)]
unsafe fn outw(port: u16, value: u16) {
    unsafe {
        core::arch::asm!(
            "outw %ax, %dx",
            in("dx") port,
            in("ax") value,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
}

#[inline(always)]
unsafe fn inl(port: u16) -> u32 {
    unsafe {
        let value: u32;
        core::arch::asm!(
            "inl %dx, %eax",
            out("eax") value,
            in("dx") port,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
        value
    }
}

#[inline(always)]
unsafe fn outl(port: u16, value: u32) {
    unsafe {
        core::arch::asm!(
            "outl %eax, %dx",
            in("dx") port,
            in("eax") value,
            options(att_syntax, nomem, nostack, preserves_flags)
        );
    }
}

// ─── UHCI Operations ─────────────────────────────────────────────────────

const UHCI_CMD: u16 = 0x00;
const UHCI_STS: u16 = 0x02;
const UHCI_INTR: u16 = 0x04;
const UHCI_FRNUM: u16 = 0x06;
const UHCI_FRAME_BASE: u16 = 0x08;
const UHCI_SOF: u16 = 0x0C;
const UHCI_PORTSC1: u16 = 0x10;
const UHCI_PORTSC2: u16 = 0x12;

const UHCI_CMD_RS: u16 = 0x0001;
const UHCI_CMD_HCRESET: u16 = 0x0002;
const UHCI_CMD_GRESET: u16 = 0x0004;
const UHCI_CMD_EGSM: u16 = 0x0008;
const UHCI_CMD_FGR: u16 = 0x0010;
const UHCI_CMD_SWDBG: u16 = 0x0020;
const UHCIMD_CF: u16 = 0x0040;
const UHCI_CMD_MAXP: u16 = 0x0080;

const UHCI_STS_USBINT: u16 = 0x0001;
const UHCI_STS_USBEI: u16 = 0x0002;
const UHCI_STS_PCIERR: u16 = 0x0004;
const UHCI_STS_RESUME: u16 = 0x0008;
const UHCI_STS_GONE: u16 = 0x0010;
const UHCI_STS_HSERR: u16 = 0x0020;
const UHCI_STS_HCHRT: u16 = 0x0040;

const UHCI_PORT_CONNECT: u16 = 0x0001;
const UHCI_PORT_ENABLE: u16 = 0x0002;
const UHCI_PORT_SUSPEND: u16 = 0x0004;
const UHCI_PORT_SOF: u16 = 0x0008;
const UHCI_PORT_RESET: u16 = 0x0100;
const UHCI_PORT_LS: u16 = 0x0200;
const UHCI_PORT_RD: u16 = 0x1000;

/// UHCI Transfer Descriptor
#[derive(Debug)]
#[repr(C)]
struct UhciTd {
    link: u32,
    cs: u32,
    token: u32,
    buffer: u32,
}

impl UhciTd {
    pub fn new() -> Self {
        Self {
            link: 0,
            cs: 0,
            token: 0,
            buffer: 0,
        }
    }

    pub fn set_depth(&mut self) {
        self.cs |= 0x0004;
    }

    pub fn set_vf(&mut self) {
        self.cs |= 0x0008;
    }

    pub fn set_stall(&mut self) {
        self.cs |= 0x0020;
    }

    pub fn set_active(&mut self) {
        self.cs |= 0x0080;
    }

    pub fn set_ioc(&mut self) {
        self.cs |= 0x0100;
    }

    pub fn set_isochronous(&mut self) {
        self.cs |= 0x0200;
    }

    pub fn set_lowspeed(&mut self) {
        self.cs |= 0x0400;
    }

    pub fn set_error(&mut self, count: u8) {
        self.cs = (self.cs & !0x1800) | ((count as u32 & 0x03) << 11);
    }

    pub fn set_pid(&mut self, pid: u8) {
        self.token = (self.token & !0xFF) | (pid as u32);
    }

    pub fn set_devaddr(&mut self, addr: u8) {
        self.token = (self.token & !0x7F800) | ((addr as u32 & 0x7F) << 8);
    }

    pub fn set_endpoint(&mut self, ep: u8) {
        self.token = (self.token & !0x780000) | ((ep as u32 & 0x0F) << 15);
    }

    pub fn set_maxlen(&mut self, len: u16) {
        self.token = (self.token & !0xFFE00000) | (((len as u32 + 0x7FF) >> 11) << 21);
    }

    pub fn set_data_toggle(&mut self, dt: bool) {
        if dt {
            self.token |= 0x800;
        } else {
            self.token &= !0x800;
        }
    }
}

/// UHCI Queue Head
#[derive(Debug)]
#[repr(C)]
struct UhciQh {
    head: u32,
    element: u32,
}

impl UhciQh {
    pub fn new() -> Self {
        Self {
            head: 0,
            element: 0x00000001,
        }
    }
}

// ─── USB Message Handlers ─────────────────────────────────────────────────

/// Initialize USB subsystem - probe for controllers
fn usb_init() {
    // PCI configuration ports
    const PCI_ADDR: u16 = 0xCF8;
    const PCI_DATA: u16 = 0xCFC;

    // Scan for USB controllers
    for bus in 0..=255 {
        for dev in 0..31 {
            for func in 0..7 {
                // Read PCI device ID
                let id = pci_read_config_default(PCI_ADDR, PCI_DATA, bus, dev, func);
                let vendor = (id & 0xFFFF) as u16;
                let device = ((id >> 16) & 0xFFFF) as u16;

                if vendor == 0xFFFF {
                    continue;
                }

                // Read class code
                let class = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x08);
                let class_code = ((class >> 16) & 0xFF) as u8;
                let subclass = ((class >> 8) & 0xFF) as u8;
                let prog_if = (class & 0xFF) as u8;

                // Check for USB controller (class 0x0C, subclass 0x03)
                if class_code == PCI_CLASS_USB && subclass == PCI_SUBCLASS_USB {
                    info!("usb: found controller at {:02x}:{:02x}.{:x} - {:04x}:{:04x}",
                          bus, dev, func, vendor, device);

                    match prog_if {
                        PCI_PROG_IF_EHCI => {
                            info!("usb:   EHCI controller detected");
                            let base = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x10);
                            if base != 0 && base != 0xFFFF_FFFF {
                                if (base & 1) != 0 {
                                    // I/O space
                                    let io_base = (base & !0x03) as u16;
                                    info!("usb:     I/O base: 0x{:04x}", io_base);
                                    ehci_init(io_base);
                                } else {
                                    // Memory-mapped
                                    let mem_base = (base & !0x0F) as usize;
                                    info!("usb:     Memory base: 0x{:08x}", mem_base);
                                    ehci_init_mem(mem_base);
                                }
                            }
                        }
                        PCI_PROG_IF_XHCI => {
                            info!("usb:   xHCI controller detected");
                            let base = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x10);
                            if base != 0 && base != 0xFFFF_FFFF {
                                let mem_base = (base & !0x0F) as usize;
                                info!("usb:     Memory base: 0x{:08x}", mem_base);
                                xhci_init(mem_base);
                            }
                        }
                        PCI_PROG_IF_UHCI => {
                            info!("usb:   UHCI controller detected");
                            let base = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x10);
                            if base != 0xFFFF_FFFF {
                                let io_base = (base & !0x03) as u16;
                                info!("usb:     I/O base: 0x{:04x}", io_base);
                                uhci_init(io_base);
                            }
                        }
                        PCI_PROG_IF_OHCI => {
                            info!("usb:   OHCI controller detected");
                            let base = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x10);
                            if base != 0 && base != 0xFFFF_FFFF {
                                if (base & 1) != 0 {
                                    let io_base = (base & !0x03) as u16;
                                    info!("usb:     I/O base: 0x{:04x}", io_base);
                                } else {
                                    let mem_base = (base & !0x0F) as usize;
                                    info!("usb:     Memory base: 0x{:08x}", mem_base);
                                }
                            }
                        }
                        _ => {
                            info!("usb:   Unknown controller type: 0x{:02x}", prog_if);
                        }
                    }
                }
            }
        }
    }
}

/// EHCI Register offsets
const EHCI_CAP_LENGTH: u32 = 0x00;
const EHCI_HCSPARAMS: u32 = 0x04;
const EHCI_HCCPARAMS: u32 = 0x08;
const EHCI_USBCMD: u32 = 0x10;
const EHCI_USBSTS: u32 = 0x14;
const EHCI_USBINTR: u32 = 0x18;
const EHCI_FRINDEX: u32 = 0x1C;
const EHCI_CTLBASE: u32 = 0x20;
const EHCI_ASYNCLISTADDR: u32 = 0x28;
const EHCI_PORTSC: u32 = 0x40;

const EHCI_CMD_RUN: u32 = 0x0001;
const EHCI_CMD_HCRESET: u32 = 0x0002;
const EHCI_STS_HCHALTED: u32 = 0x1000;

/// Initialize EHCI controller
fn ehci_init(io_base: u16) {
    info!("usb: initializing EHCI at I/O 0x{:04x}", io_base);
    
    // Read capability registers
    let cap_length = ehci_read_cap(io_base, EHCI_CAP_LENGTH) as u8;
    info!("usb:   capability length: {}", cap_length);
    
    let hcs_params = ehci_read_cap(io_base, EHCI_HCSPARAMS);
    let ports = (hcs_params >> 0) & 0xF;
    info!("usb:   ports: {}", ports);
    
    let hcc_params = ehci_read_cap(io_base, EHCI_HCCPARAMS);
    let eecp = (hcc_params >> 8) & 0xFF;
    info!("usb:   extended capabilities: 0x{:02x}", eecp);
    
    // Operational registers base
    let op_base = io_base + cap_length as u16;
    
    // Reset controller
    info!("usb:   resetting EHCI...");
    ehci_write_op(io_base, EHCI_USBCMD, EHCI_CMD_HCRESET);
    
    // Wait for reset to complete
    let mut timeout = 1000;
    while timeout > 0 {
        let sts = ehci_read_op(io_base, EHCI_USBSTS);
        if sts & 0x1000 != 0 { // HCHalted
            break;
        }
        timeout -= 1;
    }
    
    if timeout == 0 {
        info!("usb:   EHCI reset timeout");
        return;
    }
    
    // Set frame list size (1024 entries)
    ehci_write_op(io_base, EHCI_USBCMD, 0);
    
    // Write async list address (we'll set this later)
    ehci_write_op(io_base, EHCI_ASYNCLISTADDR, 0);
    
    // Configure ports
    for i in 0..ports {
        let port_reg = EHCI_PORTSC + (i * 4);
        let portsc = ehci_read_op(io_base, port_reg);
        
        if portsc & 0x01 != 0 {
            // Port has a device connected
            info!("usb:   port {}: device connected", i + 1);
            
            // Clear port power
            ehci_write_op(io_base, port_reg, portsc & !0x100);
            
            // Wait for power
            let mut pwtimeout = 100;
            while pwtimeout > 0 {
                let ps = ehci_read_op(io_base, port_reg);
                if ps & 0x100 != 0 {
                    break;
                }
                pwtimeout -= 1;
            }
            
            // Reset port
            ehci_write_op(io_base, port_reg, portsc | 0x100);
            
            // Wait for reset complete
            let mut rsttimeout = 100;
            while rsttimeout > 0 {
                let ps = ehci_read_op(io_base, port_reg);
                if ps & 0x100 == 0 {
                    break;
                }
                rsttimeout -= 1;
            }
            
            // Check port enable
            let ps = ehci_read_op(io_base, port_reg);
            if ps & 0x02 != 0 {
                let speed = if ps & 0x800 != 0 { "low" } else { "high" };
                info!("usb:   port {}: enabled, {} speed", i + 1, speed);
                
                // Enable port
                ehci_write_op(io_base, port_reg, ps | 0xA000);
            }
        }
    }
    
    // Start controller
    ehci_write_op(io_base, EHCI_USBCMD, EHCI_CMD_RUN);
    
    // Clear status
    ehci_write_op(io_base, EHCI_USBSTS, 0x3F);
    
    info!("usb:   EHCI initialized successfully");
}

/// Initialize EHCI with memory-mapped registers
fn ehci_init_mem(mem_base: usize) {
    info!("usb: initializing EHCI at memory 0x{:08x}", mem_base);
    // Memory-mapped EHCI initialization would be similar
    // For now, log the base address
    let cap_length = unsafe { core::ptr::read_volatile((mem_base + 0x00) as *const u8) as u32 };
    info!("usb:   capability length: {}", cap_length);
}

/// Initialize xHCI controller
fn xhci_init(mem_base: usize) {
    info!("usb: initializing xHCI at memory 0x{:08x}", mem_base);
    
    // xHCI capability registers
    let hcap = unsafe { core::ptr::read_volatile((mem_base + 0x00) as *const u32) };
    let cap_length = (hcap & 0xFF) as u8;
    let hci_version = ((hcap >> 16) & 0xFFFF) as u16;
    
    info!("usb:   xHCI version: {}.{}", hci_version >> 8, hci_version & 0xFF);
    info!("usb:   capability length: {}", cap_length);
    
    // Operational registers base
    let op_base = mem_base + cap_length as usize;
    
    // Read host controller parameters
    let hcs_params = unsafe { core::ptr::read_volatile((mem_base + 0x04) as *const u32) };
    let max_ports = (hcs_params & 0xFF) as u8;
    let max_slots = ((hcs_params >> 8) & 0xFF) as u8;
    
    info!("usb:   max ports: {}, max slots: {}", max_ports, max_slots);
    
    // Read doorbell array offset
    let db_off = unsafe { core::ptr::read_volatile((mem_base + 0x14) as *const u32) };
    let db_base = mem_base + (db_off as usize);
    info!("usb:   doorbell base: 0x{:08x}", db_base);
    
    // Set USBCMD - Run/Stop
    let usbcmd_off = (cap_length + 0x00) as usize;
    unsafe {
        core::ptr::write_volatile((op_base + 0x00) as *mut u32, 0x00000001);
    }
    
    // Clear USBSTS
    unsafe {
        core::ptr::write_volatile((op_base + 0x04) as *mut u32, 0xFFFFFFFF);
    }
    
    info!("usb:   xHCI initialized successfully");
}

/// Initialize UHCI controller
fn uhci_init(io_base: u16) {
    info!("usb: initializing UHCI at I/O 0x{:04x}", io_base);
    
    // Reset the controller
    unsafe {
        outw(io_base + UHCI_CMD, UHCI_CMD_HCRESET);
    }
    
    // Wait for reset
    let mut timeout = 100;
    while timeout > 0 {
        let sts = unsafe { inw(io_base + UHCI_STS) };
        if sts & 0x0400 == 0 { // HCHalted
            break;
        }
        timeout -= 1;
    }
    
    // Clear command register
    unsafe {
        outw(io_base + UHCI_CMD, 0);
    }
    
    // Clear status register
    unsafe {
        outw(io_base + UHCI_STS, 0xFF);
    }
    
    // Set frame list pointer (must be 4KB aligned)
    let frame_list = allocate_frame_list();
    unsafe {
        outw(io_base + UHCI_FRAME_BASE, (frame_list & 0xFFFF) as u16);
        outw(io_base + UHCI_SOF, 64); // 1ms frame
    }
    
    // Configure ports
    let num_ports = 2; // Standard UHCI has 2 ports
    for i in 0..num_ports {
        let port_reg = UHCI_PORTSC1 + (i * 2);
        unsafe {
            // Enable port, clear status
            outw(io_base + port_reg, 0x0200); // Enable, current connect status
        }
    }
    
    // Enable interrupts and run
    unsafe {
        outw(io_base + UHCI_INTR, 0x0009); // USBINT + IOC
        outw(io_base + UHCI_CMD, UHCI_CMD_RS | UHCIMD_CF);
    }
    
    info!("usb:   UHCI initialized successfully");
}

/// Allocate frame list for UHCI (must be 4KB aligned)
static FRAME_LIST: [u32; 1024] = [0; 1024];

/// Global USB driver state shared by the message handler and controllers.
pub static STATE: spin::Mutex<UsbState> = spin::Mutex::new(UsbState::new());

fn allocate_frame_list() -> u32 {
    FRAME_LIST.as_ptr() as u32
}

// ─── EHCI helper functions ─────────────────────────────────────────────────

fn ehci_read_cap(io_base: u16, offset: u32) -> u32 {
    unsafe {
        // Use memory-mapped I/O for capability registers
        core::ptr::read_volatile((io_base as usize + offset as usize) as *const u32)
    }
}

fn ehci_read_op(io_base: u16, offset: u32) -> u32 {
    // For simplicity, assume operational registers are after capability length
    let cap_length = ehci_read_cap(io_base, EHCI_CAP_LENGTH) as usize;
    ehci_read_cap(io_base, offset + cap_length as u32)
}

fn ehci_write_op(io_base: u16, offset: u32, value: u32) {
    let cap_length = ehci_read_cap(io_base, EHCI_CAP_LENGTH) as usize;
    let addr = io_base as usize + cap_length + offset as usize;
    unsafe {
        core::ptr::write_volatile(addr as *mut u32, value);
    }
}

// ─── PCI helper functions ─────────────────────────────────────────────────

fn pci_read_config_default(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8) -> u32 {
    pci_read_config_extended(addr_port, data_port, bus, dev, func, 0)
}

fn pci_read_config(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    pci_read_config_extended(addr_port, data_port, bus, dev, func, reg)
}

fn pci_read_config_extended(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let address = 0x80000000u32
        | ((bus as u32) << 16)
        | ((dev as u32 & 0x1F) << 11)
        | ((func as u32 & 0x07) << 8)
        | ((reg as u32 & 0xFC));
    
    unsafe {
        outl(addr_port, address);
        inl(data_port)
    }
}

fn handle_open(_msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0001);
    reply.set_u32(4, 0);
    reply
}

fn handle_close(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0002);
    reply.set_u32(4, 0);
    reply
}

fn handle_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0003);
    reply.set_u32(4, 0);
    reply
}

fn handle_write(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0004);
    reply.set_u32(4, 0);
    reply
}

fn handle_ioctl(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0005);
    
    let request = msg.get_u32(4);
    
    match request {
        0x100 => {
            // Get device count
            let mut state = STATE.lock();
            let count = state.devices.iter().filter(|d| d.is_some()).count() as u32;
            reply.set_u32(8, count);
        }
        0x101 => {
            // Get device info (by index)
            let idx = msg.get_u32(8) as usize;
            let mut state = STATE.lock();
            if idx < 128 {
                if let Some(ref dev) = state.devices[idx] {
                    reply.set_u32(8, dev.address as u32);
                    reply.set_u32(12, dev.vendor_id as u32);
                    reply.set_u32(16, dev.product_id as u32);
                    reply.set_u32(20, dev.speed as u32);
                } else {
                    reply.set_u32(8, 0);
                }
            }
        }
        0x200 => {
            // Controller present
            let mut state = STATE.lock();
            reply.set_u32(8, if state.present { 1 } else { 0 });
        }
        0x201 => {
            // Controller type
            let mut state = STATE.lock();
            reply.set_u32(8, match state.controller_type {
                ControllerType::None => 0,
                ControllerType::Uhci => 1,
                ControllerType::Ohci => 2,
                ControllerType::Ehci => 3,
                ControllerType::Xhci => 4,
            });
        }
        0x202 => {
            // Get controller base I/O
            let state = STATE.lock();
            reply.set_u32(8, state.base_io as u32);
        }
        0x300 => {
            // Reset controller
            let mut state = STATE.lock();
            match state.controller_type {
                ControllerType::Ehci => {
                    ehci_init(state.base_io);
                }
                ControllerType::Uhci => {
                    uhci_init(state.base_io);
                }
                _ => {}
            }
            reply.set_u32(8, 0);
        }
        0x301 => {
            // Get port status
            let port = msg.get_u32(8) as usize;
            let state = STATE.lock();
            if port < 16 {
                // Simplified port status
                reply.set_u32(8, 0x10001); // Connected + enabled
            } else {
                reply.set_u32(8, 0);
            }
        }
        _ => {
            reply.set_u32(4, Error::Inval.errno() as u32);
        }
    }
    
    reply.set_u32(4, 0);
    reply
}

fn handle_getstat(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0006);
    reply.set_u32(4, 0);
    reply
}

// ─── Main Entry Point ─────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("usb: USB driver starting (endpoint {:?})", USB_ENDPOINT);
    
    // Initialize USB subsystem
    usb_init();
    
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(call);

    match call {
        0x0001 => {
            reply = handle_open(msg);
        }
        0x0002 => {
            reply = handle_close(msg);
        }
        0x0003 => {
            reply = handle_read(msg);
        }
        0x0004 => {
            reply = handle_write(msg);
        }
        0x0005 => {
            reply = handle_ioctl(msg);
        }
        0x0006 => {
            reply = handle_getstat(msg);
        }
        _ => {
            reply.set_u32(4, Error::NoSys.errno() as u32);
        }
    }
    
    Some(reply)
}
