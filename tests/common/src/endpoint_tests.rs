//! Tests for Endpoint type.

use common::Endpoint;

/// Test basic endpoint creation
#[test]
fn test_endpoint_new() {
    let ep = Endpoint::new(42);
    assert_eq!(ep.raw(), 42);
}

/// Test endpoint raw value extraction
#[test]
fn test_endpoint_raw() {
    let ep = Endpoint::new(123);
    assert_eq!(ep.raw(), 123);
}

/// Test endpoint validity checking
#[test]
fn test_endpoint_is_valid() {
    // Valid user endpoints
    assert!(Endpoint::new(1).is_valid());
    assert!(Endpoint::new(100).is_valid());
    assert!(Endpoint::new(0xFFFF_FFEF).is_valid());

    // Valid system endpoints
    assert!(Endpoint::new(0xFFFF_FFFE).is_valid()); // SYSTEM
    assert!(Endpoint::new(0xFFFF_FFFD).is_valid()); // CLOCK
    assert!(Endpoint::new(0xFFFF_FFFC).is_valid()); // ANY
    assert!(Endpoint::new(0xFFFF_FFFB).is_valid()); // NONE
    assert!(Endpoint::new(0xFFFF_FF00).is_valid()); // NOTIFY base
}

/// Test kernel endpoint detection
#[test]
fn test_endpoint_is_kernel() {
    // User endpoints (low values)
    assert!(!Endpoint::new(0).is_kernel());
    assert!(!Endpoint::new(1).is_kernel());
    assert!(!Endpoint::new(100).is_kernel());

    // Kernel/system endpoints (high values)
    assert!(Endpoint::new(0xFFFF_FF00).is_kernel());
    assert!(Endpoint::new(0xFFFF_FFFE).is_kernel());
    assert!(Endpoint::new(0xFFFF_FFFD).is_kernel());
}

/// Test endpoint equality
#[test]
fn test_endpoint_eq() {
    let a = Endpoint::new(42);
    let b = Endpoint::new(42);
    let c = Endpoint::new(100);

    assert_eq!(a, b);
    assert_ne!(a, c);
}

/// Test endpoint ordering
#[test]
fn test_endpoint_ord() {
    let a = Endpoint::new(10);
    let b = Endpoint::new(20);

    assert!(a < b);
    assert!(b > a);
    assert!(a <= b);
    assert!(b >= a);
}

/// Test endpoint copy/clone
#[test]
fn test_endpoint_copy() {
    let ep1 = Endpoint::new(42);
    let ep2 = ep1; // Copy
    let ep3 = ep1.clone(); // Clone

    assert_eq!(ep1, ep2);
    assert_eq!(ep1, ep3);
}

/// Test endpoint debug formatting
#[test]
fn test_endpoint_debug() {
    let ep = Endpoint::new(42);
    let debug = format!("{:?}", ep);
    assert!(debug.contains("42"));

    // System endpoint
    let sys = Endpoint::new(0xFFFF_FFFE);
    let sys_debug = format!("{:?}", sys);
    assert!(sys_debug.contains("SYSTEM"));

    // ANY endpoint
    let any = Endpoint::new(0xFFFF_FFFC);
    let any_debug = format!("{:?}", any);
    assert!(any_debug.contains("ANY"));
}

/// Test endpoint display formatting
#[test]
fn test_endpoint_display() {
    let ep = Endpoint::new(42);
    let display = format!("{}", ep);
    assert_eq!(debug_to_string(&ep), display);
}

/// Test system endpoint constants
#[test]
fn test_system_endpoints() {
    use common::consts::*;

    // System endpoint
    assert_eq!(SYSTEM_ENDPOINT, 0xFFFF_FFFE);
    assert!(Endpoint::new(SYSTEM_ENDPOINT).is_kernel());

    // Clock endpoint
    assert_eq!(CLOCK_ENDPOINT, 0xFFFF_FFFD);
    assert!(Endpoint::new(CLOCK_ENDPOINT).is_kernel());

    // ANY endpoint
    assert_eq!(ANY_ENDPOINT, 0xFFFF_FFFC);

    // NONE endpoint
    assert_eq!(NO_ENDPOINT, 0xFFFF_FFFB);
}

/// Test endpoint from u32 conversion
#[test]
fn test_endpoint_from_u32() {
    let ep: Endpoint = 42u32.into();
    assert_eq!(ep.raw(), 42);
}

/// Test endpoint into u32 conversion
#[test]
fn test_endpoint_into_u32() {
    let ep = Endpoint::new(42);
    let val: u32 = ep.into();
    assert_eq!(val, 42);
}

// Helper function for Display trait
fn debug_to_string(ep: &Endpoint) -> String {
    format!("{}", ep)
}
