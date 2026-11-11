//! Privilege system for Minix3-Rust.
//!
//! This module implements the privilege structure system similar to Minix3's
//! `struct priv` defined in `references/minix/minix/kernel/priv.h`.
//!
//! Each process in Minix3 has an associated privilege structure that controls:
//! - IPC destination permissions (s_ipc_to)
//! - Kernel call permissions (s_k_call_mask)
//! - Hardware resource access (I/O ports, memory ranges, IRQs)
//! - Signal management
//! - IPC filtering



use alloc::boxed::Box;
use spin::Mutex;
use common::Endpoint;
use crate::ipc_filter::IpcFilter;

// ============================================================================
// Constants
// ============================================================================

/// Maximum number of system privilege structures
pub const NR_SYS_PROCS: usize = 64;

/// Number of static privilege IDs (predefined system processes)
pub const NR_STATIC_PRIV_IDS: usize = 32;

/// Maximum number of I/O port ranges per process
pub const NR_IO_RANGE: usize = 8;

/// Maximum number of memory ranges per process
pub const NR_MEM_RANGE: usize = 8;

/// Maximum number of IRQ lines per process
pub const NR_IRQ: usize = 16;

/// Maximum number of grant table entries per process
pub const NR_GRANT_ENTRIES: usize = 256;

/// Size of kernel call mask (4 * 64 = 256 bits)
pub const SYS_CALL_MASK_SIZE: usize = 4;

/// Number of u64 entries in IPC destination bitmap
pub const NR_SYS_PROCS_U64: usize = NR_SYS_PROCS / 64;

// ============================================================================
// Privilege Flags
// ============================================================================

/// Process is preemptible
pub const PREEMPTIBLE: u16 = 0x002;
/// Process is billable (for accounting)
pub const BILLABLE: u16 = 0x004;
/// Process has a dynamically allocated privilege ID
pub const DYN_PRIV_ID: u16 = 0x008;
/// Process is a system process (has its own privilege structure)
pub const SYS_PROC: u16 = 0x010;
/// Enable I/O port range checking
pub const CHECK_IO_PORT: u16 = 0x020;
/// Enable IRQ checking
pub const CHECK_IRQ: u16 = 0x040;
/// Enable memory range checking
pub const CHECK_MEM: u16 = 0x080;

// ============================================================================
// Static Privilege IDs
// ============================================================================

/// No privilege (null process)
pub const PRIV_ID_NONE: u16 = 0;
/// Kernel task
pub const PRIV_ID_KERNEL: u16 = 1;
/// Virtual Memory server
pub const PRIV_ID_VM: u16 = 2;
/// Process Manager
pub const PRIV_ID_PM: u16 = 3;
/// Virtual File System server
pub const PRIV_ID_VFS: u16 = 4;
/// Reincarnation Server (service management)
pub const PRIV_ID_RS: u16 = 5;
/// Device Manager
pub const PRIV_ID_DEVMAN: u16 = 6;
/// Input server (keyboard, mouse)
pub const PRIV_ID_INPUT: u16 = 7;
/// IPC server
pub const PRIV_ID_IPC: u16 = 8;
/// Data Store server
pub const PRIV_ID_DS: u16 = 9;
/// Network server
pub const PRIV_ID_NET: u16 = 10;
/// Update server (live update)
pub const PRIV_ID_UPDATE: u16 = 11;
/// User processes (all share this)
pub const PRIV_ID_USER: u16 = 31;

// ============================================================================
// Data Structures
// ============================================================================

/// I/O port range structure
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct IoRange {
    pub base: u16,
    pub limit: u16,
}

impl IoRange {
    pub const fn new(base: u16, limit: u16) -> Self {
        Self { base, limit }
    }

    pub fn contains(&self, port: u16) -> bool {
        port >= self.base && port <= self.limit
    }
}

/// Memory range structure for allowed memory access
#[derive(Copy, Clone, Debug)]
#[repr(C)]
pub struct MemRange {
    pub base: u64,
    pub limit: u64,
}

impl MemRange {
    pub const fn new(base: u64, limit: u64) -> Self {
        Self { base, limit }
    }

    pub fn contains(&self, addr: u64, len: usize) -> bool {
        let end = addr.saturating_add(len as u64);
        addr >= self.base && end <= self.limit && end > addr
    }
}

/// Process privilege structure
/// 
/// This structure defines the privileges and capabilities of a process.
/// System processes each get their own structure, while all user processes
/// share the USER privilege structure.
#[derive(Clone)]
#[repr(C)]
pub struct Privilege {
    /// Associated process number (-1 if none)
    pub s_proc_nr: i16,
    /// System structure index (privilege ID)
    pub s_id: u16,
    /// Privilege flags (PREEMPTIBLE, BILLABLE, SYS_PROC, etc.)
    pub s_flags: u16,
    /// Initialization flags given to the process
    pub s_init_flags: u32,

    // ----- Asynchronous sends -----
    /// Address of async table in process' address space
    pub s_asyntab: u64,
    /// Number of elements in async table
    pub s_asynsize: usize,
    /// Endpoint the async table belongs to
    pub s_asynendpoint: Endpoint,

    // ----- IPC control -----
    /// Allowed system call traps (which syscalls can trap to this process)
    pub s_trap_mask: u16,
    /// Bit map of allowed IPC destination processes
    pub s_ipc_to: [u64; NR_SYS_PROCS_U64],
    /// IPC filter (NULL when no filter is set)
    pub s_ipcf: Option<Box<IpcFilter>>,

    // ----- Kernel call control -----
    /// Bit mask of allowed kernel calls
    pub s_k_call_mask: [u64; SYS_CALL_MASK_SIZE],

    // ----- Signal management -----
    /// Signal manager endpoint
    pub s_sig_mgr: Endpoint,
    /// Backup signal manager endpoint
    pub s_bak_sig_mgr: Endpoint,
    /// Pending notifications bit map
    pub s_notify_pending: u64,
    /// Pending signals bit map
    pub s_sig_pending: u64,

    // ----- Hardware resource access -----
    /// Number of allowed I/O port ranges
    pub s_nr_io_range: usize,
    /// Allowed I/O port ranges
    pub s_io_tab: [IoRange; NR_IO_RANGE],

    /// Number of allowed memory ranges
    pub s_nr_mem_range: usize,
    /// Allowed memory ranges
    pub s_mem_tab: [MemRange; NR_MEM_RANGE],

    /// Number of allowed IRQ lines
    pub s_nr_irq: usize,
    /// Allowed IRQ lines
    pub s_irq_tab: [i32; NR_IRQ],

    // ----- Grant table (for safecopy) -----
    /// Grant table address in process' address space
    pub s_grant_table: u64,
    /// Number of grant table entries
    pub s_grant_entries: usize,
    /// Endpoint the grant table belongs to
    pub s_grant_endpoint: Endpoint,

    // ----- State table (for live update) -----
    /// State table address
    pub s_state_table: u64,
    /// Number of state table entries
    pub s_state_entries: usize,
}

impl Default for Privilege {
    fn default() -> Self {
        Self::new_empty()
    }
}

impl Privilege {
    /// Create an empty privilege structure usable in const contexts.
    ///
    /// This mirrors [`Default::default()`] but is callable from `const fn`
    /// (e.g. building the statically-sized privilege table).
    pub const fn new_empty() -> Self {
        Self {
            s_proc_nr: -1,
            s_id: PRIV_ID_NONE,
            s_flags: 0,
            s_init_flags: 0,
            s_asyntab: 0,
            s_asynsize: 0,
            s_asynendpoint: Endpoint::new(0),
            s_trap_mask: 0,
            s_ipc_to: [0u64; NR_SYS_PROCS_U64],
            s_ipcf: None,
            s_k_call_mask: [0u64; SYS_CALL_MASK_SIZE],
            s_sig_mgr: Endpoint::new(0),
            s_bak_sig_mgr: Endpoint::new(0),
            s_notify_pending: 0,
            s_sig_pending: 0,
            s_nr_io_range: 0,
            s_io_tab: [IoRange::new(0, 0); NR_IO_RANGE],
            s_nr_mem_range: 0,
            s_mem_tab: [MemRange::new(0, 0); NR_MEM_RANGE],
            s_nr_irq: 0,
            s_irq_tab: [0i32; NR_IRQ],
            s_grant_table: 0,
            s_grant_entries: 0,
            s_grant_endpoint: Endpoint::new(0),
            s_state_table: 0,
            s_state_entries: 0,
        }
    }

    /// Create a new privilege structure for a kernel task
    pub fn new_kernel_task(id: u16) -> Self {
        let mut pr = Self::default();
        pr.s_id = id;
        pr.s_flags = PREEMPTIBLE | SYS_PROC;
        // Kernel tasks can send to anyone
        for elem in pr.s_ipc_to.iter_mut() {
            *elem = u64::MAX;
        }
        // Kernel tasks can call any kernel function
        for elem in pr.s_k_call_mask.iter_mut() {
            *elem = u64::MAX;
        }
        pr
    }

    /// Create a new privilege structure for a system server
    pub fn new_system_server(id: u16, proc_nr: i16) -> Self {
        let mut pr = Self::default();
        pr.s_id = id;
        pr.s_proc_nr = proc_nr;
        pr.s_flags = PREEMPTIBLE | BILLABLE | SYS_PROC;
        // System servers can send to anyone
        for elem in pr.s_ipc_to.iter_mut() {
            *elem = u64::MAX;
        }
        // System servers can call most kernel functions
        for elem in pr.s_k_call_mask.iter_mut() {
            *elem = u64::MAX;
        }
        pr
    }

    /// Create a privilege structure for user processes
    pub fn new_user() -> Self {
        let mut pr = Self::default();
        pr.s_id = PRIV_ID_USER;
        pr.s_proc_nr = -1;
        pr.s_flags = PREEMPTIBLE | BILLABLE;
        // Users can send to certain system services by default
        pr.allow_ipc_to(PRIV_ID_PM);
        pr.allow_ipc_to(PRIV_ID_VFS);
        pr.allow_ipc_to(PRIV_ID_RS);
        // Users cannot make direct kernel calls
        for elem in pr.s_k_call_mask.iter_mut() {
            *elem = 0;
        }
        pr
    }

    /// Check if the privilege structure has a specific flag set
    #[inline]
    pub fn has_flag(&self, flag: u16) -> bool {
        (self.s_flags & flag) != 0
    }

    /// Set a privilege flag
    #[inline]
    pub fn set_flag(&mut self, flag: u16) {
        self.s_flags |= flag;
    }

    /// Clear a privilege flag
    #[inline]
    pub fn clear_flag(&mut self, flag: u16) {
        self.s_flags &= !flag;
    }

    /// Check if this process can send IPC to the target privilege ID
    #[inline]
    pub fn may_send_to(&self, target_id: u16) -> bool {
        let idx = (target_id / 64) as usize;
        let bit = target_id % 64;
        if idx >= self.s_ipc_to.len() {
            return false;
        }
        (self.s_ipc_to[idx] & (1 << bit)) != 0
    }

    /// Allow IPC to a target privilege ID
    #[inline]
    pub fn allow_ipc_to(&mut self, target_id: u16) {
        let idx = (target_id / 64) as usize;
        let bit = target_id % 64;
        if idx < self.s_ipc_to.len() {
            self.s_ipc_to[idx] |= 1 << bit;
        }
    }

    /// Disallow IPC to a target privilege ID
    #[inline]
    pub fn disallow_ipc_to(&mut self, target_id: u16) {
        let idx = (target_id / 64) as usize;
        let bit = target_id % 64;
        if idx < self.s_ipc_to.len() {
            self.s_ipc_to[idx] &= !(1 << bit);
        }
    }

    /// Check if this process can make a specific kernel call
    #[inline]
    pub fn may_kcall(&self, call_nr: u32) -> bool {
        let idx = (call_nr / 64) as usize;
        let bit = call_nr % 64;
        if idx >= self.s_k_call_mask.len() {
            return false;
        }
        (self.s_k_call_mask[idx] & (1 << bit)) != 0
    }

    /// Allow a kernel call
    #[inline]
    pub fn allow_kcall(&mut self, call_nr: u32) {
        let idx = (call_nr / 64) as usize;
        let bit = call_nr % 64;
        if idx < self.s_k_call_mask.len() {
            self.s_k_call_mask[idx] |= 1 << bit;
        }
    }

    /// Disallow a kernel call
    #[inline]
    pub fn disallow_kcall(&mut self, call_nr: u32) {
        let idx = (call_nr / 64) as usize;
        let bit = call_nr % 64;
        if idx < self.s_k_call_mask.len() {
            self.s_k_call_mask[idx] &= !(1 << bit);
        }
    }

    /// Add an I/O port range
    pub fn add_io_range(&mut self, base: u16, limit: u16) -> bool {
        if self.s_nr_io_range >= NR_IO_RANGE {
            return false;
        }
        self.s_io_tab[self.s_nr_io_range] = IoRange::new(base, limit);
        self.s_nr_io_range += 1;
        true
    }

    /// Check if an I/O port is accessible
    pub fn may_io_port(&self, port: u16) -> bool {
        if !self.has_flag(CHECK_IO_PORT) {
            return true;
        }
        for i in 0..self.s_nr_io_range {
            if self.s_io_tab[i].contains(port) {
                return true;
            }
        }
        false
    }

    /// Add a memory range
    pub fn add_mem_range(&mut self, base: u64, limit: u64) -> bool {
        if self.s_nr_mem_range >= NR_MEM_RANGE {
            return false;
        }
        self.s_mem_tab[self.s_nr_mem_range] = MemRange::new(base, limit);
        self.s_nr_mem_range += 1;
        true
    }

    /// Check if a memory range is accessible
    pub fn may_mem_range(&self, addr: u64, len: usize) -> bool {
        if !self.has_flag(CHECK_MEM) {
            return true;
        }
        for i in 0..self.s_nr_mem_range {
            if self.s_mem_tab[i].contains(addr, len) {
                return true;
            }
        }
        false
    }

    /// Add an IRQ line
    pub fn add_irq(&mut self, irq: i32) -> bool {
        if self.s_nr_irq >= NR_IRQ {
            return false;
        }
        self.s_irq_tab[self.s_nr_irq] = irq;
        self.s_nr_irq += 1;
        true
    }

    /// Check if an IRQ is accessible
    pub fn may_irq(&self, irq: i32) -> bool {
        if !self.has_flag(CHECK_IRQ) {
            return true;
        }
        for i in 0..self.s_nr_irq {
            if self.s_irq_tab[i] == irq {
                return true;
            }
        }
        false
    }
}

// ============================================================================
// Privilege Table
// ============================================================================

/// Global privilege table
static PRIV_TABLE: Mutex<PrivilegeTable> = Mutex::new(PrivilegeTable::new());

/// Privilege table management
pub struct PrivilegeTable {
    /// Array of privilege structures
    table: [Privilege; NR_SYS_PROCS],
    /// Index of first dynamic (free) privilege slot
    next_free: u16,
}

impl PrivilegeTable {
    /// Create a new empty privilege table
    pub const fn new() -> Self {
        Self {
            table: [const { Privilege::new_empty() }; NR_SYS_PROCS],
            next_free: NR_STATIC_PRIV_IDS as u16,
        }
    }

    /// Initialize the privilege table with predefined system privileges
    pub fn init_static(&mut self) {
        // Slot 0 is always NONE
        self.table[0] = Privilege::default();
        
        // Initialize kernel tasks and system servers
        self.table[PRIV_ID_KERNEL as usize] = Privilege::new_kernel_task(PRIV_ID_KERNEL);
        self.table[PRIV_ID_VM as usize] = Privilege::new_system_server(PRIV_ID_VM, 0);
        self.table[PRIV_ID_PM as usize] = Privilege::new_system_server(PRIV_ID_PM, 0);
        self.table[PRIV_ID_VFS as usize] = Privilege::new_system_server(PRIV_ID_VFS, 0);
        self.table[PRIV_ID_RS as usize] = Privilege::new_system_server(PRIV_ID_RS, 0);
        self.table[PRIV_ID_DEVMAN as usize] = Privilege::new_system_server(PRIV_ID_DEVMAN, 0);
        self.table[PRIV_ID_INPUT as usize] = Privilege::new_system_server(PRIV_ID_INPUT, 0);
        self.table[PRIV_ID_IPC as usize] = Privilege::new_system_server(PRIV_ID_IPC, 0);
        self.table[PRIV_ID_DS as usize] = Privilege::new_system_server(PRIV_ID_DS, 0);
        self.table[PRIV_ID_NET as usize] = Privilege::new_system_server(PRIV_ID_NET, 0);
        
        // User privilege (shared by all user processes)
        self.table[PRIV_ID_USER as usize] = Privilege::new_user();
    }

    /// Get a privilege structure by ID
    pub fn get(&self, id: u16) -> Option<&Privilege> {
        if id as usize >= NR_SYS_PROCS {
            return None;
        }
        Some(&self.table[id as usize])
    }

    /// Get a mutable privilege structure by ID
    pub fn get_mut(&mut self, id: u16) -> Option<&mut Privilege> {
        if id as usize >= NR_SYS_PROCS {
            return None;
        }
        Some(&mut self.table[id as usize])
    }

    /// Allocate a dynamic privilege slot
    pub fn alloc_dynamic(&mut self) -> Option<u16> {
        let id = self.next_free;
        let sysprocs = NR_SYS_PROCS;
        if id as usize >= sysprocs {
            return None;
        }
        
        self.table[id as usize] = Privilege::default();
        self.table[id as usize].s_id = id;
        self.table[id as usize].s_flags = DYN_PRIV_ID | PREEMPTIBLE | BILLABLE;
        
        // Find next free slot
        let mut next = id + 1;
        let none_id = PRIV_ID_NONE;
        let table_limit = NR_SYS_PROCS;
        let next_usize = next as usize;
        let mut found = next_usize >= table_limit || self.table[next_usize].s_id != none_id;
        while found {
            let nxt = next + 1;
            let idx = nxt as usize;
            if idx >= table_limit || self.table[idx].s_id != none_id {
                next = nxt;
                found = idx < table_limit;
            } else {
                break;
            }
        }
        self.next_free = next;
        
        Some(id)
    }

    /// Free a dynamic privilege slot
    pub fn free_dynamic(&mut self, id: u16) {
        let static_privs = NR_STATIC_PRIV_IDS;
        let sysprocs = NR_SYS_PROCS;
        let id_usize = id as usize;
        let in_dynamic_range = id_usize >= static_privs && id_usize < sysprocs;
        if in_dynamic_range {
            self.table[id_usize] = Privilege::default();
            if id < self.next_free {
                self.next_free = id;
            }
        }
    }

    /// Check if a privilege ID is static (predefined)
    pub fn is_static(id: u16) -> bool {
        let static_privs = NR_STATIC_PRIV_IDS;
        (id as usize) < static_privs
    }

    /// Get the privilege ID for a process number
    pub fn nr_to_id(nr: i16) -> u16 {
        nr as u16
    }

    /// Check if source process can send to destination process
    pub fn check_ipc(&self, src_id: u16, dst_id: u16) -> bool {
        if let Some(dst_pr) = self.get(dst_id) {
            dst_pr.may_send_to(src_id)
        } else {
            false
        }
    }
}

/// Initialize the privilege system
pub fn init() {
    let mut table = PRIV_TABLE.lock();
    table.init_static();
    common::info!(
        "priv: privilege system initialized ({} static slots)",
        NR_STATIC_PRIV_IDS
    );
}

/// Get the global privilege table
pub fn table() -> &'static Mutex<PrivilegeTable> {
    &PRIV_TABLE
}

/// Run `f` with a reference to the privilege for `id`, holding the table lock
/// only for the duration of the call.
pub fn get_priv<R>(id: u16, f: impl FnOnce(&Privilege) -> R) -> Option<R> {
    let table = PRIV_TABLE.lock();
    table.get(id).map(f)
}

/// Run `f` with a mutable reference to the privilege for `id`, holding the
/// table lock only for the duration of the call.
pub fn get_priv_mut<R>(id: u16, f: impl FnOnce(&mut Privilege) -> R) -> Option<R> {
    let mut table = PRIV_TABLE.lock();
    table.get_mut(id).map(f)
}

/// Check if source can send IPC to destination
pub fn may_send_to(src_id: u16, dst_id: u16) -> bool {
    PRIV_TABLE.lock().check_ipc(src_id, dst_id)
}

/// Check if a process can make a kernel call
pub fn may_kcall(priv_id: u16, call_nr: u32) -> bool {
    match get_priv(priv_id, |pr| pr.may_kcall(call_nr)) {
        Some(result) => result,
        None => false,
    }
}
