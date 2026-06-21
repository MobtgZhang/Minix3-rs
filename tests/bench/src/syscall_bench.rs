//! System Call Performance Benchmarks
//!
//! Measures the performance of various system calls.

#![cfg(bench)]
#![feature(test)]

extern crate test;

use common::syscall::SyscallNumber;

/// Measure the overhead of a simple "no-op" syscall
#[cfg(test)]
mod syscall_overhead {
    use test::Bencher;
    use common::syscall::SyscallNumber;

    /// Benchmark: syscall overhead (getpid-like call)
    #[bench]
    fn bench_syscall_getpid(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::GETPID as u64 => ret,
                    in("rdi") 0u64,
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    /// Benchmark: syscall with 1 argument
    #[bench]
    fn bench_syscall_one_arg(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::GETUID as u64 => ret,
                    in("rdi") 1000u64,
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    /// Benchmark: syscall with 6 arguments (maximum)
    #[bench]
    fn bench_syscall_six_args(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::COPY as u64 => ret,
                    in("rdi") 1u64,
                    in("rsi") 2u64,
                    in("rdx") 3u64,
                    in("r10") 4u64,
                    in("r8") 5u64,
                    in("r9") 6u64,
                );
                test::black_box(ret)
            });
        }
    }
}

/// Measure the performance of memory-related syscalls
#[cfg(test)]
mod memory_syscall_bench {
    use test::Bencher;
    use common::syscall::SyscallNumber;

    #[bench]
    fn bench_syscall_brk(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::BRK as u64 => ret,
                    in("rdi") 0u64, // Get current break
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_mmap(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::MMAP as u64 => ret,
                    in("rdi") 0u64,                    // addr
                    in("rsi") 4096u64,                 // length
                    in("rdx") 1u64,                     // prot (PROT_READ)
                    in("r10") 0x02u64,                 // flags (MAP_PRIVATE)
                    in("r8") 0xFFFFFFFFu64,             // fd (-1)
                    in("r9") 0u64,                     // offset
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_mprotect(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::MPROTECT as u64 => ret,
                    in("rdi") 0x1000u64,              // addr
                    in("rsi") 4096u64,                 // len
                    in("rdx") 1u64,                     // prot
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }
}

/// Measure the performance of file-related syscalls
#[cfg(test)]
mod file_syscall_bench {
    use test::Bencher;
    use common::syscall::SyscallNumber;

    #[bench]
    fn bench_syscall_open(b: &mut Bencher) {
        let path = b"/dev/null\0";

        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::OPEN as u64 => ret,
                    in("rdi") path.as_ptr() as u64,
                    in("rsi") 0u64, // O_RDONLY
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_close(b: &mut Bencher) {
        unsafe {
            // Use fd 0 (stdin) which should always be valid
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::CLOSE as u64 => ret,
                    in("rdi") 0u64, // fd
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_read(b: &mut Bencher) {
        let buf = [0u8; 64];

        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::READ as u64 => ret,
                    in("rdi") 0u64,                    // fd
                    in("rsi") buf.as_ptr() as u64,
                    in("rdx") 64u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_write(b: &mut Bencher) {
        let buf = [0u8; 64];

        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::WRITE as u64 => ret,
                    in("rdi") 1u64,                    // fd (stdout)
                    in("rsi") buf.as_ptr() as u64,
                    in("rdx") 64u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }
}

/// Measure the performance of IPC syscalls
#[cfg(test)]
mod ipc_syscall_bench {
    use test::Bencher;
    use common::syscall::SyscallNumber;
    use common::types::Message;

    #[bench]
    fn bench_syscall_sendrec(b: &mut Bencher) {
        let mut msg = Message::default();

        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::SENDREC as u64 => ret,
                    in("rdi") 0xFFFFFFFFu64,           // Invalid endpoint
                    in("rsi") (&mut msg as *mut Message) as u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_notify(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::NOTIFY as u64 => ret,
                    in("rdi") 0xFFFFFFFFu64,           // Invalid endpoint
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }
}

/// Measure the performance of signal syscalls
#[cfg(test)]
mod signal_syscall_bench {
    use test::Bencher;
    use common::syscall::SyscallNumber;

    #[bench]
    fn bench_syscall_sigaction(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::SIGACTION as u64 => ret,
                    in("rdi") 15u64,                   // SIGTERM
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_kill(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::KILL as u64 => ret,
                    in("rdi") 0x7FFFFFFFu64,           // Invalid PID
                    in("rsi") 0u64,                     // Signal 0 (check existence)
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }
}

/// Measure the performance of time-related syscalls
#[cfg(test)]
mod time_syscall_bench {
    use test::Bencher;
    use common::syscall::SyscallNumber;

    #[bench]
    fn bench_syscall_gettime(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::GETTIME as u64 => ret,
                    in("rdi") 0u64,
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }

    #[bench]
    fn bench_syscall_alarm(b: &mut Bencher) {
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") SyscallNumber::ALARM as u64 => ret,
                    in("rdi") 0u64,                     // No alarm
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }
}

/// Measure syscall dispatch overhead
#[cfg(test)]
mod dispatch_bench {
    use test::Bencher;

    #[bench]
    fn bench_syscall_dispatch(b: &mut Bencher) {
        // This measures the overhead of entering/exiting the kernel
        // when the syscall number is invalid (returns ENOSYS quickly)
        unsafe {
            b.iter(|| {
                let ret: i64;
                core::arch::asm!(
                    "syscall",
                    inout("rax") 9999u64 => ret,       // Invalid syscall number
                    in("rdi") 0u64,
                    in("rsi") 0u64,
                    in("rdx") 0u64,
                    in("r10") 0u64,
                    in("r8") 0u64,
                    in("r9") 0u64,
                );
                test::black_box(ret)
            });
        }
    }
}
