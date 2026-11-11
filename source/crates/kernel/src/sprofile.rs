//! Performance profiling support (SYS_SPROF)
//!
//! This module implements statistical performance profiling for the kernel.
//! It supports both RTC (Real Time Clock) based sampling and NMI-based
//! profiling using performance monitoring counters.
//!
//! Reference: C Minix kernel/system/do_sprofile.c

use alloc::vec::Vec;
use spin::Mutex;
use common::Endpoint;

/// Maximum number of profiling samples
pub const MAX_PROF_SAMPLES: usize = 4096;

/// Maximum size of profiling buffer
pub const MAX_PROF_BUFFER: usize = 64 * 1024;

/// Profiling action types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfAction {
    /// Start profiling
    Start = 0,
    /// Stop profiling
    Stop = 1,
}

/// Profiling interrupt source types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfIntrType {
    /// Use RTC (Real Time Clock) interrupt
    Rtc = 0,
    /// Use NMI (Non-Maskable Interrupt)
    Nmi = 1,
    /// Use local APIC timer
    LocalApic = 2,
}

/// Profiling statistics structure
#[derive(Debug, Clone, Copy)]
pub struct ProfInfo {
    /// Profiling start time ( ticks )
    pub start_time: u64,
    /// Profiling end time
    pub end_time: u64,
    /// Number of samples collected
    pub sample_count: u32,
    /// Number of samples lost (buffer full)
    pub lost_samples: u32,
    /// Profiling frequency (Hz)
    pub frequency: u32,
    /// Interrupt type used
    pub intr_type: u32,
}

/// A single profiling sample
#[derive(Debug, Clone, Copy)]
pub struct ProfSample {
    /// Program counter (instruction pointer)
    pub ip: u64,
    /// Stack pointer
    pub sp: u64,
    /// Timestamp (tick count)
    pub tick: u64,
}

/// Profiling state
pub struct SProfState {
    /// Whether profiling is active
    active: Mutex<bool>,
    /// Endpoint of profiled process
    target_ep: Mutex<Option<Endpoint>>,
    /// User-space pointer to control structure
    ctl_ptr: Mutex<u64>,
    /// User-space pointer to data buffer
    data_ptr: Mutex<u64>,
    /// Profiling samples buffer
    samples: Mutex<Vec<ProfSample>>,
    /// Profiling statistics
    info: Mutex<ProfInfo>,
    /// Lost samples counter
    lost_count: Mutex<u32>,
}

impl SProfState {
    pub const fn new() -> Self {
        Self {
            active: Mutex::new(false),
            target_ep: Mutex::new(None),
            ctl_ptr: Mutex::new(0),
            data_ptr: Mutex::new(0),
            samples: Mutex::new(Vec::new()),
            info: Mutex::new(ProfInfo {
                start_time: 0,
                end_time: 0,
                sample_count: 0,
                lost_samples: 0,
                frequency: 0,
                intr_type: 0,
            }),
            lost_count: Mutex::new(0),
        }
    }

    /// Initialize the profiling subsystem
    pub fn init(&self) {
        common::info!(
            "sprofile: subsystem online (max_samples={})",
            MAX_PROF_SAMPLES
        );
    }

    /// Start profiling
    pub fn start(
        &self,
        target_ep: Endpoint,
        ctl_ptr: u64,
        data_ptr: u64,
        frequency: u32,
        intr_type: ProfIntrType,
    ) -> Result<(), &'static str> {
        let mut active = self.active.lock();
        if *active {
            return Err("profiling already active");
        }

        // Reset samples
        let mut samples = self.samples.lock();
        samples.clear();
        samples.reserve(MAX_PROF_SAMPLES);

        // Reset info
        let mut info = self.info.lock();
        *info = ProfInfo {
            start_time: 0,
            end_time: 0,
            sample_count: 0,
            lost_samples: 0,
            frequency,
            intr_type: intr_type as u32,
        };

        // Reset lost count
        *self.lost_count.lock() = 0;

        // Store pointers
        *self.ctl_ptr.lock() = ctl_ptr;
        *self.data_ptr.lock() = data_ptr;
        *self.target_ep.lock() = Some(target_ep);

        *active = true;

        // Set up the interrupt source
        match intr_type {
            ProfIntrType::Rtc => {
                common::info!("sprofile: starting with RTC at {} Hz", frequency);
                // In a full implementation, we would configure the RTC interrupt
            }
            ProfIntrType::Nmi => {
                common::info!("sprofile: starting with NMI watchdog");
                // In a full implementation, we would configure the NMI watchdog
            }
            ProfIntrType::LocalApic => {
                common::info!("sprofile: starting with local APIC timer at {} Hz", frequency);
                // In a full implementation, we would configure the APIC timer
            }
        }

        Ok(())
    }

    /// Stop profiling
    pub fn stop(&self) -> Result<ProfInfo, &'static str> {
        let mut active = self.active.lock();
        if !*active {
            return Err("profiling not active");
        }

        *active = false;

        // Update end time
        {
            let mut info = self.info.lock();
            info.end_time = arch::read_timestamp();
            info.sample_count = self.samples.lock().len() as u32;
            info.lost_samples = *self.lost_count.lock();
        }

        let info = *self.info.lock();

        common::info!(
            "sprofile: stopped - {} samples ({} lost)",
            info.sample_count,
            info.lost_samples
        );

        Ok(info)
    }

    /// Record a profiling sample
    pub fn sample(&self, ip: u64, sp: u64) {
        if !*self.active.lock() {
            return;
        }

        let mut samples = self.samples.lock();
        let mut lost = self.lost_count.lock();

        if samples.len() < MAX_PROF_SAMPLES {
            let tick = arch::read_timestamp();
            samples.push(ProfSample { ip, sp, tick });
        } else {
            *lost += 1;
        }
    }

    /// Check if profiling is active
    pub fn is_active(&self) -> bool {
        *self.active.lock()
    }

    /// Get profiling samples
    pub fn get_samples(&self) -> Vec<ProfSample> {
        self.samples.lock().clone()
    }

    /// Get profiling info
    pub fn get_info(&self) -> ProfInfo {
        *self.info.lock()
    }

    /// Get control structure pointer
    pub fn get_ctl_ptr(&self) -> u64 {
        *self.ctl_ptr.lock()
    }

    /// Get data buffer pointer
    pub fn get_data_ptr(&self) -> u64 {
        *self.data_ptr.lock()
    }

    /// Get target endpoint
    pub fn get_target(&self) -> Option<Endpoint> {
        *self.target_ep.lock()
    }
}

impl Default for SProfState {
    fn default() -> Self {
        Self::new()
    }
}

// Global profiling state
static PROF_STATE: SProfState = SProfState::new();

/// Initialize the profiling subsystem
pub fn init() {
    PROF_STATE.init();
}

/// Get the global profiling state
pub fn state() -> &'static SProfState {
    &PROF_STATE
}

/// Start profiling
/// 
/// # Arguments
/// * `target_ep` - Endpoint of the process to profile
/// * `ctl_ptr` - User-space pointer to control structure
/// * `data_ptr` - User-space pointer to data buffer
/// * `frequency` - Sampling frequency in Hz
/// * `intr_type` - Type of interrupt to use for sampling
pub fn start_profiling(
    target_ep: Endpoint,
    ctl_ptr: u64,
    data_ptr: u64,
    frequency: u32,
    intr_type: ProfIntrType,
) -> Result<(), &'static str> {
    PROF_STATE.start(target_ep, ctl_ptr, data_ptr, frequency, intr_type)
}

/// Stop profiling and return statistics
pub fn stop_profiling() -> Result<ProfInfo, &'static str> {
    PROF_STATE.stop()
}

/// Record a sample during profiling interrupt
/// 
/// This function is called from the profiling interrupt handler
/// (RTC, NMI, or local APIC timer).
pub fn record_sample(ip: u64, sp: u64) {
    PROF_STATE.sample(ip, sp);
}

/// Check if profiling is active
pub fn is_active() -> bool {
    PROF_STATE.is_active()
}

/// Profiling interrupt handler
/// 
/// This function should be called from the profiling interrupt
/// handler (timer interrupt or NMI).
pub fn profile_interrupt_handler(ip: u64, sp: u64) {
    if is_active() {
        record_sample(ip, sp);
    }
}
