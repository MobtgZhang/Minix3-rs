//! System V IPC limits, flags, and IPC server message numbers.

use crate::Endpoint;

pub const IPC_ENDPOINT: Endpoint = Endpoint::new(0x1C);

pub const IPC_SHMGET: u32 = 0x0D01;
pub const IPC_SHMAT: u32 = 0x0D02;
pub const IPC_SHMDT: u32 = 0x0D03;
pub const IPC_SHMCTL: u32 = 0x0D04;

pub const IPC_SEMGET: u32 = 0x0D05;
pub const IPC_SEMCTL: u32 = 0x0D06;
pub const IPC_SEMOP: u32 = 0x0D07;

pub const PROC_EVENT: u32 = 0xFFFF_FF20;

pub const SHMMNI: usize = 128;
pub const SHMMAX: usize = 16 * 1024 * 1024;
pub const SHMMIN: usize = 1;
pub const SHMSEG: usize = 128;

pub const SEMMNI: usize = 128;
pub const SEMMSL: usize = 64;
pub const SEMMNS: usize = 256;
pub const SEMOPM: usize = 64;
pub const SEMVMX: usize = 32767;
pub const SEMAEM: usize = 16384;

pub const IPC_CREAT: u32 = 0o1000;
pub const IPC_EXCL: u32 = 0o2000;
pub const IPC_NOWAIT: u32 = 0o4000;

pub const SHM_RDONLY: u32 = 0o1000;
pub const SHM_RND: u32 = 0o2000;
pub const SHM_REMAP: u32 = 0o4000;
pub const SHM_EXEC: u32 = 0o10000;

pub const SHM_LOCK: u32 = 0o1011;
pub const SHM_UNLOCK: u32 = 0o1012;
pub const IPC_RMID: u32 = 0;
pub const IPC_SET: u32 = 1;
pub const IPC_STAT: u32 = 2;

pub const GETNCNT: u32 = 3;
pub const GETPID: u32 = 4;
pub const GETVAL: u32 = 5;
pub const GETALL: u32 = 6;
pub const GETZCNT: u32 = 7;
pub const SETVAL: u32 = 8;
pub const SETALL: u32 = 9;

pub const SEM_UNDO: u32 = 0o1000;

pub const PROC_EVENT_EXIT: u32 = 0x01;
pub const PROC_EVENT_SIGNAL: u32 = 0x02;
