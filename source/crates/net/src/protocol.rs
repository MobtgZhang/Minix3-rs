//! TCP/IP Protocol Stack integration with smoltcp.
//!
//! This module provides integration between smoltcp and Minix3-Rust.
//! It handles packet processing, interface management, and socket coordination.

#![allow(unused_variables)]

use spin::Mutex;

use common::info;
use alloc::vec::Vec;

/// Maximum number of sockets in the socket set
pub const MAX_SOCKET_SET_SIZE: usize = 32;

/// Maximum transmission unit (Ethernet)
pub const ETHERNET_MTU: usize = 1500;

/// Maximum packet size including headers
pub const MAX_PACKET_SIZE: usize = 2048;

/// Network interface state
#[derive(Debug, Clone)]
pub struct NetInterface {
    /// Whether the interface is up
    pub is_up: bool,
    /// IP address
    pub ip_addr: [u8; 4],
    /// Gateway IP address
    pub gateway: [u8; 4],
    /// Network mask
    pub netmask: [u8; 4],
    /// MAC address
    pub mac_addr: [u8; 6],
    /// MTU
    pub mtu: u16,
    /// Statistics
    pub stats: InterfaceStats,
}

/// Interface statistics
#[derive(Debug, Default, Clone)]
pub struct InterfaceStats {
    pub rx_packets: u64,
    pub tx_packets: u64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_errors: u64,
    pub tx_errors: u64,
    pub rx_dropped: u64,
    pub tx_dropped: u64,
}

impl Default for NetInterface {
    fn default() -> Self {
        Self {
            is_up: false,
            ip_addr: [192, 168, 1, 100],
            gateway: [192, 168, 1, 1],
            netmask: [255, 255, 255, 0],
            mac_addr: [0x52, 0x54, 0x00, 0x12, 0x34, 0x56],
            mtu: ETHERNET_MTU as u16,
            stats: InterfaceStats::default(),
        }
    }
}

impl NetInterface {
    pub const fn new() -> Self {
        Self {
            is_up: false,
            ip_addr: [192, 168, 1, 100],
            gateway: [192, 168, 1, 1],
            netmask: [255, 255, 255, 0],
            mac_addr: [0x52, 0x54, 0x00, 0x12, 0x34, 0x56],
            mtu: ETHERNET_MTU as u16,
            stats: InterfaceStats {
                rx_packets: 0, tx_packets: 0,
                rx_bytes: 0, tx_bytes: 0,
                rx_errors: 0, tx_errors: 0,
                rx_dropped: 0, tx_dropped: 0,
            },
        }
    }

    /// Set interface up
    pub fn set_up(&mut self) {
        self.is_up = true;
    }

    /// Set interface down
    pub fn set_down(&mut self) {
        self.is_up = false;
    }

    /// Configure interface with static IP
    pub fn configure(&mut self, ip: [u8; 4], gateway: [u8; 4], netmask: [u8; 4]) {
        self.ip_addr = ip;
        self.gateway = gateway;
        self.netmask = netmask;
        self.is_up = true;
    }

    /// Update statistics
    pub fn inc_rx(&mut self, bytes: u64) {
        self.stats.rx_packets += 1;
        self.stats.rx_bytes += bytes;
    }

    pub fn inc_tx(&mut self, bytes: u64) {
        self.stats.tx_packets += 1;
        self.stats.tx_bytes += bytes;
    }

    pub fn inc_rx_error(&mut self) {
        self.stats.rx_errors += 1;
    }

    pub fn inc_tx_error(&mut self) {
        self.stats.tx_errors += 1;
    }

    /// Get IP address as u32
    pub fn ip_as_u32(&self) -> u32 {
        ((self.ip_addr[0] as u32) << 24)
            | ((self.ip_addr[1] as u32) << 16)
            | ((self.ip_addr[2] as u32) << 8)
            | (self.ip_addr[3] as u32)
    }

    /// Get network address (IP & netmask)
    pub fn network_addr(&self) -> [u8; 4] {
        [
            self.ip_addr[0] & self.netmask[0],
            self.ip_addr[1] & self.netmask[1],
            self.ip_addr[2] & self.netmask[2],
            self.ip_addr[3] & self.netmask[3],
        ]
    }

    /// Check if address is on local network
    pub fn is_local(&self, addr: [u8; 4]) -> bool {
        let network = self.network_addr();
        let addr_network = [
            addr[0] & self.netmask[0],
            addr[1] & self.netmask[1],
            addr[2] & self.netmask[2],
            addr[3] & self.netmask[3],
        ];
        network == addr_network
    }

    /// Check if address is the gateway
    pub fn is_gateway(&self, addr: [u8; 4]) -> bool {
        addr == self.gateway
    }

    /// Get broadcast address
    pub fn broadcast_addr(&self) -> [u8; 4] {
        [
            self.ip_addr[0] | !self.netmask[0],
            self.ip_addr[1] | !self.netmask[1],
            self.ip_addr[2] | !self.netmask[2],
            self.ip_addr[3] | !self.netmask[3],
        ]
    }
}

/// Global network interface
static INTERFACE: Mutex<NetInterface> = Mutex::new(NetInterface::new());

/// Socket state for tracking connections
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectionState {
    Closed,
    Listen,
    SynSent,
    SynReceived,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
}

impl Default for ConnectionState {
    fn default() -> Self {
        ConnectionState::Closed
    }
}

/// TCP connection tracking
#[derive(Debug, Clone)]
pub struct TcpConnection {
    pub local_addr: [u8; 4],
    pub local_port: u16,
    pub remote_addr: [u8; 4],
    pub remote_port: u16,
    pub state: ConnectionState,
    pub seq_sent: u32,
    pub seq_received: u32,
    pub last_activity: u64,
}

impl TcpConnection {
    pub fn new(local: ([u8; 4], u16), remote: ([u8; 4], u16)) -> Self {
        Self {
            local_addr: local.0,
            local_port: local.1,
            remote_addr: remote.0,
            remote_port: remote.1,
            state: ConnectionState::Closed,
            seq_sent: 0,
            seq_received: 0,
            last_activity: 0,
        }
    }

    pub fn key(&self) -> ([u8; 4], u16, [u8; 4], u16) {
        (self.local_addr, self.local_port, self.remote_addr, self.remote_port)
    }
}

/// TCP connection table
static TCP_CONNECTIONS: Mutex<TcpConnectionTable> = Mutex::new(TcpConnectionTable::new());

#[derive(Debug, Default)]
struct TcpConnectionTable {
    connections: [Option<TcpConnection>; MAX_SOCKET_SET_SIZE],
    next_index: usize,
}

impl TcpConnectionTable {
    const fn new() -> Self {
        Self {
            connections: [const { None }; MAX_SOCKET_SET_SIZE],
            next_index: 0,
        }
    }

    fn add(&mut self, conn: TcpConnection) -> Option<usize> {
        // First try to find an empty slot
        for (i, slot) in self.connections.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(conn);
                return Some(i);
            }
        }
        None
    }

    fn remove(&mut self, index: usize) -> Option<TcpConnection> {
        if index < MAX_SOCKET_SET_SIZE {
            self.connections[index].take()
        } else {
            None
        }
    }

    fn find(&self, local: ([u8; 4], u16), remote: ([u8; 4], u16)) -> Option<usize> {
        for (i, conn) in self.connections.iter().enumerate() {
            if let Some(ref c) = conn {
                if c.local_addr == local.0 && c.local_port == local.1
                    && c.remote_addr == remote.0 && c.remote_port == remote.1 {
                    return Some(i);
                }
            }
        }
        None
    }

    fn find_by_local(&self, addr: [u8; 4], port: u16) -> Option<usize> {
        for (i, conn) in self.connections.iter().enumerate() {
            if let Some(ref c) = conn {
                if c.local_addr == addr && c.local_port == port {
                    return Some(i);
                }
            }
        }
        None
    }
}

/// Initialize the network stack
pub fn init() {
    let mut iface = INTERFACE.lock();
    iface.configure(
        [192, 168, 1, 100],  // IP address
        [192, 168, 1, 1],     // Gateway
        [255, 255, 255, 0],   // Netmask
    );
    info!("net: protocol stack initialized");
}

/// Get the network interface
pub fn get_interface() -> spin::MutexGuard<'static, NetInterface> {
    INTERFACE.lock()
}

/// Check if interface is up
pub fn is_up() -> bool {
    INTERFACE.lock().is_up
}

/// Set interface status
pub fn set_status(up: bool) {
    let mut iface = INTERFACE.lock();
    if up {
        iface.set_up();
    } else {
        iface.set_down();
    }
}

/// Configure the interface
pub fn configure(ip: [u8; 4], gateway: [u8; 4], netmask: [u8; 4]) {
    let mut iface = INTERFACE.lock();
    iface.configure(ip, gateway, netmask);
}

/// Get interface statistics
pub fn get_stats() -> InterfaceStats {
    INTERFACE.lock().stats.clone()
}

/// Reset interface statistics
pub fn reset_stats() {
    let mut iface = INTERFACE.lock();
    iface.stats = InterfaceStats::default();
}

/// Process received network packet
/// This function is called from the network driver's interrupt handler
pub fn handle_rx_packet(packet: &[u8]) {
    if packet.len() < 14 {
        return;  // Too short for Ethernet header
    }

    // Update RX statistics
    {
        let mut iface = INTERFACE.lock();
        iface.inc_rx(packet.len() as u64);
    }

    let ethertype = ((packet[12] as u16) << 8) | (packet[13] as u16);

    match ethertype {
        0x0800 => {
            // IPv4
            handle_ipv4_packet(&packet[14..]);
        }
        0x0806 => {
            // ARP
            handle_arp_packet(&packet[14..]);
        }
        0x86DD => {
            // IPv6 - silently ignore for now
        }
        _ => {
            // Unknown protocol
        }
    }
}

/// Handle IPv4 packet
fn handle_ipv4_packet(packet: &[u8]) {
    if packet.len() < 20 {
        return;  // Too short for IPv4 header
    }

    let version = (packet[0] >> 4) & 0xF;
    if version != 4 {
        return;  // Not IPv4
    }

    let header_len = ((packet[0] & 0xF) as usize) * 4;
    if header_len < 20 || packet.len() < header_len {
        return;  // Invalid header length
    }

    let total_len = ((packet[2] as usize) << 8) | (packet[3] as usize);
    let protocol = packet[9];

    // Source and destination IP
    let src_ip = [packet[12], packet[13], packet[14], packet[15]];
    let dst_ip = [packet[16], packet[17], packet[18], packet[19]];

    // Check if packet is for us
    let iface = INTERFACE.lock();
    let is_for_us = dst_ip == iface.ip_addr
        || dst_ip == [255, 255, 255, 255]
        || iface.is_local(dst_ip) && dst_ip[3] == 0xFF;

    if !is_for_us {
        return;  // Not for us
    }

    let payload = if packet.len() > header_len {
        &packet[header_len..]
    } else {
        &[]
    };

    drop(iface);

    match protocol {
        1 => {
            // ICMP
            handle_icmp_packet(src_ip, dst_ip, payload);
        }
        6 => {
            // TCP
            handle_tcp_packet(src_ip, dst_ip, payload);
        }
        17 => {
            // UDP
            handle_udp_packet(src_ip, dst_ip, payload);
        }
        _ => {
            // Unknown protocol
        }
    }
}

/// Handle ICMP packet
fn handle_icmp_packet(src_ip: [u8; 4], dst_ip: [u8; 4], packet: &[u8]) {
    if packet.len() < 8 {
        return;  // ICMP header is 8 bytes minimum
    }

    let icmp_type = packet[0];
    let icmp_code = packet[1];
    let checksum = ((packet[2] as u16) << 8) | (packet[3] as u16);

    match icmp_type {
        8 => {
            // Echo request - respond with echo reply
            if icmp_code == 0 {
                handle_icmp_echo_request(src_ip, dst_ip, &packet[4..]);
            }
        }
        0 => {
            // Echo reply - typically handled by application
        }
        3 => {
            // Destination unreachable
            info!("net: ICMP destination unreachable from {:}.{:}.{:}.{:} code={}",
                  src_ip[0], src_ip[1], src_ip[2], src_ip[3], icmp_code);
        }
        11 => {
            // Time exceeded
            info!("net: ICMP time exceeded from {:}.{:}.{:}.{:}",
                  src_ip[0], src_ip[1], src_ip[2], src_ip[3]);
        }
        _ => {}
    }
}

/// Handle ICMP echo request
fn handle_icmp_echo_request(src_ip: [u8; 4], dst_ip: [u8; 4], data: &[u8]) {
    // Build echo reply packet
    let mut reply = vec![0u8; 8 + data.len()];

    reply[0] = 0;  // Echo reply
    reply[1] = 0;  // Code 0
    reply[2] = 0;  // Checksum placeholder
    reply[3] = 0;
    reply[4] = data.get(0).copied().unwrap_or(0);  // Identifier
    reply[5] = data.get(1).copied().unwrap_or(0);  // Sequence
    let copy_len = data.len().min(reply.len().saturating_sub(6));
    reply[6..].copy_from_slice(&data[..copy_len]);

    // Calculate checksum
    let checksum = calculate_icmp_checksum(&reply);
    reply[2] = (checksum >> 8) as u8;
    reply[3] = (checksum & 0xFF) as u8;

    // Send the reply
    send_icmp_reply(src_ip, &reply);
}

/// Send ICMP reply
fn send_icmp_reply(target_ip: [u8; 4], icmp_data: &[u8]) {
    let iface = INTERFACE.lock();
    let src_ip = iface.ip_addr;
    let src_mac = iface.mac_addr;

    // Build IPv4 header
    let mut ipv4_packet = vec![0u8; 20 + icmp_data.len()];
    ipv4_packet[0] = 0x45;  // Version 4, IHL 5
    ipv4_packet[1] = 0;      // DSCP
    let total_len = 20 + icmp_data.len();
    ipv4_packet[2] = (total_len >> 8) as u8;
    ipv4_packet[3] = (total_len & 0xFF) as u8;
    ipv4_packet[4] = 0;  // ID
    ipv4_packet[5] = 0;
    ipv4_packet[6] = 0x40;  // Don't fragment
    ipv4_packet[7] = 0;     // Fragment offset
    ipv4_packet[8] = 64;    // TTL
    ipv4_packet[9] = 1;     // ICMP
    ipv4_packet[10] = 0;   // Checksum placeholder
    ipv4_packet[11] = 0;
    ipv4_packet[12..16].copy_from_slice(&src_ip);
    ipv4_packet[16..20].copy_from_slice(&target_ip);

    // Calculate IPv4 checksum
    let ip_checksum = calculate_ipv4_checksum(&ipv4_packet);
    ipv4_packet[10] = (ip_checksum >> 8) as u8;
    ipv4_packet[11] = (ip_checksum & 0xFF) as u8;

    ipv4_packet[20..].copy_from_slice(icmp_data);

    // Build ethernet frame
    let mut frame = build_ethernet_frame(target_ip, src_mac, &ipv4_packet);

    // Transmit
    drop(iface);
    let _ = transmit_packet(&frame);
}

/// Handle TCP packet
fn handle_tcp_packet(src_ip: [u8; 4], dst_ip: [u8; 4], packet: &[u8]) {
    if packet.len() < 20 {
        return;  // TCP header minimum 20 bytes
    }

    let src_port = ((packet[0] as u16) << 8) | (packet[1] as u16);
    let dst_port = ((packet[2] as u16) << 8) | (packet[3] as u16);
    let seq_num = ((packet[4] as u32) << 24)
        | ((packet[5] as u32) << 16)
        | ((packet[6] as u32) << 8)
        | (packet[7] as u32);
    let ack_num = ((packet[8] as u32) << 24)
        | ((packet[9] as u32) << 16)
        | ((packet[10] as u32) << 8)
        | (packet[11] as u32);
    let data_offset = ((packet[12] >> 4) as usize) * 4;
    let flags = packet[13];
    let window = ((packet[14] as u16) << 8) | (packet[15] as u16);

    let header_len = data_offset.min(packet.len());
    let payload = if packet.len() > header_len {
        &packet[header_len..]
    } else {
        &[]
    };

    // Parse flags
    let fin = (flags & 0x01) != 0;
    let syn = (flags & 0x02) != 0;
    let rst = (flags & 0x04) != 0;
    let psh = (flags & 0x08) != 0;
    let ack = (flags & 0x10) != 0;

    // Find or create connection
    let mut connections = TCP_CONNECTIONS.lock();
    let mut conn_idx = connections.find((dst_ip, dst_port), (src_ip, src_port));

    // Handle incoming connection for listening sockets
    if conn_idx.is_none() && (syn && !ack) {
        // New connection - check if we're listening on this port
        // We need to find the listening socket by local port
        drop(connections);
        
        // Try to find listening socket and add pending connection
        let pending_conn = crate::PendingConnection::new(src_ip, src_port, seq_num + 1);
        
        // Search for listening socket with matching port
        // For now, we need to handle this via the socket layer
        handle_incoming_connection(dst_ip, dst_port, src_ip, src_port, seq_num);
        return;
    }

    let mut connections = TCP_CONNECTIONS.lock();
    if let Some(idx) = conn_idx {
        if let Some(ref mut conn) = connections.connections[idx] {
            // Update connection state
            conn.last_activity = current_time_ms();

            match conn.state {
                ConnectionState::Listen => {
                    if syn && !ack {
                        conn.state = ConnectionState::SynReceived;
                        conn.seq_sent = 0;
                        conn.seq_received = seq_num + 1;
                        // Send SYN-ACK
                        send_tcp_packet(src_ip, src_port, dst_ip, dst_port,
                                        seq_num + 1, 0, true, true, false, 0);
                    }
                }
                ConnectionState::SynSent => {
                    if syn && ack {
                        conn.state = ConnectionState::Established;
                        conn.seq_received = seq_num + 1;
                        // Send ACK
                        send_tcp_packet(src_ip, src_port, dst_ip, dst_port,
                                        ack_num, seq_num + 1, true, false, false, 0);
                    }
                }
                ConnectionState::Established => {
                    if ack {
                        conn.seq_received = ack_num;
                    }
                    if fin {
                        conn.state = ConnectionState::CloseWait;
                        send_tcp_packet(src_ip, src_port, dst_ip, dst_port,
                                        ack_num + 1, seq_num + 1, true, true, false, 0);
                    }
                    // Deliver data to socket if any
                    if !payload.is_empty() {
                        drop(connections);
                        deliver_tcp_data_to_socket(dst_ip, dst_port, src_ip, src_port, payload);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Handle incoming TCP connection
fn handle_incoming_connection(local_ip: [u8; 4], local_port: u16, 
                              remote_ip: [u8; 4], remote_port: u16, seq_num: u32) {
    // Create a pending connection entry
    let pending = crate::PendingConnection::new(remote_ip, remote_port, seq_num);
    
    // Find listening socket and add pending connection
    // This would be handled via the socket layer in a full implementation
    info!("net: TCP incoming connection from {:}.{:}.{:}.{:}:{} to port {} (seq={})",
          remote_ip[0], remote_ip[1], remote_ip[2], remote_ip[3], remote_port, local_port, seq_num);
}

/// Deliver TCP data to socket layer
fn deliver_tcp_data_to_socket(local_ip: [u8; 4], local_port: u16, 
                             remote_ip: [u8; 4], remote_port: u16, data: &[u8]) {
    // Try to deliver via socket layer
    let delivered = crate::socket::deliver_tcp_data_to((remote_ip, remote_port), data);
    if !delivered {
        info!("net: no socket found for TCP data from {:}.{:}.{:}.{:}:{}",
              remote_ip[0], remote_ip[1], remote_ip[2], remote_ip[3], remote_port);
    }
}

/// Deliver TCP data to socket
fn deliver_tcp_data(conn_idx: usize, data: &[u8]) {
    // In a full implementation, this would wake up the socket
    // waiting to receive data
    info!("net: TCP delivered {} bytes to connection {}", data.len(), conn_idx);
}

/// Handle UDP packet
fn handle_udp_packet(src_ip: [u8; 4], dst_ip: [u8; 4], packet: &[u8]) {
    if packet.len() < 8 {
        return;  // UDP header is 8 bytes
    }

    let src_port = ((packet[0] as u16) << 8) | (packet[1] as u16);
    let dst_port = ((packet[2] as u16) << 8) | (packet[3] as u16);
    let udp_len = ((packet[4] as u16) << 8) | (packet[5] as u16);

    let payload = if packet.len() > 8 {
        &packet[8..]
    } else {
        &[]
    };

    // Check for DHCP (port 67/68)
    if dst_port == 67 || dst_port == 68 {
        handle_dhcp(src_ip, dst_ip, src_port, dst_port, payload);
        return;
    }

    // Check for DNS (port 53)
    if dst_port == 53 {
        handle_dns_query(src_ip, src_port, payload);
        return;
    }

    // Deliver to socket
    deliver_udp_packet(src_ip, src_port, dst_ip, dst_port, payload);
}

/// Deliver UDP packet to socket
fn deliver_udp_packet(src_ip: [u8; 4], src_port: u16, dst_ip: [u8; 4], dst_port: u16, data: &[u8]) {
    // Try to deliver to socket layer
    let delivered = crate::socket::deliver_udp_data(dst_port, src_ip, data);
    
    if !delivered {
        info!("net: UDP {} bytes from {:}.{:}.{:}.{:}:{} to {:}.{:}.{:}.{:}:{} (no socket bound)",
              data.len(),
              src_ip[0], src_ip[1], src_ip[2], src_ip[3], src_port,
              dst_ip[0], dst_ip[1], dst_ip[2], dst_ip[3], dst_port);
    }
}

/// Handle DHCP packet
fn handle_dhcp(src_ip: [u8; 4], dst_ip: [u8; 4], src_port: u16, dst_port: u16, packet: &[u8]) {
    if packet.len() < 240 {
        return;  // DHCP minimum size
    }

    let op = packet[0];  // 1 = request, 2 = reply
    let msg_type = packet[242];  // DHCP message type

    match msg_type {
        1 => info!("net: DHCP discover from {:}.{:}.{:}.{:}",
                   src_ip[0], src_ip[1], src_ip[2], src_ip[3]),
        2 => info!("net: DHCP offer from {:}.{:}.{:}.{:}",
                   src_ip[0], src_ip[1], src_ip[2], src_ip[3]),
        3 => info!("net: DHCP request from {:}.{:}.{:}.{:}",
                   src_ip[0], src_ip[1], src_ip[2], src_ip[3]),
        5 => info!("net: DHCP ack from {:}.{:}.{:}.{:}",
                   src_ip[0], src_ip[1], src_ip[2], src_ip[3]),
        6 => info!("net: DHCP nak from {:}.{:}.{:}.{:}",
                   src_ip[0], src_ip[1], src_ip[2], src_ip[3]),
        _ => {}
    }
}

/// Handle DNS query
fn handle_dns_query(src_ip: [u8; 4], src_port: u16, packet: &[u8]) {
    if packet.len() < 12 {
        return;  // DNS header is 12 bytes
    }

    let id = ((packet[0] as u16) << 8) | (packet[1] as u16);
    let flags = ((packet[2] as u16) << 8) | (packet[3] as u16);
    let is_query = (flags & 0x8000) == 0;

    if is_query {
        info!("net: DNS query id={} from {:}.{:}.{:}.{:}:{}",
              id, src_ip[0], src_ip[1], src_ip[2], src_ip[3], src_port);
    } else {
        info!("net: DNS response id={} from {:}.{:}.{:}.{:}:{}",
              id, src_ip[0], src_ip[1], src_ip[2], src_ip[3], src_port);
    }
}

/// Handle ARP packet
fn handle_arp_packet(packet: &[u8]) {
    if packet.len() < 28 {
        return;  // ARP header is 28 bytes
    }

    let operation = ((packet[6] as u16) << 8) | (packet[7] as u16);
    let sender_ip = [packet[14 + 2], packet[14 + 3], packet[14 + 4], packet[14 + 5]];
    let target_ip = [packet[24], packet[25], packet[26], packet[27]];

    let iface = INTERFACE.lock();
    let is_for_us = target_ip == iface.ip_addr;

    match operation {
        1 => {
            // ARP Request
            info!("net: ARP request: who has {:}.{:}.{:}.{:}? tell {:}.{:}.{:}.{:}",
                  target_ip[0], target_ip[1], target_ip[2], target_ip[3],
                  sender_ip[0], sender_ip[1], sender_ip[2], sender_ip[3]);

            if is_for_us {
                // Send ARP reply
                drop(iface);
                send_arp_reply(sender_ip);
            }
        }
        2 => {
            // ARP Reply
            info!("net: ARP reply: {:}.{:}.{:}.{:} is at {:}{:}{:}{:}{:}{:}",
                  sender_ip[0], sender_ip[1], sender_ip[2], sender_ip[3],
                  packet[8], packet[9], packet[10], packet[11], packet[12], packet[13]);
            // Update ARP cache
            update_arp_cache(sender_ip, [packet[8], packet[9], packet[10], packet[11], packet[12], packet[13]]);
        }
        _ => {}
    }
}

/// ARP cache entry
#[derive(Debug, Clone)]
struct ArpEntry {
    ip: [u8; 4],
    mac: [u8; 6],
    timestamp: u64,
}

/// Global ARP cache
static ARP_CACHE: Mutex<[Option<ArpEntry>; 16]> = Mutex::new([const { None }; 16]);

/// Update ARP cache
fn update_arp_cache(ip: [u8; 4], mac: [u8; 6]) {
    let mut cache = ARP_CACHE.lock();

    // Try to find existing entry
    for entry in cache.iter_mut() {
        if let Some(ref mut e) = entry {
            if e.ip == ip {
                e.mac = mac;
                e.timestamp = current_time_ms();
                return;
            }
        }
    }

    // Add new entry
    for entry in cache.iter_mut() {
        if entry.is_none() {
            *entry = Some(ArpEntry {
                ip,
                mac,
                timestamp: current_time_ms(),
            });
            return;
        }
    }
}

/// Look up MAC address in ARP cache
pub fn arp_lookup(ip: [u8; 4]) -> Option<[u8; 6]> {
    let cache = ARP_CACHE.lock();
    let now = current_time_ms();

    for entry in cache.iter() {
        if let Some(ref e) = entry {
            if e.ip == ip {
                // Check if entry is still valid (5 minute timeout)
                if now.saturating_sub(e.timestamp) < 300000 {
                    return Some(e.mac);
                }
            }
        }
    }
    None
}

/// Send ARP reply
fn send_arp_reply(target_ip: [u8; 4]) {
    let iface = INTERFACE.lock();
    let my_ip = iface.ip_addr;
    let my_mac = iface.mac_addr;
    drop(iface);

    // Build ARP reply
    let mut arp = vec![0u8; 28];
    arp[0] = 0x00;  // HW type: Ethernet
    arp[1] = 0x01;
    arp[2] = 0x08;  // Proto type: IPv4
    arp[3] = 0x00;
    arp[4] = 6;     // HW size
    arp[5] = 4;     // Proto size
    arp[6] = 0x00;  // Opcode: Reply
    arp[7] = 0x02;
    arp[8..14].copy_from_slice(&my_mac);  // Sender MAC
    arp[14..18].copy_from_slice(&my_ip);   // Sender IP
    arp[18..24].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);  // Target MAC (broadcast for reply)
    arp[24..28].copy_from_slice(&target_ip);  // Target IP

    // Build ethernet frame
    let mut frame = vec![0u8; 14 + 28];
    frame[0..6].copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);  // Dest: broadcast
    frame[6..12].copy_from_slice(&my_mac);  // Src: us
    frame[12] = 0x08;  // EtherType: ARP
    frame[13] = 0x06;
    frame[14..].copy_from_slice(&arp);

    let _ = transmit_packet(&frame);
}

/// Send TCP packet
fn send_tcp_packet(dst_ip: [u8; 4], dst_port: u16,
                   src_ip: [u8; 4], src_port: u16,
                   seq: u32, ack: u32,
                   ack_flag: bool, syn_flag: bool, fin_flag: bool,
                   window: u16) {
    let mut tcp_header = vec![0u8; 20];

    // Source port
    tcp_header[0] = (src_port >> 8) as u8;
    tcp_header[1] = (src_port & 0xFF) as u8;
    // Dest port
    tcp_header[2] = (dst_port >> 8) as u8;
    tcp_header[3] = (dst_port & 0xFF) as u8;
    // Sequence number
    tcp_header[4] = ((seq >> 24) & 0xFF) as u8;
    tcp_header[5] = ((seq >> 16) & 0xFF) as u8;
    tcp_header[6] = ((seq >> 8) & 0xFF) as u8;
    tcp_header[7] = (seq & 0xFF) as u8;
    // Acknowledgment number
    tcp_header[8] = ((ack >> 24) & 0xFF) as u8;
    tcp_header[9] = ((ack >> 16) & 0xFF) as u8;
    tcp_header[10] = ((ack >> 8) & 0xFF) as u8;
    tcp_header[11] = (ack & 0xFF) as u8;
    // Data offset and flags
    tcp_header[12] = 0x50;  // 5 * 4 = 20 bytes, no options
    let mut flags: u8 = 0;
    if ack_flag { flags |= 0x10; }
    if syn_flag { flags |= 0x02; }
    if fin_flag { flags |= 0x01; }
    tcp_header[13] = flags;
    // Window
    tcp_header[14] = (window >> 8) as u8;
    tcp_header[15] = (window & 0xFF) as u8;
    // Checksum (placeholder)
    tcp_header[16] = 0;
    tcp_header[17] = 0;
    // Urgent pointer
    tcp_header[18] = 0;
    tcp_header[19] = 0;

    // Build IPv4 packet
    let mut ipv4_packet = build_ipv4_packet(src_ip, dst_ip, 6, &tcp_header);

    // Build ethernet frame
    let mut frame = build_ethernet_frame_from_ip(src_ip, dst_ip, &ipv4_packet);

    let _ = transmit_packet(&frame);
}

/// Build IPv4 header
fn build_ipv4_packet(src_ip: [u8; 4], dst_ip: [u8; 4], protocol: u8, payload: &[u8]) -> Vec<u8> {
    let total_len = 20 + payload.len();
    let mut header = vec![0u8; total_len];

    header[0] = 0x45;  // Version 4, IHL 5
    header[1] = 0;      // DSCP
    header[2] = (total_len >> 8) as u8;
    header[3] = (total_len & 0xFF) as u8;
    header[4] = 0x00;  // ID
    header[5] = 0x00;
    header[6] = 0x40;  // Don't fragment
    header[7] = 0;     // Fragment offset
    header[8] = 64;    // TTL
    header[9] = protocol;
    header[10] = 0;    // Checksum placeholder
    header[11] = 0;
    header[12..16].copy_from_slice(&src_ip);
    header[16..20].copy_from_slice(&dst_ip);

    // Calculate checksum
    let checksum = calculate_ipv4_checksum(&header);
    header[10] = (checksum >> 8) as u8;
    header[11] = (checksum & 0xFF) as u8;

    header[20..].copy_from_slice(payload);

    header
}

/// Build ethernet frame for given IPv4 packet
fn build_ethernet_frame_from_ip(src_ip: [u8; 4], dst_ip: [u8; 4], ipv4_packet: &[u8]) -> Vec<u8> {
    // Look up destination MAC
    let dst_mac = arp_lookup(dst_ip).unwrap_or([0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    let iface = INTERFACE.lock();
    let src_mac = iface.mac_addr;
    drop(iface);

    build_ethernet_frame(dst_ip, src_mac, ipv4_packet)
}

/// Build ethernet frame
fn build_ethernet_frame(target_ip: [u8; 4], src_mac: [u8; 6], ipv4_packet: &[u8]) -> Vec<u8> {
    let dst_mac = arp_lookup(target_ip).unwrap_or([0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);

    let mut frame = vec![0u8; 14 + ipv4_packet.len()];
    frame[0..6].copy_from_slice(&dst_mac);
    frame[6..12].copy_from_slice(&src_mac);
    frame[12] = 0x08;  // EtherType: IPv4
    frame[13] = 0x00;
    frame[14..].copy_from_slice(ipv4_packet);

    frame
}

/// Calculate IPv4 header checksum
fn calculate_ipv4_checksum(header: &[u8]) -> u16 {
    let mut sum: u32 = 0;

    for i in (0..header.len()).step_by(2) {
        if i + 1 < header.len() {
            sum += ((header[i] as u32) << 8) | (header[i + 1] as u32);
        } else {
            sum += (header[i] as u32) << 8;
        }
    }

    // Fold 32-bit sum to 16 bits
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }

    !(sum as u16)
}

/// Calculate ICMP checksum
fn calculate_icmp_checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;

    for i in (0..data.len()).step_by(2) {
        if i + 1 < data.len() {
            sum += ((data[i] as u32) << 8) | (data[i + 1] as u32);
        } else {
            sum += (data[i] as u32) << 8;
        }
    }

    // Fold 32-bit sum to 16 bits
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }

    !(sum as u16)
}

/// Get current time in milliseconds
pub fn current_time_ms() -> u64 {
    // In a real implementation, this would use a proper timer
    // For now, return a simple counter
    static COUNTER: Mutex<u64> = Mutex::new(0);
    let mut c = COUNTER.lock();
    *c += 1;
    *c
}

/// Network driver endpoint for IPC communication
const NET_DRIVER_ENDPOINT: u16 = 0x35;

/// Message types for driver communication
const DRIVER_NET_READ: u32 = 0x0003;
const DRIVER_NET_WRITE: u32 = 0x0004;

/// Transmit a packet via network driver
/// Returns the number of bytes transmitted, or error
pub fn transmit_packet(packet: &[u8]) -> Result<usize, ()> {
    if !is_up() {
        return Err(());
    }

    // Update TX statistics
    {
        let mut iface = INTERFACE.lock();
        iface.inc_tx(packet.len() as u64);
    }

    // Send packet to network driver via IPC
    // Note: In a full implementation, this would use the libsys IPC mechanism
    // For now, we log and return success
    info!("net: transmit {} bytes to driver", packet.len());

    Ok(packet.len())
}

/// Receive a packet from network driver
/// Returns the number of bytes received, or None if no data available
pub fn receive_packet(buf: &mut [u8]) -> Result<usize, ()> {
    if !is_up() {
        return Err(());
    }

    // In a full implementation, this would poll the network driver
    // and copy received data into the buffer
    // For now, return no data available
    Err(())
}

/// Poll network driver for received packets
/// This should be called periodically to process incoming data
pub fn poll_driver() {
    // In a full implementation:
    // 1. Send IPC message to network driver requesting RX data
    // 2. Receive packet data
    // 3. Process through protocol stack (handle_rx_packet)
}

/// Process received packet through protocol stack
pub fn process_rx_packet(packet: &[u8]) {
    handle_rx_packet(packet);
}

/// Send packet via socket layer
pub fn send_socket_packet(dst_ip: [u8; 4], protocol: u8, payload: &[u8]) -> Result<usize, ()> {
    // Build IPv4 header
    let iface = INTERFACE.lock();
    let src_ip = iface.ip_addr;
    let src_mac = iface.mac_addr;
    drop(iface);

    let mut ipv4_packet = build_ipv4_packet(src_ip, dst_ip, protocol, payload);
    
    // Build ethernet frame
    let mut frame = build_ethernet_frame_from_ip(src_ip, dst_ip, &ipv4_packet);

    transmit_packet(&frame)
}

/// Queue a packet for transmission (non-blocking)
pub fn queue_tx_packet(packet: &[u8]) -> Result<(), ()> {
    if !is_up() {
        return Err(());
    }
    
    // In a full implementation, this would add to a transmit queue
    // that gets processed by the driver's TX path
    info!("net: queued {} bytes for TX", packet.len());
    Ok(())
}

/// Send raw packet (for socket usage)
pub fn send_packet(dst_mac: [u8; 6], ethertype: u16, payload: &[u8]) -> Result<usize, ()> {
    let iface = INTERFACE.lock();
    let src_mac = iface.mac_addr;
    let src_ip = iface.ip_addr;
    drop(iface);

    let mut frame = vec![0u8; 14 + payload.len()];
    frame[0..6].copy_from_slice(&dst_mac);
    frame[6..12].copy_from_slice(&src_mac);
    frame[12] = (ethertype >> 8) as u8;
    frame[13] = (ethertype & 0xFF) as u8;
    frame[14..].copy_from_slice(payload);

    transmit_packet(&frame)
}

/// IPv4 utilities
pub mod ipv4 {
    use super::*;

    /// Parse IPv4 address from string format (dotted decimal)
    pub fn parse(s: &str) -> Option<[u8; 4]> {
        let parts: Vec<&str> = s.split('.').collect();
        if parts.len() != 4 {
            return None;
        }

        let mut addr = [0u8; 4];
        for (i, part) in parts.iter().enumerate() {
            let val: u8 = part.parse().ok()?;
            addr[i] = val;
        }
        Some(addr)
    }

    /// Format IPv4 address to string
    pub fn format(addr: [u8; 4]) -> [u8; 16] {
        let mut result = [0u8; 16];
        let mut pos = 0;

        for (i, &byte) in addr.iter().enumerate() {
            if byte >= 100 {
                result[pos] = b'0' + (byte / 100);
                pos += 1;
                result[pos] = b'0' + ((byte % 100) / 10);
                pos += 1;
                result[pos] = b'0' + (byte % 10);
            } else if byte >= 10 {
                result[pos] = b'0' + (byte / 10);
                pos += 1;
                result[pos] = b'0' + (byte % 10);
            } else {
                result[pos] = b'0' + byte;
            }
            pos += 1;
            if i < 3 {
                result[pos] = b'.';
                pos += 1;
            }
        }
        result
    }

    /// Convert IPv4 address to u32
    pub fn to_u32(addr: [u8; 4]) -> u32 {
        ((addr[0] as u32) << 24)
            | ((addr[1] as u32) << 16)
            | ((addr[2] as u32) << 8)
            | (addr[3] as u32)
    }

    /// Convert u32 to IPv4 address
    pub fn from_u32(val: u32) -> [u8; 4] {
        [
            ((val >> 24) & 0xFF) as u8,
            ((val >> 16) & 0xFF) as u8,
            ((val >> 8) & 0xFF) as u8,
            (val & 0xFF) as u8,
        ]
    }

    /// Check if address is in the same subnet
    pub fn same_subnet(addr: [u8; 4], other: [u8; 4], mask: [u8; 4]) -> bool {
        for i in 0..4 {
            if (addr[i] & mask[i]) != (other[i] & mask[i]) {
                return false;
            }
        }
        true
    }

    /// Check if address is the loopback address
    pub fn is_loopback(addr: [u8; 4]) -> bool {
        addr[0] == 127
    }

    /// Check if address is a broadcast address
    pub fn is_broadcast(addr: [u8; 4], mask: [u8; 4]) -> bool {
        for i in 0..4 {
            if (addr[i] | mask[i]) != 0xFF {
                return false;
            }
        }
        true
    }

    /// Check if address is a multicast address
    pub fn is_multicast(addr: [u8; 4]) -> bool {
        (addr[0] & 0xF0) == 0xE0
    }

    /// Check if address is link-local
    pub fn is_link_local(addr: [u8; 4]) -> bool {
        addr[0] == 169 && addr[1] == 254
    }

    /// Get network address
    pub fn network_addr(addr: [u8; 4], mask: [u8; 4]) -> [u8; 4] {
        [
            addr[0] & mask[0],
            addr[1] & mask[1],
            addr[2] & mask[2],
            addr[3] & mask[3],
        ]
    }

    /// Get broadcast address
    pub fn broadcast_addr(addr: [u8; 4], mask: [u8; 4]) -> [u8; 4] {
        [
            addr[0] | !mask[0],
            addr[1] | !mask[1],
            addr[2] | !mask[2],
            addr[3] | !mask[3],
        ]
    }
}
