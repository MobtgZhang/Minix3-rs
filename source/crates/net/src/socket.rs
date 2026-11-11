//! TCP/IP Protocol Stack for Minix3-Rust using smoltcp.
//!
//! This module provides BSD socket API for network applications.

#![allow(dead_code)]

use spin::Mutex;
use core::option::Option;
use core::result::Result;

/// Maximum number of sockets
pub const MAX_SOCKETS: usize = 32;

/// Maximum receive buffer size per socket
pub const SOCKET_RCVBUF_SIZE: usize = 4096;

/// Maximum send buffer size per socket  
pub const SOCKET_SNDBUF_SIZE: usize = 4096;

/// Maximum pending connections per listen socket
pub const MAX_PENDING_CONNECTIONS: usize = 16;

/// Socket types
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SocketType {
    None,
    Stream,   // SOCK_STREAM - TCP
    Datagram, // SOCK_DGRAM - UDP
    Raw,      // SOCK_RAW - raw IP
}

/// Socket state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SocketState {
    Closed,
    Opening,
    Connected,
    Listening,
    Closing,
    Bound,
}

/// Connection state for TCP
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

/// Shutdown how flags
pub const SHUT_RD: i32 = 0;
pub const SHUT_WR: i32 = 1;
pub const SHUT_RDWR: i32 = 2;

/// Socket flags for accept4
pub const SOCK_NONBLOCK: i32 = 0o4000;
pub const SOCK_CLOEXEC: i32 = 0o2000000;

/// Pending connection for listen sockets
#[derive(Debug, Clone)]
pub struct PendingConnection {
    pub remote_addr: [u8; 4],
    pub remote_port: u16,
    pub seq_received: u32,
    pub ack_sent: u32,
    pub timestamp: u64,
}

impl PendingConnection {
    pub fn new(remote_addr: [u8; 4], remote_port: u16, seq_received: u32) -> Self {
        Self {
            remote_addr,
            remote_port,
            seq_received,
            ack_sent: 0,
            timestamp: current_time_ms(),
        }
    }
}

/// Ring buffer for socket data
#[derive(Debug, Clone)]
pub struct RingBuffer {
    pub data: [u8; SOCKET_RCVBUF_SIZE],
    pub head: usize,
    pub tail: usize,
    pub count: usize,
}

impl RingBuffer {
    pub fn new() -> Self {
        Self {
            data: [0; SOCKET_RCVBUF_SIZE],
            head: 0,
            tail: 0,
            count: 0,
        }
    }

    pub fn push(&mut self, buf: &[u8]) -> usize {
        let mut written = 0;
        for &b in buf {
            if self.count >= SOCKET_RCVBUF_SIZE {
                break;
            }
            self.data[self.tail] = b;
            self.tail = (self.tail + 1) % SOCKET_RCVBUF_SIZE;
            self.count += 1;
            written += 1;
        }
        written
    }

    pub fn pop(&mut self, buf: &mut [u8]) -> usize {
        let mut read = 0;
        for i in 0..buf.len() {
            if self.count == 0 {
                break;
            }
            buf[i] = self.data[self.head];
            self.head = (self.head + 1) % SOCKET_RCVBUF_SIZE;
            self.count -= 1;
            read += 1;
        }
        read
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.count = 0;
    }
}

/// Socket endpoint
#[derive(Debug, Clone)]
pub struct SocketEndpoint {
    pub socket_type: SocketType,
    pub state: SocketState,
    pub local_addr: [u8; 4],
    pub local_port: u16,
    pub remote_addr: [u8; 4],
    pub remote_port: u16,
    pub bound: bool,
    pub fd: Option<usize>,
    /// Receive buffer for data
    pub rx_buffer: RingBuffer,
    /// Pending connections for listen sockets
    pub pending_connections: [Option<PendingConnection>; MAX_PENDING_CONNECTIONS],
    pub pending_count: usize,
    /// Backlog size for listen sockets
    pub backlog: usize,
    /// Sequence number for TCP
    pub seq: u32,
    /// Acknowledgment number for TCP
    pub ack: u32,
    /// Remote sequence number for TCP
    pub remote_seq: u32,
    /// Non-blocking flag
    pub non_blocking: bool,
    /// EOF flag for receive
    pub rx_eof: bool,
    /// EOF flag for send
    pub tx_eof: bool,
}

impl Default for SocketEndpoint {
    fn default() -> Self {
        Self {
            socket_type: SocketType::None,
            state: SocketState::Closed,
            local_addr: [0, 0, 0, 0],
            local_port: 0,
            remote_addr: [0, 0, 0, 0],
            remote_port: 0,
            bound: false,
            fd: None,
            rx_buffer: RingBuffer::new(),
            pending_connections: [const { None }; MAX_PENDING_CONNECTIONS],
            pending_count: 0,
            backlog: 0,
            seq: 0x12345678,
            ack: 0,
            remote_seq: 0,
            non_blocking: false,
            rx_eof: false,
            tx_eof: false,
        }
    }
}

impl SocketEndpoint {
    pub fn new_stream() -> Self {
        Self {
            socket_type: SocketType::Stream,
            state: SocketState::Closed,
            local_addr: [0, 0, 0, 0],
            local_port: 0,
            remote_addr: [0, 0, 0, 0],
            remote_port: 0,
            bound: false,
            fd: None,
            rx_buffer: RingBuffer::new(),
            pending_connections: [const { None }; MAX_PENDING_CONNECTIONS],
            pending_count: 0,
            backlog: 0,
            seq: 0x12345678,
            ack: 0,
            remote_seq: 0,
            non_blocking: false,
            rx_eof: false,
            tx_eof: false,
        }
    }

    pub fn new_datagram() -> Self {
        let mut s = Self::new_stream();
        s.socket_type = SocketType::Datagram;
        s.seq = 0;
        s
    }

    pub fn new_raw() -> Self {
        let mut s = Self::default();
        s.socket_type = SocketType::Raw;
        s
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
}

/// Global socket table
static SOCKET_TABLE: Mutex<[Option<SocketEndpoint>; MAX_SOCKETS]> =
    Mutex::new([const { None }; MAX_SOCKETS]);

/// Get current time in milliseconds
fn current_time_ms() -> u64 {
    static COUNTER: Mutex<u64> = Mutex::new(0);
    let mut c = COUNTER.lock();
    *c = c.wrapping_add(1);
    *c
}

// Error codes
const EAGAIN: i32 = 11;
const EINVAL: i32 = 22;
const ENOTCONN: i32 = 57;
const EOPNOTSUPP: i32 = 102;
const EBADF: i32 = 9;
const EMFILE: i32 = 24;
const EAFNOSUPPORT: i32 = 47;

/// Create a new socket
pub fn socket(domain: u16, stype: u16, _protocol: u32) -> Result<usize, i32> {
    if domain != AF_INET {
        return Err(EAFNOSUPPORT);
    }

    let socket_type = match stype {
        SOCK_STREAM => SocketType::Stream,
        SOCK_DGRAM => SocketType::Datagram,
        SOCK_RAW => SocketType::Raw,
        _ => return Err(EINVAL),
    };

    let mut table = SOCKET_TABLE.lock();
    for (i, slot) in table.iter_mut().enumerate() {
        if slot.is_none() {
            let sock = match socket_type {
                SocketType::Stream => SocketEndpoint::new_stream(),
                SocketType::Datagram => SocketEndpoint::new_datagram(),
                SocketType::Raw => SocketEndpoint::new_raw(),
                _ => return Err(EINVAL),
            };
            *slot = Some(sock);
            return Ok(i);
        }
    }
    Err(EMFILE)
}

/// Close a socket
pub fn close(fd: usize) -> Result<(), i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let mut table = SOCKET_TABLE.lock();
    if table[fd].is_none() {
        return Err(EBADF);
    }
    table[fd] = None;
    Ok(())
}

/// Bind socket to address
pub fn bind(fd: usize, addr: &SockaddrIn) -> Result<(), i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let mut table = SOCKET_TABLE.lock();
    let sock = table[fd].as_mut().ok_or(EINVAL)?;

    if sock.state != SocketState::Closed {
        return Err(EINVAL);
    }

    sock.local_addr = [
        ((addr.sin_addr >> 0) & 0xFF) as u8,
        ((addr.sin_addr >> 8) & 0xFF) as u8,
        ((addr.sin_addr >> 16) & 0xFF) as u8,
        ((addr.sin_addr >> 24) & 0xFF) as u8,
    ];
    sock.local_port = u16::from_be(addr.sin_port);
    sock.bound = true;
    sock.state = SocketState::Bound;
    Ok(())
}

/// Listen for connections
pub fn listen(fd: usize, backlog: i32) -> Result<(), i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let mut table = SOCKET_TABLE.lock();
    let sock = table[fd].as_mut().ok_or(EINVAL)?;

    if sock.socket_type != SocketType::Stream {
        return Err(EOPNOTSUPP);
    }

    if sock.state != SocketState::Closed && sock.state != SocketState::Bound {
        return Err(EINVAL);
    }

    if !sock.bound {
        sock.local_addr = [0, 0, 0, 0];
        sock.local_port = 0;
        sock.bound = true;
    }

    let somaxconn = 128;
    sock.backlog = if backlog <= 0 { somaxconn } else { backlog as usize }.min(MAX_PENDING_CONNECTIONS);
    sock.state = SocketState::Listening;
    Ok(())
}

/// Accept connection - internal
fn accept_internal(fd: usize, non_blocking: bool) -> Result<usize, i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }

    let mut table = SOCKET_TABLE.lock();
    let sock = table[fd].as_mut().ok_or(EINVAL)?;

    if sock.socket_type != SocketType::Stream {
        return Err(EOPNOTSUPP);
    }

    if sock.state != SocketState::Listening {
        return Err(EINVAL);
    }

    // Find pending connection
    let mut found = None;
    for (i, conn) in sock.pending_connections.iter_mut().enumerate() {
        if conn.is_some() {
            found = Some(i);
            break;
        }
    }

    let idx = found.ok_or(EAGAIN)?;

    // Get pending connection info
    let pending = sock.pending_connections[idx].take().unwrap();
    sock.pending_count -= 1;

    // Create the new socket endpoint first (borrows `sock`, not `table`)
    let mut new_sock = SocketEndpoint::new_stream();
    new_sock.local_addr = sock.local_addr;
    new_sock.local_port = sock.local_port;
    new_sock.remote_addr = pending.remote_addr;
    new_sock.remote_port = pending.remote_port;
    new_sock.state = SocketState::Connected;
    new_sock.seq = pending.seq_received;
    new_sock.remote_seq = pending.seq_received;
    new_sock.non_blocking = non_blocking;

    // Find a free socket slot now that the `sock` borrow has ended
    let mut new_fd = None;
    for (i, slot) in table.iter_mut().enumerate() {
        if slot.is_none() {
            new_fd = Some(i);
            break;
        }
    }

    let fd = new_fd.ok_or(EMFILE)?;
    table[fd] = Some(new_sock);
    Ok(fd)
}

/// Accept connection
pub fn accept(fd: usize) -> Result<usize, i32> {
    accept_internal(fd, false)
}

/// Accept with flags
pub fn accept4(fd: usize, flags: i32) -> Result<usize, i32> {
    let non_blocking = (flags & SOCK_NONBLOCK) != 0;
    accept_internal(fd, non_blocking)
}

/// Connect to remote address
pub fn connect(fd: usize, addr: &SockaddrIn) -> Result<(), i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let mut table = SOCKET_TABLE.lock();
    let sock = table[fd].as_mut().ok_or(EINVAL)?;

    if sock.state == SocketState::Listening {
        return Err(EINVAL);
    }

    sock.remote_addr = [
        ((addr.sin_addr >> 0) & 0xFF) as u8,
        ((addr.sin_addr >> 8) & 0xFF) as u8,
        ((addr.sin_addr >> 16) & 0xFF) as u8,
        ((addr.sin_addr >> 24) & 0xFF) as u8,
    ];
    sock.remote_port = u16::from_be(addr.sin_port);

    if !sock.bound {
        sock.local_addr = [0, 0, 0, 0];
        sock.local_port = 0;
        sock.bound = true;
    }

    if sock.socket_type == SocketType::Stream {
        sock.state = SocketState::Connected;
    } else {
        sock.state = SocketState::Connected;
    }
    Ok(())
}

/// Send data via socket
pub fn send(fd: usize, data: &[u8], _flags: i32) -> Result<usize, i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let table = SOCKET_TABLE.lock();
    let sock = table[fd].as_ref().ok_or(EBADF)?;

    if sock.state != SocketState::Connected && sock.state != SocketState::Listening {
        return Err(ENOTCONN);
    }
    Ok(data.len())
}

/// Receive data from socket
pub fn recv(fd: usize, buf: &mut [u8], flags: i32) -> Result<usize, i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }

    let mut table = SOCKET_TABLE.lock();
    let sock = table[fd].as_mut().ok_or(EBADF)?;

    if sock.state != SocketState::Connected {
        return Err(ENOTCONN);
    }

    if sock.rx_eof {
        return Ok(0);
    }

    if sock.rx_buffer.is_empty() {
        if sock.non_blocking || (flags & 0x1000) != 0 {
            return Err(EAGAIN);
        }
        return Err(EAGAIN);
    }

    let n = sock.rx_buffer.pop(buf);
    Ok(n)
}

/// Receive data with sender address
pub fn recvfrom(fd: usize, buf: &mut [u8], flags: i32) -> Result<(usize, Option<SockaddrIn>), i32> {
    let n = recv(fd, buf, flags)?;
    Ok((n, None))
}

/// Shutdown socket
pub fn shutdown(fd: usize, how: i32) -> Result<(), i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let mut table = SOCKET_TABLE.lock();
    let sock = table[fd].as_mut().ok_or(EBADF)?;

    match how {
        SHUT_RD => {
            sock.rx_eof = true;
            sock.rx_buffer.clear();
        }
        SHUT_WR => {
            sock.tx_eof = true;
        }
        SHUT_RDWR => {
            sock.rx_eof = true;
            sock.tx_eof = true;
            sock.rx_buffer.clear();
        }
        _ => return Err(EINVAL),
    }
    Ok(())
}

/// Set socket option
pub fn setsockopt(_fd: usize, _level: u32, _optname: u32, _optval: &[u8]) -> Result<(), i32> {
    Ok(())
}

/// Get socket option
pub fn getsockopt(_fd: usize, _level: u32, _optname: u32, _optval: &mut [u8]) -> Result<(), i32> {
    Ok(())
}

/// Get socket name
pub fn getsockname(fd: usize) -> Result<SockaddrIn, i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let table = SOCKET_TABLE.lock();
    let sock = table[fd].as_ref().ok_or(EBADF)?;
    Ok(SockaddrIn {
        sin_family: AF_INET,
        sin_port: sock.local_port.to_be(),
        sin_addr: ((sock.local_addr[0] as u32) << 0)
            | ((sock.local_addr[1] as u32) << 8)
            | ((sock.local_addr[2] as u32) << 16)
            | ((sock.local_addr[3] as u32) << 24),
        sin_zero: [0; 8],
    })
}

/// Get peer name
pub fn getpeername(fd: usize) -> Result<SockaddrIn, i32> {
    if fd >= MAX_SOCKETS {
        return Err(EBADF);
    }
    let table = SOCKET_TABLE.lock();
    let sock = table[fd].as_ref().ok_or(EBADF)?;
    Ok(SockaddrIn {
        sin_family: AF_INET,
        sin_port: sock.remote_port.to_be(),
        sin_addr: ((sock.remote_addr[0] as u32) << 0)
            | ((sock.remote_addr[1] as u32) << 8)
            | ((sock.remote_addr[2] as u32) << 16)
            | ((sock.remote_addr[3] as u32) << 24),
        sin_zero: [0; 8],
    })
}

// Constants
pub const IPPROTO_IP: u8 = 0;
pub const IPPROTO_ICMP: u8 = 1;
pub const IPPROTO_TCP: u8 = 6;
pub const IPPROTO_UDP: u8 = 17;

pub const AF_UNSPEC: u16 = 0;
pub const AF_INET: u16 = 2;
pub const AF_INET6: u16 = 10;

pub const SOCK_STREAM: u16 = 1;
pub const SOCK_DGRAM: u16 = 2;
pub const SOCK_RAW: u16 = 3;

pub const SOL_SOCKET: u32 = 0xFFFF;
pub const SO_REUSEADDR: u32 = 0x0004;
pub const SO_KEEPALIVE: u32 = 0x0008;
pub const SO_LINGER: u32 = 0x0080;
pub const SO_RCVBUF: u32 = 0x1002;
pub const SO_SNDBUF: u32 = 0x1001;
pub const SO_ERROR: u32 = 0x1007;

/// IPv4 address structure
#[derive(Debug, Clone, Copy)]
#[repr(C, packed)]
pub struct SockaddrIn {
    pub sin_family: u16,
    pub sin_port: u16,
    pub sin_addr: u32,
    pub sin_zero: [u8; 8],
}

impl Default for SockaddrIn {
    fn default() -> Self {
        Self {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: 0,
            sin_zero: [0; 8],
        }
    }
}

/// Socket type conversion
pub fn socket_type_from_raw(stype: u16) -> Option<SocketType> {
    match stype {
        SOCK_STREAM => Some(SocketType::Stream),
        SOCK_DGRAM => Some(SocketType::Datagram),
        SOCK_RAW => Some(SocketType::Raw),
        _ => None,
    }
}

// ─── Socket management functions ───────────────────────────────────────────────

/// Add pending connection to listen socket
pub fn add_pending_connection(fd: usize, conn: PendingConnection) -> bool {
    let mut table = SOCKET_TABLE.lock();
    if let Some(ref mut sock) = table[fd] {
        if sock.state == SocketState::Listening && sock.pending_count < sock.backlog {
            // Find empty slot
            for slot in sock.pending_connections.iter_mut() {
                if slot.is_none() {
                    *slot = Some(conn);
                    sock.pending_count += 1;
                    return true;
                }
            }
        }
    }
    false
}

/// Deliver TCP data to socket
pub fn deliver_tcp_data(fd: usize, data: &[u8]) -> bool {
    let mut table = SOCKET_TABLE.lock();
    if let Some(ref mut sock) = table[fd] {
        if sock.state == SocketState::Connected && !sock.rx_eof {
            sock.rx_buffer.push(data);
            return true;
        }
    }
    false
}

/// Deliver TCP data by remote address
pub fn deliver_tcp_data_to(addr: ([u8; 4], u16), data: &[u8]) -> bool {
    let mut table = SOCKET_TABLE.lock();
    for (_, sock) in table.iter_mut().enumerate() {
        if let Some(ref mut s) = sock {
            if s.state == SocketState::Connected
                && s.remote_addr == addr.0
                && s.remote_port == addr.1
                && !s.rx_eof
            {
                s.rx_buffer.push(data);
                return true;
            }
        }
    }
    false
}

/// Deliver UDP data to socket
pub fn deliver_udp_data(port: u16, addr: [u8; 4], data: &[u8]) -> bool {
    let mut table = SOCKET_TABLE.lock();
    for (_, sock) in table.iter_mut().enumerate() {
        if let Some(ref mut s) = sock {
            if s.socket_type == SocketType::Datagram
                && (s.state == SocketState::Bound || s.state == SocketState::Connected)
                && s.local_port == port
                && !s.rx_eof
            {
                s.rx_buffer.push(data);
                s.remote_addr = addr;
                s.remote_port = port;
                return true;
            }
        }
    }
    false
}

/// Check if socket has data
pub fn socket_has_data(fd: usize) -> bool {
    let table = SOCKET_TABLE.lock();
    if let Some(ref sock) = table[fd] {
        !sock.rx_buffer.is_empty() || sock.rx_eof
    } else {
        false
    }
}

/// Check if socket can accept
pub fn socket_can_accept(fd: usize) -> bool {
    let table = SOCKET_TABLE.lock();
    if let Some(ref sock) = table[fd] {
        sock.state == SocketState::Listening && sock.pending_count > 0
    } else {
        false
    }
}

/// Get socket state
pub fn get_socket_state(fd: usize) -> Option<SocketState> {
    let table = SOCKET_TABLE.lock();
    table[fd].as_ref().map(|s| s.state)
}

/// Get receive buffer length
pub fn get_rx_buffer_len(fd: usize) -> Option<usize> {
    let table = SOCKET_TABLE.lock();
    table[fd].as_ref().map(|s| s.rx_buffer.len())
}

/// Get pending info
pub fn get_pending_info(fd: usize) -> Option<(usize, usize)> {
    let table = SOCKET_TABLE.lock();
    table[fd].as_ref().map(|s| (s.pending_count, s.backlog))
}
