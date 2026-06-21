//! IPC protocol definitions shared between kernel and user space.

#![no_std]

pub mod flags;
pub mod notify;
pub mod grant;
pub mod sef;
