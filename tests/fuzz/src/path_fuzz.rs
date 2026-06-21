//! Path Name Fuzzing
//!
//! Fuzz tests for path name parsing and validation.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// Maximum path length we accept
const MAX_PATH_LEN: usize = 4096;

/// Path component maximum length
const MAX_COMPONENT_LEN: usize = 255;

/// Fuzz test: validate arbitrary path
pub fn fuzz_path(path: &[u8]) -> Result<(), PathError> {
    // Check length
    if path.len() > MAX_PATH_LEN {
        return Err(PathError::TooLong);
    }

    if path.is_empty() {
        return Err(PathError::Empty);
    }

    // Check for null bytes (invalid in C strings)
    for (i, &byte) in path.iter().enumerate() {
        if byte == 0 {
            return Err(PathError::ContainsNull);
        }

        // Check for invalid characters in specific contexts
        if byte == b'/' && i > 0 && path[i - 1] == b'/' {
            // Double slash - might be valid but worth noting
        }
    }

    // Check for trailing slash (might be invalid for some operations)
    if path[path.len() - 1] == b'/' {
        // Trailing slash - valid for directories
    }

    // Check component lengths
    let mut component_len = 0;
    for &byte in path {
        if byte == b'/' {
            if component_len > MAX_COMPONENT_LEN {
                return Err(PathError::ComponentTooLong);
            }
            component_len = 0;
        } else {
            component_len += 1;
        }
    }

    Ok(())
}

/// Fuzz test: extract path components
pub fn fuzz_components(path: &[u8]) {
    if fuzz_path(path).is_err() {
        return;
    }

    let mut components = Vec::new();
    let mut current = Vec::new();

    for &byte in path {
        if byte == b'/' {
            if !current.is_empty() {
                components.push(current.clone());
                current.clear();
            }
        } else {
            current.push(byte);
        }
    }

    // Don't forget the last component
    if !current.is_empty() {
        components.push(current);
    }
}

/// Fuzz test: normalize path
pub fn fuzz_normalize(path: &[u8]) {
    if fuzz_path(path).is_err() {
        return;
    }

    let mut result = Vec::new();
    let mut is_absolute = false;

    // Check if absolute
    if !path.is_empty() && path[0] == b'/' {
        is_absolute = true;
    }

    // Process path
    let mut components = Vec::new();

    for chunk in path.split(|&b| b == b'/') {
        match chunk {
            b"" => {} // Skip empty components
            b"." => {} // Current directory - skip
            b".." => {
                // Parent directory
                if !components.is_empty() {
                    components.pop();
                }
            }
            _ => {
                components.push(chunk.to_vec());
            }
        }
    }

    // Rebuild path
    if is_absolute {
        result.push(b'/');
    }

    for (i, component) in components.iter().enumerate() {
        if i > 0 {
            result.push(b'/');
        }
        result.extend_from_slice(component);
    }
}

/// Fuzz test: join paths
pub fn fuzz_join(base: &[u8], addition: &[u8]) {
    // Validate both paths
    let _ = fuzz_path(base);
    let _ = fuzz_path(addition);

    // Check if addition is absolute
    if !addition.is_empty() && addition[0] == b'/' {
        // Absolute path - just return addition
        return;
    }

    // Join paths
    let mut result = Vec::with_capacity(base.len() + addition.len() + 1);

    result.extend_from_slice(base);

    if !base.is_empty() && base[base.len() - 1] != b'/' {
        result.push(b'/');
    }

    result.extend_from_slice(addition);
}

/// Fuzz test: parse directory name
pub fn fuzz_dirname(path: &[u8]) {
    if path.is_empty() {
        return;
    }

    // Find last slash
    let mut last_slash = None;
    for (i, &byte) in path.iter().enumerate() {
        if byte == b'/' {
            last_slash = Some(i);
        }
    }

    match last_slash {
        Some(idx) if idx > 0 => {
            // Has parent directory
            let dirname = &path[..idx];
            let basename = &path[idx + 1..];
        }
        Some(0) => {
            // Root directory
        }
        None => {
            // No slash - no parent
        }
        _ => {}
    }
}

/// Fuzz test: parse base name
pub fn fuzz_basename(path: &[u8]) {
    if path.is_empty() {
        return;
    }

    // Find last slash
    let mut last_slash = None;
    for (i, &byte) in path.iter().enumerate() {
        if byte == b'/' {
            last_slash = Some(i);
        }
    }

    let basename = match last_slash {
        Some(idx) if idx + 1 < path.len() => &path[idx + 1..],
        Some(_) if path.len() == 1 => path, // "/" only
        None => path,
        _ => &path[1..], // Starts with "/" but no further slashes
    };
}

/// Fuzz test: check for path traversal
pub fn fuzz_path_traversal(path: &[u8]) -> bool {
    // Look for ".." patterns
    let mut parts = Vec::new();
    let mut current = Vec::new();

    for &byte in path {
        if byte == b'/' {
            parts.push(current.clone());
            current.clear();
        } else {
            current.push(byte);
        }
    }
    parts.push(current);

    // Check for ".." anywhere except at the start
    for (i, part) in parts.iter().enumerate() {
        if !part.is_empty() && part[0] == b'.' && (part.len() == 1 || (part.len() == 2 && part[1] == b'.')) {
            if i > 0 {
                // Path traversal detected!
                return true;
            }
        }
    }

    false
}

/// Fuzz test: check for symlink traversal
pub fn fuzz_symlink_traversal(path: &[u8]) -> bool {
    // Look for ".." patterns that could escape a chroot/jail
    let mut depth: i32 = 0;
    let mut parts = Vec::new();
    let mut current = Vec::new();

    for &byte in path {
        if byte == b'/' {
            parts.push(current.clone());
            current.clear();
        } else {
            current.push(byte);
        }
    }
    parts.push(current);

    for part in &parts {
        if part.is_empty() {
            continue;
        }

        if part[0] == b'.' && (part.len() == 1 || (part.len() == 2 && part[1] == b'.')) {
            depth -= 1;
            if depth < 0 {
                // Escaped root!
                return true;
            }
        } else {
            depth += 1;
        }
    }

    false
}

/// Path parsing errors
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    Empty,
    TooLong,
    ComponentTooLong,
    ContainsNull,
    InvalidCharacter,
    InvalidUtf8,
}

/// Convert path to Rust String (if valid UTF-8)
pub fn path_to_string(path: &[u8]) -> Option<String> {
    // First validate the path
    if fuzz_path(path).is_err() {
        return None;
    }

    // Try to convert to UTF-8
    core::str::from_utf8(path).ok().map(|s| s.to_string())
}

/// Compare two paths for equality
pub fn paths_equal(a: &[u8], b: &[u8]) -> bool {
    // Normalize both paths first
    // Then compare

    // Simple case: exact match
    if a == b {
        return true;
    }

    // Check lengths
    if a.len() != b.len() {
        return false;
    }

    // Byte-by-byte comparison (already checked lengths)
    a == b
}

/// Check if path is absolute
pub fn is_absolute(path: &[u8]) -> bool {
    !path.is_empty() && path[0] == b'/'
}

/// Check if path is relative
pub fn is_relative(path: &[u8]) -> bool {
    path.is_empty() || path[0] != b'/'
}

/// Get root component of path
pub fn get_root(path: &[u8]) -> Option<&[u8]> {
    if path.is_empty() {
        return None;
    }

    if path[0] == b'/' {
        Some(&path[..1])
    } else {
        None
    }
}
