//! Watchdog Timer Support
//!
//! This module implements the NMI watchdog functionality for detecting
//! kernel lockups. When enabled, it uses the performance monitoring
//! counters or local APIC to generate NMIs periodically. If the kernel
//! fails to respond (by updating a counter), it indicates a lockup.
//!
//! Reference: C Minix kernel/watchdog.c, arch/i386/arch_watchdog.c

use spin::Mutex;
use core::sync::atomic::{AtomicU64, AtomicBool, Ordering};

/// Watchdog state
pub struct WatchdogState {
    /// Whether the watchdog is active
    active: AtomicBool,
    /// Number of ticks (incremented by timer interrupt)
    ticks: AtomicU64,
    /// Last tick count seen by the watchdog check
    last_ticks: AtomicU64,
    /// Number of consecutive misses (lockup detection threshold)
    misses: AtomicU64,
    /// Threshold for lockup detection
    threshold: Mutex<u64>,
    /// Serial debug active flag (skip check if active)
    serial_debug_active: AtomicBool,
    /// Watchdog timeout callback
    timeout_callback: Mutex<Option<fn()>>,
}

impl WatchdogState {
    pub const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            ticks: AtomicU64::new(0),
            last_ticks: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            threshold: Mutex::new(10), // Default threshold: 10 missed checks
            serial_debug_active: AtomicBool::new(false),
            timeout_callback: Mutex::new(None),
        }
    }

    /// Initialize the watchdog subsystem
    pub fn init(&self) {
        common::info!("watchdog: subsystem online");
    }

    /// Start the watchdog timer
    /// 
    /// This enables the NMI watchdog or performance counter-based
    /// timer to detect kernel lockups.
    pub fn start(&self, threshold: u64) {
        if threshold > 0 {
            *self.threshold.lock() = threshold;
        }
        
        self.active.store(true, Ordering::SeqCst);
        self.ticks.store(0, Ordering::SeqCst);
        self.last_ticks.store(0, Ordering::SeqCst);
        self.misses.store(0, Ordering::SeqCst);
        
        common::info!(
            "watchdog: started (threshold={})",
            *self.threshold.lock()
        );
        
        // In a full implementation, we would configure:
        // - Intel: Performance counter overflow -> NMI
        // - AMD: Northbridge watchdog timer
        // - Local APIC timer for periodic interrupts
    }

    /// Stop the watchdog timer
    pub fn stop(&self) {
        self.active.store(false, Ordering::SeqCst);
        common::info!("watchdog: stopped");
    }

    /// Check if the watchdog is active
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// Increment the tick counter
    /// 
    /// This should be called from the timer interrupt handler
    /// to indicate the kernel is still responsive.
    pub fn tick(&self) {
        self.ticks.fetch_add(1, Ordering::SeqCst);
    }

    /// Check for lockup
    /// 
    /// This function is called from the NMI handler to check if
    /// the kernel has become unresponsive.
    /// 
    /// Returns true if a lockup is detected.
    pub fn check(&self) -> bool {
        if !self.active.load(Ordering::SeqCst) {
            return false;
        }
        
        // Skip check if serial debugging is active
        if self.serial_debug_active.load(Ordering::SeqCst) {
            return false;
        }
        
        let current_ticks = self.ticks.load(Ordering::SeqCst);
        let last_ticks = self.last_ticks.load(Ordering::SeqCst);
        
        if current_ticks != last_ticks {
            // Ticks are incrementing, kernel is responsive
            self.last_ticks.store(current_ticks, Ordering::SeqCst);
            
            if self.misses.load(Ordering::SeqCst) > 0 {
                common::info!("watchdog: kernel unlocked");
            }
            self.misses.store(0, Ordering::SeqCst);
            return false;
        }
        
        // No tick increment - potential lockup
        let misses = self.misses.fetch_add(1, Ordering::SeqCst) + 1;
        let threshold = *self.threshold.lock();
        
        if misses == 1 {
            common::warn!("watchdog: possible kernel lockup");
        }
        
        if misses >= threshold {
            self.handle_lockup();
            return true;
        }
        
        false
    }

    /// Handle detected lockup
    fn handle_lockup(&self) {
        common::error!("watchdog: KERNEL LOCKUP DETECTED!");
        
        // Call timeout callback if registered
        if let Some(callback) = *self.timeout_callback.lock() {
            callback();
        }
        
        // In a full implementation, we would:
        // 1. Dump kernel state (registers, stack trace)
        // 2. Attempt to reboot or halt
        // 3. Log the lockup for debugging
    }

    /// Set serial debug active state
    /// 
    /// When serial debugging is active, the watchdog should
    /// skip lockup checks to avoid false positives.
    pub fn set_serial_debug(&self, active: bool) {
        self.serial_debug_active.store(active, Ordering::SeqCst);
    }

    /// Check if serial debug is active
    pub fn is_serial_debug_active(&self) -> bool {
        self.serial_debug_active.load(Ordering::SeqCst)
    }

    /// Register a callback for lockup detection
    pub fn set_timeout_callback(&self, callback: Option<fn()>) {
        *self.timeout_callback.lock() = callback;
    }

    /// Get current miss count
    pub fn misses(&self) -> u64 {
        self.misses.load(Ordering::SeqCst)
    }
}

impl Default for WatchdogState {
    fn default() -> Self {
        Self::new()
    }
}

// Global watchdog state
static WATCHDOG_STATE: WatchdogState = WatchdogState::new();

/// Initialize the watchdog subsystem
pub fn init() {
    WATCHDOG_STATE.init();
}

/// Get the global watchdog state
pub fn state() -> &'static WatchdogState {
    &WATCHDOG_STATE
}

/// Start the watchdog timer
pub fn start(threshold: u64) {
    WATCHDOG_STATE.start(threshold);
}

/// Stop the watchdog timer
pub fn stop() {
    WATCHDOG_STATE.stop();
}

/// Check if watchdog is active
pub fn is_active() -> bool {
    WATCHDOG_STATE.is_active()
}

/// Report a tick (kernel is responsive)
pub fn tick() {
    WATCHDOG_STATE.tick();
}

/// Check for lockup (called from NMI handler)
pub fn check() -> bool {
    WATCHDOG_STATE.check()
}

/// NMI watchdog handler
/// 
/// This function is called when an NMI is triggered by the watchdog
/// timer (performance counter overflow or local APIC timer).
/// 
/// It checks if the kernel is still responsive by verifying that
/// the tick counter has been incremented.
/// 
/// Returns true if a lockup was detected.
pub fn nmi_watchdog_handler() -> bool {
    WATCHDOG_STATE.check()
}

/// Set serial debug mode
pub fn set_serial_debug(active: bool) {
    WATCHDOG_STATE.set_serial_debug(active);
}
