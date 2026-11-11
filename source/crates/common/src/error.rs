//! System-wide error codes. Mirrors POSIX errno values used by Minix3.

use core::fmt;

/// Generic result type alias.
pub type Result<T> = core::result::Result<T, Error>;

/// Error codes returned by kernel calls, IPC, syscalls, and library functions.
#[repr(i32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Error {
    Ok = 0,
    Perm = 1,
    NoEnt = 2,
    Io = 5,
    NxIo = 6,
    BadF = 9,
    Child = 10,
    Again = 11,
    NoMem = 12,
    Acces = 13,
    Fault = 14,
    Busy = 16,
    Exist = 17,
    NoDev = 19,
    NotDir = 20,
    IsDir = 21,
    Inval = 22,
    NFile = 23,
    MFile = 24,
    NoTty = 25,
    FBig = 27,
    NoSpc = 28,
    SPipe = 29,
    ROfs = 30,
    Pipe = 32,
    Range = 34,
    DeadLk = 36,
    NoSys = 38,
    NotEmpty = 39,
    Loop = 40,
    NoMsg = 42,
    Idrm = 43,
    Srch = 44,      // ESRCH - No such process
    NoData = 61,
    Time = 62,
    NoSr = 63,
    Remote = 66,
    NoProto = 71,
    Overflow = 75,
    BadMsg = 74,
    ConnReset = 104,
    NoBufS = 105,
    NotConn = 107,
    TimedOut = 110,
    ConnRefused = 111,
    HostDown = 112,
    Already = 114,
    InProgress = 115,
    NotSock = 108,
    DstAddrReq = 109,
    Msgsize = 122,
    Prototype = 106,
    NotBusy = 48,   // ENOTBUSY - Resource is not busy
    NoLock = 77,    // ENOLCK - No locks available
    Cancel = 125,   // ECANCELLED - Operation cancelled
    Intr = 4,       // EINTR - Interrupted system call
    /// IPC failure: destination endpoint is invalid.
    BadEndpoint = 1000,
    /// IPC failure: source is not allowed to send.
    NoPriv = 1001,
    /// IPC failure: timeout.
    Ipctimedout = 1002,
    /// IPC failure: destination dead.
    DeadProc = 1003,
    /// Kernel call failed.
    KernelCall = 1004,
    /// Internal error.
    Internal = 2000,
}

impl Error {
    pub const fn from_errno(e: i32) -> Self {
        match e {
            0 => Self::Ok,
            1 => Self::Perm,
            2 => Self::NoEnt,
            5 => Self::Io,
            6 => Self::NxIo,
            9 => Self::BadF,
            10 => Self::Child,
            11 => Self::Again,
            12 => Self::NoMem,
            13 => Self::Acces,
            14 => Self::Fault,
            16 => Self::Busy,
            17 => Self::Exist,
            19 => Self::NoDev,
            20 => Self::NotDir,
            21 => Self::IsDir,
            22 => Self::Inval,
            23 => Self::NFile,
            24 => Self::MFile,
            25 => Self::NoTty,
            27 => Self::FBig,
            28 => Self::NoSpc,
            29 => Self::SPipe,
            30 => Self::ROfs,
            32 => Self::Pipe,
            34 => Self::Range,
            36 => Self::DeadLk,
            38 => Self::NoSys,
            39 => Self::NotEmpty,
            40 => Self::Loop,
            42 => Self::NoMsg,
            43 => Self::Idrm,
            44 => Self::Srch,
            48 => Self::NotBusy,
            61 => Self::NoData,
            62 => Self::Time,
            63 => Self::NoSr,
            66 => Self::Remote,
            71 => Self::NoProto,
            74 => Self::BadMsg,
            75 => Self::Overflow,
            77 => Self::NoLock,
            104 => Self::ConnReset,
            105 => Self::NoBufS,
            106 => Self::Prototype,
            107 => Self::NotConn,
            108 => Self::NotSock,
            109 => Self::DstAddrReq,
            110 => Self::TimedOut,
            111 => Self::ConnRefused,
            112 => Self::HostDown,
            114 => Self::Already,
            115 => Self::InProgress,
            122 => Self::Msgsize,
            125 => Self::Cancel,
            4 => Self::Intr,
            1000 => Self::BadEndpoint,
            1001 => Self::NoPriv,
            1002 => Self::Ipctimedout,
            1003 => Self::DeadProc,
            1004 => Self::KernelCall,
            2000 => Self::Internal,
            _ => Self::Internal,
        }
    }

    pub const fn errno(self) -> i32 {
        self as i32
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "errno{}", self.errno())
    }
}
