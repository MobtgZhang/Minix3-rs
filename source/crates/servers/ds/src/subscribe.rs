//! DS Subscribe module.
//!
//! This module provides the subscription functionality for DS.

use crate::store::MAX_ENTRIES;
use common::Endpoint;

/// Maximum subscribers
const MAX_SUBSCRIBERS: usize = 64;
/// Maximum pattern length
const MAX_PATTERN_LEN: usize = 64;

/// Subscription flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubFlags {
    None,
    Initial,
}

/// Subscriber
#[derive(Debug, Clone, Copy)]
pub struct Subscriber {
    /// Whether subscriber is active
    pub active: bool,
    /// Subscriber endpoint
    pub endpoint: Endpoint,
    /// Key pattern
    pub pattern: [u8; MAX_PATTERN_LEN],
    /// Pattern length
    pub pattern_len: usize,
    /// Flags
    pub flags: SubFlags,
    /// Pending notification
    pub pending: bool,
}

impl Subscriber {
    pub const fn empty() -> Self {
        Self {
            active: false,
            endpoint: Endpoint::new(0),
            pattern: [0; MAX_PATTERN_LEN],
            pattern_len: 0,
            flags: SubFlags::None,
            pending: false,
        }
    }

    pub fn set_pattern(&mut self, pattern: &[u8]) {
        let len = pattern.len().min(MAX_PATTERN_LEN - 1);
        self.pattern[..len].copy_from_slice(&pattern[..len]);
        self.pattern_len = len;
        self.pattern[len] = 0;
    }

    pub fn matches(&self, key: &[u8]) -> bool {
        if self.pattern_len == 0 {
            return false;
        }
        // Simple prefix matching
        key.starts_with(&self.pattern[..self.pattern_len])
    }
}

/// Subscriber table
static mut SUBSCRIBERS: [Subscriber; MAX_SUBSCRIBERS] = [Subscriber::empty(); MAX_SUBSCRIBERS];

/// Find subscriber by endpoint and pattern.
pub fn find_subscriber(endpoint: Endpoint, pattern: &[u8]) -> Option<usize> {
    unsafe {
        for (i, sub) in SUBSCRIBERS.iter().enumerate() {
            if sub.active && sub.endpoint == endpoint && sub.pattern_len == pattern.len() {
                if &sub.pattern[..pattern.len()] == pattern {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Find or allocate subscriber.
pub fn find_or_alloc_subscriber(endpoint: Endpoint, pattern: &[u8]) -> Option<usize> {
    if let Some(idx) = find_subscriber(endpoint, pattern) {
        return Some(idx);
    }

    unsafe {
        for (i, sub) in SUBSCRIBERS.iter_mut().enumerate() {
            if !sub.active {
                sub.active = true;
                sub.endpoint = endpoint;
                sub.set_pattern(pattern);
                sub.flags = SubFlags::None;
                sub.pending = false;
                return Some(i);
            }
        }
    }
    None
}

/// Remove subscriber.
pub fn remove_subscriber(idx: usize) {
    if idx < MAX_SUBSCRIBERS {
        unsafe {
            SUBSCRIBERS[idx] = Subscriber::empty();
        }
    }
}

/// Remove all subscribers for an endpoint.
pub fn remove_all_for_endpoint(endpoint: Endpoint) {
    unsafe {
        for sub in SUBSCRIBERS.iter_mut() {
            if sub.active && sub.endpoint == endpoint {
                *sub = Subscriber::empty();
            }
        }
    }
}

/// Count subscribers matching a key.
pub fn count_matching(key: &[u8]) -> usize {
    let mut count = 0;
    unsafe {
        for sub in SUBSCRIBERS.iter() {
            if sub.active && sub.matches(key) {
                count += 1;
            }
        }
    }
    count
}

/// Set pending flag for subscriber.
pub fn set_pending(idx: usize) {
    if idx < MAX_SUBSCRIBERS {
        unsafe {
            SUBSCRIBERS[idx].pending = true;
        }
    }
}

/// Check if subscriber has pending notification.
pub fn is_pending(idx: usize) -> bool {
    if idx < MAX_SUBSCRIBERS {
        unsafe { SUBSCRIBERS[idx].pending }
    } else {
        false
    }
}

/// Clear pending flag.
pub fn clear_pending(idx: usize) {
    if idx < MAX_SUBSCRIBERS {
        unsafe {
            SUBSCRIBERS[idx].pending = false;
        }
    }
}

/// Count active subscribers.
pub fn count_subscribers() -> usize {
    let mut count = 0;
    unsafe {
        for sub in SUBSCRIBERS.iter() {
            if sub.active {
                count += 1;
            }
        }
    }
    count
}
