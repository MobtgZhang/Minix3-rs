//! Tests for Error type.

use common::error::Error;

/// Test error errno values
#[test]
fn test_error_errno_values() {
    assert_eq!(Error::Perm.errno(), 1);
    assert_eq!(Error::NoEnt.errno(), 2);
    assert_eq!(Error::Io.errno(), 5);
    assert_eq!(Error::NxIo.errno(), 6);
    assert_eq!(Error::BadF.errno(), 9);
    assert_eq!(Error::Child.errno(), 10);
    assert_eq!(Error::Again.errno(), 11);
    assert_eq!(Error::NoMem.errno(), 12);
    assert_eq!(Error::Acces.errno(), 13);
    assert_eq!(Error::Fault.errno(), 14);
    assert_eq!(Error::Busy.errno(), 16);
    assert_eq!(Error::Exist.errno(), 17);
    assert_eq!(Error::NoDev.errno(), 19);
    assert_eq!(Error::NotDir.errno(), 20);
    assert_eq!(Error::IsDir.errno(), 21);
    assert_eq!(Error::Inval.errno(), 22);
    assert_eq!(Error::NFile.errno(), 23);
    assert_eq!(Error::MFile.errno(), 24);
    assert_eq!(Error::NoTty.errno(), 25);
    assert_eq!(Error::FBig.errno(), 27);
    assert_eq!(Error::NoSpc.errno(), 28);
    assert_eq!(Error::SPipe.errno(), 29);
    assert_eq!(Error::ROfs.errno(), 30);
    assert_eq!(Error::Pipe.errno(), 32);
    assert_eq!(Error::Range.errno(), 34);
    assert_eq!(Error::DeadLk.errno(), 36);
    assert_eq!(Error::NoSys.errno(), 38);
    assert_eq!(Error::NotEmpty.errno(), 39);
    assert_eq!(Error::Loop.errno(), 40);
    assert_eq!(Error::NoMsg.errno(), 42);
    assert_eq!(Error::Idrm.errno(), 43);
}

/// Test IPC-specific errors
#[test]
fn test_ipc_errors() {
    assert_eq!(Error::BadEndpoint.errno(), 1000);
    assert_eq!(Error::NoPriv.errno(), 1001);
    assert_eq!(Error::Ipctimedout.errno(), 1002);
    assert_eq!(Error::DeadProc.errno(), 1003);
    assert_eq!(Error::KernelCall.errno(), 1004);
}

/// Test internal errors
#[test]
fn test_internal_errors() {
    assert_eq!(Error::Internal.errno(), 2000);
    assert_eq!(Error::Ok.errno(), 0);
}

/// Test error from errno conversion
#[test]
fn test_error_from_errno() {
    assert_eq!(Error::from_errno(1), Error::Perm);
    assert_eq!(Error::from_errno(2), Error::NoEnt);
    assert_eq!(Error::from_errno(11), Error::Again);
    assert_eq!(Error::from_errno(12), Error::NoMem);
    assert_eq!(Error::from_errno(14), Error::Fault);
    assert_eq!(Error::from_errno(1000), Error::BadEndpoint);
    assert_eq!(Error::from_errno(2000), Error::Internal);
    assert_eq!(Error::from_errno(0), Error::Ok);
}

/// Test unknown errno maps to Internal
#[test]
fn test_unknown_errno() {
    assert_eq!(Error::from_errno(999), Error::Internal);
    assert_eq!(Error::from_errno(5000), Error::Internal);
}

/// Test error equality
#[test]
fn test_error_eq() {
    assert_eq!(Error::NoEnt, Error::NoEnt);
    assert_eq!(Error::Inval, Error::Inval);
    assert_ne!(Error::NoEnt, Error::Inval);
}

/// Test error copy/clone
#[test]
fn test_error_copy() {
    let e1 = Error::NoMem;
    let e2 = e1; // Copy
    let e3 = e1.clone(); // Clone

    assert_eq!(e1, e2);
    assert_eq!(e1, e3);
}

/// Test error debug formatting
#[test]
fn test_error_debug() {
    let err = Error::NoEnt;
    let debug = format!("{:?}", err);
    assert!(debug.contains("NoEnt"));
}

/// Test error display formatting
#[test]
fn test_error_display() {
    let err = Error::Fault;
    let display = format!("{}", err);
    assert!(display.starts_with("errno"));
}

/// Test round-trip errno conversion
#[test]
fn test_errno_roundtrip() {
    let errors = [
        Error::Perm,
        Error::NoEnt,
        Error::Io,
        Error::Again,
        Error::NoMem,
        Error::Fault,
        Error::Inval,
        Error::BadEndpoint,
        Error::Internal,
        Error::Ok,
    ];

    for err in errors {
        let errno = err.errno();
        let recovered = Error::from_errno(errno);
        assert_eq!(err, recovered, "Round-trip failed for {:?}", err);
    }
}

/// Test all standard POSIX errno values
#[test]
fn test_all_posix_errors() {
    // Test all errors in range 1-50 that have mappings
    let errno_map = [
        (1, Error::Perm),
        (2, Error::NoEnt),
        (5, Error::Io),
        (6, Error::NxIo),
        (9, Error::BadF),
        (10, Error::Child),
        (11, Error::Again),
        (12, Error::NoMem),
        (13, Error::Acces),
        (14, Error::Fault),
        (16, Error::Busy),
        (17, Error::Exist),
        (19, Error::NoDev),
        (20, Error::NotDir),
        (21, Error::IsDir),
        (22, Error::Inval),
        (23, Error::NFile),
        (24, Error::MFile),
        (25, Error::NoTty),
        (27, Error::FBig),
        (28, Error::NoSpc),
        (29, Error::SPipe),
        (30, Error::ROfs),
        (32, Error::Pipe),
        (34, Error::Range),
        (36, Error::DeadLk),
        (38, Error::NoSys),
        (39, Error::NotEmpty),
        (40, Error::Loop),
        (42, Error::NoMsg),
        (43, Error::Idrm),
    ];

    for (errno, expected) in errno_map {
        assert_eq!(
            Error::from_errno(errno),
            expected,
            "errno {} should map to {:?}",
            errno,
            expected
        );
    }
}
