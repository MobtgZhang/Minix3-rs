extern crate alloc;

#[path = "../../../source/crates/servers/vfs/src/filedes.rs"]
pub mod filedes;
#[path = "../../../source/crates/servers/vfs/src/vnode.rs"]
pub mod vnode;

#[test]
fn full_fd_table_and_duplication_preserve_open_file_references() {
    let file = vnode::lookup(1, 1).unwrap();
    let other = vnode::lookup(1, 2).unwrap();
    assert!(!filedes::has_open_files(1));
    let (source, slot) = filedes::open(0, u32::from(file), 0).unwrap();
    assert!(filedes::has_open_files(1));
    assert!(!filedes::has_open_files(2));
    for fd in 1..filedes::OPEN_MAX {
        assert!(filedes::dup2(0, source, fd));
    }

    assert!(filedes::open(0, u32::from(other), 0).is_none());
    assert_eq!(filedes::dup_from(0, source, 0), Err(common::Error::MFile));
    assert_eq!(filedes::get_stats().open_files, 1);
    assert_eq!(filedes::get_stats().total_fds, filedes::OPEN_MAX);
    assert!(filedes::dup2(0, source, source));
    assert!(filedes::dup2(0, source, 1));
    assert_eq!(
        usize::from(filedes::get(0, source).unwrap().refcount),
        filedes::OPEN_MAX
    );

    assert!(filedes::close(0, 1));
    assert_eq!(filedes::open(0, u32::from(other), 0).unwrap().0, 1);
    assert!(!filedes::dup2(0, filedes::OPEN_MAX, 1));
    assert_eq!(filedes::get(0, 1).unwrap().vnode_idx, u32::from(other));
    assert!(filedes::dup2(0, source, 1));
    assert_eq!(vnode::get(other).unwrap().refcount, 0);
    assert!(filedes::close(0, 2));
    assert_eq!(filedes::dup_from(0, 2, 1), Err(common::Error::BadF));
    assert_eq!(filedes::dup_from(0, 1, 2), Ok(2));

    assert!(filedes::set_offset(0, source, 12));
    assert_eq!(filedes::advance_offset(0, 1, 5), Some(17));
    assert_eq!(filedes::get_offset(0, source), Some(17));
    for fd in 0..filedes::OPEN_MAX {
        assert!(filedes::close(0, fd));
    }
    assert_eq!(vnode::get(file).unwrap().refcount, 0);
    assert!(!filedes::has_open_files(1));
    assert_eq!(filedes::get_stats().open_files, 0);
    assert_eq!(filedes::get_stats().total_fds, 0);
    vnode::hold(other);
    assert_eq!(filedes::open(1, u32::from(other), 0).unwrap().1, slot);
    assert!(filedes::has_open_files(1));
    assert!(filedes::close(1, 0));
}
