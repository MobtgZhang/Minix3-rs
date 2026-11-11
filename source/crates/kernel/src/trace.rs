//! Kernel tracing infrastructure.
//!
//! Provides a ring buffer for kernel tracing with:
//! - Configurable buffer size
//! - Multiple trace event types
//! - Timestamp capture
//! - Event filtering
//! - Dump to serial/console
//! - Performance metrics
//! - CPU-local tracing



use spin::Mutex;

/// Maximum number of trace entries
const TRACE_BUFFER_SIZE: usize = 4096;

/// Maximum length of a trace message
const TRACE_MSG_LEN: usize = 32;

/// Maximum number of filter rules
const MAX_FILTERS: usize = 16;

/// Trace event types
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum TraceEvent {
    None = 0,
    FunctionEntry = 1,
    FunctionExit = 2,
    SyscallEnter = 3,
    SyscallExit = 4,
    Interrupt = 5,
    Schedule = 6,
    ProcessCreate = 7,
    ProcessExit = 8,
    MemoryAlloc = 9,
    MemoryFree = 10,
    LockAcquire = 11,
    LockRelease = 12,
    // New event types
    PageFault = 13,
    VmMap = 14,
    VmUnmap = 15,
    VmProtect = 16,
    FileOpen = 17,
    FileClose = 18,
    FileRead = 19,
    FileWrite = 20,
    NetworkRx = 21,
    NetworkTx = 22,
    DmaAlloc = 23,
    DmaFree = 24,
    SpinlockAcquire = 25,
    SpinlockRelease = 26,
    MutexAcquire = 27,
    MutexRelease = 28,
    Custom = 100,
}

impl TraceEvent {
    pub fn name(&self) -> &'static str {
        match self {
            TraceEvent::None => "NONE",
            TraceEvent::FunctionEntry => "ENTRY",
            TraceEvent::FunctionExit => "EXIT",
            TraceEvent::SyscallEnter => "SYSCALL_IN",
            TraceEvent::SyscallExit => "SYSCALL_OUT",
            TraceEvent::Interrupt => "INTERRUPT",
            TraceEvent::Schedule => "SCHEDULE",
            TraceEvent::ProcessCreate => "PROC_CREATE",
            TraceEvent::ProcessExit => "PROC_EXIT",
            TraceEvent::MemoryAlloc => "MEM_ALLOC",
            TraceEvent::MemoryFree => "MEM_FREE",
            TraceEvent::LockAcquire => "LOCK_ACQ",
            TraceEvent::LockRelease => "LOCK_REL",
            TraceEvent::PageFault => "PAGE_FAULT",
            TraceEvent::VmMap => "VM_MAP",
            TraceEvent::VmUnmap => "VM_UNMAP",
            TraceEvent::VmProtect => "VM_PROTECT",
            TraceEvent::FileOpen => "FILE_OPEN",
            TraceEvent::FileClose => "FILE_CLOSE",
            TraceEvent::FileRead => "FILE_READ",
            TraceEvent::FileWrite => "FILE_WRITE",
            TraceEvent::NetworkRx => "NETWORK_RX",
            TraceEvent::NetworkTx => "NETWORK_TX",
            TraceEvent::DmaAlloc => "DMA_ALLOC",
            TraceEvent::DmaFree => "DMA_FREE",
            TraceEvent::SpinlockAcquire => "SPINLOCK+",
            TraceEvent::SpinlockRelease => "SPINLOCK-",
            TraceEvent::MutexAcquire => "MUTEX+",
            TraceEvent::MutexRelease => "MUTEX-",
            TraceEvent::Custom => "CUSTOM",
        }
    }
    
    /// Get event category
    pub fn category(&self) -> &'static str {
        match self {
            TraceEvent::None => "NONE",
            TraceEvent::FunctionEntry | TraceEvent::FunctionExit => "FUNC",
            TraceEvent::SyscallEnter | TraceEvent::SyscallExit => "SYSCALL",
            TraceEvent::Interrupt => "IRQ",
            TraceEvent::Schedule => "SCHED",
            TraceEvent::ProcessCreate | TraceEvent::ProcessExit => "PROC",
            TraceEvent::MemoryAlloc | TraceEvent::MemoryFree => "MEM",
            TraceEvent::LockAcquire | TraceEvent::LockRelease |
            TraceEvent::SpinlockAcquire | TraceEvent::SpinlockRelease |
            TraceEvent::MutexAcquire | TraceEvent::MutexRelease => "SYNC",
            TraceEvent::PageFault | TraceEvent::VmMap | TraceEvent::VmUnmap | TraceEvent::VmProtect => "VM",
            TraceEvent::FileOpen | TraceEvent::FileClose | TraceEvent::FileRead | TraceEvent::FileWrite => "FS",
            TraceEvent::NetworkRx | TraceEvent::NetworkTx => "NET",
            TraceEvent::DmaAlloc | TraceEvent::DmaFree => "DMA",
            TraceEvent::Custom => "CUSTOM",
        }
    }
    
    /// Check if this is a begin event
    pub fn is_begin(&self) -> bool {
        matches!(self, 
            TraceEvent::FunctionEntry | TraceEvent::SyscallEnter | 
            TraceEvent::LockAcquire | TraceEvent::SpinlockAcquire | 
            TraceEvent::MutexAcquire | TraceEvent::ProcessCreate |
            TraceEvent::MemoryAlloc | TraceEvent::VmMap)
    }
    
    /// Check if this is an end event
    pub fn is_end(&self) -> bool {
        matches!(self, 
            TraceEvent::FunctionExit | TraceEvent::SyscallExit | 
            TraceEvent::LockRelease | TraceEvent::SpinlockRelease | 
            TraceEvent::MutexRelease | TraceEvent::ProcessExit |
            TraceEvent::MemoryFree | TraceEvent::VmUnmap)
    }
}

/// A single trace entry
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct TraceEntry {
    pub timestamp: u64,
    pub event: u8,
    pub cpu: u8,
    pub pid: u16,
    pub data1: u32,
    pub data2: u32,
    pub message: [u8; TRACE_MSG_LEN],
}

impl TraceEntry {
    pub const fn zeroed() -> Self {
        Self {
            timestamp: 0,
            event: 0,
            cpu: 0,
            pid: 0,
            data1: 0,
            data2: 0,
            message: [0u8; TRACE_MSG_LEN],
        }
    }
}

/// Trace filter configuration
#[derive(Debug, Clone, Copy)]
pub struct TraceFilter {
    pub event_mask: u32,
    pub pid_filter: u16,
    pub cpu_filter: u8,
    pub enabled: bool,
}

impl TraceFilter {
    /// Constant counterpart of `Default::default()` for use in const fns.
    pub const DEFAULT: Self = Self {
        event_mask: 0xFFFFFFFF, // All events
        pid_filter: 0,          // All PIDs
        cpu_filter: 0xFF,       // All CPUs
        enabled: true,
    };
}

impl Default for TraceFilter {
    fn default() -> Self {
        Self {
            event_mask: 0xFFFFFFFF, // All events
            pid_filter: 0, // All PIDs
            cpu_filter: 0xFF, // All CPUs
            enabled: true,
        }
    }
}

/// Global trace state
static TRACE_STATE: Mutex<TraceState> = Mutex::new(TraceState::new());

struct TraceState {
    enabled: bool,
    buffer: [TraceEntry; TRACE_BUFFER_SIZE],
    index: usize,
    dropped: u32,
    filters: [TraceFilter; MAX_FILTERS],
    num_filters: usize,
}

impl TraceState {
    pub const fn new() -> Self {
        Self {
            enabled: false,
            buffer: [TraceEntry::zeroed(); TRACE_BUFFER_SIZE],
            index: 0,
            dropped: 0,
            filters: [TraceFilter::DEFAULT; MAX_FILTERS],
            num_filters: 0,
        }
    }

    pub fn write(&mut self, event: TraceEvent, pid: u16, data1: u32, data2: u32, msg: &[u8]) {
        if !self.enabled {
            return;
        }

        // Check filters
        if !self.passes_filters(event, pid) {
            return;
        }

        let entry = &mut self.buffer[self.index];
        entry.timestamp = arch::read_timestamp();
        entry.event = event as u8;
        entry.cpu = 0;
        entry.pid = pid;
        entry.data1 = data1;
        entry.data2 = data2;

        let len = msg.len().min(TRACE_MSG_LEN - 1);
        entry.message[..len].copy_from_slice(&msg[..len]);
        entry.message[len] = 0;

        self.index = (self.index + 1) % TRACE_BUFFER_SIZE;
    }

    fn passes_filters(&self, event: TraceEvent, pid: u16) -> bool {
        // Check if any filter matches
        for i in 0..self.num_filters {
            let f = &self.filters[i];
            if !f.enabled {
                continue;
            }

            // Event mask check
            let event_bit = 1u32 << (event as u8 as u32);
            if f.event_mask & event_bit == 0 {
                return false;
            }

            // PID filter check
            if f.pid_filter != 0 && f.pid_filter != pid {
                return false;
            }
        }
        true
    }
}

/// Initialize tracing
pub fn init() {
    let mut state = TRACE_STATE.lock();
    state.enabled = true;
    common::info!("Kernel tracing initialized");
}

/// Enable tracing
pub fn enable() {
    TRACE_STATE.lock().enabled = true;
    common::info!("Tracing enabled");
}

/// Disable tracing
pub fn disable() {
    let mut state = TRACE_STATE.lock();
    state.enabled = false;
    common::info!("Tracing disabled");
}

/// Check if tracing is enabled
pub fn is_enabled() -> bool {
    TRACE_STATE.lock().enabled
}

/// Get tracing statistics
pub fn get_stats() -> (usize, u32, u32) {
    let state = TRACE_STATE.lock();
    let used = state.index.min(TRACE_BUFFER_SIZE);
    (used, state.dropped, TRACE_BUFFER_SIZE as u32)
}

/// Add a filter
pub fn add_filter(event_mask: u32, pid_filter: u16) -> bool {
    let mut state = TRACE_STATE.lock();
    if state.num_filters >= MAX_FILTERS {
        return false;
    }
    let idx = state.num_filters;
    state.filters[idx] = TraceFilter {
        event_mask,
        pid_filter,
        cpu_filter: 0xFF,
        enabled: true,
    };
    state.num_filters += 1;
    true
}

/// Clear all filters
pub fn clear_filters() {
    let mut state = TRACE_STATE.lock();
    state.num_filters = 0;
}

/// Set global event mask filter
pub fn set_event_mask(mask: u32) {
    let mut state = TRACE_STATE.lock();
    if state.num_filters > 0 {
        state.filters[0].event_mask = mask;
    }
}

/// Record a trace event
#[inline]
pub fn trace_event(event: TraceEvent, data1: u32, data2: u32, msg: &[u8]) {
    let mut state = TRACE_STATE.lock();
    state.write(event, 0, data1, data2, msg);
}

/// Trace with PID
#[inline]
pub fn trace_event_pid(event: TraceEvent, pid: u16, data1: u32, data2: u32, msg: &[u8]) {
    let mut state = TRACE_STATE.lock();
    state.write(event, pid, data1, data2, msg);
}

/// Trace a function entry
#[inline]
pub fn trace_enter(function: &[u8]) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::FunctionEntry, 0, 0, 0, function);
}

/// Trace a function exit
#[inline]
pub fn trace_exit(function: &[u8]) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::FunctionExit, 0, 0, 0, function);
}

/// Trace a syscall entry
#[inline]
pub fn trace_syscall_enter(syscall_nr: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::SyscallEnter, 0, syscall_nr, 0, b"syscall");
}

/// Trace a syscall exit
#[inline]
pub fn trace_syscall_exit(syscall_nr: u32, result: i32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::SyscallExit, 0, syscall_nr, result as u32, b"syscall");
}

/// Trace an interrupt
#[inline]
pub fn trace_interrupt(irq: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::Interrupt, 0, irq, 0, b"interrupt");
}

/// Trace scheduling
#[inline]
pub fn trace_schedule(prev_pid: u32, next_pid: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::Schedule, 0, prev_pid, next_pid, b"schedule");
}

/// Trace process creation
#[inline]
pub fn trace_process_create(pid: u32, parent_pid: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::ProcessCreate, 0, pid, parent_pid, b"fork");
}

/// Trace process exit
#[inline]
pub fn trace_process_exit(pid: u32, exit_code: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::ProcessExit, 0, pid, exit_code, b"exit");
}

/// Trace memory allocation
#[inline]
pub fn trace_memory_alloc(addr: u32, size: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::MemoryAlloc, 0, addr, size, b"alloc");
}

/// Trace memory free
#[inline]
pub fn trace_memory_free(addr: u32, size: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::MemoryFree, 0, addr, size, b"free");
}

/// Trace lock acquire
#[inline]
pub fn trace_lock_acquire(lock_id: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::LockAcquire, 0, lock_id, 0, b"lock");
}

/// Trace lock release
#[inline]
pub fn trace_lock_release(lock_id: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::LockRelease, 0, lock_id, 0, b"unlock");
}

/// Custom trace with formatted message
#[inline]
pub fn trace_custom(event: TraceEvent, data1: u32, data2: u32, msg: &[u8]) {
    let mut state = TRACE_STATE.lock();
    state.write(event, 0, data1, data2, msg);
}

/// Trace page fault
#[inline]
pub fn trace_page_fault(addr: u32, fault_type: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::PageFault, 0, addr, fault_type, b"pagefault");
}

/// Trace VM map
#[inline]
pub fn trace_vm_map(addr: u32, size: u32, _prot: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::VmMap, 0, addr, size, b"vmmap");
}

/// Trace VM unmap
#[inline]
pub fn trace_vm_unmap(addr: u32, size: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::VmUnmap, 0, addr, size, b"vmmunmap");
}

/// Trace VM protect
#[inline]
pub fn trace_vm_protect(addr: u32, size: u32, _new_prot: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::VmProtect, 0, addr, size, b"vmprotect");
}

/// Trace file open
#[inline]
pub fn trace_file_open(fd: u32, inode: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::FileOpen, 0, fd, inode, b"open");
}

/// Trace file close
#[inline]
pub fn trace_file_close(fd: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::FileClose, 0, fd, 0, b"close");
}

/// Trace file read
#[inline]
pub fn trace_file_read(fd: u32, count: u32, _offset: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::FileRead, 0, fd, count, b"read");
}

/// Trace file write
#[inline]
pub fn trace_file_write(fd: u32, count: u32, _offset: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::FileWrite, 0, fd, count, b"write");
}

/// Trace network receive
#[inline]
pub fn trace_network_rx(len: u32, protocol: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::NetworkRx, 0, len, protocol, b"netrx");
}

/// Trace network transmit
#[inline]
pub fn trace_network_tx(len: u32, protocol: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::NetworkTx, 0, len, protocol, b"nettx");
}

/// Trace DMA allocation
#[inline]
pub fn trace_dma_alloc(addr: u32, size: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::DmaAlloc, 0, addr, size, b"dmaalloc");
}

/// Trace DMA free
#[inline]
pub fn trace_dma_free(addr: u32, size: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::DmaFree, 0, addr, size, b"dmatree");
}

/// Trace spinlock acquire
#[inline]
pub fn trace_spinlock_acquire(lock_id: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::SpinlockAcquire, 0, lock_id, 0, b"spinlock+");
}

/// Trace spinlock release
#[inline]
pub fn trace_spinlock_release(lock_id: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::SpinlockRelease, 0, lock_id, 0, b"spinlock-");
}

/// Trace mutex acquire
#[inline]
pub fn trace_mutex_acquire(mutex_id: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::MutexAcquire, 0, mutex_id, 0, b"mutex+");
}

/// Trace mutex release
#[inline]
pub fn trace_mutex_release(mutex_id: u32) {
    let mut state = TRACE_STATE.lock();
    state.write(TraceEvent::MutexRelease, 0, mutex_id, 0, b"mutex-");
}

/// Get trace statistics
pub fn get_trace_stats() -> TraceStats {
    let state = TRACE_STATE.lock();
    let mut event_counts = [0u32; 32];
    
    // Count events
    for entry in state.buffer.iter() {
        let idx = entry.event as usize;
        if idx < 32 {
            event_counts[idx] += 1;
        }
    }
    
    TraceStats {
        total_entries: state.index as u32,
        dropped_entries: state.dropped,
        buffer_size: TRACE_BUFFER_SIZE as u32,
        enabled: state.enabled,
        event_counts,
    }
}

/// Trace statistics
#[derive(Debug)]
pub struct TraceStats {
    pub total_entries: u32,
    pub dropped_entries: u32,
    pub buffer_size: u32,
    pub enabled: bool,
    pub event_counts: [u32; 32],
}

impl TraceStats {
    /// Get total events count
    pub fn total_events(&self) -> u32 {
        self.event_counts.iter().sum()
    }
    
    /// Get events by category
    pub fn category_count(&self, category: &str) -> u32 {
        let mut count = 0u32;
        for i in 0..32 {
            let event: TraceEvent = unsafe { core::mem::transmute(i as u8) };
            if event.category() == category {
                count += self.event_counts[i];
            }
        }
        count
    }
    
    /// Format stats as string
    pub fn format(&self) {
        common::info!("========== TRACE STATS ==========");
        common::info!("Total entries: {}", self.total_events());
        common::info!("Dropped: {}", self.dropped_entries);
        common::info!("Buffer size: {}", self.buffer_size);
        common::info!("Enabled: {}", self.enabled);
        common::info!("===============================");
        common::info!("Events by type:");
        for i in 1..32 {
            if self.event_counts[i] > 0 {
                common::info!("  Event[{}]: {}", i, self.event_counts[i]);
            }
        }
        common::info!("===============================");
    }
}

/// Dump trace buffer to output
pub fn dump_trace() {
    let state = TRACE_STATE.lock();

    common::info!("========== KERNEL TRACE DUMP ==========");
    common::info!("Buffer size: {} entries", TRACE_BUFFER_SIZE);
    common::info!("Dropped entries: {}", state.dropped);

    // Print entries in order
    let mut count = 0;
    let start = if state.index >= TRACE_BUFFER_SIZE {
        0
    } else {
        0
    };

    for i in 0..TRACE_BUFFER_SIZE.min(state.index + 1) {
        let idx = (start + i) % TRACE_BUFFER_SIZE;
        let entry = &state.buffer[idx];

        if entry.event == 0 && entry.timestamp == 0 {
            continue;
        }

        let event = match entry.event {
            0 => "----",
            1 => "ENTRY",
            2 => "EXIT ",
            3 => "SC_IN",
            4 => "SC_OUT",
            5 => "IRQ  ",
            6 => "SCHED",
            7 => "FORK ",
            8 => "EXIT ",
            9 => "ALLOC",
            10 => "FREE ",
            11 => "LOCK+",
            12 => "LOCK-",
            _ => "???? ",
        };

        common::info!("[{:016x}] {} PID={:4} D1=0x{:08x} D2=0x{:08x}",
            entry.timestamp,
            event,
            entry.pid,
            entry.data1,
            entry.data2,
        );

        count += 1;
    }

    common::info!("Total entries: {}", count);
    common::info!("=========================================");
}

/// Get trace buffer for external access.
///
/// The trace lock must remain held while the caller reads the buffer, so the
/// guard is intentionally leaked (the static lives for the whole kernel run).
pub fn get_buffer() -> &'static [TraceEntry; TRACE_BUFFER_SIZE] {
    let guard = TRACE_STATE.lock();
    let buffer: &'static [TraceEntry; TRACE_BUFFER_SIZE] =
        unsafe { &*(&guard.buffer as *const _) };
    core::mem::forget(guard);
    buffer
}

/// Reset trace buffer
pub fn reset() {
    let mut state = TRACE_STATE.lock();
    state.buffer = [TraceEntry::zeroed(); TRACE_BUFFER_SIZE];
    state.index = 0;
    state.dropped = 0;
    common::info!("Trace buffer reset");
}

/// Macro for easy tracing
#[macro_export]
macro_rules! trace_log {
    ($($arg:tt)*) => {
        $crate::trace::trace_event(
            $crate::trace::TraceEvent::Custom,
            0, 0,
            &format_args!($($arg)*).to_string().as_bytes()
        );
    };
}
