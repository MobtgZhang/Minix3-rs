//! Scheduler Performance Benchmarks
//!
//! Measures the performance of process scheduling operations.

#![cfg(bench)]
#![feature(test)]

extern crate test;

/// Process states for scheduling tests
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum ProcessState {
    Empty = 0,
    Ready = 1,
    Running = 2,
    Waiting = 3,
    Sleeping = 4,
    Stopped = 5,
    Zombie = 6,
}

/// Simple scheduler simulation
struct SimpleScheduler {
    /// Process table
    table: [Option<ProcessState>; 64],
    /// Current running process index
    current: usize,
    /// Number of processes
    count: usize,
}

impl SimpleScheduler {
    fn new() -> Self {
        Self {
            table: [const { None }; 64],
            current: 0,
            count: 0,
        }
    }

    /// Add a new process
    fn add_process(&mut self, state: ProcessState) -> usize {
        for i in 0..self.table.len() {
            if self.table[i].is_none() {
                self.table[i] = Some(state);
                self.count += 1;
                return i;
            }
        }
        usize::MAX // Table full
    }

    /// Remove a process
    fn remove_process(&mut self, idx: usize) {
        if self.table[idx].is_some() {
            self.table[idx] = None;
            self.count -= 1;
        }
    }

    /// Find next ready process (round-robin)
    fn find_next(&self, current: usize) -> usize {
        let start = (current + 1) % self.table.len();
        for i in 0..self.table.len() {
            let idx = (start + i) % self.table.len();
            if self.table[idx] == Some(ProcessState::Ready) {
                return idx;
            }
        }
        current // No ready process, stay on current
    }

    /// Schedule next process
    fn schedule(&mut self) -> usize {
        let next = self.find_next(self.current);
        if next != self.current {
            // Context switch
            if let Some(ref mut state) = self.table[self.current] {
                if *state == ProcessState::Running {
                    *state = ProcessState::Ready;
                }
            }
            self.table[next] = Some(ProcessState::Running);
            self.current = next;
        }
        next
    }
}

/// Measure scheduler overhead
#[cfg(test)]
mod scheduler_bench {
    use test::Bencher;
    use super::*;

    /// Benchmark: process table search
    #[bench]
    fn bench_find_ready_process(b: &mut Bencher) {
        let mut scheduler = SimpleScheduler::new();

        // Add some processes
        for i in 0..32 {
            let state = if i % 4 == 0 {
                ProcessState::Ready
            } else {
                ProcessState::Waiting
            };
            scheduler.add_process(state);
        }

        b.iter(|| {
            let next = scheduler.find_next(0);
            test::black_box(next)
        });
    }

    /// Benchmark: full schedule operation
    #[bench]
    fn bench_schedule(b: &mut Bencher) {
        let mut scheduler = SimpleScheduler::new();

        // Add processes
        for i in 0..16 {
            scheduler.add_process(if i % 2 == 0 { ProcessState::Ready } else { ProcessState::Waiting });
        }

        b.iter(|| {
            let next = scheduler.schedule();
            test::black_box(next)
        });
    }

    /// Benchmark: add/remove process
    #[bench]
    fn bench_add_remove(b: &mut Bencher) {
        b.iter(|| {
            let mut scheduler = SimpleScheduler::new();

            // Add processes
            for i in 0..32 {
                scheduler.add_process(ProcessState::Ready);
            }

            // Remove processes
            for i in (0..32).step_by(2) {
                scheduler.remove_process(i);
            }

            test::black_box(scheduler.count)
        });
    }

    /// Benchmark: empty schedule (no processes)
    #[bench]
    fn bench_schedule_empty(b: &mut Bencher) {
        let mut scheduler = SimpleScheduler::new();

        b.iter(|| {
            scheduler.table[0] = Some(ProcessState::Running);
            let next = scheduler.schedule();
            test::black_box(next)
        });
    }

    /// Benchmark: schedule with many processes
    #[bench]
    fn bench_schedule_many(b: &mut Bencher) {
        let mut scheduler = SimpleScheduler::new();

        // Add maximum processes
        for _ in 0..64 {
            scheduler.add_process(ProcessState::Ready);
        }

        b.iter(|| {
            let next = scheduler.schedule();
            test::black_box(next)
        });
    }
}

/// Measure context switch overhead
#[cfg(test)]
mod context_switch_bench {
    use test::Bencher;

    /// Simulated register save/restore
    #[inline(always)]
    fn save_context(ctx: &mut [u64; 16]) {
        unsafe {
            core::arch::asm!(
                "mov [rdi + 0], rax",
                "mov [rdi + 8], rbx",
                "mov [rdi + 16], rcx",
                "mov [rdi + 24], rdx",
                "mov [rdi + 32], rsi",
                "mov [rdi + 40], rdi",
                "mov [rdi + 48], rbp",
                "mov [rdi + 56], r8",
                "mov [rdi + 64], r9",
                "mov [rdi + 72], r10",
                "mov [rdi + 80], r11",
                "mov [rdi + 88], r12",
                "mov [rdi + 96], r13",
                "mov [rdi + 104], r14",
                "mov [rdi + 112], r15",
                "mov [rdi + 120], rsp",
                in("rdi") ctx.as_mut_ptr(),
            );
        }
    }

    #[inline(always)]
    fn restore_context(ctx: &[u64; 16]) {
        unsafe {
            core::arch::asm!(
                "mov rax, [rdi + 0]",
                "mov rbx, [rdi + 8]",
                "mov rcx, [rdi + 16]",
                "mov rdx, [rdi + 24]",
                "mov rsi, [rdi + 32]",
                "mov rdi, [rdi + 40]",
                "mov rbp, [rdi + 48]",
                "mov r8, [rdi + 56]",
                "mov r9, [rdi + 64]",
                "mov r10, [rdi + 72]",
                "mov r11, [rdi + 80]",
                "mov r12, [rdi + 88]",
                "mov r13, [rdi + 96]",
                "mov r14, [rdi + 104]",
                "mov r15, [rdi + 112]",
                "mov rsp, [rdi + 120]",
                in("rdi") ctx.as_ptr(),
            );
        }
    }

    /// Benchmark: context switch overhead
    #[bench]
    fn bench_context_switch(b: &mut Bencher) {
        let mut ctx_a = [0u64; 16];
        let mut ctx_b = [0u64; 16];

        b.iter(|| {
            // Save current context
            save_context(&mut ctx_a);
            // Simulate some work
            let _ = core::hint::black_box(ctx_a[0]);
            // Restore other context
            restore_context(&ctx_b);
        });
    }

    /// Benchmark: register save only
    #[bench]
    fn bench_save_registers(b: &mut Bencher) {
        let mut ctx = [0u64; 16];

        b.iter(|| {
            save_context(&mut ctx);
            test::black_box(ctx[0]);
        });
    }

    /// Benchmark: register restore only
    #[bench]
    fn bench_restore_registers(b: &mut Bencher) {
        let ctx = [0u64; 16];

        b.iter(|| {
            restore_context(&ctx);
        });
    }
}

/// Measure priority queue operations
#[cfg(test)]
mod priority_bench {
    use test::Bencher;

    /// Simple priority queue implementation
    struct PriorityQueue {
        items: Vec<(u32, usize)>, // (priority, process_id)
    }

    impl PriorityQueue {
        fn new() -> Self {
            Self { items: Vec::new() }
        }

        fn push(&mut self, priority: u32, pid: usize) {
            self.items.push((priority, pid));
            self.bubble_up(self.items.len() - 1);
        }

        fn pop(&mut self) -> Option<(u32, usize)> {
            if self.items.is_empty() {
                return None;
            }
            let result = self.items[0];
            let last = self.items.pop().unwrap();
            if !self.items.is_empty() {
                self.items[0] = last;
                self.bubble_down(0);
            }
            Some(result)
        }

        fn bubble_up(&mut self, mut idx: usize) {
            while idx > 0 {
                let parent = (idx - 1) / 2;
                if self.items[idx].0 < self.items[parent].0 {
                    self.items.swap(idx, parent);
                    idx = parent;
                } else {
                    break;
                }
            }
        }

        fn bubble_down(&mut self, mut idx: usize) {
            loop {
                let left = 2 * idx + 1;
                let right = 2 * idx + 2;
                let mut smallest = idx;

                if left < self.items.len() && self.items[left].0 < self.items[smallest].0 {
                    smallest = left;
                }
                if right < self.items.len() && self.items[right].0 < self.items[smallest].0 {
                    smallest = right;
                }

                if smallest != idx {
                    self.items.swap(idx, smallest);
                    idx = smallest;
                } else {
                    break;
                }
            }
        }
    }

    /// Benchmark: priority queue push
    #[bench]
    fn bench_priority_push(b: &mut Bencher) {
        b.iter(|| {
            let mut pq = PriorityQueue::new();
            for i in 0..100 {
                pq.push(i, i);
            }
            test::black_box(pq.items.len());
        });
    }

    /// Benchmark: priority queue pop
    #[bench]
    fn bench_priority_pop(b: &mut Bencher) {
        b.iter(|| {
            let mut pq = PriorityQueue::new();
            for i in 0..100 {
                pq.push(i, i);
            }
            let mut sum = 0usize;
            while let Some((_, pid)) = pq.pop() {
                sum = sum.wrapping_add(pid);
            }
            test::black_box(sum);
        });
    }

    /// Benchmark: priority queue mixed operations
    #[bench]
    fn bench_priority_mixed(b: &mut Bencher) {
        b.iter(|| {
            let mut pq = PriorityQueue::new();
            for i in 0..50 {
                pq.push(i, i);
            }
            for i in 50..100 {
                let _ = pq.pop();
                pq.push(i, i);
            }
            test::black_box(pq.items.len());
        });
    }
}

/// Measure timer operations
#[cfg(test)]
mod timer_bench {
    use test::Bencher;

    /// Benchmark: rdtsc instruction
    #[bench]
    fn bench_rdtsc(b: &mut Bencher) {
        b.iter(|| {
            let tsc: u64;
            unsafe {
                core::arch::asm!(
                    "rdtsc",
                    out("rax") tsc,
                    out("rdx") _,
                );
            }
            test::black_box(tsc)
        });
    }

    /// Benchmark: rdtscp instruction
    #[bench]
    fn bench_rdtscp(b: &mut Bencher) {
        b.iter(|| {
            let tsc: u64;
            unsafe {
                core::arch::asm!(
                    "rdtscp",
                    out("rax") tsc,
                    out("rdx") _,
                    out("rcx") _,
                );
            }
            test::black_box(tsc)
        });
    }

    /// Benchmark: CPUID (serializing instruction)
    #[bench]
    fn bench_cpuid(b: &mut Bencher) {
        b.iter(|| {
            let eax: u32;
            let ebx: u32;
            let ecx: u32;
            let edx: u32;
            unsafe {
                core::arch::asm!(
                    "cpuid",
                    inout("eax") 0u32 => eax,
                    out("ebx") ebx,
                    out("ecx") ecx,
                    out("edx") edx,
                );
            }
            test::black_box((eax, ebx, ecx, edx))
        });
    }
}
