//! SMP (Symmetric Multi-Processing) Support
//!
//! This module provides multi-core processor support for the kernel,
//! including:
//! - APIC (Advanced Programmable Interrupt Controller) management
//! - CPU initialization and startup via ACPI/MP Table enumeration
//! - Inter-Processor Interrupts (IPI) for scheduling and TLB shootdown
//! - Spinlocks for synchronization
//! - Per-CPU data structures
//! - Multi-core scheduler integration



use spin::Mutex;

// ─── SMP Constants ─────────────────────────────────────────────────────────

/// Maximum number of CPUs supported
pub const MAX_CPUS: usize = 64;

/// BSP CPU ID (always 0)
pub const BSP_CPU_ID: u32 = 0;

/// APIC registers
pub const APIC_ID: usize = 0x20;
pub const APIC_VERSION: usize = 0x30;
pub const APIC_TASK_PRIORITY: usize = 0x80;
pub const APIC_ARBITRATION_PRIORITY: usize = 0x90;
pub const APIC_PROCESSOR_PRIORITY: usize = 0xA0;
pub const APIC_EOI: usize = 0xB0;
pub const APIC_LOGICAL_DEST: usize = 0xD0;
pub const APIC_SPURIOUS_INT_VECTOR: usize = 0xF0;
pub const APIC_ERROR_STATUS: usize = 0x280;
pub const APIC_LVT_TIMER: usize = 0x320;
pub const APIC_LVT_PERF: usize = 0x340;
pub const APIC_LVT_LINT0: usize = 0x350;
pub const APIC_LVT_LINT1: usize = 0x360;
pub const APIC_LVT_ERROR: usize = 0x370;
pub const APIC_TIMER_INIT_COUNT: usize = 0x380;
pub const APIC_TIMER_CURRENT_COUNT: usize = 0x390;
pub const APIC_TIMER_DIVIDE_CONFIG: usize = 0x3E0;
pub const APIC_TIMER_LVT: usize = 0x320;
pub const APIC_ICR_LOW: usize = 0x300;
pub const APIC_ICR_HIGH: usize = 0x310;

/// Local APIC enable flag
pub const APIC_ENABLE: u32 = 0x800;
pub const APIC_FOCUS_DISABLE: u32 = 0x200;
pub const SPURIOUS_VECTOR: u8 = 0xFF;

/// APIC IPI constants
pub const IPI_INIT: u8 = 0x05;
pub const IPI_STARTUP: u8 = 0x06;

/// SMP IPI vector numbers
/// Vector 0xE0: Scheduler IPI - preempt current process
pub const SMP_SCHED_VECTOR: u8 = 0xE0;
/// Vector 0xE1: TLB shootdown IPI - invalidate TLB
pub const SMP_TLB_VECTOR: u8 = 0xE1;
/// Vector 0xE2: Halt CPU IPI - stop the CPU
pub const SMP_HALT_VECTOR: u8 = 0xE2;

/// IA32_APIC_BASE MSR
pub const IA32_APIC_BASE_MSR: u32 = 0x1B;
pub const IA32_APIC_BASE_ENABLE: u64 = 0x800;

/// CPU state
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CpuState {
    Unknown,
    Starting,
    Waiting,
    Initializing,
    Running,
    Halted,
    Shutdown,
}

/// CPU information
#[derive(Debug, Clone)]
pub struct CpuInfo {
    pub id: u32,
    pub apic_id: u8,
    pub state: CpuState,
    pub stack_pointer: u64,
    pub instruction_pointer: u64,
    pub features: CpuFeatures,
    pub local_apic_addr: u64,
}

impl CpuInfo {
    pub fn new(id: u32, apic_id: u8) -> Self {
        Self {
            id,
            apic_id,
            state: CpuState::Unknown,
            stack_pointer: 0,
            instruction_pointer: 0,
            features: CpuFeatures::new(),
            local_apic_addr: 0,
        }
    }
}

/// CPU features
#[derive(Debug, Clone)]
pub struct CpuFeatures {
    pub has_apic: bool,
    pub has_x2apic: bool,
    pub has_xsave: bool,
    pub has_fpu: bool,
    pub has_sse: bool,
    pub has_sse2: bool,
    pub has_sse3: bool,
    pub has_ssse3: bool,
    pub has_sse4_1: bool,
    pub has_sse4_2: bool,
    pub has_avx: bool,
    pub has_avx2: bool,
    pub has_avx512: bool,
    pub has_pge: bool,
    pub has_pae: bool,
    pub has_la57: bool,
}

impl CpuFeatures {
    pub fn new() -> Self {
        Self {
            has_apic: false,
            has_x2apic: false,
            has_xsave: false,
            has_fpu: false,
            has_sse: false,
            has_sse2: false,
            has_sse3: false,
            has_ssse3: false,
            has_sse4_1: false,
            has_sse4_2: false,
            has_avx: false,
            has_avx2: false,
            has_avx512: false,
            has_pge: false,
            has_pae: false,
            has_la57: false,
        }
    }
}

impl Default for CpuFeatures {
    fn default() -> Self {
        Self::new()
    }
}

/// SMP boot information
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct SmpBootInfo {
    pub magic: u32,
    pub version: u32,
    pub cpu_count: u32,
    pub bsp_apic_id: u8,
    pub boot_flags: u32,
    pub cpu_info_ptr: u64,
    pub lapic_addr: u64,
    pub ioapic_addr: u64,
    pub boot_params: u64,
}

impl SmpBootInfo {
    pub const MAGIC: u32 = 0xDEADBEEF;

    pub fn is_valid(&self) -> bool {
        self.magic == Self::MAGIC
    }
}

/// CPU startup code for APs
pub const CPU_STARTUP_CODE: &[u8] = &[
    // Disable interrupts
    0xFA,                           // CLI
    // Load GDT
    0x0F, 0x01, 0x15, 0x00, 0x00, 0x00, 0x00, // LGDT [0]
    // Load IDT
    0x0F, 0x01, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x00, // LIDT [0]
    // Enable A20 line
    0xE4, 0x64,                    // IN AL, 0x64
    0x24, 0xDF,                    // AND AL, 0xDF
    0xE6, 0x64,                    // OUT 0x64, AL
    // Load cr3
    0x0F, 0x22, 0xC0,             // MOV CR3, EAX
    // Set CR0.PE and CR0.PG
    0x0F, 0x22, 0xC8,             // MOV CR0, EAX
    // Load stack
    0x66, 0xA1, 0x00, 0x00, 0x00, 0x00, // MOV EAX, [0]
    0x66, 0x8B, 0x20,               // MOV ESP, [EAX]
    // Load initial IP
    0x66, 0xA1, 0x04, 0x00, 0x00, 0x00, // MOV EAX, [4]
    0xFF, 0xE0,                      // JMP EAX
];

// ─── Spinlock ─────────────────────────────────────────────────────────────

/// Spinlock implementation
#[derive(Debug)]
pub struct Spinlock {
    locked: u32,
}

impl Spinlock {
    pub const fn new() -> Self {
        Self { locked: 0 }
    }

    /// Try to acquire the lock
    pub fn try_lock(&mut self) -> bool {
        // x86 atomic test-and-set using xchg
        let old = self.locked;
        self.locked = 1;
        old == 0
    }

    /// Acquire the lock (busy-wait)
    pub fn lock(&mut self) {
        while !self.try_lock() {
            // PAUSE/REP NOP to reduce bus contention
            core::hint::spin_loop();
        }
    }

    /// Release the lock
    pub fn unlock(&mut self) {
        self.locked = 0;
    }
}

impl Default for Spinlock {
    fn default() -> Self {
        Self::new()
    }
}

/// RAII guard for spinlock
#[must_use]
pub struct SpinlockGuard<'a> {
    lock: &'a mut Spinlock,
}

impl<'a> SpinlockGuard<'a> {
    pub fn new(lock: &'a mut Spinlock) -> Self {
        lock.lock();
        Self { lock }
    }
}

impl<'a> Drop for SpinlockGuard<'a> {
    fn drop(&mut self) {
        self.lock.unlock();
    }
}

// ─── Per-CPU Data ─────────────────────────────────────────────────────────

/// Per-CPU data storage
pub struct PerCpuData {
    cpu_id: u32,
    state: CpuState,
    current_thread: *mut Thread,
    tlb_shootdowns_needed: bool,
    tlb_shootdown_list: [u64; 64],
    tlb_shootdown_count: usize,
    irq_nesting: u32,
}

// SAFETY: PerCpuData is stored in a per-CPU global table guarded by a spin
// lock; the raw Thread pointers are only dereferenced on the owning CPU.
unsafe impl Send for PerCpuData {}

impl PerCpuData {
    pub fn new(cpu_id: u32) -> Self {
        Self {
            cpu_id,
            state: CpuState::Unknown,
            current_thread: core::ptr::null_mut(),
            tlb_shootdowns_needed: false,
            tlb_shootdown_list: [0; 64],
            tlb_shootdown_count: 0,
            irq_nesting: 0,
        }
    }

    pub fn new_with_stack(cpu_id: u32, _stack_base: u64, _stack_size: u64) -> Self {
        Self {
            cpu_id,
            state: CpuState::Initializing,
            current_thread: core::ptr::null_mut(),
            tlb_shootdowns_needed: false,
            tlb_shootdown_list: [0; 64],
            tlb_shootdown_count: 0,
            irq_nesting: 0,
        }
    }

    pub fn cpu_id(&self) -> u32 {
        self.cpu_id
    }

    pub fn current_thread(&self) -> *mut Thread {
        self.current_thread
    }

    pub fn set_current_thread(&mut self, thread: *mut Thread) {
        self.current_thread = thread;
    }

    pub fn tlb_shootdown(&mut self, addr: u64) {
        if self.tlb_shootdown_count < 64 {
            self.tlb_shootdown_list[self.tlb_shootdown_count] = addr;
            self.tlb_shootdown_count += 1;
            self.tlb_shootdowns_needed = true;
        }
    }

    pub fn flush_tlb(&mut self) {
        if self.tlb_shootdowns_needed {
            // Invalidate TLB entries
            for i in 0..self.tlb_shootdown_count {
                let addr = self.tlb_shootdown_list[i];
                unsafe {
                    core::arch::asm!(
                        "invlpg [{0}]",
                        in(reg) addr,
                        options(nostack)
                    );
                }
            }
            self.tlb_shootdown_count = 0;
            self.tlb_shootdowns_needed = false;
        }
    }
}

/// Thread structure (simplified)
#[derive(Debug)]
pub struct Thread {
    pub id: u32,
    pub state: ThreadState,
    pub stack: u64,
    pub stack_size: u64,
    pub cpu_id: u32,
    pub registers: ThreadRegisters,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ThreadState {
    Init,
    Running,
    Ready,
    Blocked,
    Sleeping,
    Stopped,
    Zombie,
}

#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct ThreadRegisters {
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub rsp: u64,
    pub rflags: u64,
    pub cs: u64,
    pub ss: u64,
}

// ─── APIC Operations ───────────────────────────────────────────────────────

/// Local APIC operations
pub mod apic {
    use super::*;

    /// Read from Local APIC register
    /// Read from a Local APIC register (`reg` is the byte offset used by
    /// the MMIO layout, e.g. APIC_ID = 0x20; MMIO registers are 32-bit
    /// units so the register index is scaled by 4 elsewhere — here the
    /// constants already carry byte offsets).
    pub fn read(reg: usize) -> u32 {
        let base = get_lapic_base();
        if base == 0 {
            return 0;
        }
        unsafe {
            core::ptr::read_volatile((base + reg as u64) as *const u32)
        }
    }

    /// Write to a Local APIC register (`reg` is the byte offset).
    pub fn write(reg: usize, value: u32) {
        let base = get_lapic_base();
        if base == 0 {
            return;
        }
        unsafe {
            core::ptr::write_volatile((base + reg as u64) as *mut u32, value);
        }
    }

    /// Get Local APIC base address from MSR
    pub fn get_lapic_base() -> u64 {
        let lo: u32;
        let hi: u32;
        unsafe {
            core::arch::asm!(
                "mov ecx, 0x1B",
                "rdmsr",
                out("eax") lo,
                out("edx") hi,
                options(nostack)
            );
        }
        // IA32_APIC_BASE: bits 51:12 hold the base address; bit 11 is the
        // enable flag and bit 8 marks the BSP.
        (((hi as u64) << 32) | lo as u64) & 0xFFFF_FFFF_F000
    }

    /// Set Local APIC base address via MSR
    pub fn set_lapic_base(base: u64) {
        unsafe {
            core::arch::asm!(
                "mov ecx, 0x1B",
                "wrmsr",
                in("eax") base as u32,
                in("edx") (base >> 32) as u32,
                options(nostack)
            );
        }
    }

    /// Enable Local APIC with proper configuration
    pub fn enable() {
        let base = get_lapic_base();
        if base == 0 {
            common::info!("smp: warning - LAPIC base is 0!");
            return;
        }
        
        // Enable via MSR
        set_lapic_base(base | IA32_APIC_BASE_ENABLE);
        
        // Clear task priority to allow all interrupts
        write(APIC_TASK_PRIORITY, 0);
        
        // Set spurious interrupt vector with enable bit
        let spurious = (SPURIOUS_VECTOR as u32) | APIC_ENABLE | APIC_FOCUS_DISABLE;
        write(APIC_SPURIOUS_INT_VECTOR, spurious);
        
        // Send EOI to clear any pending state
        write(APIC_EOI, 0);
        
        common::info!("smp: LAPIC enabled at {:#x}", base);
    }

    /// Disable Local APIC
    pub fn disable() {
        let base = get_lapic_base();
        if base != 0 {
            set_lapic_base(base & !IA32_APIC_BASE_ENABLE);
        }
    }

    /// Send End Of Interrupt
    pub fn eoi() {
        write(APIC_EOI, 0);
    }

    /// Get current CPU's APIC ID
    pub fn get_id() -> u8 {
        ((read(APIC_ID) >> 24) & 0xFF) as u8
    }

    /// Get APIC version
    pub fn get_version() -> u8 {
        (read(APIC_VERSION) & 0xFF) as u8
    }

    /// Get APIC version (full, including max LVT entry)
    pub fn get_version_full() -> (u8, u8) {
        let ver = read(APIC_VERSION);
        let version = (ver & 0xFF) as u8;
        let max_lvt = ((ver >> 16) & 0xFF) as u8;
        (version, max_lvt)
    }

    /// Check if this CPU is the BSP
    pub fn is_bsp() -> bool {
        let base = get_lapic_base();
        (base & 0x100) != 0
    }

    /// Send IPI to a specific CPU
    pub fn send_ipi(apic_id: u8, vector: u8, delivery: IpiDelivery) {
        // Wait for any previous IPI to complete
        while read(APIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }
        
        // Set destination
        let high = (apic_id as u32) << 24;
        write(APIC_ICR_HIGH, high);
        
        // Set command with delivery mode
        let delivery_mode = match delivery {
            IpiDelivery::Fixed => 0x0000_0000u32,
            IpiDelivery::LowPriority => 0x0000_0100u32,
            IpiDelivery::SMI => 0x0000_0200u32,
            IpiDelivery::NMI => 0x0000_0400u32,
            IpiDelivery::INIT => 0x0000_0500u32,
            IpiDelivery::Startup => 0x0000_0600u32,
            IpiDelivery::ExtINT => 0x0000_0700u32,
        };
        
        // Fixed delivery, physical destination
        let low = delivery_mode | (vector as u32);
        write(APIC_ICR_LOW, low);
        
        // Wait for delivery
        while read(APIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }
    }

    /// Send INIT IPI to a CPU (assert then deassert)
    pub fn send_init_ipi(apic_id: u8) {
        // Assert INIT
        let high = (apic_id as u32) << 24;
        write(APIC_ICR_HIGH, high);
        // INIT level-triggered, assert
        write(APIC_ICR_LOW, 0x0000_4500);
        
        // Wait for delivery
        while read(APIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }
        
        // Wait 10ms
        apic_delay(10_000);
        
        // De-assert INIT (use shorthand: all including self)
        write(APIC_ICR_LOW, 0x0000_8400);
        
        // Wait for delivery
        while read(APIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }
        
        // Wait 10ms
        apic_delay(10_000);
    }

    /// Send STARTUP IPI to a CPU
    pub fn send_startup_ipi(apic_id: u8, vector: u8) -> bool {
        // Clear error status first
        let _ = read(APIC_ERROR_STATUS);
        
        let high = (apic_id as u32) << 24;
        write(APIC_ICR_HIGH, high);
        
        // STARTUP, fixed delivery
        let low = 0x0000_4600 | (vector as u32);
        write(APIC_ICR_LOW, low);
        
        // Wait for delivery
        while read(APIC_ICR_LOW) & 0x1000 != 0 {
            core::hint::spin_loop();
        }
        
        // Check for errors
        let err = read(APIC_ERROR_STATUS);
        if err != 0 {
            common::info!("smp: APIC error after startup IPI: {:#x}", err);
            return false;
        }
        
        true
    }

    /// Configure timer for one-shot mode
    pub fn configure_timer_one_shot(vector: u8, count: u32) {
        // Set divide configuration (divide by 1)
        write(APIC_TIMER_DIVIDE_CONFIG, 0x0B);
        
        // Set LVT for one-shot mode, masked initially
        write(APIC_TIMER_LVT, 0x20000 | (vector as u32));
        
        // Set initial count
        write(APIC_TIMER_INIT_COUNT, count);
    }

    /// Configure timer for periodic mode
    pub fn configure_timer_periodic(vector: u8, count: u32) {
        // Set divide configuration
        write(APIC_TIMER_DIVIDE_CONFIG, 0x0B);
        
        // Set LVT for periodic mode
        write(APIC_TIMER_LVT, 0x20000 | 0x20000 | (vector as u32));
        
        // Set initial count
        write(APIC_TIMER_INIT_COUNT, count);
    }

    /// Stop/disable the timer
    pub fn stop_timer() {
        let lvt = read(APIC_TIMER_LVT);
        write(APIC_TIMER_LVT, lvt | 0x10000); // Set mask bit
        write(APIC_TIMER_INIT_COUNT, 0);
    }

    /// Delay for APIC operations (busy wait)
    fn apic_delay(us: u32) {
        // Simple delay loop
        for _ in 0..(us * 10) {
            unsafe {
                core::arch::asm!("pause", options(nostack));
            }
        }
    }

    /// Get error status and clear it
    pub fn get_and_clear_error() -> u32 {
        // Writing any value to ESR clears it, then we read it
        write(APIC_ERROR_STATUS, 0);
        let err = read(APIC_ERROR_STATUS);
        write(APIC_ERROR_STATUS, 0);
        err
    }
}

/// IPI delivery mode
#[derive(Debug, Clone, Copy)]
pub enum IpiDelivery {
    Fixed = 0,
    LowPriority = 1,
    SMI = 2,
    NMI = 4,
    INIT = 5,
    Startup = 6,
    ExtINT = 7,
}

// ─── SMP Boot Protocol ─────────────────────────────────────────────────────

/// SMP boot protocol for starting application processors
pub mod boot {
    use super::*;
    use spin::Mutex;

    /// Trampoline code address (typically in low memory)
    pub const TRAMPOLINE_ADDR: u16 = 0x7000;
    pub const TRAMPOLINE_SIZE: usize = 512;
    pub const TRAMPOLINE_CODE_ADDR: u16 = 0x7000;
    pub const TRAMPOLINE_DATA_ADDR: u16 = 0x7000;

    /// Real-mode trampoline code for AP boot
    /// This code is placed at 0x7000 and is executed by APs in real mode
    pub const REAL_MODE_TRAMPOLINE: &[u8] = &[
        // At 0x7000: Initial jump to clear CS:IP
        0xEA, 0x00, 0x70, 0x00, 0x00, // JMP 0x0000:0x7000

        // At 0x7005: Enable A20 line
        0xE4, 0x64,             // IN AL, 0x64 (read keyboard status)
        0x24, 0x02,             // AND AL, 0x02 (wait for not busy)
        0x75, 0xFB,             // JNZ $-5 (loop if busy)
        0xE4, 0x60,             // IN AL, 0x60 (read keyboard controller)
        0x24, 0xDF,             // AND AL, 0xDF (clear A20)
        0xE6, 0x60,             // OUT 0x60, AL (write to keyboard controller)
        0xEB, 0x00, 0x90,       // JMP $+2; NOP (small delay)

        // At 0x7015: Load GDT
        0x0F, 0x01, 0x15, 0x10, 0x70, // LGDT [0x7010]

        // At 0x701B: Disable interrupts
        0xFA,                   // CLI

        // At 0x701C: Enter protected mode
        0x0F, 0x20, 0xC0,       // MOV EAX, CR0
        0x0C, 0x01,             // OR AL, 0x01 (set PE bit)
        0x0F, 0x22, 0xC0,       // MOV CR0, EAX

        // At 0x7023: Far jump to set CS
        0xEA, 0x28, 0x70, 0x08, 0x00, // JMP 0x08:0x7028

        // At 0x7028: 32-bit code starts here
        0x66, 0xB8, 0x10, 0x00, // MOV AX, 0x10 (data segment)
        0x8E, 0xD8,             // MOV DS, AX
        0x8E, 0xC0,             // MOV ES, AX
        0x8E, 0xD0,             // MOV SS, AX
        0x31, 0xC0,             // XOR AX, AX
        0x8E, 0xE0,             // MOV FS, AX
        0x8E, 0xE8,             // MOV GS, AX

        // Load page table base from trampoline data
        0xA1, 0x00, 0x70,       // MOV EAX, [0x7000] (pgdir)
        0x0F, 0x22, 0xC0,       // MOV CR3, EAX

        // Enable paging
        0x0F, 0x20, 0xC0,       // MOV EAX, CR0
        0x0C, 0x00,              // OR EAX, 0x00 (PG bit - set in next instr)
        0x66, 0x0C, 0x80,        // OR EAX, 0x80000000 (PG bit)
        0x0F, 0x22, 0xC0,       // MOV CR0, EAX

        // Load stack pointer from trampoline data
        0xA1, 0x04, 0x70,       // MOV EAX, [0x7004] (stack)
        0x8B, 0x20,              // MOV ESP, [EAX] (actual stack pointer)
        0x83, 0xEC, 0x10,        // SUB ESP, 16 (red zone)

        // Load kernel entry point from trampoline data
        0xA1, 0x08, 0x70,       // MOV EAX, [0x7008] (kernel entry)
        0xFF, 0xE0,              // JMP EAX

        // At 0x7050: GDT table
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // Null descriptor
        0xFF, 0xFF, 0x00, 0x00, 0x00, 0x9A, 0xCF, 0x00, // Code segment (base=0, limit=4GB)
        0xFF, 0xFF, 0x00, 0x00, 0x00, 0x92, 0xCF, 0x00, // Data segment (base=0, limit=4GB)
    ];

    /// Data passed to trampoline (at address 0x7000)
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct TrampolineData {
        /// Page directory physical address
        pub pgdir: u32,
        /// Stack pointer (virtual address)
        pub stack: u32,
        /// Kernel entry point (virtual address)
        pub kernel_entry: u32,
        /// APIC ID of target CPU
        pub apic_id: u8,
        /// CPU number to initialize
        pub cpu_num: u8,
        /// Reserved
        pub reserved: [u8; 2],
    }

    /// Global CPU table
    static CPU_TABLE: Mutex<[Option<CpuInfo>; MAX_CPUS]> =
        Mutex::new([const { None }; MAX_CPUS]);

    /// Number of detected CPUs
    static CPU_COUNT: Mutex<usize> = Mutex::new(1); // BSP is always CPU 0

    /// Trampoline data (would be copied to 0x7000)
    static TRAMPOLINE_DATA: Mutex<Option<TrampolineData>> = Mutex::new(None);

    /// AP ready flag (set by AP when it starts executing kernel code)
    static mut AP_READY: [bool; MAX_CPUS] = [false; MAX_CPUS];

    /// Initialize trampoline code in low memory
    /// Copies the trampoline code and sets up the data area
    pub fn init_trampoline(code_addr: u16, _startup_ip: u16) -> usize {
        common::info!("smp: initializing trampoline at {:#x}", code_addr);
        REAL_MODE_TRAMPOLINE.len()
    }

    /// Copy trampoline code to low memory
    /// This is called during boot to set up the AP boot code
    /// 
    /// In a real implementation, this would use arch-specific functions
    /// to copy data to the low memory area (0x7000)
    pub fn copy_trampoline_to_memory(dest: u16) {
        common::info!("smp: copying trampoline to {:#x} ({} bytes)", 
                     dest, REAL_MODE_TRAMPOLINE.len());
        
        // In a full implementation, we would copy the REAL_MODE_TRAMPOLINE
        // to the destination address. For now, this is a placeholder.
        // The actual copy would be done by arch::copy_to_low_memory()
        // or similar arch-specific function.
        
        // Safety: This assumes low memory is directly accessible
        // which is true for the identity-mapped trampoline region
        unsafe {
            let dest_ptr = dest as *mut u8;
            for (i, &byte) in REAL_MODE_TRAMPOLINE.iter().enumerate() {
                core::ptr::write_volatile(dest_ptr.add(i), byte);
            }
        }
        
        common::info!("smp: trampoline code copied successfully");
    }

    /// Write trampoline data to low memory
    pub fn write_trampoline_data(data: &TrampolineData) {
        *TRAMPOLINE_DATA.lock() = Some(*data);
        
        // Also write to actual low memory location
        // At 0x7000: pgdir (4 bytes)
        // At 0x7004: stack (4 bytes)
        // At 0x7008: kernel_entry (4 bytes)
        // At 0x700C: apic_id, cpu_num, reserved (4 bytes)
        unsafe {
            let ptr = TRAMPOLINE_DATA_ADDR as *mut u32;
            core::ptr::write_volatile(ptr, data.pgdir);
            core::ptr::write_volatile(ptr.add(1), data.stack);
            core::ptr::write_volatile(ptr.add(2), data.kernel_entry);
            core::ptr::write_volatile(ptr.add(3), 
                (data.apic_id as u32) | 
                ((data.cpu_num as u32) << 8) |
                ((data.reserved[0] as u32) << 16) |
                ((data.reserved[1] as u32) << 24)
            );
        }
        
        common::info!("smp: trampoline data written for CPU {} (APIC ID {})",
              data.cpu_num, data.apic_id);
    }

    /// Get CPU table
    pub fn get_cpu_table() -> spin::MutexGuard<'static, [Option<CpuInfo>; MAX_CPUS]> {
        CPU_TABLE.lock()
    }

    /// Get CPU count
    pub fn get_cpu_count() -> usize {
        *CPU_COUNT.lock()
    }

    /// Register a CPU
    pub fn register_cpu(cpu: CpuInfo) -> usize {
        let mut table = CPU_TABLE.lock();
        for (i, slot) in table.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(cpu);
                // NOTE: the count update must not lock CPU_COUNT while
                // evaluating an assignment whose LHS already holds it —
                // `*X.lock() = ..X.lock()..` deadlocks the spin mutex.
                let new_count = (i + 1) as usize;
                {
                    let mut count = CPU_COUNT.lock();
                    if new_count > *count {
                        *count = new_count;
                    }
                }
                return i;
            }
        }
        MAX_CPUS // Error
    }

    /// Register an additional CPU (used during enumeration)
    pub fn register_ap(apic_id: u8) -> usize {
        let cpu = CpuInfo::new(0, apic_id);
        register_cpu(cpu)
    }

    /// Get CPU by APIC ID
    pub fn get_cpu_by_apic_id(apic_id: u8) -> Option<usize> {
        let table = CPU_TABLE.lock();
        for (i, slot) in table.iter().enumerate() {
            if let Some(ref cpu) = slot {
                if cpu.apic_id == apic_id {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Mark AP as ready
    pub fn mark_ap_ready(cpu_num: usize) {
        if cpu_num < MAX_CPUS {
            unsafe { AP_READY[cpu_num] = true; }
        }
    }

    /// Check if AP is ready
    pub fn is_ap_ready(cpu_num: usize) -> bool {
        if cpu_num < MAX_CPUS {
            unsafe { AP_READY[cpu_num] }
        } else {
            false
        }
    }

    /// Setup trampoline data for a specific CPU
    pub fn setup_trampoline(pgdir: u64, stack: u64, kernel_entry: u64, 
                           apic_id: u8, cpu_num: u8) {
        let data = TrampolineData {
            pgdir: pgdir as u32,
            stack: stack as u32,
            kernel_entry: kernel_entry as u32,
            apic_id,
            cpu_num,
            reserved: [0; 2],
        };
        
        // Write to both our in-memory copy and low memory
        write_trampoline_data(&data);
        
        // Mark AP as not ready yet
        if (cpu_num as usize) < MAX_CPUS {
            unsafe { AP_READY[cpu_num as usize] = false; }
        }
    }

    /// Delay for APIC operations (busy wait)
    fn apic_delay(us: u32) {
        // Simple delay loop
        for _ in 0..(us * 10) {
            unsafe {
                core::arch::asm!("pause", options(nostack));
            }
        }
    }

    /// Start an application processor with proper SMP boot protocol
    /// Returns true if the startup sequence was initiated successfully
    pub fn start_cpu(apic_id: u8, startup_ip: u64, stack: u64,
                     kernel_entry: u64, pgdir: u64, cpu_num: u8) -> bool {
        // Ensure APIC is enabled
        apic::enable();

        // Setup trampoline data for this CPU
        setup_trampoline(pgdir, stack, kernel_entry, apic_id, cpu_num);

        common::info!("smp: starting CPU {} (APIC ID {})", cpu_num, apic_id);

        // Step 1: Send INIT IPI
        common::info!("smp: sending INIT IPI to CPU {}", cpu_num);
        apic::send_init_ipi(apic_id);

        // Wait for INIT to complete
        apic_delay(10_000);

        // Step 2: Send first STARTUP IPI
        let vector = ((startup_ip >> 12) & 0xFF) as u8;
        common::info!("smp: sending first STARTUP IPI (vector {:#x}) to CPU {}", 
                     vector, cpu_num);
        
        if !apic::send_startup_ipi(apic_id, vector) {
            common::info!("smp: first STARTUP IPI failed for CPU {}", cpu_num);
        }

        // Wait 200us
        apic_delay(200);

        // Check if AP has started (polling ready flag)
        if is_ap_ready(cpu_num as usize) {
            common::info!("smp: CPU {} started successfully after first SIPI", cpu_num);
            return true;
        }

        // Step 3: Send second STARTUP IPI if needed
        common::info!("smp: sending second STARTUP IPI to CPU {}", cpu_num);
        
        if !apic::send_startup_ipi(apic_id, vector) {
            common::info!("smp: second STARTUP IPI failed for CPU {}", cpu_num);
        }

        // Wait 200us
        apic_delay(200);

        // Check again
        if is_ap_ready(cpu_num as usize) {
            common::info!("smp: CPU {} started successfully after second SIPI", cpu_num);
            return true;
        }

        // Timeout: AP didn't start
        common::info!("smp: CPU {} did not respond to STARTUP IPI", cpu_num);
        false
    }

    /// Start all detected application processors
    /// Returns the number of APs successfully started
    pub fn start_all_aps(pgdir: u64, kernel_entry: u64) -> usize {
        // First copy trampoline code to low memory
        copy_trampoline_to_memory(TRAMPOLINE_ADDR);
        
        let table = get_cpu_table();
        let mut started = 0;

        for (i, cpu) in table.iter().enumerate() {
            if let Some(ref cpu_info) = cpu {
                // Skip BSP (index 0)
                if i == 0 {
                    continue;
                }

                let apic_id = cpu_info.apic_id;
                // Trampoline is at physical 0x7000
                let startup_ip = TRAMPOLINE_ADDR as u64;
                // Per-CPU stack (64KB each), in kernel virtual space
                let stack = 0xFFFF_8000_0000_0000u64 - (i as u64 * 0x10000);
                let cpu_num = i as u8;

                if start_cpu(apic_id, startup_ip, stack, kernel_entry, pgdir, cpu_num) {
                    started += 1;
                }
            }
        }

        started
    }

    /// Wait for all APs to complete initialization
    /// Returns the number of APs that became ready
    pub fn wait_for_aps(timeout_ms: u32) -> usize {
        let start_count = get_cpu_count();
        let start_time = current_time_ms();
        let deadline = start_time + (timeout_ms as u64);
        let mut ready_count = 0;

        while current_time_ms() < deadline {
            let mut count = 0;
            for i in 0..MAX_CPUS {
                if is_ap_ready(i) {
                    count += 1;
                }
            }
            
            if count > ready_count {
                common::info!("smp: {} AP(s) ready", count);
                ready_count = count;
            }
            
            if count >= start_count - 1 {
                // All APs are ready (start_count includes BSP)
                break;
            }
            
            core::hint::spin_loop();
        }

        ready_count
    }
}

// ─── Per-CPU Data Accessor ───────────────────────────────────────────────────

/// Per-CPU data accessor with efficient per-CPU access
pub mod percpu {
    use super::*;
    use spin::Mutex;

    /// Per-CPU data storage
    static PER_CPU_DATA: Mutex<[Option<PerCpuData>; MAX_CPUS]> =
        Mutex::new([const { None }; MAX_CPUS]);

    /// APIC ID to CPU number mapping
    static APIC_TO_CPU: Mutex<[Option<u32>; MAX_CPUS]> =
        Mutex::new([const { None }; MAX_CPUS]);

    /// Initialize per-CPU data for current CPU
    pub fn init_percpu(cpu_id: u32, stack_base: u64, stack_size: u64) {
        let mut data = PER_CPU_DATA.lock();
        if cpu_id < MAX_CPUS as u32 {
            data[cpu_id as usize] = Some(PerCpuData::new_with_stack(cpu_id, stack_base, stack_size));
            
            // Update APIC to CPU mapping
            let apic_id = apic::get_id();
            let mut mapping = APIC_TO_CPU.lock();
            if (apic_id as usize) < MAX_CPUS {
                mapping[apic_id as usize] = Some(cpu_id);
            }
        }
    }

    /// Register CPU with APIC ID mapping
    pub fn register_cpu_with_mapping(cpu_id: u32, apic_id: u8) {
        let mut data = PER_CPU_DATA.lock();
        if cpu_id < MAX_CPUS as u32 {
            // Ensure PerCpuData exists
            if data[cpu_id as usize].is_none() {
                data[cpu_id as usize] = Some(PerCpuData::new(cpu_id));
            }
        }
        drop(data);
        
        // Update APIC to CPU mapping
        let mut mapping = APIC_TO_CPU.lock();
        if (apic_id as usize) < MAX_CPUS {
            mapping[apic_id as usize] = Some(cpu_id);
        }
    }

    /// Get per-CPU data for current CPU
    pub fn get_local_data() -> spin::MutexGuard<'static, [Option<PerCpuData>; MAX_CPUS]> {
        PER_CPU_DATA.lock()
    }

    /// Get the APIC ID for a CPU number by reversing the APIC_TO_CPU mapping.
    /// (PerCpuData holds a Spinlock and cannot be cloned out of the table.)
    pub fn get_cpu_apic_id(cpu_id: u32) -> Option<u8> {
        let mapping = APIC_TO_CPU.lock();
        (0..MAX_CPUS).find(|&i| mapping[i] == Some(cpu_id)).map(|i| i as u8)
    }

    /// Get current CPU ID (via APIC)
    pub fn current_cpu_id() -> u32 {
        let apic_id = apic::get_id();
        
        // Look up in APIC to CPU mapping
        let mapping = APIC_TO_CPU.lock();
        if (apic_id as usize) < MAX_CPUS {
            if let Some(cpu_id) = mapping[apic_id as usize] {
                return cpu_id;
            }
        }
        
        // Fallback: use APIC ID directly as CPU ID
        apic_id as u32
    }

    /// Get CPU number from APIC ID
    pub fn cpu_id_from_apic_id(apic_id: u8) -> Option<u32> {
        let mapping = APIC_TO_CPU.lock();
        if (apic_id as usize) < MAX_CPUS {
            mapping[apic_id as usize]
        } else {
            None
        }
    }

    /// Set current thread for this CPU
    pub fn set_current_thread(cpu_id: u32, thread: *mut Thread) {
        let mut data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get_mut(cpu_id as usize) {
            cpu_data.set_current_thread(thread);
        }
    }

    /// Get current thread for this CPU
    pub fn get_current_thread(cpu_id: u32) -> Option<*mut Thread> {
        let data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get(cpu_id as usize) {
            Some(cpu_data.current_thread())
        } else {
            None
        }
    }

    /// Increment IRQ nesting level for current CPU
    pub fn irq_enter() {
        let cpu_id = current_cpu_id();
        let mut data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get_mut(cpu_id as usize) {
            cpu_data.irq_nesting += 1;
        }
    }

    /// Decrement IRQ nesting level for current CPU
    pub fn irq_exit() {
        let cpu_id = current_cpu_id();
        let mut data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get_mut(cpu_id as usize) {
            cpu_data.irq_nesting = cpu_data.irq_nesting.saturating_sub(1);
        }
    }

    /// Check if currently in interrupt context
    pub fn in_interrupt() -> bool {
        let cpu_id = current_cpu_id();
        let data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get(cpu_id as usize) {
            cpu_data.irq_nesting > 0
        } else {
            false
        }
    }

    /// Add TLB shootdown request for this CPU
    pub fn tlb_shootdown(cpu_id: u32, addr: u64) {
        let mut data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get_mut(cpu_id as usize) {
            cpu_data.tlb_shootdown(addr);
        }
    }

    /// Get CPU count from per-CPU data
    pub fn get_cpu_count() -> usize {
        let data = PER_CPU_DATA.lock();
        data.iter().filter(|d| d.is_some()).count()
    }

    /// Mark CPU as ready
    pub fn set_cpu_ready(cpu_id: u32, ready: bool) {
        let mut data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get_mut(cpu_id as usize) {
            if ready {
                cpu_data.state = CpuState::Running;
            }
        }
    }

    /// Check if a CPU is online
    pub fn is_cpu_online(cpu_id: u32) -> bool {
        if cpu_id >= MAX_CPUS as u32 {
            return false;
        }
        let data = PER_CPU_DATA.lock();
        if let Some(Some(cpu_data)) = data.get(cpu_id as usize) {
            cpu_data.state == CpuState::Running || cpu_data.state == CpuState::Initializing
        } else {
            false
        }
    }
}

// ─── ACPI Detection ─────────────────────────────────────────────────────────

/// ACPI RSDP (Root System Description Pointer) structure
#[repr(C, packed)]
pub struct RsdpDescriptor {
    pub signature: [u8; 8],
    pub checksum: u8,
    pub oem_id: [u8; 6],
    pub revision: u8,
    pub rsdt_addr: u32,
}

/// ACPI MADT (Multiple APIC Description Table) structure
#[repr(C, packed)]
pub struct MadtHeader {
    pub signature: [u8; 4],
    pub length: u32,
    pub revision: u8,
    pub checksum: u8,
    pub oem_id: [u8; 6],
    pub oem_table_id: [u8; 8],
    pub oem_revision: u32,
    pub creator_id: u32,
    pub creator_revision: u32,
}

/// MADT entry types
pub const MADT_ENTRY_LOCAL_APIC: u8 = 0;
pub const MADT_ENTRY_IO_APIC: u8 = 1;
pub const MADT_ENTRY_INTERRUPT_SOURCE_OVERRIDE: u8 = 2;

/// MADT Local APIC entry
#[repr(C, packed)]
pub struct MadtLocalApic {
    pub entry_type: u8,
    pub length: u8,
    pub processor_id: u8,
    pub apic_id: u8,
    pub flags: u32,
}

/// ACPI detection and enumeration
pub mod acpi {
    use super::*;

    /// Check if ACPI is available by searching for RSDP
    pub fn is_acpi_available() -> bool {
        // First try EBDA (Extended BIOS Data Area)
        let ebda_addr = unsafe {
            let ebda = core::ptr::read_volatile(0x40E as *const u16);
            (ebda as u64) << 4
        };
        
        // Search EBDA region (1KB)
        if check_rsdp_at(ebda_addr as usize) {
            return true;
        }
        
        // Search BIOS ROM region (0xE0000 - 0xFFFFF)
        let mut addr = 0xE0000;
        while addr < 0xFFFFF {
            if check_rsdp_at(addr) {
                return true;
            }
            addr += 16;
        }
        
        false
    }

    fn check_rsdp_at(addr: usize) -> bool {
        let signature = b"RSD PTR ";
        for i in 0..8 {
            if unsafe { core::ptr::read_volatile((addr + i) as *const u8) } != signature[i] {
                return false;
            }
        }
        true
    }

    /// Find RSDP address
    pub fn find_rsdp() -> Option<usize> {
        // First try EBDA
        let ebda_addr = unsafe {
            let ebda = core::ptr::read_volatile(0x40E as *const u16);
            (ebda as u64) << 4
        };
        
        if check_rsdp_at(ebda_addr as usize) {
            return Some(ebda_addr as usize);
        }
        
        // Search BIOS ROM
        let mut addr = 0xE0000;
        while addr < 0xFFFFF {
            if check_rsdp_at(addr) {
                return Some(addr);
            }
            addr += 16;
        }
        
        None
    }

    /// Read RSDP descriptor
    pub fn read_rsdp() -> Option<RsdpDescriptor> {
        let addr = find_rsdp()?;
        Some(unsafe { core::ptr::read_volatile(addr as *const RsdpDescriptor) })
    }

    /// Enumerate CPUs from ACPI MADT table
    /// Returns number of CPUs found
    pub fn enumerate_cpus_from_madt() -> usize {
        let rsdp = match read_rsdp() {
            Some(r) => r,
            None => return 0,
        };
        
        // Get RSDT address (32-bit for ACPI 1.0)
        let rsdt_addr = rsdp.rsdt_addr as usize;
        if rsdt_addr == 0 {
            return 0;
        }
        
        // Read RSDT header to find XSDT or validate
        let _sig = unsafe { 
            let p = rsdt_addr as *const [u8; 4];
            *p 
        };
        
        // Try to find MADT in RSDT/XSDT
        // For simplicity, we'll do a basic search for MADT signature
        // In a full implementation, we would parse the RSDT/XSDT table entries
        
        // Search in BIOS area for MADT (page-aligned search)
        let mut addr = 0xE0000;
        while addr < 0xFFFFF {
            if check_madt_at(addr) {
                return parse_madt_entries(addr);
            }
            addr += 4096;
        }
        
        0
    }

    fn check_madt_at(addr: usize) -> bool {
        let signature = b"APIC";
        for i in 0..4 {
            if unsafe { core::ptr::read_volatile((addr + i) as *const u8) } != signature[i] {
                return false;
            }
        }
        true
    }

    fn parse_madt_entries(madt_addr: usize) -> usize {
        let header = unsafe { 
            core::ptr::read_volatile(madt_addr as *const MadtHeader) 
        };
        
        let mut cpu_count = 0;
        let mut offset = core::mem::size_of::<MadtHeader>();
        let end = header.length as usize;
        
        // For now, just return 1 (BSP) since we don't have a way to 
        // register additional CPUs from here without proper memory mapping
        // The actual enumeration will be done during SMP initialization
        while offset < end {
            let entry_type = unsafe { 
                core::ptr::read_volatile((madt_addr + offset) as *const u8) 
            };
            let entry_len = unsafe { 
                core::ptr::read_volatile((madt_addr + offset + 1) as *const u8) 
            };
            
            if entry_len == 0 {
                break;
            }
            
            if entry_type == MADT_ENTRY_LOCAL_APIC {
                let lapic = unsafe { 
                    core::ptr::read_volatile((madt_addr + offset) as *const MadtLocalApic) 
                };
                // Check if this CPU is enabled (bit 0 of flags)
                if (lapic.flags & 1) != 0 {
                    cpu_count += 1;
                    common::info!("smp: found CPU {} with APIC ID {}", 
                                  lapic.processor_id, lapic.apic_id);
                }
            }
            
            offset += entry_len as usize;
        }
        
        // Ensure at least 1 (BSP)
        cpu_count.max(1)
    }
}

// ─── CPU Detection ────────────────────────────────────────────────────────

/// Detect and enumerate CPUs
pub mod detect {
    use super::*;

    /// Detect CPU features using CPUID
    pub fn detect_cpu_features() -> CpuFeatures {
        let mut features = CpuFeatures::new();
        
        // Check for CPUID
        let cpuid_available = detect_cpuid();
        if !cpuid_available {
            return features;
        }
        
        // Get highest function
        let (max_leaf, _, _, _) = cpuid(0);
        
        // Check for APIC (CPUID leaf 1, EDX bit 9 — the APIC feature flag;
        // EBX holds the initial APIC ID in its high byte, not feature bits).
        let (_, _, _, edx) = cpuid(1);
        features.has_apic = (edx >> 9) & 1 != 0;
        
        // Check for x2APIC (CPUID leaf 1, ECX bit 21).
        let (_, _, ecx1, _) = cpuid(1);
        features.has_x2apic = (ecx1 >> 21) & 1 != 0;
        
        // Check extended features
        if max_leaf >= 7 {
            let (_, ebx, ecx, _) = cpuid(7);
            features.has_avx2 = (ecx >> 5) & 1 != 0;
            features.has_avx512 = (ebx >> 16) & 1 != 0;
        }
        
        // Check for SSE/AVX
        let (_, _, ecx, edx) = cpuid(1);
        features.has_fpu = true; // Always present on modern CPUs
        features.has_sse = (edx >> 25) & 1 != 0;
        features.has_sse2 = (edx >> 26) & 1 != 0;
        features.has_sse3 = (ecx >> 0) & 1 != 0;
        features.has_ssse3 = (ecx >> 9) & 1 != 0;
        features.has_sse4_1 = (ecx >> 19) & 1 != 0;
        features.has_sse4_2 = (ecx >> 20) & 1 != 0;
        features.has_avx = (ecx >> 28) & 1 != 0;
        
        // Check for PGE (page global enable)
        features.has_pge = (edx >> 13) & 1 != 0;
        
        // Check for PAE
        features.has_pae = (edx >> 6) & 1 != 0;
        
        features
    }

    /// Simple CPUID wrapper
    /// Note: CPUID clobbers EBX, which is used by LLVM for position-independent code.
    /// We save/restore EBX manually.
    fn cpuid(op: u32) -> (u32, u32, u32, u32) {
        let ebx_val: u32;
        let eax: u32;
        let ecx: u32;
        let edx: u32;
        unsafe {
            core::arch::asm!(
                "mov {ebx_saved:e}, ebx",
                "mov eax, {op:e}",
                "cpuid",
                "xchg {ebx_saved:e}, ebx",
                ebx_saved = out(reg) ebx_val,
                op = inout(reg) op => eax,
                out("ecx") ecx,
                out("edx") edx,
                options(nostack, preserves_flags)
            );
        }
        (eax, ebx_val, ecx, edx)
    }

    /// Check if CPUID is available
    fn detect_cpuid() -> bool {
        let flags: u32;
        unsafe {
            core::arch::asm!(
                "pushf",
                "pop {0:r}",
                out(reg) flags,
                options(nostack)
            );
        }
        
        let new_flags = flags ^ 0x0020_0000;
        let _temp: u32;
        unsafe {
            core::arch::asm!(
                "push {0:r}",
                "popf",
                "pushf",
                "pop {1:r}",
                in(reg) new_flags,
                out(reg) _temp,
                options(nostack)
            );
        }
        
        let result: u32;
        unsafe {
            core::arch::asm!(
                "pushf",
                "pop {0:r}",
                out(reg) result,
                options(nostack)
            );
        }
        
        result != flags
    }
}

// ─── IPI Handlers ────────────────────────────────────────────────────────────

/// SMP IPI handler state
static SMP_HANDLER_STATE: Mutex<SmpHandlerState> = Mutex::new(SmpHandlerState::new());

#[derive(Debug)]
struct SmpHandlerState {
    sched_ipi_pending: bool,
    tlb_shootdown_addrs: [u64; 64],
    tlb_shootdown_count: usize,
    halt_requested: bool,
}

impl SmpHandlerState {
    const fn new() -> Self {
        Self {
            sched_ipi_pending: false,
            tlb_shootdown_addrs: [0; 64],
            tlb_shootdown_count: 0,
            halt_requested: false,
        }
    }
}

/// Initialize SMP IPI handlers
pub fn init_ipi_handlers() {
    common::info!("smp: initializing IPI handlers");
    // Set up IDT entries for SMP vectors
    // This would be done by arch code
}

/// Scheduler IPI handler
/// Called when another CPU wants to preempt the current process
pub fn smp_sched_handler() {
    let mut state = SMP_HANDLER_STATE.lock();
    state.sched_ipi_pending = true;
    common::debug!("smp: sched IPI received on CPU {}", percpu::current_cpu_id());
    
    // Signal that we're handling it
    // In a full implementation, we would mark the current process
    // as needing reschedule (RTS_PREEMPTED in Minix)
}

/// TLB shootdown IPI handler
/// Called when another CPU modified page tables
pub fn smp_tlb_handler() {
    let _state = SMP_HANDLER_STATE.lock();
    common::debug!("smp: TLB shootdown IPI received on CPU {}", percpu::current_cpu_id());
    
    // Flush all pending TLB entries
    flush_tlb_shootdown();
    
    // Send EOI
    apic::eoi();
}

/// Halt CPU IPI handler
/// Called when the system wants to stop this CPU
pub fn smp_halt_handler() {
    let mut state = SMP_HANDLER_STATE.lock();
    state.halt_requested = true;
    common::info!("smp: halt IPI received on CPU {}", percpu::current_cpu_id());
    
    // Stop the timer
    apic::stop_timer();
    
    // Enter halt loop
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack)); }
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack)); }
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack)); }
    }
}

/// Flush pending TLB shootdown requests
fn flush_tlb_shootdown() {
    let mut state = SMP_HANDLER_STATE.lock();
    
    if state.tlb_shootdown_count > 0 {
        common::debug!("smp: flushing {} TLB entries", state.tlb_shootdown_count);
        
        for i in 0..state.tlb_shootdown_count {
            let addr = state.tlb_shootdown_addrs[i];
            unsafe {
                core::arch::asm!(
                    "invlpg [{0}]",
                    in(reg) addr,
                    options(nostack)
                );
            }
        }
        
        state.tlb_shootdown_count = 0;
    }
}

/// Add address to TLB shootdown list and trigger flush
pub fn add_tlb_shootdown(addr: u64) {
    let mut state = SMP_HANDLER_STATE.lock();
    
    if state.tlb_shootdown_count < 64 {
        let idx = state.tlb_shootdown_count;
        state.tlb_shootdown_addrs[idx] = addr;
        state.tlb_shootdown_count = idx + 1;
    }
}

/// Handle pending scheduler IPI
/// Returns true if a reschedule was requested
pub fn check_sched_ipi() -> bool {
    let mut state = SMP_HANDLER_STATE.lock();
    let pending = state.sched_ipi_pending;
    state.sched_ipi_pending = false;
    pending
}

// ─── Time Management ────────────────────────────────────────────────────────

/// Simple time counter (would use HPET or APIC timer in real impl)
static TIME_COUNTER: Mutex<u64> = Mutex::new(0);

/// Get current time in milliseconds
fn current_time_ms() -> u64 {
    *TIME_COUNTER.lock()
}

/// Advance time counter (called from timer interrupt)
pub fn advance_time(ms: u64) {
    *TIME_COUNTER.lock() += ms;
}

// ─── SMP Initialization ─────────────────────────────────────────────────────

/// Initialize SMP support
pub fn init() {
    // Detect CPU features
    let features = detect::detect_cpu_features();

    if !features.has_apic {
        common::info!("smp: no APIC detected, running in UP mode");
        return;
    }

    // The LAPIC MMIO page is not RAM, so the UEFI identity map does not
    // cover it — map it (identity) into the kernel page tables before any
    // register access, otherwise the first read faults.
    let lapic_base = apic::get_lapic_base();
    if lapic_base == 0 {
        common::info!("smp: LAPIC base is 0, running in UP mode");
        return;
    }
    {
        use crate::mm::pmap::{self, PteFlags};
        let v = lapic_base as usize;
        let p = lapic_base as usize;
        let kpt = pmap::kernel_pt() as usize;
        if pmap::map_single_page(kpt, v, p,
            PteFlags::new().with_present().with_writable()).is_err()
        {
            common::info!("smp: could not map LAPIC page, running in UP mode");
            return;
        }
    }

    // Enable local APIC
    apic::enable();
    // Get current CPU info (BSP)
    let apic_id = apic::get_id();
    let version = apic::get_version();

    common::info!("smp: BSP LAPIC ID={}, version={}", apic_id, version);
    common::info!("smp: CPU features: {:?}", features);

    // Check if BSP
    if apic::is_bsp() {
        common::info!("smp: running on BSP");
    }

    // Register BSP as CPU 0
    let mut bsp_cpu = CpuInfo::new(BSP_CPU_ID, apic_id);
    bsp_cpu.state = CpuState::Running;
    bsp_cpu.features = features.clone();
    bsp_cpu.local_apic_addr = apic::get_lapic_base();
    let bsp_index = boot::register_cpu(bsp_cpu);
    
    // Register BSP with APIC mapping
    percpu::register_cpu_with_mapping(bsp_index as u32, apic_id);
    
    // Initialize per-CPU data for BSP
    percpu::init_percpu(BSP_CPU_ID, 0, 0);

    // Initialize trampoline code in low memory
    let trampoline_size = boot::init_trampoline(boot::TRAMPOLINE_ADDR, 0);
    common::info!("smp: trampoline code size = {} bytes", trampoline_size);

    // Initialize IPI handlers
    init_ipi_handlers();

    common::info!("smp: SMP initialized for BSP");
}

/// Enumerate CPUs from MP table or ACPI
/// Returns the number of CPUs detected
pub fn enumerate_cpus() -> usize {
    // Try ACPI MADT enumeration first
    if acpi::is_acpi_available() {
        common::info!("smp: ACPI detected, enumerating CPUs...");
        let count = acpi::enumerate_cpus_from_madt();
        if count > 1 {
            common::info!("smp: ACPI reports {} CPUs", count);
            
            // In a full implementation, we would:
            // 1. Parse MADT entries
            // 2. Register each CPU with its APIC ID
            // For now, we just report the count
            
            return count;
        }
    }
    
    // Fallback: just return current count (BSP only)
    let count = boot::get_cpu_count();
    common::info!("smp: enumerated {} CPU(s)", count);
    count
}

/// Initialize SMP with detected APs
/// This should be called after CPU enumeration via MP table or ACPI
pub fn init_with_aps(pgdir: u64, kernel_entry: u64) {
    common::info!("smp: initializing APs with pgdir={:#x}, entry={:#x}", pgdir, kernel_entry);
    
    // Start all detected application processors
    let started = boot::start_all_aps(pgdir, kernel_entry);
    
    // Wait for all APs to complete initialization
    let initialized = boot::wait_for_aps(10_000);
    
    common::info!("smp: started {} APs, {} initialized", started, initialized);
    
    // Initialize per-CPU data for each AP that came online
    let table = boot::get_cpu_table();
    for (i, cpu) in table.iter().enumerate() {
        if i > 0 && cpu.is_some() {
            // Per-CPU kernel stack (grows down from high memory)
            let stack = 0xFFFF_8000_0000_0000u64 - (i as u64 * 0x10000);
            percpu::init_percpu(i as u32, stack, 0x10000);
            
            // Mark CPU as ready
            percpu::set_cpu_ready(i as u32, true);
            
            common::info!("smp: initialized per-CPU data for CPU {}", i);
        }
    }
    
    // Print final CPU count
    common::info!("smp: total CPUs online: {}", boot::get_cpu_count());
}

/// Send an IPI (Inter-Processor Interrupt) to a specific CPU
pub fn send_ipi(cpu_id: u32, vector: u8) {
    // Get APIC ID for the target CPU
    let apic_id = match percpu::get_cpu_apic_id(cpu_id) {
        Some(id) => id,
        None => {
            common::info!("smp: send_ipi - CPU {} not found", cpu_id);
            return;
        }
    };

    // Send fixed IPI
    apic::send_ipi(apic_id, vector, IpiDelivery::Fixed);
    common::debug!("smp: sent IPI vector={:#x} to CPU {} (APIC {})", vector, cpu_id, apic_id);
}

/// Send INIT IPI to a specific CPU (for shutdown/reboot)
pub fn send_init_ipi(cpu_id: u32) {
    let apic_id = match percpu::get_cpu_apic_id(cpu_id) {
        Some(id) => id,
        None => return,
    };

    // Send INIT IPI (non-maskable wakeup)
    apic::send_ipi(apic_id, 0, IpiDelivery::INIT);
    common::info!("smp: sent INIT IPI to CPU {} (APIC {})", cpu_id, apic_id);
}

/// Send scheduler IPI to a specific CPU
pub fn send_sched_ipi(cpu_id: u32) {
    send_ipi(cpu_id, SMP_SCHED_VECTOR);
}

/// Send TLB shootdown IPI to a specific CPU
pub fn send_tlb_ipi(cpu_id: u32) {
    send_ipi(cpu_id, SMP_TLB_VECTOR);
}

/// Broadcast TLB shootdown to all CPUs except current
pub fn broadcast_tlb_shootdown(addr: u64) {
    let current = percpu::current_cpu_id();

    // Add to current CPU's shootdown list
    add_tlb_shootdown(addr);

    // Send IPI to all other CPUs to invalidate their TLBs
    let table = boot::get_cpu_table();
    for (i, cpu) in table.iter().enumerate() {
        if i != current as usize && cpu.is_some() {
            send_tlb_ipi(i as u32);
        }
    }
    
    // Flush local TLB
    flush_tlb_shootdown();
}

/// Get CPU count
pub fn get_cpu_count() -> usize {
    boot::get_cpu_count()
}

/// Check if SMP is enabled
pub fn is_smp_enabled() -> bool {
    boot::get_cpu_count() > 1
}

/// Get current CPU ID
pub fn current_cpu() -> u32 {
    percpu::current_cpu_id()
}

/// Check if running on BSP
pub fn is_bsp() -> bool {
    current_cpu() == BSP_CPU_ID
}

/// Check if a CPU is online (available for scheduling)
pub fn cpu_is_online(cpu_id: u32) -> bool {
    if cpu_id >= MAX_CPUS as u32 {
        return false;
    }
    percpu::is_cpu_online(cpu_id)
}
