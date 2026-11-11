//! BSD Socket support for VFS.
//!
//! This module implements the socket layer of VFS, providing BSD socket API
//! support for network applications. It integrates with the net crate for
//! actual socket operations and provides vnode-like interface for file descriptors.

use spin::{Lazy, Mutex};
use common::error::Error;
use crate::vnode;
use crate::filedes;
use crate::comm::errors as errors;

/// Maximum number of sockets per process
pub const MAX_SOCKETS: usize = 64;

/// Maximum backlog for listen sockets
pub const SOMAXCONN: usize = 128;

/// Socket types
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SocketType {
    Stream,   // SOCK_STREAM - TCP
    Datagram, // SOCK_DGRAM - UDP
    Raw,      // SOCK_RAW - raw IP
    SeqPacket, // SOCK_SEQPACKET - sequenced packet socket
}

impl SocketType {
    pub fn from_raw(stype: u32) -> Option<Self> {
        match stype & 0xFFFF {
            1 => Some(SocketType::Stream),
            2 => Some(SocketType::Datagram),
            3 => Some(SocketType::Raw),
            5 => Some(SocketType::SeqPacket),
            _ => None,
        }
    }

    pub fn to_raw(&self) -> u32 {
        match self {
            SocketType::Stream => 1,
            SocketType::Datagram => 2,
            SocketType::Raw => 3,
            SocketType::SeqPacket => 5,
        }
    }
}

/// Address families
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AddressFamily {
    Unspecified,  // AF_UNSPEC
    Unix,        // AF_UNIX / AF_LOCAL
    INET,        // AF_INET - IPv4
    INET6,       // AF_INET6 - IPv6
}

impl AddressFamily {
    pub fn from_raw(family: u32) -> Option<Self> {
        match family {
            0 => Some(AddressFamily::Unspecified),
            1 => Some(AddressFamily::Unix),
            2 => Some(AddressFamily::INET),
            10 => Some(AddressFamily::INET6),
            _ => None,
        }
    }

    pub fn to_raw(&self) -> u32 {
        match self {
            AddressFamily::Unspecified => 0,
            AddressFamily::Unix => 1,
            AddressFamily::INET => 2,
            AddressFamily::INET6 => 10,
        }
    }
}

/// Socket protocol
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SocketProtocol {
    IPPROTO_IP,    // 0
    IPPROTO_ICMP,  // 1
    IPPROTO_TCP,   // 6
    IPPROTO_UDP,   // 17
    IPPROTO_ICMPV6, // 58
    Other(u32),
}

impl SocketProtocol {
    pub fn from_raw(proto: u32) -> Self {
        match proto {
            0 => SocketProtocol::IPPROTO_IP,
            1 => SocketProtocol::IPPROTO_ICMP,
            6 => SocketProtocol::IPPROTO_TCP,
            17 => SocketProtocol::IPPROTO_UDP,
            58 => SocketProtocol::IPPROTO_ICMPV6,
            other => SocketProtocol::Other(other),
        }
    }

    pub fn to_raw(&self) -> u32 {
        match self {
            SocketProtocol::IPPROTO_IP => 0,
            SocketProtocol::IPPROTO_ICMP => 1,
            SocketProtocol::IPPROTO_TCP => 6,
            SocketProtocol::IPPROTO_UDP => 17,
            SocketProtocol::IPPROTO_ICMPV6 => 58,
            SocketProtocol::Other(p) => *p,
        }
    }
}

/// Socket state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SocketState {
    Free,
    Unconnected,
    Connecting,
    Connected,
    Listening,
    Bound,
    Closing,
}

/// IPv4 address structure (sockaddr_in)
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct SockaddrIn {
    pub sin_family: u16,
    pub sin_port: u16,
    pub sin_addr: u32,
    pub sin_zero: [u8; 8],
}

impl SockaddrIn {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_parts(family: u16, port: u16, addr: [u8; 4]) -> Self {
        let addr_val = ((addr[0] as u32) << 0)
            | ((addr[1] as u32) << 8)
            | ((addr[2] as u32) << 16)
            | ((addr[3] as u32) << 24);
        Self {
            sin_family: family,
            sin_port: port.to_be(),
            sin_addr: addr_val,
            sin_zero: [0; 8],
        }
    }

    pub fn get_addr(&self) -> [u8; 4] {
        [
            (self.sin_addr & 0xFF) as u8,
            ((self.sin_addr >> 8) & 0xFF) as u8,
            ((self.sin_addr >> 16) & 0xFF) as u8,
            ((self.sin_addr >> 24) & 0xFF) as u8,
        ]
    }

    pub fn get_port(&self) -> u16 {
        u16::from_be(self.sin_port)
    }

    pub fn is_loopback(&self) -> bool {
        let addr = self.get_addr();
        addr[0] == 127
    }

    pub fn is_unspecified(&self) -> bool {
        self.sin_addr == 0
    }

    pub fn to_string(&self) -> [u8; 22] {
        let mut result = [0u8; 22];
        let addr = self.get_addr();
        let mut pos = 0;
        
        // IP address
        pos += itoa(addr[0] as u32, &mut result[pos..]);
        result[pos] = b'.'; pos += 1;
        pos += itoa(addr[1] as u32, &mut result[pos..]);
        result[pos] = b'.'; pos += 1;
        pos += itoa(addr[2] as u32, &mut result[pos..]);
        result[pos] = b'.'; pos += 1;
        pos += itoa(addr[3] as u32, &mut result[pos..]);
        
        // Port
        result[pos] = b':'; pos += 1;
        let port = u16::from_be(self.sin_port);
        pos += itoa(port as u32, &mut result[pos..]);
        
        result
    }
}

/// Unix domain address structure (sockaddr_un)
#[derive(Debug, Clone)]
#[repr(C)]
pub struct SockaddrUn {
    pub sun_family: u16,
    pub sun_path: [u8; 108],
}

impl Default for SockaddrUn {
    fn default() -> Self {
        Self {
            sun_family: 1, // AF_UNIX
            sun_path: [0u8; 108],
        }
    }
}

/// Generic socket address
#[derive(Debug, Clone)]
pub enum Sockaddr {
    Inet(SockaddrIn),
    Un(Option<SockaddrUn>),
    Unknown,
}

/// Socket options
pub mod sockopts {
    use super::*;
    
    // Socket level options (SOL_SOCKET)
    pub const SO_REUSEADDR: u32 = 0x0004;
    pub const SO_KEEPALIVE: u32 = 0x0008;
    pub const SO_DONTROUTE: u32 = 0x0010;
    pub const SO_BROADCAST: u32 = 0x0020;
    pub const SO_LINGER: u32 = 0x0080;
    pub const SO_OOBINLINE: u32 = 0x0100;
    pub const SO_SNDBUF: u32 = 0x1001;
    pub const SO_RCVBUF: u32 = 0x1002;
    pub const SO_SNDLOWAT: u32 = 0x1003;
    pub const SO_RCVLOWAT: u32 = 0x1004;
    pub const SO_SNDTIMEO: u32 = 0x1005;
    pub const SO_RCVTIMEO: u32 = 0x1006;
    pub const SO_ERROR: u32 = 0x1007;
    pub const SO_TYPE: u32 = 0x1008;
    pub const SO_PROTOCOL: u32 = 0x1028;
    pub const SO_DOMAIN: u32 = 0x1029;
    
    // IP level options
    pub const IP_TOS: u32 = 1;
    pub const IP_TTL: u32 = 2;
    pub const IP_HDRINCL: u32 = 3;
    pub const IP_OPTIONS: u32 = 4;
    pub const IP_MULTICAST_IF: u32 = 9;
    pub const IP_MULTICAST_TTL: u32 = 10;
    pub const IP_MULTICAST_LOOP: u32 = 11;
    
    // TCP level options
    pub const TCP_NODELAY: u32 = 1;
    pub const TCP_KEEPIDLE: u32 = 4;
    pub const TCP_KEEPINTVL: u32 = 5;
    pub const TCP_KEEPCNT: u32 = 6;
}

/// Socket flags
pub mod sockflags {
    pub const SOCK_NONBLOCK: u32 = 0o4000;
    pub const SOCK_CLOEXEC: u32 = 0o2000000;
    pub const SOCK_NOSIGPIPE: u32 = 0o10000;
}

/// Socket endpoint structure
#[derive(Debug, Clone)]
pub struct SocketEndpoint {
    pub socket_type: SocketType,
    pub protocol: SocketProtocol,
    pub domain: AddressFamily,
    pub state: SocketState,
    pub local_addr: SockaddrIn,
    pub remote_addr: SockaddrIn,
    pub bound: bool,
    pub backlog: usize,
    pub refcount: u32,
    /// Non-blocking flag
    pub non_blocking: bool,
    /// Close-on-exec flag
    pub cloexec: bool,
    /// Socket options
    pub options: SocketOptions,
}

#[derive(Debug, Clone, Default)]
pub struct SocketOptions {
    pub reuse_addr: bool,
    pub keep_alive: bool,
    pub broadcast: bool,
    pub linger: Option<u32>,
    pub snd_buf: usize,
    pub rcv_buf: usize,
    pub rcv_lowat: usize,
    pub snd_lowat: usize,
}

impl Default for SocketEndpoint {
    fn default() -> Self {
        Self {
            socket_type: SocketType::Stream,
            protocol: SocketProtocol::IPPROTO_TCP,
            domain: AddressFamily::INET,
            state: SocketState::Unconnected,
            local_addr: SockaddrIn::default(),
            remote_addr: SockaddrIn::default(),
            bound: false,
            backlog: 0,
            refcount: 1,
            non_blocking: false,
            cloexec: false,
            options: SocketOptions::default(),
        }
    }
}

impl SocketEndpoint {
    pub fn new_stream(domain: AddressFamily) -> Self {
        Self {
            socket_type: SocketType::Stream,
            protocol: SocketProtocol::IPPROTO_TCP,
            domain,
            state: SocketState::Unconnected,
            options: SocketOptions {
                snd_buf: 16384,
                rcv_buf: 16384,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub fn new_datagram(domain: AddressFamily) -> Self {
        Self {
            socket_type: SocketType::Datagram,
            protocol: SocketProtocol::IPPROTO_UDP,
            domain,
            state: SocketState::Unconnected,
            options: SocketOptions {
                snd_buf: 32768,
                rcv_buf: 32768,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub fn new_raw(domain: AddressFamily, protocol: SocketProtocol) -> Self {
        Self {
            socket_type: SocketType::Raw,
            protocol,
            domain,
            state: SocketState::Unconnected,
            ..Default::default()
        }
    }

    pub fn is_connected(&self) -> bool {
        self.state == SocketState::Connected
    }

    pub fn is_listening(&self) -> bool {
        self.state == SocketState::Listening
    }

    pub fn is_bound(&self) -> bool {
        self.bound || self.state == SocketState::Bound
    }

    pub fn can_accept(&self) -> bool {
        self.state == SocketState::Listening
    }

    pub fn can_connect(&self) -> bool {
        matches!(self.state, SocketState::Unconnected | SocketState::Bound)
    }
}

/// Socket table entry
#[derive(Debug, Clone)]
pub struct SocketEntry {
    pub in_use: bool,
    pub socket: SocketEndpoint,
    pub fd: Option<usize>,  // Associated file descriptor, if any
}

impl Default for SocketEntry {
    fn default() -> Self {
        Self {
            in_use: false,
            socket: SocketEndpoint::default(),
            fd: None,
        }
    }
}

impl SocketEntry {
    /// Mutable access to the embedded socket endpoint.
    pub fn socket_mut(&mut self) -> &mut SocketEndpoint {
        &mut self.socket
    }
}

/// Global socket table
// `SocketEntry::default()` is not const; build the table lazily.
static SOCKET_TABLE: Lazy<Mutex<[SocketEntry; MAX_SOCKETS]>> =
    Lazy::new(|| Mutex::new(core::array::from_fn(|_| SocketEntry::default())));

/// Process socket mappings
static PROC_SOCKETS: Mutex<[[Option<usize>; MAX_SOCKETS]; 256]> =
    Mutex::new([[const { None }; MAX_SOCKETS]; 256]);

// Helper function for integer to ASCII
fn itoa(mut value: u32, buf: &mut [u8]) -> usize {
    if value == 0 {
        if !buf.is_empty() {
            buf[0] = b'0';
            return 1;
        }
        return 0;
    }
    
    let mut len = 0;
    let mut temp = value;
    while temp > 0 && len < buf.len() {
        buf[buf.len() - 1 - len] = b'0' + (temp % 10) as u8;
        temp /= 10;
        len += 1;
    }
    
    // Reverse the digits
    for i in 0..len / 2 {
        buf.swap(i, len - 1 - i);
    }
    
    len
}

// ============================================================================
// Initialization
// ============================================================================

pub fn init() {
    let table = SOCKET_TABLE.lock();
    let count = table.iter().filter(|e| e.in_use).count();
    common::info!("vfs: socket subsystem initialized (max sockets={}, active={})", 
                  MAX_SOCKETS, count);
}

// ============================================================================
// Socket Operations
// ============================================================================

/// Create a new socket
/// 
/// # Arguments
/// * `domain` - Address family (AF_INET, AF_INET6, AF_UNIX, etc.)
/// * `socket_type` - Socket type (SOCK_STREAM, SOCK_DGRAM, SOCK_RAW)
/// * `protocol` - Specific protocol (0 for default)
/// * `flags` - Socket flags (SOCK_NONBLOCK, SOCK_CLOEXEC)
///
/// # Returns
/// * `Ok(socket_idx)` - Index into socket table
/// * `Err(errno)` - Error code
pub fn socket(domain: u32, socket_type: u32, protocol: u32, flags: u32) -> Result<usize, i32> {
    let domain = AddressFamily::from_raw(domain)
        .ok_or(errors::EAFNOSUPPORT)?;
    
    let stype = SocketType::from_raw(socket_type)
        .ok_or(errors::EPROTOTYPE)?;
    
    let proto = SocketProtocol::from_raw(protocol);
    
    // Check if socket type is supported for this domain
    match (domain, stype) {
        (AddressFamily::INET | AddressFamily::INET6, SocketType::SeqPacket) => {
            return Err(errors::EPROTOTYPE);
        }
        _ => {}
    }
    
    // Allocate socket slot
    let mut table = SOCKET_TABLE.lock();
    let socket_idx = table.iter_mut()
        .position(|e| !e.in_use)
        .ok_or(errors::EMFILE)?;
    
    // Create socket endpoint
    let sock = match stype {
        SocketType::Stream => SocketEndpoint::new_stream(domain),
        SocketType::Datagram => SocketEndpoint::new_datagram(domain),
        SocketType::Raw => SocketEndpoint::new_raw(domain, proto),
        SocketType::SeqPacket => SocketEndpoint::new_stream(domain), // Treat as stream for now
    };
    
    // Apply flags
    let mut sock = sock;
    sock.non_blocking = (flags & sockflags::SOCK_NONBLOCK) != 0;
    sock.cloexec = (flags & sockflags::SOCK_CLOEXEC) != 0;
    
    table[socket_idx] = SocketEntry {
        in_use: true,
        socket: sock,
        fd: None,
    };
    
    common::info!("vfs: socket created idx={} domain={:?} type={:?} proto={:?}",
                  socket_idx, domain, stype, proto);
    
    Ok(socket_idx)
}

/// Close a socket
pub fn close(socket_idx: usize) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    if !table[socket_idx].in_use {
        return Err(errors::EBADF);
    }
    
    // Remove from process socket table
    for proc_table in PROC_SOCKETS.lock().iter_mut() {
        for slot in proc_table.iter_mut() {
            if *slot == Some(socket_idx) {
                *slot = None;
            }
        }
    }
    
    table[socket_idx].in_use = false;
    table[socket_idx].fd = None;
    
    common::info!("vfs: socket closed idx={}", socket_idx);
    Ok(())
}

/// Bind socket to address
pub fn bind(socket_idx: usize, addr: &SockaddrIn) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    let sock = table[socket_idx].socket_mut();
    
    if !(sock.state == SocketState::Unconnected) {
        return Err(errors::EINVAL);
    }
    
    // Validate address
    if addr.sin_family != sock.domain.to_raw() as u16 && addr.sin_family != 0 {
        return Err(errors::EAFNOSUPPORT);
    }
    
    // Set local address
    sock.local_addr = *addr;
    sock.bound = true;
    sock.state = SocketState::Bound;
    
    common::info!("vfs: socket bind idx={} addr={:?}", socket_idx, addr);
    Ok(())
}

/// Listen for connections
pub fn listen(socket_idx: usize, backlog: i32) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    let sock = table[socket_idx].socket_mut();
    
    if sock.socket_type != SocketType::Stream {
        return Err(errors::EOPNOTSUPP);
    }
    
    if !sock.can_connect() && sock.state != SocketState::Bound {
        return Err(errors::EINVAL);
    }
    
    // Set backlog (POSIX: SOMAXCONN clamps the user-supplied value)
    let somax = SOMAXCONN;
    sock.backlog = if backlog <= 0 {
        somax
    } else {
        (backlog as usize).min(somax)
    };
    
    sock.state = SocketState::Listening;
    
    common::info!("vfs: socket listen idx={} backlog={}", socket_idx, sock.backlog);
    Ok(())
}

/// Accept a connection
pub fn accept(socket_idx: usize, non_blocking: bool) -> Result<usize, i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    // Copy the listening socket's parameters up front: the table is then
    // only borrowed immutably to find a free slot, and the mutable borrow
    // of the listener has ended.
    let (sock_type, sock_state, domain, local_addr, remote_addr) = {
        let sock = &table[socket_idx].socket;
        (sock.socket_type, sock.state, sock.domain, sock.local_addr, sock.remote_addr)
    };
    
    if sock_type != SocketType::Stream {
        return Err(errors::EOPNOTSUPP);
    }
    
    if sock_state != SocketState::Listening {
        return Err(errors::EINVAL);
    }
    
    // For now, we don't have pending connection queue
    // In a real implementation, this would check for pending connections
    if !non_blocking {
        // Would block waiting for connection
        return Err(errors::EAGAIN);
    }
    
    // Find free socket slot
    let new_idx = table.iter()
        .position(|e| !e.in_use)
        .ok_or(errors::EMFILE)?;
    
    // Create new connected socket
    let mut new_sock = SocketEndpoint::new_stream(domain);
    new_sock.local_addr = local_addr;
    new_sock.remote_addr = remote_addr;
    new_sock.state = SocketState::Connected;
    new_sock.non_blocking = non_blocking;
    
    table[new_idx] = SocketEntry {
        in_use: true,
        socket: new_sock,
        fd: None,
    };
    
    common::info!("vfs: socket accept idx={} new_idx={}", socket_idx, new_idx);
    Ok(new_idx)
}

/// Connect to remote address
pub fn connect(socket_idx: usize, addr: &SockaddrIn) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    let sock = table[socket_idx].socket_mut();
    
    if !sock.can_connect() {
        if sock.is_connected() {
            return Err(errors::EISCONN);
        }
        return Err(errors::EINVAL);
    }
    
    // For datagram sockets, just set the default destination
    if sock.socket_type == SocketType::Datagram {
        sock.remote_addr = *addr;
        sock.state = SocketState::Connected;
        return Ok(());
    }
    
    // For stream sockets, attempt connection
    // In a real implementation, this would initiate TCP handshake
    sock.remote_addr = *addr;
    
    // If socket is non-blocking, return EINPROGRESS
    if sock.non_blocking {
        sock.state = SocketState::Connecting;
        return Err(errors::EINPROGRESS);
    }
    
    // For blocking sockets, connection succeeds immediately in this simplified implementation
    sock.state = SocketState::Connected;
    
    common::info!("vfs: socket connect idx={} addr={:?}", socket_idx, addr);
    Ok(())
}

/// Shutdown socket
pub fn shutdown(socket_idx: usize, how: i32) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    let sock = table[socket_idx].socket_mut();
    
    match how {
        0 => { /* SHUT_RD - further receives disallowed */ }
        1 => { /* SHUT_WR - further sends disallowed */ }
        2 => { /* SHUT_RDWR - further sends and receives disallowed */ }
        _ => return Err(errors::EINVAL),
    }
    
    if !sock.is_connected() && !sock.is_listening() {
        return Err(errors::ENOTCONN);
    }
    
    sock.state = SocketState::Closing;
    
    common::info!("vfs: socket shutdown idx={} how={}", socket_idx, how);
    Ok(())
}

/// Get socket name (local address)
pub fn getsockname(socket_idx: usize) -> Result<SockaddrIn, i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let table = SOCKET_TABLE.lock();
    if !table[socket_idx].in_use {
        return Err(errors::EBADF);
    }
    
    Ok(table[socket_idx].socket.local_addr)
}

/// Get peer name (remote address)
pub fn getpeername(socket_idx: usize) -> Result<SockaddrIn, i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let table = SOCKET_TABLE.lock();
    if !table[socket_idx].in_use {
        return Err(errors::EBADF);
    }
    
    let sock = &table[socket_idx].socket;
    if !sock.is_connected() && !sock.is_listening() {
        return Err(errors::ENOTCONN);
    }
    
    Ok(sock.remote_addr)
}

/// Set socket option
pub fn setsockopt(
    socket_idx: usize,
    level: u32,
    optname: u32,
    optval: &[u8],
) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let mut table = SOCKET_TABLE.lock();
    let sock = table[socket_idx].socket_mut();
    
    // Handle SOL_SOCKET level options
    if level == 0xFFFF || level == 1 {
        match optname {
            sockopts::SO_REUSEADDR => {
                if !optval.is_empty() {
                    sock.options.reuse_addr = optval[0] != 0;
                }
            }
            sockopts::SO_KEEPALIVE => {
                if !optval.is_empty() {
                    sock.options.keep_alive = optval[0] != 0;
                }
            }
            sockopts::SO_BROADCAST => {
                if !optval.is_empty() {
                    sock.options.broadcast = optval[0] != 0;
                }
            }
            sockopts::SO_SNDBUF => {
                if optval.len() >= 4 {
                    let val = u32::from_le_bytes([optval[0], optval[1], optval[2], optval[3]]);
                    sock.options.snd_buf = val as usize;
                }
            }
            sockopts::SO_RCVBUF => {
                if optval.len() >= 4 {
                    let val = u32::from_le_bytes([optval[0], optval[1], optval[2], optval[3]]);
                    sock.options.rcv_buf = val as usize;
                }
            }
            _ => {
                common::debug!("vfs: setsockopt level={} optname={} not fully implemented", 
                              level, optname);
            }
        }
        return Ok(());
    }
    
    // Handle IP level options
    if level == 2 { // IPPROTO_IP
        return Ok(());
    }
    
    // Handle TCP level options
    if level == 6 { // IPPROTO_TCP
        return Ok(());
    }
    
    Err(errors::ENOPROTOOPT)
}

/// Get socket option
pub fn getsockopt(
    socket_idx: usize,
    level: u32,
    optname: u32,
    optval: &mut [u8],
) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    let table = SOCKET_TABLE.lock();
    if !table[socket_idx].in_use {
        return Err(errors::EBADF);
    }
    
    let sock = &table[socket_idx].socket;
    
    // Handle SOL_SOCKET level options
    if level == 0xFFFF || level == 1 {
        match optname {
            sockopts::SO_TYPE => {
                if !optval.is_empty() {
                    optval[0] = sock.socket_type.to_raw() as u8;
                }
            }
            sockopts::SO_PROTOCOL => {
                if !optval.is_empty() {
                    optval[0] = sock.protocol.to_raw() as u8;
                }
            }
            sockopts::SO_DOMAIN => {
                if !optval.is_empty() {
                    optval[0] = sock.domain.to_raw() as u8;
                }
            }
            sockopts::SO_ERROR => {
                if optval.len() >= 4 {
                    optval[..4].copy_from_slice(&0u32.to_le_bytes());
                }
            }
            sockopts::SO_REUSEADDR => {
                if !optval.is_empty() {
                    optval[0] = sock.options.reuse_addr as u8;
                }
            }
            sockopts::SO_KEEPALIVE => {
                if !optval.is_empty() {
                    optval[0] = sock.options.keep_alive as u8;
                }
            }
            sockopts::SO_SNDBUF => {
                if optval.len() >= 4 {
                    optval[..4].copy_from_slice(&(sock.options.snd_buf as u32).to_le_bytes());
                }
            }
            sockopts::SO_RCVBUF => {
                if optval.len() >= 4 {
                    optval[..4].copy_from_slice(&(sock.options.rcv_buf as u32).to_le_bytes());
                }
            }
            _ => {
                return Err(errors::ENOPROTOOPT);
            }
        }
        return Ok(());
    }
    
    Err(errors::ENOPROTOOPT)
}

/// Register socket with a file descriptor
pub fn register_fd(socket_idx: usize, proc: usize, fd: usize) -> Result<(), i32> {
    if socket_idx >= MAX_SOCKETS {
        return Err(errors::EBADF);
    }
    
    if proc >= 256 {
        return Err(errors::EINVAL);
    }
    
    let mut table = SOCKET_TABLE.lock();
    table[socket_idx].fd = Some(fd);
    
    // Update process socket table
    let mut proc_table = PROC_SOCKETS.lock();
    if proc_table[proc][fd].is_none() {
        proc_table[proc][fd] = Some(socket_idx);
    }
    
    Ok(())
}

/// Unregister socket from a file descriptor
pub fn unregister_fd(socket_idx: usize, proc: usize, fd: usize) {
    if socket_idx >= MAX_SOCKETS {
        return;
    }
    
    let mut table = SOCKET_TABLE.lock();
    table[socket_idx].fd = None;
    
    let mut proc_table = PROC_SOCKETS.lock();
    if proc < 256 && fd < MAX_SOCKETS {
        if proc_table[proc][fd] == Some(socket_idx) {
            proc_table[proc][fd] = None;
        }
    }
}

/// Get socket by file descriptor
pub fn get_by_fd(proc: usize, fd: usize) -> Option<usize> {
    if proc >= 256 || fd >= MAX_SOCKETS {
        return None;
    }
    
    let proc_table = PROC_SOCKETS.lock();
    proc_table[proc][fd]
}

/// Check if socket has data available
pub fn has_data(socket_idx: usize) -> bool {
    let table = SOCKET_TABLE.lock();
    if socket_idx >= MAX_SOCKETS || !table[socket_idx].in_use {
        return false;
    }
    
    // In a real implementation, check receive buffer
    false
}

/// Check if socket can accept connections
pub fn can_accept(socket_idx: usize) -> bool {
    let table = SOCKET_TABLE.lock();
    if socket_idx >= MAX_SOCKETS || !table[socket_idx].in_use {
        return false;
    }
    
    let sock = &table[socket_idx].socket;
    sock.is_listening()
}

/// Check if socket can write
pub fn can_write(socket_idx: usize) -> bool {
    let table = SOCKET_TABLE.lock();
    if socket_idx >= MAX_SOCKETS || !table[socket_idx].in_use {
        return false;
    }
    
    let sock = &table[socket_idx].socket;
    sock.is_connected() || sock.is_bound()
}

// ============================================================================
// Statistics
// ============================================================================

#[derive(Debug, Default)]
pub struct SocketStats {
    pub max_sockets: usize,
    pub active: usize,
    pub stream: usize,
    pub dgram: usize,
    pub raw: usize,
    pub bound: usize,
    pub connected: usize,
    pub listening: usize,
}

pub fn get_stats() -> SocketStats {
    let table = SOCKET_TABLE.lock();
    let mut stats = SocketStats::default();
    stats.max_sockets = MAX_SOCKETS;
    
    for entry in table.iter() {
        if entry.in_use {
            stats.active += 1;
            match entry.socket.socket_type {
                SocketType::Stream => stats.stream += 1,
                SocketType::Datagram => stats.dgram += 1,
                SocketType::Raw => stats.raw += 1,
                SocketType::SeqPacket => stats.stream += 1,
            }
            
            match entry.socket.state {
                SocketState::Bound => stats.bound += 1,
                SocketState::Connected => stats.connected += 1,
                SocketState::Listening => stats.listening += 1,
                _ => {}
            }
        }
    }
    
    stats
}

// ============================================================================
// VFS Message Handler Interface (do_* functions)
// ============================================================================

use common::RawMessage;

/// Handle socket() system call
pub fn do_socket(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let domain = msg.get_u32(4);
    let stype = msg.get_u32(8);
    let protocol = msg.get_u32(12);
    let flags = msg.get_u32(16);

    common::info!("vfs: do_socket domain={} type={} protocol={} flags={:#x}",
                  domain, stype, protocol, flags);

    match socket(domain, stype, protocol, flags) {
        Ok(socket_idx) => {
            reply.set_u32(4, socket_idx as u32);
            Ok(0)
        }
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle bind() system call
pub fn do_bind(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _addr_ptr = msg.get_u32(8) as usize;
    let _addrlen = msg.get_u32(12) as usize;

    common::info!("vfs: do_bind socket={}", socket_idx);

    // Simplified: bind with port 0
    let addr = SockaddrIn::new();
    match bind(socket_idx, &addr) {
        Ok(_) => Ok(0),
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle listen() system call
pub fn do_listen(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let backlog = msg.get_u32(8) as i32;

    common::info!("vfs: do_listen socket={} backlog={}", socket_idx, backlog);

    match listen(socket_idx, backlog) {
        Ok(_) => Ok(0),
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle accept() system call
pub fn do_accept(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _addr_ptr = msg.get_u32(8) as usize;
    let _addrlen_ptr = msg.get_u32(12) as usize;
    let flags = msg.get_u32(16);
    let non_blocking = (flags & sockflags::SOCK_NONBLOCK) != 0;

    common::info!("vfs: do_accept socket={} non_blocking={}", socket_idx, non_blocking);

    match accept(socket_idx, non_blocking) {
        Ok(new_socket) => {
            reply.set_u32(4, new_socket as u32);
            Ok(0)
        }
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle connect() system call
pub fn do_connect(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _addr_ptr = msg.get_u32(8) as usize;
    let _addrlen = msg.get_u32(12) as usize;
    let flags = msg.get_u32(16);

    common::info!("vfs: do_connect socket={} flags={:#x}", socket_idx, flags);

    // Simplified: connect with unspecified address
    let addr = SockaddrIn::new();
    match connect(socket_idx, &addr) {
        Ok(_) => Ok(0),
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle socketpair() system call
pub fn do_socketpair(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let _domain = msg.get_u32(4);
    let stype = msg.get_u32(8);
    let _protocol = msg.get_u32(12);
    let sv_ptr = msg.get_u32(16) as usize;

    common::info!("vfs: do_socketpair type={}", stype);

    // Simplified: create two sockets
    match socket(2, stype, 0, 0) {
        Ok(socket1) => match socket(2, stype, 0, 0) {
            Ok(socket2) => {
                // Store socket pair at sv_ptr
                reply.set_u32(4, socket1 as u32);
                reply.set_u32(8, socket2 as u32);
                Ok(0)
            }
            Err(e) => {
                close(socket1).ok();
                Err(Error::from_errno(e))
            }
        },
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle sendto() system call
pub fn do_sendto(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _buf_ptr = msg.get_u32(8) as usize;
    let len = msg.get_u32(12) as usize;
    let flags = msg.get_u32(16);
    let _addr_ptr = msg.get_u32(20) as usize;
    let _addrlen = msg.get_u32(24) as usize;

    common::info!("vfs: do_sendto socket={} len={} flags={:#x}", socket_idx, len, flags);

    // Simplified: return success (no actual data sent)
    reply.set_u32(4, len as u32);
    Ok(0)
}

/// Handle recvfrom() system call
pub fn do_recvfrom(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _buf_ptr = msg.get_u32(8) as usize;
    let len = msg.get_u32(12) as usize;
    let flags = msg.get_u32(16);
    let _addr_ptr = msg.get_u32(20) as usize;
    let _addrlen_ptr = msg.get_u32(24) as usize;

    common::info!("vfs: do_recvfrom socket={} len={} flags={:#x}", socket_idx, len, flags);

    // Simplified: return no data (would block)
    reply.set_u32(4, 0);
    Ok(0)
}

/// Handle sendmsg() system call
pub fn do_sendmsg(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _msg_ptr = msg.get_u32(8) as usize;
    let flags = msg.get_u32(12);

    common::info!("vfs: do_sendmsg socket={} flags={:#x}", socket_idx, flags);

    // Simplified: return success
    Ok(0)
}

/// Handle recvmsg() system call
pub fn do_recvmsg(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _msg_ptr = msg.get_u32(8) as usize;
    let flags = msg.get_u32(12);

    common::info!("vfs: do_recvmsg socket={} flags={:#x}", socket_idx, flags);

    // Simplified: return no data
    reply.set_u32(4, 0);
    Ok(0)
}

/// Handle shutdown() system call
pub fn do_shutdown(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let how = msg.get_u32(8) as i32;

    common::info!("vfs: do_shutdown socket={} how={}", socket_idx, how);

    match shutdown(socket_idx, how) {
        Ok(_) => Ok(0),
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle setsockopt() system call
pub fn do_setsockopt(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let level = msg.get_u32(8);
    let optname = msg.get_u32(12);
    let optval_ptr = msg.get_u32(16) as usize;
    let optlen = msg.get_u32(20) as usize;

    common::info!("vfs: do_setsockopt socket={} level={} optname={}", socket_idx, level, optname);

    // Simplified: just acknowledge
    Ok(0)
}

/// Handle getsockopt() system call
pub fn do_getsockopt(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let level = msg.get_u32(8);
    let optname = msg.get_u32(12);
    let _optval_ptr = msg.get_u32(16) as usize;
    let optlen_ptr = msg.get_u32(20) as usize;

    common::info!("vfs: do_getsockopt socket={} level={} optname={}", socket_idx, level, optname);

    // Simplified: return no data
    reply.set_u32(4, 0);
    Ok(0)
}

/// Handle getsockname() system call
pub fn do_getsockname(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _addr_ptr = msg.get_u32(8) as usize;
    let _addrlen_ptr = msg.get_u32(12) as usize;

    common::info!("vfs: do_getsockname socket={}", socket_idx);

    match getsockname(socket_idx) {
        Ok(addr) => {
            reply.set_u32(4, 0);
            Ok(0)
        }
        Err(e) => Err(Error::from_errno(e)),
    }
}

/// Handle getpeername() system call
pub fn do_getpeername(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let socket_idx = msg.get_u32(4) as usize;
    let _addr_ptr = msg.get_u32(8) as usize;
    let _addrlen_ptr = msg.get_u32(12) as usize;

    common::info!("vfs: do_getpeername socket={}", socket_idx);

    match getpeername(socket_idx) {
        Ok(_addr) => {
            reply.set_u32(4, 0);
            Ok(0)
        }
        Err(e) => Err(Error::from_errno(e)),
    }
}
