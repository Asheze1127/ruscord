//! Fixed-size 48 kHz mono audio for Pico Voice.
//!
//! Only [AudioQueue] crosses into OS callbacks. Encode, jitter correction,
//! decoding and mixing run on a worker at 20 ms intervals.

mod codec;
mod playout;
mod queue;

pub use codec::{Encoder, Packet};
pub use playout::{Stats, Voice, finish_mix};
pub use queue::AudioQueue;

pub const RATE: usize = 48_000;
pub const SAMPLES: usize = RATE / 50;
pub type Frame = [f32; SAMPLES];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidBitrate,
    InvalidGain,
    InvalidSample,
    InvalidPacket,
    Opus(i32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBitrate => f.write_str("音声ビットレートは 24〜48 kbps です"),
            Self::InvalidGain => f.write_str("音量は 0〜200% で指定してください"),
            Self::InvalidSample => f.write_str("入力音声に不正な値があります"),
            Self::InvalidPacket => f.write_str("Opus パケットが不正です"),
            Self::Opus(code) => write!(f, "Opus エラー ({code})"),
        }
    }
}

impl std::error::Error for Error {}
