//! Virtual File System (VFS) server.
//!
//! The VFS server acts as the unified file-system interface for userland.
//! It receives VFS calls from processes, forwards filesystem-specific
//! requests to the appropriate FS server (MFS, ext2, etc.), and replies
//! to the caller.
//!
//! Module layout mirrors upstream `minix/servers/vfs/`:
//!   filedes  – per-process file descriptor table (fproc, fp_fd)
//!   vnode    – in-memory vnode cache
//!   path     – path lookup (walks vnode cache, talks to FS)
//!   open     – do_open, do_creat, do_close, do_mknod, do_link, ...
//!   readwrite – do_read, do_lseek
//!   stadir   – do_stat, do_fstat, do_getdents
//!   mount    – do_mount, do_umount, mount table
//!   comm     – fs_sendreq / fs_reply transaction protocol
//!   pipe     – in-VFS pipe objects
//!   select   – do_select
//!   request  – VFS-FS request handling
//!   socket  – BSD socket support
//!   fifo     – named pipe (FIFO) support
//!   symlink  – symbolic link support
//!   xattr    – extended attributes support

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

extern crate alloc;

// Real free-list allocator: the VFS is a long-lived server, so a bump
// allocator would eventually exhaust its pool. `linked_list_allocator`
// supports dealloc and is already used by kernel/common.
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 1024 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

/// Initialize the userland heap. Must run before any allocating code.
fn init_allocator() {
    unsafe {
        let base = core::ptr::addr_of_mut!(HEAP_SPACE) as *mut MaybeUninit<u8>;
        ALLOC.lock().init(base.cast::<u8>(), HEAP_SIZE);
    }
}

pub mod filedes;
pub mod vnode;
pub mod path;
pub mod open;
pub mod readwrite;
pub mod stadir;
pub mod mount;
pub mod comm;
pub mod pipe;
pub mod select;
pub mod request;
pub mod socket;   // BSD socket support
pub mod fifo;     // Named pipe (FIFO) support
pub mod symlink;  // Symbolic link support
pub mod xattr;    // Extended attributes support

// New infrastructure modules
pub mod worker;   // Worker thread pool
pub mod tll;      // Three-Level Locking
pub mod fproc;    // Process table
pub mod vmnt;     // VMNT mount system
pub mod dmap;     // Device mapping
pub mod lock;     // File locking
pub mod suspend;   // Process suspend/resume
pub mod sef;      // Self-Healing Framework
pub mod coredump; // Core dump support

use common::error::Error;
use common::message::callnr;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

/// VFS server's well-known endpoint. Matches SYSTEM_TASK + 0x14 in upstream.
pub const VFS_ENDPOINT: Endpoint = Endpoint::new(0x14);

/// Maximum number of simultaneous FS transactions (matches upstream).
pub const TRNS_MAX: usize = 16;

/// Maximum number of open file descriptors per process.
pub const OPEN_MAX: usize = 64;

/// Maximum path length.
pub const PATH_MAX: usize = 256;

/// Maximum number of vnodes.
pub const NR_VNODES: usize = 128;

/// Maximum number of pipes.
pub const MAX_PIPES: usize = 64;

/// Call numbers for the VFS-private extensions dispatched by this server.
///
/// `common::message::callnr` covers the published MINIX VFS call range
/// (`0x100`-`0x145`). The socket and extended-attribute calls below are layered
/// above that range and are only ever routed to VFS, so their numbers live here
/// instead of in `common`.
mod vfs_callnr {
    // ─── Socket calls (0x150-0x15F) ─────────────────────────────────
    pub const VFS_SOCKET: u32 = 0x150;
    pub const VFS_BIND: u32 = 0x151;
    pub const VFS_LISTEN: u32 = 0x152;
    pub const VFS_ACCEPT: u32 = 0x153;
    pub const VFS_CONNECT: u32 = 0x154;
    pub const VFS_SOCKETPAIR: u32 = 0x155;
    pub const VFS_SENDTO: u32 = 0x156;
    pub const VFS_RECVFROM: u32 = 0x157;
    pub const VFS_SENDMSG: u32 = 0x158;
    pub const VFS_RECVMSG: u32 = 0x159;
    pub const VFS_SHUTDOWN: u32 = 0x15A;
    pub const VFS_SETSOCKOPT: u32 = 0x15B;
    pub const VFS_GETSOCKOPT: u32 = 0x15C;
    pub const VFS_GETSOCKNAME: u32 = 0x15D;
    pub const VFS_GETPEERNAME: u32 = 0x15E;

    // ─── Extended attribute calls (0x160-0x163) ─────────────────────
    pub const VFS_GETXATTR: u32 = 0x160;
    pub const VFS_SETXATTR: u32 = 0x161;
    pub const VFS_LISTXATTR: u32 = 0x162;
    pub const VFS_REMOVEXATTR: u32 = 0x163;
}

use vfs_callnr::*;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!(
        "vfs: virtual file system server starting (endpoint {:?})",
        VFS_ENDPOINT
    );
    
    // Heap first: later subsystems allocate.
    init_allocator();

    // Initialize all subsystems in dependency order
    comm::init();       // Transaction management (base)
    vnode::init();      // Vnode cache
    filedes::init();     // File descriptor table
    mount::init();      // Mount table
    pipe::init();       // Pipe objects
    select::init();     // Select/poll
    socket::init();      // BSD socket support
    fifo::init();       // Named pipe (FIFO) support
    symlink::init();    // Symbolic link support
    xattr::init();      // Extended attributes support
    request::init();    // Request handling
    
    // New infrastructure
    worker::init();      // Worker thread pool
    tll::init();        // Three-Level Locking
    fproc::init();      // Process table
    vmnt::init();       // VMNT mount system
    dmap::init();       // Device mapping
    lock::init();       // File locking
    suspend::init();     // Process suspend/resume
    sef::init();        // Self-Healing Framework
    coredump::init();   // Core dump support
    path::init();       // Path resolution
    
    // Log statistics
    info!(
        "vfs: initialized (max fds={}, max vnodes={}, max pipes={}, max trans={})",
        OPEN_MAX, NR_VNODES, MAX_PIPES, TRNS_MAX
    );
    
    // Start the main server loop
    run_server(handle)
}

/// Top-level message handler. Dispatches to sub-handlers based on m_type.
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    // Service parked select(2) requests first: data may have arrived between
    // messages, or a parked timeout may have expired.
    select::poll_pending();

    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(call);

    let result = match call {
        // ─── Open/create/close ───────────────────────────────────
        callnr::VFS_OPEN => open::do_open(msg, &mut reply),
        callnr::VFS_CREAT => open::do_creat(msg, &mut reply),
        callnr::VFS_CLOSE => open::do_close(msg, &mut reply),
        callnr::VFS_MKNOD => open::do_mknod(msg, &mut reply),
        callnr::VFS_LINK => open::do_link(msg, &mut reply),
        callnr::VFS_UNLINK => open::do_unlink(msg, &mut reply),
        callnr::VFS_RMDIR => open::do_rmdir(msg, &mut reply),
        callnr::VFS_RENAME => open::do_rename(msg, &mut reply),
        callnr::VFS_SYMLINK => symlink::do_symlink(msg, &mut reply),
        callnr::VFS_READLINK => symlink::do_readlink(msg, &mut reply),
        callnr::VFS_CHMOD => open::do_chmod(msg, &mut reply),
        callnr::VFS_CHOWN => open::do_chown(msg, &mut reply),
        callnr::VFS_UTIME => open::do_utime(msg, &mut reply),

        // ─── Read/write/lseek ─────────────────────────────────────
        callnr::VFS_READ => readwrite::do_read(msg, &mut reply),
        callnr::VFS_WRITE => readwrite::do_write(msg, &mut reply),
        callnr::VFS_LSEEK => readwrite::do_lseek(msg, &mut reply),

        // ─── Status ──────────────────────────────────────────────
        callnr::VFS_STAT => stadir::do_stat(msg, &mut reply),
        callnr::VFS_FSTAT => stadir::do_fstat(msg, &mut reply),
        callnr::VFS_LSTAT => stadir::do_lstat(msg, &mut reply),
        callnr::VFS_GETDENTS => stadir::do_getdents(msg, &mut reply),
        callnr::VFS_STATVFS => stadir::do_statvfs(msg, &mut reply),
        callnr::VFS_FSTATVFS => stadir::do_fstatvfs(msg, &mut reply),
        callnr::VFS_GETCWD | callnr::VFS_GETCWD_PUB => stadir::do_getcwd(msg, &mut reply),

        // ─── Directory ──────────────────────────────────────────
        callnr::VFS_CHDIR => open::do_chdir(msg, &mut reply),
        callnr::VFS_FCHDIR => open::do_fchdir(msg, &mut reply),
        callnr::VFS_CHROOT => open::do_chroot(msg, &mut reply),

        // ─── Mount/umount ────────────────────────────────────────
        callnr::VFS_MOUNT => mount::do_mount(msg, &mut reply),
        callnr::VFS_UMOUNT | callnr::VFS_MOUNT_OLD => mount::do_umount(msg, &mut reply),
        callnr::VFS_SYNC => mount::do_sync(msg, &mut reply),

        // ─── Filesystem control ──────────────────────────────────
        callnr::VFS_IOCTL => open::do_ioctl(msg, &mut reply),
        callnr::VFS_FCNTL => open::do_fcntl(msg, &mut reply),
        callnr::VFS_SELECT => match select::do_select(msg, &mut reply) {
            // Parked: no reply now; select::poll_pending() replies later.
            Ok(-1) => return None,
            other => other,
        },

        // ─── Pipe ───────────────────────────────────────────────
        callnr::VFS_PIPE2 => pipe::do_pipe(msg, &mut reply),
        callnr::VFS_DUP3 => open::do_dup2(msg, &mut reply),

        // ─── Truncate ───────────────────────────────────────────
        callnr::VFS_TRUNCATE => open::do_truncate(msg, &mut reply),
        callnr::VFS_FTRUNCATE => open::do_ftruncate(msg, &mut reply),

        // ─── Symlink / at variants ──────────────────────────────
        callnr::VFS_MKNODAT => open::do_mknodat(msg, &mut reply),
        callnr::VFS_MKDIRAT => open::do_mkdirat(msg, &mut reply),
        callnr::VFS_UNLINKAT => open::do_unlinkat(msg, &mut reply),
        callnr::VFS_RENAMEAT => open::do_renameat(msg, &mut reply),
        callnr::VFS_LINKAT => open::do_linkat(msg, &mut reply),
        callnr::VFS_SYMLINKAT => symlink::do_symlinkat(msg, &mut reply),
        callnr::VFS_READLINKAT => symlink::do_readlinkat(msg, &mut reply),
        callnr::VFS_FACCESSAT => open::do_faccessat(msg, &mut reply),
        callnr::VFS_OPENAT => open::do_openat(msg, &mut reply),

        // ─── Access ──────────────────────────────────────────────
        callnr::VFS_ACCESS => open::do_access(msg, &mut reply),

        // ─── Socket operations ─────────────────────────────────
        VFS_SOCKET => socket::do_socket(msg, &mut reply),
        VFS_BIND => socket::do_bind(msg, &mut reply),
        VFS_LISTEN => socket::do_listen(msg, &mut reply),
        VFS_ACCEPT => socket::do_accept(msg, &mut reply),
        VFS_CONNECT => socket::do_connect(msg, &mut reply),
        VFS_SOCKETPAIR => socket::do_socketpair(msg, &mut reply),
        VFS_SENDTO => socket::do_sendto(msg, &mut reply),
        VFS_RECVFROM => socket::do_recvfrom(msg, &mut reply),
        VFS_SENDMSG => socket::do_sendmsg(msg, &mut reply),
        VFS_RECVMSG => socket::do_recvmsg(msg, &mut reply),
        VFS_SHUTDOWN => socket::do_shutdown(msg, &mut reply),
        VFS_SETSOCKOPT => socket::do_setsockopt(msg, &mut reply),
        VFS_GETSOCKOPT => socket::do_getsockopt(msg, &mut reply),
        VFS_GETSOCKNAME => socket::do_getsockname(msg, &mut reply),
        VFS_GETPEERNAME => socket::do_getpeername(msg, &mut reply),

        // ─── Extended attributes ────────────────────────────────
        VFS_GETXATTR => xattr::do_getxattr(msg, &mut reply),
        VFS_SETXATTR => xattr::do_setxattr(msg, &mut reply),
        VFS_LISTXATTR => xattr::do_listxattr(msg, &mut reply),
        VFS_REMOVEXATTR => xattr::do_removexattr(msg, &mut reply),

        // ─── Misc ───────────────────────────────────────────────
        // VFS_REBOOT is handled by PM; the VFS layer just acks it.
        callnr::VFS_REBOOT => {
            reply.set_m_type(0);
            Ok(0)
        }

        _ => {
            reply.set_m_type(Error::NoSys as u32);
            return Some(reply);
        }
    };

    if let Err(e) = result {
        reply.set_m_type(e as u32);
    }
    Some(reply)
}

/// A small fixed-capacity key/value map backed by a flat array of slots.
///
/// Replaces `heapless::FnvIndexMap`, which pulls in `hash32` → `byteorder`
/// (not `no_std`), unavailable on `x86_64-unknown-none`.
#[derive(Debug, Clone)]
pub struct FixedMap<K: PartialEq + Clone, V: Clone, const N: usize> {
    slots: [Option<(K, V)>; N],
}

impl<K: PartialEq + Clone, V: Clone, const N: usize> FixedMap<K, V, N> {
    pub const fn new() -> Self {
        Self { slots: [const { None }; N] }
    }

    /// Insert or replace `key` → `value`. Returns `Err(())` when the map is full.
    pub fn insert(&mut self, key: K, value: V) -> Result<(), ()> {
        for slot in self.slots.iter_mut() {
            if let Some((k, v)) = slot {
                if *k == key {
                    *v = value;
                    return Ok(());
                }
            }
        }
        for slot in self.slots.iter_mut() {
            if slot.is_none() {
                *slot = Some((key, value));
                return Ok(());
            }
        }
        Err(())
    }

    /// Lookup by key; `Q` may be a borrowed form of `K` (e.g. `&[u8]` for
    /// `K = [u8; N]`).
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.slots.iter().find_map(|slot| {
            slot.as_ref()
                .filter(|(k, _)| k.borrow() == key)
                .map(|(_, v)| v)
        })
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.get(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }

    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.slots.iter_mut().find_map(|slot| {
            slot.as_mut()
                .filter(|(k, _)| k.borrow() == key)
                .map(|(_, v)| v)
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.slots.iter().filter_map(|slot| slot.as_ref().map(|(k, _)| k))
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.slots.iter().filter_map(|slot| slot.as_ref().map(|(_, v)| v))
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        for slot in self.slots.iter_mut() {
            if let Some((k, _)) = slot {
                if k.borrow() == key {
                    return Some(core::mem::take(slot).unwrap().1);
                }
            }
        }
        None
    }
}
