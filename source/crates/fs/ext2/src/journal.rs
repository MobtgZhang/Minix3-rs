//! ext3/ext4 Journal implementation.
//!
//! This module provides journaling support for ext3/ext4 filesystems,
//! implementing the JBD2 (Journaling Block Device) protocol.
//!
//! # Journal Structure
//!
//! The journal is stored in a dedicated inode (typically inode 8) and contains:
//! - Journal superblock
//! - Transaction descriptor blocks
//! - Commit blocks
//! - Revoke blocks (for ext4)

#![no_std]

use alloc::vec::Vec;
use common::error::Error;

// ─── Journal Constants ─────────────────────────────────────────────────────

/// Journal magic number
pub const JBD2_MAGIC: u32 = 0xC03B3998;

/// Journal feature set flags
pub const JBD2_FEATURE_COMPAT_BACKUP: u32 = 0x00000001;
pub const JBD2_FEATURE_INCOMPAT_REVOKE: u32 = 0x00000001;
pub const JBD2_FEATURE_INCOMPAT_64BIT: u32 = 0x00000002;
pub const JBD2_FEATURE_INCOMPAT_ASYNC_COMMIT: u32 = 0x00000004;

/// Journal block type tags
pub const JBD2_DESCRIPTOR_BLOCK: u32 = 1;
pub const JBD2_COMMIT_BLOCK: u32 = 2;
pub const JBD2_REVOKE_BLOCK: u32 = 3;

/// Maximum transaction size
pub const JBD2_MAX_COMMIT_AGE: u32 = 120;
pub const JBD2_MIN_BLOCKS: u32 = 16;
pub const JBD2_MAX_BLOCKS: u32 = 1024;

/// Commit flag
pub const JBD2_FC_REASON: u32 = 0x00000001;

// ─── Journal Structures ────────────────────────────────────────────────────

/// Journal superblock (1024 bytes)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct JournalSuperblock {
    /// Header
    pub hdr: JournalHeader,
    /// Information about the journal
    pub s_blocksize: u32,
    /// Size of the journal
    pub s_maxlen: u32,
    /// Number of blocks in the journal
    pub s_first: u32,
    /// First usable log block
    pub s_sequence: u32,
    /// First invalid transaction ID
    pub s_start: u32,
    /// Error value
    pub s_errno: u32,
    /// Feature set compatible with
    pub s_feature_compat: u32,
    /// Feature set incompatible with
    pub s_feature_incompat: u32,
    /// Feature set readonly compatible with
    pub s_feature_ro_compat: u32,
    /// UUID
    pub s_uuid: [u8; 16],
    /// Dynamic superblock version
    pub s_nr_users: u32,
    /// Blocks to exclude from users
    pub s_dynsuper: u32,
    /// Transaction ID of fs creation
    pub s_max_transaction: u32,
    /// Limit of journal blocks per transaction
    pub s_max_trans_data: u32,
    /// Reserved for journal header
    pub s_padding: [u32; 44],
    /// Text backup of UUID
    pub s_uuid_backup: [u8; 16],
}

impl JournalSuperblock {
    pub fn is_valid(&self) -> bool {
        self.hdr.h_magic == JBD2_MAGIC
    }

    pub fn new(device_blocks: u32) -> Self {
        Self {
            hdr: JournalHeader {
                h_magic: JBD2_MAGIC,
                h_blocktype: 0x4,
                h_version: 2,
                h_protocol: 0,
                h_padding: [0; 4],
                h_checksum: 0,
            },
            s_blocksize: 4096,
            s_maxlen: device_blocks.min(1024 * 1024),
            s_first: 1,
            s_sequence: 1,
            s_start: 1,
            s_errno: 0,
            s_feature_compat: JBD2_FEATURE_COMPAT_BACKUP,
            s_feature_incompat: JBD2_FEATURE_INCOMPAT_REVOKE | JBD2_FEATURE_INCOMPAT_64BIT,
            s_feature_ro_compat: 0,
            s_uuid: [0; 16],
            s_nr_users: 0,
            s_dynsuper: 0,
            s_max_transaction: 500,
            s_max_trans_data: 50,
            s_padding: [0; 44],
            s_uuid_backup: [0; 16],
        }
    }
}

/// Journal header (at least 12 bytes)
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct JournalHeader {
    /// Magic number
    pub h_magic: u32,
    /// Block type
    pub h_blocktype: u32,
    /// Version of the structure
    pub h_version: u8,
    /// Unused
    pub h_protocol: u8,
    /// Unused
    pub h_padding: [u8; 4],
    /// Checksum
    pub h_checksum: u32,
}

/// Transaction handle (in-memory only)
#[derive(Debug, Clone)]
pub struct Transaction {
    /// Transaction ID
    pub tid: u32,
    /// Sequence number
    pub sequence: u32,
    /// Start block in journal
    pub start: u32,
    /// Number of blocks used
    pub block_count: u32,
    /// Current commit block
    pub commit_block: Option<u32>,
    /// List of modified block numbers
    pub modified_blocks: Vec<u32>,
    /// Whether transaction is committed
    pub committed: bool,
    /// Error status
    pub error: i32,
}

impl Transaction {
    pub fn new(tid: u32, start: u32) -> Self {
        Self {
            tid,
            sequence: tid,
            start,
            block_count: 0,
            commit_block: None,
            modified_blocks: Vec::new(),
            committed: false,
            error: 0,
        }
    }

    pub fn add_block(&mut self, block: u32) {
        if !self.modified_blocks.contains(&block) {
            self.modified_blocks.push(block);
            self.block_count += 1;
        }
    }
}

/// Revoke table entry
#[derive(Debug, Clone, Copy)]
pub struct RevokeEntry {
    /// Block number
    pub block: u32,
    /// Transaction ID
    pub tid: u32,
}

// ─── Journal State ─────────────────────────────────────────────────────────

/// Journal state machine
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JournalState {
    /// Journal is not active
    Inactive,
    /// Journal is mounted and replay is needed
    Replay,
    /// Journal is mounted and clean
    Clean,
    /// Journal is being updated
    Dirty,
    /// Journal has errors
    Error,
}

impl Default for JournalState {
    fn default() -> Self {
        Self::Inactive
    }
}

/// Journal operations
pub trait JournalOps {
    /// Write a block to the journal
    fn journal_write(&mut self, block: u32, data: &[u8]) -> Result<(), Error>;
    
    /// Read a block from the journal
    fn journal_read(&self, block: u32) -> Option<&[u8]>;
    
    /// Commit a transaction
    fn journal_commit(&mut self, tid: u32) -> Result<(), Error>;
    
    /// Replay transactions
    fn journal_replay(&mut self) -> Result<u32, Error>;
    
    /// Create a revoke record
    fn journal_revoke(&mut self, block: u32, tid: u32) -> Result<(), Error>;
}

/// Simple journal implementation
pub struct Journal {
    /// Journal superblock
    sb: JournalSuperblock,
    /// Current state
    state: JournalState,
    /// Active transaction
    current_transaction: Option<Transaction>,
    /// Journal data blocks
    blocks: Vec<JournalBlock>,
    /// Revoke table
    revoke_table: Vec<RevokeEntry>,
    /// Next transaction ID
    next_tid: u32,
    /// Last committed transaction
    last_tid: u32,
}

/// Journal block
#[derive(Debug, Clone)]
pub struct JournalBlock {
    /// Block number
    pub block_num: u32,
    /// Transaction ID
    pub tid: u32,
    /// Block type
    pub block_type: u32,
    /// Sequence number
    pub sequence: u32,
    /// Data
    pub data: Vec<u8>,
    /// Checksum
    pub checksum: u32,
}

impl Journal {
    /// Create a new journal
    pub fn new(device_blocks: u32) -> Self {
        Self {
            sb: JournalSuperblock::new(device_blocks),
            state: JournalState::Inactive,
            current_transaction: None,
            blocks: Vec::new(),
            revoke_table: Vec::new(),
            next_tid: 1,
            last_tid: 0,
        }
    }

    /// Initialize journal
    pub fn init(&mut self) {
        self.state = JournalState::Clean;
        self.next_tid = 1;
        self.last_tid = 0;
        self.revoke_table.clear();
    }

    /// Start a new transaction
    pub fn start_transaction(&mut self) -> u32 {
        let tid = self.next_tid;
        self.next_tid += 1;
        
        self.current_transaction = Some(Transaction::new(tid, self.sb.s_first));
        self.state = JournalState::Dirty;
        
        tid
    }

    /// Modify a block within a transaction
    pub fn modify_block(&mut self, tid: u32, block: u32) {
        if let Some(ref mut trans) = self.current_transaction {
            if trans.tid == tid {
                trans.add_block(block);
            }
        }
    }

    /// Commit a transaction
    pub fn commit(&mut self, tid: u32) -> Result<(), Error> {
        if let Some(ref trans) = self.current_transaction {
            if trans.tid != tid {
                return Err(Error::Inval);
            }
        } else {
            return Err(Error::Inval);
        }

        let trans = self.current_transaction.take().unwrap();
        
        // Create descriptor block
        let desc_block = JournalBlock {
            block_num: self.allocate_journal_block(),
            tid: trans.tid,
            block_type: JBD2_DESCRIPTOR_BLOCK,
            sequence: trans.sequence,
            data: Vec::new(),
            checksum: 0,
        };
        
        // Create commit block
        let commit_block = JournalBlock {
            block_num: self.allocate_journal_block(),
            tid: trans.tid,
            block_type: JBD2_COMMIT_BLOCK,
            sequence: trans.sequence,
            data: Vec::new(),
            checksum: 0,
        };
        
        // Add to journal
        self.blocks.push(desc_block);
        self.blocks.push(commit_block);
        
        // Update superblock
        self.sb.s_sequence += 1;
        self.last_tid = tid;
        self.state = JournalState::Clean;
        
        // Cleanup old transactions
        self.cleanup_old_transactions();
        
        Ok(())
    }

    /// Allocate a journal block
    fn allocate_journal_block(&mut self) -> u32 {
        let block = self.sb.s_first + self.blocks.len() as u32;
        if block >= self.sb.s_maxlen {
            // Wrap around
            self.sb.s_first
        } else {
            block
        }
    }

    /// Revoke a block
    pub fn revoke(&mut self, block: u32, tid: u32) -> Result<(), Error> {
        // Check if already revoked
        for entry in &self.revoke_table {
            if entry.block == block && entry.tid >= tid {
                return Ok(());
            }
        }
        
        self.revoke_table.push(RevokeEntry { block, tid });
        Ok(())
    }

    /// Check if a block is revoked
    pub fn is_revoked(&self, block: u32, tid: u32) -> bool {
        for entry in &self.revoke_table {
            if entry.block == block && entry.tid >= tid {
                return true;
            }
        }
        false
    }

    /// Replay journal
    pub fn replay(&mut self) -> Result<u32, Error> {
        if self.state == JournalState::Clean {
            return Ok(self.last_tid);
        }
        
        let mut replayed_tids = 0u32;
        let mut i = 0;
        
        while i < self.blocks.len() {
            let block = &self.blocks[i];
            
            match block.block_type {
                JBD2_DESCRIPTOR_BLOCK => {
                    // Skip to commit block
                    i += 1;
                    if i < self.blocks.len() {
                        let commit = &self.blocks[i];
                        if commit.block_type == JBD2_COMMIT_BLOCK {
                            replayed_tids += 1;
                        }
                    }
                }
                JBD2_REVOKE_BLOCK => {
                    // Skip revoke blocks
                }
                _ => {}
            }
            
            i += 1;
        }
        
        self.state = JournalState::Clean;
        self.revoke_table.clear();
        
        Ok(replayed_tids)
    }

    /// Cleanup old transactions
    fn cleanup_old_transactions(&mut self) {
        // Remove oldest transactions if journal is getting full
        let max_blocks = self.sb.s_maxlen / 4;
        while self.blocks.len() > max_blocks as usize {
            if let Some(block) = self.blocks.first() {
                // Don't remove uncommitted transactions
                if block.tid <= self.last_tid {
                    self.blocks.remove(0);
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        
        // Remove old revoke entries
        self.revoke_table.retain(|entry| entry.tid > self.last_tid);
    }

    /// Get journal state
    pub fn get_state(&self) -> JournalState {
        self.state
    }

    /// Get last committed transaction ID
    pub fn get_last_tid(&self) -> u32 {
        self.last_tid
    }

    /// Get superblock
    pub fn get_superblock(&self) -> &JournalSuperblock {
        &self.sb
    }
}

// ─── Transaction Locking ───────────────────────────────────────────────────

/// Result of locking a region for a transaction
pub struct TransactionLock {
    /// Transaction ID
    tid: u32,
    /// Block count
    block_count: u32,
}

impl TransactionLock {
    pub fn new(tid: u32, blocks: u32) -> Self {
        Self {
            tid,
            block_count: blocks,
        }
    }

    pub fn tid(&self) -> u32 {
        self.tid
    }

    pub fn block_count(&self) -> u32 {
        self.block_count
    }
}

// ─── Async Commit Support ──────────────────────────────────────────────────

/// Async commit request
pub struct AsyncCommitRequest {
    /// Transaction ID
    tid: u32,
    /// Callback function index
    callback: Option<fn(u32)>,
}

impl AsyncCommitRequest {
    pub fn new(tid: u32) -> Self {
        Self {
            tid,
            callback: None,
        }
    }

    pub fn set_callback(&mut self, cb: fn(u32)) {
        self.callback = Some(cb);
    }

    pub fn execute_callback(&self) {
        if let Some(cb) = self.callback {
            cb(self.tid);
        }
    }
}

// ─── Recovery ─────────────────────────────────────────────────────────────

/// Recovery info
pub struct RecoveryInfo {
    /// Transactions to replay
    pub transactions_to_replay: u32,
    /// Last transaction ID
    pub last_tid: u32,
    /// Blocks to restore
    pub blocks_to_restore: Vec<RecoveryBlock>,
}

/// Block to restore during recovery
#[derive(Debug, Clone)]
pub struct RecoveryBlock {
    /// Block number
    pub block: u32,
    /// Data
    pub data: Vec<u8>,
    /// Checksum
    pub checksum: u32,
}

/// Perform recovery
pub fn do_recovery(journal: &mut Journal) -> Result<RecoveryInfo, Error> {
    // Check journal state
    if journal.get_state() != JournalState::Replay && 
       journal.get_state() != JournalState::Dirty {
        return Ok(RecoveryInfo {
            transactions_to_replay: 0,
            last_tid: journal.get_last_tid(),
            blocks_to_restore: Vec::new(),
        });
    }

    // Replay journal
    let replayed = journal.replay()?;
    
    Ok(RecoveryInfo {
        transactions_to_replay: replayed,
        last_tid: journal.get_last_tid(),
        blocks_to_restore: Vec::new(),
    })
}
