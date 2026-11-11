//! Boot information passed from the UEFI bootloader to the kernel.
//!
//! Re-exports the shared `common::BootInfo` so existing kernel code
//! can keep using `crate::boot::BootInfo` without churn.



pub use common::boot_info::{BootInfo, FramebufferInfo, MemoryMapEntry};
