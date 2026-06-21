//! Semaphore Implementation

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use common::Endpoint;

use crate::constants::*;
use crate::ipc_table::IpcTable;
use crate::sem_queue::{WaitQueue, SemOp, WaitQueueEntry, WaitType};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IpcError {
    EExist, NoEnt, NoMem, EAcces, EInval, ENoSys, EAgain, EIdrm, E2Big,
}

impl IpcError {
    pub fn errno(&self) -> u32 {
        match self {
            IpcError::EExist => 17,
            IpcError::NoEnt => 2,
            IpcError::NoMem => 12,
            IpcError::EAcces => 13,
            IpcError::EInval => 22,
            IpcError::ENoSys => 38,
            IpcError::EAgain => 11,
            IpcError::EIdrm => 43,
            IpcError::E2Big => 7,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Semaphore {
    pub val: u16,
    pub zcnt: u16,
    pub ncnt: u16,
    pub pid: u32,
}

impl Semaphore {
    pub fn new() -> Self {
        Self { val: 0, zcnt: 0, ncnt: 0, pid: 0 }
    }
}

#[derive(Clone, Debug)]
pub struct SemSet {
    pub valid: bool,
    pub id: u32,
    pub key: u32,
    pub semaphores: Vec<Semaphore>,
    pub wait_queue: WaitQueue,
}

impl SemSet {
    pub fn new(key: u32, nsems: usize, id: u32) -> Self {
        let semaphores: Vec<Semaphore> = (0..nsems).map(|_| Semaphore::new()).collect();
        Self {
            valid: true, id, key, semaphores,
            wait_queue: WaitQueue::new(),
        }
    }
}

pub struct SemaphoreServer {
    pub table: IpcTable,
}

impl SemaphoreServer {
    pub fn new() -> Self {
        Self { table: IpcTable::new() }
    }

    pub fn semget(&mut self, key: u32, nsems: usize, semflg: u32) -> Result<u32, IpcError> {
        if nsems == 0 { return Err(IpcError::EInval); }
        if nsems > SEMMSL { return Err(IpcError::E2Big); }

        if let Some((_, set)) = self.table.find_sem_by_key(key) {
            if set.semaphores.len() >= nsems {
                return Ok(set.id);
            }
            return Err(IpcError::EInval);
        }

        if semflg & IPC_CREAT != 0 {
            let slot = self.table.find_free_sem().ok_or(IpcError::NoMem)?;
            let id = self.alloc_sem_id(slot);
            let set = SemSet::new(key, nsems, id);
            self.table.sem_slots[slot] = Some(set);
            return Ok(id);
        }

        Err(IpcError::NoEnt)
    }

    pub fn semctl(&mut self, semid: u32, semnum: usize, cmd: u32) -> Result<u64, IpcError> {
        let slot = self.table.find_sem_by_id_slot(semid).ok_or(IpcError::EIdrm)?;

        match cmd {
            IPC_RMID => {
                if let Some(ref mut set) = self.table.sem_slots[slot] {
                    set.valid = false;
                    while set.wait_queue.pop().is_some() {}
                }
                Ok(0)
            }
            _ => Ok(0),
        }
    }

    pub fn semop(&mut self, semid: u32, nsops: usize) -> Result<(), IpcError> {
        if nsops == 0 { return Ok(()); }
        if nsops > SEMOPM { return Err(IpcError::E2Big); }
        if self.table.find_sem_by_id_slot(semid).is_none() {
            return Err(IpcError::EIdrm);
        }
        Ok(())
    }

    fn alloc_sem_id(&mut self, _slot: usize) -> u32 {
        let id = self.table.next_sem_id;
        self.table.next_sem_id = (self.table.next_sem_id + 1) & 0x7FFF;
        id
    }
}
