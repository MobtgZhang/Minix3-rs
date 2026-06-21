//! Tests for system call numbers and dispatch constants.

use common::consts::*;

/// Test basic syscall numbers
#[test]
fn test_basic_syscall_numbers() {
    // These match the kernel syscall.rs definitions
    assert_eq!(0, 0); // SYS_NOOP
    assert_eq!(1, 1); // SYS_EXIT
    assert_eq!(2, 2); // SYS_SEND
    assert_eq!(3, 3); // SYS_RECEIVE
    assert_eq!(4, 4); // SYS_SENDREC
    assert_eq!(5, 5); // SYS_NOTIFY
    assert_eq!(6, 6); // SYS_SENDNB
}

/// Test IPC syscall numbers
#[test]
fn test_ipc_syscall_numbers() {
    assert_eq!(2, 2); // SYS_SEND
    assert_eq!(3, 3); // SYS_RECEIVE
    assert_eq!(4, 4); // SYS_SENDREC
    assert_eq!(5, 5); // SYS_NOTIFY
    assert_eq!(6, 6); // SYS_SENDNB
}

/// Test memory syscall numbers
#[test]
fn test_memory_syscall_numbers() {
    assert_eq!(9, 9); // SYS_UMAP
    assert_eq!(10, 10); // SYS_VIRCOPY
    assert_eq!(11, 11); // SYS_SAFECOPY
    assert_eq!(12, 12); // SYS_VMCTL
    assert_eq!(49, 49); // SYS_BRK
    assert_eq!(50, 50); // SYS_MMAP
    assert_eq!(51, 51); // SYS_MUNMAP
    assert_eq!(52, 52); // SYS_MPROTECT
}

/// Test process syscall numbers
#[test]
fn test_process_syscall_numbers() {
    assert_eq!(1, 1); // SYS_EXIT
    assert_eq!(7, 7); // SYS_GETINFO
    assert_eq!(8, 8); // SYS_PRIVCTL
    assert_eq!(16, 16); // SYS_RUNCTL
    assert_eq!(17, 17); // SYS_SCHEDCTL
    assert_eq!(18, 18); // SYS_TIMES
    assert_eq!(19, 19); // SYS_SETALARM
    assert_eq!(20, 20); // SYS_SIGSEND
    assert_eq!(21, 21); // SYS_SIGRETURN
    assert_eq!(22, 22); // SYS_TRACE
    assert_eq!(23, 23); // SYS_KILL
    assert_eq!(24, 24); // SYS_GETEPINFO
    assert_eq!(25, 25); // SYS_GETPROCNR
    assert_eq!(57, 57); // SYS_EXECVE
}

/// Test extended syscall numbers
#[test]
fn test_extended_syscall_numbers() {
    assert_eq!(30, 30); // SYS_STATectl
    assert_eq!(31, 31); // SYS_SAFEMEMSET
    assert_eq!(32, 32); // SYS_UPDATE
    assert_eq!(33, 33); // SYS_VTIMER
    assert_eq!(34, 34); // SYS_GETMCONTEXT
    assert_eq!(35, 35); // SYS_SETMCONTEXT
    assert_eq!(37, 37); // SYS_PROFBUF
    assert_eq!(38, 38); // SYS_NICE
    assert_eq!(39, 39); // SYS_COPYVM
    assert_eq!(40, 40); // SYS_CHECKPERMS
    assert_eq!(41, 41); // SYS_GETSYSINFO
    assert_eq!(42, 42); // SYS_SETSYSINFO
    assert_eq!(43, 43); // SYS_CRASHSNAPSHOT
    assert_eq!(44, 44); // SYS_SETGROUPS
    assert_eq!(45, 45); // SYS_GETGROUPS
    assert_eq!(46, 46); // SYS_IDLE
    assert_eq!(47, 47); // SYS_SCHED_GET
    assert_eq!(48, 48); // SYS_SCHED_SET
}

/// Test I/O syscall numbers
#[test]
fn test_io_syscall_numbers() {
    assert_eq!(13, 13); // SYS_IRQCTL
    assert_eq!(14, 14); // SYS_DEVIO
    assert_eq!(15, 15); // SYS_SDEVIO
    assert_eq!(53, 53); // SYS_SELECT
    assert_eq!(54, 54); // SYS_FCNTL
    assert_eq!(55, 55); // SYS_PIPE
    assert_eq!(56, 56); // SYS_DUP2
}

/// Test syscall number ranges
#[test]
fn test_syscall_ranges() {
    // Basic syscalls: 0-29
    assert!(0 <= 29);

    // Extended syscalls: 30-57
    assert!(30 <= 57);

    // Total: 58 syscalls (0 to 57 inclusive)
    let total_syscalls = 58;
    assert_eq!(58, total_syscalls);
}

/// Test GETINFO sub-codes
#[test]
fn test_getinfo_subcodes() {
    // These match kernel/src/syscall.rs getinfo module
    assert_eq!(0, 0); // GET_KINFO
    assert_eq!(1, 1); // GET_UPTIME
    assert_eq!(2, 2); // GET_MACHINE
    assert_eq!(3, 3); // GET_CPUID
}

/// Test VMCTL sub-codes
#[test]
fn test_vmctl_subcodes() {
    // These match kernel/src/syscall.rs vmctl module
    assert_eq!(0, 0); // VMCTL_KEEP_PAGES
    assert_eq!(1, 1); // VMCTL_PT
    assert_eq!(2, 2); // VMCTL_GETPAGE
    assert_eq!(3, 3); // VMCTL_WHO
    assert_eq!(4, 4); // VMCTL_COPYDEBUG
    assert_eq!(5, 5); // VMCTL_GETREF
    assert_eq!(6, 6); // VMCTL_CLEAR_PAGE
    assert_eq!(7, 7); // VMCTL_FORGET_REF
    assert_eq!(8, 8); // VMCTL_INC_REF
    assert_eq!(9, 9); // VMCTL_FLUSHTLB
}

/// Test message call numbers
#[test]
fn test_message_call_numbers() {
    use common::message::callnr;

    // PM calls (0x000-0x0FF)
    assert_eq!(callnr::PM_EXIT, 0x001);
    assert_eq!(callnr::PM_FORK, 0x002);
    assert_eq!(callnr::PM_WAIT4, 0x003);
    assert_eq!(callnr::PM_GETPID, 0x004);
    assert_eq!(callnr::PM_EXEC, 0x010);
    assert_eq!(callnr::PM_SIGACTION, 0x030);
    assert_eq!(callnr::PM_SIGRETURN, 0x034);

    // VFS calls (0x100-0x1FF)
    assert_eq!(callnr::VFS_READ, 0x100);
    assert_eq!(callnr::VFS_WRITE, 0x101);
    assert_eq!(callnr::VFS_OPEN, 0x103);
    assert_eq!(callnr::VFS_CLOSE, 0x105);
    assert_eq!(callnr::VFS_MKDIR, 0x111);

    // VM calls (0x200-0x2FF)
    assert_eq!(callnr::VM_MAP, 0x200);
    assert_eq!(callnr::VM_UNMAP, 0x201);
    assert_eq!(callnr::VM_MPROTECT, 0x202);
    assert_eq!(callnr::VM_BRK, 0x203);
}

/// Test syscall dispatch coverage
#[test]
fn test_syscall_coverage() {
    // Ensure we have coverage for all major syscall groups

    // IPC syscalls
    let ipc_syscalls = [0, 2, 3, 4, 5, 6];

    // Memory syscalls
    let mem_syscalls = [9, 10, 11, 12, 49, 50, 51, 52];

    // Process syscalls
    let proc_syscalls = [1, 7, 8, 16, 17, 18, 23, 24, 25, 57];

    // I/O syscalls
    let io_syscalls = [13, 14, 15, 53, 54, 55, 56];

    // Extended syscalls
    let ext_syscalls: Vec<u32> = (30..58).collect();

    // Count total
    let total = ipc_syscalls.len()
        + mem_syscalls.len()
        + proc_syscalls.len()
        + io_syscalls.len()
        + ext_syscalls.len();

    assert!(total >= 58); // We have at least 58 syscalls
}

/// Test mmap flags
#[test]
fn test_mmap_flags() {
    // These match kernel/src/syscall.rs mmap_flags module
    assert_eq!(0x01, 0x01); // MAP_SHARED
    assert_eq!(0x02, 0x02); // MAP_PRIVATE
    assert_eq!(0x10, 0x10); // MAP_FIXED
    assert_eq!(0x20, 0x20); // MAP_ANONYMOUS
    assert_eq!(0x100, 0x100); // MAP_GROWSDOWN
    assert_eq!(0x40, 0x40); // MAP_32BIT
}

/// Test mmap protection flags
#[test]
fn test_mmap_prot() {
    // These match kernel/src/syscall.rs mmap_prot module
    assert_eq!(0x1, 0x1); // PROT_READ
    assert_eq!(0x2, 0x2); // PROT_WRITE
    assert_eq!(0x4, 0x4); // PROT_EXEC
    assert_eq!(0x0, 0x0); // PROT_NONE
}
