//! Common types shared across kernel, servers, drivers, and user space.
//!
//! **Architecture-specific code does NOT live here** – it lives in the
//! `arch` crate, which exposes the same API for every supported ISA.
//! This crate stays purely ISA-agnostic so that `common` can be reused
//! from user-mode servers without dragging in kernel-only code.

#![no_std]

pub mod endpoint;
pub mod message;
pub mod sysv_ipc;
pub mod error;
pub mod consts;
pub mod boot_info;
pub mod log;
pub mod elf;

pub use endpoint::Endpoint;
pub use message::RawMessage;
pub use error::Error;
pub use crate::log::{Level, Sink, set_sink};
