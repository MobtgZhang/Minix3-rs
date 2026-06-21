//! DS Store module.
//!
//! This module provides the data storage functionality for DS.

use common::Endpoint;

/// Data type constants
pub const DS_TYPE_U32: u32 = 1;
pub const DS_TYPE_LABEL: u32 = 2;
pub const DS_TYPE_STR: u32 = 3;
pub const DS_TYPE_MEM: u32 = 4;

/// Maximum key length
pub const MAX_KEY_LEN: usize = 64;
/// Maximum value length
pub const MAX_VAL_LEN: usize = 256;
/// Maximum entries
pub const MAX_ENTRIES: usize = 128;

/// Entry flags
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryFlags {
    pub bits: u32,
}

impl EntryFlags {
    pub const fn empty() -> Self {
        Self { bits: 0 }
    }

    pub const fn system() -> Self {
        Self { bits: 1 }
    }

    pub const fn readonly() -> Self {
        Self { bits: 2 }
    }

    pub fn contains(&self, other: EntryFlags) -> bool {
        (self.bits & other.bits) != 0
    }
}

/// Data entry
#[derive(Debug, Clone, Copy)]
pub struct DataEntry {
    /// Whether entry is valid
    pub valid: bool,
    /// Entry flags
    pub flags: EntryFlags,
    /// Data type
    pub dtype: u32,
    /// Owner endpoint
    pub owner: Endpoint,
    /// Key
    pub key: [u8; MAX_KEY_LEN],
    /// Key length
    pub key_len: usize,
    /// Value (generic)
    pub value: [u8; MAX_VAL_LEN],
    /// Value length
    pub value_len: usize,
}

impl DataEntry {
    pub const fn empty() -> Self {
        Self {
            valid: false,
            flags: EntryFlags::empty(),
            dtype: 0,
            owner: Endpoint::new(0),
            key: [0; MAX_KEY_LEN],
            key_len: 0,
            value: [0; MAX_VAL_LEN],
            value_len: 0,
        }
    }

    pub fn set_key(&mut self, key: &[u8]) {
        let len = key.len().min(MAX_KEY_LEN - 1);
        self.key[..len].copy_from_slice(&key[..len]);
        self.key_len = len;
        self.key[len] = 0;
    }

    pub fn get_key(&self) -> &[u8] {
        &self.key[..self.key_len]
    }

    pub fn set_value(&mut self, value: &[u8]) {
        let len = value.len().min(MAX_VAL_LEN);
        self.value[..len].copy_from_slice(&value[..len]);
        self.value_len = len;
    }

    pub fn get_value(&self) -> &[u8] {
        &self.value[..self.value_len]
    }
}

/// Data store
pub static mut STORE: [DataEntry; MAX_ENTRIES] = [DataEntry::empty(); MAX_ENTRIES];

/// Find entry by key.
pub fn find_entry(key: &[u8]) -> Option<usize> {
    unsafe {
        for (i, entry) in STORE.iter().enumerate() {
            if entry.valid && entry.key_len == key.len() && &entry.key[..key.len()] == key {
                return Some(i);
            }
        }
    }
    None
}

/// Find or allocate entry by key.
pub fn find_or_alloc_entry(key: &[u8]) -> Option<usize> {
    unsafe {
        let mut free = None;
        for (i, entry) in STORE.iter().enumerate() {
            if entry.valid && entry.key_len == key.len() && &entry.key[..key.len()] == key {
                return Some(i);
            }
            if !entry.valid && free.is_none() {
                free = Some(i);
            }
        }
        free
    }
}

/// Allocate a new entry.
pub fn alloc_entry(key: &[u8]) -> Option<usize> {
    let idx = find_or_alloc_entry(key)?;
    unsafe {
        STORE[idx] = DataEntry::empty();
        STORE[idx].valid = true;
        STORE[idx].set_key(key);
    }
    Some(idx)
}

/// Free an entry.
pub fn free_entry(idx: usize) {
    if idx < MAX_ENTRIES {
        unsafe {
            STORE[idx] = DataEntry::empty();
        }
    }
}

/// Get entry by index.
pub fn get_entry(idx: usize) -> Option<&'static DataEntry> {
    if idx >= MAX_ENTRIES {
        return None;
    }
    unsafe {
        if STORE[idx].valid {
            Some(&STORE[idx])
        } else {
            None
        }
    }
}

/// Get mutable entry by index.
pub fn get_entry_mut(idx: usize) -> Option<&'static mut DataEntry> {
    if idx >= MAX_ENTRIES {
        return None;
    }
    unsafe {
        if STORE[idx].valid {
            Some(&mut STORE[idx])
        } else {
            None
        }
    }
}

/// Clear all entries.
pub fn clear_all() {
    unsafe {
        for entry in STORE.iter_mut() {
            *entry = DataEntry::empty();
        }
    }
}

/// Count valid entries.
pub fn count_entries() -> usize {
    unsafe {
        STORE.iter().filter(|e| e.valid).count()
    }
}
