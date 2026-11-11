//! In-VFS pipe objects.
//!
//! This module implements pipe objects for inter-process communication.

use spin::{Lazy, Mutex};
use alloc::vec::Vec;

use common::error::Error;
use common::RawMessage;
use crate::filedes;
use crate::vnode;

const MAX_PIPES: usize = 512;
const PIPE_BUF_SIZE: usize = 4096;
const PIPE_MIN_FREE: usize = 16;

const PIPE_FLAG_SELECT_READ: u8 = 0x01;
const PIPE_FLAG_SELECT_WRITE: u8 = 0x02;

pub struct Pipe {
    pub in_use: bool,
    pub buf: [u8; PIPE_BUF_SIZE],
    pub head: usize,
    pub tail: usize,
    pub len: usize,
    pub capacity: usize,
    pub nreaders: usize,
    pub nwriters: usize,
    pub readers_vnode: u32,
    pub writers_vnode: u32,
    pub select_flags: u8,
    pub broken: bool,
    pub full: bool,
    pub blocked_readers: u32,
    pub blocked_writers: u32,
}

impl Pipe {
    pub fn new() -> Self {
        Self {
            in_use: false,
            buf: [0u8; PIPE_BUF_SIZE],
            head: 0,
            tail: 0,
            len: 0,
            capacity: PIPE_BUF_SIZE,
            nreaders: 0,
            nwriters: 0,
            readers_vnode: 0,
            writers_vnode: 0,
            select_flags: 0,
            broken: false,
            full: false,
            blocked_readers: 0,
            blocked_writers: 0,
        }
    }

    pub fn can_read(&self) -> bool {
        self.in_use && self.len > 0
    }

    pub fn can_write(&self) -> bool {
        self.in_use && self.len < self.capacity && !self.broken
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_full(&self) -> bool {
        self.len >= self.capacity
    }

    pub fn all_writers_closed(&self) -> bool {
        self.nwriters == 0
    }

    pub fn reset(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.len = 0;
        self.full = false;
        self.broken = false;
        self.blocked_readers = 0;
        self.blocked_writers = 0;
        self.select_flags = 0;
    }
}

static PIPES: Mutex<[Option<Pipe>; MAX_PIPES]> = Mutex::new([const { None }; MAX_PIPES]);

// `Vec::with_capacity` is not const yet; build the free list lazily.
static FREE_PIPES: Lazy<Mutex<Vec<u16>>> =
    Lazy::new(|| Mutex::new(Vec::with_capacity(MAX_PIPES)));

pub fn init() {
    let mut free = FREE_PIPES.lock();
    for i in (0..MAX_PIPES).rev() {
        free.push(i as u16);
    }
    drop(free);
    common::info!("vfs: pipe subsystem initialized ({} pipes, {} free slots)", MAX_PIPES, MAX_PIPES);
}

pub fn alloc() -> Option<u16> {
    let mut free = FREE_PIPES.lock();
    if free.len() <= PIPE_MIN_FREE {
        common::info!("vfs: pipe alloc warning - only {} free slots remaining", free.len());
    }
    let idx = free.pop()?;
    drop(free);

    let mut p = PIPES.lock();
    if let Some(ref mut pipe) = p[idx as usize] {
        *pipe = Pipe::new();
        pipe.in_use = true;
        return Some(idx);
    }
    p[idx as usize] = Some(Pipe::new());
    if let Some(ref mut pipe) = p[idx as usize] {
        pipe.in_use = true;
    }
    Some(idx)
}

pub fn free(pipe_idx: u16) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            pipe.in_use = false;
            pipe.reset();
        }
        p[pipe_idx as usize] = None;
    }
    drop(p);

    let mut free = FREE_PIPES.lock();
    if free.len() < MAX_PIPES - PIPE_MIN_FREE {
        free.push(pipe_idx);
    }
}

pub fn read(pipe_idx: u16, buf: &mut [u8]) -> usize {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    let pipe = match &mut p[pipe_idx as usize] {
        Some(pipe) => pipe,
        None => return 0,
    };

    if !pipe.in_use { return 0; }

    let mut n = 0;
    while n < buf.len() && pipe.len > 0 {
        buf[n] = pipe.buf[pipe.tail];
        pipe.tail = (pipe.tail + 1) % pipe.capacity;
        pipe.len -= 1;
        pipe.full = false;
        n += 1;
    }
    let writers_vnode = pipe.writers_vnode;
    drop(p);

    // Buffer space freed up: select(2) waiters on the write end are ready.
    if n > 0 && writers_vnode != 0 {
        crate::select::notify_vnode(writers_vnode as u16, crate::select::SelectEvent::Write);
    }

    n
}

pub fn write(pipe_idx: u16, buf: &[u8]) -> usize {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    let pipe = match &mut p[pipe_idx as usize] {
        Some(pipe) => pipe,
        None => return 0,
    };

    if !pipe.in_use { return 0; }
    if pipe.broken { return 0; }

    let mut n = 0;
    while n < buf.len() && pipe.len < pipe.capacity {
        pipe.buf[pipe.head] = buf[n];
        pipe.head = (pipe.head + 1) % pipe.capacity;
        pipe.len += 1;
        n += 1;
    }

    if n > 0 {
        pipe.full = pipe.len >= pipe.capacity;
    }
    let readers_vnode = pipe.readers_vnode;
    drop(p);

    // Data arrived: select(2) waiters on the read end are ready.
    if n > 0 && readers_vnode != 0 {
        crate::select::notify_vnode(readers_vnode as u16, crate::select::SelectEvent::Read);
    }

    n
}

pub fn len(pipe_idx: u16) -> usize {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe.len,
        _ => 0,
    }
}

pub fn capacity(pipe_idx: u16) -> usize {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe.capacity,
        _ => 0,
    }
}

pub fn can_read(pipe_idx: u16) -> bool {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return false; }
    match &p[pipe_idx as usize] {
        Some(pipe) => pipe.in_use && (pipe.len > 0 || pipe.all_writers_closed()),
        None => false,
    }
}

pub fn can_write(pipe_idx: u16) -> bool {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return false; }
    match &p[pipe_idx as usize] {
        Some(pipe) => pipe.in_use && !pipe.broken && !pipe.full,
        None => false,
    }
}

pub fn get_reader_count(pipe_idx: u16) -> usize {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe.nreaders,
        _ => 0,
    }
}

pub fn get_writer_count(pipe_idx: u16) -> usize {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe.nwriters,
        _ => 0,
    }
}

pub fn add_reader(pipe_idx: u16) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            if pipe.in_use {
                pipe.nreaders = pipe.nreaders.saturating_add(1);
            }
        }
    }
}

pub fn remove_reader(pipe_idx: u16) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            if pipe.in_use {
                pipe.nreaders = pipe.nreaders.saturating_sub(1);
            }
        }
    }
}

pub fn add_writer(pipe_idx: u16) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            if pipe.in_use {
                pipe.nwriters = pipe.nwriters.saturating_add(1);
            }
        }
    }
}

pub fn remove_writer(pipe_idx: u16) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            if pipe.in_use {
                pipe.nwriters = pipe.nwriters.saturating_sub(1);
                if pipe.nwriters == 0 {
                    pipe.broken = true;
                }
            }
        }
    }
}

pub fn set_select_flag(pipe_idx: u16, flag: u8) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            pipe.select_flags |= flag;
        }
    }
}

pub fn clear_select_flag(pipe_idx: u16, flag: u8) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            pipe.select_flags &= !flag;
        }
    }
}

pub fn get_select_flags(pipe_idx: u16) -> u8 {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return 0; }
    match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe.select_flags,
        _ => 0,
    }
}

pub fn break_pipe(pipe_idx: u16) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            pipe.broken = true;
        }
    }
}

pub fn is_broken(pipe_idx: u16) -> bool {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return true; }
    match &p[pipe_idx as usize] {
        Some(pipe) => pipe.broken,
        None => true,
    }
}

pub fn get_vnodes(pipe_idx: u16) -> Option<(u32, u32)> {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES { return None; }
    match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => Some((pipe.readers_vnode, pipe.writers_vnode)),
        _ => None,
    }
}

pub fn set_vnodes(pipe_idx: u16, readers: u32, writers: u32) {
    let mut p = PIPES.lock();
    if (pipe_idx as usize) < MAX_PIPES {
        if let Some(ref mut pipe) = p[pipe_idx as usize] {
            pipe.readers_vnode = readers;
            pipe.writers_vnode = writers;
        }
    }
}

pub fn get_pipe_by_vnode(vnode_idx: u32) -> Option<u16> {
    let p = PIPES.lock();
    for (i, slot) in p.iter().enumerate() {
        if let Some(ref pipe) = slot {
            if pipe.in_use && (pipe.readers_vnode == vnode_idx || pipe.writers_vnode == vnode_idx) {
                return Some(i as u16);
            }
        }
    }
    None
}

pub fn do_pipe(_msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let proc_idx = 0usize;

    let pipe_idx = match alloc() {
        Some(idx) => idx,
        None => {
            common::info!("vfs: do_pipe - no pipes available");
            return Err(Error::NoMem);
        }
    };

    let read_vnode = vnode::lookup(0xFFFF, pipe_idx as u32 + 0x10000);
    let write_vnode = vnode::lookup(0xFFFF, pipe_idx as u32 + 0x20000);
    
    let read_vnode_idx = read_vnode.unwrap_or(0) as u32;
    let write_vnode_idx = write_vnode.unwrap_or(0) as u32;

    set_vnodes(pipe_idx, read_vnode_idx, write_vnode_idx);
    add_reader(pipe_idx);
    add_writer(pipe_idx);

    let (read_fd, _read_of_idx) = match filedes::open(proc_idx, read_vnode_idx, 0) {
        Some((fd, of_idx)) => (fd, of_idx),
        None => {
            remove_reader(pipe_idx);
            free(pipe_idx);
            return Err(Error::NoMem);
        }
    };

    let (write_fd, _write_of_idx) = match filedes::open(proc_idx, write_vnode_idx, 0) {
        Some((fd, of_idx)) => (fd, of_idx),
        None => {
            filedes::close(proc_idx, read_fd);
            remove_reader(pipe_idx);
            remove_writer(pipe_idx);
            free(pipe_idx);
            return Err(Error::NoMem);
        }
    };

    common::info!("vfs: do_pipe created pipe_idx={} read_fd={} write_fd={}", pipe_idx, read_fd, write_fd);

    reply.set_u32(4, read_fd as u32);
    reply.set_u32(8, write_fd as u32);
    Ok(0)
}

pub fn close_read_end(pipe_idx: u16) {
    remove_reader(pipe_idx);
}

pub fn close_write_end(pipe_idx: u16) {
    remove_writer(pipe_idx);
    if get_writer_count(pipe_idx) == 0 {
        clear_select_flag(pipe_idx, PIPE_FLAG_SELECT_READ);
    }
}

#[derive(Debug, Default)]
pub struct PipeStats {
    pub max_pipes: usize,
    pub active: usize,
    pub broken: usize,
    pub total_data: usize,
    pub buffer_size: usize,
}

pub fn get_stats() -> PipeStats {
    let p = PIPES.lock();
    let mut active = 0;
    let mut total_data = 0;
    let mut broken = 0;

    for slot in p.iter() {
        if let Some(ref pipe) = slot {
            if pipe.in_use {
                active += 1;
                total_data += pipe.len;
                if pipe.broken {
                    broken += 1;
                }
            }
        }
    }

    PipeStats {
        max_pipes: MAX_PIPES,
        active,
        broken,
        total_data,
        buffer_size: PIPE_BUF_SIZE,
    }
}

// ─── Blocking read/write operations ───────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PipeOp {
    Read,
    Write,
}

#[derive(Debug, Clone, Copy)]
pub struct PipeWaiter {
    pub vnode: u32,
    pub pid: u32,
    pub op: PipeOp,
    pub bytes_requested: usize,
    pub bytes_done: usize,
}

static PIPE_WAITERS: Mutex<Vec<PipeWaiter>> = Mutex::new(Vec::new());

pub fn add_waiter(vnode: u32, pid: u32, op: PipeOp, bytes: usize) {
    let mut waiters = PIPE_WAITERS.lock();
    for waiter in waiters.iter_mut() {
        if waiter.vnode == vnode && waiter.pid == pid && waiter.op == op {
            waiter.bytes_requested = bytes;
            return;
        }
    }
    waiters.push(PipeWaiter {
        vnode,
        pid,
        op,
        bytes_requested: bytes,
        bytes_done: 0,
    });
}

pub fn remove_waiter(vnode: u32, pid: u32) {
    let mut waiters = PIPE_WAITERS.lock();
    waiters.retain(|w| !(w.vnode == vnode && w.pid == pid));
}

pub fn get_waiter(vnode: u32, pid: u32) -> Option<PipeWaiter> {
    let waiters = PIPE_WAITERS.lock();
    for waiter in waiters.iter() {
        if waiter.vnode == vnode && waiter.pid == pid {
            return Some(*waiter);
        }
    }
    None
}

pub fn wakeup_pipe_waiters(pipe_idx: u16) {
    let p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES {
        return;
    }

    let pipe = match &p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe,
        _ => return,
    };

    let vnode_to_wake = if pipe.len > 0 {
        pipe.readers_vnode
    } else if pipe.len < pipe.capacity {
        pipe.writers_vnode
    } else {
        return;
    };

    drop(p);

    let mut waiters = PIPE_WAITERS.lock();
    waiters.retain(|w| {
        if w.vnode == vnode_to_wake {
            false
        } else {
            true
        }
    });
}

pub fn suspend_for_pipe(vnode: u32, pid: u32, op: PipeOp, bytes: usize) -> bool {
    add_waiter(vnode, pid, op, bytes);
    true
}

pub fn wakeup_for_pipe(vnode: u32) {
    let mut waiters = PIPE_WAITERS.lock();
    waiters.retain(|w| {
        if w.vnode == vnode {
            false
        } else {
            true
        }
    });
}

pub fn pipe_read_with_suspend(vnode: u32, pid: u32, buf: &mut [u8], nonblock: bool) -> Result<usize, Error> {
    let pipe_idx = match get_pipe_by_vnode(vnode) {
        Some(idx) => idx,
        None => return Err(Error::Pipe),
    };

    let mut p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES {
        return Err(Error::Pipe);
    }

    let pipe = match &mut p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe,
        _ => return Err(Error::Pipe),
    };

    if pipe.len == 0 {
        if nonblock {
            return Err(Error::Again);
        }
        if pipe.all_writers_closed() {
            return Ok(0);
        }
        drop(p);
        suspend_for_pipe(vnode, pid, PipeOp::Read, buf.len());
        return Err(Error::Again);
    }

    let mut n = 0;
    while n < buf.len() && pipe.len > 0 {
        buf[n] = pipe.buf[pipe.tail];
        pipe.tail = (pipe.tail + 1) % pipe.capacity;
        pipe.len -= 1;
        pipe.full = false;
        n += 1;
    }

    Ok(n)
}

pub fn pipe_write_with_suspend(vnode: u32, pid: u32, buf: &[u8], nonblock: bool) -> Result<usize, Error> {
    let pipe_idx = match get_pipe_by_vnode(vnode) {
        Some(idx) => idx,
        None => return Err(Error::Pipe),
    };

    let mut p = PIPES.lock();
    if (pipe_idx as usize) >= MAX_PIPES {
        return Err(Error::Pipe);
    }

    let pipe = match &mut p[pipe_idx as usize] {
        Some(pipe) if pipe.in_use => pipe,
        _ => return Err(Error::Pipe),
    };

    if pipe.broken {
        return Err(Error::Pipe);
    }

    if pipe.len >= pipe.capacity {
        if nonblock {
            return Err(Error::Again);
        }
        drop(p);
        suspend_for_pipe(vnode, pid, PipeOp::Write, buf.len());
        return Err(Error::Again);
    }

    let mut n = 0;
    while n < buf.len() && pipe.len < pipe.capacity {
        pipe.buf[pipe.head] = buf[n];
        pipe.head = (pipe.head + 1) % pipe.capacity;
        pipe.len += 1;
        n += 1;
    }

    if n > 0 {
        pipe.full = pipe.len >= pipe.capacity;
    }

    Ok(n)
}
