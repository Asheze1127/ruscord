//! A build without libdatachannel cannot open a transport. No insecure fallback.
use super::{Error, Frame, Kind, State, Stats};

pub struct Peer {
    _disabled: (),
}

impl Peer {
    pub fn new(_: &[String]) -> Result<Self, Error> {
        Err(Error::Unavailable)
    }

    pub fn offer(&mut self, _: Kind) -> Result<(String, String), Error> {
        Err(Error::Unavailable)
    }

    pub fn accept(&mut self, _: &str) -> Result<(), Error> {
        Err(Error::Unavailable)
    }

    pub fn answer(&mut self, _: &str, _: &str, _: Kind) -> Result<String, Error> {
        Err(Error::Unavailable)
    }

    pub fn remove(&mut self, _: &str) {}

    pub fn send(&mut self, _: &str, _: &[u8], _: u32) -> Result<(), Error> {
        Err(Error::Unavailable)
    }

    pub fn recv(&mut self) -> Option<Frame> {
        None
    }

    pub fn state(&self) -> State {
        State::Closed
    }

    pub fn stats(&self) -> Stats {
        Stats::default()
    }

    pub fn take_keyframe_request(&mut self) -> bool {
        false
    }
}
