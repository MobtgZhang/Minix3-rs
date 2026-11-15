//! Tests for common types used across the kernel.
//!
//! This module tests:
//! - Endpoint creation and comparison
//! - Error code handling
//! - Message structure
//! - ELF parsing
//! - Constants validation
//! - POSIX compatibility

#![cfg(test)]

mod consts_tests;
mod elf_tests;
mod endpoint_tests;
mod error_tests;
mod message_tests;
mod posix_tests;
mod boot_info_tests;
