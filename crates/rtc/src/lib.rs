//! Single-owner WebRTC transport. The caller serializes SDP operations on
//! its signaling worker. Media callbacks never enter the audio device layer.
#[cfg(any(feature = "native", test))]
mod inbox;
#[cfg(any(feature = "native", test))]
mod rtp;
#[cfg(any(feature = "native", test))]
mod sdp;
#[cfg(test)]
mod tests;

#[cfg(feature = "native")]
mod native;
#[cfg(feature = "native")]
pub use native::Peer;
#[cfg(not(feature = "native"))]
mod unavailable;
#[cfg(not(feature = "native"))]
pub use unavailable::Peer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Mic,
    Screen,
    ScreenAudio,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    New,
    Connecting,
    Connected,
    Disconnected,
    Failed,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    InvalidIce,
    InvalidSdp,
    InvalidFrame,
    MissingTrack,
    NotReady,
    Native(i32),
    Timeout,
    Entropy,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WebRTC {self:?}")
    }
}
impl std::error::Error for Error {}

pub struct Frame {
    pub mid: String,
    /// Audio RTP sequence number. Video counts complete access units instead.
    pub seq: u16,
    /// Sender RTP time, wrapping at 2^32. Audio 48 kHz, video 90 kHz.
    pub tick: u32,
    pub data: Vec<u8>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    /// Encoded payload bytes only, excluding protocol overhead.
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    /// RTCP receiver report round trip to peer (SFU), when available.
    pub rtt_ms: Option<u32>,
    /// Worst inbound audio interarrival jitter, RFC 3550.
    pub jitter_ms: f32,
    /// Cumulative missing % across currently subscribed audio tracks.
    pub loss_percent: f32,
}
