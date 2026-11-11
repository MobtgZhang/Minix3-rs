//! TCP/IP Protocol Stack
//!
//! This module provides a complete TCP/IP protocol stack implementation,
//! including:
//! - IPv4 (Internet Protocol)
//! - ICMP (Internet Control Message Protocol)
//! - TCP (Transmission Control Protocol)
//! - UDP (User Datagram Protocol)
//! - ARP (Address Resolution Protocol)
//! - DHCP (Dynamic Host Configuration Protocol)
//!
//! # Network Architecture
//!
//! The stack follows a layered architecture:
//! - Physical layer: e1000 NIC driver
//! - Data Link layer: Ethernet frames
//! - Network layer: IP packets
//! - Transport layer: TCP/UDP segments
//! - Application layer: Socket API

#![no_std]

use core::fmt;
use spin::Mutex;

use common::info;
use alloc::vec::Vec;

// ─── Network Constants ───────────────────────────────────────────────────

/// Ethernet frame types
pub const ETH_P_IP: u16 = 0x0800;
pub const ETH_P_ARP: u16 = 0x0806;
pub const ETH_P_RARP: u16 = 0x8035;
pub const ETH_P_VLAN: u16 = 0x8100;
pub const ETH_P_IPV6: u16 = 0x86DD;

/// Ethernet frame header size
pub const ETH_HDR_SIZE: usize = 14;
pub const ETH_MTU: usize = 1500;
pub const ETH_MIN_SIZE: usize = 60;

/// IP protocol numbers
pub const IPPROTO_ICMP: u8 = 1;
pub const IPPROTO_TCP: u8 = 6;
pub const IPPROTO_UDP: u8 = 17;
pub const IPPROTO_RAW: u8 = 255;

/// IP version
pub const IPVERSION: u8 = 4;

/// IP header length
pub const IP_HDR_SIZE: usize = 20;
pub const IP_MAX_HDR_SIZE: usize = 60;

/// TCP header length
pub const TCP_HDR_SIZE: usize = 20;
pub const TCP_MAX_HDR_SIZE: usize = 60;

/// UDP header length
pub const UDP_HDR_SIZE: usize = 8;

/// Default port numbers
pub const PORT_ECHO: u16 = 7;
pub const PORT_DISCARD: u16 = 9;
pub const PORT_DAYTIME: u16 = 13;
pub const PORT_QOTD: u16 = 17;
pub const PORT_FTP: u16 = 21;
pub const PORT_TELNET: u16 = 23;
pub const PORT_SMTP: u16 = 25;
pub const PORT_DNS: u16 = 53;
pub const PORT_BOOTPS: u16 = 67;
pub const PORT_BOOTPC: u16 = 68;
pub const PORT_HTTP: u16 = 80;
pub const PORT_POP3: u16 = 110;
pub const PORT_NTP: u16 = 123;
pub const PORT_IMAP: u16 = 143;
pub const PORT_HTTPS: u16 = 443;

/// TCP flags
pub const TCP_FLAG_FIN: u8 = 0x01;
pub const TCP_FLAG_SYN: u8 = 0x02;
pub const TCP_FLAG_RST: u8 = 0x04;
pub const TCP_FLAG_PSH: u8 = 0x08;
pub const TCP_FLAG_ACK: u8 = 0x10;
pub const TCP_FLAG_URG: u8 = 0x20;
pub const TCP_FLAG_ECE: u8 = 0x40;
pub const TCP_FLAG_CWR: u8 = 0x80;

/// TCP socket states
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TcpState {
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

impl Default for TcpState {
    fn default() -> Self {
        Self::Closed
    }
}

impl fmt::Display for TcpState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TcpState::Closed => write!(f, "CLOSED"),
            TcpState::Listen => write!(f, "LISTEN"),
            TcpState::SynSent => write!(f, "SYN_SENT"),
            TcpState::SynReceived => write!(f, "SYN_RCVD"),
            TcpState::Established => write!(f, "ESTABLISHED"),
            TcpState::FinWait1 => write!(f, "FIN_WAIT_1"),
            TcpState::FinWait2 => write!(f, "FIN_WAIT_2"),
            TcpState::CloseWait => write!(f, "CLOSE_WAIT"),
            TcpState::Closing => write!(f, "CLOSING"),
            TcpState::LastAck => write!(f, "LAST_ACK"),
            TcpState::TimeWait => write!(f, "TIME_WAIT"),
        }
    }
}

// ─── Data Structures ─────────────────────────────────────────────────────

/// IPv4 address
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ipv4Addr([u8; 4]);

impl Ipv4Addr {
    pub const fn new(a: u8, b: u8, c: u8, d: u8) -> Self {
        Self([a, b, c, d])
    }

    pub const fn from_u32(addr: u32) -> Self {
        Self(addr.to_le_bytes())
    }

    pub const fn to_u32(&self) -> u32 {
        u32::from_le_bytes(self.0)
    }

    pub const fn loopback() -> Self {
        Self([127, 0, 0, 1])
    }

    pub const fn broadcast() -> Self {
        Self([255, 255, 255, 255])
    }

    pub const fn zero() -> Self {
        Self([0, 0, 0, 0])
    }

    pub fn is_loopback(&self) -> bool {
        self.0[0] == 127
    }

    pub fn is_broadcast(&self) -> bool {
        self.0 == [255, 255, 255, 255]
    }

    pub fn is_multicast(&self) -> bool {
        self.0[0] >= 224 && self.0[0] <= 239
    }

    pub fn is_private(&self) -> bool {
        match self.0[0] {
            10 => true,
            172 if self.0[1] >= 16 && self.0[1] <= 31 => true,
            192 if self.0[1] == 168 => true,
            _ => false,
        }
    }

    pub fn is_unspecified(&self) -> bool {
        self.0 == [0, 0, 0, 0]
    }

    pub fn octets(&self) -> [u8; 4] {
        self.0
    }
}

impl fmt::Display for Ipv4Addr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}.{}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

/// MAC address
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MacAddr([u8; 6]);

impl MacAddr {
    pub const fn new(a: u8, b: u8, c: u8, d: u8, e: u8, f: u8) -> Self {
        Self([a, b, c, d, e, f])
    }

    pub const fn broadcast() -> Self {
        Self([0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF])
    }

    pub const fn zero() -> Self {
        Self([0, 0, 0, 0, 0, 0])
    }

    pub fn is_broadcast(&self) -> bool {
        self.0 == [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
    }

    pub fn is_multicast(&self) -> bool {
        self.0[0] & 0x01 != 0
    }

    pub fn octets(&self) -> [u8; 6] {
        self.0
    }
}

impl fmt::Display for MacAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
               self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5])
    }
}

/// Ethernet header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct EthHeader {
    pub dst: [u8; 6],
    pub src: [u8; 6],
    pub ether_type: [u8; 2],
}

impl EthHeader {
    pub fn new(dst: MacAddr, src: MacAddr, ether_type: u16) -> Self {
        Self {
            dst: dst.octets(),
            src: src.octets(),
            ether_type: ether_type.to_be_bytes(),
        }
    }

    pub fn ether_type_u16(&self) -> u16 {
        u16::from_be_bytes(self.ether_type)
    }
}

/// IPv4 header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct IpHeader {
    pub version_ihl: u8,
    pub tos: u8,
    pub length: [u8; 2],
    pub id: [u8; 2],
    pub flags_frag: [u8; 2],
    pub ttl: u8,
    pub protocol: u8,
    pub checksum: [u8; 2],
    pub src: [u8; 4],
    pub dst: [u8; 4],
}

impl IpHeader {
    pub fn new(protocol: u8, src: Ipv4Addr, dst: Ipv4Addr, payload_len: u16) -> Self {
        let total_len = (IP_HDR_SIZE as u16) + payload_len;
        Self {
            version_ihl: (IPVERSION << 4) | (IP_HDR_SIZE as u8 >> 2),
            tos: 0,
            length: total_len.to_be_bytes(),
            id: 0u16.to_be_bytes(),
            flags_frag: 0u16.to_be_bytes(),
            ttl: 64,
            protocol,
            checksum: [0, 0],
            src: src.octets(),
            dst: dst.octets(),
        }
    }

    pub fn src_addr(&self) -> Ipv4Addr {
        Ipv4Addr(self.src)
    }

    pub fn dst_addr(&self) -> Ipv4Addr {
        Ipv4Addr(self.dst)
    }

    pub fn header_len(&self) -> u8 {
        (self.version_ihl & 0x0F) * 4
    }

    pub fn total_len(&self) -> u16 {
        u16::from_be_bytes(self.length)
    }

    pub fn payload_len(&self) -> u16 {
        self.total_len() - self.header_len() as u16
    }

    pub fn calc_checksum(&self) -> u16 {
        let header: *const u8 = self as *const IpHeader as *const u8;
        let len = self.header_len() as usize;
        let mut sum: u32 = 0;
        
        unsafe {
            for i in (0..len).step_by(2) {
                let word = u16::from_be_bytes([*header.add(i), *header.add(i + 1)]);
                sum += word as u32;
            }
        }
        
        while sum > 0xFFFF {
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        
        !(sum as u16)
    }
}

/// TCP header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct TcpHeader {
    pub src_port: [u8; 2],
    pub dst_port: [u8; 2],
    pub seq: [u8; 4],
    pub ack: [u8; 4],
    pub offset_flags: u8,
    pub window: [u8; 2],
    pub checksum: [u8; 2],
    pub urgent: [u8; 2],
}

impl TcpHeader {
    pub fn new(src_port: u16, dst_port: u16, seq: u32, ack: u32) -> Self {
        Self {
            src_port: src_port.to_be_bytes(),
            dst_port: dst_port.to_be_bytes(),
            seq: seq.to_be_bytes(),
            ack: ack.to_be_bytes(),
            offset_flags: (TCP_HDR_SIZE as u8 / 4) << 4,
            window: 65535u16.to_be_bytes(),
            checksum: [0, 0],
            urgent: [0, 0],
        }
    }

    pub fn src_port_u16(&self) -> u16 {
        u16::from_be_bytes(self.src_port)
    }

    pub fn dst_port_u16(&self) -> u16 {
        u16::from_be_bytes(self.dst_port)
    }

    pub fn seq_u32(&self) -> u32 {
        u32::from_be_bytes(self.seq)
    }

    pub fn ack_u32(&self) -> u32 {
        u32::from_be_bytes(self.ack)
    }

    pub fn data_offset(&self) -> u8 {
        (self.offset_flags >> 4) * 4
    }

    pub fn flags(&self) -> u8 {
        self.offset_flags & 0x3F
    }

    pub fn set_flags(&mut self, flags: u8) {
        self.offset_flags = (self.data_offset() / 4) << 4 | (flags & 0x3F);
    }

    pub fn set_data_offset(&mut self, offset: u8) {
        self.offset_flags = (offset / 4) << 4 | (self.flags());
    }

    pub fn window_u16(&self) -> u16 {
        u16::from_be_bytes(self.window)
    }
}

/// UDP header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct UdpHeader {
    pub src_port: [u8; 2],
    pub dst_port: [u8; 2],
    pub length: [u8; 2],
    pub checksum: [u8; 2],
}

impl UdpHeader {
    pub fn new(src_port: u16, dst_port: u16, payload_len: u16) -> Self {
        let total_len = UDP_HDR_SIZE as u16 + payload_len;
        Self {
            src_port: src_port.to_be_bytes(),
            dst_port: dst_port.to_be_bytes(),
            length: total_len.to_be_bytes(),
            checksum: [0, 0],
        }
    }

    pub fn src_port_u16(&self) -> u16 {
        u16::from_be_bytes(self.src_port)
    }

    pub fn dst_port_u16(&self) -> u16 {
        u16::from_be_bytes(self.dst_port)
    }

    pub fn length_u16(&self) -> u16 {
        u16::from_be_bytes(self.length)
    }
}

/// ICMP header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct IcmpHeader {
    pub icmp_type: u8,
    pub code: u8,
    pub checksum: [u8; 2],
    pub rest: [u8; 4],
}

impl IcmpHeader {
    pub fn new(icmp_type: u8, code: u8) -> Self {
        Self {
            icmp_type,
            code,
            checksum: [0, 0],
            rest: [0; 4],
        }
    }

    pub fn calc_checksum(&self, data: &[u8]) -> u16 {
        let mut sum: u32 = (self.icmp_type as u32) + (self.code as u32);
        
        for i in (0..data.len()).step_by(2) {
            if i + 1 < data.len() {
                sum += u16::from_be_bytes([data[i], data[i + 1]]) as u32;
            } else {
                sum += data[i] as u32;
            }
        }
        
        while sum > 0xFFFF {
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        
        !(sum as u16)
    }
}

/// ARP header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct ArpHeader {
    pub hw_type: [u8; 2],
    pub proto_type: [u8; 2],
    pub hw_size: u8,
    pub proto_size: u8,
    pub opcode: [u8; 2],
    pub sender_hw: [u8; 6],
    pub sender_proto: [u8; 4],
    pub target_hw: [u8; 6],
    pub target_proto: [u8; 4],
}

impl ArpHeader {
    pub fn new(hw_type: u16, proto_type: u16, opcode: u16) -> Self {
        Self {
            hw_type: hw_type.to_be_bytes(),
            proto_type: proto_type.to_be_bytes(),
            hw_size: 6,
            proto_size: 4,
            opcode: opcode.to_be_bytes(),
            sender_hw: [0; 6],
            sender_proto: [0; 4],
            target_hw: [0; 6],
            target_proto: [0; 4],
        }
    }

    pub fn opcode_u16(&self) -> u16 {
        u16::from_be_bytes(self.opcode)
    }
}

/// ARP operations
pub const ARP_OP_REQUEST: u16 = 1;
pub const ARP_OP_REPLY: u16 = 2;

/// ICMP types
pub const ICMP_ECHO_REPLY: u8 = 0;
pub const ICMP_DEST_UNREACH: u8 = 3;
pub const ICMP_SOURCE_QUENCH: u8 = 4;
pub const ICMP_REDIRECT: u8 = 5;
pub const ICMP_ECHO_REQUEST: u8 = 8;
pub const ICMP_ROUTER_ADVERT: u8 = 9;
pub const ICMP_ROUTER_SOLICIT: u8 = 10;
pub const ICMP_TIME_EXCEEDED: u8 = 11;
pub const ICMP_PARAM_PROBLEM: u8 = 12;
pub const ICMP_TIMESTAMP_REQUEST: u8 = 13;
pub const ICMP_TIMESTAMP_REPLY: u8 = 14;
pub const ICMP_INFO_REQUEST: u8 = 15;
pub const ICMP_INFO_REPLY: u8 = 16;

// ─── Network Interface ────────────────────────────────────────────────────

/// Network interface configuration
#[derive(Debug, Clone)]
pub struct InterfaceConfig {
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub dns: Ipv4Addr,
    pub mac: MacAddr,
}

impl Default for InterfaceConfig {
    fn default() -> Self {
        Self {
            ip: Ipv4Addr::zero(),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            gateway: Ipv4Addr::zero(),
            dns: Ipv4Addr::new(8, 8, 8, 8),
            mac: MacAddr::zero(),
        }
    }
}

/// Network interface
pub struct Interface {
    pub config: InterfaceConfig,
    pub arp_cache: ArpCache,
    pub rx_queue: PacketQueue,
    pub tx_queue: PacketQueue,
}

impl Interface {
    pub fn new(config: InterfaceConfig) -> Self {
        Self {
            config,
            arp_cache: ArpCache::new(),
            rx_queue: PacketQueue::new(),
            tx_queue: PacketQueue::new(),
        }
    }

    pub fn is_own_ip(&self, ip: Ipv4Addr) -> bool {
        self.config.ip == ip
    }

    pub fn is_broadcast(&self, ip: Ipv4Addr) -> bool {
        ip.is_broadcast() || (ip & self.config.netmask) == (Ipv4Addr::broadcast() & self.config.netmask)
    }

    pub fn is_in_network(&self, ip: Ipv4Addr) -> bool {
        (ip & self.config.netmask) == (self.config.ip & self.config.netmask)
    }
}

/// Bitwise operations for Ipv4Addr
impl core::ops::BitXor for Ipv4Addr {
    type Output = Self;
    fn bitxor(self, rhs: Self) -> Self::Output {
        Self([
            self.0[0] ^ rhs.0[0],
            self.0[1] ^ rhs.0[1],
            self.0[2] ^ rhs.0[2],
            self.0[3] ^ rhs.0[3],
        ])
    }
}

impl core::ops::BitAnd for Ipv4Addr {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self::Output {
        Self([
            self.0[0] & rhs.0[0],
            self.0[1] & rhs.0[1],
            self.0[2] & rhs.0[2],
            self.0[3] & rhs.0[3],
        ])
    }
}

impl core::ops::BitOr for Ipv4Addr {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self([
            self.0[0] | rhs.0[0],
            self.0[1] | rhs.0[1],
            self.0[2] | rhs.0[2],
            self.0[3] | rhs.0[3],
        ])
    }
}

// ─── ARP Cache ────────────────────────────────────────────────────────────

/// ARP cache entry
#[derive(Debug, Clone)]
pub struct ArpEntry {
    pub ip: Ipv4Addr,
    pub mac: MacAddr,
    pub timestamp: u32,
    pub pending: bool,
}

impl ArpEntry {
    pub fn new(ip: Ipv4Addr, mac: MacAddr) -> Self {
        Self {
            ip,
            mac,
            timestamp: 0,
            pending: false,
        }
    }
}

/// ARP cache
pub struct ArpCache {
    entries: [Option<ArpEntry>; 64],
    next_probe: usize,
}

impl ArpCache {
    pub fn new() -> Self {
        Self {
            entries: [const { None }; 64],
            next_probe: 0,
        }
    }

    pub fn lookup(&self, ip: Ipv4Addr) -> Option<MacAddr> {
        for entry in &self.entries {
            if let Some(ref e) = entry {
                if e.ip == ip && !e.pending {
                    return Some(e.mac);
                }
            }
        }
        None
    }

    pub fn insert(&mut self, ip: Ipv4Addr, mac: MacAddr) {
        // Find existing or empty slot
        for entry in &mut self.entries {
            if let Some(ref mut e) = entry {
                if e.ip == ip {
                    e.mac = mac;
                    e.pending = false;
                    e.timestamp = 0;
                    return;
                }
            }
        }
        
        // Insert in empty slot
        for entry in &mut self.entries {
            if entry.is_none() {
                *entry = Some(ArpEntry::new(ip, mac));
                return;
            }
        }
        
        // Replace oldest
        self.entries[self.next_probe] = Some(ArpEntry::new(ip, mac));
        self.next_probe = (self.next_probe + 1) % 64;
    }

    pub fn mark_pending(&mut self, ip: Ipv4Addr) {
        for entry in &mut self.entries {
            if let Some(ref mut e) = entry {
                if e.ip == ip {
                    e.pending = true;
                    return;
                }
            }
        }
    }
}

impl Default for ArpCache {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Packet Queue ─────────────────────────────────────────────────────────

/// Network packet
#[derive(Debug, Clone)]
pub struct Packet {
    pub data: Vec<u8>,
    pub timestamp: u32,
}

impl Packet {
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            timestamp: 0,
        }
    }
}

/// Packet queue
pub struct PacketQueue {
    packets: [Option<Packet>; 256],
    head: usize,
    tail: usize,
    count: usize,
}

impl PacketQueue {
    pub fn new() -> Self {
        Self {
            packets: [const { None }; 256],
            head: 0,
            tail: 0,
            count: 0,
        }
    }

    pub fn push(&mut self, packet: Packet) -> bool {
        if self.count >= 256 {
            return false;
        }
        self.packets[self.tail] = Some(packet);
        self.tail = (self.tail + 1) % 256;
        self.count += 1;
        true
    }

    pub fn pop(&mut self) -> Option<Packet> {
        if self.count == 0 {
            return None;
        }
        let packet = self.packets[self.head].take();
        self.head = (self.head + 1) % 256;
        self.count -= 1;
        packet
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_full(&self) -> bool {
        self.count >= 256
    }
}

impl Default for PacketQueue {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Socket Types ────────────────────────────────────────────────────────

/// Socket type
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SocketType {
    Stream,    // SOCK_STREAM (TCP)
    Datagram,  // SOCK_DGRAM (UDP)
    Raw,       // SOCK_RAW
}

impl Default for SocketType {
    fn default() -> Self {
        Self::Stream
    }
}

/// Socket address
#[derive(Debug, Clone, Copy, Default)]
pub struct SockAddr {
    pub sin_family: u16,
    pub sin_port: u16,
    pub sin_addr: Ipv4Addr,
}

impl SockAddr {
    pub fn new(ip: Ipv4Addr, port: u16) -> Self {
        Self {
            sin_family: 2, // AF_INET
            sin_port: port.to_be(),
            sin_addr: ip,
        }
    }

    pub fn ip(&self) -> Ipv4Addr {
        self.sin_addr
    }

    pub fn port(&self) -> u16 {
        u16::from_be(self.sin_port)
    }
}

/// Socket
#[derive(Debug)]
pub struct Socket {
    pub socket_type: SocketType,
    pub state: TcpState,
    pub local_addr: SockAddr,
    pub remote_addr: SockAddr,
    pub seq: u32,
    pub ack: u32,
    pub rx_buf: Vec<u8>,
    pub tx_buf: Vec<u8>,
    pub timeout: u32,
}

impl Socket {
    pub fn new(socket_type: SocketType) -> Self {
        Self {
            socket_type,
            state: TcpState::Closed,
            local_addr: SockAddr::default(),
            remote_addr: SockAddr::default(),
            seq: 0,
            ack: 0,
            rx_buf: Vec::new(),
            tx_buf: Vec::new(),
            timeout: 30000,
        }
    }

    pub fn bind(&mut self, addr: SockAddr) {
        self.local_addr = addr;
        self.state = if self.socket_type == SocketType::Datagram {
            TcpState::Closed
        } else {
            TcpState::Listen
        };
    }

    pub fn connect(&mut self, addr: SockAddr) {
        self.remote_addr = addr;
        self.seq = 0x12345678; // Initial sequence
        self.state = TcpState::SynSent;
    }

    pub fn listen(&mut self) {
        self.state = TcpState::Listen;
    }

    pub fn accept(&mut self) -> Option<Socket> {
        if self.state == TcpState::Listen {
            let mut sock = Socket::new(self.socket_type);
            sock.state = TcpState::SynReceived;
            sock.local_addr = self.local_addr;
            Some(sock)
        } else {
            None
        }
    }

    pub fn close(&mut self) {
        match self.state {
            TcpState::Established => self.state = TcpState::FinWait1,
            TcpState::CloseWait => self.state = TcpState::LastAck,
            _ => self.state = TcpState::Closed,
        }
    }
}

impl Default for Socket {
    fn default() -> Self {
        Self::new(SocketType::default())
    }
}

// ─── Socket Table ────────────────────────────────────────────────────────

/// Socket table
pub struct SocketTable {
    sockets: [Option<Socket>; 256],
}

impl SocketTable {
    pub fn new() -> Self {
        Self {
            sockets: [const { None }; 256],
        }
    }

    pub fn alloc(&mut self, socket_type: SocketType) -> usize {
        for (i, slot) in self.sockets.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(Socket::new(socket_type));
                return i;
            }
        }
        0xFFFF
    }

    pub fn get(&self, id: usize) -> Option<&Socket> {
        self.sockets.get(id).and_then(|s| s.as_ref())
    }

    pub fn get_mut(&mut self, id: usize) -> Option<&mut Socket> {
        self.sockets.get_mut(id).and_then(|s| s.as_mut())
    }

    pub fn free(&mut self, id: usize) {
        if id < 256 {
            self.sockets[id] = None;
        }
    }

    pub fn find_tcp(&self, local: (Ipv4Addr, u16), remote: (Ipv4Addr, u16)) -> Option<usize> {
        for (i, slot) in self.sockets.iter().enumerate() {
            if let Some(ref sock) = slot {
                if sock.socket_type == SocketType::Stream &&
                   sock.local_addr.ip() == local.0 && sock.local_addr.port() == local.1 &&
                   sock.remote_addr.ip() == remote.0 && sock.remote_addr.port() == remote.1 {
                    return Some(i);
                }
            }
        }
        None
    }

    pub fn find_udp(&self, local: (Ipv4Addr, u16)) -> Option<usize> {
        for (i, slot) in self.sockets.iter().enumerate() {
            if let Some(ref sock) = slot {
                if sock.socket_type == SocketType::Datagram &&
                   sock.local_addr.ip() == local.0 && sock.local_addr.port() == local.1 {
                    return Some(i);
                }
            }
        }
        None
    }
}

impl Default for SocketTable {
    fn default() -> Self {
        Self::new()
    }
}

// ─── DHCP ────────────────────────────────────────────────────────────────

/// DHCP message types
#[derive(Debug, Clone, Copy)]
pub enum DhcpMessageType {
    Discover,
    Offer,
    Request,
    Decline,
    Ack,
    Nak,
    Release,
    Inform,
}

/// DHCP message
#[derive(Debug, Clone)]
pub struct DhcpMessage {
    pub op: u8,
    pub htype: u8,
    pub hlen: u8,
    pub hops: u8,
    pub xid: u32,
    pub secs: u16,
    pub flags: u16,
    pub ciaddr: Ipv4Addr,
    pub yiaddr: Ipv4Addr,
    pub siaddr: Ipv4Addr,
    pub giaddr: Ipv4Addr,
    pub chaddr: [u8; 16],
    pub sname: [u8; 64],
    pub file: [u8; 128],
    pub options: Vec<u8>,
}

impl DhcpMessage {
    pub fn new(xid: u32, msg_type: DhcpMessageType) -> Self {
        Self {
            op: 1, // BOOTREQUEST
            htype: 1, // Ethernet
            hlen: 6,
            hops: 0,
            xid,
            secs: 0,
            flags: 0x8000, // Broadcast
            ciaddr: Ipv4Addr::zero(),
            yiaddr: Ipv4Addr::zero(),
            siaddr: Ipv4Addr::zero(),
            giaddr: Ipv4Addr::zero(),
            chaddr: [0; 16],
            sname: [0; 64],
            file: [0; 128],
            options: Self::build_options(msg_type),
        }
    }

    fn build_options(msg_type: DhcpMessageType) -> Vec<u8> {
        let mut options = Vec::new();
        
        // Magic cookie
        options.extend_from_slice(&[99, 130, 83, 99]);
        
        // DHCP Message Type
        let type_code = match msg_type {
            DhcpMessageType::Discover => 1,
            DhcpMessageType::Offer => 2,
            DhcpMessageType::Request => 3,
            DhcpMessageType::Decline => 4,
            DhcpMessageType::Ack => 5,
            DhcpMessageType::Nak => 6,
            DhcpMessageType::Release => 7,
            DhcpMessageType::Inform => 8,
        };
        options.push(53); // DHCP Message Type
        options.push(1);  // Length
        options.push(type_code);
        
        // End
        options.push(255);
        
        options
    }

    pub fn parse_options(&mut self, data: &[u8]) {
        if data.len() < 4 {
            return;
        }
        
        // Check magic cookie
        if &data[0..4] != &[99, 130, 83, 99] {
            return;
        }
        
        let mut i = 4;
        while i < data.len() {
            if data[i] == 255 {
                break; // End
            }
            if data[i] == 0 {
                i += 1;
                continue; // Pad
            }
            
            if i + 1 >= data.len() {
                break;
            }
            
            let code = data[i];
            let len = data[i + 1] as usize;
            i += 2;
            
            if i + len > data.len() {
                break;
            }
            
            let value = &data[i..i + len];
            self.options.push(code);
            self.options.push(len as u8);
            self.options.extend_from_slice(value);
            
            i += len;
        }
    }

    pub fn get_option(&self, code: u8) -> Option<&[u8]> {
        let mut i = 4;
        while i < self.options.len() {
            if self.options[i] == 255 {
                break;
            }
            if self.options[i] == 0 {
                i += 1;
                continue;
            }
            
            if self.options[i] == code {
                let len = self.options[i + 1] as usize;
                return Some(&self.options[i + 2..i + 2 + len]);
            }
            
            i += 2 + self.options[i + 1] as usize;
        }
        None
    }
}

/// DHCP client state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DhcpState {
    Init,
    Selecting,
    Requesting,
    Bound,
    Renewing,
    Rebinding,
}

impl Default for DhcpState {
    fn default() -> Self {
        Self::Init
    }
}

// DHCP option codes
pub const DHCP_OPTION_SUBNET_MASK: u8 = 1;
pub const DHCP_OPTION_ROUTER: u8 = 3;
pub const DHCP_OPTION_DNS_SERVER: u8 = 6;
pub const DHCP_OPTION_LEASE_TIME: u8 = 51;
pub const DHCP_OPTION_MESSAGE_TYPE: u8 = 53;
pub const DHCP_OPTION_SERVER_ID: u8 = 54;
pub const DHCP_OPTION_RENEWAL_TIME: u8 = 58;
pub const DHCP_OPTION_REBINDING_TIME: u8 = 59;

/// DHCP message types
pub const DHCP_DISCOVER: u8 = 1;
pub const DHCP_OFFER: u8 = 2;
pub const DHCP_REQUEST: u8 = 3;
pub const DHCP_DECLINE: u8 = 4;
pub const DHCP_ACK: u8 = 5;
pub const DHCP_NAK: u8 = 6;

/// DHCP client configuration
#[derive(Debug, Clone)]
pub struct DhcpClientConfig {
    pub timeout: u32,
    pub retries: u32,
    pub lease_time: u32,
}

impl Default for DhcpClientConfig {
    fn default() -> Self {
        Self {
            timeout: 4000,  // 4 seconds
            retries: 3,
            lease_time: 3600,  // 1 hour
        }
    }
}

/// DHCP client
#[derive(Debug)]
pub struct DhcpClient {
    pub state: DhcpState,
    pub xid: u32,
    pub config: DhcpClientConfig,
    pub server_ip: [u8; 4],
    pub offered_ip: [u8; 4],
    pub subnet_mask: [u8; 4],
    pub router: [u8; 4],
    pub dns_servers: Vec<[u8; 4]>,
    pub lease_start: u64,
    pub lease_time: u32,
    pub transaction_start: u64,
}

impl DhcpClient {
    /// Create a new DHCP client
    pub fn new() -> Self {
        Self {
            state: DhcpState::Init,
            xid: 0,
            config: DhcpClientConfig::default(),
            server_ip: [0, 0, 0, 0],
            offered_ip: [0, 0, 0, 0],
            subnet_mask: [255, 255, 255, 0],
            router: [0, 0, 0, 0],
            dns_servers: Vec::new(),
            lease_start: 0,
            lease_time: 0,
            transaction_start: 0,
        }
    }

    /// Start DHCP negotiation
    pub fn start(&mut self) {
        self.state = DhcpState::Init;
        self.xid = rand_xid();
        self.transaction_start = 0; // Would use real time
        info!("net: DHCP client starting (xid={:08x})", self.xid);
    }

    /// Generate random transaction ID
    fn generate_xid(&mut self) {
        self.xid = rand_xid();
    }

    /// Build DHCP Discover message
    pub fn build_discover(&self) -> DhcpMessage {
        DhcpMessage::new(self.xid, DhcpMessageType::Discover)
    }

    /// Build DHCP Request message
    pub fn build_request(&self, server_ip: [u8; 4], requested_ip: [u8; 4]) -> DhcpMessage {
        let mut msg = DhcpMessage::new(self.xid, DhcpMessageType::Request);
        // Add requested IP option
        msg.options.extend_from_slice(&[DHCP_OPTION_SERVER_ID, 4]);
        msg.options.extend_from_slice(&server_ip);
        msg
    }

    /// Parse DHCP Offer/ACK response
    pub fn parse_response(&mut self, data: &[u8]) -> bool {
        if data.len() < 240 {
            return false;
        }

        // Check magic cookie
        if &data[236..240] != &[99, 130, 83, 99] {
            return false;
        }

        // Get offered IP from yiaddr
        self.offered_ip = [data[16], data[17], data[18], data[19]];

        // Parse options
        let mut i = 240;
        while i < data.len() {
            if data[i] == 255 {
                break;
            }
            if data[i] == 0 {
                i += 1;
                continue;
            }

            if i + 1 >= data.len() {
                break;
            }

            let code = data[i];
            let len = data[i + 1] as usize;
            i += 2;

            if i + len > data.len() {
                break;
            }

            match code {
                DHCP_OPTION_MESSAGE_TYPE => {
                    let msg_type = data[i];
                    match msg_type {
                        DHCP_OFFER => {
                            self.state = DhcpState::Selecting;
                            info!("net: DHCP offer from server");
                        }
                        DHCP_ACK => {
                            self.state = DhcpState::Bound;
                            info!("net: DHCP ack received");
                        }
                        DHCP_NAK => {
                            info!("net: DHCP nak received, restarting");
                            self.state = DhcpState::Init;
                            return false;
                        }
                        _ => {}
                    }
                }
                DHCP_OPTION_SERVER_ID => {
                    self.server_ip = [data[i], data[i + 1], data[i + 2], data[i + 3]];
                    info!("net: DHCP server: {:}.{:}.{:}.{:}",
                          self.server_ip[0], self.server_ip[1],
                          self.server_ip[2], self.server_ip[3]);
                }
                DHCP_OPTION_SUBNET_MASK => {
                    self.subnet_mask = [data[i], data[i + 1], data[i + 2], data[i + 3]];
                }
                DHCP_OPTION_ROUTER => {
                    self.router = [data[i], data[i + 1], data[i + 2], data[i + 3]];
                }
                DHCP_OPTION_LEASE_TIME => {
                    if len == 4 {
                        self.lease_time = ((data[i] as u32) << 24)
                            | ((data[i + 1] as u32) << 16)
                            | ((data[i + 2] as u32) << 8)
                            | (data[i + 3] as u32);
                    }
                }
                _ => {}
            }

            i += len;
        }

        true
    }

    /// Get current IP configuration
    pub fn get_config(&self) -> Option<([u8; 4], [u8; 4], [u8; 4])> {
        if self.state == DhcpState::Bound && self.offered_ip != [0, 0, 0, 0] {
            Some((self.offered_ip, self.subnet_mask, self.router))
        } else {
            None
        }
    }

    /// Check if lease is valid
    pub fn is_bound(&self) -> bool {
        self.state == DhcpState::Bound && self.offered_ip != [0, 0, 0, 0]
    }
}

impl Default for DhcpClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Generate random transaction ID
fn rand_xid() -> u32 {
    // Simple pseudo-random - in real impl would use better RNG
    static COUNTER: Mutex<u32> = Mutex::new(0x12345678);
    let mut c = COUNTER.lock();
    *c = c.wrapping_mul(1103515245).wrapping_add(12345);
    *c
}

// ─── Protocol Constants ───────────────────────────────────────────────────

/// DNS header
#[derive(Debug, Clone)]
#[repr(C)]
pub struct DnsHeader {
    pub id: [u8; 2],
    pub flags: [u8; 2],
    pub qdcount: [u8; 2],
    pub ancount: [u8; 2],
    pub nscount: [u8; 2],
    pub arcount: [u8; 2],
}

impl DnsHeader {
    pub fn new(id: u16) -> Self {
        Self {
            id: id.to_be_bytes(),
            flags: 0x0100u16.to_be_bytes(), // Standard query
            qdcount: 1u16.to_be_bytes(),
            ancount: [0, 0],
            nscount: [0, 0],
            arcount: [0, 0],
        }
    }

    pub fn id_u16(&self) -> u16 {
        u16::from_be_bytes(self.id)
    }
}

/// DNS question
#[derive(Debug, Clone)]
pub struct DnsQuestion {
    pub qname: Vec<u8>,
    pub qtype: u16,
    pub qclass: u16,
}

impl DnsQuestion {
    pub fn new(domain: &str, qtype: u16) -> Self {
        let mut qname = Vec::new();
        for part in domain.split('.') {
            qname.push(part.len() as u8);
            qname.extend_from_slice(part.as_bytes());
        }
        qname.push(0); // Null terminator
        
        Self {
            qname,
            qtype,
            qclass: 1, // IN (Internet)
        }
    }
}

/// DNS resource record type
pub const DNS_TYPE_A: u16 = 1;
pub const DNS_TYPE_NS: u16 = 2;
pub const DNS_TYPE_CNAME: u16 = 5;
pub const DNS_TYPE_SOA: u16 = 6;
pub const DNS_TYPE_PTR: u16 = 12;
pub const DNS_TYPE_HINFO: u16 = 13;
pub const DNS_TYPE_MX: u16 = 15;
pub const DNS_TYPE_TXT: u16 = 16;
pub const DNS_TYPE_AAAA: u16 = 28;
pub const DNS_TYPE_SRV: u16 = 33;

// ─── DNS Client ─────────────────────────────────────────────────────────

/// DNS cache entry
#[derive(Debug, Clone)]
pub struct DnsCacheEntry {
    pub name: Vec<u8>,
    pub addresses: Vec<[u8; 4]>,
    pub timestamp: u64,
    pub ttl: u32,
}

/// DNS cache
pub struct DnsCache {
    entries: [Option<DnsCacheEntry>; 64],
}

impl DnsCache {
    pub const fn new() -> Self {
        Self {
            entries: [const { None }; 64],
        }
    }

    /// Look up a domain name in cache
    pub fn lookup(&self, name: &[u8]) -> Option<Vec<[u8; 4]>> {
        for entry in &self.entries {
            if let Some(ref e) = entry {
                if &e.name == name {
                    return Some(e.addresses.clone());
                }
            }
        }
        None
    }

    /// Add an entry to cache
    pub fn add(&mut self, name: Vec<u8>, addresses: Vec<[u8; 4]>, ttl: u32) {
        // Find existing or empty slot
        for entry in &mut self.entries {
            if let Some(ref mut e) = entry {
                if e.name == name {
                    e.addresses = addresses;
                    e.timestamp = 0; // Would use real time
                    e.ttl = ttl;
                    return;
                }
            }
        }

        // Insert in empty slot
        for entry in &mut self.entries {
            if entry.is_none() {
                *entry = Some(DnsCacheEntry {
                    name,
                    addresses,
                    timestamp: 0,
                    ttl,
                });
                return;
            }
        }

        // Replace first entry if cache is full
        self.entries[0] = Some(DnsCacheEntry {
            name,
            addresses,
            timestamp: 0,
            ttl,
        });
    }
}

impl Default for DnsCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Global DNS cache
static DNS_CACHE: Mutex<DnsCache> = Mutex::new(DnsCache::new());

/// DNS client for resolving domain names
pub struct DnsClient {
    pub server: [u8; 4],
    pub port: u16,
    pub transaction_id: u16,
    pub pending_queries: PendingDnsQueryTable,
}

/// Pending DNS query
#[derive(Debug, Clone)]
pub struct PendingDnsQuery {
    pub name: Vec<u8>,
    pub query_type: u16,
    pub timestamp: u64,
    pub callback: Option<fn(Vec<[u8; 4]>)>,
}

/// Pending DNS query table
pub struct PendingDnsQueryTable {
    queries: [Option<PendingDnsQuery>; 16],
}

impl PendingDnsQueryTable {
    pub const fn new() -> Self {
        Self {
            queries: [const { None }; 16],
        }
    }

    /// Add a pending query
    pub fn add(&mut self, id: u16, query: PendingDnsQuery) -> Option<usize> {
        for (i, slot) in self.queries.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(query);
                return Some(i);
            }
        }
        None
    }

    /// Remove a completed query
    pub fn remove(&mut self, id: u16) -> Option<PendingDnsQuery> {
        for slot in &mut self.queries {
            if let Some(ref q) = slot {
                if q.timestamp == id as u64 {
                    return slot.take();
                }
            }
        }
        None
    }
}

impl Default for PendingDnsQueryTable {
    fn default() -> Self {
        Self::new()
    }
}

impl DnsClient {
    /// Create a new DNS client
    pub fn new(server: [u8; 4]) -> Self {
        Self {
            server,
            port: 53,
            transaction_id: 0,
            pending_queries: PendingDnsQueryTable::new(),
        }
    }

    /// Build a DNS query packet
    pub fn build_query(&mut self, name: &str) -> Vec<u8> {
        self.transaction_id = self.transaction_id.wrapping_add(1);
        
        let mut packet = Vec::new();
        
        // Transaction ID
        packet.push((self.transaction_id >> 8) as u8);
        packet.push(self.transaction_id as u8);
        
        // Flags: standard query, recursion desired
        packet.push(0x01);
        packet.push(0x00);
        
        // QDCOUNT: 1 question
        packet.push(0x00);
        packet.push(0x01);
        
        // ANCOUNT, NSCOUNT, ARCOUNT: 0
        packet.push(0);
        packet.push(0);
        packet.push(0);
        packet.push(0);
        packet.push(0);
        packet.push(0);
        
        // Question name
        for part in name.split('.') {
            packet.push(part.len() as u8);
            packet.extend_from_slice(part.as_bytes());
        }
        packet.push(0); // Null terminator
        
        // Question type (A = 1)
        packet.push(0x00);
        packet.push(DNS_TYPE_A as u8);
        
        // Question class (IN = 1)
        packet.push(0x00);
        packet.push(0x01);
        
        packet
    }

    /// Parse DNS response
    pub fn parse_response(&self, packet: &[u8]) -> Option<Vec<[u8; 4]>> {
        if packet.len() < 12 {
            return None;
        }

        // Check transaction ID matches
        let resp_id = ((packet[0] as u16) << 8) | (packet[1] as u16);
        if resp_id != self.transaction_id {
            return None;
        }

        // Check response code (should be 0 for success)
        let rcode = packet[3] & 0x0F;
        if rcode != 0 {
            info!("net: DNS query failed with code {}", rcode);
            return None;
        }

        // Get answer count
        let ancount = ((packet[6] as u16) << 8) | (packet[7] as u16);
        if ancount == 0 {
            return None;
        }

        // Find question section (skip header + question)
        let mut offset = 12;
        
        // Skip question name
        while offset < packet.len() && packet[offset] != 0 {
            let label_len = packet[offset] as usize;
            if label_len > 63 {
                // Compression pointer
                offset += 2;
                break;
            }
            offset += label_len + 1;
        }
        offset += 5; // Skip null byte + QTYPE + QCLASS

        // Parse answers
        let mut addresses = Vec::new();
        for _ in 0..ancount {
            if offset >= packet.len() {
                break;
            }

            // Skip name (could be compressed)
            let name_len = self.skip_name(packet, offset);
            if name_len == 0 {
                break;
            }
            offset += name_len;

            if offset + 10 > packet.len() {
                break;
            }

            // Check type (should be A = 1)
            let atype = ((packet[offset] as u16) << 8) | (packet[offset + 1] as u16);
            offset += 2;

            // Skip class, TTL
            offset += 6;

            // Get data length
            let rdlen = ((packet[offset] as u16) << 8) | (packet[offset + 1] as u16);
            offset += 2;

            if atype == DNS_TYPE_A && rdlen == 4 {
                let addr: [u8; 4] = [packet[offset], packet[offset + 1], packet[offset + 2], packet[offset + 3]];
                addresses.push(addr);
            }

            offset += rdlen as usize;
        }

        if addresses.is_empty() {
            None
        } else {
            Some(addresses)
        }
    }

    /// Skip a DNS name and return its length
    fn skip_name(&self, packet: &[u8], mut offset: usize) -> usize {
        let start = offset;
        while offset < packet.len() {
            let c = packet[offset];
            if c == 0 {
                return offset - start + 1;
            }
            if c >= 0xC0 {
                // Compression pointer
                return 2;
            }
            let label_len = c as usize;
            offset += label_len + 1;
        }
        0
    }

    /// Resolve a domain name (blocking for now)
    pub fn resolve(&mut self, name: &str) -> Option<[u8; 4]> {
        // Check cache first
        {
            let cache = DNS_CACHE.lock();
            if let Some(addrs) = cache.lookup(name.as_bytes()) {
                if !addrs.is_empty() {
                    info!("net: DNS cache hit for {}", name);
                    return Some(addrs[0]);
                }
            }
        }

        // Build and send query
        let query = self.build_query(name);
        info!("net: DNS query for {} (id={})", name, self.transaction_id);

        // In a full implementation, this would:
        // 1. Send the query via UDP
        // 2. Wait for response
        // 3. Parse and cache result
        // For now, return None (would need async support)
        
        None
    }
}

impl Default for DnsClient {
    fn default() -> Self {
        Self::new([8, 8, 8, 8]) // Default to Google DNS
    }
}

/// Look up domain name in DNS cache
pub fn dns_cache_lookup(name: &[u8]) -> Option<Vec<[u8; 4]>> {
    DNS_CACHE.lock().lookup(name)
}

/// Add entry to DNS cache
pub fn dns_cache_add(name: Vec<u8>, addresses: Vec<[u8; 4]>, ttl: u32) {
    DNS_CACHE.lock().add(name, addresses, ttl);
}
