//! AHCI Host Bus Adapter (HBA) Registers and Controller
//!
//! This module implements the AHCI HBA registers and initialization
//! according to the AHCI 1.0 specification.

use spin::Mutex;
use common::info;

use crate::port::AhciPort;

/// AHCI register offsets
pub const AHCI_REG_CAP: usize = 0x00;      // Host Capabilities
pub const AHCI_REG_GHC: usize = 0x04;      // Global Host Control
pub const AHCI_REG_IS: usize = 0x08;       // Interrupt Status
pub const AHCI_REG_PI: usize = 0x0C;       // Ports Implemented
pub const AHCI_REG_AHCI_VS: usize = 0x10; // AHCI Version
pub const AHCI_REG_CCC_CTL: usize = 0x14; // Command Completion Coalescing Control
pub const AHCI_REG_CCC_PORTS: usize = 0x18; // Command Completion Coalescing Ports
pub const AHCI_REG_EM_LOC: usize = 0x1C;  // Enclosure Management Location
pub const AHCI_REG_EM_CTL: usize = 0x20;  // Enclosure Management Control
pub const AHCI_REG_HHC: usize = 0x24;     // Host Handoff Control
pub const AHCI_REG_REG_TIMEOUT: usize = 0x28; // Reserved
pub const AHCI_REG_CAP2: usize = 0x29;     // Host Capabilities Extended
pub const AHCI_REG_BOHC: usize = 0x2C;     // BIOS/OS Handoff Control

// GHC (Global Host Control) bits
pub const GHC_AHCI_ENABLE: u32 = 0x80000000;
pub const GHC_INTERRUPT: u32 = 0x00000002;
pub const GHC_HBA_RESET: u32 = 0x00000001;

// CAP (Capabilities) bits
pub const CAP_S64A: u32 = 0x80000000;  // Supports 64-bit addressing
pub const CAP_SNCQ: u32 = 0x40000000;  // Supports NCQ
pub const CAP_SS: u32 = 0x20000000;     // Supports Slumber
pub const CAP_SPM: u32 = 0x10000000;    // Supports Port Multiplier
pub const CAPSAM: u32 = 0x08000000;     // Supports AHCI Mode Only
pub const CAP_SIZ: u32 = 0x04000000;    // Supports Interlock Switch
pub const CAP_SAL: u32 = 0x02000000;    // Supports Aggressive Link PM
pub const CAP_SCLO: u32 = 0x01000000;   // Supports Command List Override
pub const CAP_ISS: u32 = 0x00F00000;    // Interface Speed Support
pub const CAP_SAM: u32 = 0x00080000;    // Supports AHCI Mode Only
pub const CAP_SPM2: u32 = 0x00040000;   // Supports Port Multiplier
pub const CAP_FBSS: u32 = 0x00020000;    // FIS-based Switching Supported
pub const CAP_PMD: u32 = 0x00010000;    // PIO Multiple DRQ Block
pub const CAP_SSC: u32 = 0x00008000;     // Slumber State Capable
pub const CAP_PSC: u32 = 0x00004000;     // Partial State Capable
pub const CAP_NCS: u32 = 0x00003E00;     // Number of Command Slots
pub const CAP_CCCS: u32 = 0x00000100;    // Command Completion Coalescing Supported
pub const CAP_EMS: u32 = 0x00000080;     // Enclosure Management Supported
pub const CAP_SXS: u32 = 0x00000040;     // External SATA
pub const CAP_NP: u32 = 0x0000001F;      // Number of Ports

/// AHCI HBA Memory-mapped registers
#[repr(C)]
struct HbaRegs {
    cap: u32,         // 0x00 - Host Capabilities
    ghc: u32,         // 0x04 - Global Host Control
    is: u32,          // 0x08 - Interrupt Status
    reserved0: u32,   // 0x0C - Reserved
    pi: u32,          // 0x10 - Ports Implemented
    ahci_vs: u32,     // 0x14 - AHCI Version
    ccc_ctl: u32,     // 0x18 - Command Completion Coalescing Control
    ccc_ports: u32,   // 0x1C - Command Completion Coalescing Ports
    em_loc: u32,       // 0x20 - Enclosure Management Location
    em_ctl: u32,      // 0x24 - Enclosure Management Control
    hhc: u32,         // 0x28 - Host Handoff Control
    reserved1: u32,   // 0x2C - Reserved
    cap2: u32,        // 0x30 - Host Capabilities Extended
    bohc: u32,        // 0x34 - BIOS/OS Handoff Control
}

impl HbaRegs {
    /// Read a register
    pub fn read(&self, offset: usize) -> u32 {
        unsafe {
            core::ptr::read_volatile((self as *const _ as usize + offset) as *const u32)
        }
    }
    
    /// Write a register
    pub fn write(&self, offset: usize, value: u32) {
        unsafe {
            core::ptr::write_volatile((self as *const _ as usize + offset) as *mut u32, value);
        }
    }
    
    /// Get number of ports from CAP
    pub fn num_ports(&self) -> u32 {
        (self.cap & CAP_NP) + 1
    }
    
    /// Check if 64-bit addressing supported
    pub fn supports_64bit(&self) -> bool {
        (self.cap & CAP_S64A) != 0
    }
    
    /// Check if NCQ supported
    pub fn supports_ncq(&self) -> bool {
        (self.cap & CAP_SNCQ) != 0
    }
    
    /// Check if AHCI enabled
    pub fn is_ahci_enabled(&self) -> bool {
        (self.ghc & GHC_AHCI_ENABLE) != 0
    }
}

/// Command Header structure (32 bytes)
#[repr(C)]
struct HbaCmdHeader {
    /// DW0: Description Information
    flags: u16,        // CFL (5 bits), A (1 bit), W (1 bit), P (1 bit), R (1 bit), PM (1 bit), M (1 bit)
    prdtl: u16,        // Physical Region Descriptor Table Length
    /// DW1: PRD Byte Count
    prdbc: u32,        // PRD Byte Count
    /// DW2-3: Command Table Base Address
    ctba: u64,        // Command Table Base Address
    /// DW4-7: Reserved
    reserved: [u32; 4],
}

impl HbaCmdHeader {
    pub const fn new() -> Self {
        Self {
            flags: 0,
            prdtl: 0,
            prdbc: 0,
            ctba: 0,
            reserved: [0; 4],
        }
    }
}

/// Physical Region Descriptor (PRD)
#[repr(C)]
pub struct HbaPrd {
    /// Base address
    dba: u64,
    /// Reserved
    reserved: u32,
    /// DBAC: Description Byte Count & Interrupt On Completion
    dbc_ioc: u32,
}

impl HbaPrd {
    pub const fn new() -> Self {
        Self {
            dba: 0,
            reserved: 0,
            dbc_ioc: 0,
        }
    }
}

/// AHCI Controller structure
pub struct AhciController {
    /// Base address of HBA registers
    base_address: usize,
    /// HBA registers (memory-mapped)
    regs: &'static HbaRegs,
    /// Number of ports
    num_ports: u32,
    /// Ports array
    ports: [Option<AhciPort>; 32],
    /// Controller initialized
    initialized: bool,
    /// 64-bit addressing supported
    supports_64bit: bool,
}

impl AhciController {
    /// Create a new AHCI controller
    pub fn new(base_address: usize) -> Option<Self> {
        if base_address == 0 {
            return None;
        }
        
        Some(Self {
            base_address,
            regs: unsafe { &*(base_address as *const HbaRegs) },
            num_ports: 0,
            ports: [const { None }; 32],
            initialized: false,
            supports_64bit: false,
        })
    }
    
    /// Get base address
    pub fn base_address(&self) -> usize {
        self.base_address
    }
    
    /// Initialize the controller
    pub fn init(&mut self) -> bool {
        // Read capabilities
        self.num_ports = self.regs.num_ports();
        self.supports_64bit = self.regs.supports_64bit();
        
        info!("ahci: base=0x{:08x}, ports={}, 64bit={}", 
              self.base_address, self.num_ports, self.supports_64bit);
        
        // Check if AHCI is enabled
        if !self.regs.is_ahci_enabled() {
            info!("ahci: enabling AHCI mode");
            // Enable AHCI
            self.regs.write(AHCI_REG_GHC, self.regs.read(AHCI_REG_GHC) | GHC_AHCI_ENABLE);
            
            // Wait for AHCI to be enabled
            let mut timeout = 1000;
            while timeout > 0 && !self.regs.is_ahci_enabled() {
                timeout -= 1;
            }
            
            if !self.regs.is_ahci_enabled() {
                info!("ahci: failed to enable AHCI mode");
                return false;
            }
        }
        
        // HBA Reset
        self.reset();
        
        // Enable interrupts
        self.regs.write(AHCI_REG_GHC, self.regs.read(AHCI_REG_GHC) | GHC_INTERRUPT);
        
        self.initialized = true;
        true
    }
    
    /// Reset the controller
    pub fn reset(&mut self) -> bool {
        info!("ahci: resetting controller");
        
        // Set HBA Reset bit
        self.regs.write(AHCI_REG_GHC, self.regs.read(AHCI_REG_GHC) | GHC_HBA_RESET);
        
        // Wait for reset to complete
        let mut timeout = 1000;
        while timeout > 0 && (self.regs.read(AHCI_REG_GHC) & GHC_HBA_RESET) != 0 {
            timeout -= 1;
        }
        
        if timeout == 0 {
            info!("ahci: reset timeout");
            return false;
        }
        
        // Wait for controller to become ready
        timeout = 1000;
        while timeout > 0 && !self.regs.is_ahci_enabled() {
            timeout -= 1;
        }
        
        if timeout == 0 {
            info!("ahci: controller not ready after reset");
            return false;
        }
        
        info!("ahci: reset complete");
        true
    }
    
    /// Check if controller is initialized
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
    
    /// Get a port by index
    pub fn port(&mut self, index: usize) -> Option<&mut AhciPort> {
        if index >= 32 || index >= self.num_ports as usize {
            return None;
        }
        
        // Check if ports implemented
        let pi = self.regs.read(AHCI_REG_PI);
        if (pi & (1 << index)) == 0 {
            return None;
        }
        
        // Create port if not already done
        if self.ports[index].is_none() {
            // Calculate port base address
            // Port registers start at 0x100 and each port is 0x80 bytes
            let port_base = self.base_address + 0x100 + (index * 0x80);
            self.ports[index] = Some(AhciPort::new(port_base));
        }
        
        self.ports[index].as_mut()
    }
    
    /// Start command engine on all ports
    pub fn start(&self) {
        self.regs.write(AHCI_REG_GHC, self.regs.read(AHCI_REG_GHC) | 0x02);
    }
    
    /// Stop command engine on all ports
    pub fn stop(&self) {
        self.regs.write(AHCI_REG_GHC, self.regs.read(AHCI_REG_GHC) & !0x02);
    }
    
    /// Clear interrupt status
    pub fn clear_interrupt(&self, port: usize) {
        let mask: u32 = 1 << port;
        self.regs.write(AHCI_REG_IS, mask);
    }
    
    /// Get AHCI version
    pub fn version(&self) -> (u8, u8) {
        let vs = self.regs.read(AHCI_REG_AHCI_VS);
        let major = (vs >> 16) as u8;
        let minor = vs as u8;
        (major, minor)
    }
}

/// Global AHCI controller instance
pub static AHCI_CONTROLLER: Mutex<Option<AhciController>> = Mutex::new(None);

/// PCI configuration for AHCI
const AHCI_VENDOR_ID: u16 = 0x8086;  // Intel (placeholder)

/// PCI register offsets
const PCI_CONFIG_VENDOR: u8 = 0x00;
const PCI_CONFIG_COMMAND: u8 = 0x04;
const PCI_CONFIG_STATUS: u8 = 0x06;
const PCI_CONFIG_REVISION: u8 = 0x08;
const PCI_CONFIG_BAR5: u8 = 0x24;

/// Find and initialize AHCI controller via PCI
#[cfg(target_arch = "x86_64")]
pub fn find_and_init_ahci() {
    let mut controller = None;
    
    // PCI I/O ports
    let pci_addr = 0xCF8;
    let pci_data = 0xCFC;
    
    // Scan PCI bus for AHCI controllers
    for bus in 0..255 {
        for dev in 0..32 {
            for func in 0..8 {
                // Read vendor ID
                let id = pci_read_config(pci_addr, pci_data, bus, dev, func, 0);
                let vendor = (id & 0xFFFF) as u16;
                let device = ((id >> 16) & 0xFFFF) as u16;
                
                // Check for AHCI-capable device (class code 0x01, subclass 0x06)
                let class_code = pci_read_config(pci_addr, pci_data, bus, dev, func, 0x08);
                let subclass = ((class_code >> 16) & 0xFF) as u16;
                let prog_if = ((class_code >> 8) & 0xFF) as u16;
                
                if subclass == 0x06 && prog_if == 0x01 {
                    // Found SATA controller with AHCI support
                    info!("ahci: found AHCI controller at {:02x}:{:02x}.{:x} (id={:04x}:{:04x})",
                          bus, dev, func, vendor, device);
                    
                    // Read BAR5 (AHCI base address)
                    let bar5 = pci_read_config(pci_addr, pci_data, bus, dev, func, PCI_CONFIG_BAR5);
                    let base_address = (bar5 & !0x1F) as usize;
                    
                    if base_address != 0 && base_address != 0xFFFF_FFF0 {
                        controller = AhciController::new(base_address);
                        
                        // Enable bus mastering and memory space
                        let command = pci_read_config(pci_addr, pci_data, bus, dev, func, PCI_CONFIG_COMMAND);
                        pci_write_config(pci_addr, pci_data, bus, dev, func, PCI_CONFIG_COMMAND, 
                                        command | 0x06); // Bus Master + Memory Space
                        
                        break;
                    }
                }
                
                // Check if function exists
                if pci_read_config(pci_addr, pci_data, bus, dev, func, 0) == 0xFFFFFFFF {
                    break;
                }
            }
        }
    }
    
    // Store the controller in the global slot; callers retrieve it from
    // AHCI_CONTROLLER (a reference into the guard cannot escape).
    if let Some(c) = controller {
        AHCI_CONTROLLER.lock().replace(c);
    }
}

/// Read PCI configuration space
#[cfg(target_arch = "x86_64")]
fn pci_read_config(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    unsafe {
        // Build address
        let address = (bus as u32) << 16 |
                     ((dev as u32 & 0x1F) << 11) |
                     ((func as u32 & 0x07) << 8) |
                     ((reg as u32 & 0xFC)) |
                     0x80000000;
        
        // Write address
        core::arch::asm!(
            "outl %eax, %dx",
            in("eax") address,
            in("dx") addr_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        
        // Read data
        let data: u32;
        core::arch::asm!(
            "inl %dx, %eax",
            out("eax") data,
            in("dx") data_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        data
    }
}

/// Write PCI configuration space
#[cfg(target_arch = "x86_64")]
fn pci_write_config(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8, value: u32) {
    unsafe {
        // Build address
        let address = (bus as u32) << 16 |
                     ((dev as u32 & 0x1F) << 11) |
                     ((func as u32 & 0x07) << 8) |
                     ((reg as u32 & 0xFC)) |
                     0x80000000;
        
        // Write address
        core::arch::asm!(
            "outl %eax, %dx",
            in("eax") address,
            in("dx") addr_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        
        // Write data
        core::arch::asm!(
            "outl %eax, %dx",
            in("eax") value,
            in("dx") data_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
    }
}
