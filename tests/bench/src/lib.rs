//! Performance Benchmarks for Minix3-Rust
//!
//! This module contains performance benchmarks for kernel operations.
//!
//! # Running Benchmarks
//!
//! ```bash
//! cargo bench --package tests-bench
//! ```

#![cfg(bench)]
#![feature(test)]
#![no_std]

extern crate test;

pub mod syscall_bench;
pub mod mm_bench;
pub mod schedule_bench;
