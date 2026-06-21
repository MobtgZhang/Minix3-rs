//! Kernel-call helpers. The kernel exposes a "do_kernel_call" entry that
//! allows servers to invoke privileged operations (process control, etc.)
//! that are not exposed as ordinary syscalls.

#![no_std]

use common::consts::MSG_SIZE;
use common::error::Result;
use common::{Endpoint, RawMessage};

use crate::syscall::kc;

/// Send a kernel call (e.g. PM_EXEC, PM_FORK) and wait for the reply.
///
/// In the current scaffold the kernel call shares the IPC syscall ABI:
/// args[0]=system endpoint, args[1]=message pointer. The kernel reads
/// `m_type` to dispatch to the right handler.
pub fn kernel_call(msg: &mut RawMessage) -> Result<()> {
    let args = [
        common::consts::SYSTEM_ENDPOINT as u64,
        msg as *mut RawMessage as u64,
        0,
        0,
        0,
        0,
    ];
    let r = unsafe { arch::current::userland::syscall(kc::SYS_SENDREC as u32, args.as_ptr()) };
    if r < 0 {
        Err(common::Error::from_errno(r))
    } else {
        Ok(())
    }
}

/// Retrieve the system info block populated at boot.
pub fn getsysinfo(_which: u32) -> Result<RawMessage> {
    let mut msg = RawMessage::zeroed();
    let args = [
        common::consts::SYSTEM_ENDPOINT as u64,
        &mut msg as *mut RawMessage as u64,
        0,
        0,
        0,
        0,
    ];
    let _ = unsafe { arch::current::userland::syscall(kc::SYS_GETINFO as u32, args.as_ptr()) };
    Ok(msg)
}

/// Convenience: PM endpoint constant.
pub const PM_ENDPOINT: Endpoint = Endpoint::new(0x12);

/// VFS endpoint.
pub const VFS_ENDPOINT: Endpoint = Endpoint::new(0x14);

/// Reincarnation server endpoint.
pub const RS_ENDPOINT: Endpoint = Endpoint::new(0x1A);

/// System task endpoint.
pub const SYSTEM_ENDPOINT: Endpoint = Endpoint::new(common::consts::SYSTEM_ENDPOINT);

/// Clock task endpoint.
pub const CLOCK_ENDPOINT: Endpoint = Endpoint::new(common::consts::CLOCK_ENDPOINT);

/// Memory size helper.
pub const fn msg_size() -> usize {
    MSG_SIZE
}
