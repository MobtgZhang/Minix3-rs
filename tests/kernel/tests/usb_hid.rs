extern crate alloc;

#[path = "../../../source/crates/drivers/usb/src/hub.rs"]
mod hub;

use common::error::Error;
use hub::{HidItemTag, HidItemType, HidReportItem, MsdDevice};

#[test]
fn decodes_hid_short_item_type_tag_and_payload() {
    let item = HidReportItem::parse(&[0x05, 0x01]).unwrap();
    assert!(matches!(item.item_type, HidItemType::Global));
    assert!(matches!(item.tag, HidItemTag::UsagePage));
    assert_eq!((item.data, item.size), (1, 1));

    let item = HidReportItem::parse(&[0x0b, 0x34, 0x12, 0x78, 0x56]).unwrap();
    assert!(matches!(item.item_type, HidItemType::Local));
    assert!(matches!(item.tag, HidItemTag::Usage));
    assert_eq!((item.data, item.size), (0x5678_1234, 4));

    let item = HidReportItem::parse(&[0xc0]).unwrap();
    assert!(matches!(item.item_type, HidItemType::Main));
    assert!(matches!(item.tag, HidItemTag::EndCollection));
    assert_eq!((item.data, item.size), (0, 0));
}

#[test]
fn rejects_truncated_and_unsupported_long_items() {
    assert!(HidReportItem::parse(&[]).is_none());
    assert!(HidReportItem::parse(&[0x0b, 1, 2, 3]).is_none());
    assert!(HidReportItem::parse(&[0xfe, 1, 0, 0]).is_none());
}

#[test]
fn usb_storage_without_transport_does_not_report_a_ready_device() {
    let mut device = MsdDevice::new(1, 0);
    assert_eq!(device.init(), Err(Error::NoSys.errno()));
    assert_eq!(device.inquiry(0), Err(Error::NoSys.errno()));
    assert_eq!(device.test_unit_ready(), Err(Error::NoSys.errno()));
    assert_eq!(device.read_capacity(), Err(Error::NoSys.errno()));
    assert_eq!(device.request_sense(), Err(Error::NoSys.errno()));
}
