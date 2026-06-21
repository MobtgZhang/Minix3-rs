//! IPC Message Format Definitions
//!
//! Defines the layout of IPC-related messages.

use crate::constants::*;

// ============================================================================
// Message Layouts
// ============================================================================

/// Layout for IPC_SHMGET message
/// - m_type: IPC_SHMGET
/// - [4..8]: key (i32)
/// - [8..12]: size (u32)
/// - [12..16]: shmflg (i32)
pub struct ShmgetMsg;

impl ShmgetMsg {
    pub const OFFSET_KEY: usize = 4;
    pub const OFFSET_SIZE: usize = 8;
    pub const OFFSET_FLAGS: usize = 12;
}

/// Layout for IPC_SHMAT message
/// - m_type: IPC_SHMAT
/// - [4..8]: shmid (i32)
/// - [8..16]: shmaddr (u64)
/// - [16..20]: shmflg (i32)
pub struct ShmatMsg;

impl ShmatMsg {
    pub const OFFSET_SHMID: usize = 4;
    pub const OFFSET_ADDR: usize = 8;
    pub const OFFSET_FLAGS: usize = 16;
}

/// Layout for IPC_SHMDT message
/// - m_type: IPC_SHMDT
/// - [4..12]: shmaddr (u64)
pub struct ShmdtMsg;

impl ShmdtMsg {
    pub const OFFSET_ADDR: usize = 4;
}

/// Layout for IPC_SHMCTL message
/// - m_type: IPC_SHMCTL
/// - [4..8]: shmid (i32)
/// - [8..12]: cmd (i32)
/// - [12..20]: buf ptr (u64) - optional
pub struct ShmctlMsg;

impl ShmctlMsg {
    pub const OFFSET_SHMID: usize = 4;
    pub const OFFSET_CMD: usize = 8;
    pub const OFFSET_BUF: usize = 12;
}

/// Layout for IPC_SEMGET message
/// - m_type: IPC_SEMGET
/// - [4..8]: key (i32)
/// - [8..12]: nsems (u32)
/// - [12..16]: semflg (i32)
pub struct SemgetMsg;

impl SemgetMsg {
    pub const OFFSET_KEY: usize = 4;
    pub const OFFSET_NSEMS: usize = 8;
    pub const OFFSET_FLAGS: usize = 12;
}

/// Layout for IPC_SEMCTL message
/// - m_type: IPC_SEMCTL
/// - [4..8]: semid (i32)
/// - [8..12]: semnum (u32)
/// - [12..16]: cmd (i32)
/// - [16..24]: arg ptr (u64) - optional
pub struct SemctlMsg;

impl SemctlMsg {
    pub const OFFSET_SEMID: usize = 4;
    pub const OFFSET_SEMNUM: usize = 8;
    pub const OFFSET_CMD: usize = 12;
    pub const OFFSET_ARG: usize = 16;
}

/// Layout for IPC_SEMOP message
/// - m_type: IPC_SEMOP
/// - [4..8]: semid (i32)
/// - [8..16]: sops ptr (u64)
/// - [16..20]: nsops (u32)
pub struct SemopMsg;

impl SemopMsg {
    pub const OFFSET_SEMID: usize = 4;
    pub const OFFSET_SOPS: usize = 8;
    pub const OFFSET_NSOPS: usize = 16;
}

// ============================================================================
// Semaphore Operation Structure
// ============================================================================

/// sembuf structure - semaphore operation
/// Matches System V definition
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Sembuf {
    pub sem_num: u16,   // Semaphore number
    pub sem_op: i16,    // Operation (positive=signal, negative=wait, zero=wait-for-zero)
    pub sem_flg: u16,   // Operation flags (SEM_UNDO, IPC_NOWAIT)
}

// ============================================================================
// IPC Statistics Structures
// ============================================================================

/// shmid_ds structure - shared memory status
/// Matches System V definition
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ShmidDs {
    pub perm: IpcPerm,    // Ownership/permissions
    pub shm_segsz: u32,   // Size of segment (bytes)
    pub shm_atime: u64,   // Time of last shmat()
    pub shm_dtime: u64,   // Time of last shmdt()
    pub shm_ctime: u64,   // Time of last change
    pub shm_cpid: u32,    // PID of creator
    pub shm_lpid: u32,    // PID of last shmat/shmdt
    pub shm_nattch: u32,  // Number of current attaches
}

/// semid_ds structure - semaphore status
/// Matches System V definition
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct SemidDs {
    pub perm: IpcPerm,    // Ownership/permissions
    pub sem_base: u64,    // Pointer to first semaphore
    pub sem_nsems: u16,    // Number of semaphores in set
    pub sem_otime: u64,   // Time of last semop()
    pub sem_ctime: u64,   // Time of last semctl()
}

/// Re-export IpcPerm from ipc_table
pub use crate::ipc_table::IpcPerm;
