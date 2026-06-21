//! Architecture-independent constants used across the system.

/// Page size in bytes (4 KiB).
pub const PAGE_SIZE: usize = 4096;

/// Page shift.
pub const PAGE_SHIFT: usize = 12;

/// Kernel stack size (16 KiB) per process.
pub const KERNEL_STACK_SIZE: usize = 16 * 1024;

/// Maximum number of processes the kernel can manage.
pub const NR_PROCS: usize = 256;

/// Maximum number of endpoints (process slots + system tasks).
pub const NR_ENDPOINTS: usize = NR_PROCS;

/// IPC message payload size (in bytes). Matches Minix3 56-byte payload.
pub const MSG_PAYLOAD_SIZE: usize = 56;

/// Total message size including type/header.
pub const MSG_SIZE: usize = 64;

/// Number of slots in a process's pending message queue.
pub const NR_MSG_QUEUE: usize = 8;

/// Number of message types in the kernel call table.
pub const NR_SYS_PROCS: usize = 32;

/// System task endpoint slot.
pub const SYSTEM_ENDPOINT: u32 = 0xFFFF_FFFE;

/// Clock task endpoint slot.
pub const CLOCK_ENDPOINT: u32 = 0xFFFF_FFFD;

/// "Any" endpoint wildcard (matches any sender).
pub const ANY_ENDPOINT: u32 = 0xFFFF_FFFC;

/// "Nobody" endpoint (no sender).
pub const NO_ENDPOINT: u32 = 0xFFFF_FFFB;

/// IPC notify type ID base.
pub const NOTIFY_MESSAGE: u32 = 0xFFFF_FF00;

/// Default time slice in ticks.
pub const DEFAULT_USER_QUANTUM: usize = 5;

/// System tick rate (Hz).
pub const HZ: usize = 100;

/// INPUT driver endpoint.
pub const INPUT_ENDPOINT: u32 = 0xFFFF_FF10;

/// ATA driver endpoint.
pub const ATA_ENDPOINT: u32 = 0xFFFF_FF11;

/// Driver endpoint base. Drivers are assigned endpoints in the
/// 0xFFFF_FF10..0xFFFF_FF1F range.
pub const DRIVER_ENDPOINT_BASE: u32 = 0xFFFF_FF10;

/// Human-readable architecture name baked in at compile time. Each
/// `arch::NAME` constant returns this; the userland binaries print it on
/// start-up so it can be cross-checked against the running kernel.
pub const ARCH_NAME: &str = match () {
    #[cfg(target_arch = "x86_64")]
    () => "x86_64",
    #[cfg(target_arch = "x86")]
    () => "i386",
    #[cfg(target_arch = "aarch64")]
    () => "aarch64",
    #[cfg(target_arch = "riscv64")]
    () => "riscv64",
    #[cfg(target_arch = "loongarch64")]
    () => "loongarch64",
    #[allow(unreachable_patterns)]
    () => "unknown",
};
