//! Tests for IPC (Inter-Process Communication) primitives.
//!
//! This module tests the message passing primitives used in Minix3-Rust:
//! - Message delivery
//! - Message draining
//! - Notification system

#![cfg(test)]

mod ipc_tests;

// Exercise the actual kernel mailbox implementation on the host.
#[path = "../../../source/crates/kernel/src/ipc.rs"]
mod kernel_ipc;

#[test]
fn notification_survives_an_occupied_mailbox() {
    use common::{Endpoint, RawMessage};
    kernel_ipc::init();
    let dest = Endpoint::new(201);
    let sender = Endpoint::new(7);
    let mut message = RawMessage::zeroed();
    message.set_m_type(42);
    assert!(kernel_ipc::try_deliver(dest, sender, &message));
    assert!(kernel_ipc::notify(dest.raw()));
    let (source, notification) = kernel_ipc::drain(dest).unwrap();
    assert_eq!(source.raw(), common::consts::SYSTEM_ENDPOINT);
    assert_eq!(notification.m_type(), common::consts::NOTIFY_MESSAGE);
    let (source, received) = kernel_ipc::drain(dest).unwrap();
    assert_eq!(source, sender);
    assert_eq!(received.m_type(), 42);
    assert!(kernel_ipc::drain(dest).is_none());
}

#[test]
fn filtered_receive_preserves_other_senders() {
    use common::{Endpoint, RawMessage};
    let dest = Endpoint::new(202);
    let sender = Endpoint::new(8);
    let mut message = RawMessage::zeroed();
    message.set_m_type(100);
    assert!(kernel_ipc::try_deliver(dest, sender, &message));
    assert!(kernel_ipc::drain_from(dest, Endpoint::new(9)).is_none());
    let (source, received) = kernel_ipc::drain_from(dest, sender).unwrap();
    assert_eq!(source, sender);
    assert_eq!(received.m_type(), 100);
}

#[test]
fn notifications_coalesce_per_source_and_obey_receive_filter() {
    use common::Endpoint;
    let dest = Endpoint::new(203);
    let first = Endpoint::new(11);
    let second = Endpoint::new(common::consts::CLOCK_ENDPOINT);
    assert!(kernel_ipc::notify_from(dest, first));
    assert!(kernel_ipc::notify_from(dest, first));
    assert!(kernel_ipc::notify_from(dest, second));
    assert_eq!(kernel_ipc::drain_from(dest, second).unwrap().0, second);
    assert!(kernel_ipc::drain_from(dest, second).is_none());
    assert_eq!(kernel_ipc::drain(dest).unwrap().0, first);
    assert!(kernel_ipc::drain(dest).is_none());
}

#[test]
fn sendrec_reply_does_not_consume_notifications_or_other_sources() {
    use common::{Endpoint, RawMessage};
    let dest = Endpoint::new(204);
    let sender = Endpoint::new(12);
    assert!(kernel_ipc::notify_from(dest, sender));
    assert!(kernel_ipc::drain_reply(dest, sender).is_none());
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(200);
    assert!(kernel_ipc::try_deliver(dest, sender, &reply));
    assert!(kernel_ipc::drain_reply(dest, Endpoint::new(13)).is_none());
    assert_eq!(
        kernel_ipc::drain_reply(dest, sender).unwrap().1.m_type(),
        200
    );
    assert_eq!(
        kernel_ipc::drain(dest).unwrap().1.m_type(),
        common::consts::NOTIFY_MESSAGE
    );
}

#[test]
fn full_mailbox_preserves_first_message() {
    use common::{Endpoint, RawMessage};
    let dest = Endpoint::new(205);
    let sender = Endpoint::new(14);
    let mut first = RawMessage::zeroed();
    first.set_m_type(1);
    let mut second = RawMessage::zeroed();
    second.set_m_type(2);
    assert!(kernel_ipc::try_deliver(dest, sender, &first));
    assert!(!kernel_ipc::try_deliver(dest, sender, &second));
    assert_eq!(kernel_ipc::drain(dest).unwrap().1.m_type(), 1);
}

#[test]
fn invalid_notification_selectors_do_not_alias_process_slots() {
    use common::{consts::*, Endpoint, RawMessage};
    let dest = Endpoint::new(206);
    for invalid in [ANY_ENDPOINT, NO_ENDPOINT, NR_PROCS as u32, u32::MAX] {
        assert!(!kernel_ipc::notify_from(dest, Endpoint::new(invalid)));
        assert!(!kernel_ipc::notify(invalid));
        assert!(kernel_ipc::drain(Endpoint::new(invalid)).is_none());
        assert!(!kernel_ipc::try_deliver(
            Endpoint::new(invalid),
            dest,
            &RawMessage::zeroed()
        ));
    }
    assert!(kernel_ipc::drain(dest).is_none());
}

#[test]
fn concurrent_notifications_preserve_each_source() {
    use common::Endpoint;
    let dest = Endpoint::new(207);
    std::thread::scope(|scope| {
        for source in 32..48 {
            scope.spawn(move || {
                for _ in 0..128 {
                    assert!(kernel_ipc::notify_from(dest, Endpoint::new(source)));
                }
            });
        }
    });
    let mut seen = [false; 16];
    for _ in 0..16 {
        let source = kernel_ipc::drain(dest).unwrap().0.raw();
        assert!((32..48).contains(&source));
        assert!(!seen[(source - 32) as usize]);
        seen[(source - 32) as usize] = true;
    }
    assert!(seen.iter().all(|&value| value));
    assert!(kernel_ipc::drain(dest).is_none());
}
