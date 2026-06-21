//! TCP/IP Protocol Stack for Minix3-Rust using smoltcp.
//!
//! This crate provides a complete TCP/IP protocol stack implementation,
//! integrating smoltcp with Minix3-Rust's network driver infrastructure.
//!
//! # Features
//!
//! - IPv4 networking with smoltcp
//! - TCP/UDP/ICMP sockets
//! - Async I/O support
//! - ARP for address resolution
//! - Ethernet frame handling

#![no_std]
#![feature(vecdeque_binary_search)]

extern crate alloc;

pub mod net_types;
pub mod protocol;
pub mod socket;

pub use net_types::*;
pub use protocol::*;
pub use socket::*;

// Re-export smoltcp types for user convenience
pub use smoltcp::phy;
pub use smoltcp::socket;
pub use smoltcp::wire;
pub use smoltcp::time;

// Common smoltcp imports
use smoltcp::phy::{Device, Medium};
use smoltcp::wire::{EthernetAddress, IpAddress, IpCidr};

/// Network interface configuration
#[derive(Debug, Clone)]
pub struct InterfaceConfig {
    /// IP address with prefix
    pub ip_cidr: IpCidr,
    /// Gateway IP address
    pub gateway: Option<IpAddress>,
    /// DNS server IP address
    pub dns: Option<IpAddress>,
    /// Hardware address (MAC)
    pub hw_addr: EthernetAddress,
}

impl Default for InterfaceConfig {
    fn default() -> Self {
        Self {
            ip_cidr: IpCidr::new(IpAddress::v4(192, 168, 1, 100), 24),
            gateway: Some(IpAddress::v4(192, 168, 1, 1)),
            dns: Some(IpAddress::v4(8, 8, 8, 8)),
            hw_addr: EthernetAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]),
        }
    }
}

/// Initialize the network stack with default configuration
pub fn init() {
    info!("net: smoltcp network stack initialized");
}

/// Create a new network interface with the given configuration
pub fn create_interface<D: Device>(device: D, config: InterfaceConfig) -> smoltcp::iface::Interface<D> {
    let iface = smoltcp::iface::Interface::new(device, &smoltcp::iface::Config {
        hardware_address: config.hw_addr,
        ip_addr: config.ip_cidr,
        median: Medium::Ethernet,
    });
    
    // Set gateway if provided
    if let Some(gateway) = config.gateway {
        // Note: Gateway configuration is handled differently in smoltcp
        // Routes are set when creating sockets
    }
    
    iface
}
