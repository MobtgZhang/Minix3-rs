//! HGFS Transport Layer
//!
//! This module implements the transport layer for HGFS communication
//! with VMware Tools running in the guest.

/// HGFS transport state
#[derive(Debug)]
pub struct HgfsTransport {
    /// Is connected
    connected: bool,
    /// Maximum packet size
    max_packet_size: usize,
    /// Session ID
    session_id: u64,
}

impl HgfsTransport {
    /// Create a new transport
    pub fn new() -> Self {
        Self {
            connected: false,
            max_packet_size: 4096,
            session_id: 0,
        }
    }
    
    /// Connect to VMware Tools
    pub fn connect(&mut self) -> Result<(), i32> {
        // In a real implementation:
        // 1. Find the VMware backdoor port
        // 2. Initialize the HGFS channel
        // 3. Negotiate capabilities
        
        self.connected = false;
        Err(-1) // Not connected
    }
    
    /// Disconnect from VMware Tools
    pub fn disconnect(&mut self) {
        self.connected = false;
        self.session_id = 0;
    }
    
    /// Check if connected
    pub fn is_connected(&self) -> bool {
        self.connected
    }
    
    /// Send a packet
    pub fn send(&mut self, _data: &[u8]) -> Result<usize, i32> {
        if !self.connected {
            return Err(-1);
        }
        
        // In real implementation, would use VMware backdoor
        Err(-1)
    }
    
    /// Receive a packet
    pub fn recv(&mut self, _buf: &mut [u8]) -> Result<usize, i32> {
        if !self.connected {
            return Err(-1);
        }
        
        // In real implementation, would use VMware backdoor
        Err(-1)
    }
    
    /// Get maximum packet size
    pub fn get_max_packet_size(&self) -> usize {
        self.max_packet_size
    }
    
    /// Get session ID
    pub fn get_session_id(&self) -> u64 {
        self.session_id
    }
}

impl Default for HgfsTransport {
    fn default() -> Self {
        Self::new()
    }
}

/// VMware backdoor port for HGFS
pub const VMWARE_BACKDOOR_PORT: u16 = 0x5658;

/// VMware backdoor commands
#[derive(Debug, Clone, Copy)]
pub enum VMwareBackdoorCmd {
    /// HGFS command
    Hgfs = 0,
    /// Time command
    Time = 1,
    /// Mouse command
    Mouse = 2,
    /// File command (older)
    File = 3,
}

impl VMwareBackdoorCmd {
    pub fn to_u32(&self) -> u32 {
        *self as u32
    }
}

/// VMware backdoor flags
#[derive(Debug, Clone, Copy)]
pub struct VMwareBackdoorFlags {
    /// Size of data
    pub size: usize,
    /// EAX valid
    pub eax_valid: bool,
    /// EBX valid
    pub ebx_valid: bool,
    /// ECX valid
    pub ecx_valid: bool,
    /// EDX valid
    pub edx_valid: bool,
}

impl VMwareBackdoorFlags {
    pub fn new(size: usize) -> Self {
        Self {
            size,
            eax_valid: true,
            ebx_valid: true,
            ecx_valid: true,
            edx_valid: true,
        }
    }
    
    pub fn to_u32(&self) -> u32 {
        let mut flags = (self.size as u32) & 0xFFFF;
        if self.eax_valid { flags |= 0x1 << 16; }
        if self.ebx_valid { flags |= 0x1 << 17; }
        if self.ecx_valid { flags |= 0x1 << 18; }
        if self.edx_valid { flags |= 0x1 << 19; }
        flags
    }
}
