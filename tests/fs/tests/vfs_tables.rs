extern crate alloc;

#[path = "../../../source/crates/servers/vfs/src/tll.rs"]
pub mod tll;
#[path = "../../../source/crates/servers/vfs/src/vmnt.rs"]
pub mod vmnt;

#[test]
fn mount_lookup_matches_whole_components_and_prefers_the_deepest_mount() {
    let table = vmnt::VMountTable::new();
    let root = table.add(1, 1, b"/", 0, vmnt::FsType::MFS).unwrap();
    let media = table.add(2, 2, b"/media", 0, vmnt::FsType::MFS).unwrap();
    let nested = table.add(3, 3, b"/media/boot", 0, vmnt::FsType::MFS).unwrap();

    assert_eq!(table.find_by_path(b"/media"), Some(media));
    assert_eq!(table.find_by_path(b"/media/boot/image"), Some(nested));
    assert_eq!(table.find_by_path(b"/media/bootable"), Some(media));
    assert_eq!(table.find_by_path(b"/mediastore"), Some(root));
    assert_eq!(table.find_by_path(b"relative"), None);
}

#[test]
fn tll_statistics_track_live_state_across_upgrades_and_downgrades() {
    let manager = tll::TllManager::new();
    let index = 5;
    assert!(manager.lock_read(index));
    assert!(manager.lock_read(index));
    assert_eq!(manager.with(index, |lock| lock.reader_count()), Some(2));
    assert_eq!(manager.get_stats().read_locks, 1);
    manager.unlock_read(index);
    assert!(manager.upgrade_read_to_write(index, 0));
    assert_eq!(manager.get_stats().read_locks, 0);
    assert_eq!(manager.get_stats().write_locks, 1);
    assert_eq!(manager.with(index, |lock| lock.is_write_locked_by(0)), Some(true));
    manager.unlock_write(index, 123);
    assert_eq!(manager.get_stats().write_locks, 1);
    manager.downgrade_write_to_read(index);
    assert_eq!(manager.get_stats().read_locks, 1);
    assert_eq!(manager.get_stats().write_locks, 0);
    manager.unlock_read(index);
    assert_eq!(manager.get_stats().read_locks, 0);
}
