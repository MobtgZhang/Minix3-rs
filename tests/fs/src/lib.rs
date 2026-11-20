//! Tests for filesystem structures.
//!
//! This module tests:
//! - VFS inode and vnode operations
//! - File descriptor management
//! - Path resolution
//! - Directory operations

#![cfg(test)]

mod fs_tests;
#[path = "../../../source/crates/fs/ext2/src/disk_layout.rs"]
mod ext2_disk_layout;
#[path = "../../../source/crates/fs/isofs/src/read_window.rs"]
mod isofs_read_window;
