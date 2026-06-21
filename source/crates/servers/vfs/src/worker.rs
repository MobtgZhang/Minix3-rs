//! Worker thread pool implementation for VFS.
//!
//! This module implements a worker thread pool for handling concurrent I/O operations.
//! In the Minix3 architecture, the VFS server can use worker threads to handle
//! blocking operations asynchronously.

use spin::Mutex;
use common::error::Error;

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

/// A task to be executed by a worker thread
#[derive(Debug, Clone)]
pub struct Task {
    /// Unique task identifier
    pub id: u64,
    /// Task priority
    pub priority: TaskPriority,
    /// Task function (boxed for heap allocation)
    pub func: Option<Box<dyn FnOnce() + Send + 'static>>,
    /// User data pointer
    pub data: usize,
    /// Result of the task
    pub result: Mutex<Option<Result<(), Error>>>,
    /// Whether the task has completed
    pub completed: Mutex<bool>,
}

impl Task {
    /// Create a new task with a closure
    pub fn new<F>(id: u64, priority: TaskPriority, func: F) -> Self
    where
        F: FnOnce() + Send + 'static,
    {
        Self {
            id,
            priority,
            func: Some(Box::new(func)),
            data: 0,
            result: Mutex::new(None),
            completed: Mutex::new(false),
        }
    }

    /// Execute the task
    pub fn execute(&mut self) {
        if let Some(func) = self.func.take() {
            let result = (func)();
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
    pub state: WorkerState,
    /// Current task being executed
    pub current_task: Mutex<Option<u64>>,
    /// Number of tasks completed
    pub tasks_completed: Mutex<u64>,
}

impl WorkerThread {
    /// Create a new worker thread
    pub fn new(id: usize) -> Self {
        Self {
            id,
            state: WorkerState::Idle,
            current_task: Mutex::new(None),
            tasks_completed: Mutex::new(0),
        }
    }

    /// Mark the worker as busy with a task
    pub fn start_task(&self, task_id: u64) {
        self.state = WorkerState::Busy;
        *self.current_task.lock() = Some(task_id);
    }

    /// Mark the worker as idle
    pub fn finish_task(&self) {
        self.state = WorkerState::Idle;
        *self.current_task.lock() = None;
        *self.tasks_completed.lock() += 1;
    }

    /// Check if the worker is available
    pub fn is_available(&self) -> bool {
        self.state == WorkerState::Idle || self.state == WorkerState::Sleeping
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
    /// Pending tasks queue
    pending_tasks: Mutex<Vec<u64>>,
    /// Task storage
    tasks: Mutex<heapless::Vec<Task, MAX_PENDING_TASKS>>,
    /// Shutdown flag
    shutdown: Mutex<bool>,
    /// Next task ID
    next_task_id: Mutex<u64>,
    /// Total completed tasks
    completed_count: Mutex<u64>,
}

impl WorkerPool {
    /// Create a new worker pool
    pub fn new() -> Self {
        let mut workers = [const { None }; MAX_WORKERS];
        for i in 0..MAX_WORKERS {
            workers[i] = Some(WorkerThread::new(i));
        }

        Self {
            workers: Mutex::new(workers),
            pending_tasks: Mutex::new(Vec::new()),
            tasks: Mutex::new(heapless::Vec::new()),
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
    pub fn submit<F>(&self, priority: TaskPriority, func: F) -> Result<u64, Error>
    where
        F: FnOnce() + Send + 'static,
    {
        if *self.shutdown.lock() {
            return Err(Error::Inval);
        }

        let task_id = {
            let mut id = self.next_task_id.lock();
            let current = *id;
            *id = id.wrapping_add(1);
            current
        };

        let task = Task::new(task_id, priority, func);

        let mut tasks = self.tasks.lock();
        tasks.push(task).map_err(|_| Error::NoMem)?;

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

        // Get pending tasks
        let pending = {
            let mut p = self.pending_tasks.lock();
            let pending: Vec<u64> = p.drain(..).collect();
            pending
        };

        if pending.is_empty() {
            return;
        }

        // Try to assign tasks to workers
        for task_id in pending {
            let worker_idx = self.get_available_worker();
            if let Some(idx) = worker_idx {
                self.assign_task_to_worker(task_id, idx);
            } else {
                // No worker available, re-queue the task
                let mut pending = self.pending_tasks.lock();
                pending.push(task_id);
                break;
            }
        }
    }

    /// Assign a task to a worker
    fn assign_task_to_worker(&self, task_id: u64, worker_idx: usize) {
        let worker = {
            let workers = self.workers.lock();
            workers[worker_idx].as_ref().map(|w| w.clone())
        };

        if let Some(w) = worker {
            w.start_task(task_id);

            // Execute the task
            let mut tasks = self.tasks.lock();
            if let Some(task) = tasks.iter_mut().find(|t| t.id == task_id) {
                task.execute();
            }

            w.finish_task();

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
                match w.state {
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
pub fn submit_task<F>(priority: TaskPriority, func: F) -> Result<u64, Error>
where
    F: FnOnce() + Send + 'static,
{
    WORKER_POOL.submit(priority, func)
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
