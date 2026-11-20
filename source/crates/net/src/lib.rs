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

#[macro_use]
extern crate alloc;

pub mod net_types;
pub mod protocol;
pub mod socket;

use common::info;

pub use net_types::*;
pub use net_types::{IPPROTO_ICMP, IPPROTO_TCP, IPPROTO_UDP};
pub use protocol::*;
pub use socket::*;
pub use socket::{ConnectionState, SocketType};

// Re-export smoltcp types for user convenience
pub use smoltcp::phy;
pub use smoltcp::wire;
pub use smoltcp::time;

// Common smoltcp imports
use smoltcp::phy::Device;
use smoltcp::wire::{EthernetAddress, IpAddress, IpCidr, Ipv4Address};

/// Network interface configuration
#[derive(Debug, Clone)]
pub struct InterfaceConfig {
    /// IP address with prefix
    pub ip_cidr: IpCidr,
    /// Gateway IP address
    pub gateway: Option<Ipv4Address>,
    /// DNS server IP address
    pub dns: Option<Ipv4Address>,
    /// Hardware address (MAC)
    pub hw_addr: EthernetAddress,
}

impl Default for InterfaceConfig {
    fn default() -> Self {
        Self {
            ip_cidr: IpCidr::new(IpAddress::v4(192, 168, 1, 100), 24),
            gateway: Some(Ipv4Address::new(192, 168, 1, 1)),
            dns: Some(Ipv4Address::new(8, 8, 8, 8)),
            hw_addr: EthernetAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]),
        }
    }
}

/// Initialize the network stack with default configuration
pub fn init() {
    info!("net: smoltcp network stack initialized");
}

/// Create a new network interface with the given configuration.
///
/// smoltcp borrows the network device only transiently during construction
/// (to read its capabilities); the caller retains ownership and passes the
/// device to each subsequent `poll`/`transmit` call.
pub fn create_interface<D: Device>(device: &mut D, config: InterfaceConfig) -> smoltcp::iface::Interface {
    let smoltcp_cfg = smoltcp::iface::Config::new(smoltcp::wire::HardwareAddress::Ethernet(config.hw_addr));
    let mut iface = smoltcp::iface::Interface::new(smoltcp_cfg, device, smoltcp::time::Instant::ZERO);

    // Configure the interface's own IPv4 address.
    iface.update_ip_addrs(|addrs| {
        let _ = addrs.push(config.ip_cidr);
    });

    // Set a default route via the gateway, if provided.
    if let Some(gateway) = config.gateway {
        let _ = iface.routes_mut().add_default_ipv4_route(gateway);
    }

    iface
}
