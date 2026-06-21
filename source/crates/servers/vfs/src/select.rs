//! Select (I/O multiplexing).
//!
//! This module implements the select/poll mechanism for monitoring multiple file descriptors.

use spin::Mutex;
use common::error::Error;
use common::RawMessage;
use crate::filedes;
use crate::pipe;
use crate::vnode;

const FD_SETSIZE: usize = 64;
const FD_SET_WORDS: usize = FD_SETSIZE / 64;
const SELECT_MAX_RESULTS: usize = 64;
const MAXSELECTS: usize = 32;
const INFTIM: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SelectStatus {
    Free,
    Pending,
    Ready,
    Timeout,
    Interrupted,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FdType {
    RegularFile,
    CharDevice,
    BlockDevice,
    Pipe,
    Fifo,
    Socket,
    Tty,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectEvent {
    Read,
    Write,
    Except,
}

pub const REV_READ: u8 = 0x01;
pub const REV_WRITE: u8 = 0x02;
pub const REV_EXCEPT: u8 = 0x04;
pub const REV_HUP: u8 = 0x10;
pub const REV_NVAL: u8 = 0x20;
pub const REV_ERR: u8 = 0x08;

#[derive(Debug, Clone, Default)]
pub struct FdSet {
    pub bits: [u64; FD_SET_WORDS],
}

impl FdSet {
    pub fn new() -> Self {
        Self { bits: [0; FD_SET_WORDS] }
    }

    pub fn set(&mut self, fd: usize) {
        if fd < FD_SETSIZE {
            self.bits[fd / 64] |= 1 << (fd % 64);
        }
    }

    pub fn clear(&mut self, fd: usize) {
        if fd < FD_SETSIZE {
            self.bits[fd / 64] &= !(1 << (fd % 64));
        }
    }

    pub fn is_set(&self, fd: usize) -> bool {
        if fd < FD_SETSIZE {
            (self.bits[fd / 64] & (1 << (fd % 64))) != 0
        } else {
            false
        }
    }

    pub fn zero(&mut self) {
        self.bits = [0; FD_SET_WORDS];
    }

    pub fn count(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.bits.iter().all(|w| *w == 0)
    }
}

struct SelectEntry {
    status: SelectStatus,
    pid: u32,
    req_endpt: u32,
    read_fds: FdSet,
    write_fds: FdSet,
    except_fds: FdSet,
    ready_read_fds: FdSet,
    ready_write_fds: FdSet,
    ready_except_fds: FdSet,
    fd_types: [FdType; FD_SETSIZE],
    nreadyfds: usize,
    error: i32,
    block: bool,
    timeout_ms: i32,
}

impl Default for SelectEntry {
    fn default() -> Self {
        Self {
            status: SelectStatus::Free,
            pid: 0,
            req_endpt: 0,
            read_fds: FdSet { bits: [0u64; FD_SET_WORDS] },
            write_fds: FdSet { bits: [0u64; FD_SET_WORDS] },
            except_fds: FdSet { bits: [0u64; FD_SET_WORDS] },
            ready_read_fds: FdSet { bits: [0u64; FD_SET_WORDS] },
            ready_write_fds: FdSet { bits: [0u64; FD_SET_WORDS] },
            ready_except_fds: FdSet { bits: [0u64; FD_SET_WORDS] },
            fd_types: [FdType::Unknown; FD_SETSIZE],
            nreadyfds: 0,
            error: 0,
            block: true,
            timeout_ms: INFTIM,
        }
    }
}

struct SelectTable {
    entries: [Option<SelectEntry>; MAXSELECTS],
    next_slot: usize,
}

const fn make_select_entry() -> Option<SelectEntry> {
    None
}

const fn make_select_table() -> SelectTable {
    SelectTable {
        entries: [make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry(),
                  make_select_entry(), make_select_entry(), make_select_entry(), make_select_entry()],
        next_slot: 0,
    }
}

impl Default for SelectTable {
    fn default() -> Self {
        make_select_table()
    }
}

impl SelectTable {
    fn alloc_slot(&mut self) -> Option<usize> {
        for i in 0..MAXSELECTS {
            let idx = (self.next_slot + i) % MAXSELECTS;
            if self.entries[idx].is_none() {
                self.next_slot = (idx + 1) % MAXSELECTS;
                return Some(idx);
            }
        }
        None
    }
}

static SELECT_TABLE: Mutex<SelectTable> = Mutex::new(make_select_table());

pub fn init() {
    common::info!("vfs: select subsystem initialized (max fds={}, max selects={})",
                  FD_SETSIZE, MAXSELECTS);
}

fn copy_fd_set_from_user(ptr: usize, nfds: usize) -> FdSet {
    let mut set = FdSet::new();
    if ptr == 0 {
        return set;
    }

    // NOTE: VFS runs in user space and cannot directly access user process memory.
    // In a full implementation, this would use kernel proxy mode:
    // 1. User process calls sys_select() in kernel
    // 2. Kernel validates and copies fd_set from user space
    // 3. Kernel sends IPC to VFS with fd_set data embedded in message
    // 4. VFS processes select and returns results via IPC
    // 5. Kernel copies results back to user space
    //
    // For now, this is a placeholder. The fd_set structure is:
    //   - nfds bits total (rounded up to nearest 64 bits)
    //   - Each bit position corresponds to a file descriptor
    //   - A set bit means the fd is included in the set
    //
    // When select is called via IPC with embedded fd_set data,
    // the data comes directly from the message payload, not from ptr.

    let num_words = ((nfds + 63) / 64).min(FD_SET_WORDS);

    // In kernel proxy mode, fd_set data would be in the message:
    // let msg_words = msg.get_fd_set_bits(); // embedded in IPC message
    // for i in 0..num_words {
    //     set.bits[i] = msg_words[i];
    // }

    common::debug!("vfs: select parsing fd_set at 0x{:x} nfds={} (placeholder)", ptr, nfds);
    set
}

/// Copy an fd_set from IPC message payload.
/// This is used when kernel sends select request with embedded fd_set data.
pub fn copy_fd_set_from_message(msg: &RawMessage, offset: usize, num_words: usize) -> FdSet {
    let mut set = FdSet::new();
    let words_per_u64 = 8; // Each u64 contains 8 bytes for the bitmask

    for i in 0..num_words.min(FD_SET_WORDS) {
        let word_offset = offset + i * words_per_u64;
        set.bits[i] = msg.get_u64(word_offset);
    }

    common::debug!("vfs: select parsed fd_set from message offset={} words={}", offset, num_words);
    set
}

/// Copy an fd_set back to user space.
pub fn copy_fd_set_to_message(reply: &mut RawMessage, set: &FdSet, offset: usize, num_words: usize) {
    for i in 0..num_words.min(FD_SET_WORDS) {
        let word_offset = offset + i * 8;
        reply.set_u64(word_offset, set.bits[i]);
    }
    common::debug!("vfs: select wrote fd_set to message offset={} words={}", offset, num_words);
}

fn get_fd_type(proc: usize, fd: usize) -> FdType {
    let vnode_idx = match filedes::get_vnode_idx(proc, fd) {
        Some(idx) => idx,
        None => return FdType::Unknown,
    };

    // Check if it's a FIFO
    if let Some(_) = crate::fifo::get_by_pipe(vnode_idx as u16) {
        return FdType::Fifo;
    }

    // Check if it's a pipe
    if pipe::get_pipe_by_vnode(vnode_idx).is_some() {
        return FdType::Pipe;
    }

    let mode = match vnode::get_mode(vnode_idx as u16) {
        Some(m) => m,
        None => return FdType::Unknown,
    };

    match mode & 0o170000 {
        0o100000 => FdType::RegularFile,
        0o040000 => FdType::RegularFile,
        0o120000 => FdType::RegularFile,
        0o060000 => FdType::BlockDevice,
        0o020000 => FdType::CharDevice,
        0o010000 => FdType::Socket,
        0o001000 => FdType::Fifo,
        _ => FdType::Unknown,
    }
}

fn check_fd_ready(proc: usize, fd: usize, event: SelectEvent) -> bool {
    let fd_type = get_fd_type(proc, fd);

    match fd_type {
        FdType::RegularFile => true,
        FdType::Pipe => {
            let vnode_idx = match filedes::get_vnode_idx(proc, fd) {
                Some(idx) => idx,
                None => return false,
            };
            let pipe_idx = match pipe::get_pipe_by_vnode(vnode_idx) {
                Some(idx) => idx,
                None => return false,
            };
            match event {
                SelectEvent::Read => pipe::can_read(pipe_idx),
                SelectEvent::Write => pipe::can_write(pipe_idx),
                SelectEvent::Except => false,
            }
        }
        FdType::Fifo => {
            let vnode_idx = match filedes::get_vnode_idx(proc, fd) {
                Some(idx) => idx,
                None => return false,
            };
            if let Some(fifo_idx) = crate::fifo::get_by_pipe(vnode_idx as u16) {
                match event {
                    SelectEvent::Read => crate::fifo::can_read(fifo_idx),
                    SelectEvent::Write => crate::fifo::can_write(fifo_idx),
                    SelectEvent::Except => false,
                }
            } else {
                false
            }
        }
        FdType::Socket => check_socket_ready(proc, fd, event),
        FdType::CharDevice | FdType::BlockDevice | FdType::Tty => true,
        FdType::Unknown => false,
    }
}

/// Check if socket is ready for I/O
fn check_socket_ready(proc: usize, fd: usize, event: SelectEvent) -> bool {
    // Get socket index from fd
    if let Some(socket_idx) = filedes::get_socket_idx(proc, fd) {
        use crate::socket;
        match event {
            SelectEvent::Read => socket::has_data(socket_idx),
            SelectEvent::Write => socket::can_write(socket_idx),
            SelectEvent::Except => false,
        }
    } else {
        false
    }
}

fn check_fds_ready(proc: usize, read_set: &FdSet, write_set: &FdSet,
                  except_set: &FdSet, entry: &mut SelectEntry) -> usize {
    let mut total_ready = 0;

    for word_idx in 0..FD_SET_WORDS {
        let mut word = read_set.bits[word_idx];
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let fd = word_idx * 64 + bit;

            if check_fd_ready(proc, fd, SelectEvent::Read) {
                entry.ready_read_fds.set(fd);
                total_ready += 1;
            }

            word &= word - 1;
        }
    }

    for word_idx in 0..FD_SET_WORDS {
        let mut word = write_set.bits[word_idx];
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let fd = word_idx * 64 + bit;

            if check_fd_ready(proc, fd, SelectEvent::Write) {
                entry.ready_write_fds.set(fd);
                total_ready += 1;
            }

            word &= word - 1;
        }
    }

    for word_idx in 0..FD_SET_WORDS {
        let mut word = except_set.bits[word_idx];
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let fd = word_idx * 64 + bit;

            if check_fd_ready(proc, fd, SelectEvent::Except) {
                entry.ready_except_fds.set(fd);
                total_ready += 1;
            }

            word &= word - 1;
        }
    }

    entry.nreadyfds = total_ready;
    total_ready
}

pub fn do_select(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let nfds = msg.get_u32(4) as usize;
    let readfds_ptr = msg.get_u32(8) as usize;
    let writefds_ptr = msg.get_u32(12) as usize;
    let exceptfds_ptr = msg.get_u32(16) as usize;
    let timeout_ptr = msg.get_u32(20) as usize;
    let proc_idx = 0usize;

    let nfds = nfds.min(FD_SETSIZE);

    common::info!("vfs: do_select nfds={}", nfds);

    let mut read_fds = copy_fd_set_from_user(readfds_ptr, nfds);
    let mut write_fds = copy_fd_set_from_user(writefds_ptr, nfds);
    let mut except_fds = copy_fd_set_from_user(exceptfds_ptr, nfds);

    let timeout_ms = if timeout_ptr != 0 { 0 } else { INFTIM };

    let mut entry = SelectEntry::default();
    entry.pid = proc_idx as u32;
    entry.read_fds = read_fds.clone();
    entry.write_fds = write_fds.clone();
    entry.except_fds = except_fds.clone();
    entry.block = timeout_ms != 0;
    entry.timeout_ms = timeout_ms;

    for word_idx in 0..FD_SET_WORDS {
        let mut word = read_fds.bits[word_idx] | write_fds.bits[word_idx] | except_fds.bits[word_idx];
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let fd = word_idx * 64 + bit;
            if fd < FD_SETSIZE {
                entry.fd_types[fd] = get_fd_type(proc_idx, fd);
            }
            word &= word - 1;
        }
    }

    let ready_count = check_fds_ready(proc_idx, &read_fds, &write_fds, &except_fds, &mut entry);

    if ready_count > 0 || timeout_ms == 0 {
        common::info!("vfs: do_select -> {} ready fds (immediate)", ready_count);
        reply.set_u32(4, ready_count as u32);
        reply.set_u32(8, 0);
        Ok(0)
    } else if entry.block {
        let mut table = SELECT_TABLE.lock();
        if let Some(slot) = table.alloc_slot() {
            entry.status = SelectStatus::Pending;
            table.entries[slot] = Some(entry);
            common::debug!("vfs: do_select added to wait table slot {}", slot);
        }
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        Ok(0)
    } else {
        reply.set_u32(4, 0);
        reply.set_u32(8, 0);
        Ok(0)
    }
}

pub fn wakeup_select(pid: u32, fd: usize, event: SelectEvent) {
    let mut table = SELECT_TABLE.lock();

    for entry in table.entries.iter_mut() {
        if let Some(ref mut e) = entry {
            if e.pid == pid && e.status == SelectStatus::Pending {
                match event {
                    SelectEvent::Read if e.read_fds.is_set(fd) => {
                        e.ready_read_fds.set(fd);
                        e.nreadyfds += 1;
                    }
                    SelectEvent::Write if e.write_fds.is_set(fd) => {
                        e.ready_write_fds.set(fd);
                        e.nreadyfds += 1;
                    }
                    SelectEvent::Except if e.except_fds.is_set(fd) => {
                        e.ready_except_fds.set(fd);
                        e.nreadyfds += 1;
                    }
                    _ => {}
                }
            }
        }
    }
}

pub fn cancel_select(pid: usize) {
    let mut table = SELECT_TABLE.lock();
    for entry in table.entries.iter_mut() {
        if let Some(ref e) = entry {
            if e.pid == pid as u32 {
                *entry = None;
            }
        }
    }
}

pub fn has_select_for_fd(fd: usize) -> bool {
    let table = SELECT_TABLE.lock();
    for entry in table.entries.iter() {
        if let Some(ref e) = entry {
            if e.status == SelectStatus::Pending {
                if e.read_fds.is_set(fd) || e.write_fds.is_set(fd) || e.except_fds.is_set(fd) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn pending_count() -> usize {
    let table = SELECT_TABLE.lock();
    table.entries.iter().filter(|e| e.is_some()).count()
}

#[derive(Debug, Default)]
pub struct SelectStats {
    pub max_selects: usize,
    pub pending: usize,
    pub ready: usize,
    pub max_fds: usize,
}

pub fn get_stats() -> SelectStats {
    let table = SELECT_TABLE.lock();
    let mut pending = 0;
    let mut ready = 0;

    for entry in table.entries.iter() {
        if let Some(ref e) = entry {
            match e.status {
                SelectStatus::Pending => pending += 1,
                SelectStatus::Ready => ready += 1,
                _ => {}
            }
        }
    }

    SelectStats {
        max_selects: MAXSELECTS,
        pending,
        ready,
        max_fds: FD_SETSIZE,
    }
}
