//! libsys – userland system call wrappers (libminix replacement).
//!
//! Provides ergonomic Rust wrappers around kernel system calls and IPC.

#![no_std]

pub mod syscall;
pub mod ipc;
pub mod kcall;
pub mod env;

pub use syscall::*;
pub use ipc::*;
pub use kcall::*;
