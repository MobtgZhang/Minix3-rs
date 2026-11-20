//! Process control block.
//!
//! Contains the state for each process including registers, scheduling info,
//! signal handling, and memory management.



use arch::context::Context;
use common::Endpoint;

use crate::vmrequest::VmRequestType;

/// Process state
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Currently running on CPU
    Running,
    /// Ready to be scheduled
    Ready,
    /// Blocked on IPC receive
    ReceiveBlocked,
    /// Blocked on IPC send
    SendBlocked,
    /// Blocked waiting for a child to exit
    WaitChild,
    /// Blocked until the scheduler tick reaches the deadline
    Sleeping(u64),
    /// Stopped (by signal)
    Stopped,
    /// Dead (exited, waiting for wait)
    Dead,
}

/// Total number of process slots
pub const fn slots() -> usize {
    common::consts::NR_PROCS
}

/// Kernel stack size
pub const KSTACK_SIZE: usize = 16 * 1024;

/// Allocate a zeroed kernel stack. The stack is heap-backed rather than an
/// inline array in `Process`, so copying a `Process` (e.g. on fork) does not
/// copy a full 16 KiB stack and overflow the kernel stack itself.
pub fn alloc_kstack() -> Option<usize> {
    let layout = match core::alloc::Layout::from_size_align(KSTACK_SIZE, 16) {
        Ok(l) => l,
        Err(_) => return None,
    };
    let p = unsafe { alloc::alloc::alloc_zeroed(layout) };
    if p.is_null() {
        None
    } else {
        Some(p as usize)
    }
}

/// Release a kernel stack previously returned by `alloc_kstack`.
pub fn free_kstack(p: usize) {
    if p == 0 {
        return;
    }
    let layout = match core::alloc::Layout::from_size_align(KSTACK_SIZE, 16) {
        Ok(l) => l,
        Err(_) => return,
    };
    unsafe { alloc::alloc::dealloc(p as *mut u8, layout) };
}

/// Process control block
#[derive(Copy, Clone)]
pub struct Process {
    /// Process endpoint (unique identifier)
    pub endpoint: Endpoint,
    /// Current state
    pub state: State,
    /// CPU register context
    pub context: Context,
    /// Process name (for debugging)
    pub name: [u8; 32],
    pub name_len: u8,
    /// Scheduling priority (0=highest, 255=lowest)
    pub priority: u8,
    /// Time quantum for round-robin
    pub quantum: u8,
    /// Total clock ticks consumed
    pub ticks_used: u32,
    /// Privilege level (0=kernel, 3=user)
    pub priv_level: u8,
    /// Kernel stack top address
    pub kstack_top: u64,
    /// Page table root physical address
    pub cr3: u64,
    /// Parent endpoint
    pub parent: Endpoint,
    /// Parent slot index
    pub parent_idx: u16,
    /// This process's slot index
    pub slot: u16,
    /// Pending signals (bitmask)
    pub pending_signals: u32,
    /// Blocked signals (sigprocmask)
    pub signal_mask: u32,
    /// Remaining scheduler slices
    pub slices_left: u8,
    /// CPU time accounting (rusage)
    pub accounting: u32,
    /// Kernel stack base address (heap-backed; 0 means unallocated)
    pub kstack: usize,
    /// CPU affinity bitmask (which CPUs the process can run on)
    /// Bit i set means the process can run on CPU i
    pub cpu_affinity: u32,
    /// Current CPU the process is running on (or last ran on)
    pub current_cpu: u32,
    /// Virtual runtime for CFS scheduling (in nanoseconds)
    /// Lower values mean the process has received less CPU time
    pub vruntime: u64,
    /// Weight for CFS (affects how fast vruntime grows)
    /// Default weight is 1024 (nice 0)
    pub weight: u32,
    /// Process Group ID
    pub pgid: u32,
    /// Session ID
    pub sid: u32,
    /// Controlling terminal
    pub ctty: u32,
    /// Real group ID
    pub rgid: u32,
    /// Effective group ID
    pub egid: u32,
    /// Supplementary group IDs
    pub sup_gids: [u32; 32],
    pub n_sup_gids: u8,
    /// Real user ID
    pub ruid: u32,
    /// Effective user ID
    pub euid: u32,
    /// Saved user ID
    pub suid: u32,
    /// Signal handler stack (for sigaltstack)
    pub sigstack_base: usize,
    pub sigstack_size: usize,
    pub sigstack_flags: u32,
    /// Pending real-time signals (queued)
    pub rt_pending: [u64; 4], // 256 bits for RT signals 32-63
    /// Signal queue (for real-time signals)
    pub sig_queue_head: usize,
    pub sig_queue_tail: usize,
    /// Flag: using alternate signal stack
    pub on_altstack: bool,

    // =========================================================================
    // VMREQUEST fields - for handling page faults during kernel operations
    // =========================================================================
    /// VMREQUEST type (if process is waiting for VM)
    pub vmrequest_type: VmRequestType,
    /// Linear address for VMREQUEST
    pub vmrequest_addr: usize,
    /// Length for VMREQUEST
    pub vmrequest_len: usize,
    /// VMREQUEST write flag
    pub vmrequest_write: bool,

    // =========================================================================
    // Resource usage statistics
    // =========================================================================
    /// User CPU time used (in ticks)
    pub utime: u64,
    /// System CPU time used (in ticks)
    pub stime: u64,
    /// CPU time limit (in seconds, 0 = no limit)
    pub cputime_limit: u64,
    /// OOM score adjustment (-1000 to 1000)
    pub oom_score_adj: i32,
    /// I/O bytes read (rchar)
    pub io_rchar: u64,
    /// I/O bytes written (wchar)
    pub io_wchar: u64,
    /// I/O read syscalls
    pub io_syscr: u64,
    /// I/O write syscalls
    pub io_syscw: u64,
    /// Maximum resident set size (pages)
    pub max_rss: u64,
    /// Number of minor page faults
    pub minflt: u64,
    /// Number of major page faults
    pub majflt: u64,
    /// Total locked memory in bytes
    pub locked_bytes: usize,
    /// Locked pages bitmask (tracks which pages are locked)
    /// Each bit represents a 4KB page, supports up to 4096 * 64 = 256KB
    /// For larger locks, use the byte count as reference
    pub locked_pages_bitmap: [u64; 16],
}

impl Process {
    /// Create the idle process
    pub const fn new_idle() -> Self {
        Self {
            endpoint: Endpoint::new(0xFFFF_FFFE),
            state: State::Running,
            context: Context::empty(),
            name: *b"idle\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            name_len: 4,
            priority: 255, // lowest priority
            quantum: 0,
            ticks_used: 0,
            priv_level: 0,
            kstack_top: 0,
            cr3: 0,
            parent: Endpoint::new(0xFFFF_FFFE),
            parent_idx: 0,
            slot: 0,
            pending_signals: 0,
            signal_mask: 0,
            slices_left: 0,
            accounting: 0,
            kstack: 0,
            cpu_affinity: 0xFFFFFFFF, // Can run on any CPU
            current_cpu: 0,
            vruntime: 0,
            weight: 1024, // nice 0 weight
            pgid: 0,      // Process group ID
            sid: 0,       // Session ID
            ctty: 0,      // Controlling terminal
            rgid: 0,      // Real group ID
            egid: 0,      // Effective group ID
            sup_gids: [0; 32],
            n_sup_gids: 0,
            ruid: 0,
            euid: 0,
            suid: 0,
            sigstack_base: 0,
            sigstack_size: 0,
            sigstack_flags: 0,
            rt_pending: [0; 4],
            sig_queue_head: 0,
            sig_queue_tail: 0,
            on_altstack: false,
            vmrequest_type: VmRequestType::None,
            vmrequest_addr: 0,
            vmrequest_len: 0,
            vmrequest_write: false,
            // Resource statistics
            utime: 0,
            stime: 0,
            cputime_limit: 0,
            oom_score_adj: 0,
            io_rchar: 0,
            io_wchar: 0,
            io_syscr: 0,
            io_syscw: 0,
            max_rss: 0,
            minflt: 0,
            majflt: 0,
            locked_bytes: 0,
            locked_pages_bitmap: [0; 16],
        }
    }

    /// Create a kernel system process
    pub const fn new_kernel(endpoint: Endpoint, name: &'static str) -> Self {
        let mut n = [0u8; 32];
        let bytes = name.as_bytes();
        let mut i = 0;
        while i < bytes.len() && i < 31 {
            n[i] = bytes[i];
            i += 1;
        }
        n[i] = 0;
        Self {
            endpoint,
            state: State::Ready,
            context: Context::empty(),
            name: n,
            name_len: i as u8,
            priority: 20,
            quantum: 5,
            ticks_used: 0,
            priv_level: 0,
            kstack_top: 0,
            cr3: 0,
            parent: Endpoint::new(endpoint.raw()),
            parent_idx: 1,
            slot: 1,
            pending_signals: 0,
            signal_mask: 0,
            slices_left: 5,
            accounting: 0,
            kstack: 0,
            cpu_affinity: 0xFFFFFFFF, // Can run on any CPU
            current_cpu: 0,
            vruntime: 0,
            weight: 1024,
            pgid: 1,      // Process group ID (kernel process in its own group)
            sid: 0,       // Session ID
            ctty: 0,      // Controlling terminal
            rgid: 0,      // Real group ID
            egid: 0,      // Effective group ID
            sup_gids: [0; 32],
            n_sup_gids: 0,
            ruid: 0,
            euid: 0,
            suid: 0,
            sigstack_base: 0,
            sigstack_size: 0,
            sigstack_flags: 0,
            rt_pending: [0; 4],
            sig_queue_head: 0,
            sig_queue_tail: 0,
            on_altstack: false,
            vmrequest_type: VmRequestType::None,
            vmrequest_addr: 0,
            vmrequest_len: 0,
            vmrequest_write: false,
            // Resource statistics
            utime: 0,
            stime: 0,
            cputime_limit: 0,
            oom_score_adj: 0,
            io_rchar: 0,
            io_wchar: 0,
            io_syscr: 0,
            io_syscw: 0,
            max_rss: 0,
            minflt: 0,
            majflt: 0,
            locked_bytes: 0,
            locked_pages_bitmap: [0; 16],
        }
    }

    /// Create a new user process
    pub fn new_user(slot: usize, endpoint: Endpoint, parent: Endpoint, name: &[u8]) -> Self {
        let mut n = [0u8; 32];
        let len = name.len().min(31);
        n[..len].copy_from_slice(&name[..len]);
        let kstack = alloc_kstack().unwrap_or(0);
        
        Self {
            endpoint,
            state: State::Ready,
            context: Context::empty(),
            name: n,
            name_len: len as u8,
            priority: 20,
            quantum: 5,
            ticks_used: 0,
            priv_level: 3,
            kstack_top: 0,
            cr3: 0,
            parent,
            parent_idx: 0, // filled by caller
            slot: slot as u16,
            pending_signals: 0,
            signal_mask: 0,
            slices_left: 5,
            accounting: 0,
            kstack,
            cpu_affinity: 0xFFFFFFFF, // Can run on any CPU by default
            current_cpu: 0,
            vruntime: 0,
            weight: 1024, // nice 0 weight
            pgid: slot as u32, // Default to own PID
            sid: 0,       // Session ID
            ctty: 0,      // Controlling terminal
            rgid: 0,      // Real group ID (inherited from parent)
            egid: 0,      // Effective group ID
            sup_gids: [0; 32],
            n_sup_gids: 0,
            ruid: slot as u32,
            euid: slot as u32,
            suid: slot as u32,
            sigstack_base: 0,
            sigstack_size: 0,
            sigstack_flags: 0,
            rt_pending: [0; 4],
            sig_queue_head: 0,
            sig_queue_tail: 0,
            on_altstack: false,
            vmrequest_type: VmRequestType::None,
            vmrequest_addr: 0,
            vmrequest_len: 0,
            vmrequest_write: false,
            // Resource statistics
            utime: 0,
            stime: 0,
            cputime_limit: 0,
            oom_score_adj: 0,
            io_rchar: 0,
            io_wchar: 0,
            io_syscr: 0,
            io_syscw: 0,
            max_rss: 0,
            minflt: 0,
            majflt: 0,
            locked_bytes: 0,
            locked_pages_bitmap: [0; 16],
        }
    }

    /// Check if process has pending signals
    pub fn has_pending_signal(&self) -> bool {
        (self.pending_signals & !self.signal_mask) != 0
    }

    /// Get the next pending signal
    pub fn get_next_signal(&self) -> Option<u8> {
        let pending = self.pending_signals & !self.signal_mask;
        if pending == 0 {
            return None;
        }
        // Find least significant set bit
        let mut sig = 1;
        let mut mask = 1u32;
        while sig <= 31 {
            if pending & mask != 0 {
                return Some(sig);
            }
            sig += 1;
            mask <<= 1;
        }
        None
    }

    /// Clear a pending signal
    pub fn clear_signal(&mut self, sig: u8) {
        if sig > 0 && sig <= 31 {
            self.pending_signals &= !(1 << (sig - 1));
        }
    }

    /// Set the signal mask
    pub fn set_signal_mask(&mut self, mask: u32) {
        self.signal_mask = mask;
    }

    /// Get the signal mask
    pub fn get_signal_mask(&self) -> u32 {
        self.signal_mask
    }

    /// Set process nice value (affects weight)
    /// nice ranges from -20 (high priority) to 19 (low priority)
    /// weight is calculated based on nice value
    pub fn set_nice(&mut self, nice: i32) {
        // Clamp nice to [-20, 19]
        let nice = nice.clamp(-20, 19);
        // Linux CFS weight calculation: weight = 1024 * 1.25^(-nice)
        // Approximation using lookup table
        static WEIGHT_TABLE: [u32; 40] = [
            88761, 71755, 56483, 46273, 36291,  // -20 to -16
            29154, 23254, 18705, 14949, 11916,  // -15 to -11
            9548, 7620, 6100, 4904, 3906,       // -10 to -6
            3121, 2501, 1991, 1586, 1277,       // -5 to -1
            1024, 820, 655, 526, 423,           // 0 to 4
            335, 272, 215, 172, 137,           // 5 to 9
            110, 87, 70, 56, 45,               // 10 to 14
            36, 29, 23, 18, 15,               // 15 to 19
        ];
        let idx = (nice + 20) as usize;
        self.weight = WEIGHT_TABLE[idx];
        common::info!("proc: set nice={} weight={}", nice, self.weight);
    }

    /// Get nice value from weight
    pub fn get_nice(&self) -> i32 {
        static WEIGHT_TABLE: [u32; 40] = [
            88761, 71755, 56483, 46273, 36291,
            29154, 23254, 18705, 14949, 11916,
            9548, 7620, 6100, 4904, 3906,
            3121, 2501, 1991, 1586, 1277,
            1024, 820, 655, 526, 423,
            335, 272, 215, 172, 137,
            110, 87, 70, 56, 45,
            36, 29, 23, 18, 15,
        ];
        // Find closest weight
        let mut nice = 0i32;
        let mut min_diff = u32::MAX;
        for (i, w) in WEIGHT_TABLE.iter().enumerate() {
            let diff = if *w > self.weight {
                *w - self.weight
            } else {
                self.weight - *w
            };
            if diff < min_diff {
                min_diff = diff;
                nice = i as i32 - 20;
            }
        }
        nice
    }

    /// Calculate delta_vruntime based on actual time and weight
    /// delta_vruntime = delta_exec * (1024 / weight)
    /// Where 1024 is the weight for nice 0
    pub fn calc_vruntime_delta(&self, delta_exec: u64) -> u64 {
        // Scale delta_exec by weight ratio
        // Higher weight = lower delta_vruntime = more CPU time
        (delta_exec * 1024) / (self.weight.max(1) as u64)
    }

    /// Add to vruntime
    pub fn add_vruntime(&mut self, delta: u64) {
        self.vruntime = self.vruntime.saturating_add(delta);
    }

    /// Set vruntime directly (used when placing process in CFS tree)
    pub fn set_vruntime(&mut self, vruntime: u64) {
        self.vruntime = vruntime;
    }

    // ========================================================================
    // Signal-related methods
    // ========================================================================

    /// Add a real-time signal to the queue
    pub fn queue_rt_signal(&mut self, sig: u8, _info: u64) -> bool {
        if sig < 32 || sig > 63 {
            return false; // Not a real-time signal
        }
        let idx = ((sig - 32) / 64) as usize;
        let bit = (sig - 32) % 64;
        self.rt_pending[idx] |= 1u64 << bit;
        // In a full implementation, we would store siginfo_t somewhere
        common::info!("proc: queued RT signal {} for slot {}", sig, self.slot);
        true
    }

    /// Check if real-time signal is pending
    pub fn has_rt_pending(&self, sig: u8) -> bool {
        if sig < 32 || sig > 63 {
            return false;
        }
        let idx = ((sig - 32) / 64) as usize;
        let bit = (sig - 32) % 64;
        (self.rt_pending[idx] & (1u64 << bit)) != 0
    }

    /// Clear a real-time signal
    pub fn clear_rt_signal(&mut self, sig: u8) {
        if sig < 32 || sig > 63 {
            return;
        }
        let idx = ((sig - 32) / 64) as usize;
        let bit = (sig - 32) % 64;
        self.rt_pending[idx] &= !(1u64 << bit);
    }

    /// Get the next pending real-time signal
    pub fn get_next_rt_signal(&self) -> Option<u8> {
        for i in 0..4 {
            let pending = self.rt_pending[i];
            if pending != 0 {
                // Find least significant bit
                for bit in 0..64 {
                    if (pending & (1u64 << bit)) != 0 {
                        return Some((32 + i * 64 + bit) as u8);
                    }
                }
            }
        }
        None
    }

    /// Set up alternate signal stack
    pub fn setup_sigaltstack(&mut self, base: usize, size: usize, flags: u32) {
        self.sigstack_base = base;
        self.sigstack_size = size;
        self.sigstack_flags = flags;
        common::info!("proc: setup sigaltstack base={:#x} size={} flags={:#x}", base, size, flags);
    }

    /// Check if current stack pointer is on alternate signal stack
    pub fn is_on_altstack(&self, sp: usize) -> bool {
        if self.sigstack_size == 0 {
            return false;
        }
        sp >= self.sigstack_base && sp < self.sigstack_base + self.sigstack_size
    }

    /// Set/clear on alternate stack flag
    pub fn set_on_altstack(&mut self, on_stack: bool) {
        self.on_altstack = on_stack;
    }

    /// Check if alternate signal stack is currently enabled
    pub fn is_sigaltstack_enabled(&self) -> bool {
        self.sigstack_size > 0 && (self.sigstack_flags & 0x1 == 0) // SS_DISABLE not set
    }

    // =========================================================================
    // VMREQUEST methods - for handling page faults during kernel operations
    // =========================================================================

    /// Check if process has a pending VMREQUEST
    pub fn has_vmrequest(&self) -> bool {
        self.vmrequest_type != VmRequestType::None
    }

    /// Set VMREQUEST for this process
    pub fn set_vmrequest(
        &mut self,
        type_: VmRequestType,
        addr: usize,
        len: usize,
        write: bool,
    ) {
        self.vmrequest_type = type_;
        self.vmrequest_addr = addr;
        self.vmrequest_len = len;
        self.vmrequest_write = write;
        common::debug!(
            "proc: VMREQUEST set for {:?} type={:?} addr={:#x}",
            self.endpoint,
            type_,
            addr
        );
    }

    /// Clear VMREQUEST for this process
    pub fn clear_vmrequest(&mut self) {
        self.vmrequest_type = VmRequestType::None;
        self.vmrequest_addr = 0;
        self.vmrequest_len = 0;
        self.vmrequest_write = false;
    }

    /// Get VMREQUEST type
    pub fn vmrequest_type(&self) -> VmRequestType {
        self.vmrequest_type
    }

    /// Get VMREQUEST address
    pub fn vmrequest_addr(&self) -> usize {
        self.vmrequest_addr
    }

    /// Get VMREQUEST length
    pub fn vmrequest_len(&self) -> usize {
        self.vmrequest_len
    }

    /// Check if VMREQUEST is a write operation
    pub fn vmrequest_is_write(&self) -> bool {
        self.vmrequest_write
    }

    // =========================================================================
    // Resource statistics methods
    // =========================================================================

    /// Add to user CPU time
    pub fn add_utime(&mut self, ticks: u64) {
        self.utime = self.utime.saturating_add(ticks);
    }

    /// Add to system CPU time
    pub fn add_stime(&mut self, ticks: u64) {
        self.stime = self.stime.saturating_add(ticks);
    }

    /// Get total CPU time (utime + stime)
    pub fn total_time(&self) -> u64 {
        self.utime + self.stime
    }

    /// Check if CPU time limit is exceeded
    pub fn check_cputime_limit(&self) -> bool {
        if self.cputime_limit == 0 {
            return false; // No limit
        }
        // Convert ticks to seconds (assuming 1 tick = 10ms = 1/100 second)
        let seconds_used = self.total_time() / 100;
        seconds_used >= self.cputime_limit
    }

    /// Set CPU time limit
    pub fn set_cputime_limit(&mut self, limit: u64) {
        self.cputime_limit = limit;
    }

    /// Get OOM score adjustment
    pub fn get_oom_score_adj(&self) -> i32 {
        self.oom_score_adj
    }

    /// Set OOM score adjustment
    pub fn set_oom_score_adj(&mut self, adj: i32) {
        // Clamp to valid range [-1000, 1000]
        self.oom_score_adj = adj.clamp(-1000, 1000);
    }

    /// Add I/O read bytes
    pub fn add_io_rchar(&mut self, bytes: u64) {
        self.io_rchar = self.io_rchar.saturating_add(bytes);
    }

    /// Add I/O write bytes
    pub fn add_io_wchar(&mut self, bytes: u64) {
        self.io_wchar = self.io_wchar.saturating_add(bytes);
    }

    /// Increment read syscall counter
    pub fn inc_io_syscr(&mut self) {
        self.io_syscr = self.io_syscr.saturating_add(1);
    }

    /// Increment write syscall counter
    pub fn inc_io_syscw(&mut self) {
        self.io_syscw = self.io_syscw.saturating_add(1);
    }

    /// Update max RSS
    pub fn update_max_rss(&mut self, pages: u64) {
        if pages > self.max_rss {
            self.max_rss = pages;
        }
    }

    /// Increment minor page fault counter
    pub fn inc_minflt(&mut self) {
        self.minflt = self.minflt.saturating_add(1);
    }

    /// Increment major page fault counter
    pub fn inc_majflt(&mut self) {
        self.majflt = self.majflt.saturating_add(1);
    }

    // ========================================================================
    // Memory locking methods (mlock/munlock)
    // ========================================================================

    /// Check if a page is locked in memory
    pub fn is_page_locked(&self, page_offset: usize) -> bool {
        if page_offset >= 64 * 16 {
            // For larger offsets, rely on byte count
            return false;
        }
        let bitmap_idx = page_offset / 64;
        let bit = page_offset % 64;
        (self.locked_pages_bitmap[bitmap_idx] & (1u64 << bit)) != 0
    }

    /// Lock a page in memory
    pub fn lock_page(&mut self, vaddr: usize) {
        // Calculate page offset from user base
        let user_base = crate::mm::pmap::user_va_range().0 as usize;
        if vaddr < user_base {
            return; // Kernel address, don't track
        }
        let page_offset = (vaddr - user_base) / 4096;
        if page_offset < 64 * 16 {
            let bitmap_idx = page_offset / 64;
            let bit = page_offset % 64;
            self.locked_pages_bitmap[bitmap_idx] |= 1u64 << bit;
            self.locked_bytes = self.locked_bytes.saturating_add(4096);
            common::debug!("proc: locked page at vaddr={:#x}", vaddr);
        }
    }

    /// Unlock a page from memory
    pub fn unlock_page(&mut self, vaddr: usize) {
        let user_base = crate::mm::pmap::user_va_range().0 as usize;
        if vaddr < user_base {
            return;
        }
        let page_offset = (vaddr - user_base) / 4096;
        if page_offset < 64 * 16 {
            let bitmap_idx = page_offset / 64;
            let bit = page_offset % 64;
            if (self.locked_pages_bitmap[bitmap_idx] & (1u64 << bit)) != 0 {
                self.locked_pages_bitmap[bitmap_idx] &= !(1u64 << bit);
                self.locked_bytes = self.locked_bytes.saturating_sub(4096);
                common::debug!("proc: unlocked page at vaddr={:#x}", vaddr);
            }
        }
    }

    /// Get total locked memory in bytes
    pub fn get_locked_bytes(&self) -> usize {
        self.locked_bytes
    }

    /// Lock all pages in a given range
    pub fn lock_pages_in_range(&mut self, start: usize, end: usize) {
        let page_size = 4096usize;
        let aligned_start = (start + page_size - 1) & !(page_size - 1);
        let mut current = aligned_start;
        while current < end {
            self.lock_page(current);
            current += page_size;
        }
    }

    /// Unlock all pages in a given range
    pub fn unlock_pages_in_range(&mut self, start: usize, end: usize) {
        let page_size = 4096usize;
        let aligned_start = (start + page_size - 1) & !(page_size - 1);
        let mut current = aligned_start;
        while current < end {
            self.unlock_page(current);
            current += page_size;
        }
    }

    /// Unlock all locked pages
    pub fn unlock_all_pages(&mut self) {
        for i in 0..16 {
            self.locked_pages_bitmap[i] = 0;
        }
        self.locked_bytes = 0;
        common::info!("proc: unlocked all pages for slot {}", self.slot);
    }
}

impl Default for Process {
    fn default() -> Self {
        Self::new_idle()
    }
}

/// Mark the currently running process as dead.
pub fn mark_current_dead() {
    let idx = crate::proc::schedule::current_idx();
    let mut table = super::procs_lock();
    if let Some(p) = &mut table[idx] {
        p.state = State::Dead;
        common::info!("proc: slot {} exited", idx);
    }
}
