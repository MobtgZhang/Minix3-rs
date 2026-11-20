extern crate alloc;

#[path = "../../../source/crates/servers/vfs/src/fixed_map.rs"]
pub mod fixed_map;
use fixed_map::FixedMap;

#[path = "../../../source/crates/servers/vfs/src/comm.rs"]
pub mod comm;
#[path = "../../../source/crates/servers/vfs/src/filedes.rs"]
pub mod filedes;
#[path = "../../../source/crates/servers/vfs/src/vnode.rs"]
pub mod vnode;
#[path = "../../../source/crates/servers/vfs/src/xattr.rs"]
pub mod xattr;

use xattr::{FileId, XattrFlags, security};

#[test]
fn attributes_round_trip_without_padding_and_honor_create_replace() {
    let inode = FileId { fs_ep: 1, inode: 27 };
    let other_fs = FileId { fs_ep: 2, ..inode };
    let name = b"user.note";
    assert_eq!(xattr::set(inode, name, b"initial", XattrFlags::Create, 1000), Ok(()));
    assert_eq!(xattr::get(inode, name, 1000).as_deref(), Ok(b"initial".as_slice()));
    assert_eq!(xattr::get(other_fs, name, 1000), Err(comm::errors::ENOATTR));
    assert_eq!(xattr::list(inode, 1000), Ok(vec![name.to_vec()]));
    assert_eq!(xattr::list_size(inode), name.len() + 1);
    assert_eq!(xattr::set(inode, name, b"duplicate", XattrFlags::Create, 1000), Err(comm::errors::EEXIST));
    assert_eq!(xattr::set(inode, name, b"new", XattrFlags::Replace, 1000), Ok(()));
    assert_eq!(xattr::get_size(inode, name), Ok(3));
    assert_eq!(xattr::remove(inode, name, 1000), Ok(()));
    assert_eq!(xattr::set(inode, name, b"missing", XattrFlags::Replace, 1000), Err(comm::errors::ENOATTR));
}

#[test]
fn restricted_attributes_are_not_exposed_as_anonymous_metadata() {
    let inode = FileId { fs_ep: 1, inode: 28 };
    let name = security::SELINUX_CONTEXTS;
    assert_eq!(security::get_selinux(inode), None);
    assert_eq!(security::set_selinux(inode, b"context"), Err(comm::errors::ENOSYS));
    assert_eq!(xattr::set(inode, name, b"context", XattrFlags::None, 1000), Err(comm::errors::EPERM));
    assert_eq!(xattr::set(inode, name, b"context", XattrFlags::None, 0), Ok(()));
    assert_eq!(security::get_selinux(inode).as_deref(), Some(b"context".as_slice()));
    assert_eq!(xattr::get(inode, name, 1000), Err(comm::errors::EPERM));
    assert_eq!(xattr::list(inode, 1000), Ok(vec![]));
    assert_eq!(xattr::remove(inode, name, 1000), Err(comm::errors::EPERM));
    assert_eq!(xattr::remove(inode, name, 0), Ok(()));
}

#[test]
fn cross_process_output_without_a_grant_cannot_report_success() {
    assert_eq!(comm::copy_to_user(b"value", 1, 0), Ok(0));
    assert_eq!(comm::copy_to_user(b"value", 1, 5), Err(common::Error::Fault));
}
