//! Tests for kernel components.
//!
//! This module tests kernel-level functionality:
//! - System call number constants
//! - Memory management structures
//! - Process scheduling structures
//! - IPC structures

#![cfg(test)]

mod mm_tests;
mod proc_tests;
mod schedule_tests;
mod syscall_tests;
