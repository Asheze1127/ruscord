//! The libopus ABI used here is limited to opus.h and opus_defines.h.
//! Reference: https://opus-codec.org/docs/opus_api-1.5/
use crate::{Error, Frame, RATE, SAMPLES};
use std::ffi::{c_int, c_void};
use std::ptr::{self, NonNull};

const PAYLOAD: usize = 1275;
const VOIP: c_int = 2048;
const MUSIC: c_int = 2049;
const SET_BITRATE: c_int = 4002;
const SET_VBR: c_int = 4006;
const SET_INBAND_FEC: c_int = 4012;
const SET_PACKET_LOSS_PERC: c_int = 4014;
const SET_DTX: c_int = 4016;
const RESET_STATE: c_int = 4028;

unsafe extern "C" {
    fn opus_encoder_create(rate: i32, channels: c_int, mode: c_int, err: *mut c_int)
    -> *mut c_void;
    fn opus_encoder_ctl(state: *mut c_void, id: c_int, ...) -> c_int;
    fn opus_encoder_destroy(state: *mut c_void);
    fn opus_encode_float(
        state: *mut c_void,
        pcm: *const f32,
        samples: c_int,
        packet: *mut u8,
        capacity: i32,
    ) -> i32;
    fn opus_decoder_create(rate: i32, channels: c_int, err: *mut c_int) -> *mut c_void;
    fn opus_decoder_ctl(state: *mut c_void, id: c_int, ...) -> c_int;
    fn opus_decoder_destroy(state: *mut c_void);
    fn opus_decode_float(
        state: *mut c_void,
        packet: *const u8,
        len: i32,
        pcm: *mut f32,
        samples: c_int,
        fec: c_int,
    ) -> c_int;
    fn opus_packet_get_nb_samples(packet: *const u8, len: i32, rate: i32) -> c_int;
    fn opus_packet_parse(
        packet: *const u8,
        len: i32,
        toc: *mut u8,
        frames: *mut *const u8,
        sizes: *mut i16,
        offset: *mut c_int,
    ) -> c_int;
}

fn check(status: c_int) -> Result<(), Error> {
    if status < 0 {
        Err(Error::Opus(status))
    } else {
        Ok(())
    }
}

/// One complete 20 ms Opus payload without RTP headers.
pub struct Packet {
    data: [u8; PAYLOAD],
    len: usize,
}

impl Packet {
    pub fn as_slice(&self) -> &[u8] {
        &self.data[..self.len]
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > PAYLOAD {
            return Err(Error::InvalidPacket);
        }
        let len = bytes.len() as i32;
        let mut sizes = [0i16; 48];
        // SAFETY: bytes remains valid for len bytes, sizes has the required 48
        // slots and all other output pointers are optional per opus.h.
        let valid = unsafe {
            opus_packet_get_nb_samples(bytes.as_ptr(), len, RATE as i32) == SAMPLES as i32
                && opus_packet_parse(
                    bytes.as_ptr(),
                    len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    sizes.as_mut_ptr(),
                    ptr::null_mut(),
                ) > 0
        };
        if !valid {
            return Err(Error::InvalidPacket);
        }
        let mut data = [0; PAYLOAD];
        data[..bytes.len()].copy_from_slice(bytes);
        Ok(Self {
            data,
            len: bytes.len(),
        })
    }
}

pub struct Encoder(NonNull<c_void>);

// SAFETY: each instance owns its independent libopus state. Moving ownership
// is allowed. No references to that state escape and no concurrent access is
// permitted. Use normal thread-safe builds of libopus on supported platforms.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new(kbps: u32) -> Result<Self, Error> {
        Self::configured(kbps, VOIP)
    }

    /// Game audio is independent of the mic. Do not suppress quiet passages.
    pub fn music(kbps: u32) -> Result<Self, Error> {
        Self::configured(kbps, MUSIC)
    }

    fn configured(kbps: u32, mode: c_int) -> Result<Self, Error> {
        if !(24..=48).contains(&kbps) {
            return Err(Error::InvalidBitrate);
        }
        let mut status = 0;
        // SAFETY: valid mode, mono and 48 kHz. status is writable.
        let raw = unsafe { opus_encoder_create(RATE as i32, 1, mode, &mut status) };
        let encoder = Self(NonNull::new(raw).ok_or(Error::Opus(status))?);
        check(status)?;
        for (id, value) in [
            (SET_BITRATE, kbps as c_int * 1000),
            (SET_VBR, 1),
            (SET_INBAND_FEC, 1),
            (SET_PACKET_LOSS_PERC, 3),
            (SET_DTX, c_int::from(mode == VOIP)),
        ] {
            // SAFETY: every listed CTL takes one c_int and state is exclusive.
            check(unsafe { opus_encoder_ctl(encoder.0.as_ptr(), id, value) })?;
        }
        Ok(encoder)
    }

    /// Clear lookahead and prediction when muting or changing input.
    pub fn reset(&mut self) -> Result<(), Error> {
        // SAFETY: state is exclusively owned and this CTL takes no value.
        check(unsafe { opus_encoder_ctl(self.0.as_ptr(), RESET_STATE) })
    }

    pub fn encode(&mut self, pcm: &Frame) -> Result<Packet, Error> {
        if pcm.iter().any(|x| !x.is_finite() || x.abs() > 1.0) {
            return Err(Error::InvalidSample);
        }
        let mut data = [0; PAYLOAD];
        // SAFETY: the mono input and output lengths match the buffers exactly.
        // No other accesses to the state are possible during this call.
        let size = unsafe {
            opus_encode_float(
                self.0.as_ptr(),
                pcm.as_ptr(),
                SAMPLES as c_int,
                data.as_mut_ptr(),
                PAYLOAD as i32,
            )
        };
        check(size)?;
        Ok(Packet {
            data,
            len: size as usize,
        })
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: released once with the matching destructor from libopus.
        unsafe { opus_encoder_destroy(self.0.as_ptr()) }
    }
}

pub(crate) struct Decoder(NonNull<c_void>);

// SAFETY: same ownership and thread-safety contract as Encoder.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self, Error> {
        let mut status = 0;
        // SAFETY: valid rate and channel count with writable status.
        let raw = unsafe { opus_decoder_create(RATE as i32, 1, &mut status) };
        let decoder = Self(NonNull::new(raw).ok_or(Error::Opus(status))?);
        check(status)?;
        Ok(decoder)
    }

    pub fn reset(&mut self) -> Result<(), Error> {
        // SAFETY: state is exclusively owned and this CTL takes no value.
        check(unsafe { opus_decoder_ctl(self.0.as_ptr(), RESET_STATE) })
    }

    pub fn decode(
        &mut self,
        packet: Option<&Packet>,
        fec: bool,
        pcm: &mut Frame,
    ) -> Result<(), Error> {
        let (data, len) = match packet {
            Some(p) => (p.data.as_ptr(), p.len as i32),
            None => (ptr::null(), 0),
        };
        // SAFETY: packet is validated, or null+0 requests concealment. The
        // exclusive decoder writes at most SAMPLES mono samples into pcm.
        let size = unsafe {
            opus_decode_float(
                self.0.as_ptr(),
                data,
                len,
                pcm.as_mut_ptr(),
                SAMPLES as c_int,
                c_int::from(fec),
            )
        };
        check(size)?;
        if size as usize != SAMPLES {
            return Err(Error::InvalidPacket);
        }
        Ok(())
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: released once with the matching destructor from libopus.
        unsafe { opus_decoder_destroy(self.0.as_ptr()) }
    }
}
