//! VM Shared memory module.
//!
//! This module handles shared memory regions.

use crate::region::VmRegion;

/// Shared memory region
#[derive(Debug, Clone, Copy)]
pub struct SharedMem {
    pub region: VmRegion,
    pub key: u32,
    pub ref_count: u32,
}

/// Maximum shared memory regions
const MAX_SHM: usize = 32;

static mut SHM_REGIONS: [Option<SharedMem>; MAX_SHM] = [None; MAX_SHM];

/// Allocate shared memory.
pub fn shm_allocate(key: u32, size: usize) -> Option<usize> {
    unsafe {
        for (i, shm) in SHM_REGIONS.iter_mut().enumerate() {
            if shm.is_none() {
                *shm = Some(SharedMem {
                    region: VmRegion::new(0, size),
                    key,
                    ref_count: 1,
                });
                return Some(i);
            }
        }
    }
    None
}

/// Find shared memory by key.
pub fn shm_lookup(key: u32) -> Option<usize> {
    unsafe {
        for (i, shm) in SHM_REGIONS.iter().enumerate() {
            if let Some(ref s) = shm {
                if s.key == key {
                    return Some(i);
                }
            }
        }
    }
    None
}

/// Get shared memory reference count.
pub fn shm_get_ref(idx: usize) -> u32 {
    if idx < MAX_SHM {
        unsafe { SHM_REGIONS[idx].map(|s| s.ref_count).unwrap_or(0) }
    } else {
        0
    }
}

/// Increment shared memory reference.
pub fn shm_inc_ref(idx: usize) {
    if idx < MAX_SHM {
        unsafe {
            if let Some(ref mut s) = SHM_REGIONS[idx] {
                s.ref_count += 1;
            }
        }
    }
}

/// Decrement shared memory reference.
pub fn shm_dec_ref(idx: usize) -> bool {
    if idx < MAX_SHM {
        unsafe {
            if let Some(ref mut s) = SHM_REGIONS[idx] {
                s.ref_count = s.ref_count.saturating_sub(1);
                return s.ref_count == 0;
            }
        }
    }
    false
}
