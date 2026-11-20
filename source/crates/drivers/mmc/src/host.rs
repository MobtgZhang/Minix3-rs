use common::error::Error;

use crate::mmc_cmd::{Cid, Csd};

pub trait MmcTransport {
    fn detect_card(&mut self) -> bool;
    fn send_command(
        &mut self,
        command: u32,
        argument: u32,
        response_type: u32,
    ) -> Result<(), Error>;
    fn get_response(&self) -> u32;
    fn get_cid(&mut self, cid: &mut Cid);
    fn get_csd(&mut self, csd: &mut Csd);
    fn wait_ms(&mut self, milliseconds: u32);
    fn read_data(&mut self, buffer: &mut [u8]) -> Result<usize, Error>;
    fn write_data(&mut self, buffer: &[u8]) -> Result<usize, Error>;
}

pub enum MmcHost {}

impl MmcHost {
    pub fn probe() -> Result<Self, Error> {
        Err(Error::NoDev)
    }
}

impl MmcTransport for MmcHost {
    fn detect_card(&mut self) -> bool {
        match *self {}
    }
    fn send_command(&mut self, _: u32, _: u32, _: u32) -> Result<(), Error> {
        match *self {}
    }
    fn get_response(&self) -> u32 {
        match *self {}
    }
    fn get_cid(&mut self, _: &mut Cid) {
        match *self {}
    }
    fn get_csd(&mut self, _: &mut Csd) {
        match *self {}
    }
    fn wait_ms(&mut self, _: u32) {
        match *self {}
    }
    fn read_data(&mut self, _: &mut [u8]) -> Result<usize, Error> {
        match *self {}
    }
    fn write_data(&mut self, _: &[u8]) -> Result<usize, Error> {
        match *self {}
    }
}
