//! Additional application-level checks before libdatachannel negotiates SDP.
//! libdatachannel performs digest format and DTLS certificate verification.
use super::{Error, Kind};

pub const MAX_SDP: usize = 128 * 1024;

pub fn validate(sdp: &str) -> Result<(), Error> {
    if sdp.len() > MAX_SDP || sdp.contains('\0') || sdp.lines().next() != Some("v=0") {
        return Err(Error::InvalidSdp);
    }
    let mut fingerprint = false;
    let mut sections = 0;
    for line in sdp.lines() {
        if let Some(hash) = line.strip_prefix("a=fingerprint:") {
            if !hash.starts_with("sha-256 ") {
                return Err(Error::InvalidSdp);
            }
            fingerprint = true;
        }
        if let Some(media) = line.strip_prefix("m=") {
            sections += 1;
            let mut attrs = media.split_ascii_whitespace();
            if !matches!(attrs.next(), Some("video" | "audio"))
                || attrs.nth(1) != Some("UDP/TLS/RTP/SAVPF")
            {
                return Err(Error::InvalidSdp);
            }
        }
    }
    if !fingerprint || !(1..=128).contains(&sections) {
        return Err(Error::InvalidSdp);
    }
    Ok(())
}

pub fn payload(sdp: &str, mid: &str, kind: Kind) -> Result<u8, Error> {
    codec(sdp, mid, kind, "a=sendonly")
}

pub fn accept(sdp: &str, mid: &str, kind: Kind, expected: u8) -> Result<(), Error> {
    if codec(sdp, mid, kind, "a=recvonly")? != expected {
        return Err(Error::InvalidSdp);
    }
    Ok(())
}

fn section<'a>(sdp: &'a str, mid: &str, direction: &str) -> Result<&'a str, Error> {
    validate(sdp)?;
    if mid.is_empty() || mid.len() > 64 || !mid.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::InvalidSdp);
    }
    let mut sections = sdp
        .split("\nm=")
        .skip(1)
        .map(str::trim_end)
        .filter(|s| s.lines().any(|l| l.strip_prefix("a=mid:") == Some(mid)));
    let found = sections.next().ok_or(Error::MissingTrack)?;
    if sections.next().is_some() || !found.lines().any(|l| l == direction || l == "a=sendrecv") {
        return Err(Error::InvalidSdp);
    }
    Ok(found)
}

fn codec(sdp: &str, mid: &str, kind: Kind, direction: &str) -> Result<u8, Error> {
    let media = section(sdp, mid, direction)?;
    let mut attrs = media
        .lines()
        .next()
        .unwrap_or_default()
        .split_ascii_whitespace();
    let (ty, codec) = match kind {
        Kind::Mic | Kind::ScreenAudio => ("audio", "opus/48000/2"),
        Kind::Screen => ("video", "H264/90000"),
    };
    if attrs.next() != Some(ty) || attrs.next() == Some("0") {
        return Err(Error::InvalidSdp);
    }
    let payloads = attrs.skip(1);
    media
        .lines()
        .find_map(|line| {
            let (pt, name) = line.strip_prefix("a=rtpmap:")?.split_once(' ')?;
            let parsed = pt.parse::<u8>().ok()?;
            (parsed <= 127 && name.eq_ignore_ascii_case(codec) && payloads.clone().any(|p| p == pt))
                .then_some(parsed)
        })
        .ok_or(Error::InvalidSdp)
}
