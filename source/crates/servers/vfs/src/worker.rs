//! Worker thread pool implementation for VFS.
//!
//! This module implements a worker thread pool for handling concurrent I/O operations.
//! In the Minix3 architecture, the VFS server can use worker threads to handle
//! blocking operations asynchronously.

use spin::Mutex;
use common::error::Error;
use alloc::vec::Vec;

/// Maximum number of worker threads
pub const MAX_WORKERS: usize = 8;

/// Maximum number of pending tasks
pub const MAX_PENDING_TASKS: usize = 64;

/// Task priority levels
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskPriority {
    Low = 0,
    Normal = 1,
    High = 2,
    Critical = 3,
}

/// Worker thread state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerState {
    Idle,
    Busy,
    Sleeping,
    Terminated,
}

/// Body of a deferred VFS task.
///
/// VFS runs without a heap allocator, so a task body is a plain function
/// pointer with one context word instead of a boxed closure.
pub type TaskFn = fn(ctx: usize) -> Result<(), Error>;

/// A task to be executed by a worker thread
#[derive(Debug)]
pub struct Task {
    /// Unique task identifier
    pub id: u64,
    /// Task priority
    pub priority: TaskPriority,
    /// Task function
    pub func: Option<TaskFn>,
    /// Context word handed to the task function
    pub ctx: usize,
    /// Result of the task
    pub result: Mutex<Option<Result<(), Error>>>,
    /// Whether the task has completed
    pub completed: Mutex<bool>,
}

impl Task {
    /// Create a new task from a task function and its context word
    pub const fn new(id: u64, priority: TaskPriority, func: TaskFn, ctx: usize) -> Self {
        Self {
            id,
            priority,
            func: Some(func),
            ctx,
            result: Mutex::new(None),
            completed: Mutex::new(false),
        }
    }

    /// Execute the task
    pub fn execute(&mut self) {
        if let Some(func) = self.func.take() {
            let result = func(self.ctx);
            *self.result.lock() = Some(result);
            *self.completed.lock() = true;
        }
    }

    /// Check if task is completed
    pub fn is_completed(&self) -> bool {
        *self.completed.lock()
    }

    /// Get the task result
    pub fn get_result(&self) -> Option<Result<(), Error>> {
        self.result.lock().clone()
    }
}

/// A worker thread in the pool
#[derive(Debug)]
pub struct WorkerThread {
    /// Worker identifier
    pub id: usize,
    /// Current state
    pub state: Mutex<WorkerState>,
    /// Current task being executed
    pub current_task: Mutex<Option<u64>>,
    /// Number of tasks completed
    pub tasks_completed: Mutex<u64>,
}

impl WorkerThread {
    /// Create a new worker thread
    pub const fn new(id: usize) -> Self {
        Self {
            id,
            state: Mutex::new(WorkerState::Idle),
            current_task: Mutex::new(None),
            tasks_completed: Mutex::new(0),
        }
    }

    /// Mark the worker as busy with a task
    pub fn start_task(&self, task_id: u64) {
        *self.state.lock() = WorkerState::Busy;
        *self.current_task.lock() = Some(task_id);
    }

    /// Mark the worker as idle
    pub fn finish_task(&self) {
        *self.state.lock() = WorkerState::Idle;
        *self.current_task.lock() = None;
        *self.tasks_completed.lock() += 1;
    }

    /// Check if the worker is available
    pub fn is_available(&self) -> bool {
        matches!(*self.state.lock(), WorkerState::Idle | WorkerState::Sleeping)
    }
}

/// Worker pool statistics
#[derive(Debug, Default)]
pub struct WorkerPoolStats {
    pub total_workers: usize,
    pub active_workers: usize,
    pub idle_workers: usize,
    pub busy_workers: usize,
    pub pending_tasks: usize,
    pub completed_tasks: u64,
}

/// The worker thread pool
pub struct WorkerPool {
    /// Worker threads
    workers: Mutex<[Option<WorkerThread>; MAX_WORKERS]>,
    /// Pending tasks queue (FIFO, oldest first)
    pending_tasks: Mutex<Vec<u64>>,
    /// Task storage
    tasks: Mutex<Vec<Task>>,
    /// Shutdown flag
    shutdown: Mutex<bool>,
    /// Next task ID
    next_task_id: Mutex<u64>,
    /// Total completed tasks
    completed_count: Mutex<u64>,
}

impl WorkerPool {
    /// Create a new worker pool
    pub const fn new() -> Self {
        let mut workers = [const { None }; MAX_WORKERS];
        let mut i = 0;
        while i < MAX_WORKERS {
            workers[i] = Some(WorkerThread::new(i));
            i += 1;
        }

        Self {
            workers: Mutex::new(workers),
            pending_tasks: Mutex::new(Vec::new()),
            tasks: Mutex::new(Vec::new()),
            shutdown: Mutex::new(false),
            next_task_id: Mutex::new(1),
            completed_count: Mutex::new(0),
        }
    }

    /// Initialize the worker pool
    pub fn init(&self) {
        common::info!(
            "vfs: worker pool initialized (max_workers={}, max_tasks={})",
            MAX_WORKERS,
            MAX_PENDING_TASKS
        );
    }

    /// Submit a task to the pool
    pub fn submit(&self, priority: TaskPriority, func: TaskFn, ctx: usize) -> Result<u64, Error> {
        if *self.shutdown.lock() {
            return Err(Error::Inval);
        }

        let task_id = {
            let mut id = self.next_task_id.lock();
            let current = *id;
            *id = id.wrapping_add(1);
            current
        };

        let task = Task::new(task_id, priority, func, ctx);

        let mut tasks = self.tasks.lock();
        tasks.push(task);
        drop(tasks);

        let mut pending = self.pending_tasks.lock();
        pending.push(task_id);

        common::debug!("vfs: task {} submitted (priority={:?})", task_id, priority);

        Ok(task_id)
    }

    /// Wait for a specific task to complete
    pub fn wait_for_task(&self, task_id: u64) -> Result<(), Error> {
        loop {
            let tasks = self.tasks.lock();
            if let Some(task) = tasks.iter().find(|t| t.id == task_id) {
                if task.is_completed() {
                    return task.get_result().unwrap_or(Ok(()));
                }
            }
            drop(tasks);

            // In a real implementation, we would sleep here
            // For now, just return immediately
            return Err(Error::Again);
        }
    }

    /// Try to get an available worker
    fn get_available_worker(&self) -> Option<usize> {
        let workers = self.workers.lock();
        for (i, worker) in workers.iter().enumerate() {
            if let Some(ref w) = worker {
                if w.is_available() {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Process pending tasks
    pub fn process_pending(&self) {
        if *self.shutdown.lock() {
            return;
        }

        // Try to assign tasks to workers, oldest first. Tasks that cannot be
        // placed stay in the queue and are retried on the next call.
        let mut requeued = false;
        while !requeued {
            let task_id = {
                let mut p = self.pending_tasks.lock();
                if p.is_empty() {
                    break;
                }
                p.remove(0)
            };

            match self.get_available_worker() {
                Some(idx) => self.assign_task_to_worker(task_id, idx),
                None => {
                    // No worker available: put the task back at the front.
                    let mut p = self.pending_tasks.lock();
                    if p.len() >= MAX_PENDING_TASKS {
                        common::warn!("vfs: dropped task {} (pending queue full)", task_id);
                    } else {
                        p.insert(0, task_id);
                    }
                    requeued = true;
                }
            }
        }
    }

    /// Assign a task to a worker
    fn assign_task_to_worker(&self, task_id: u64, worker_idx: usize) {
        // Claim the worker before dropping the table lock so that two
        // concurrent dispatches cannot pick the same one.
        {
            let workers = self.workers.lock();
            let Some(w) = workers[worker_idx].as_ref() else {
                return;
            };
            w.start_task(task_id);
        }

        // Run the task. Executed with the worker table unlocked so that other
        // workers stay usable while this one is busy.
        let executed = {
            let mut tasks = self.tasks.lock();
            match tasks.iter_mut().find(|t| t.id == task_id) {
                Some(task) => {
                    task.execute();
                    true
                }
                None => false,
            }
        };

        {
            let workers = self.workers.lock();
            if let Some(w) = workers[worker_idx].as_ref() {
                w.finish_task();
            }
        }

        if executed {
            *self.completed_count.lock() += 1;
            common::debug!("vfs: task {} completed", task_id);
        }
    }

    /// Get pool statistics
    pub fn get_stats(&self) -> WorkerPoolStats {
        let workers = self.workers.lock();
        let pending = self.pending_tasks.lock();
        let completed = *self.completed_count.lock();

        let mut active = 0;
        let mut idle = 0;
        let mut busy = 0;

        for worker in workers.iter() {
            if let Some(ref w) = worker {
                match *w.state.lock() {
                    WorkerState::Idle | WorkerState::Sleeping => idle += 1,
                    WorkerState::Busy => busy += 1,
                    WorkerState::Terminated => {}
                }
                active += 1;
            }
        }

        WorkerPoolStats {
            total_workers: MAX_WORKERS,
            active_workers: active,
            idle_workers: idle,
            busy_workers: busy,
            pending_tasks: pending.len(),
            completed_tasks: completed,
        }
    }

    /// Shutdown the worker pool
    pub fn shutdown(&self) {
        *self.shutdown.lock() = true;
        common::info!("vfs: worker pool shutting down");
    }
}

impl Default for WorkerPool {
    fn default() -> Self {
        Self::new()
    }
}

// Global worker pool instance
static WORKER_POOL: WorkerPool = WorkerPool::new();

/// Initialize the global worker pool
pub fn init() {
    WORKER_POOL.init();
}

/// Submit a task to the global worker pool
pub fn submit_task(priority: TaskPriority, func: TaskFn, ctx: usize) -> Result<u64, Error> {
    WORKER_POOL.submit(priority, func, ctx)
}

/// Wait for a task to complete
pub fn wait_for_task(task_id: u64) -> Result<(), Error> {
    WORKER_POOL.wait_for_task(task_id)
}

/// Process pending tasks in the global pool
pub fn process_pending() {
    WORKER_POOL.process_pending();
}

/// Get worker pool statistics
pub fn get_stats() -> WorkerPoolStats {
    WORKER_POOL.get_stats()
}

/// Shutdown the global worker pool
pub fn shutdown() {
    WORKER_POOL.shutdown();
}
