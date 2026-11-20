#![no_std]

pub mod scsi_cmd;
pub mod scsi_device;
pub mod scsi_host;

#[derive(Debug, Clone, Copy)]
pub struct ScsiTargetId {
    pub bus: u8,
    pub target: u8,
    pub lun: u8,
}

impl ScsiTargetId {
    pub fn new(bus: u8, target: u8, lun: u8) -> Self {
        Self { bus, target, lun }
    }
}
