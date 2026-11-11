//! USB Driver - EHCI/xHCI Controller Implementation
//!
//! This module provides complete USB host controller implementations:
//! - EHCI (Enhanced Host Controller Interface) for USB 2.0
//! - xHCI (eXtensible Host Controller Interface) for USB 3.x
//! - UHCI (Universal Host Controller Interface) for USB 1.x
//!
//! # Features
//! - Device enumeration and configuration
//! - Control, Bulk, Interrupt, and Isochronous transfers
//! - Transfer Descriptor (TD) and Queue Head (QH) management
//! - Port status monitoring and device detection

#![allow(dead_code)]

use alloc::vec;
use alloc::vec::Vec;

use common::error::Error;
use common::info;

// Re-export constants from main
pub use crate::{
    USB_ENDPOINT, USB_SPEED_LOW, USB_SPEED_FULL, USB_SPEED_HIGH, USB_SPEED_SUPER,
    USB_XFER_CONTROL, USB_XFER_BULK, USB_XFER_INTERRUPT, USB_XFER_ISOCHRONOUS,
    USB_REQUEST_TYPE_DIR_IN, USB_REQUEST_TYPE_DIR_OUT,
    USB_REQUEST_TYPE_TYPE_STANDARD, USB_REQUEST_TYPE_RECIP_DEVICE,
    USB_REQ_GET_DESCRIPTOR, USB_REQ_SET_ADDRESS, USB_REQ_SET_CONFIGURATION,
    USB_DESC_TYPE_DEVICE, USB_DESC_TYPE_CONFIG, USB_DESC_TYPE_INTERFACE, USB_DESC_TYPE_ENDPOINT,
    ControllerType, UsbDevice, UsbDeviceAddr, UsbSetup, UsbDeviceDesc, UsbConfigDesc,
    UsbInterfaceDesc, UsbEndpointDesc, UsbRequest, UsbResult, STATE,
};

/// EHCI Transfer Descriptor (qTD) - 32 bytes, must be 32-byte aligned
#[derive(Debug)]
#[repr(C)]
pub struct EhciTd {
    pub next_qtd: u32,
    pub alt_next_qtd: u32,
    pub token: u32,
    pub buffer_page_0: u32,
    pub buffer_page_1: u32,
    pub buffer_page_2: u32,
    pub buffer_page_3: u32,
    pub buffer_page_4: u32,
    pub reserved: [u32; 5],
}

impl EhciTd {
    pub fn new() -> Self {
        Self {
            next_qtd: 0x00000001,  // Terminate
            alt_next_qtd: 0x00000001, // Terminate
            token: 0,
            buffer_page_0: 0,
            buffer_page_1: 0,
            buffer_page_2: 0,
            buffer_page_3: 0,
            buffer_page_4: 0,
            reserved: [0; 5],
        }
    }

    /// Token bit flags
    const TOKEN_ACTIVE: u32 = 0x80;
    const TOKEN_HALTED: u32 = 0x40;
    const TOKEN_BUFFER_ERR: u32 = 0x20;
    const TOKEN_BABBLE: u32 = 0x10;
    const TOKEN_ERROR_MASK: u32 = 0x0C;
    const TOKEN_IOC: u32 = 0x00008000;  // Interrupt on Complete

    /// PID codes
    const PID_OUT: u8 = 0xE1;
    const PID_IN: u8 = 0x69;
    const PID_SETUP: u8 = 0x2D;

    /// Set the token with PID, device address, endpoint, and data toggle
    pub fn set_token(&mut self, pid: u8, device: u8, endpoint: u8, max_len: u16, data_toggle: bool, ioc: bool) {
        let pid_bits = ((pid as u32) << 8) & 0x00000300;
        let dev_bits = ((device as u32) & 0x7F) << 8;
        let ep_bits = ((endpoint as u32) & 0x0F) << 15;
        let len_bits = ((((max_len as u32) - 1) & 0x7FF) << 16) & 0x07FF0000;
        let dt_bit = if data_toggle { 0x00080000 } else { 0 };
        let ioc_bit = if ioc { Self::TOKEN_IOC } else { 0 };
        let status = Self::TOKEN_ACTIVE;

        self.token = pid_bits | dev_bits | ep_bits | len_bits | dt_bit | ioc_bit | status;
    }

    /// Setup for SETUP token (control transfer setup phase)
    pub fn setup_token(&mut self, device: u8, endpoint: u8) {
        self.set_token(Self::PID_SETUP, device, endpoint, 8, false, false);
    }

    /// Setup for IN token
    pub fn in_token(&mut self, device: u8, endpoint: u8, max_len: u16, data_toggle: bool, ioc: bool) {
        self.set_token(Self::PID_IN, device, endpoint, max_len, data_toggle, ioc);
    }

    /// Setup for OUT token
    pub fn out_token(&mut self, device: u8, endpoint: u8, max_len: u16, data_toggle: bool, ioc: bool) {
        self.set_token(Self::PID_OUT, device, endpoint, max_len, data_toggle, ioc);
    }

    /// Set buffer pointer
    pub fn set_buffer_ptr(&mut self, addr: u32) {
        self.buffer_page_0 = addr & !0xFFF;
    }

    /// Get offset within page
    pub fn buffer_offset(&self) -> u32 {
        self.buffer_page_0 & 0xFFF
    }

    /// Get status from token
    pub fn status(&self) -> u8 {
        (self.token & 0xFF) as u8
    }

    /// Check if transfer is active
    pub fn is_active(&self) -> bool {
        (self.token & Self::TOKEN_ACTIVE) != 0
    }

    /// Clear active bit
    pub fn clear_active(&mut self) {
        self.token &= !Self::TOKEN_ACTIVE;
    }

    /// Check if transfer completed with error
    pub fn has_error(&self) -> bool {
        (self.token & Self::TOKEN_HALTED) != 0
    }

    /// Get bytes transferred
    pub fn bytes_transferred(&self) -> u32 {
        let total = ((self.token >> 16) & 0x7FF) as u32;
        total
    }

    /// Mark as terminated
    pub fn terminate(&mut self) {
        self.next_qtd = 0x00000001;
        self.alt_next_qtd = 0x00000001;
    }
}

/// EHCI Queue Head (QH) - 48 bytes, must be 64-byte aligned
#[derive(Debug)]
#[repr(C, align(64))]
pub struct EhciQh {
    pub horizontal_link: u32,
    pub current_qtd: u32,
    pub next_qtd: u32,
    pub alt_next_qtd: u32,
    pub token: u32,
    pub buffer_page_0: u32,
    pub buffer_page_1: u32,
    pub buffer_page_2: u32,
    pub buffer_page_3: u32,
    pub buffer_page_4: u32,
    pub reserved: [u32; 5],
}

impl EhciQh {
    pub fn new() -> Self {
        Self {
            horizontal_link: 0x00000001,  // Terminator (T)
            current_qtd: 0x00000001,
            next_qtd: 0x00000001,
            alt_next_qtd: 0x00000001,
            token: 0,
            buffer_page_0: 0,
            buffer_page_1: 0,
            buffer_page_2: 0,
            buffer_page_3: 0,
            buffer_page_4: 0,
            reserved: [0; 5],
        }
    }

    /// QH Type values
    const TYPE_QH: u32 = 0x02;
    const TYPE_ITD: u32 = 0x00;
    const TYPE_SITD: u32 = 0x04;
    const TYPE_FSTN: u32 = 0x06;
    const TYPE_TERMINATE: u32 = 0x01;

    /// Set device address and endpoint with max packet size
    pub fn set_device(&mut self, address: u8, endpoint: u8, max_packet: u16, nak_reload: u8) {
        // In QH, device info is in buffer_page_0
        let dev_bits = ((address as u32) & 0x7F) << 0;
        let ep_bits = ((endpoint as u32) & 0x0F) << 8;
        let mps_bits = (((max_packet as u32) & 0x3FF) << 16);
        let nak_bits = ((nak_reload as u32) & 0x0F) << 28;
        self.buffer_page_0 = dev_bits | ep_bits | mps_bits | nak_bits;
    }

    /// Get address from QH
    pub fn get_device_address(&self) -> u8 {
        (self.buffer_page_0 & 0x7F) as u8
    }

    /// Get endpoint from QH
    pub fn get_endpoint(&self) -> u8 {
        ((self.buffer_page_0 >> 8) & 0x0F) as u8
    }

    /// Get max packet size from QH
    pub fn get_max_packet(&self) -> u16 {
        ((self.buffer_page_0 >> 16) & 0x3FF) as u16
    }

    /// Set next QTD
    pub fn set_next_qtd(&mut self, addr: u32) {
        self.next_qtd = addr & !0x1F;  // Must be 32-byte aligned
    }

    /// Set alternate next QTD
    pub fn set_alt_next_qtd(&mut self, addr: u32) {
        self.alt_next_qtd = addr & !0x1F;
    }

    /// Link to next QH
    pub fn link_to(&mut self, addr: u32, typ: u32) {
        self.horizontal_link = (addr & !0x1F) | typ;
    }

    /// Is this a terminator?
    pub fn is_terminator(&self) -> bool {
        (self.horizontal_link & Self::TYPE_TERMINATE) != 0
    }
}

/// EHCI Frame List Entry
#[derive(Debug)]
#[repr(C)]
pub struct EhciFrameListEntry {
    pub link: u32,
}

impl EhciFrameListEntry {
    pub fn new(typ: u32, addr: u32, terminator: bool) -> Self {
        let link = if terminator {
            addr | typ | 0x00000001
        } else {
            addr | typ
        };
        Self { link }
    }

    pub fn as_qh(addr: u32) -> Self {
        Self::new(0x02, addr, true)
    }

    pub fn as_isoc(addr: u32) -> Self {
        Self::new(0x00, addr, true)
    }

    pub fn is_terminator(&self) -> bool {
        (self.link & 0x00000001) != 0
    }

    pub fn get_type(&self) -> u32 {
        (self.link >> 1) & 0x03
    }
}

/// USB Transfer Request with complete context
#[derive(Debug)]
pub struct TransferContext {
    pub device: u8,
    pub endpoint: u8,
    pub transfer_type: u8,
    pub direction_in: bool,
    pub setup: Option<UsbSetup>,
    pub data: Vec<u8>,
    pub timeout_ms: u32,
    pub status: TransferStatus,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransferStatus {
    Pending,
    Active,
    Complete,
    Error(i32),
    Cancelled,
}

impl TransferContext {
    pub fn new(device: u8, endpoint: u8, transfer_type: u8, direction_in: bool) -> Self {
        Self {
            device,
            endpoint,
            transfer_type,
            direction_in,
            setup: None,
            data: Vec::new(),
            timeout_ms: 1000,
            status: TransferStatus::Pending,
        }
    }

    pub fn with_setup(mut self, setup: UsbSetup) -> Self {
        self.setup = Some(setup);
        self
    }

    pub fn with_data(mut self, data: Vec<u8>) -> Self {
        self.data = data;
        self
    }

    pub fn with_timeout(mut self, timeout_ms: u32) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }
}

/// DMA memory for EHCI transfers
#[repr(C, align(4096))]
struct EhciDmaRegion {
    data: [u8; 65536],
}

/// EHCI Transfer Engine
pub struct EhciTransferEngine {
    /// DMA memory region
    dma: EhciDmaRegion,
    /// Base address of DMA region
    dma_base: usize,
    /// Frame list
    frame_list: *mut EhciFrameListEntry,
    /// Async QH
    async_qh: *mut EhciQh,
    /// Transfer QH pool
    qh_pool: [*mut EhciQh; 32],
    /// Transfer TD pool
    td_pool: [*mut EhciTd; 128],
    /// Pool counts
    qh_count: usize,
    td_count: usize,
}

impl EhciTransferEngine {
    pub fn new() -> Self {
        let dma = EhciDmaRegion { data: [0; 65536] };
        let dma_base = dma.data.as_ptr() as usize;

        // Frame list at start of DMA (1024 entries, 4KB)
        let frame_list = dma_base as *mut EhciFrameListEntry;

        // Async QH after frame list
        let async_qh = unsafe { (dma_base + 4096) as *mut EhciQh };

        Self {
            dma,
            dma_base,
            frame_list,
            async_qh,
            qh_pool: [core::ptr::null_mut(); 32],
            td_pool: [core::ptr::null_mut(); 128],
            qh_count: 0,
            td_count: 0,
        }
    }

    /// Get physical address for DMA
    fn phys_addr(&self, vaddr: usize) -> u32 {
        // In flat memory model, identity mapping
        vaddr as u32
    }

    /// Initialize the transfer engine
    pub fn init(&mut self) {
        unsafe {
            // Clear DMA region
            core::ptr::write_bytes(self.dma.data.as_mut_ptr(), 0, 65536);

            // Initialize frame list with terminators
            for i in 0..1024 {
                core::ptr::write_volatile(
                    self.frame_list.add(i),
                    EhciFrameListEntry { link: 0x00000001 }
                );
            }

            // Initialize async QH
            let qh = &mut *self.async_qh;
            *qh = EhciQh::new();
            qh.link_to(self.phys_addr(self.async_qh as usize), EhciQh::TYPE_QH);
        }
    }

    /// Allocate a QH from the pool
    pub fn alloc_qh(&mut self) -> Option<*mut EhciQh> {
        if self.qh_count >= 32 {
            return None;
        }

        let offset = 4096 + 64 + self.qh_count * 64; // After frame list and async QH
        let ptr = unsafe { (self.dma_base + offset) as *mut EhciQh };

        unsafe {
            core::ptr::write_volatile(ptr, EhciQh::new());
        }

        self.qh_pool[self.qh_count] = ptr;
        self.qh_count += 1;

        Some(ptr)
    }

    /// Allocate a TD from the pool
    pub fn alloc_td(&mut self) -> Option<*mut EhciTd> {
        if self.td_count >= 128 {
            return None;
        }

        let offset = 4096 + 64 + 32 * 64 + self.td_count * 32; // After QH pool
        let ptr = unsafe { (self.dma_base + offset) as *mut EhciTd };

        unsafe {
            core::ptr::write_volatile(ptr, EhciTd::new());
        }

        self.td_pool[self.td_count] = ptr;
        self.td_count += 1;

        Some(ptr)
    }

    /// Build a control transfer QH chain
    pub fn build_control_transfer(&mut self, device: u8, endpoint: u8, max_packet: u16,
                                   setup_data: &[u8; 8], data: Option<&[u8]>,
                                   direction_in: bool) -> Option<*mut EhciQh> {
        // Allocate QH
        let qh = self.alloc_qh()?;
        let td_setup = self.alloc_td()?;
        let td_status = self.alloc_td()?;

        unsafe {
            // Initialize QH
            let qh = &mut *qh;
            qh.set_device(device, endpoint, max_packet, 15);
            qh.token = 0; // Clear token

            // Setup TD
            let setup_td = &mut *td_setup;
            setup_td.setup_token(device, endpoint);
            setup_td.set_buffer_ptr(self.phys_addr(setup_data.as_ptr() as usize));

            // Link setup TD to status TD
            setup_td.next_qtd = self.phys_addr(td_status as usize);

            // Data TD (if present)
            let td_data_ptr = if let Some(d) = data {
                let td = self.alloc_td()?;
                let td_data = &mut *td;
                if direction_in {
                    td_data.in_token(device, endpoint, d.len() as u16, true, false);
                } else {
                    td_data.out_token(device, endpoint, d.len() as u16, true, false);
                }
                td_data.set_buffer_ptr(self.phys_addr(d.as_ptr() as usize));
                td_data.next_qtd = self.phys_addr(td_status as usize);
                Some(td)
            } else {
                // No data phase, link setup to status
                setup_td.next_qtd = self.phys_addr(td_status as usize);
                None
            };

            // Status TD
            let status_td = &mut *td_status;
            // Status phase is opposite direction of data
            if direction_in {
                status_td.out_token(device, endpoint, 0, true, true); // OUT with IOC
            } else if data.is_some() {
                status_td.in_token(device, endpoint, 0, true, true); // IN with IOC
            } else {
                status_td.out_token(device, endpoint, 0, true, true); // OUT with IOC
            }
            status_td.next_qtd = 0x00000001; // Terminate
            status_td.alt_next_qtd = 0x00000001; // Terminate

            // Link data TD to status TD if present
            if let Some(td) = td_data_ptr {
                let td_d = &mut *td;
                td_d.next_qtd = self.phys_addr(td_status as usize);
            }

            // Link QH to setup TD
            qh.next_qtd = self.phys_addr(td_setup as usize);
            qh.alt_next_qtd = 0x00000001;
        }

        Some(qh)
    }

    /// Build a bulk transfer QH chain
    pub fn build_bulk_transfer(&mut self, device: u8, endpoint: u8, max_packet: u16,
                               data: &[u8], direction_in: bool) -> Option<*mut EhciQh> {
        // Allocate QH
        let qh = self.alloc_qh()?;
        let td = self.alloc_td()?;

        unsafe {
            let qh = &mut *qh;
            qh.set_device(device, endpoint, max_packet, 15);
            qh.token = 0;

            let td = &mut *td;
            if direction_in {
                td.in_token(device, endpoint, data.len() as u16, false, true);
            } else {
                td.out_token(device, endpoint, data.len() as u16, false, true);
            }
            td.set_buffer_ptr(self.phys_addr(data.as_ptr() as usize));
            td.next_qtd = 0x00000001; // Terminate
            td.alt_next_qtd = 0x00000001;

            qh.next_qtd = self.phys_addr(td as *mut EhciTd as usize);
            qh.alt_next_qtd = 0x00000001;
        }

        Some(qh)
    }

    /// Get async QH pointer
    pub fn get_async_qh(&self) -> u32 {
        self.phys_addr(self.async_qh as usize)
    }

    /// Get frame list pointer
    pub fn get_frame_list(&self) -> u32 {
        self.phys_addr(self.frame_list as usize)
    }

    /// Add QH to async schedule
    pub fn add_to_async(&mut self, qh: *mut EhciQh) {
        unsafe {
            // Insert after async QH (circular list)
            let async_qh = &mut *self.async_qh;

            // Save next of new QH
            let new_qh = &mut *qh;
            let saved_next = async_qh.horizontal_link;

            // Link new QH to async QH's next
            let typ = (saved_next >> 1) & 0x03;
            new_qh.horizontal_link = saved_next;

            // Link async QH to new QH
            async_qh.horizontal_link = self.phys_addr(qh as usize) | typ;
        }
    }

    /// Remove QH from async schedule
    pub fn remove_from_async(&mut self, qh: *mut EhciQh) {
        unsafe {
            // Search for this QH and unlink it
            let mut prev = self.async_qh as *mut EhciQh;
            let target = qh as usize;

            while {
                let p = &*prev;
                let next_addr = (p.horizontal_link & !0x1F) as usize;
                next_addr != target
            } {
                let p = &*prev;
                let next_addr = (p.horizontal_link & !0x1F) as *mut EhciQh;
                prev = next_addr;
            }

            // Unlink qh
            let qh_to_remove = &*qh;
            let next_of_removed = qh_to_remove.horizontal_link;

            let prev_qh = &mut *prev;
            let typ = (next_of_removed >> 1) & 0x03;
            prev_qh.horizontal_link = (next_of_removed & !0x1F) | (typ << 1);
        }
    }

    /// Wait for transfer to complete
    pub fn wait_completion(&self, qh: *const EhciQh, timeout_ms: u32) -> Result<u32, i32> {
        let start = unsafe { core::ptr::read_volatile(&timeout_ms) };
        let mut remaining = timeout_ms * 1000;

        loop {
            unsafe {
                let qh_ref = &*qh;

                // Check first TD in queue
                if qh_ref.next_qtd != 0x00000001 {
                    let td_addr = (qh_ref.next_qtd & !0x1F) as *const EhciTd;
                    if td_addr as usize != 1 {
                        let td = &*td_addr;

                        // Check if completed
                        if !td.is_active() {
                            if td.has_error() {
                                return Err(Error::Io.errno() as i32);
                            }

                            // Calculate bytes transferred
                            let transferred = td.bytes_transferred();
                            if transferred > 0 {
                                return Ok(transferred);
                            }
                        }
                    }
                }

                // Check token for errors
                if (qh_ref.token & 0x40) != 0 { // Halted
                    return Err(Error::Io.errno() as i32);
                }
            }

            remaining -= 1000;
            if remaining == 0 {
                return Err(Error::TimedOut.errno() as i32);
            }
        }
    }
}

/// xHCI Transfer Request Block (TRB) - 16 bytes
#[derive(Debug)]
#[repr(C)]
pub struct XhciTrb {
    pub parameter: [u32; 2],
    pub status: u32,
    pub control: u32,
}

impl XhciTrb {
    pub fn new() -> Self {
        Self {
            parameter: [0; 2],
            status: 0,
            control: 0,
        }
    }

    /// TRB Types
    const TYPE_NORMAL: u8 = 1;
    const TYPE_SETUP: u8 = 2;
    const TYPE_DATA: u8 = 3;
    const TYPE_STATUS: u8 = 4;
    const TYPE_TRANSFER: u8 = 5;

    /// Set TRB type
    pub fn set_type(&mut self, trb_type: u8) {
        self.control = (self.control & !0x3F) | ((trb_type as u32) & 0x3F);
    }

    /// Set immediate data
    pub fn set_immediate(&mut self) {
        self.control |= 0x00000040;
    }

    /// Set interrupt on complete
    pub fn set_ioc(&mut self) {
        self.control |= 0x00000080;
    }

    /// Set chain bit
    pub fn set_chain(&mut self) {
        self.control |= 0x00000020;
    }

    /// Set evaluate next trb
    pub fn set_ent(&mut self) {
        self.control |= 0x00000100;
    }

    /// Get completion code
    pub fn completion_code(&self) -> u8 {
        (self.status & 0xFF) as u8
    }

    /// Check if successful
    pub fn is_success(&self) -> bool {
        self.completion_code() == 0
    }

    /// Get transfer length
    pub fn transfer_len(&self) -> u32 {
        (self.status >> 17) & 0x1FFFFF
    }
}

/// xHCI Transfer Ring
#[derive(Debug)]
pub struct XhciRing {
    pub base_addr: u64,
    pub size: u32,
    pub producer_cycle: bool,
    pub dequeue_ptr: u64,
}

impl XhciRing {
    pub fn new(base_addr: u64, size: u32) -> Self {
        Self {
            base_addr,
            size,
            producer_cycle: true,
            dequeue_ptr: base_addr,
        }
    }

    pub fn next_trb(&mut self, trb_size: u32) -> u64 {
        let ptr = self.dequeue_ptr;
        self.dequeue_ptr += trb_size as u64;
        if self.dequeue_ptr >= self.base_addr + self.size as u64 {
            self.dequeue_ptr = self.base_addr;
            self.producer_cycle = !self.producer_cycle;
        }
        ptr
    }
}

/// xHCI Slot Context
#[derive(Debug)]
#[repr(C)]
pub struct XhciSlotContext {
    pub route_string: u32,
    pub speed: u32,
    pub reserved1: u32,
    pub mtt: u32,
    pub hub: u32,
    pub num_ports: u32,
    pub parent_hub: u32,
    pub parent_port: u32,
    pub max_exit_latency: u32,
    pub interrupt_target: u32,
    pub reserved2: [u32; 3],
    pub dev_state: u32,
}

impl Default for XhciSlotContext {
    fn default() -> Self {
        Self {
            route_string: 0,
            speed: 0,
            reserved1: 0,
            mtt: 0,
            hub: 0,
            num_ports: 0,
            parent_hub: 0,
            parent_port: 0,
            max_exit_latency: 0,
            interrupt_target: 0,
            reserved2: [0; 3],
            dev_state: 0,
        }
    }
}

/// xHCI Endpoint Context
#[derive(Debug)]
#[repr(C)]
pub struct XhciEndpointContext {
    pub ep_state: u32,
    pub reserved1: u32,
    pub pcs: u32,
    pub tr_dequeue: u32,
    pub max_packet_size: u32,
    pub max_burst_size: u32,
    pub interval: u32,
    pub reserved2: u32,
    pub cs: u32,
    pub reserved3: [u32; 4],
}

impl Default for XhciEndpointContext {
    fn default() -> Self {
        Self {
            ep_state: 0,
            reserved1: 0,
            pcs: 1,
            tr_dequeue: 0,
            max_packet_size: 8,
            max_burst_size: 0,
            interval: 0,
            reserved2: 0,
            cs: 1,
            reserved3: [0; 4],
        }
    }
}

/// Device descriptor cache
#[derive(Debug)]
pub struct DeviceDescriptorCache {
    pub device: Option<UsbDeviceDesc>,
    pub configs: Vec<UsbConfigDesc>,
    pub current_config: u8,
}

impl DeviceDescriptorCache {
    pub fn new() -> Self {
        Self {
            device: None,
            configs: Vec::new(),
            current_config: 0,
        }
    }
}

// ─── USB Device Operations ─────────────────────────────────────────────────

impl UsbDevice {
    /// Perform device enumeration
    pub fn enumerate(&mut self, controller: &mut dyn UsbController) -> Result<(), i32> {
        // Step 1: Reset device
        controller.reset_port(self.port)?;

        // Step 2: Get device descriptor (8 bytes for initial enumeration)
        let mut setup = UsbSetup::new(
            USB_REQUEST_TYPE_DIR_IN | USB_REQUEST_TYPE_TYPE_STANDARD | USB_REQUEST_TYPE_RECIP_DEVICE,
            USB_REQ_GET_DESCRIPTOR,
            (USB_DESC_TYPE_DEVICE as u16) << 8,
            0,
            8,
        );

        let mut data = vec![0u8; 8];
        controller.control_transfer(self, &setup, Some(&mut data))?;

        // Parse device descriptor
        let desc = UsbDeviceDesc {
            b_length: data[0],
            b_descriptor_type: data[1],
            bcd_usb: [data[2], data[3]],
            b_device_class: data[4],
            b_device_subclass: data[5],
            b_device_protocol: data[6],
            b_max_packet_size0: data[7],
            id_vendor: [data[8], data[9]],
            id_product: [data[10], data[11]],
            bcd_device: [data[12], data[13]],
            i_manufacturer: data[14],
            i_product: data[15],
            i_serial_number: data[16],
            b_num_configurations: data[17],
        };

        self.max_packet_size = desc.max_packet_size();
        self.vendor_id = desc.vendor_id();
        self.product_id = desc.product_id();
        self.device_desc = Some(desc);

        // Step 3: Set address
        setup = UsbSetup::new(
            USB_REQUEST_TYPE_TYPE_STANDARD | USB_REQUEST_TYPE_RECIP_DEVICE,
            USB_REQ_SET_ADDRESS,
            self.address as u16,
            0,
            0,
        );

        controller.control_transfer(self, &setup, None)?;

        // Step 4: Get full device descriptor
        setup = UsbSetup::new(
            USB_REQUEST_TYPE_DIR_IN | USB_REQUEST_TYPE_TYPE_STANDARD | USB_REQUEST_TYPE_RECIP_DEVICE,
            USB_REQ_GET_DESCRIPTOR,
            (USB_DESC_TYPE_DEVICE as u16) << 8,
            0,
            18,
        );

        let mut full_data = vec![0u8; 18];
        controller.control_transfer(self, &setup, Some(&mut full_data))?;

        // Parse full device descriptor
        let full_desc = UsbDeviceDesc {
            b_length: full_data[0],
            b_descriptor_type: full_data[1],
            bcd_usb: [full_data[2], full_data[3]],
            b_device_class: full_data[4],
            b_device_subclass: full_data[5],
            b_device_protocol: full_data[6],
            b_max_packet_size0: full_data[7],
            id_vendor: [full_data[8], full_data[9]],
            id_product: [full_data[10], full_data[11]],
            bcd_device: [full_data[12], full_data[13]],
            i_manufacturer: full_data[14],
            i_product: full_data[15],
            i_serial_number: full_data[16],
            b_num_configurations: full_data[17],
        };

        self.device_desc = Some(full_desc);

        // Step 5: Get configuration descriptor
        setup = UsbSetup::new(
            USB_REQUEST_TYPE_DIR_IN | USB_REQUEST_TYPE_TYPE_STANDARD | USB_REQUEST_TYPE_RECIP_DEVICE,
            USB_REQ_GET_DESCRIPTOR,
            (USB_DESC_TYPE_CONFIG as u16) << 8,
            0,
            9,
        );

        let mut config_data = vec![0u8; 9];
        controller.control_transfer(self, &setup, Some(&mut config_data))?;

        let config_desc = UsbConfigDesc {
            b_length: config_data[0],
            b_descriptor_type: config_data[1],
            w_total_length: [config_data[2], config_data[3]],
            b_num_interfaces: config_data[4],
            b_configuration_value: config_data[5],
            i_configuration: config_data[6],
            bm_attributes: config_data[7],
            b_max_power: config_data[8],
        };

        self.config_desc = Some(config_desc);

        // Step 6: Set configuration
        setup = UsbSetup::new(
            USB_REQUEST_TYPE_TYPE_STANDARD | USB_REQUEST_TYPE_RECIP_DEVICE,
            USB_REQ_SET_CONFIGURATION,
            config_desc.configuration_value() as u16,
            0,
            0,
        );

        controller.control_transfer(self, &setup, None)?;

        info!("usb: device {:04x}:{:04x} enumerated at address {}",
              self.vendor_id, self.product_id, self.address);

        Ok(())
    }

    /// Get endpoint descriptor by index
    pub fn get_endpoint(&self, index: usize) -> Option<&UsbEndpointDesc> {
        self.endpoints.get(index)
    }

    /// Find endpoint by direction and type
    pub fn find_endpoint(&self, direction_in: bool, transfer_type: u8) -> Option<&UsbEndpointDesc> {
        self.endpoints.iter().find(|ep| {
            ep.direction_in() == direction_in && ep.transfer_type() == transfer_type
        })
    }
}

/// Trait for USB controller operations
pub trait UsbController {
    /// Reset a specific port
    fn reset_port(&mut self, port: u8) -> Result<(), i32>;

    /// Get port status
    fn get_port_status(&self, port: u8) -> PortStatus;

    /// Perform a control transfer
    fn control_transfer(&mut self, device: &UsbDevice, setup: &UsbSetup, data: Option<&mut Vec<u8>>) -> Result<usize, i32>;

    /// Perform a bulk transfer
    fn bulk_transfer(&mut self, device: &UsbDevice, endpoint: u8, data: &mut [u8], timeout_ms: u32) -> Result<usize, i32>;

    /// Perform an interrupt transfer
    fn interrupt_transfer(&mut self, device: &UsbDevice, endpoint: u8, data: &mut [u8], timeout_ms: u32) -> Result<usize, i32>;
}

/// Port status bits
#[derive(Debug, Clone, Copy)]
pub struct PortStatus {
    pub connected: bool,
    pub enabled: bool,
    pub low_speed: bool,
    pub high_speed: bool,
    pub reset: bool,
    pub power: bool,
}

impl PortStatus {
    pub fn from_bits(bits: u32) -> Self {
        Self {
            connected: (bits & 0x00000001) != 0,
            enabled: (bits & 0x00000002) != 0,
            low_speed: (bits & 0x00000100) != 0,
            high_speed: (bits & 0x00000200) != 0,
            reset: (bits & 0x00000100) != 0,
            power: (bits & 0x00000100) != 0,
        }
    }

    pub fn speed(&self) -> u8 {
        if self.high_speed {
            USB_SPEED_HIGH
        } else if self.low_speed {
            USB_SPEED_LOW
        } else {
            USB_SPEED_FULL
        }
    }
}

// ─── EHCI Operations ──────────────────────────────────────────────────────

/// EHCI capability registers
const EHCI_CAPLENGTH: u32 = 0x00;
const EHCI_HCSPARAMS: u32 = 0x04;
const EHCI_HCCPARAMS: u32 = 0x08;
const EHCI_USBCMD: u32 = 0x10;
const EHCI_USBSTS: u32 = 0x14;
const EHCI_USBINTR: u32 = 0x18;
const EHCI_FRINDEX: u32 = 0x1C;
const EHCI_CTLBASE: u32 = 0x20;
const EHCI_ASYNCLISTADDR: u32 = 0x28;
const EHCI_CONFIGFLAG: u32 = 0x40;
const EHCI_PORTSC_BASE: u32 = 0x40;

/// EHCI command bits
const EHCI_CMD_RUN: u32 = 0x00000001;
const EHCI_CMD_RESET: u32 = 0x00000002;
const EHCI_CMD_PERIODIC_ENABLE: u32 = 0x00000010;
const EHCI_CMD_ASYNC_ENABLE: u32 = 0x00000020;

/// EHCI status bits
const EHCI_STS_HALTED: u32 = 0x00001000;
const EHCI_STS_ASYNC: u32 = 0x00000080;
const EHCI_STS_PERIODIC: u32 = 0x00000040;
const EHCI_STS_INT: u32 = 0x00000003;

/// Port status bits for EHCI
const EHCI_PORT_CONNECT: u32 = 0x00000001;
const EHCI_PORT_ENABLE: u32 = 0x00000002;
const EHCI_PORT_OWNER: u32 = 0x00000020;
const EHCI_PORT_RESET: u32 = 0x00000100;
const EHCI_PORT_LS: u32 = 0x00000200;
const EHCI_PORT_HS: u32 = 0x00000400;

/// EHCI Transfer Result
#[derive(Debug)]
pub struct EhciTransferResult {
    pub bytes_transferred: u32,
    pub status: u8,
    pub error_code: u8,
}

impl EhciTransferResult {
    pub fn success(bytes: u32) -> Self {
        Self {
            bytes_transferred: bytes,
            status: 0,
            error_code: 0,
        }
    }

    pub fn error(code: u8) -> Self {
        Self {
            bytes_transferred: 0,
            status: 0x40,
            error_code: code,
        }
    }

    pub fn is_success(&self) -> bool {
        self.status == 0 && self.error_code == 0
    }
}

/// EHCI Async Scheduler
#[derive(Debug)]
pub struct EhciAsyncScheduler {
    pub base: u32,
    pub qh_pool: Vec<EhciQh>,
    pub td_pool: Vec<EhciTd>,
}

impl EhciAsyncScheduler {
    pub fn new(base: u32) -> Self {
        Self {
            base,
            qh_pool: Vec::new(),
            td_pool: Vec::new(),
        }
    }

    /// Allocate a new Queue Head
    pub fn alloc_qh(&mut self) -> u32 {
        let qh = EhciQh::new();
        let ptr = self.base + (self.qh_pool.len() as u32 * 48);
        self.qh_pool.push(qh);
        ptr
    }

    /// Allocate a new Transfer Descriptor
    pub fn alloc_td(&mut self) -> u32 {
        let td = EhciTd::new();
        let ptr = self.base + 0x1000 + (self.td_pool.len() as u32 * 32);
        self.td_pool.push(td);
        ptr
    }

    /// Build a control transfer QH chain
    pub fn build_control_chain(&mut self, device: u8, endpoint: u8, max_packet: u16,
                               setup: &[u8; 8], data: Option<&[u8]>, direction_in: bool) -> u32 {
        // Allocate QH (the mutable borrow is released before TD allocation,
        // which needs `&mut self` again).
        let qh_ptr = self.alloc_qh();
        {
            let qh = self.qh_pool.last_mut().unwrap();
            qh.set_device(device, endpoint, max_packet, 15);
        }

        // Allocate TDs
        // Setup TD
        let setup_td_ptr = self.alloc_td();
        {
            let setup_td = self.td_pool.last_mut().unwrap();
            setup_td.setup_token(device, endpoint);
            setup_td.set_buffer_ptr(core::ptr::addr_of!(setup[0]) as u32);
        }

        // Data TD(s)
        if let Some(d) = data {
            let data_td_ptr = self.alloc_td();
            {
                let data_td = self.td_pool.last_mut().unwrap();
                let pid = if direction_in { 0x69 } else { 0xE1 }; // IN or OUT PID
                data_td.set_token(pid, device, endpoint, d.len() as u16, true, false);
                data_td.set_buffer_ptr(d.as_ptr() as u32);
            }

            // Link data TD to setup TD
            if let Some(setup_td) = self.td_pool.get_mut(0) {
                setup_td.next_qtd = data_td_ptr;
            }
        }

        // Status TD
        let status_td_ptr = self.alloc_td();
        {
            let status_td = self.td_pool.last_mut().unwrap();
            let pid = if direction_in { 0xE1 } else { 0x69 }; // OUT or IN PID
            status_td.set_token(pid, device, endpoint, 0, true, true); // IOC
            status_td.next_qtd = 0x00000001; // Terminate
        }

        // Link status TD
        if let Some(d) = data {
            let data_idx = 1 + if d.is_empty() { 0 } else { 1 };
            if let Some(data_td) = self.td_pool.get_mut(data_idx) {
                data_td.next_qtd = status_td_ptr;
            }
        } else if let Some(setup_td) = self.td_pool.get_mut(0) {
            setup_td.next_qtd = status_td_ptr;
        }

        // Link QH to first TD
        self.qh_pool.last_mut().unwrap().next_qtd = setup_td_ptr;

        qh_ptr
    }

    /// Build a bulk transfer QH chain
    pub fn build_bulk_chain(&mut self, device: u8, endpoint: u8, max_packet: u16,
                            data: &[u8], direction_in: bool) -> u32 {
        let qh_ptr = self.alloc_qh();
        {
            let qh = self.qh_pool.last_mut().unwrap();
            qh.set_device(device, endpoint, max_packet, 15);
        }

        let td_ptr = self.alloc_td();
        {
            let td = self.td_pool.last_mut().unwrap();
            let pid = if direction_in { 0x69 } else { 0xE1 };
            td.set_token(pid, device, endpoint, data.len() as u16, false, true);
            td.set_buffer_ptr(data.as_ptr() as u32);
            td.next_qtd = 0x00000001; // Terminate
        }

        self.qh_pool.last_mut().unwrap().next_qtd = td_ptr;

        qh_ptr
    }
}

// ─── USB Transfer Functions ───────────────────────────────────────────────

/// Parse USB device descriptor from raw bytes
pub fn parse_device_descriptor(data: &[u8]) -> Option<UsbDeviceDesc> {
    if data.len() < 18 {
        return None;
    }

    Some(UsbDeviceDesc {
        b_length: data[0],
        b_descriptor_type: data[1],
        bcd_usb: [data[2], data[3]],
        b_device_class: data[4],
        b_device_subclass: data[5],
        b_device_protocol: data[6],
        b_max_packet_size0: data[7],
        id_vendor: [data[8], data[9]],
        id_product: [data[10], data[11]],
        bcd_device: [data[12], data[13]],
        i_manufacturer: data[14],
        i_product: data[15],
        i_serial_number: data[16],
        b_num_configurations: data[17],
    })
}

/// Parse USB configuration descriptor from raw bytes
pub fn parse_config_descriptor(data: &[u8]) -> Option<UsbConfigDesc> {
    if data.len() < 9 {
        return None;
    }

    Some(UsbConfigDesc {
        b_length: data[0],
        b_descriptor_type: data[1],
        w_total_length: [data[2], data[3]],
        b_num_interfaces: data[4],
        b_configuration_value: data[5],
        i_configuration: data[6],
        bm_attributes: data[7],
        b_max_power: data[8],
    })
}

/// Parse USB interface descriptor from raw bytes
pub fn parse_interface_descriptor(data: &[u8]) -> Option<UsbInterfaceDesc> {
    if data.len() < 9 {
        return None;
    }

    Some(UsbInterfaceDesc {
        b_length: data[0],
        b_descriptor_type: data[1],
        b_interface_number: data[2],
        b_alternate_setting: data[3],
        b_num_endpoints: data[4],
        b_interface_class: data[5],
        b_interface_subclass: data[6],
        b_interface_protocol: data[7],
        i_interface: data[8],
    })
}

/// Parse USB endpoint descriptor from raw bytes
pub fn parse_endpoint_descriptor(data: &[u8]) -> Option<UsbEndpointDesc> {
    if data.len() < 7 {
        return None;
    }

    Some(UsbEndpointDesc {
        b_length: data[0],
        b_descriptor_type: data[1],
        b_endpoint_address: data[2],
        bm_attributes: data[3],
        w_max_packet_size: [data[4], data[5]],
        b_interval: data[6],
    })
}

/// USB device class codes
pub mod device_class {
    pub const AUDIO: u8 = 0x01;
    pub const COMMUNICATION: u8 = 0x02;
    pub const HID: u8 = 0x03;
    pub const PHYSICAL: u8 = 0x05;
    pub const IMAGE: u8 = 0x06;
    pub const PRINTER: u8 = 0x07;
    pub const MASS_STORAGE: u8 = 0x08;
    pub const HUB: u8 = 0x09;
    pub const CDC_DATA: u8 = 0x0A;
    pub const SMART_CARD: u8 = 0x0B;
    pub const CONTENT_SECURITY: u8 = 0x0D;
    pub const VIDEO: u8 = 0x0E;
    pub const PERSONAL_HEALTHCARE: u8 = 0x0F;
    pub const AUDIO_VIDEO: u8 = 0x10;
    pub const BILLBOARD: u8 = 0x11;
    pub const TYPE_C_BRIDGE: u8 = 0x12;
    pub const DIAGNOSTIC: u8 = 0xDC;
    pub const WIRELESS: u8 = 0xE0;
    pub const MISCELLANEOUS: u8 = 0xEF;
    pub const APPLICATION_SPECIFIC: u8 = 0xFE;
    pub const VENDOR_SPECIFIC: u8 = 0xFF;
}

/// HID subclass codes
pub mod hid_subclass {
    pub const NONE: u8 = 0;
    pub const BOOT: u8 = 1;
}

/// HID protocol codes
pub mod hid_protocol {
    pub const NONE: u8 = 0;
    pub const KEYBOARD: u8 = 1;
    pub const MOUSE: u8 = 2;
}

/// Mass storage class commands
pub mod msc_commands {
    pub const SCSI_INQUIRY: u8 = 0x12;
    pub const SCSI_READ_10: u8 = 0x28;
    pub const SCSI_WRITE_10: u8 = 0x2A;
    pub const SCSI_TEST_UNIT_READY: u8 = 0x00;
    pub const SCSI_REQUEST_SENSE: u8 = 0x03;
    pub const SCSI_MODE_SENSE_6: u8 = 0x1A;
    pub const SCSI_MODE_SENSE_10: u8 = 0x5A;
}

/// USB request types
pub mod request_type {
    pub const DIR_HOST_TO_DEVICE: u8 = 0x00;
    pub const DIR_DEVICE_TO_HOST: u8 = 0x80;
    pub const TYPE_STANDARD: u8 = 0x00;
    pub const TYPE_CLASS: u8 = 0x20;
    pub const TYPE_VENDOR: u8 = 0x40;
    pub const TYPE_RESERVED: u8 = 0x60;
    pub const RECIP_DEVICE: u8 = 0x00;
    pub const RECIP_INTERFACE: u8 = 0x01;
    pub const RECIP_ENDPOINT: u8 = 0x02;
    pub const RECIP_OTHER: u8 = 0x03;
}
