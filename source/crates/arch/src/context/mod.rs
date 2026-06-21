//! CPU register context saved across context switches.
//!
//! Each architecture provides its own layout. This module contains the public API
//! and per-ISA concrete structures.

#![no_std]

#[cfg(target_arch = "x86_64")]
pub type Context = self::x86_64::X86_64Context;
#[cfg(target_arch = "x86")]
pub type Context = self::i386::I386Context;
#[cfg(target_arch = "aarch64")]
pub type Context = self::aarch64::Aarch64Context;
#[cfg(target_arch = "riscv64")]
pub type Context = self::riscv64::RiscvContext;
#[cfg(target_arch = "loongarch64")]
pub type Context = self::loongarch64::LoongArchContext;

#[cfg(target_arch = "x86_64")]
pub use self::x86_64 as current;
#[cfg(target_arch = "x86")]
pub use self::i386 as current;
#[cfg(target_arch = "aarch64")]
pub use self::aarch64 as current;
#[cfg(target_arch = "riscv64")]
pub use self::riscv64 as current;
#[cfg(target_arch = "loongarch64")]
pub use self::loongarch64 as current;

#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86")]
pub mod i386;
#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "riscv64")]
pub mod riscv64;
#[cfg(target_arch = "loongarch64")]
pub mod loongarch64;
