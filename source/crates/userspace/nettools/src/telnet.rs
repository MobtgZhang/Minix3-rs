//! `telnet` command implementation
//!
//! Telnet client for remote terminal connections.

use core::ffi::CStr;
use libsys::error::Errno;
use libsys::{open, close, read, write, socket, connect, send, recv};
use libsys::fcntl::OFlag;
use libsys::net::{SockAddr, SockAddrIn, AF_INET, SOCK_STREAM, IPPROTO_TCP};
use log::{error, info};

/// Telnet command codes
#[derive(Debug, Clone, Copy)]
enum TelnetCmd {
    /// Interpret as command (IAC)
    Iac = 255,
    /// Don't option
    Dont = 254,
    /// Do option
    Do = 253,
    /// Won't option
    Wont = 252,
    /// Will option
    Will = 251,
    /// Sub-negotiation begin
    Sb = 250,
    /// Sub-negotiation end
    Se = 240,
    /// Go ahead
    Ga = 249,
    /// Erase line
    El = 248,
    /// Erase character
    Ec = 247,
    /// Are you there
    Ayt = 246,
    /// Abort output
    Ao = 245,
    /// Interrupt process
    Ip = 244,
    /// Break
    Brk = 243,
    /// Data mark
    DM = 242,
    /// NOP
    Nop = 241,
    /// End of record
    Se2 = 240,
}

/// Telnet option codes
#[derive(Debug, Clone, Copy)]
enum TelnetOpt {
    /// Binary transmission
    Binary = 0,
    /// Echo
    Echo = 1,
    /// Suppress go ahead
    Sga = 3,
    /// Status
    Status = 5,
    /// Timing mark
    TimingMark = 6,
    /// Terminal type
    TerminalType = 24,
    /// Window size
    WindowSize = 31,
    /// Terminal speed
    TerminalSpeed = 32,
    /// Remote flow control
    RemoteFlowControl = 33,
    /// Line mode
    LineMode = 34,
    /// Environment variables
    EnvVariables = 36,
}

/// Telnet state
#[derive(Debug)]
struct TelnetState {
    /// Connected
    connected: bool,
    /// Socket fd
    socket: i32,
    /// Echo mode
    echo: bool,
    /// Binary mode
    binary_in: bool,
    binary_out: bool,
    /// Line mode
    line_mode: bool,
    /// Terminal type
    terminal_type: Vec<u8>,
    /// Window size
    window_width: u16,
    window_height: u16,
}

impl TelnetState {
    pub fn new() -> Self {
        Self {
            connected: false,
            socket: -1,
            echo: true,
            binary_in: false,
            binary_out: false,
            line_mode: false,
            terminal_type: b"VT100".to_vec(),
            window_width: 80,
            window_height: 24,
        }
    }
    
    /// Handle IAC sequence
    fn handle_iac(&mut self, byte: u8) -> bool {
        match byte {
            250 => {
                // SB - subnegotiation begin
                // Would handle subnegotiation here
                true
            }
            240 => {
                // SE - subnegotiation end
                true
            }
            241 => {
                // NOP
                true
            }
            242 => {
                // DM - data mark
                true
            }
            243 => {
                // BRK - break
                true
            }
            244 => {
                // IP - interrupt process
                true
            }
            245 => {
                // AO - abort output
                true
            }
            246 => {
                // AYT - are you there
                // Send "Yes\r\n"
                let _ = write(self.socket, b"\r\n[Yes]\r\n");
                true
            }
            247 => {
                // EL - erase line
                // Send erase line sequence
                let _ = write(self.socket, b"\x1B[2K\r");
                true
            }
            248 => {
                // EC - erase character
                // Send erase char sequence
                let _ = write(self.socket, b"\x08 \x08");
                true
            }
            249 => {
                // GA - go ahead
                true
            }
            250 => {
                // SB - subnegotiation
                true
            }
            251 => {
                // WILL
                true
            }
            252 => {
                // WONT
                true
            }
            253 => {
                // DO
                true
            }
            254 => {
                // DONT
                true
            }
            255 => {
                // IAC - escaped IAC
                true
            }
            _ => false,
        }
    }
    
    /// Send WILL response
    fn send_will(&mut self, opt: u8) {
        let msg = [0xFF, 251, opt];
        let _ = write(self.socket, &msg);
    }
    
    /// Send WONT response
    fn send_wont(&mut self, opt: u8) {
        let msg = [0xFF, 252, opt];
        let _ = write(self.socket, &msg);
    }
    
    /// Send DO response
    fn send_do(&mut self, opt: u8) {
        let msg = [0xFF, 253, opt];
        let _ = write(self.socket, &msg);
    }
    
    /// Send DONT response
    fn send_dont(&mut self, opt: u8) {
        let msg = [0xFF, 254, opt];
        let _ = write(self.socket, &msg);
    }
    
    /// Negotiate terminal type
    fn send_terminal_type(&mut self) {
        // Send IAC SB TERMINAL-TYPE SEND IAC SE
        let msg = [0xFF, 250, 24, 1, 0xFF, 240];
        let _ = write(self.socket, &msg);
    }
}

/// Connect to remote host
fn telnet_connect(host: &[u8], port: u16) -> Result<i32, Errno> {
    // Create socket
    let sock = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP)?;
    let sock = sock as i32;
    
    // Build address
    let mut addr = SockAddrIn::zeroed();
    addr.set_family(AF_INET as u16);
    addr.set_port(port);
    
    // Parse host (simplified - would need DNS lookup for real implementation)
    // For now, assume host is an IP address
    let host_str = unsafe { core::str::from_utf8_unchecked(host) };
    let parts: Vec<&str> = host_str.split('.').collect();
    if parts.len() == 4 {
        let mut ip: u32 = 0;
        for (i, part) in parts.iter().enumerate() {
            if let Ok(octet) = part.parse::<u8>() {
                ip |= (octet as u32) << (24 - i * 8);
            }
        }
        addr.set_addr(ip);
    }
    
    // Connect
    let addr_ptr = &addr as *const SockAddrIn as usize;
    connect(sock, addr_ptr, core::mem::size_of::<SockAddrIn>())?;
    
    Ok(sock)
}

/// Process telnet session
fn telnet_session(socket: i32) {
    let mut state = TelnetState::new();
    state.socket = socket;
    state.connected = true;
    
    // Send initial negotiations
    state.send_do(TelnetOpt::Sga as u8);   // Suppress Go Ahead
    state.send_will(TelnetOpt::Sga as u8);
    
    // Main loop
    let mut stdin_buf = [0u8; 256];
    let mut stdout_buf = [0u8; 256];
    let mut pending_iac = false;
    let mut in_sb = false;
    
    loop {
        // Read from socket
        let n = match recv(socket, &mut stdout_buf) {
            Ok(n) => n,
            Err(_) => break,
        };
        
        if n == 0 {
            break;
        }
        
        // Process received data
        for &byte in &stdout_buf[..n] {
            if pending_iac {
                pending_iac = false;
                if !state.handle_iac(byte) {
                    // Handle WILL/WONT/DO/DONT
                    // For simplicity, just echo non-IAC bytes
                    print!("{}", byte as char);
                }
            } else if in_sb {
                // In subnegotiation
                if byte == 240 {
                    // SE - end subnegotiation
                    in_sb = false;
                }
            } else if byte == 0xFF {
                // IAC
                pending_iac = true;
            } else {
                // Regular data
                print!("{}", byte as char);
            }
        }
    }
    
    let _ = close(socket);
}

/// Parse telnet URL or host:port
fn parse_host_port(arg: &[u8]) -> (Vec<u8>, u16) {
    let s = unsafe { core::str::from_utf8_unchecked(arg) };
    
    // Check for telnet:// prefix
    let s = if s.starts_with("telnet://") {
        &s[9..]
    } else if s.starts_with("telnet:") {
        &s[7..]
    } else {
        s
    };
    
    // Check for :port
    if let Some(pos) = s.find(':') {
        let host = &s[..pos];
        let port_str = &s[pos + 1..];
        let port: u16 = port_str.parse().unwrap_or(23);
        (host.as_bytes().to_vec(), port)
    } else {
        (s.as_bytes().to_vec(), 23)
    }
}

/// Show usage information
fn show_usage() {
    println!("telnet: usage: telnet [host [port]]");
    println!("");
    println!("Options:");
    println!("  -h, --help      Show this help");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (Vec<u8>, u16) {
    let mut host: Option<Vec<u8>> = None;
    let mut port: u16 = 23;
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const i8) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        if arg_bytes[0] == b'-' {
            match &arg_bytes[1..] {
                b"h" | b"-help" => {
                    show_usage();
                }
                _ => {}
            }
        } else {
            if host.is_none() {
                let (h, p) = parse_host_port(arg_bytes);
                host = Some(h);
                port = p;
            }
        }
        
        i += 1;
    }
    
    (host.unwrap_or(Vec::new()), port)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (host, port) = parse_args(args);
    
    if host.is_empty() {
        show_usage();
        unsafe { libc::exit(1) };
    }
    
    info!("telnet: connecting to {:?}:{}", 
        unsafe { core::str::from_utf8_unchecked(&host) }, port);
    
    match telnet_connect(&host, port) {
        Ok(socket) => {
            info!("telnet: connected");
            telnet_session(socket);
        }
        Err(e) => {
            error!("telnet: connection failed: {:?}", e);
            unsafe { libc::exit(1) };
        }
    }
    
    unsafe { libc::exit(0) }
}
