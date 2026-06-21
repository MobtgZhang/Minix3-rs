//! Basic VFS module tests.
//!
//! This file contains unit tests for the core VFS modules.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_path_normalization() {
        // Test basic path normalization
        let cases = [
            (b"/foo/bar".as_slice(), b"/foo/bar".as_slice()),
            (b"foo/bar".as_slice(), b"foo/bar".as_slice()),
            (b"/foo//bar".as_slice(), b"/foo/bar".as_slice()),
            (b"/foo/./bar".as_slice(), b"/foo/bar".as_slice()),
            (b"/foo/../bar".as_slice(), b"/bar".as_slice()),
            (b"//foo///bar//baz//".as_slice(), b"/foo/bar/baz".as_slice()),
        ];

        for (input, expected) in cases.iter() {
            let result = path::normalize_path(input, None);
            assert!(result.is_ok(), "normalize_path failed for {:?}", input);
            assert_eq!(result.unwrap().as_slice(), *expected, 
                       "normalize_path({:?}) = {:?}, expected {:?}", 
                       input, result, expected);
        }
    }

    #[test]
    fn test_path_skip_slashes() {
        assert_eq!(path::skip_slashes(b"".as_slice()), b"".as_slice());
        assert_eq!(path::skip_slashes(b"/".as_slice()), b"".as_slice());
        assert_eq!(path::skip_slashes(b"//".as_slice()), b"".as_slice());
        assert_eq!(path::skip_slashes(b"/foo".as_slice()), b"foo".as_slice());
        assert_eq!(path::skip_slashes(b"//foo".as_slice()), b"foo".as_slice());
        assert_eq!(path::skip_slashes(b"foo".as_slice()), b"foo".as_slice());
    }

    #[test]
    fn test_path_next_component() {
        assert_eq!(path::next_component(b"foo/bar".as_slice()), 
                   Some((b"foo".as_slice(), b"bar".as_slice())));
        assert_eq!(path::next_component(b"/foo/bar".as_slice()), 
                   Some((b"foo".as_slice(), b"bar".as_slice())));
        assert_eq!(path::next_component(b"foo".as_slice()), 
                   Some((b"foo".as_slice(), b"".as_slice())));
        assert_eq!(path::next_component(b"".as_slice()), None);
    }

    #[test]
    fn test_path_dirname() {
        assert_eq!(path::dirname(b"/foo/bar".as_slice()), b"/foo".as_slice());
        assert_eq!(path::dirname(b"/foo".as_slice()), b"/".as_slice());
        assert_eq!(path::dirname(b"foo".as_slice()), b".".as_slice());
        assert_eq!(path::dirname(b"/".as_slice()), b"/".as_slice());
    }

    #[test]
    fn test_path_basename() {
        assert_eq!(path::basename(b"/foo/bar".as_slice()), b"bar".as_slice());
        assert_eq!(path::basename(b"/foo".as_slice()), b"foo".as_slice());
        assert_eq!(path::basename(b"foo".as_slice()), b"foo".as_slice());
        assert_eq!(path::basename(b"/".as_slice()), b"/".as_slice());
    }

    #[test]
    fn test_lock_type_conversion() {
        use crate::lock::LockType;
        
        assert_eq!(LockType::from_fcntl(0), LockType::Unlocked);
        assert_eq!(LockType::from_fcntl(1), LockType::Read);
        assert_eq!(LockType::from_fcntl(2), LockType::Write);
        
        assert_eq!(LockType::Unlocked.to_fcntl(), 0);
        assert_eq!(LockType::Read.to_fcntl(), 1);
        assert_eq!(LockType::Write.to_fcntl(), 2);
    }

    #[test]
    fn test_flock_overlap() {
        use crate::lock::FileLock;
        
        // Lock covering bytes 10-20
        let lock = FileLock::new(crate::lock::LockType::Write, 1, 10, 20);
        
        // Test overlapping regions
        assert!(lock.overlaps(5, 15));   // Overlaps start
        assert!(lock.overlaps(15, 25));  // Overlaps end
        assert!(lock.overlaps(12, 18));  // Contained
        assert!(lock.overlaps(0, 100));   // Contains
        
        // Test non-overlapping regions
        assert!(!lock.overlaps(0, 10));   // Ends at start
        assert!(!lock.overlaps(20, 30));  // Starts at end
        assert!(!lock.overlaps(25, 30));  // After
    }

    #[test]
    fn test_flock_compatibility() {
        use crate::lock::FileLock;
        
        let read_lock = FileLock::new(crate::lock::LockType::Read, 1, 0, 100);
        let write_lock = FileLock::new(crate::lock::LockType::Write, 2, 0, 100);
        
        // Two read locks are compatible
        let read_lock2 = FileLock::new(crate::lock::LockType::Read, 3, 0, 100);
        assert!(read_lock.is_compatible_with(&read_lock2));
        
        // Read and write are incompatible
        assert!(!read_lock.is_compatible_with(&write_lock));
        assert!(!write_lock.is_compatible_with(&read_lock));
        
        // Two write locks are incompatible
        let write_lock2 = FileLock::new(crate::lock::LockType::Write, 4, 0, 100);
        assert!(!write_lock.is_compatible_with(&write_lock2));
    }

    #[test]
    fn test_vmnt_mount_flags() {
        use crate::vmnt::{FsType, VMount, MS_RDONLY, MS_NOSUID};
        
        let mut mount = VMount::new();
        mount.vmnt_flags = MS_RDONLY | MS_NOSUID;
        
        assert!(mount.is_readonly());
        assert!((mount.vmnt_flags & MS_NOSUID) != 0);
    }

    #[test]
    fn test_dmap_dev_conversion() {
        use crate::dmap;
        
        // Test major:minor to device conversion
        let dev = dmap::major_minor_to_dev(3, 0);  // /dev/null
        assert_eq!(dev, 0x0300);  // major=3, minor=0
        
        // Test device to major:minor conversion
        let (major, minor) = dmap::dev_to_major_minor(0x0300);
        assert_eq!(major, 3);
        assert_eq!(minor, 0);
    }

    #[test]
    fn test_select_fdset() {
        use crate::select::FdSet;
        
        let mut set = FdSet::new();
        
        // Test set and is_set
        set.set(5);
        assert!(set.is_set(5));
        assert!(!set.is_set(6));
        
        // Test clear
        set.clear(5);
        assert!(!set.is_set(5));
        
        // Test zero
        set.set(10);
        set.set(20);
        set.zero();
        assert!(!set.is_set(10));
        assert!(!set.is_set(20));
        
        // Test count
        set.set(0);
        set.set(1);
        set.set(63);
        assert_eq!(set.count(), 3);
    }

    #[test]
    fn test_symlink_entry() {
        use crate::symlink::SymlinkEntry;
        
        let entry = SymlinkEntry::new(1, b"/target/path".as_slice());
        
        assert_eq!(entry.inode, 1);
        assert_eq!(entry.get_target(), b"/target/path".as_slice());
        assert!(entry.get_target_str().is_some());
        assert_eq!(entry.get_target_str().unwrap(), "/target/path");
    }

    #[test]
    fn test_process_creds() {
        use crate::fproc::ProcessCreds;
        
        let mut creds = ProcessCreds::root();
        
        assert!(creds.is_root());
        assert_eq!(creds.euid, 0);
        
        creds.euid = 1000;
        assert!(!creds.is_root());
        
        assert!(creds.owns(1000));
        assert!(creds.owns(0));  // root can access any file
        assert!(!creds.owns(1001));
    }

    #[test]
    fn test_fproc_umask() {
        use crate::fproc::Fproc;
        
        let mut proc = Fproc::new();
        
        // Default umask is 0o022
        assert_eq!(proc.get_umask(), 0o022);
        
        // Set umask
        proc.set_umask(0o002);
        assert_eq!(proc.get_umask(), 0o002);
        
        // Umask should be masked to 9 bits
        proc.set_umask(0o1777);
        assert_eq!(proc.get_umask(), 0o777);
    }

    #[test]
    fn test_suspend_ops() {
        use crate::suspend::SuspendOp;
        
        assert_eq!(SuspendOp::Read as u8, 0);
        assert_eq!(SuspendOp::Write as u8, 1);
        assert_eq!(SuspendOp::Select as u8, 2);
    }

    #[test]
    fn test_sef_state() {
        use crate::sef::{SefServer, SefState};
        
        let server = SefServer::new();
        
        // Initial state should be Initializing
        assert_eq!(server.state(), SefState::Initializing);
        assert!(!server.is_running());
        
        // Initialize
        let result = server.init();
        assert!(result.is_ok());
        assert_eq!(server.state(), SefState::Running);
        assert!(server.is_running());
        assert!(!server.should_shutdown());
        
        // Shutdown
        server.shutdown();
        assert!(server.should_shutdown());
    }

    #[test]
    fn test_coredump_state() {
        use crate::coredump::{CoreEntry, CoreState};
        
        let mut entry = CoreEntry::new(123, 456);
        
        assert_eq!(entry.pid, 123);
        assert_eq!(entry.endpoint, 456);
        assert_eq!(entry.state, CoreState::Idle);
        
        entry.start_dump();
        assert_eq!(entry.state, CoreState::Dumping);
        
        entry.complete();
        assert_eq!(entry.state, CoreState::Complete);
    }
}
