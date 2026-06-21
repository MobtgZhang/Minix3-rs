//! Fuzz Tests for Minix3-Rust
//!
//! This module contains fuzz tests for various kernel components.
//!
//! # Building Fuzz Targets
//!
//! ```bash
//! cargo +nightly fuzz build
//! ```
//!
//! # Running Fuzz Tests
//!
//! ```bash
//! cargo +nightly fuzz run syscall_fuzz
//! ```

#![no_std]

pub mod syscall_fuzz;
pub mod message_fuzz;
pub mod elf_fuzz;
pub mod path_fuzz;
