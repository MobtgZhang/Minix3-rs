//! Task State Segment (TSS) management with I/O Permission Bitmap support.
//!
//! ## Overview
//!
//! The TSS is a CPU structure used for hardware task switching (legacy) and
//! storing per-process state such as:
//! - Stack pointers for privilege level changes (IST)
//! - I/O Permission Bitmap for ioperm/iopl system calls
//! - Link field for nested task switching (legacy)
//!
//! ## I/O Permission Bitmap
//!
//! The I/O Permission Bitmap allows fine-grained control over which I/O ports
//! a process can access directly. This is used by:
//! - `ioperm()` - Set permission for a range of ports (0-65535)
//! - `iopl()` - Set the I/O privilege level for the entire port space
//!
//! The bitmap is stored at the end of the TSS. Each bit represents one port:
//! - Bit = 0: Port access allowed
//! - Bit = 1: Port access denied (generates #GP)
//!
//! ## Memory Layout
//!
//! ```text
//! TSS Structure (x86_64):
//! +------------------+
//! | Reserved (0-87)  |   <- Old TSS compatibility
//! +------------------+
//! | RSP0 (88-95)     |   <- Kernel stack for CPL 0
//! +------------------+
//! | RSP1 (96-103)    |   <- Kernel stack for CPL 1
//! +------------------+
//! | RSP2 (104-111)   |   <- Kernel stack for CPL 2
//! +------------------+
//! | Reserved (112-115)|
//! +------------------+
//! | IST1 (116-123)   |   <- Interrupt Stack Table
//! +------------------+
//! | IST2 (124-131)   |
//! +------------------+
//! | IST3 (132-139)   |
//! +------------------+
//! | IST4 (140-147)   |
//! +------------------+
//! | IST5 (148-155)   |
//! +------------------+
//! | IST6 (156-163)   |
//! +------------------+
//! | IST7 (164-171)   |
//! +------------------+
//! | Reserved (172-175)|
//! +------------------+
//! | IOMap Base (176-177) | <- Offset to I/O Permission Bitmap
//! +------------------+
//! | I/O Permission Bitmap |
//! | (178 bytes for 65536 ports) |
//! +------------------+
//! ```
//!
//! ## Usage
//!
//! ```rust
//! let mut tss = Tss::new();
//! tss.set_io_permission(0x3F8, 8, true);  // Allow COM1 ports
//! tss.check_io_permission(0x3F8);  // Returns true
//! tss.check_io_permission(0x80);   // Returns false (reserved)
//! ```



use spin::Mutex;

/// Size of I/O Permission Bitmap (65536 ports / 8 bits per byte)
pub const IO_BITMAP_SIZE: usize = 8192;

/// Total TSS size including I/O bitmap
pub const TSS_SIZE: usize = 104 + 2 + IO_BITMAP_SIZE + 1; // Header + bitmap + terminator

/// TSS descriptor in the GDT
#[repr(C, packed)]
pub struct TssDescriptor {
    /// Limit (size of TSS - 1)
    pub limit: u16,
    /// Base address (low 32 bits)
    pub base_low: u32,
    /// Base address (high 8 bits)
    pub base_high: u8,
    /// Access byte
    pub access: u8,
    /// Flags and limit (high 4 bits)
    pub flags_limit_high: u8,
}

impl TssDescriptor {
    /// Create a new TSS descriptor
    pub fn new(base: u64, limit: u16) -> Self {
        Self {
            limit,
            base_low: base as u32,
            base_high: (base >> 32) as u8,
            access: 0x89, // Present (1), DPL=0 (00), Type=9 (32-bit TSS Busy)
            flags_limit_high: (((limit as u32) >> 16) & 0xF) as u8,
        }
    }

    /// Update the base address
    pub fn set_base(&mut self, base: u64) {
        self.base_low = base as u32;
        self.base_high = (base >> 32) as u8;
    }
}

/// I/O Permission Bitmap entry
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoPermission {
    /// Port access denied
    Denied = 0,
    /// Port access allowed
    Allowed = 1,
}

/// TSS structure with I/O Permission Bitmap
#[repr(C, packed)]
pub struct Tss {
    /// Reserved (legacy task switching)
    pub reserved1: u32,
    /// RSP0 - Stack pointer for privilege level 0
    pub rsp0_low: u32,
    /// RSP1 - Stack pointer for privilege level 1
    pub rsp1_low: u32,
    /// RSP2 - Stack pointer for privilege level 2
    pub rsp2_low: u32,
    /// Reserved
    pub reserved2: u32,
    /// IST1 - Interrupt Stack Table entry 1
    pub ist1_low: u32,
    /// IST2
    pub ist2_low: u32,
    /// IST3
    pub ist3_low: u32,
    /// IST4
    pub ist4_low: u32,
    /// IST5
    pub ist5_low: u32,
    /// IST6
    pub ist6_low: u32,
    /// IST7
    pub ist7_low: u32,
    /// Reserved
    pub reserved3: u32,
    /// Reserved
    pub reserved4: u16,
    /// I/O Map Base Address offset
    pub iomap_base: u16,
    /// I/O Permission Bitmap (65536 bits = 8192 bytes)
    /// Plus 1 byte for the terminator after the bitmap
    pub io_bitmap: [u8; IO_BITMAP_SIZE + 1],
}

impl Tss {
    /// Create a new TSS with all I/O ports denied by default
    pub const fn new() -> Self {
        // I/O bitmap initialized to all 1s (access denied)
        // Plus extra byte for the terminator (must be all 1s per Intel SDM)
        let mut io_bitmap = [0xFFu8; IO_BITMAP_SIZE + 1];
        // Clear the terminator byte at the end
        io_bitmap[IO_BITMAP_SIZE] = 0xFF;

        Self {
            reserved1: 0,
            rsp0_low: 0,
            rsp1_low: 0,
            rsp2_low: 0,
            reserved2: 0,
            ist1_low: 0,
            ist2_low: 0,
            ist3_low: 0,
            ist4_low: 0,
            ist5_low: 0,
            ist6_low: 0,
            ist7_low: 0,
            reserved3: 0,
            reserved4: 0,
            iomap_base: TSS_SIZE as u16 - IO_BITMAP_SIZE as u16 - 1, // Point to start of bitmap
            io_bitmap,
        }
    }

    /// Set RSP0 (kernel stack for CPL 0)
    pub fn set_rsp0(&mut self, rsp: u64) {
        self.rsp0_low = rsp as u32;
        // In x86_64, RSP is 64-bit, but we store the low 32 bits
        // The high 32 bits would be in the GDT/descriptor
    }

    /// Get RSP0
    pub fn rsp0(&self) -> u64 {
        self.rsp0_low as u64
    }

    /// Set I/O permission for a single port
    ///
    /// # Arguments
    /// * `port` - The I/O port number (0-65535)
    /// * `allowed` - True to allow access, False to deny
    pub fn set_port(&mut self, port: u16, allowed: bool) {
        let byte_idx = port as usize / 8;
        let bit_idx = port as usize % 8;

        if byte_idx < IO_BITMAP_SIZE {
            if allowed {
                self.io_bitmap[byte_idx] &= !(1 << bit_idx);
            } else {
                self.io_bitmap[byte_idx] |= 1 << bit_idx;
            }
        }
    }

    /// Set I/O permission for a range of ports
    ///
    /// # Arguments
    /// * `start_port` - First port in the range
    /// * `num_ports` - Number of ports to set
    /// * `allowed` - True to allow access, False to deny
    pub fn set_io_permission(&mut self, start_port: u16, num_ports: u16, allowed: bool) {
        // 65536 does not fit in u16; compute the exclusive bound in u32.
        let end_port = (start_port as u32).saturating_add(num_ports as u32).min(65536);

        for port in (start_port as u32)..end_port {
            self.set_port(port as u16, allowed);
        }
    }

    /// Check if a single port is allowed
    ///
    /// # Arguments
    /// * `port` - The I/O port number (0-65535)
    ///
    /// # Returns
    /// * `true` - Port access is allowed
    /// * `false` - Port access is denied
    pub fn check_port(&self, port: u16) -> bool {
        let byte_idx = port as usize / 8;
        let bit_idx = port as usize % 8;

        if byte_idx >= IO_BITMAP_SIZE {
            return false;
        }

        // Bit = 0 means allowed, bit = 1 means denied
        (self.io_bitmap[byte_idx] & (1 << bit_idx)) == 0
    }

    /// Check if a range of ports is allowed
    ///
    /// # Arguments
    /// * `start_port` - First port in the range
    /// * `num_ports` - Number of ports to check
    ///
    /// # Returns
    /// * `true` - All ports in range are allowed
    /// * `false` - Any port in range is denied
    pub fn check_io_permission(&self, start_port: u16, num_ports: u16) -> bool {
        // 65536 does not fit in u16; compute the exclusive bound in u32.
        let end_port = (start_port as u32).saturating_add(num_ports as u32).min(65536);

        for port in (start_port as u32)..end_port {
            if !self.check_port(port as u16) {
                return false;
            }
        }
        true
    }

    /// Clear the entire I/O bitmap (allow all ports)
    pub fn allow_all_ports(&mut self) {
        for byte in &mut self.io_bitmap {
            *byte = 0x00;
        }
    }

    /// Set the entire I/O bitmap to deny all ports
    pub fn deny_all_ports(&mut self) {
        for byte in &mut self.io_bitmap {
            *byte = 0xFF;
        }
    }
}

impl Default for Tss {
    fn default() -> Self {
        Self::new()
    }
}

/// Global TSS for the kernel
static KERNEL_TSS: Mutex<Tss> = Mutex::new(Tss::new());

/// Initialize the TSS subsystem
pub fn init() {
    let mut tss = KERNEL_TSS.lock();

    // Initialize TSS with default values
    *tss = Tss::new();

    // Set up default kernel stack for CPL 0
    tss.set_rsp0(0);

    common::info!(
        "tss: initialized (I/O bitmap size={} bytes)",
        IO_BITMAP_SIZE
    );
}

/// Get the global kernel TSS
pub fn kernel_tss() -> &'static Mutex<Tss> {
    &KERNEL_TSS
}

/// Load the TSS into the CPU (update TR register)
#[cfg(target_arch = "x86_64")]
pub fn load() {
    use core::arch::asm;

    let _tss_ptr = &*KERNEL_TSS.lock() as *const Tss as u64;

    // Update the GDT entry for TSS
    // This assumes the GDT has been set up with space for a TSS descriptor
    // In a real implementation, this would update the actual GDT entry

    // Load TSS with TR register
    // Note: In long mode, TR base is automatically set from the GDT descriptor
    unsafe {
        // TSS selector typically at offset 0x28 in GDT
        asm!("ltr ax", options(nomem));
    }

    common::info!("tss: loaded into TR register");
}

#[cfg(not(target_arch = "x86_64"))]
pub fn load() {
    // Non-x86_64 architectures may have different TSS loading mechanisms
    common::info!("tss: load called for non-x86_64 architecture");
}

/// Set I/O permission for the current process
///
/// This modifies the TSS to allow access to the specified port range.
///
/// # Arguments
/// * `start_port` - First port in the range
/// * `num_ports` - Number of ports to allow
///
/// # Returns
/// * `Ok(())` - Permission set successfully
/// * `Err(Error::Inval)` - Invalid port range
pub fn enable_io_ports(start_port: u16, num_ports: u16) -> Result<(), &'static str> {
    // Validate port range
    if start_port as u32 + num_ports as u32 > 65536 {
        return Err("Invalid port range");
    }

    let mut tss = KERNEL_TSS.lock();
    tss.set_io_permission(start_port, num_ports, true);

    // Reload TSS to ensure changes take effect
    load();

    common::debug!(
        "tss: enabled I/O ports {}-{}",
        start_port,
        start_port as u32 + num_ports as u32 - 1
    );

    Ok(())
}

/// Set I/O permission to deny access to a port range
///
/// # Arguments
/// * `start_port` - First port in the range
/// * `num_ports` - Number of ports to deny
///
/// # Returns
/// * `Ok(())` - Permission set successfully
/// * `Err(Error::Inval)` - Invalid port range
pub fn disable_io_ports(start_port: u16, num_ports: u16) -> Result<(), &'static str> {
    // Validate port range
    if start_port as u32 + num_ports as u32 > 65536 {
        return Err("Invalid port range");
    }

    let mut tss = KERNEL_TSS.lock();
    tss.set_io_permission(start_port, num_ports, false);

    // Reload TSS to ensure changes take effect
    load();

    common::debug!(
        "tss: disabled I/O ports {}-{}",
        start_port,
        start_port as u32 + num_ports as u32 - 1
    );

    Ok(())
}

/// Check if a port range is allowed
///
/// # Arguments
/// * `start_port` - First port in the range
/// * `num_ports` - Number of ports to check
///
/// # Returns
/// * `true` - All ports in range are allowed
/// * `false` - Any port in range is denied
pub fn check_io_permission(start_port: u16, num_ports: u16) -> bool {
    let tss = KERNEL_TSS.lock();
    tss.check_io_permission(start_port, num_ports)
}

/// Check if a single port is allowed
///
/// # Arguments
/// * `port` - Port number to check
///
/// # Returns
/// * `true` - Port is allowed
/// * `false` - Port is denied
pub fn check_port(port: u16) -> bool {
    let tss = KERNEL_TSS.lock();
    tss.check_port(port)
}

/// Reserved port ranges that should not be accessible to user processes
pub const RESERVED_PORTS: &[(u16, u16)] = &[
    // DMA controller (0x00-0x1F)
    (0x00, 0x20),
    // PIC master (0x20-0x3F)
    (0x20, 0x20),
    // PIT timer (0x40-0x43)
    (0x40, 0x04),
    // Keyboard controller data (0x60)
    (0x60, 0x01),
    // Keyboard controller status/cmd (0x64)
    (0x64, 0x01),
    // RTC (0x70-0x71)
    (0x70, 0x02),
    // DMA page registers (0x80-0x8F)
    (0x80, 0x10),
    // PIC slave (0xA0-0xBF)
    (0xA0, 0x20),
    // PCI config space (0xCF8-0xCFF)
    (0xCF8, 0x08),
];

/// Check if a port range overlaps with reserved ports
///
/// # Arguments
/// * `start_port` - First port in the range
/// * `num_ports` - Number of ports
///
/// # Returns
/// * `true` - Any port in range is reserved
/// * `false` - No ports in range are reserved
pub fn is_range_reserved(start_port: u16, num_ports: u16) -> bool {
    let end_port = start_port.saturating_add(num_ports);

    for &(res_start, res_len) in RESERVED_PORTS {
        let res_end = res_start + res_len;
        if start_port < res_end && end_port > res_start {
            return true;
        }
    }
    false
}
