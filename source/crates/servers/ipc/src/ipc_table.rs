//! IPC Resource Table

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use crate::constants::*;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct IpcPerm {
    pub key: u32,
    pub uid: u32,
    pub gid: u32,
    pub cuid: u32,
    pub cgid: u32,
    pub mode: u16,
    pub seq: u16,
    pub slot: u16,
}

impl IpcPerm {
    pub fn new(key: u32, uid: u32, gid: u32, mode: u16) -> Self {
        Self { key, uid, gid, cuid: uid, cgid: gid, mode, seq: 0, slot: 0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShmSlot {
    pub valid: bool,
    pub id: u32,
    pub key: u32,
    pub perm: IpcPerm,
    pub size: usize,
    pub attached: u32,
    pub ctime: u64,
    pub atime: u64,
    pub dtime: u64,
}

impl ShmSlot {
    pub const fn new() -> Self {
        Self {
            valid: false, id: 0, key: 0,
            perm: IpcPerm { key: 0, uid: 0, gid: 0, cuid: 0, cgid: 0, mode: 0, seq: 0, slot: 0 },
            size: 0, attached: 0, ctime: 0, atime: 0, dtime: 0,
        }
    }
}

pub struct IpcTable {
    pub shm_slots: [Option<ShmSlot>; SHMMNI],
    pub sem_slots: [Option<super::sem::SemSet>; SEMMNI],
    pub next_shm_id: u32,
    pub next_sem_id: u32,
}

impl IpcTable {
    pub const fn new() -> Self {
        Self {
            shm_slots: [None; SHMMNI],
            sem_slots: [None; SEMMNI],
            next_shm_id: 0,
            next_sem_id: 0,
        }
    }

    pub fn find_free_shm(&mut self) -> Option<usize> {
        self.shm_slots.iter_mut().position(|s| s.is_none())
    }

    pub fn find_free_sem(&mut self) -> Option<usize> {
        self.sem_slots.iter_mut().position(|s| s.is_none())
    }

    pub fn find_shm_by_key(&self, key: u32) -> Option<(usize, &ShmSlot)> {
        if key == 0 { return None; }
        for (i, s) in self.shm_slots.iter().enumerate() {
            if let Some(slot) = s {
                if slot.key == key && slot.valid {
                    return Some((i, slot));
                }
            }
        }
        None
    }

    pub fn find_sem_by_key(&self, key: u32) -> Option<(usize, &super::sem::SemSet)> {
        if key == 0 { return None; }
        for (i, s) in self.sem_slots.iter().enumerate() {
            if let Some(set) = s {
                if set.key == key && set.valid {
                    return Some((i, set));
                }
            }
        }
        None
    }

    pub fn find_sem_by_id_slot(&self, id: u32) -> Option<usize> {
        for (i, s) in self.sem_slots.iter().enumerate() {
            if let Some(set) = s {
                if set.id == id && set.valid {
                    return Some(i);
                }
            }
        }
        None
    }
}
