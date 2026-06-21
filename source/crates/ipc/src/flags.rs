//! IPC send/receive flags.

bitflags::bitflags! {
    /// Flags accepted by `sys_send` / `sys_receive` / `sys_sendrec`.
    #[derive(Copy, Clone, Debug, Eq, PartialEq)]
    pub struct IpcFlags: u32 {
        /// Non-blocking operation; return immediately if the operation would block.
        const NON_BLOCKING = 0x01;
        /// Allow sending to ANY endpoint (kernel may replace with real sender).
        const ALLOW_ANY    = 0x02;
        /// Send and then receive atomically.
        const SEND_RECV    = 0x04;
        /// From kernel: caller is system task.
        const FROM_KERNEL  = 0x10;
    }
}
