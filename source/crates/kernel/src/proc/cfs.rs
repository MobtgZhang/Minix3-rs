//! CFS (Completely Fair Scheduler) implementation
//!
//! CFS is a "fair" scheduler that tries to give each process an equal share
//! of CPU time. Instead of fixed time slices, CFS tracks "virtual runtime"
//! (vruntime) which represents how much CPU time a process has received.
//! The process with the lowest vruntime is selected to run next.

#![no_std]

use spin::Mutex;
use core::cmp::Ordering;

/// CFS scheduling constants
pub const CFS_BASE_WEIGHT: u32 = 1024;  // nice 0 weight
pub const CFS_NICE_0_LOAD: u64 = 1_000_000_000; // 1 second in ns

/// Minimum granularity to prevent excessive context switching
pub const CFS_MIN_GRANULARITY: u64 = 1_000_000; // 1ms in ns
/// Target latency - target time to run all runnable processes once
pub const CFS_PERIOD: u64 = 10_000_000; // 10ms in ns

/// Per-CPU CFS run queue
pub struct CfsRunqueue {
    /// Tree of runnable processes (stored as simple array for no_std)
    /// Format: [(slot_index, vruntime), ...]
    entries: [(usize, u64); 64],
    /// Number of entries in the tree
    count: usize,
    /// Minimum vruntime in the queue (for lag calculation)
    min_vruntime: u64,
}

impl CfsRunqueue {
    pub const fn new() -> Self {
        Self {
            entries: [(0, 0); 64],
            count: 0,
            min_vruntime: 0,
        }
    }

    /// Insert a process into the CFS tree
    /// Inserted by vruntime (ascending order)
    pub fn insert(&mut self, slot: usize, vruntime: u64) {
        if self.count >= 64 {
            return; // Queue full
        }

        // Find position to insert (maintain sorted order)
        let mut pos = self.count;
        for i in 0..self.count {
            if self.entries[i].1 > vruntime {
                pos = i;
                break;
            }
        }

        // Shift entries to make room
        for i in (pos..self.count).rev() {
            self.entries[i + 1] = self.entries[i];
        }

        self.entries[pos] = (slot, vruntime);
        self.count += 1;

        // Update min_vruntime
        if self.count == 1 || vruntime < self.min_vruntime {
            self.min_vruntime = vruntime;
        }
    }

    /// Remove a process from the CFS tree
    pub fn remove(&mut self, slot: usize) {
        for i in 0..self.count {
            if self.entries[i].0 == slot {
                // Shift entries down
                for j in i..self.count - 1 {
                    self.entries[j] = self.entries[j + 1];
                }
                self.count -= 1;

                // Recalculate min_vruntime
                self.min_vruntime = u64::MAX;
                for i in 0..self.count {
                    if self.entries[i].1 < self.min_vruntime {
                        self.min_vruntime = self.entries[i].1;
                    }
                }
                return;
            }
        }
    }

    /// Pick the next process to run (lowest vruntime)
    pub fn pick_next(&self) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        Some(self.entries[0].0)
    }

    /// Update vruntime for a process (when it's running)
    pub fn update_vruntime(&mut self, slot: usize, new_vruntime: u64) {
        for i in 0..self.count {
            if self.entries[i].0 == slot {
                self.entries[i].1 = new_vruntime;
                break;
            }
        }

        // Re-sort by vruntime (simple bubble sort for small arrays)
        for i in 0..self.count {
            for j in 0..self.count - 1 {
                if self.entries[j].1 > self.entries[j + 1].1 {
                    self.entries.swap(j, j + 1);
                }
            }
        }

        // Update min_vruntime
        self.min_vruntime = if self.count > 0 {
            self.entries[0].1
        } else {
            0
        };
    }

    /// Get the number of runnable processes
    pub fn len(&self) -> usize {
        self.count
    }

    /// Check if the queue is empty
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Get min vruntime
    pub fn get_min_vruntime(&self) -> u64 {
        self.min_vruntime
    }

    /// Get vruntime for a slot
    pub fn get_vruntime(&self, slot: usize) -> Option<u64> {
        for i in 0..self.count {
            if self.entries[i].0 == slot {
                return Some(self.entries[i].1);
            }
        }
        None
    }

    /// Check if a slot is in the queue
    pub fn contains(&self, slot: usize) -> bool {
        for i in 0..self.count {
            if self.entries[i].0 == slot {
                return true;
            }
        }
        false
    }
}

/// Global CFS runqueues (one per CPU)
static CFS_RUNQUEUES: [Mutex<CfsRunqueue>; 4] = [
    const { Mutex::new(CfsRunqueue::new()) },
    const { Mutex::new(CfsRunqueue::new()) },
    const { Mutex::new(CfsRunqueue::new()) },
    const { Mutex::new(CfsRunqueue::new()) },
];

/// Add a process to CFS runqueue
pub fn enqueue(cpu: usize, slot: usize, vruntime: u64) {
    if cpu < 4 {
        let mut rq = CFS_RUNQUEUES[cpu].lock();
        rq.insert(slot, vruntime);
        common::info!("cfs: enqueue slot={} vruntime={} on cpu={}", slot, vruntime, cpu);
    }
}

/// Remove a process from CFS runqueue
pub fn dequeue(cpu: usize, slot: usize) {
    if cpu < 4 {
        let mut rq = CFS_RUNQUEUES[cpu].lock();
        rq.remove(slot);
        common::info!("cfs: dequeue slot={} from cpu={}", slot, cpu);
    }
}

/// Pick the next process to run using CFS
pub fn cfs_pick_next(cpu: usize) -> Option<usize> {
    if cpu < 4 {
        let rq = CFS_RUNQUEUES[cpu].lock();
        let result = rq.pick_next();
        if let Some(slot) = result {
            common::info!("cfs: pick_next cpu={} -> slot={}", cpu, slot);
        }
        result
    } else {
        None
    }
}

/// Update vruntime for current process
pub fn cfs_update_curr(cpu: usize, slot: usize, new_vruntime: u64) {
    if cpu < 4 {
        let mut rq = CFS_RUNQUEUES[cpu].lock();
        rq.update_vruntime(slot, new_vruntime);
    }
}

/// Check if a slot is runnable on this CPU
pub fn is_runnable(cpu: usize, slot: usize) -> bool {
    if cpu < 4 {
        let rq = CFS_RUNQUEUES[cpu].lock();
        rq.contains(slot)
    } else {
        false
    }
}

/// Get queue length for a CPU
pub fn queue_len(cpu: usize) -> usize {
    if cpu < 4 {
        let rq = CFS_RUNQUEUES[cpu].lock();
        rq.len()
    } else {
        0
    }
}

/// Calculate time slice based on weight
/// Returns time in nanoseconds
pub fn calc_slice(weight: u32, total_weight: u32) -> u64 {
    // Prevent division by zero
    if total_weight == 0 {
        return CFS_MIN_GRANULARITY;
    }

    // Scale the period based on number of tasks
    let nr = queue_len(0).max(1) as u64;
    let period = CFS_PERIOD * nr;

    // Calculate slice based on weight ratio
    let slice = (period as u128 * weight as u128 / total_weight as u128) as u64;

    // Ensure minimum granularity
    slice.max(CFS_MIN_GRANULARITY)
}
