//! Extended process table entry (mproc equivalent) for PM server.
//!
//! This module provides the complete process descriptor structure matching
//! the C mproc structure in Minix3.

use bitflags::bitflags;
use spin::{Mutex, MutexGuard};

/// Maximum number of supplemental groups
pub const NGROUPS_MAX: usize = 32;

/// Maximum number of processes
pub const MAX_PROCS: usize = 64;

/// Maximum process name length
pub const PROC_NAME_LEN: usize = 32;

/// Magic number for sanity check
pub const MP_MAGIC: u32 = 0xC0FFEE0;

/// Number of interval timers per process
pub const NR_ITIMERS: usize = 3;

bitflags! {
    /// Process flags matching C mproc flags
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ProcFlags: u32 {
        /// Set when 'mproc' slot in use
        const IN_USE = 0x00001;
        /// Set by WAIT4 system call
        const WAITING = 0x00002;
        /// Waiting for parent to issue WAIT4 call
        const ZOMBIE = 0x00004;
        /// Process is stopped in the kernel
        const PROC_STOPPED = 0x00008;
        /// Set when SIGALRM timer started
        const ALARM_ON = 0x00010;
        /// Set by EXIT, process is now exiting
        const EXITING = 0x00020;
        /// Parent wait() completed, ZOMBIE off
        const TOLD_PARENT = 0x00040;
        /// Set if process stopped for tracing
        const TRACE_STOPPED = 0x00080;
        /// Set by SIGSUSPEND system call
        const SIGSUSPENDED = 0x00100;
        /// Set if waiting for VFS (normal calls)
        const VFS_CALL = 0x00400;
        /// Process's parent changed during VFS call
        const NEW_PARENT = 0x00800;
        /// VFS has replied to unpause request
        const UNPAUSED = 0x01000;
        /// System process, special privileges
        const PRIV_PROC = 0x02000;
        /// Process got a new map but no content
        const PARTIAL_EXEC = 0x04000;
        /// Tracer is forcing this process to exit
        const TRACE_EXIT = 0x08000;
        /// Waiting for tracer to issue WAIT4 call
        const TRACE_ZOMBIE = 0x10000;
        /// Waiting for call before sending signal
        const DELAY_CALL = 0x20000;
        /// Process is 'tainted' (setuid/setgid executed)
        const TAINTED = 0x40000;
        /// Waiting for process event subscriber
        const EVENT_CALL = 0x80000;
    }
}

bitflags! {
    /// Trace flags for debugger control
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct TraceFlags: u32 {
        /// Trace this process
        const TO_TRACEFORK = 0x00001;
        /// Stop at fork
        const TO_TRACEFORK_STOP = 0x00002;
        /// Stop at exec
        const TO_TRACEEXEC_STOP = 0x00004;
    }
}

/// Signal set type (simplified - 32 signals)
pub type SigSet = u32;

/// Extended process table entry (equivalent to C struct mproc)
///
/// This structure contains all process management information including:
/// - Process identification (pid, endpoint, parent)
/// - Credentials (uid, gid, supplemental groups)
/// - Signal handling state
/// - Scheduling information
/// - Timer management
#[derive(Debug, Clone)]
#[repr(C)]
pub struct MProc {
    /// Storage for status when process exits
    pub mp_exitstatus: u8,
    /// Storage for signal number for killed processes
    pub mp_sigstatus: u8,
    /// Process event subscriber index, or NO_EVENTSUB
    pub mp_eventsub: i8,
    /// Process ID
    pub mp_pid: u32,
    /// Kernel endpoint ID
    pub mp_endpoint: u32,
    /// PID of process group (used for signals)
    pub mp_procgrp: u32,
    /// Session ID
    pub mp_sid: u32,
    /// PID this process is waiting for
    pub mp_wpid: u32,
    /// Address of struct rusage while waiting
    pub mp_waddr: u64,
    /// Index of parent process in mproc table
    pub mp_parent: i32,
    /// Index of tracer process, or NO_TRACER
    pub mp_tracer: i32,

    /// Cumulative user time of children (clock ticks)
    pub mp_child_utime: u64,
    /// Cumulative system time of children (clock ticks)
    pub mp_child_stime: u64,

    /// Process' real uid
    pub mp_realuid: u32,
    /// Process' effective uid
    pub mp_effuid: u32,
    /// Process' saved uid
    pub mp_svuid: u32,
    /// Process' real gid
    pub mp_realgid: u32,
    /// Process' effective gid
    pub mp_effgid: u32,
    /// Process' saved gid
    pub mp_svgid: u32,

    /// Number of supplemental groups
    pub mp_ngroups: i32,
    /// Process' supplemental groups
    pub mp_sgroups: [u32; NGROUPS_MAX],

    /// Signals to be ignored (1 = ignore)
    pub mp_ignore: SigSet,
    /// Signals to be caught (1 = catch)
    pub mp_catch: SigSet,
    /// Signals to be blocked
    pub mp_sigmask: SigSet,
    /// Saved copy of mp_sigmask
    pub mp_sigmask2: SigSet,
    /// Pending signals to be handled
    pub mp_sigpending: SigSet,
    /// Bitmap for pending signals from the kernel
    pub mp_ksigpending: SigSet,
    /// Signals to hand to tracer first
    pub mp_sigtrace: SigSet,

    /// Address of C library __sigreturn function
    pub mp_sigreturn: u64,

    /// Watchdog timer for alarm(2), setitimer(2)
    pub mp_alarm_ticks: u64,
    /// Setitimer(2) repetition intervals
    pub mp_interval: [u32; NR_ITIMERS],
    /// When the process was started (clock ticks)
    pub mp_started: u64,

    /// Process state flags
    pub mp_flags: ProcFlags,
    /// Trace options
    pub mp_trace_flags: TraceFlags,

    /// Pointer to process' initial stack arguments
    pub mp_frame_addr: u64,
    /// Size of process' initial stack arguments
    pub mp_frame_len: u64,

    /// Entry point of the executable loaded by the most recent exec
    /// (from the ELF header's e_entry as reported by the loader).
    pub mp_exec_entry: u64,
    /// Initial stack pointer of the executable loaded by the most recent
    /// exec (stack top laid out by the loader after ELF load).
    pub mp_exec_sp: u64,

    /// Nice value (PRIO_MIN..PRIO_MAX, standard 0)
    pub mp_nice: i32,

    /// Scheduler endpoint ID
    pub mp_scheduler: u32,

    /// Process name
    pub mp_name: [u8; PROC_NAME_LEN],

    /// Sanity check (should be MP_MAGIC)
    pub mp_magic: u32,
}

impl MProc {
    /// Create an empty (zeroed) process slot
    pub const fn empty() -> Self {
        Self {
            mp_exitstatus: 0,
            mp_sigstatus: 0,
            mp_eventsub: 0,
            mp_pid: 0,
            mp_endpoint: 0,
            mp_procgrp: 0,
            mp_sid: 0,
            mp_wpid: 0,
            mp_waddr: 0,
            mp_parent: 0,
            mp_tracer: -1,
            mp_child_utime: 0,
            mp_child_stime: 0,
            mp_realuid: 0,
            mp_effuid: 0,
            mp_svuid: 0,
            mp_realgid: 0,
            mp_effgid: 0,
            mp_svgid: 0,
            mp_ngroups: 0,
            mp_sgroups: [0; NGROUPS_MAX],
            mp_ignore: 0,
            mp_catch: 0,
            mp_sigmask: 0,
            mp_sigmask2: 0,
            mp_sigpending: 0,
            mp_ksigpending: 0,
            mp_sigtrace: 0,
            mp_sigreturn: 0,
            mp_alarm_ticks: 0,
            mp_interval: [0; NR_ITIMERS],
            mp_started: 0,
            mp_flags: ProcFlags::empty(),
            mp_trace_flags: TraceFlags::empty(),
            mp_frame_addr: 0,
            mp_frame_len: 0,
            mp_exec_entry: 0,
            mp_exec_sp: 0,
            mp_nice: 0,
            mp_scheduler: 0,
            mp_name: [0; PROC_NAME_LEN],
            mp_magic: 0,
        }
    }

    /// Create a new process slot for init
    pub fn new_init(endpoint: u32) -> Self {
        let mut proc = Self::empty();
        proc.mp_endpoint = endpoint;
        proc.mp_pid = 1;
        proc.mp_parent = 0;
        proc.mp_realuid = 0;
        proc.mp_effuid = 0;
        proc.mp_svuid = 0;
        proc.mp_realgid = 0;
        proc.mp_effgid = 0;
        proc.mp_svgid = 0;
        proc.mp_procgrp = 1;
        proc.mp_sid = 1;  // Init is session leader
        proc.mp_flags = ProcFlags::IN_USE | ProcFlags::PRIV_PROC;
        proc.set_name(b"init");
        proc.mp_magic = MP_MAGIC;
        proc
    }

    /// Check if the process slot is in use
    #[inline]
    pub fn is_in_use(&self) -> bool {
        self.mp_flags.contains(ProcFlags::IN_USE)
    }

    /// Check if the process is a zombie
    #[inline]
    pub fn is_zombie(&self) -> bool {
        self.mp_flags.contains(ProcFlags::ZOMBIE)
    }

    /// Check if the process is exiting
    #[inline]
    pub fn is_exiting(&self) -> bool {
        self.mp_flags.contains(ProcFlags::EXITING)
    }

    /// Check if the process is stopped
    #[inline]
    pub fn is_stopped(&self) -> bool {
        self.mp_flags.contains(ProcFlags::PROC_STOPPED)
    }

    /// Set the process name
    pub fn set_name(&mut self, name: &[u8]) {
        let len = name.len().min(PROC_NAME_LEN - 1);
        self.mp_name[..len].copy_from_slice(&name[..len]);
        self.mp_name[len] = 0;
    }

    /// Get the process name as a string
    pub fn get_name(&self) -> Option<&str> {
        let len = self.mp_name.iter().position(|&b| b == 0).unwrap_or(PROC_NAME_LEN);
        core::str::from_utf8(&self.mp_name[..len]).ok()
    }

    /// Copy signal masks from parent to child during fork
    pub fn inherit_signal_state(&mut self, parent: &MProc) {
        self.mp_ignore = parent.mp_ignore;
        self.mp_catch = parent.mp_catch;
        self.mp_sigmask = parent.mp_sigmask;
        self.mp_sigmask2 = parent.mp_sigmask2;
    }

    /// Reset signal state for exec
    pub fn reset_signal_state(&mut self) {
        // All signals reset to default except SIGCHLD which defaults to ignore
        self.mp_ignore = 0;
        self.mp_catch = 0;
        self.mp_sigmask = 0;
        self.mp_sigmask2 = 0;
        self.mp_sigpending = 0;
        self.mp_ksigpending = 0;
        self.mp_sigtrace = 0;

        // SIGCHLD is ignored by default
        self.mp_ignore |= 1 << 17;
    }

    /// Check if signal is ignored for this process
    #[inline]
    pub fn is_signal_ignored(&self, sig: u32) -> bool {
        if sig >= 32 {
            return false;
        }
        (self.mp_ignore & (1 << sig)) != 0
    }

    /// Add a pending signal
    #[inline]
    pub fn add_pending_signal(&mut self, sig: u32) {
        if sig < 32 {
            self.mp_sigpending |= 1 << sig;
        }
    }

    /// Check if process has a tracer
    #[inline]
    pub fn has_tracer(&self) -> bool {
        self.mp_tracer >= 0
    }

    /// Set supplemental groups
    pub fn set_groups(&mut self, groups: &[u32], ngroups: i32) {
        let count = (ngroups.max(0) as usize).min(groups.len()).min(NGROUPS_MAX);
        self.mp_sgroups.fill(0);
        self.mp_sgroups[..count].copy_from_slice(&groups[..count]);
        self.mp_ngroups = count as i32;
    }
}

pub(crate) struct ProcessTable {
    pub(crate) slots: [MProc; MAX_PROCS],
    next_pid: u32,
}

impl ProcessTable {
    const fn new() -> Self {
        Self {
            slots: [const { MProc::empty() }; MAX_PROCS],
            next_pid: 1,
        }
    }

    pub(crate) fn slot_by_endpoint(&self, endpoint: u32) -> Option<usize> {
        self.slots.iter().position(|proc| proc.is_in_use() && proc.mp_endpoint == endpoint)
    }

    pub(crate) fn alloc_pid(&mut self) -> u32 {
        loop {
            let pid = self.next_pid;
            self.next_pid = pid.wrapping_add(1).max(1);
            if !self.slots.iter().any(|proc| proc.is_in_use() && proc.mp_pid == pid) {
                return pid;
            }
        }
    }

    pub(crate) fn free_slot_index(&self) -> Option<usize> {
        self.slots.iter().position(|proc| !proc.is_in_use())
    }

    pub(crate) fn count_active(&self) -> usize {
        self.slots.iter().filter(|proc| proc.is_in_use()).count()
    }
}

static PROCESS_TABLE: Mutex<ProcessTable> = Mutex::new(ProcessTable::new());

pub(crate) fn lock_process_table() -> MutexGuard<'static, ProcessTable> {
    PROCESS_TABLE.lock()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_distinguishes_empty_slots_and_live_endpoints() {
        let mut table = ProcessTable::new();
        assert_eq!(table.slot_by_endpoint(0), None);
        assert_eq!(table.free_slot_index(), Some(0));
        table.slots[0] = MProc::new_init(18);
        assert_eq!(table.slot_by_endpoint(18), Some(0));
        assert_eq!(table.count_active(), 1);
        assert_eq!(table.free_slot_index(), Some(1));
    }

    #[test]
    fn pid_allocation_skips_live_pids_and_zero_on_wrap() {
        let mut table = ProcessTable::new();
        table.slots[0] = MProc::new_init(18);
        table.next_pid = u32::MAX;
        assert_eq!(table.alloc_pid(), u32::MAX);
        assert_eq!(table.alloc_pid(), 2);
    }
}
