//! IPC message type.

use core::mem::{self, MaybeUninit};

use crate::consts::MSG_SIZE;

/// A raw 64-byte IPC message.
#[derive(Copy, Clone)]
#[repr(C, align(8))]
pub struct RawMessage {
    pub data: [u8; MSG_SIZE],
}

impl RawMessage {
    pub const fn zeroed() -> Self {
        Self { data: [0u8; MSG_SIZE] }
    }

    /// Read the 32-bit message type field.
    pub fn m_type(&self) -> u32 {
        u32::from_le_bytes([self.data[0], self.data[1], self.data[2], self.data[3]])
    }

    /// Set the 32-bit message type field.
    pub fn set_m_type(&mut self, t: u32) {
        self.data[0..4].copy_from_slice(&t.to_le_bytes());
    }

    /// Read a u8 slot from the payload.
    pub fn get_u8(&self, offset: usize) -> u8 {
        self.data[4 + offset]
    }

    /// Write a u8 slot into the payload.
    pub fn set_u8(&mut self, offset: usize, value: u8) {
        self.data[4 + offset] = value;
    }

    /// Read a u16 slot.
    pub fn get_u16(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.data[4 + offset], self.data[4 + offset + 1]])
    }

    /// Write a u16 slot.
    pub fn set_u16(&mut self, offset: usize, value: u16) {
        self.data[4 + offset..4 + offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    /// Read a u32 slot.
    pub fn get_u32(&self, offset: usize) -> u32 {
        u32::from_le_bytes([
            self.data[4 + offset],
            self.data[4 + offset + 1],
            self.data[4 + offset + 2],
            self.data[4 + offset + 3],
        ])
    }

    /// Write a u32 slot.
    pub fn set_u32(&mut self, offset: usize, value: u32) {
        self.data[4 + offset..4 + offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Read a u64 slot.
    pub fn get_u64(&self, offset: usize) -> u64 {
        u64::from_le_bytes([
            self.data[4 + offset],
            self.data[4 + offset + 1],
            self.data[4 + offset + 2],
            self.data[4 + offset + 3],
            self.data[4 + offset + 4],
            self.data[4 + offset + 5],
            self.data[4 + offset + 6],
            self.data[4 + offset + 7],
        ])
    }

    /// Write a u64 slot.
    pub fn set_u64(&mut self, offset: usize, value: u64) {
        self.data[4 + offset..4 + offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    /// Pointer to the raw bytes of the payload (excluding the m_type header).
    pub fn payload_ptr(&mut self) -> *mut u8 {
        &mut self.data[4]
    }

    /// Read bytes from the payload into a buffer.
    pub fn read_bytes(&self, offset: usize, buf: &mut [u8]) {
        let end = (4 + offset + buf.len()).min(self.data.len());
        let start = 4 + offset;
        if start >= end {
            return;
        }
        let n = end - start;
        buf[..n].copy_from_slice(&self.data[start..end]);
    }

    /// Write bytes from a buffer into the payload.
    pub fn write_bytes(&mut self, offset: usize, buf: &[u8]) {
        let end = (4 + offset + buf.len()).min(self.data.len());
        let start = 4 + offset;
        if start >= end {
            return;
        }
        let n = end - start;
        self.data[start..end].copy_from_slice(&buf[..n]);
    }
}

impl Default for RawMessage {
    fn default() -> Self {
        Self::zeroed()
    }
}

impl core::fmt::Debug for RawMessage {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RawMessage")
            .field("m_type", &self.m_type())
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// Common IPC message types (subset; the full set mirrors `minix/com.h`).
#[repr(u32)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum MessageType {
    /// Generic no-op.
    None = 0,
    /// Notify recipient (no data, no reply expected).
    Notify = 0xFFFF_FF00,
    /// Hard interrupt notification.
    HardIntr = 0xFFFF_FF01,
    /// Soft interrupt notification (signal).
    Sig = 0xFFFF_FF02,
    /// Message arrived.
    Message = 0xFFFF_FF03,
    /// No message (returned by non-blocking receive).
    NoMessage = 0xFFFF_FF04,
    /// Driver task reply base.
    DriverReply = 0xFFFF_FF10,
    /// Open/create/etc reply from VFS.
    VfsReply = 0xFFFF_FF20,
    /// PM syscall reply base.
    PmReply = 0xFFFF_FF30,
    /// System control reply base.
    SysctlReply = 0xFFFF_FF40,
}

impl From<u32> for MessageType {
    fn from(v: u32) -> Self {
        match v {
            0 => Self::None,
            0xFFFF_FF00 => Self::Notify,
            0xFFFF_FF01 => Self::HardIntr,
            0xFFFF_FF02 => Self::Sig,
            0xFFFF_FF03 => Self::Message,
            0xFFFF_FF04 => Self::NoMessage,
            v if (0xFFFF_FF10..0xFFFF_FF20).contains(&v) => Self::DriverReply,
            v if (0xFFFF_FF20..0xFFFF_FF30).contains(&v) => Self::VfsReply,
            v if (0xFFFF_FF30..0xFFFF_FF40).contains(&v) => Self::PmReply,
            v if (0xFFFF_FF40..0xFFFF_FF50).contains(&v) => Self::SysctlReply,
            _ => Self::None,
        }
    }
}

/// PM/VFS/VM/RS/DS syscall numbers (full set mirrors `minix/com.h` and `callnr.h`).
pub mod callnr {
    // ─── PM calls (0x000-0x0FF) ───────────────────────────────────────
    // Ref: references/minix/minix/include/minix/callnr.h lines 26-48
    pub const PM_EXIT: u32 = 0x001;
    pub const PM_FORK: u32 = 0x002;
    pub const PM_WAIT4: u32 = 0x003;
    pub const PM_GETPID: u32 = 0x004;
    pub const PM_MKNOD: u32 = 0x005;
    pub const PM_GETUID: u32 = 0x006;
    pub const PM_SETUID: u32 = 0x007;
    pub const PM_GETGID: u32 = 0x00A;
    pub const PM_SETGID: u32 = 0x00B;
    pub const PM_KILL: u32 = 0x00C;
    pub const PM_SETEUID: u32 = 0x00D;
    pub const PM_SETEGID: u32 = 0x00E;
    pub const PM_EXEC: u32 = 0x010;
    pub const PM_SETSID: u32 = 0x011;
    pub const PM_GETPGID: u32 = 0x012;
    pub const PM_SETPGID: u32 = 0x013;
    pub const PM_GETPPID: u32 = 0x014;
    pub const PM_GETPGRP: u32 = 0x015;
    pub const PM_SETPGRP: u32 = 0x016;
    pub const PM_GETPRIORITY: u32 = 0x018;
    pub const PM_SETPRIORITY: u32 = 0x019;
    pub const PM_GETRUSAGE: u32 = 0x024;
    pub const PM_REBOOT: u32 = 0x025;
    pub const PM_SVRREBOOT: u32 = 0x026;
    pub const PM_SIGACTION: u32 = 0x030;
    pub const PM_SIGSUSPEND: u32 = 0x031;
    pub const PM_SIGPENDING: u32 = 0x032;
    pub const PM_SIGPROCMASK: u32 = 0x033;
    pub const PM_SIGRETURN: u32 = 0x034;
    pub const PM_PTRACE: u32 = 0x035;
    pub const PM_ITIMER: u32 = 0x036;
    pub const PM_GETTIMEOFDAY: u32 = 0x040;
    pub const PM_SETTIMEOFDAY: u32 = 0x041;
    pub const PM_GETITIMER: u32 = 0x042;
    pub const PM_SETITIMER: u32 = 0x043;
    pub const PM_CLOCK_GETTIME: u32 = 0x044;
    pub const PM_CLOCK_SETTIME: u32 = 0x045;
    pub const PM_CLOCK_GETRES: u32 = 0x046;
    pub const PM_SRV_FORK: u32 = 0x050;
    pub const PM_SRV_KILL: u32 = 0x051;
    pub const PM_NEWEXEC: u32 = 0x052;
    pub const PM_EXVRIFY: u32 = 0x053;
    pub const PM_GETEPINFO: u32 = 0x060;
    pub const PM_GETEPINFO_PUB: u32 = 0x061;
    pub const PM_GETPROCNR: u32 = 0x062;
    pub const PM_GETSYSINFO: u32 = 0x063;
    pub const PM_PROCEVENT: u32 = 0x070;
    pub const PM_NICE: u32 = 0x080;

    // ─── VFS calls (0x100-0x1FF) ───────────────────────────────────────
    // Ref: references/minix/minix/include/minix/callnr.h lines 52-108
    pub const VFS_READ: u32 = 0x100;
    pub const VFS_WRITE: u32 = 0x101;
    pub const VFS_LSEEK: u32 = 0x102;
    pub const VFS_OPEN: u32 = 0x103;
    pub const VFS_CREAT: u32 = 0x104;
    pub const VFS_CLOSE: u32 = 0x105;
    pub const VFS_LINK: u32 = 0x106;
    pub const VFS_UNLINK: u32 = 0x107;
    pub const VFS_CHDIR: u32 = 0x108;
    pub const VFS_MKNOD: u32 = 0x109;
    pub const VFS_CHMOD: u32 = 0x10A;
    pub const VFS_CHOWN: u32 = 0x10B;
    pub const VFS_STAT: u32 = 0x10C;
    pub const VFS_LSTAT: u32 = 0x10D;
    pub const VFS_FSTAT: u32 = 0x10E;
    pub const VFS_ACCESS: u32 = 0x10F;
    pub const VFS_RENAME: u32 = 0x110;
    pub const VFS_MKDIR: u32 = 0x111;
    pub const VFS_RMDIR: u32 = 0x112;
    pub const VFS_READDIR: u32 = 0x113;
    pub const VFS_SYMLINK: u32 = 0x114;
    pub const VFS_MOUNT: u32 = 0x115;
    pub const VFS_UMOUNT: u32 = 0x116;
    pub const VFS_SYNC: u32 = 0x117;
    pub const VFS_UTIME: u32 = 0x118;
    pub const VFS_SELECT: u32 = 0x119;
    pub const VFS_FCHDIR: u32 = 0x11A;
    pub const VFS_FCHMOD: u32 = 0x11B;
    pub const VFS_FCHOWN: u32 = 0x11C;
    pub const VFS_GETDENTS: u32 = 0x11D;
    pub const VFS_FSYNC: u32 = 0x11E;
    pub const VFS_TRUNCATE: u32 = 0x11F;
    pub const VFS_FTRUNCATE: u32 = 0x120;
    pub const VFS_STATVFS: u32 = 0x121;
    pub const VFS_FSTATVFS: u32 = 0x122;
    pub const VFS_CHROOT: u32 = 0x123;
    pub const VFS_SETEUID: u32 = 0x124;
    pub const VFS_SETEGID: u32 = 0x125;
    pub const VFS_MKNODAT: u32 = 0x126;
    pub const VFS_MKDIRAT: u32 = 0x127;
    pub const VFS_UNLINKAT: u32 = 0x128;
    pub const VFS_RENAMEAT: u32 = 0x129;
    pub const VFS_LINKAT: u32 = 0x12A;
    pub const VFS_SYMLINKAT: u32 = 0x12B;
    pub const VFS_READLINKAT: u32 = 0x12C;
    pub const VFS_FACCESSAT: u32 = 0x12D;
    pub const VFS_OPENAT: u32 = 0x12E;
    pub const VFS_MOUNT_OLD: u32 = 0x12F;
    pub const VFS_PIPE2: u32 = 0x130;
    pub const VFS_DUP3: u32 = 0x131;
    pub const VFS_PIVOT_ROOT: u32 = 0x132;
    pub const VFS_QUOTACTL: u32 = 0x133;
    pub const VFS_GETCWD: u32 = 0x134;
    pub const VFS_GETCWD_PUB: u32 = 0x135;
    pub const VFS_IOCTL: u32 = 0x141;
    pub const VFS_FCNTL: u32 = 0x142;
    pub const VFS_REBOOT: u32 = 0x025; // Shares number with PM_REBOOT; dispatch by endpoint
    pub const VFS_READLINK: u32 = 0x145;

    // ─── VM calls (0x200-0x2FF) ────────────────────────────────────────
    pub const VM_MAP: u32 = 0x200;
    pub const VM_UNMAP: u32 = 0x201;
    pub const VM_MUNMAP: u32 = 0x201;
    pub const VM_MPROTECT: u32 = 0x202;
    pub const VM_BRK: u32 = 0x203;
    pub const VM_REMAP: u32 = 0x204;
    pub const VM_SHM_ALLOCATE: u32 = 0x205;
    pub const VM_SHM_UNMAP: u32 = 0x206;
    pub const VM_GETPHYS: u32 = 0x207;
    pub const VM_GETREF: u32 = 0x208;
    pub const VM_SET_REFCOUNT: u32 = 0x209;
    pub const VM_WILLEXIT: u32 = 0x20A;
    pub const VM_EXIT: u32 = 0x20B;
    pub const VM_FORK: u32 = 0x20C;
    pub const VM_EXEC_NEWMEM: u32 = 0x20D;
    pub const VM_EXEC_UPDATE: u32 = 0x20E;
    pub const VM_INFO: u32 = 0x20F;
    pub const VM_QUERY: u32 = 0x210;
    pub const VM_CLEAR: u32 = 0x211;
    pub const VM_MADVISE: u32 = 0x212;

    // ─── RS calls (0x300-0x3FF) ────────────────────────────────────────
    pub const RS_UP: u32 = 0x300;
    pub const RS_DOWN: u32 = 0x301;
    pub const RS_HEARTBEAT: u32 = 0x302;
    pub const RS_INIT: u32 = 0x303;
    pub const RS_LUDSO: u32 = 0x304;
    pub const RS_RAISE_PRIORITY: u32 = 0x305;
    pub const RS_EXEC: u32 = 0x306;
    pub const RS_FORK: u32 = 0x307;
    pub const RS_RESTART: u32 = 0x308;
    pub const RS_DEVSTATUS: u32 = 0x309;
    pub const RS_REFRESH: u32 = 0x30A;
    pub const RS_SYSEXIT: u32 = 0x30B;
    pub const RS_GETSIG: u32 = 0x30C;
    pub const RS_GETSYSINFO: u32 = 0x30D;

    // ─── DS calls (0x400-0x4FF) ────────────────────────────────────────
    pub const DS_PUBLISH: u32 = 0x400;
    pub const DS_SUBSCRIBE: u32 = 0x401;
    pub const DS_RETRIEVE: u32 = 0x402;
    pub const DS_DELETE: u32 = 0x403;
    pub const DS_GETPROCNR: u32 = 0x404;

    // ─── SCHED calls (0x500-0x5FF) ─────────────────────────────────────
    pub const SCHED_START: u32 = 0x500;
    pub const SCHED_STOP: u32 = 0x501;
    pub const SCHED_NICE: u32 = 0x502;
    pub const SCHED_GETNICE: u32 = 0x503;

    // ─── MIB calls (0x600-0x6FF) ───────────────────────────────────────
    pub const MIB_READ: u32 = 0x600;
    pub const MIB_WRITE: u32 = 0x601;
    pub const MIB_GETINFO: u32 = 0x602;

    // ─── IS calls (0x700-0x7FF) ─────────────────────────────────────────
    pub const IS_DMP: u32 = 0x700;

    // ─── FS requests (VFS -> FS protocol) ───────────────────────────────
    // Ref: references/minix/minix/include/minix/vfsif.h
    pub const REQ_READSUPER: u32 = 0x1000;
    pub const REQ_UNMOUNT: u32 = 0x1001;
    pub const REQ_WHOAMI: u32 = 0x1002;
    pub const REQ_FLUSH: u32 = 0x1003;
    pub const REQ_SYNC: u32 = 0x1004;
    pub const REQ_VOLUME_READ: u32 = 0x1005;
    pub const REQ_VOLUME_WRITE: u32 = 0x1006;
    pub const REQ_BREAD: u32 = 0x1007;
    pub const REQ_BWRITE: u32 = 0x1008;
    pub const REQ_GETNODE: u32 = 0x1009;
    pub const REQ_PUTNODE: u32 = 0x100A;
    pub const REQ_GETDELAY: u32 = 0x100B;
    pub const REQ_LOOKUP: u32 = 0x100C;
    pub const REQ_LOOKUP_PREFIX: u32 = 0x100D;
    pub const REQ_OPEN: u32 = 0x100E;
    pub const REQ_CREAT: u32 = 0x100F;
    pub const REQ_CLOSE: u32 = 0x1010;
    pub const REQ_READ: u32 = 0x1011;
    pub const REQ_WRITE: u32 = 0x1012;
    pub const REQ_MKNOD: u32 = 0x1013;
    pub const REQ_MKDIR: u32 = 0x1014;
    pub const REQ_UNLINK: u32 = 0x1015;
    pub const REQ_RMDIR: u32 = 0x1016;
    pub const REQ_RENAME: u32 = 0x1017;
    pub const REQ_LINK: u32 = 0x1018;
    pub const REQ_SYMLINK: u32 = 0x1019;
    pub const REQ_READLINK: u32 = 0x101A;
    pub const REQ_CHMOD: u32 = 0x101B;
    pub const REQ_CHOWN: u32 = 0x101C;
    pub const REQ_UTIME: u32 = 0x101D;
    pub const REQ_TRUNCATE: u32 = 0x101E;
    pub const REQ_FTRUNCATE: u32 = 0x101F;
    pub const REQ_STAT: u32 = 0x1020;
    pub const REQ_FSTAT: u32 = 0x1021;
    pub const REQ_STATVFS: u32 = 0x1022;
    pub const REQ_FSTATVFS: u32 = 0x1023;
    pub const REQ_GETDENTS: u32 = 0x1024;
    pub const REQ_LSEEK: u32 = 0x1025;
    pub const REQ_SELECT: u32 = 0x1026;
    pub const REQ_FSYNC: u32 = 0x1027;
}

/// File system mount flags.
pub mod mount_flags {
    pub const MS_RDONLY: u32 = 1 << 0;
    pub const MS_NOSUID: u32 = 1 << 1;
    pub const MS_NODEV: u32 = 1 << 2;
    pub const MS_NOEXEC: u32 = 1 << 3;
    pub const MS_REMOUNT: u32 = 1 << 4;
    pub const MS_SYNCHRONOUS: u32 = 1 << 5;
}

/// Send/receive flags.
pub mod ipc_flags {
    /// Non-blocking send/receive.
    pub const NON_BLOCKING: u32 = 0x01;
    /// Allow sending to ANY.
    pub const ALLOW_ANY: u32 = 0x02;
    /// Send and then receive atomically.
    pub const SEND_RECV: u32 = 0x04;
}

/// Safety: MSG_SIZE must be 64 (matches Minix).
const _: () = {
    let s = mem::size_of::<RawMessage>();
    assert!(s == MSG_SIZE, "RawMessage must be exactly 64 bytes");
};

/// Construct a zeroed message with a given m_type. Useful in tests.
pub fn empty_message(m_type: u32) -> RawMessage {
    let mut m: RawMessage = unsafe { MaybeUninit::zeroed().assume_init() };
    m.set_m_type(m_type);
    m
}
