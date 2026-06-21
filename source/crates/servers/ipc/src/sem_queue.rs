//! Semaphore Wait Queue Management

#![no_std]

extern crate alloc;

use common::Endpoint;

const MAX_WAITERS: usize = 256;

#[derive(Clone, Debug)]
pub struct SemOp {
    pub sem_num: u16,
    pub sem_op: i16,
    pub sem_flg: u16,
}

impl SemOp {
    pub fn new(num: u16, op: i16, flg: u16) -> Self {
        Self { sem_num: num, sem_op: op, sem_flg: flg }
    }
}

#[derive(Clone, Debug)]
pub struct WaitQueueEntry {
    pub pid: u32,
    pub endpoint: Endpoint,
    pub sem_num: u16,
    pub wait_type: WaitType,
    pub added: u64,
}

impl WaitQueueEntry {
    pub fn new(pid: u32, endpoint: Endpoint, sem_num: u16, wait_type: WaitType) -> Self {
        Self { pid, endpoint, sem_num, wait_type, added: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WaitType {
    WaitForZero,
    WaitForIncrease,
    SemOp,
}

#[derive(Clone, Debug)]
pub struct WaitQueue {
    entries: alloc::vec::Vec<WaitQueueEntry>,
}

impl WaitQueue {
    pub fn new() -> Self {
        Self { entries: alloc::vec::Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn push(&mut self, entry: WaitQueueEntry) {
        if self.entries.len() < MAX_WAITERS {
            self.entries.push(entry);
        }
    }

    pub fn pop(&mut self) -> Option<WaitQueueEntry> {
        if self.entries.is_empty() { None } else { Some(self.entries.remove(0)) }
    }

    pub fn peek(&self) -> Option<&WaitQueueEntry> {
        self.entries.first()
    }

    pub fn remove(&mut self, _pid: u32) -> Option<WaitQueueEntry> {
        if self.entries.is_empty() { None } else { Some(self.entries.remove(0)) }
    }
}
