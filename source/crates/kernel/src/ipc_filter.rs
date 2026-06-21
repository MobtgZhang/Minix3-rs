//! IPC filtering for Minix3-Rust.
//!
//! This module implements the IPC filter system similar to Minix3's
//! `struct ipc_filter_s` defined in `references/minix/minix/kernel/ipc_filter.h`.
//!
//! IPC filters provide fine-grained control over which processes can send
//! messages to a destination, based on the source endpoint and message type.

#![no_std]

use common::Endpoint;

// ============================================================================
// Constants
// ============================================================================

/// No filtering (allow all)
pub const IPCF_NONE: i32 = 0;
/// Blacklist mode: block listed sources/types, allow others
pub const IPCF_BLACKLIST: i32 = 1;
/// Whitelist mode: only allow listed sources/types, block others
pub const IPCF_WHITELIST: i32 = 2;

/// Maximum number of filter elements
pub const IPCF_MAX_ELEMENTS: usize = 16;

/// Special endpoint value meaning "any source"
pub const IPCF_ANY: Endpoint = Endpoint::new(0xFFFFFFFF);

/// Filter element types
pub const IPCF_TYPE_UNCOND: u8 = 0;  // Unconditional
pub const IPCF_TYPE_SOURCE: u8 = 1;   // Match by source endpoint
pub const IPCF_TYPE_TYPE: u8 = 2;     // Match by message type

// ============================================================================
// Data Structures
// ============================================================================

/// IPC filter element
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct IpcFilterElement {
    /// Element type (unconditional, source match, or type match)
    pub filter_type: u8,
    /// Reserved for alignment
    pub reserved: [u8; 3],
    /// Message source endpoint to match (ANY for any source)
    pub m_source: Endpoint,
    /// Message type to match (-1 for any type)
    pub m_type: i32,
}

impl IpcFilterElement {
    /// Create an unconditional filter element (always matches)
    pub const fn unconditional() -> Self {
        Self {
            filter_type: IPCF_TYPE_UNCOND,
            reserved: [0; 3],
            m_source: IPCF_ANY,
            m_type: -1,
        }
    }

    /// Create a source-matching filter element
    pub const fn source(source: Endpoint) -> Self {
        Self {
            filter_type: IPCF_TYPE_SOURCE,
            reserved: [0; 3],
            m_source: source,
            m_type: -1,
        }
    }

    /// Create a type-matching filter element
    pub const fn msg_type(msg_type: i32) -> Self {
        Self {
            filter_type: IPCF_TYPE_TYPE,
            reserved: [0; 3],
            m_source: IPCF_ANY,
            m_type: msg_type,
        }
    }

    /// Create a combined source and type filter
    pub const fn source_and_type(source: Endpoint, msg_type: i32) -> Self {
        Self {
            filter_type: IPCF_TYPE_UNCOND,
            reserved: [0; 3],
            m_source: source,
            m_type: msg_type,
        }
    }

    /// Check if this element matches the given source and type
    pub fn matches(&self, source: Endpoint, msg_type: i32) -> bool {
        match self.filter_type {
            IPCF_TYPE_UNCOND => {
                // Match if both source and type are "any"
                (self.m_source == IPCF_ANY || self.m_source == source) &&
                (self.m_type == -1 || self.m_type == msg_type)
            }
            IPCF_TYPE_SOURCE => {
                self.m_source == source
            }
            IPCF_TYPE_TYPE => {
                self.m_type == msg_type
            }
            _ => false,
        }
    }
}

/// IPC filter structure
///
/// An IPC filter controls which IPC messages are allowed to reach a process.
/// It can operate in three modes:
/// - NONE: No filtering, allow all messages
/// - BLACKLIST: Block specified sources/types, allow others
/// - WHITELIST: Only allow specified sources/types, block others
#[derive(Clone)]
pub struct IpcFilter {
    /// Filter type (NONE, BLACKLIST, or WHITELIST)
    pub filter_type: i32,
    /// Number of active filter elements
    pub num_elements: usize,
    /// Flags (reserved for future use)
    pub flags: u32,
    /// Filter elements
    elements: [IpcFilterElement; IPCF_MAX_ELEMENTS],
}

impl Default for IpcFilter {
    fn default() -> Self {
        Self::new(IPCF_NONE)
    }
}

impl IpcFilter {
    /// Create a new IPC filter with the given type
    pub fn new(filter_type: i32) -> Self {
        Self {
            filter_type,
            num_elements: 0,
            flags: 0,
            elements: [IpcFilterElement::unconditional(); IPCF_MAX_ELEMENTS],
        }
    }

    /// Create a blacklist filter
    pub fn blacklist() -> Self {
        Self::new(IPCF_BLACKLIST)
    }

    /// Create a whitelist filter
    pub fn whitelist() -> Self {
        Self::new(IPCF_WHITELIST)
    }

    /// Add an element to the filter
    /// Returns true if successful, false if filter is full
    pub fn add_element(&mut self, element: IpcFilterElement) -> bool {
        if self.num_elements >= IPCF_MAX_ELEMENTS {
            return false;
        }
        self.elements[self.num_elements] = element;
        self.num_elements += 1;
        true
    }

    /// Add a source-matching element
    pub fn add_source(&mut self, source: Endpoint) -> bool {
        self.add_element(IpcFilterElement::source(source))
    }

    /// Add a message type-matching element
    pub fn add_msg_type(&mut self, msg_type: i32) -> bool {
        self.add_element(IpcFilterElement::msg_type(msg_type))
    }

    /// Add a combined source and type element
    pub fn add_source_type(&mut self, source: Endpoint, msg_type: i32) -> bool {
        self.add_element(IpcFilterElement::source_and_type(source, msg_type))
    }

    /// Clear all filter elements
    pub fn clear(&mut self) {
        self.num_elements = 0;
        for elem in self.elements.iter_mut() {
            *elem = IpcFilterElement::unconditional();
        }
    }

    /// Check if a specific element matches
    fn element_matches(&self, index: usize, source: Endpoint, msg_type: i32) -> bool {
        if index >= self.num_elements {
            return false;
        }
        self.elements[index].matches(source, msg_type)
    }

    /// Check if any element in the filter matches
    fn any_match(&self, source: Endpoint, msg_type: i32) -> bool {
        for i in 0..self.num_elements {
            if self.element_matches(i, source, msg_type) {
                return true;
            }
        }
        false
    }

    /// Check if IPC from source with msg_type is allowed
    pub fn allow(&self, source: Endpoint, msg_type: i32) -> bool {
        match self.filter_type {
            IPCF_NONE => true,
            IPCF_BLACKLIST => !self.any_match(source, msg_type),
            IPCF_WHITELIST => {
                if self.num_elements == 0 {
                    true // Empty whitelist allows all
                } else {
                    self.any_match(source, msg_type)
                }
            }
            _ => true,
        }
    }

    /// Get the number of elements
    pub fn len(&self) -> usize {
        self.num_elements
    }

    /// Check if filter is empty
    pub fn is_empty(&self) -> bool {
        self.num_elements == 0
    }

    /// Get an element by index
    pub fn get(&self, index: usize) -> Option<IpcFilterElement> {
        if index >= self.num_elements {
            None
        } else {
            Some(self.elements[index])
        }
    }
}

impl core::fmt::Debug for IpcFilter {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mode = match self.filter_type {
            IPCF_NONE => "NONE",
            IPCF_BLACKLIST => "BLACKLIST",
            IPCF_WHITELIST => "WHITELIST",
            _ => "UNKNOWN",
        };
        f.debug_struct("IpcFilter")
            .field("filter_type", &mode)
            .field("num_elements", &self.num_elements)
            .finish()
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_filter_blacklist() {
        let mut filter = IpcFilter::blacklist();
        filter.add_source(Endpoint::new(100));
        
        // Source 100 should be blocked
        assert!(!filter.allow(Endpoint::new(100), 0));
        // Other sources should be allowed
        assert!(filter.allow(Endpoint::new(200), 0));
    }

    #[test]
    fn test_filter_whitelist() {
        let mut filter = IpcFilter::whitelist();
        filter.add_source(Endpoint::new(100));
        filter.add_source(Endpoint::new(200));
        
        // Sources 100 and 200 should be allowed
        assert!(filter.allow(Endpoint::new(100), 0));
        assert!(filter.allow(Endpoint::new(200), 0));
        // Other sources should be blocked
        assert!(!filter.allow(Endpoint::new(300), 0));
    }

    #[test]
    fn test_filter_msg_type() {
        let mut filter = IpcFilter::whitelist();
        filter.add_msg_type(5);
        
        // Message type 5 should be allowed from any source
        assert!(filter.allow(Endpoint::new(100), 5));
        assert!(filter.allow(Endpoint::new(200), 5));
        // Other message types should be blocked
        assert!(!filter.allow(Endpoint::new(100), 10));
    }

    #[test]
    fn test_filter_source_and_type() {
        let mut filter = IpcFilter::whitelist();
        filter.add_source_type(Endpoint::new(100), 5);
        
        // Source 100, type 5 should be allowed
        assert!(filter.allow(Endpoint::new(100), 5));
        // Source 100, other types blocked
        assert!(!filter.allow(Endpoint::new(100), 10));
        // Other sources blocked
        assert!(!filter.allow(Endpoint::new(200), 5));
    }

    #[test]
    fn test_empty_whitelist() {
        let filter = IpcFilter::whitelist();
        // Empty whitelist allows all
        assert!(filter.allow(Endpoint::new(100), 0));
    }

    #[test]
    fn test_none_filter() {
        let filter = IpcFilter::new(IPCF_NONE);
        // NONE filter allows all
        assert!(filter.allow(Endpoint::new(100), 0));
        assert!(filter.allow(Endpoint::new(200), 10));
    }
}
