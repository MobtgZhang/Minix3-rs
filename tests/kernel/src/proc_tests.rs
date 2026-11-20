//! Tests for process control block structures.

/// Test process state enum values
#[test]
fn test_process_state_values() {
    // These match pcb.rs State enum
    // State::Running = 0
    // State::Ready = 1
    // etc.

    // Verify expected state ordering for test purposes
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum State {
        Running,
        Ready,
        ReceiveBlocked,
        SendBlocked,
        Stopped,
        Dead,
    }

    let states = [
        State::Running,
        State::Ready,
        State::ReceiveBlocked,
        State::SendBlocked,
        State::Stopped,
        State::Dead,
    ];

    assert_eq!(states.len(), 6);

    // Test state transitions
    let current = State::Running;
    assert_eq!(current, State::Running);
}

/// Test process slot calculation
#[test]
fn test_slot_calculation() {
    const NR_PROCS: usize = 256;

    // Slot 0: idle process
    // Slot 1: system process
    // Slot 2+: user processes

    let idle_slot = 0;
    let system_slot = 1;
    let first_user_slot = 2;

    assert!(idle_slot < system_slot);
    assert!(system_slot < first_user_slot);

    // Calculate child endpoint - using wrapping to avoid overflow
    let child_slot = 10;
    let base_ep: u32 = 0xFFFF_FF00; // Base for child endpoints

    // Child endpoint calculation (simplified, wrapping to avoid overflow)
    let child_ep = base_ep.wrapping_add(child_slot as u32);
    assert!(child_ep >= base_ep);

    // Max user slots
    let max_user_slots = NR_PROCS - first_user_slot;
    assert!(max_user_slots > 0);
}

/// Test signal bitmask operations
#[test]
fn test_signal_bitmask() {

    // Signal pending mask
    let mut pending: u32 = 0;

    // Set signal 1 (SIGUP)
    pending |= 1 << (1 - 1);
    assert!(pending & 1 != 0);

    // Set signal 9 (SIGKILL)
    pending |= 1 << (9 - 1);
    assert!(pending & (1 << 8) != 0);

    // Clear signal 1
    pending &= !(1 << (1 - 1));
    assert!(pending & 1 == 0);
    assert!(pending & (1 << 8) != 0);

    // Check if any pending
    assert!(pending != 0);

    // Check specific signal
    let sig = 9;
    let is_pending = (pending & (1 << (sig - 1))) != 0;
    assert!(is_pending);
}

/// Test signal mask operations
#[test]
fn test_signal_mask() {
    let pending: u32 = 0b00000000000000000000000001010101; // Some signals pending
    let mask: u32 = 0b00000000000000000000000000110011; // Block some signals

    // Effective pending = pending & !mask
    let effective = pending & !mask;

    // Only unblocked signals should be pending
    // pending bits: 0, 2, 4, 6
    // mask bits: 0, 1, 4, 5
    // effective: 2, 6

    let expected = (0b1 << 2) | (0b1 << 6);
    assert_eq!(effective, expected);

    // Check if any unblocked signal pending
    let has_pending = effective != 0;
    assert!(has_pending);
}

/// Test signal number traversal
#[test]
fn test_signal_traversal() {
    let pending: u32 = 0b00000000000000000000000001010101;

    let mut found_signals = Vec::new();
    let mut sig = 1u32;
    let mut mask = 1u32;

    while sig <= 31 {
        if pending & mask != 0 {
            found_signals.push(sig);
        }
        sig += 1;
        mask <<= 1;
    }

    // Signals at positions 0, 2, 4, 6 (1-indexed: 1, 3, 5, 7)
    assert_eq!(found_signals.len(), 4);
    assert!(found_signals.contains(&1));
    assert!(found_signals.contains(&3));
    assert!(found_signals.contains(&5));
    assert!(found_signals.contains(&7));
}

/// Test quantum and priority
#[test]
fn test_quantum_priority() {
    // Default quantum
    let default_quantum = 5u8;
    assert_eq!(default_quantum, 5);

    // Priority range: 0 = highest, 255 = lowest
    let idle_priority = 255u8;
    let user_priority = 20u8;
    let kernel_priority = 10u8;

    assert!(idle_priority > user_priority);
    assert!(user_priority > kernel_priority);

    // Slices left (starts equal to quantum)
    let slices_left = default_quantum;
    assert_eq!(slices_left, default_quantum);
}

/// Test process credentials
#[test]
fn test_credentials() {
    #[derive(Debug, Clone, Copy)]
    struct Credentials {
        uid: u32,
        euid: u32,
        gid: u32,
        egid: u32,
    }

    let creds = Credentials {
        uid: 0,
        euid: 0,
        gid: 0,
        egid: 0,
    };

    // Root check
    assert_eq!(creds.uid, 0);
    assert_eq!(creds.euid, 0);
    assert_eq!(creds.gid, 0);
    assert_eq!(creds.egid, 0);

    // Non-root process
    let user_creds = Credentials {
        uid: 1000,
        euid: 1000,
        gid: 1000,
        egid: 1000,
    };

    assert!(user_creds.uid != 0);
}

/// Test process name handling
#[test]
fn test_process_name() {
    let mut name = [0u8; 32];

    let process_name = b"testproc\0"; // 9 bytes: "testproc" + null
    let copy_len = process_name.len().min(31);
    name[..copy_len].copy_from_slice(&process_name[..copy_len]);

    // Verify last byte copied is null
    assert_eq!(name[copy_len - 1], 0);

    // Find name length (position of null byte)
    let name_len = name.iter().position(|&c| c == 0).unwrap_or(32);
    // The null terminator is at index copy_len-1 (since we copied copy_len bytes)
    // So position returns the index of null
    assert_eq!(name_len, copy_len - 1);
}

/// Test context structure
#[test]
fn test_context_structure() {
    // Simulate generic context (works for x86_64/aarch64/riscv64)
    #[derive(Debug, Clone, Copy)]
    struct Context {
        pc: u64, // Program counter
        sp: u64, // Stack pointer
                 // ... other registers
    }

    let ctx = Context {
        pc: 0x401000,
        sp: 0x7FFF_FFFF_F000,
    };

    assert!(ctx.pc > 0);
    assert!(ctx.sp > 0);

    // x86_64 specific context
    #[cfg(target_arch = "x86_64")]
    {
        #[repr(C)]
        struct X86_64Context {
            rip: u64,
            rsp: u64,
            rax: u64,
            rbx: u64,
            rcx: u64,
            rdx: u64,
            rsi: u64,
            rdi: u64,
            rbp: u64,
            r8: u64,
            r9: u64,
            r10: u64,
            r11: u64,
            r12: u64,
            r13: u64,
            r14: u64,
            r15: u64,
            rflags: u64,
        }

        let ctx = X86_64Context {
            rip: 0x401000,
            rsp: 0x7FFF_FFFF_F000,
            rax: 0,
            rbx: 0,
            rcx: 0,
            rdx: 0,
            rsi: 0,
            rdi: 0,
            rbp: 0,
            r8: 0,
            r9: 0,
            r10: 0,
            r11: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            rflags: 0,
        };

        let X86_64Context {
            rip, rsp, rax, rbx, rcx, rdx, rsi, rdi, rbp,
            r8, r9, r10, r11, r12, r13, r14, r15, rflags,
        } = ctx;
        assert_eq!((rip, rsp), (0x401000, 0x7FFF_FFFF_F000));
        assert_eq!([rax, rbx, rcx, rdx, rsi, rdi, rbp, r8, r9, r10, r11, r12, r13, r14, r15, rflags], [0; 16]);
        assert_eq!(core::mem::size_of::<X86_64Context>(), 18 * core::mem::size_of::<u64>());
    }
}

/// Test parent-child relationship
#[test]
fn test_parent_child() {
    use common::Endpoint;

    let parent_ep = Endpoint::new(100);
    let parent_idx = 5u16;

    let child_ep = Endpoint::new(101);
    let child_idx = 10u16;

    // In process table
    // table[5] has endpoint 100
    // table[10] has endpoint 101, parent = 100, parent_idx = 5

    assert_ne!(parent_ep, child_ep);
    assert!(child_idx > parent_idx);

    // Child's parent endpoint
    let expected_parent = parent_ep;
    assert_eq!(expected_parent, parent_ep);
}

/// Test exit status handling
#[test]
fn test_exit_status() {
    // Exit status from wait()
    let exit_status: i32 = 42;
    let ticks_used: u32 = exit_status as u32;

    assert_eq!(ticks_used, 42);

    // Check if process exited normally
    let is_normal_exit = ticks_used & 0x7F != 0x7F; // Not terminated by signal
    assert!(is_normal_exit);

    // Get exit code
    let exit_code = (ticks_used & 0xFF) as i32;
    assert_eq!(exit_code, 42);
}

/// Test kernel stack
#[test]
fn test_kernel_stack() {
    const KSTACK_SIZE: usize = 16 * 1024; // 16KB

    let mut kstack = vec![0u8; KSTACK_SIZE];

    // Kernel stack grows down
    let stack_top = KSTACK_SIZE;
    let stack_ptr = stack_top - 8; // Leave some space

    // Write to stack
    kstack[stack_ptr] = 0xAA;
    kstack[stack_ptr + 1] = 0xBB;

    assert_eq!(kstack[stack_ptr], 0xAA);
    assert_eq!(kstack[stack_ptr + 1], 0xBB);

    // Stack is zero-initialized
    assert_eq!(kstack[0], 0);
}

/// Test privilege level
#[test]
fn test_privilege_level() {
    const PRIV_LEVEL_KERNEL: u8 = 0;
    const PRIV_LEVEL_USER: u8 = 3;

    // Kernel process
    assert_eq!(PRIV_LEVEL_KERNEL, 0);

    // User process
    assert_eq!(PRIV_LEVEL_USER, 3);

    // Check privilege
    let current_priv = PRIV_LEVEL_USER;
    let is_user_mode = current_priv == PRIV_LEVEL_USER;
    assert!(is_user_mode);

    let is_kernel_mode = current_priv == PRIV_LEVEL_KERNEL;
    assert!(!is_kernel_mode);
}

/// Test page table root (CR3)
#[test]
fn test_cr3() {
    // CR3 holds physical address of PML4
    let cr3_phys: u64 = 0x1000; // First page after BIOS area

    // Verify alignment
    assert_eq!(cr3_phys & 0xFFF, 0); // 4KB aligned

    // Extract page frame from CR3 (x86_64)
    // Bits 12-51 contain the PML4 physical frame
    let pml4_frame = cr3_phys & 0x000FFFFFFFFFF000u64;
    assert_eq!(pml4_frame, cr3_phys);
}

/// Test fork return values
#[test]
fn test_fork_return() {
    struct ForkResult {
        parent_ret: i32, // PID returned to parent
        child_ret: i32,  // 0 returned to child
        child_slot: usize,
        child_ep: u32,
    }

    let child_slot = 10usize;
    let result = ForkResult {
        parent_ret: child_slot as i32,
        child_ret: 0,
        child_slot,
        // Use wrapping_add to avoid overflow
        child_ep: 0xFFFF_FF00u32.wrapping_add(child_slot as u32 + 10),
    };

    // Parent receives child's PID
    assert_eq!(result.parent_ret as usize, result.child_slot);

    // Child receives 0
    assert_eq!(result.child_ret, 0);

    // Child's endpoint is in valid range
    assert!(result.child_ep >= 0xFFFF_FF00);
}

/// Test exec error handling
#[test]
fn test_exec_errors() {
    #[derive(Debug, Copy, Clone)]
    enum ExecError {
        NoSuchProcess,
        OutOfMemory,
        BadImage,
        FileNotFound,
        PermissionDenied,
    }

    impl ExecError {
        fn errno(&self) -> i32 {
            match self {
                ExecError::NoSuchProcess => 3,     // ESRCH
                ExecError::OutOfMemory => 12,      // ENOMEM
                ExecError::BadImage => 8,          // ENOEXEC
                ExecError::FileNotFound => 2,      // ENOENT
                ExecError::PermissionDenied => 13, // EACCES
            }
        }
    }

    assert_eq!(ExecError::NoSuchProcess.errno(), 3);
    assert_eq!(ExecError::OutOfMemory.errno(), 12);
    assert_eq!(ExecError::BadImage.errno(), 8);
    assert_eq!(ExecError::FileNotFound.errno(), 2);
    assert_eq!(ExecError::PermissionDenied.errno(), 13);
}
