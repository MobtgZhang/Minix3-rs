//! Select (I/O multiplexing).
//!
//! This module implements the select/poll mechanism for monitoring multiple file descriptors.

use spin::Mutex;
use common::error::Error;
use common::message::callnr;
use common::RawMessage;
use crate::filedes;
use crate::pipe;
use crate::vnode;
use alloc::vec::Vec;

const FD_SETSIZE: usize = 64;
const FD_SET_WORDS: usize = FD_SETSIZE / 64;
const SELECT_MAX_RESULTS: usize = 64;
/// Poll cadence assumed for timeout expiry: one poll tick ≙ 10 ms, so a
/// timeout of N ms expires after N/10 polls of the pending table.
const POLL_TICK_MS: u64 = 10;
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
    /// Endpoint of the process waiting for the select reply (msg[0] sender).
    requester: u32,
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
    /// Remaining poll ticks before the timeout expires (usize::MAX = never).
    poll_ticks_left: usize,
}

impl Default for SelectEntry {
    fn default() -> Self {
        Self {
            status: SelectStatus::Free,
            pid: 0,
            requester: 0,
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
            poll_ticks_left: usize::MAX,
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

/// Legacy entry kept for callers without message context.
///
/// VFS runs as an isolated process and cannot dereference user memory: fd
/// sets must arrive embedded in the request message (see
/// [`copy_fd_set_from_message`] and `do_select`). A non-null pointer here is
/// therefore unreachable — POSIX reports EFAULT.
fn copy_fd_set_from_user(ptr: usize, nfds: usize) -> Result<FdSet, Error> {
    let _ = nfds;
    if ptr == 0 {
        return Ok(FdSet::new());
    }
    common::debug!("vfs: select fd_set at 0x{:x} unreachable -> EFAULT", ptr);
    Err(Error::Fault)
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

/// POSIX select(2) backend.
///
/// Message layout (kernel proxy mode):
///   msg[4]  nfds
///   msg[8]  readfds user pointer (fallback; unused when embedded)
///   msg[12] writefds user pointer
///   msg[16] exceptfds user pointer
///   msg[20] timeout user pointer
///   msg[24] embedded flags: bit0 readfds, bit1 writefds, bit2 exceptfds,
///           bit3 timeout embedded at msg[28]
///   msg[28] timeout in ms (u32; 0 = poll, !0 with bit3 = finite)
///   msg[32] readfds bit word (u64), msg[40] writefds word, msg[48] exceptfds
///
/// A blocking select with no ready descriptors parks the request in the
/// pending table; the reply is sent by [`poll_pending`] once descriptors
/// become ready (see [`notify_vnode`]) or the timeout expires.
pub fn do_select(msg: &RawMessage, reply: &mut RawMessage) -> Result<i32, Error> {
    let nfds = (msg.get_u32(4) as usize).min(FD_SETSIZE);
    let readfds_ptr = msg.get_u32(8) as usize;
    let writefds_ptr = msg.get_u32(12) as usize;
    let exceptfds_ptr = msg.get_u32(16) as usize;
    let timeout_ptr = msg.get_u32(20) as usize;
    let embedded = msg.get_u32(24);
    let requester = msg.get_u32(0);
    let proc_idx = 0usize;

    common::info!("vfs: do_select nfds={} embedded={:#x}", nfds, embedded);

    // ── Gather the fd sets. Embedded message data wins; a bare user pointer
    // is unreachable from VFS (process isolation), so POSIX EFAULT applies.
    let mut read_fds = FdSet::new();
    let mut write_fds = FdSet::new();
    let mut except_fds = FdSet::new();

    if embedded & 0x1 != 0 {
        read_fds = copy_fd_set_from_message(msg, 32, (nfds + 63) / 64);
    } else if readfds_ptr != 0 {
        return Err(Error::Fault);
    }
    if embedded & 0x2 != 0 {
        write_fds = copy_fd_set_from_message(msg, 40, (nfds + 63) / 64);
    } else if writefds_ptr != 0 {
        return Err(Error::Fault);
    }
    if embedded & 0x4 != 0 {
        except_fds = copy_fd_set_from_message(msg, 48, (nfds + 63) / 64);
    } else if exceptfds_ptr != 0 {
        return Err(Error::Fault);
    }

    // ── Timeout: POSIX says NULL blocks indefinitely, {0} polls, else the
    // given ms. Only an embedded timeout can be read; a user-space timeval
    // pointer is unreachable.
    let timeout_ms: i64 = if embedded & 0x8 != 0 {
        let t = msg.get_u32(28) as i64;
        if t == 0 { 0 } else { t }
    } else if timeout_ptr != 0 {
        return Err(Error::Fault);
    } else {
        // Infinite: represented by i64::MAX
        i64::MAX
    };

    // ── First pass: anything ready right now?
    let mut entry = SelectEntry::default();
    entry.pid = proc_idx as u32;
    entry.read_fds = read_fds.clone();
    entry.write_fds = write_fds.clone();
    entry.except_fds = except_fds.clone();
    entry.block = timeout_ms != 0;
    entry.timeout_ms = if timeout_ms > i32::MAX as i64 { INFTIM } else { timeout_ms as i32 };
    entry.requester = requester;

    for word_idx in 0..FD_SET_WORDS {
        let mut word =
            read_fds.bits[word_idx] | write_fds.bits[word_idx] | except_fds.bits[word_idx];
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
        write_select_reply(reply, ready_count, &entry);
        return Ok(0);
    }

    // ── Nothing ready: park the request (POSIX blocks the caller).
    let mut table = SELECT_TABLE.lock();
    if let Some(slot) = table.alloc_slot() {
        let mut parked = entry;
        parked.status = SelectStatus::Pending;
        parked.poll_ticks_left = if timeout_ms == i64::MAX {
            usize::MAX // never expires
        } else {
            ((timeout_ms as u64 + POLL_TICK_MS - 1) / POLL_TICK_MS) as usize
        };
        table.entries[slot] = Some(parked);
        common::debug!("vfs: do_select parked in slot {} (timeout {:?} ms)",
                       slot, if timeout_ms == i64::MAX { None } else { Some(timeout_ms) });
        Ok(0) // no reply yet: handle() must return None for parked selects
    } else {
        // Table exhausted: POSIX reports EAGAIN-style failure via EBADF? No —
        // return 0 so the caller re-polls (graceful degradation).
        common::warn!("vfs: do_select table full, returning 0");
        write_select_reply(reply, 0, &entry);
        Ok(0)
    }
}

/// Fill a reply message with the select result and the ready fd sets.
fn write_select_reply(reply: &mut RawMessage, ready_count: usize, entry: &SelectEntry) {
    reply.set_u32(4, ready_count as u32);
    reply.set_u32(8, 0); // no error
    // Hand the ready sets back the same way they arrived (embedded words).
    reply.set_u32(24, 0x7); // read/write/except embedded
    reply.set_u64(32, entry.ready_read_fds.bits[0]);
    reply.set_u64(40, entry.ready_write_fds.bits[0]);
    reply.set_u64(48, entry.ready_except_fds.bits[0]);
}

/// Poll parked selects: re-check readiness, expire timeouts, and reply to
/// waiters whose select has completed. Called from the server main loop.
pub fn poll_pending() -> usize {
    use libsys::ipc;

    let mut completed = 0usize;
    let mut replies: Vec<(u32, RawMessage)> = Vec::new();

    {
        let mut table = SELECT_TABLE.lock();

        for slot in 0..MAXSELECTS {
            // Snapshot decision state under the lock.
            let (requester, ready_count, timed_out) = {
                let entry = match &mut table.entries[slot] {
                    Some(e) if e.status == SelectStatus::Pending => e,
                    _ => continue,
                };

                // Expire the timeout first.
                if entry.poll_ticks_left != usize::MAX {
                    if entry.poll_ticks_left == 0 {
                        entry.status = SelectStatus::Timeout;
                    } else {
                        entry.poll_ticks_left -= 1;
                    }
                }

                if entry.status == SelectStatus::Pending {
                    let proc = entry.req_endpt as usize;
                    let read = entry.read_fds.clone();
                    let write = entry.write_fds.clone();
                    let except = entry.except_fds.clone();
                    let count = check_fds_ready(proc, &read, &write, &except, entry);
                    if count == 0 {
                        continue;
                    }
                }

                let ready = entry.nreadyfds;
                (entry.requester, ready, entry.status == SelectStatus::Timeout)
            };

            // Completed (ready or timed out): build the reply and free the slot.
            let mut reply = RawMessage::zeroed();
            reply.set_m_type(callnr::VFS_SELECT);
            {
                let mut table = SELECT_TABLE.lock();
                if let Some(e) = &mut table.entries[slot] {
                    write_select_reply(&mut reply, ready_count, e);
                }
                table.entries[slot] = None;
            }
            let _ = timed_out;

            if requester != 0 {
                replies.push((requester, reply));
                completed += 1;
            }
        }
    }

    // Send replies outside the table lock.
    for (dest, reply) in replies {
        let _ = ipc::send(common::Endpoint::new(dest), &reply);
    }
    completed
}

/// Notify select waiters that `vnode_idx` became ready for `event`.
///
/// Called from the pipe/FIFO I/O paths when data arrives or buffer space
/// frees up. Every parked select watching a descriptor that maps to this
/// vnode gets its ready set updated; [`poll_pending`] then replies.
pub fn notify_vnode(vnode_idx: u16, event: SelectEvent) {
    let mut table = SELECT_TABLE.lock();

    for entry in table.entries.iter_mut() {
        let Some(e) = entry else { continue };
        if e.status != SelectStatus::Pending {
            continue;
        }
        let proc = e.req_endpt as usize;

        // Walk the watched set for this event and mark matching fds.
        for fd in 0..FD_SETSIZE {
            let watched = match event {
                SelectEvent::Read => e.read_fds.is_set(fd),
                SelectEvent::Write => e.write_fds.is_set(fd),
                SelectEvent::Except => e.except_fds.is_set(fd),
            };
            if !watched {
                continue;
            }
            if filedes::get_vnode_idx(proc, fd) == Some(vnode_idx as u32) {
                match event {
                    SelectEvent::Read => {
                        if !e.ready_read_fds.is_set(fd) {
                            e.ready_read_fds.set(fd);
                            e.nreadyfds += 1;
                        }
                    }
                    SelectEvent::Write => {
                        if !e.ready_write_fds.is_set(fd) {
                            e.ready_write_fds.set(fd);
                            e.nreadyfds += 1;
                        }
                    }
                    SelectEvent::Except => {}
                }
            }
        }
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
