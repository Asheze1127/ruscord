use super::{callbacks, check, ffi};
use crate::{Error, Kind};
use std::ffi::{CStr, CString};

pub struct Track(pub i32);
impl Drop for Track {
    fn drop(&mut self) {
        // SAFETY: every owned track id is deleted once.
        unsafe { ffi::rtcDeleteTrack(self.0) };
    }
}

pub struct Channel {
    pub track: Track,
    pub kind: Kind,
    pub source: Option<u32>,
}

impl Channel {
    pub fn publish(pc: i32, mid: &str, kind: Kind) -> Result<Self, Error> {
        let ssrc = getrandom::u32().map_err(|_| Error::Entropy)?.max(1);
        let mid = CString::new(mid).map_err(|_| Error::InvalidSdp)?;
        let video = kind == Kind::Screen;
        let media = ffi::Media {
            direction: 1,                       // RTC_DIRECTION_SENDONLY
            codec: if video { 0 } else { 128 }, // H264 or Opus
            pt: if video { 102 } else { 111 },
            ssrc,
            mid: mid.as_ptr(),
            name: c"pico".as_ptr(),
            msid: c"pico".as_ptr(),
            track_id: mid.as_ptr(),
            profile: if video {
                c"level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e028".as_ptr()
            } else {
                c"minptime=10;useinbandfec=1".as_ptr()
            },
        };
        // SAFETY: rtcAddTrackEx copies the strings before returning.
        let track = Track(check(unsafe { ffi::rtcAddTrackEx(pc, &media) })?);
        track.packetizer(&media, video)?;
        Ok(Self {
            track,
            kind,
            source: Some(ssrc),
        })
    }

    pub fn send(&self, bytes: &[u8], tick: u32) -> Result<(), Error> {
        if self.source.is_none() {
            return Err(Error::MissingTrack);
        }
        let video = self.kind == Kind::Screen;
        let max_size = if video { 4 * 1024 * 1024 } else { 1275 };
        if bytes.is_empty()
            || bytes.len() > max_size
            || video && !bytes.starts_with(&[0, 0, 1]) && !bytes.starts_with(&[0, 0, 0, 1])
        {
            return Err(Error::InvalidFrame);
        }
        let id = self.track.0;
        // SAFETY: serialized by Peer, binary length fits i32, copied synchronously.
        unsafe {
            if !ffi::rtcIsOpen(id) {
                return Err(Error::NotReady);
            }
            check(ffi::rtcSetTrackRtpTimestamp(id, tick))?;
            check(ffi::rtcSendMessage(
                id,
                bytes.as_ptr().cast(),
                bytes.len() as i32,
            ))?;
        }
        Ok(())
    }
}

impl Track {
    pub fn mid(&self) -> Result<String, Error> {
        let mut bytes = [0u8; 65];
        // SAFETY: provides the actual buffer capacity, including the terminator.
        check(unsafe {
            ffi::rtcGetTrackMid(self.0, bytes.as_mut_ptr().cast(), bytes.len() as i32)
        })?;
        CStr::from_bytes_until_nul(&bytes)
            .ok()
            .and_then(|s| s.to_str().ok())
            .map(str::to_owned)
            .ok_or(Error::InvalidSdp)
    }

    fn packetizer(&self, media: &ffi::Media, video: bool) -> Result<(), Error> {
        let config = ffi::Packetizer {
            ssrc: media.ssrc,
            cname: c"pico".as_ptr(),
            pt: media.pt as u8,
            clock: if video { 90_000 } else { 48_000 },
            seq: getrandom::u32().map_err(|_| Error::Entropy)? as u16,
            max_fragment: 1120,
            nal_separator: 3, // Both three and four byte Annex B prefixes.
            ..Default::default()
        };
        // SAFETY: C copies config and strings. Callbacks use a non-dereferenced token.
        unsafe {
            if video {
                check(ffi::rtcSetH264Packetizer(self.0, &config))?;
                check(ffi::rtcChainRtcpNackResponder(self.0, 128))?;
                check(ffi::rtcChainPliHandler(self.0, callbacks::on_pli))?;
            } else {
                check(ffi::rtcSetOpusPacketizer(self.0, &config))?;
            }
            check(ffi::rtcChainRtcpSrReporter(self.0))?;
            check(ffi::rtcSetMessageCallback(self.0, callbacks::on_message))?;
        }
        Ok(())
    }

    pub fn receiver(&self, kind: Kind) -> Result<(), Error> {
        // SAFETY: installs only static callbacks. Raw audio RTP preserves real
        // sequence numbers for loss concealment, video uses Annex B framing.
        unsafe {
            if kind == Kind::Screen {
                check(ffi::rtcSetH264Depacketizer(self.0, 1))?;
                check(ffi::rtcSetFrameCallback(self.0, callbacks::on_frame))?;
            } else {
                check(ffi::rtcSetMessageCallback(self.0, callbacks::on_message))?;
            }
            check(ffi::rtcChainRtcpReceivingSession(self.0))?;
        }
        Ok(())
    }
}
