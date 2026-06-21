//! Tests for system constants.

use common::consts::*;

/// Test page size constant
#[test]
fn test_page_size() {
    assert_eq!(PAGE_SIZE, 4096);
}

/// Test page shift constant
#[test]
fn test_page_shift() {
    assert_eq!(PAGE_SHIFT, 12);
    // Verify: 2^12 = 4096
    assert_eq!(1 << PAGE_SHIFT, PAGE_SIZE);
}

/// Test kernel stack size
#[test]
fn test_kernel_stack_size() {
    assert_eq!(KERNEL_STACK_SIZE, 16 * 1024);
    assert_eq!(KERNEL_STACK_SIZE, 16384);
}

/// Test NR_PROCS constant
#[test]
fn test_nr_procs() {
    assert_eq!(NR_PROCS, 256);
}

/// Test NR_ENDPOINTS constant
#[test]
fn test_nr_endpoints() {
    assert_eq!(NR_ENDPOINTS, NR_PROCS);
}

/// Test message size constants
#[test]
fn test_msg_sizes() {
    assert_eq!(MSG_SIZE, 64);
    assert_eq!(MSG_PAYLOAD_SIZE, 56);
    assert_eq!(MSG_SIZE, MSG_PAYLOAD_SIZE + 8); // 8 bytes for m_type header
}

/// Test message queue size
#[test]
fn test_msg_queue_size() {
    assert_eq!(NR_MSG_QUEUE, 8);
}

/// Test NR_SYS_PROCS
#[test]
fn test_nr_sys_procs() {
    assert_eq!(NR_SYS_PROCS, 32);
}

/// Test system endpoint values
#[test]
fn test_system_endpoints() {
    // SYSTEM_ENDPOINT
    assert_eq!(SYSTEM_ENDPOINT, 0xFFFF_FFFE);

    // CLOCK_ENDPOINT
    assert_eq!(CLOCK_ENDPOINT, 0xFFFF_FFFD);

    // ANY_ENDPOINT
    assert_eq!(ANY_ENDPOINT, 0xFFFF_FFFC);

    // NO_ENDPOINT
    assert_eq!(NO_ENDPOINT, 0xFFFF_FFFB);
}

/// Test notify message constant
#[test]
fn test_notify_message() {
    assert_eq!(NOTIFY_MESSAGE, 0xFFFF_FF00);
}

/// Test default quantum
#[test]
fn test_default_quantum() {
    assert_eq!(DEFAULT_USER_QUANTUM, 5);
}

/// Test tick rate
#[test]
fn test_hz() {
    assert_eq!(HZ, 100);
}

/// Test driver endpoints
#[test]
fn test_driver_endpoints() {
    assert_eq!(INPUT_ENDPOINT, 0xFFFF_FF10);
    assert_eq!(ATA_ENDPOINT, 0xFFFF_FF11);
    assert_eq!(DRIVER_ENDPOINT_BASE, 0xFFFF_FF10);
}

/// Test architecture name
#[test]
fn test_arch_name() {
    // ARCH_NAME is compile-time constant based on target
    #[cfg(target_arch = "x86_64")]
    assert_eq!(ARCH_NAME, "x86_64");

    #[cfg(target_arch = "x86")]
    assert_eq!(ARCH_NAME, "i386");

    #[cfg(target_arch = "aarch64")]
    assert_eq!(ARCH_NAME, "aarch64");

    #[cfg(target_arch = "riscv64")]
    assert_eq!(ARCH_NAME, "riscv64");

    #[cfg(target_arch = "loongarch64")]
    assert_eq!(ARCH_NAME, "loongarch64");
}

/// Test endpoint ranges
#[test]
fn test_endpoint_ranges() {
    // System endpoints should be in high range
    assert!(SYSTEM_ENDPOINT >= 0xFFFF_FF00);
    assert!(CLOCK_ENDPOINT >= 0xFFFF_FF00);
    assert!(DRIVER_ENDPOINT_BASE >= 0xFFFF_FF00);

    // Any and None endpoints
    assert!(ANY_ENDPOINT >= 0xFFFF_FF00);
    assert!(NO_ENDPOINT >= 0xFFFF_FF00);
}

/// Test message size constraint
#[test]
fn test_msg_size_constraint() {
    // Ensure message types have enough space
    use common::message::RawMessage;
    assert!(core::mem::size_of::<RawMessage>() == MSG_SIZE);
}

/// Test endpoint and NR_PROCS relationship
#[test]
fn test_endpoint_procs_relationship() {
    // NR_PROCS should match the number of usable process slots
    // User endpoints go from 1 to NR_PROCS-1
    let max_user_endpoint = (NR_PROCS - 1) as u32;

    // System endpoints are in high memory
    assert!(SYSTEM_ENDPOINT > max_user_endpoint);
    assert!(CLOCK_ENDPOINT > max_user_endpoint);
}

/// Test driver endpoint allocation
#[test]
fn test_driver_endpoint_allocation() {
    // Driver endpoints should not overlap
    let num_drivers = 16; // 0xFF - 0xF0 range
    let driver_end = DRIVER_ENDPOINT_BASE + num_drivers;

    assert!(driver_end <= SYSTEM_ENDPOINT);
}

/// Test constant arithmetic relationships
#[test]
fn test_constant_relationships() {
    // NR_ENDPOINTS should equal NR_PROCS
    assert_eq!(NR_ENDPOINTS, NR_PROCS);

    // Message payload + header = total size
    assert_eq!(MSG_SIZE - 8, MSG_PAYLOAD_SIZE);

    // HZ related constants
    let ms_per_tick = 1000 / HZ;
    assert_eq!(ms_per_tick, 10); // 10ms per tick at 100Hz
}

/// Test slot calculation
#[test]
fn test_slot_calculation() {
    // Process slot calculation
    // Slot 0 is reserved for idle
    // Slot 1 is for first system process
    // User processes start at slot 2

    let idle_slot = 0;
    let first_system_slot = 1;
    let first_user_slot = 2;

    assert!(idle_slot < first_system_slot);
    assert!(first_system_slot < first_user_slot);

    // Maximum user process slots
    let max_user_slots = NR_PROCS - first_user_slot;
    assert!(max_user_slots > 0);
}
