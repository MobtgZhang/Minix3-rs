//! Input Server Constants

use common::Endpoint;

pub const INPUT_ENDPOINT: Endpoint = Endpoint::new(0x1E);
pub const TTY_ENDPOINT: Endpoint = Endpoint::new(0x32);

pub const INPUT_EVENT: u32 = 0x2500;
pub const INPUT_CONF: u32 = 0x2501;
pub const INPUT_SETLEDS: u32 = 0x2502;

pub const KBDMUX_MINOR: u32 = 0;
pub const FIRST_KBD_MINOR: u32 = 1;
pub const MOUSEMUX_MINOR: u32 = 64;
pub const FIRST_MOUSE_MINOR: u32 = 65;
pub const INPUT_DEV_MAX: usize = 10;
pub const EVENTBUF_SIZE: usize = 32;
