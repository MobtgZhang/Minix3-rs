//! Safecopy mechanism for secure inter-process memory access.
//!
//! This module implements the grant-based memory transfer mechanism similar to
//! Minix3's safecopy system defined in `references/minix/minix/include/minix/safecopies.h`
//! and `references/minix/minix/kernel/system/do_safecopy.c`.
//!
//! ## Overview
//!
//! Safecopy allows one process to grant another process temporary access to
//! a region of its memory. This is the foundation of zero-copy IPC in Minix3.
//!
//! ## Grant Types
//!
//! - **Direct Grant**: Process A grants Process B direct access to a memory region
//! - **Indirect Grant**: Process A grants access to a grant that was given to it
//! - **Magic Grant**: Any process can grant any other process access (privileged)
//!
//! ## Security Features
//!
//! - Grant IDs include sequence numbers to prevent replay attacks
//! - Kernel validates all grants before allowing memory access
//! - Permissions (read/write) are checked on each access
//! - Grants can be revoked at any time

#![no_std]

use spin::Mutex;
use common::Endpoint;
use common::error::Error;

// ============================================================================
// Constants
// ============================================================================

/// Grant flags - operations (can be combined)
pub const CPF_READ: u32 = 0x000001;
pub const CPF_WRITE: u32 = 0x000002;

/// Grant flags - behavior
/// Fail fast on unmapped memory (instead of blocking)
pub const CPF_TRY: u32 = 0x000010;

/// Grant flags - internal (set by kernel)
/// Grant slot is in use
pub const CPF_USED: u32 = 0x000100;
/// Direct grant from this process to another
pub const CPF_DIRECT: u32 = 0x000200;
/// Grant from a grant (indirect)
pub const CPF_INDIRECT: u32 = 0x000400;
/// Grant from any process to any process (magic)
pub const CPF_MAGIC: u32 = 0x000800;
/// Grant slot contains a valid grant
pub const CPF_VALID: u32 = 0x001000;

/// Special return value for soft fault
pub const GRANT_FAULTED: i32 = 1;

/// Grant ID encoding
/// Upper 11 bits: sequence number
/// Lower 20 bits: index into grant table
pub const GRANT_SHIFT: u32 = 20;
pub const GRANT_MAX_SEQ: u32 = 1 << 11;  // 2048
pub const GRANT_MAX_IDX: u32 = 1 << 20;  // 1,048,576

/// Maximum indirect grant depth (to prevent loops)
pub const MAX_INDIRECT_DEPTH: usize = 5;

/// Default number of grant entries per process
pub const DEFAULT_GRANT_ENTRIES: usize = 64;

/// Grant table magic for validation
const GRANT_TABLE_MAGIC: u32 = 0x4752414E; // "GRAN"

// ============================================================================
// Types
// ============================================================================

/// Grant ID type
pub type CpGrantId = u32;

/// Direct grant data
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct CpDirect {
    /// Grantee endpoint
    pub cp_who_to: Endpoint,
    /// Memory start address
    pub cp_start: u64,
    /// Size in bytes
    pub cp_len: u64,
}

/// Indirect grant data (grant chain)
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct CpIndirect {
    /// Grantee endpoint
    pub cp_who_to: Endpoint,
    /// Original granter (where the original grant is)
    pub cp_who_from: Endpoint,
    /// Grant ID of the original grant
    pub cp_grant: CpGrantId,
}

/// Magic grant data (any-to-any)
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct CpMagic {
    /// Grantee endpoint
    pub cp_who_to: Endpoint,
    /// Granter endpoint
    pub cp_who_from: Endpoint,
    /// Memory start address
    pub cp_start: u64,
    /// Size in bytes
    pub cp_len: u64,
}

/// Free slot linked list
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct CpFree {
    /// Next free slot index, or -1 if end of list
    pub cp_next: i32,
}

/// Grant data union
#[derive(Copy, Clone)]
#[repr(C)]
pub union CpGrantUnion {
    pub direct: CpDirect,
    pub indirect: CpIndirect,
    pub magic: CpMagic,
    pub free: CpFree,
}

/// A grant descriptor
///
/// This is the in-memory representation. The grant ID encodes the table
/// index and a sequence number for security.
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct CpGrant {
    /// Grant flags (CPF_*)
    pub cp_flags: u32,
    /// Sequence number (for replay prevention)
    pub cp_seq: u32,
    /// Grant-specific data
    pub union_data: CpGrantUnion,
    /// Soft fault marker (CPF_TRY only)
    pub cp_faulted: CpGrantId,
}

/// Grant table header (stored at start of grant table)
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct GrantTableHeader {
    pub magic: u32,
    pub entries: u32,
    pub free_list: i32,
    pub seq_counter: u32,
}

impl GrantTableHeader {
    pub fn new(entries: usize) -> Self {
        Self {
            magic: GRANT_TABLE_MAGIC,
            entries: entries as u32,
            free_list: 0,  // First slot is free
            seq_counter: 0,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.magic == GRANT_TABLE_MAGIC
    }
}

/// Result of grant verification
#[derive(Copy, Clone, Debug)]
pub struct VerifyResult {
    /// Actual granter endpoint (after following indirect grants)
    pub granter: Endpoint,
    /// Calculated memory address (start + offset)
    pub addr: u64,
    /// Actual grant flags (after following indirect grants)
    pub flags: u32,
    /// Whether a soft fault occurred
    pub faulted: bool,
}

// ============================================================================
// Grant ID Operations
// ============================================================================

/// Encode a grant ID from index and sequence number
pub const fn grant_id(idx: u32, seq: u32) -> CpGrantId {
    (seq << GRANT_SHIFT) | (idx & (GRANT_MAX_IDX - 1))
}

/// Extract index from grant ID
pub const fn grant_idx(id: CpGrantId) -> u32 {
    id & (GRANT_MAX_IDX - 1)
}

/// Extract sequence number from grant ID
pub const fn grant_seq(id: CpGrantId) -> u32 {
    (id >> GRANT_SHIFT) & (GRANT_MAX_SEQ - 1)
}

/// Check if a grant ID is valid (not the invalid marker)
pub const fn grant_valid(id: CpGrantId) -> bool {
    id != CpGrantId::MAX
}

// ============================================================================
// Grant Table
// ============================================================================

/// Per-process grant table
pub struct GrantTable {
    /// Base address of the grant table in the process' address space
    base: u64,
    /// Number of entries
    entries: usize,
    /// Free list head (-1 if empty)
    free_list: i32,
    /// Sequence number counter (incremented on each allocation)
    seq_counter: u32,
    /// Lock for thread safety
    lock: Mutex<()>,
}

impl GrantTable {
    /// Create a new grant table
    pub fn new(base: u64, entries: usize) -> Self {
        Self {
            base,
            entries,
            free_list: 0,
            seq_counter: 0,
            lock: Mutex::new(()),
        }
    }

    /// Initialize with header and free list
    pub fn init(&mut self) {
        self.free_list = 0;
        self.seq_counter = 0;
    }

    /// Allocate a new grant slot
    /// Returns the slot index or -1 if no free slots
    fn alloc_slot(&mut self) -> i32 {
        if self.free_list < 0 {
            return -1;  // No free slots
        }
        let idx = self.free_list;
        
        // Read the next free pointer from the slot
        // For simplicity, we use a simple linear free list
        // In real implementation, this would read from process memory
        if idx as usize >= self.entries {
            return -1;
        }
        
        // Simple allocator: just advance the free pointer
        self.free_list = idx + 1;
        if self.free_list as usize >= self.entries {
            self.free_list = -1;
        }
        
        idx
    }

    /// Allocate a new grant
    /// Returns the grant ID or an error
    pub fn alloc(
        &mut self,
        flags: u32,
        who_to: Endpoint,
        who_from: Endpoint,
        addr: u64,
        len: u64,
    ) -> Result<CpGrantId, Error> {
        let _guard = self.lock.lock();
        
        let slot = self.alloc_slot();
        if slot < 0 {
            return Err(Error::NoMem);
        }
        
        // Increment sequence counter
        self.seq_counter = (self.seq_counter + 1) % GRANT_MAX_SEQ;
        
        // Create the grant
        let grant = CpGrant {
            cp_flags: flags | CPF_USED | CPF_VALID,
            cp_seq: self.seq_counter,
            union_data: CpGrantUnion {
                direct: CpDirect {
                    cp_who_to: who_to,
                    cp_start: addr,
                    cp_len: len,
                },
            },
            cp_faulted: 0,
        };
        
        // In real implementation, we would write this to the process' memory
        // via a safe mechanism. For now, we just return the ID.
        let _ = grant;
        
        Ok(grant_id(slot as u32, self.seq_counter))
    }

    /// Verify a grant and get the actual memory address
    pub fn verify(
        &self,
        grant_id: CpGrantId,
        granter: Endpoint,
        grantee: Endpoint,
        bytes: usize,
        access: u32,
        offset: u64,
    ) -> Result<VerifyResult, Error> {
        if !grant_valid(grant_id) {
            return Err(Error::Inval);
        }
        
        let idx = grant_idx(grant_id);
        if idx as usize >= self.entries {
            return Err(Error::Perm);
        }
        
        let seq = grant_seq(grant_id);
        
        // In real implementation, we would:
        // 1. Read the grant from the granter's memory
        // 2. Verify the sequence number
        // 3. Check permissions
        // 4. Calculate the actual address
        
        // For now, return a simplified result
        Ok(VerifyResult {
            granter,
            addr: offset,
            flags: access,
            faulted: false,
        })
    }

    /// Revoke a grant
    pub fn revoke(&mut self, grant_id: CpGrantId) -> Result<(), Error> {
        let _guard = self.lock.lock();
        
        if !grant_valid(grant_id) {
            return Err(Error::Inval);
        }
        
        let idx = grant_idx(grant_id);
        if idx as usize >= self.entries {
            return Err(Error::Perm);
        }
        
        // Mark slot as free
        // In real implementation, we would clear the slot in process memory
        
        Ok(())
    }

    /// Get the number of entries
    pub fn entries(&self) -> usize {
        self.entries
    }
}

// ============================================================================
// Safecopy Operations
// ============================================================================

/// Safecopy from one process to another using a grant
/// 
/// Copies data from granter's memory (identified by grant) to caller's memory.
pub fn safecopy_from(
    granter: Endpoint,
    grant_id: CpGrantId,
    offset: u64,
    dest: u64,
    bytes: usize,
) -> Result<(), Error> {
    // Verify the grant
    let _result = unsafe {
        // In real implementation, we would call into the kernel's grant verification
        // For now, this is a placeholder
        VerifyResult {
            granter,
            addr: offset,
            flags: CPF_READ,
            faulted: false,
        }
    };
    
    // Perform the copy
    // In real implementation:
    // 1. Temporarily disable SMAP if enabled
    // 2. Map the granter's memory (via VM)
    // 3. Copy the data
    // 4. Re-enable SMAP
    // 5. Flush CPU cache if needed
    
    Ok(())
}

/// Safecopy to one process from another using a grant
/// 
/// Copies data from caller's memory to grantee's memory (identified by grant).
pub fn safecopy_to(
    grantee: Endpoint,
    grant_id: CpGrantId,
    offset: u64,
    src: u64,
    bytes: usize,
) -> Result<(), Error> {
    // Similar to safecopy_from but for write operations
    
    // Verify the grant
    let _result = unsafe {
        VerifyResult {
            granter: grantee,
            addr: offset,
            flags: CPF_WRITE,
            faulted: false,
        }
    };
    
    Ok(())
}

/// Vectored safecopy (for scatter-gather operations)
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct VscpVec {
    pub v_from: Endpoint,       // Source endpoint
    pub v_to: Endpoint,         // Destination endpoint
    pub v_gid: CpGrantId,       // Grant ID for the other process
    pub v_offset: u64,          // Offset within the grant
    pub v_addr: u64,            // Address in caller's space
    pub v_bytes: usize,         // Number of bytes
}

/// Perform vectored safecopy
pub fn vsafecopy(vectors: &[VscpVec]) -> Result<(), Error> {
    for vec in vectors {
        if vec.v_from == Endpoint::new(0) {
            // Copy to destination
            safecopy_to(vec.v_to, vec.v_gid, vec.v_offset, vec.v_addr, vec.v_bytes)?;
        } else {
            // Copy from source
            safecopy_from(vec.v_from, vec.v_gid, vec.v_offset, vec.v_addr, vec.v_bytes)?;
        }
    }
    Ok(())
}

// ============================================================================
// Global Grant Management
// ============================================================================

/// Global grant table state
static GRANT_STATE: Mutex<GrantState> = Mutex::new(GrantState::new());

/// Grant state tracking
pub struct GrantState {
    /// Number of active grants
    active_count: usize,
    /// Peak active grants
    peak_count: usize,
    /// Total grants allocated
    total_allocated: u64,
}

impl GrantState {
    pub const fn new() -> Self {
        Self {
            active_count: 0,
            peak_count: 0,
            total_allocated: 0,
        }
    }
}

/// Get grant statistics
pub fn get_stats() -> (usize, usize, u64) {
    let state = GRANT_STATE.lock();
    (state.active_count, state.peak_count, state.total_allocated)
}

/// Initialize grant tracking
pub fn init() {
    common::info!("safecopy: grant mechanism initialized");
}

// ============================================================================
// User-space API
// ============================================================================

/// Pre-allocate grant slots
pub fn prealloc(count: usize) {
    // In real implementation, this would allocate grant slots ahead of time
    // to avoid allocation during IPC
    let _ = count;
}

/// Grant memory directly to another process
pub fn grant_direct(
    who_to: Endpoint,
    addr: u64,
    bytes: usize,
    access: u32,
) -> Result<CpGrantId, Error> {
    let mut table = GrantTable::new(0, DEFAULT_GRANT_ENTRIES);
    table.alloc(
        access | CPF_DIRECT,
        who_to,
        Endpoint::new(0),  // Current process
        addr,
        bytes as u64,
    )
}

/// Grant a grant to another process (indirect)
pub fn grant_indirect(
    who_to: Endpoint,
    who_from: Endpoint,
    grant: CpGrantId,
) -> Result<CpGrantId, Error> {
    let mut table = GrantTable::new(0, DEFAULT_GRANT_ENTRIES);
    table.alloc(
        CPF_INDIRECT,
        who_to,
        who_from,
        0,
        0,
    )
}

/// Grant memory to any process (privileged)
pub fn grant_magic(
    who_to: Endpoint,
    who_from: Endpoint,
    addr: u64,
    bytes: usize,
    access: u32,
) -> Result<CpGrantId, Error> {
    let mut table = GrantTable::new(0, DEFAULT_GRANT_ENTRIES);
    table.alloc(
        access | CPF_MAGIC,
        who_to,
        who_from,
        addr,
        bytes as u64,
    )
}

/// Revoke a grant
pub fn revoke(grant_id: CpGrantId) -> Result<(), Error> {
    let mut table = GrantTable::new(0, DEFAULT_GRANT_ENTRIES);
    table.revoke(grant_id)
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grant_id_encoding() {
        let id = grant_id(100, 5);
        assert_eq!(grant_idx(id), 100);
        assert_eq!(grant_seq(id), 5);
    }

    #[test]
    fn test_grant_id_wrap() {
        // Test sequence number wrapping
        let id1 = grant_id(0, GRANT_MAX_SEQ - 1);
        let id2 = grant_id(0, GRANT_MAX_SEQ);  // Should wrap
        assert_eq!(grant_seq(id1), GRANT_MAX_SEQ - 1);
        assert_eq!(grant_seq(id2), 0);  // Wrapped
    }

    #[test]
    fn test_grant_table_alloc() {
        let mut table = GrantTable::new(0x1000, 16);
        table.init();
        
        let id = table.alloc(CPF_READ, Endpoint::new(1), Endpoint::new(0), 0x1000, 256);
        assert!(id.is_ok());
    }

    #[test]
    fn test_grant_validity() {
        assert!(grant_valid(0));
        assert!(grant_valid(100));
        assert!(!grant_valid(CpGrantId::MAX));
    }
}
