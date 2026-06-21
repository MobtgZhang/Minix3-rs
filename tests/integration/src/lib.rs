//! Integration Tests for Minix3-Rust
//!
//! This module contains integration tests that verify the interaction
//! between different kernel components and system servers.
//!
//! Integration tests are designed to run on bare-metal or in a VM
//! environment and test the complete system behavior.

#![cfg(test)]
#![no_std]

pub mod syscall_integration;
pub mod vfs_integration;
pub mod mm_integration;
pub mod ipc_integration;

/// Test configuration for integration tests
#[derive(Debug, Clone, Copy)]
pub struct TestConfig {
    /// Enable verbose output
    pub verbose: bool,
    /// Test timeout in milliseconds
    pub timeout_ms: u64,
    /// Number of iterations for stress tests
    pub iterations: usize,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self {
            verbose: false,
            timeout_ms: 10000,
            iterations: 1,
        }
    }
}

/// Global test configuration
static TEST_CONFIG: spin::RwLock<TestConfig> = spin::RwLock::new(TestConfig::default());

/// Initialize test configuration
pub fn init(config: TestConfig) {
    *TEST_CONFIG.write() = config;
}

/// Get current test configuration
pub fn config() -> TestConfig {
    *TEST_CONFIG.read()
}
