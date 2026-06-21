//! CPU register context saved across context switches.
//!
//! The concrete layout is supplied by the `arch` crate, which picks the
//! appropriate struct for the current ISA via a `cfg(target_arch)`.
//! This module simply re-exports it so the kernel can write
//! `crate::proc::context::Context` and remain architecture-agnostic.

#![no_std]

pub use arch::context::Context;
