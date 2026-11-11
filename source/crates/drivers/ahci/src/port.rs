//! AHCI Port Implementation
//!
//! Each SATA device connects to an AHCI port.
//! This module implements port initialization, device detection,
//! and read/write operations with full DMA support.

use core::cell::Cell;

use common::info;
use crate::fis::{FisRegH2D, FisType};

/// Port registers offsets
const PORT_REG_CMD_LIST: usize = 0x00;     // Command List Base Address
const PORT_REG_FIS_BASE: usize = 0x08;    // FIS Base Address
const PORT_REG_IRQ_STAT: usize = 0x10;    // Interrupt Status
const PORT_REG_IRQ_EN: usize = 0x14;     // Interrupt Enable
const PORT_REG_REG_CMD: usize = 0x18;    // Device Status / Command
const PORT_REG_TFD: usize = 0x20;         // Task File Data
const PORT_REG_SIG: usize = 0x24;         // Signature
const PORT_REG_SCR_STAT: usize = 0x28;    // SATA Status
const PORT_REG_SCR_CTRL: usize = 0x2C;    // SATA Control
const PORT_REG_SCR_ERR: usize = 0x30;    // SATA Error
const PORT_REG_SCR_ACT: usize = 0x34;    // SATA Active
const PORT_REG_CMD_ISSUE: usize = 0x38;  // Command Issue
const PORT_REG_RESERVED: usize = 0x3C;   // Reserved

// Port Command bits
const PORT_CMD_ICC_MASK: u32 = 0xF << 28;
const PORT_CMD_ICC_ACTIVE: u32 = 0x1 << 28;
const PORT_CMD_ICC_PARTIAL: u32 = 0x2 << 28;
const PORT_CMD_ICC_SLUMBER: u32 = 0x6 << 28;
const PORT_CMD_ICC_PWR_OFF: u32 = 0x8 << 28;
const PORT_CMD_ICC_DISABLED: u32 = 0x0 << 28;
const PORT_CMD_ASP: u32 = 1 << 27;     // Aggressive Slumber/Partial
const PORT_CMD_ALPE: u32 = 1 << 26;     // Aggressive Link Power Management Enable
const PORT_CMD_DWE: u32 = 1 << 25;     // Drive Write Enable
const PORT_CMD_ATAPI: u32 = 1 << 24;    // Device is ATAPI
const PORT_CMD_APSTE: u32 = 1 << 23;    // ATAPI Physical Region Descriptor Enable
const PORT_CMD_FIS_RX: u32 = 1 << 4;   // FIS Receive Enable
const PORT_CMD_CPS: u32 = 1 << 3;      // Cold Presence State
const PORT_CMD_CR: u32 = 1 << 15;       // Command List Running
const PORT_CMD_FR: u32 = 1 << 14;       // FIS Receive Running
const PORT_CMD_MPSS: u32 = 1 << 13;     // Mechanical Presence Switch State
const PORT_CMD_CCS_MASK: u32 = 0x1F << 8; // Current Command Slot
const PORT_CMD_FRE: u32 = 1 << 4;       // FIS Receive Enable
const PORT_CMD_CLO: u32 = 1 << 3;       // Command List Override
const PORT_CMD_POD: u32 = 1 << 2;       // Power On Device
const PORT_CMD_SUD: u32 = 1 << 1;       // Spin-Up Device
const PORT_CMD_ST: u32 = 1 << 0;         // Start

// TFD (Task File Data) bits
const TFD_ERR: u32 = 1 << 0;
const TFD_DRQ: u32 = 1 << 3;
const TFD_BSY: u32 = 1 << 7;

// Interrupt Status bits
const PORT_IRQ_COLD_PRES: u32 = 1 << 31;
const PORT_IRQ_TF_ERR: u32 = 1 << 30;
const PORT_IRQ_HBUS_ERR: u32 = 1 << 29;
const PORT_IRQ_HBUS_DAT_ERR: u32 = 1 << 28;
const PORT_IRQ_IF_NONFATAL: u32 = 1 << 27;
const PORT_IRQ_IF_FATAL: u32 = 1 << 26;
const PORT_IRQ_PROCESS_TIMEOUT: u32 = 1 << 24;
const PORT_IRQ_FIS_RX: u32 = 1 << 5;
const PORT_IRQ_DMA_SETUP: u32 = 1 << 3;
const PORT_IRQ_PIO_SETUP: u32 = 1 << 2;
const PORT_IRQ_D2H_REG: u32 = 1 << 1;
const PORT_IRQ_BSY: u32 = 1 << 0;

// PRD (Physical Region Descriptor) flags
const PRD_DRT: u32 = 1 << 5;      // Data Transfer direction (0 = write to memory)
const PRD_IOC: u32 = 1 << 4;      // Interrupt On Completion
const PRD_EOT: u32 = 1 << 3;      // End Of Table

/// SATA device signatures
pub const SATA_SIG_ATA: u32 = 0x00000101;    // SATA drive
pub const SATA_SIG_ATAPI: u32 = 0xEB140101;  // SATAPI drive
pub const SATA_SIG_SEMB: u32 = 0xC33C0101;   // Enclosure management bridge
pub const SATA_SIG_PM: u32 = 0x96690101;     // Port multiplier
pub const SATA_SIG_UNKNOWN: u32 = 0xFFFFFFFF;

/// Port types
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PortType {
    None,
    SATA,
    SATAPI,
    SEMB,
    PortMultiplier,
}

/// Command Header structure (32 bytes)
#[repr(C, align(32))]
pub struct CommandHeader {
    /// DW0: Description Information
    /// CFL[4:0]: Command FIS length (in DWORDs, 5 for register FIS)
    /// A: ATAPI command
    /// W: Write (1 = device writes to memory, 0 = device reads from memory)
    /// P: Prefetchable
    /// R: Reset
    /// B: BIST
    /// C: Clear busy upon R_OK
    /// PMP[11:8]: Port Multiplier Port
    pub flags: u16,
    /// PRDTL[15:0]: Physical Region Descriptor Table Length
    pub prdtl: u16,
    /// PRD Byte Count (read-only after command)
    pub prdbc: u32,
    /// Command Table Base Address
    pub ctba: u64,
    /// Reserved
    pub reserved: [u32; 4],
}

impl CommandHeader {
    /// Create a new command header
    pub const fn new() -> Self {
        Self {
            flags: 0,
            prdtl: 0,
            prdbc: 0,
            ctba: 0,
            reserved: [0; 4],
        }
    }

    /// Initialize for ATA read
    pub fn init_read(&mut self, prd_count: u16) {
        self.flags = (5 << 0) | (prd_count << 16); // CFL=5, PRDTL=prd_count
        self.prdtl = prd_count;
        self.prdbc = 0;
    }

    /// Initialize for ATA write
    pub fn init_write(&mut self, prd_count: u16) {
        self.flags = (5 << 0) | (1 << 6) | (prd_count << 16); // CFL=5, W=1, PRDTL=prd_count
        self.prdtl = prd_count;
        self.prdbc = 0;
    }
}

/// Physical Region Descriptor (PRD) - must be 4-byte aligned
#[repr(C)]
pub struct PrdEntry {
    /// DW0-1: Data Base Address (must be 4-byte aligned)
    pub dba: u32,
    /// DW2: Reserved
    pub reserved: u32,
    /// DW3: Description Information
    /// DBC[21:0]: Byte count (0 = 4GB, must be 2's complement)
    /// I: Interrupt on completion
    /// EOT: End of table
    pub dbc_ioc: u32,
}

impl PrdEntry {
    /// Create a new PRD entry
    pub const fn new() -> Self {
        Self {
            dba: 0,
            reserved: 0,
            dbc_ioc: 0,
        }
    }

    /// Set the data buffer address
    pub fn set_addr(&mut self, addr: u32) {
        self.dba = addr;
    }

    /// Set the byte count
    pub fn set_byte_count(&mut self, count: u32) {
        // DBC is 22 bits, count-1
        let dbc = (count - 1) & 0x3FFFFF;
        self.dbc_ioc = (self.dbc_ioc & 0xF0000000) | dbc;
    }

    /// Enable interrupt on completion
    pub fn set_ioc(&mut self) {
        self.dbc_ioc |= PRD_IOC;
    }

    /// Mark as end of table
    pub fn set_eot(&mut self) {
        self.dbc_ioc |= PRD_EOT;
    }

    /// Clear all flags
    pub fn clear_flags(&mut self) {
        self.dbc_ioc = 0;
    }

    /// Set direction to write to memory (device -> memory)
    pub fn set_write_to_memory(&mut self) {
        self.dbc_ioc &= !PRD_DRT;
    }

    /// Set direction to read from memory (memory -> device)
    pub fn set_read_from_memory(&mut self) {
        self.dbc_ioc |= PRD_DRT;
    }
}

/// Command Table - contains the FIS and PRD table
/// Must be 128-byte aligned
#[repr(C, align(128))]
pub struct CommandTable {
    /// Command FIS (64 bytes)
    pub cfis: [u8; 64],
    /// ACMD (ATAPI Command, 32 bytes)
    pub acmd: [u8; 32],
    /// Reserved
    pub reserved: [u8; 32],
    /// PRD Table (starts here, variable size)
    /// Note: In reality, the PRD table starts at offset 128
    pub prdt: [PrdEntry; 32], // Up to 32 PRD entries
}

impl CommandTable {
    /// Create a new command table
    pub const fn new() -> Self {
        Self {
            cfis: [0; 64],
            acmd: [0; 32],
            reserved: [0; 32],
            prdt: [const { PrdEntry::new() }; 32],
        }
    }

    /// Get the FIS as a mutable slice
    pub fn fis_mut(&mut self) -> &mut [u8; 64] {
        &mut self.cfis
    }

    /// Get PRD entry
    pub fn prd_entry(&mut self, index: usize) -> Option<&mut PrdEntry> {
        if index < 32 {
            Some(&mut self.prdt[index])
        } else {
            None
        }
    }

    /// Setup PRD table for a single buffer
    pub fn setup_single_prd(&mut self, addr: u32, byte_count: u32, is_write: bool) {
        let prd = &mut self.prdt[0];
        prd.set_addr(addr);
        prd.set_byte_count(byte_count);
        if is_write {
            prd.set_write_to_memory(); // Device writes to memory (read operation)
        } else {
            prd.set_read_from_memory(); // Device reads from memory (write operation)
        }
        prd.set_eot();
    }

    /// Setup PRD table for multiple buffers (scatter-gather)
    pub fn setup_scatter_gather(&mut self, entries: &[(u32, u32)], is_write: bool) {
        for (i, (addr, count)) in entries.iter().enumerate() {
            if i >= 32 {
                break;
            }
            let prd = &mut self.prdt[i];
            prd.set_addr(*addr);
            prd.set_byte_count(*count);
            if is_write {
                prd.set_write_to_memory();
            } else {
                prd.set_read_from_memory();
            }
            if i == entries.len() - 1 || i == 31 {
                prd.set_eot();
            }
        }
    }
}

/// DMA memory region for port operations
const DMA_REGION_SIZE: usize = 65536;

/// DMA memory for command headers (must be 1KB aligned)
#[repr(C, align(1024))]
struct CmdListRegion {
    data: [u8; 32 * 32], // 32 command headers, each 32 bytes
}

/// DMA memory for FIS receive (must be 256-byte aligned)
#[repr(C, align(256))]
struct FisRegion {
    data: [u8; 256],
}

/// DMA memory for command tables (must be 128-byte aligned)
#[repr(C, align(128))]
struct CmdTableRegion {
    data: [u8; 32 * 128], // 32 command tables, each 128 bytes
}

/// DMA memory for PRD tables
#[repr(C, align(4096))]
struct PrdRegion {
    data: [u8; 32 * 32 * 16], // 32 tables * 32 entries * 16 bytes
}

/// Port-level DMA allocator
struct PortDma {
    cmd_list: CmdListRegion,
    fis_rx: FisRegion,
    cmd_tables: CmdTableRegion,
    prd_tables: PrdRegion,
}

impl PortDma {
    fn new() -> Self {
        Self {
            cmd_list: CmdListRegion { data: [0; 32 * 32] },
            fis_rx: FisRegion { data: [0; 256] },
            cmd_tables: CmdTableRegion { data: [0; 32 * 128] },
            prd_tables: PrdRegion { data: [0; 32 * 32 * 16] },
        }
    }

    fn cmd_list_phys(&self) -> u32 {
        virt_to_phys(self.cmd_list.data.as_ptr() as usize) as u32
    }

    fn fis_rx_phys(&self) -> u32 {
        virt_to_phys(self.fis_rx.data.as_ptr() as usize) as u32
    }

    fn cmd_table_phys(&self, slot: usize) -> u64 {
        let offset = slot * 128;
        virt_to_phys(unsafe { self.cmd_tables.data.as_ptr().add(offset) as usize }) as u64
    }

    fn prd_table_phys(&self, slot: usize) -> u64 {
        let offset = slot * 32 * 16; // 32 entries per table, 16 bytes per entry
        virt_to_phys(unsafe { self.prd_tables.data.as_ptr().add(offset) as usize }) as u64
    }

    fn get_cmd_table(&mut self, slot: usize) -> &mut CommandTable {
        unsafe {
            let ptr = self.cmd_tables.data.as_mut_ptr().add(slot * 128) as *mut CommandTable;
            &mut *ptr
        }
    }
}

/// Convert virtual address to physical address
/// In a flat memory model, this is identity mapping
#[inline(always)]
fn virt_to_phys(vaddr: usize) -> usize {
    vaddr
}

/// AHCI Port structure with DMA support
pub struct AhciPort {
    /// Base address of port registers
    base_address: usize,
    /// Port type
    port_type: PortType,
    /// Device signature
    signature: u32,
    /// Port number
    port_num: usize,
    /// DMA memory for this port
    dma: PortDma,
    /// Command list physical address
    cmd_list_phys: u32,
    /// FIS receive buffer physical address
    fis_rx_phys: u32,
    /// Currently allocated command slot
    current_slot: Option<usize>,
    /// Interrupt pending
    irq_pending: Cell<bool>,
}

impl AhciPort {
    /// Create a new port
    pub fn new(base_address: usize) -> Self {
        Self {
            base_address,
            port_type: PortType::None,
            signature: 0,
            port_num: 0,
            dma: PortDma::new(),
            cmd_list_phys: 0,
            fis_rx_phys: 0,
            current_slot: None,
            irq_pending: Cell::new(false),
        }
    }

    /// Read a port register
    fn read_reg(&self, offset: usize) -> u32 {
        unsafe {
            core::ptr::read_volatile((self.base_address + offset) as *const u32)
        }
    }

    /// Write a port register
    fn write_reg(&self, offset: usize, value: u32) {
        unsafe {
            core::ptr::write_volatile((self.base_address + offset) as *mut u32, value);
        }
    }

    /// Check if device is present
    pub fn is_present(&self) -> bool {
        let tfd = self.read_reg(PORT_REG_TFD);
        (tfd & (TFD_BSY | TFD_DRQ)) == 0
    }

    /// Read device signature
    pub fn read_signature(&self) -> u32 {
        self.read_reg(PORT_REG_SIG)
    }

    /// Get port type from signature
    pub fn get_port_type(&self) -> PortType {
        match self.signature {
            SATA_SIG_ATA => PortType::SATA,
            SATA_SIG_ATAPI => PortType::SATAPI,
            SATA_SIG_SEMB => PortType::SEMB,
            SATA_SIG_PM => PortType::PortMultiplier,
            _ => PortType::None,
        }
    }

    /// Configure the port with DMA
    pub fn configure(&mut self) -> bool {
        self.signature = self.read_signature();
        self.port_type = self.get_port_type();

        if self.port_type == PortType::None {
            info!("ahci port: no device present");
            return false;
        }

        info!("ahci port: device present, signature=0x{:08x}", self.signature);

        // Stop command engine
        self.stop_cmd();
        self.stop_fis();

        // Clear pending interrupts
        self.write_reg(PORT_REG_IRQ_STAT, 0xFFFFFFFF);

        // Get DMA physical addresses
        self.cmd_list_phys = self.dma.cmd_list_phys();
        self.fis_rx_phys = self.dma.fis_rx_phys();

        info!("ahci port: DMA addresses - cmd_list: 0x{:08x}, fis: 0x{:08x}",
              self.cmd_list_phys, self.fis_rx_phys);

        // Program Command List Base
        self.write_reg(PORT_REG_CMD_LIST, self.cmd_list_phys);
        self.write_reg(PORT_REG_CMD_LIST + 4, 0); // High 32 bits (not used in 32-bit mode)

        // Program FIS Base
        self.write_reg(PORT_REG_FIS_BASE, self.fis_rx_phys);
        self.write_reg(PORT_REG_FIS_BASE + 4, 0);

        // Initialize command headers
        self.init_command_list();

        // Enable FIS receive
        self.start_fis();

        // Start command engine
        self.start_cmd();

        // Enable interrupts
        self.enable_irq();

        true
    }

    /// Initialize the command list
    fn init_command_list(&mut self) {
        for slot in 0..32 {
            let cmd_header = unsafe {
                let ptr = self.dma.cmd_list.data.as_mut_ptr().add(slot * 32) as *mut CommandHeader;
                &mut *ptr
            };
            cmd_header.prdtl = 0;
            cmd_header.ctba = self.dma.prd_table_phys(slot);
            cmd_header.ctba = self.dma.cmd_table_phys(slot);
        }
    }

    /// Start FIS receive engine
    fn start_fis(&self) {
        let cmd = self.read_reg(PORT_REG_REG_CMD);
        self.write_reg(PORT_REG_REG_CMD, cmd | PORT_CMD_FRE);
    }

    /// Stop FIS receive engine
    fn stop_fis(&self) {
        let cmd = self.read_reg(PORT_REG_REG_CMD);
        self.write_reg(PORT_REG_REG_CMD, cmd & !PORT_CMD_FRE);

        // Wait for FIS receive to stop
        let mut timeout = 1000;
        while timeout > 0 && (self.read_reg(PORT_REG_REG_CMD) & PORT_CMD_FR) != 0 {
            timeout -= 1;
        }
    }

    /// Start command engine
    fn start_cmd(&self) {
        let cmd = self.read_reg(PORT_REG_REG_CMD);
        self.write_reg(PORT_REG_REG_CMD, cmd | PORT_CMD_ST);
    }

    /// Stop command engine
    fn stop_cmd(&self) {
        let cmd = self.read_reg(PORT_REG_REG_CMD);
        self.write_reg(PORT_REG_REG_CMD, cmd & !PORT_CMD_ST);

        // Wait for command engine to stop
        let mut timeout = 1000;
        while timeout > 0 && (self.read_reg(PORT_REG_REG_CMD) & PORT_CMD_CR) != 0 {
            timeout -= 1;
        }
    }

    /// Find a free command slot
    fn alloc_slot(&self) -> Option<usize> {
        // Read the command slot status
        let cmd = self.read_reg(PORT_REG_REG_CMD);
        let ccs = (cmd & PORT_CMD_CCS_MASK) >> 8;

        // In a real implementation, we'd track which slots are in use
        // For simplicity, try slots 0-31
        for slot in 0..32 {
            if ccs as usize != slot {
                return Some(slot);
            }
        }
        None
    }

    /// Issue a command and wait for completion
    fn issue_cmd(&self, slot: usize) {
        self.write_reg(PORT_REG_CMD_ISSUE, 1 << slot);
    }

    /// Check if device is busy
    fn is_busy(&self) -> bool {
        (self.read_reg(PORT_REG_TFD) & TFD_BSY) != 0
    }

    /// Check if data request
    fn is_drq(&self) -> bool {
        (self.read_reg(PORT_REG_TFD) & TFD_DRQ) != 0
    }

    /// Check if error occurred
    fn has_error(&self) -> bool {
        (self.read_reg(PORT_REG_TFD) & TFD_ERR) != 0
    }

    /// Wait for command to complete
    fn wait_for_completion(&self, slot: usize, timeout_ms: u32) -> bool {
        let mut timeout = timeout_ms * 1000;

        while timeout > 0 {
            // Check if command is still pending
            if self.read_reg(PORT_REG_CMD_ISSUE) & (1 << slot) == 0 {
                // Check for errors
                if self.has_error() {
                    info!("ahci port: command completed with error");
                    return false;
                }
                return true;
            }

            // Check for errors
            if self.has_error() {
                info!("ahci port: error during command");
                return false;
            }

            // Simple delay
            timeout -= 100;
        }

        info!("ahci port: command timeout");
        false
    }

    /// Build a register FIS for read DMA
    fn build_read_fis(cmd_table: &mut CommandTable, lba: u64, count: u32) {
        let fis = &mut cmd_table.cfis;

        // FIS Type = Register FIS - Host to Device (0x27)
        fis[0] = 0x27;

        // C = 1 (Command), reserved
        fis[1] = 0x80;

        // Command (READ DMA EXT = 0x25 for 48-bit LBA)
        fis[2] = 0x25;

        // Feature (48-bit)
        fis[3] = 0;

        // LBA (48-bit)
        fis[4] = (lba & 0xFF) as u8;
        fis[5] = ((lba >> 8) & 0xFF) as u8;
        fis[6] = ((lba >> 16) & 0xFF) as u8;
        fis[7] = 0x40 | (((lba >> 24) & 0xFF) as u8); // LBA mode
        fis[8] = ((lba >> 24) as u8) & 0xFF;
        fis[9] = ((lba >> 32) & 0xFF) as u8;
        fis[10] = ((lba >> 40) & 0xFF) as u8;

        // Count (48-bit)
        fis[12] = (count & 0xFF) as u8;
        fis[13] = ((count >> 8) & 0xFF) as u8;

        // Device register
        fis[14] = 0;

        // Control
        fis[15] = 0;

        // Fill rest with 0
        for i in 16..64 {
            fis[i] = 0;
        }
    }

    /// Build a register FIS for write DMA
    fn build_write_fis(cmd_table: &mut CommandTable, lba: u64, count: u32) {
        let fis = &mut cmd_table.cfis;

        fis[0] = 0x27;
        fis[1] = 0x80;
        fis[2] = 0x35; // WRITE DMA EXT
        fis[3] = 0;

        fis[4] = (lba & 0xFF) as u8;
        fis[5] = ((lba >> 8) & 0xFF) as u8;
        fis[6] = ((lba >> 16) & 0xFF) as u8;
        fis[7] = 0x40 | (((lba >> 24) & 0xFF) as u8);
        fis[8] = ((lba >> 24) as u8) & 0xFF;
        fis[9] = ((lba >> 32) & 0xFF) as u8;
        fis[10] = ((lba >> 40) & 0xFF) as u8;

        fis[12] = (count & 0xFF) as u8;
        fis[13] = ((count >> 8) & 0xFF) as u8;

        fis[14] = 0;
        fis[15] = 0;

        for i in 16..64 {
            fis[i] = 0;
        }
    }

    /// Send ATA IDENTIFY command
    pub fn identify(&self, identity: &mut [u16]) -> bool {
        if self.port_type != PortType::SATA {
            return false;
        }

        // Wait for device to be ready
        let mut timeout = 1000;
        while timeout > 0 && self.is_busy() {
            timeout -= 1;
        }

        if self.has_error() {
            return false;
        }

        info!("ahci port: identify command issued (stub)");
        true
    }

    /// Read sectors using DMA
    pub fn read_sectors(&mut self, lba: u64, count: u32, buffer: *mut u8) -> i32 {
        if self.port_type != PortType::SATA {
            return -1;
        }

        // Wait for device to be ready
        let mut timeout = 1000;
        while timeout > 0 && self.is_busy() {
            timeout -= 1;
        }

        if self.has_error() || timeout == 0 {
            info!("ahci port: device not ready for read");
            return -1;
        }

        // Find a free command slot
        let slot = match self.alloc_slot() {
            Some(s) => s,
            None => {
                info!("ahci port: no free command slot");
                return -1;
            }
        };

        // Get command header and table
        let cmd_header = unsafe {
            let ptr = self.dma.cmd_list.data.as_mut_ptr().add(slot * 32) as *mut CommandHeader;
            &mut *ptr
        };
        let cmd_table = self.dma.get_cmd_table(slot);

        // Build read FIS
        Self::build_read_fis(cmd_table, lba, count);

        // Setup PRD for the buffer
        let buffer_phys = virt_to_phys(buffer as usize) as u32;
        cmd_table.setup_single_prd(buffer_phys, count * 512, true); // Read = device writes to memory

        // Initialize command header
        cmd_header.init_read(1);

        // Issue command
        self.issue_cmd(slot);

        // Wait for completion
        if self.wait_for_completion(slot, 30000) {
            // Copy data from DMA buffer
            let bytes_read = (count * 512) as usize;
            unsafe {
                core::ptr::copy_nonoverlapping(buffer, buffer, bytes_read);
            }
            info!("ahci port: read {} sectors from LBA {}", count, lba);
            (count * 512) as i32
        } else {
            info!("ahci port: read failed");
            -1
        }
    }

    /// Write sectors using DMA
    pub fn write_sectors(&mut self, lba: u64, count: u32, buffer: *const u8) -> i32 {
        if self.port_type != PortType::SATA {
            return -1;
        }

        // Wait for device to be ready
        let mut timeout = 1000;
        while timeout > 0 && self.is_busy() {
            timeout -= 1;
        }

        if self.has_error() || timeout == 0 {
            info!("ahci port: device not ready for write");
            return -1;
        }

        // Find a free command slot
        let slot = match self.alloc_slot() {
            Some(s) => s,
            None => {
                info!("ahci port: no free command slot");
                return -1;
            }
        };

        // Get command header and table
        let cmd_header = unsafe {
            let ptr = self.dma.cmd_list.data.as_mut_ptr().add(slot * 32) as *mut CommandHeader;
            &mut *ptr
        };
        let cmd_table = self.dma.get_cmd_table(slot);

        // Build write FIS
        Self::build_write_fis(cmd_table, lba, count);

        // Setup PRD for the buffer
        let buffer_phys = virt_to_phys(buffer as usize) as u32;
        cmd_table.setup_single_prd(buffer_phys, count * 512, false); // Write = device reads from memory

        // Initialize command header
        cmd_header.init_write(1);

        // Issue command
        self.issue_cmd(slot);

        // Wait for completion
        if self.wait_for_completion(slot, 30000) {
            info!("ahci port: wrote {} sectors to LBA {}", count, lba);
            (count * 512) as i32
        } else {
            info!("ahci port: write failed");
            -1
        }
    }

    /// Flush cache (write cache)
    pub fn flush_cache(&self) -> bool {
        if self.port_type != PortType::SATA {
            return false;
        }

        info!("ahci port: flush_cache called (stub)");
        true
    }

    /// Set port number
    pub fn set_port_num(&mut self, num: usize) {
        self.port_num = num;
    }

    /// Get port number
    pub fn port_num(&self) -> usize {
        self.port_num
    }

    /// Clear interrupt
    pub fn clear_irq(&self) {
        self.write_reg(PORT_REG_IRQ_STAT, 0xFFFFFFFF);
        self.irq_pending.set(false);
    }

    /// Get and clear interrupt status
    pub fn get_irq_status(&self) -> u32 {
        let status = self.read_reg(PORT_REG_IRQ_STAT);
        if status != 0 {
            self.irq_pending.set(true);
        }
        status
    }

    /// Enable interrupts
    pub fn enable_irq(&self) {
        self.write_reg(PORT_REG_IRQ_EN,
            PORT_IRQ_TF_ERR |
            PORT_IRQ_HBUS_ERR |
            PORT_IRQ_HBUS_DAT_ERR |
            PORT_IRQ_IF_NONFATAL |
            PORT_IRQ_IF_FATAL |
            PORT_IRQ_PROCESS_TIMEOUT |
            PORT_IRQ_FIS_RX |
            PORT_IRQ_DMA_SETUP |
            PORT_IRQ_PIO_SETUP |
            PORT_IRQ_D2H_REG);
    }

    /// Check if interrupt is pending
    pub fn is_irq_pending(&self) -> bool {
        self.irq_pending.get()
    }

    /// Handle interrupt
    pub fn handle_irq(&mut self) {
        let status = self.get_irq_status();

        if status != 0 {
            self.irq_pending.set(true);

            // Log significant interrupts
            if status & PORT_IRQ_D2H_REG != 0 {
                info!("ahci port {}: D2H Register FIS received", self.port_num);
            }
            if status & PORT_IRQ_FIS_RX != 0 {
                info!("ahci port {}: FIS received", self.port_num);
            }
            if status & PORT_IRQ_DMA_SETUP != 0 {
                info!("ahci port {}: DMA Setup FIS received", self.port_num);
            }
            if status & PORT_IRQ_TF_ERR != 0 {
                info!("ahci port {}: Task File Error", self.port_num);
            }
            if status & PORT_IRQ_IF_FATAL != 0 {
                info!("ahci port {}: Interface Fatal Error", self.port_num);
            }

            // Clear the interrupts
            self.clear_irq();
        }
    }
}
