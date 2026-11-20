//! Process registration state owned by the SCHED message loop.

use common::error::{Error, Result};
use common::Endpoint;

const MAX_PROCS: usize = 64;

#[derive(Clone, Copy)]
struct SchedProc {
    endpoint: Endpoint,
    nice: i8,
}

pub struct ProcessTable {
    entries: [Option<SchedProc>; MAX_PROCS],
}

impl ProcessTable {
    pub const fn new() -> Self {
        Self { entries: [None; MAX_PROCS] }
    }

    fn find(&self, endpoint: Endpoint) -> Option<usize> {
        self.entries.iter().position(|entry| entry.is_some_and(|proc| proc.endpoint == endpoint))
    }

    pub fn start(&mut self, endpoint: Endpoint) -> Result<()> {
        if self.find(endpoint).is_none() {
            let slot = self.entries.iter_mut().find(|entry| entry.is_none()).ok_or(Error::NoSpc)?;
            *slot = Some(SchedProc { endpoint, nice: 0 });
        }
        Ok(())
    }

    pub fn stop(&mut self, endpoint: Endpoint) -> Result<()> {
        let index = self.find(endpoint).ok_or(Error::Srch)?;
        self.entries[index] = None;
        Ok(())
    }

    pub fn set_nice(&mut self, endpoint: Endpoint, nice: i32) -> Result<()> {
        if !(-20..=19).contains(&nice) {
            return Err(Error::Inval);
        }
        let index = self.find(endpoint).ok_or(Error::Srch)?;
        let proc = self.entries[index].as_mut().ok_or(Error::Srch)?;
        proc.nice = nice as i8;
        Ok(())
    }

    pub fn nice(&self, endpoint: Endpoint) -> Result<i8> {
        self.find(endpoint)
            .and_then(|index| self.entries[index])
            .map(|proc| proc.nice)
            .ok_or(Error::Srch)
    }
}
