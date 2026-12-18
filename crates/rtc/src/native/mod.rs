mod callbacks;
mod ffi;
mod track;

use crate::{Error, Frame, Kind, State, Stats, sdp};
use callbacks::{Events, lock};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use track::{Channel, Track};

static ACTIVE: Mutex<usize> = Mutex::new(0);

fn check(code: i32) -> Result<i32, Error> {
    if code < 0 {
        Err(Error::Native(code))
    } else {
        Ok(code)
    }
}

/// Owns one WebRTC connection with only the requested tracks.
/// Use libdatachannel percent-encoded TURN credentials. Never log ICE URIs.
pub struct Peer {
    id: i32,
    events: Arc<Events>,
    tracks: BTreeMap<String, Channel>,
    retired: BTreeSet<String>,
    pending: Option<(String, Kind, u8)>,
    tx_bytes: u64,
    next_mid: u32,
    viewer_since: Option<Instant>,
}

impl Peer {
    pub fn new(ice_servers: &[String]) -> Result<Self, Error> {
        let id = create(ice_servers)?;
        let peer = Self {
            id,
            events: Events::register(id),
            tracks: BTreeMap::new(),
            retired: BTreeSet::new(),
            pending: None,
            tx_bytes: 0,
            next_mid: 0,
            viewer_since: None,
        };
        // SAFETY: the token is a registry key (never dereferenced). Every
        // callback is static. Tracks inherit this token when created.
        unsafe {
            ffi::rtcSetUserPointer(id, peer.events.token());
            check(ffi::rtcSetStateChangeCallback(id, callbacks::on_state))?;
            check(ffi::rtcSetGatheringStateChangeCallback(
                id,
                callbacks::on_gather,
            ))?;
            check(ffi::rtcSetTrackCallback(id, callbacks::on_track))?;
        }
        Ok(peer)
    }

    /// Start a local publication. The tuple contains its SDP MID then offer.
    /// Complete each operation before initiating the next mutation.
    pub fn offer(&mut self, kind: Kind) -> Result<(String, String), Error> {
        if self.pending.is_some()
            || self
                .tracks
                .values()
                .any(|c| c.kind == kind && c.source.is_some())
        {
            return Err(Error::NotReady);
        }
        // A remote offer can have occupied one of our intended MIDs.
        // 0.25 keeps the weak map entry after rtcDeleteTrack.
        let mid = loop {
            let candidate = format!("p{}", self.next_mid);
            self.next_mid = self.next_mid.checked_add(1).ok_or(Error::InvalidSdp)?;
            if !self.tracks.contains_key(&candidate) && !self.retired.contains(&candidate) {
                break candidate;
            }
        };
        let sender = Channel::publish(self.id, &mid, kind)?;
        let source = sender.source.ok_or(Error::MissingTrack)?;
        lock(&self.events.buffer)
            .senders
            .insert(sender.track.0, source);
        self.tracks.insert(mid.clone(), sender);
        let result = self.local(c"offer").and_then(|text| {
            let pt = sdp::payload(&text, &mid, kind)?;
            self.pending = Some((mid.clone(), kind, pt));
            Ok(text)
        });
        if result.is_err() {
            self.remove(&mid);
        }
        result.map(|text| (mid, text))
    }

    pub fn accept(&mut self, answer: &str) -> Result<(), Error> {
        let (mid, kind, pt) = self.pending.as_ref().ok_or(Error::NotReady)?;
        sdp::accept(answer, mid, *kind, *pt)?;
        self.remote(answer, c"answer")?;
        self.pending = None;
        Ok(())
    }

    /// Apply a subscription offer and return its answer. An extra or wrong
    /// incoming track is rejected instead of implicitly subscribing to it.
    pub fn answer(&mut self, offer: &str, mid: &str, kind: Kind) -> Result<String, Error> {
        if self.pending.is_some()
            || self.tracks.contains_key(mid)
            || self.retired.contains(mid)
            || self.tracks.len() >= 13
        {
            return Err(Error::InvalidSdp);
        }
        let pt = sdp::payload(offer, mid, kind)?;
        self.remote(offer, c"offer")?;
        // onTrack runs synchronously during processRemoteDescription in 0.25.
        let mut arrivals = std::mem::take(&mut lock(&self.events.buffer).arrivals);
        if arrivals.len() != 1 {
            return Err(Error::InvalidSdp);
        }
        let track = arrivals.pop().ok_or(Error::MissingTrack)?;
        if track.mid()? != mid {
            return Err(Error::InvalidSdp);
        }
        track.receiver(kind)?;
        let answer = self.local(c"answer")?;
        sdp::accept(&answer, mid, kind, pt)?;
        lock(&self.events.buffer).inbox.add(track.0, mid, kind, pt);
        if kind == Kind::Screen {
            self.viewer_since = Some(Instant::now());
        }
        self.tracks.insert(
            mid.to_owned(),
            Channel {
                track,
                kind,
                source: None,
            },
        );
        Ok(answer)
    }

    fn remote(&mut self, sdp: &str, kind: &CStr) -> Result<(), Error> {
        let text = CString::new(sdp).map_err(|_| Error::InvalidSdp)?;
        // SAFETY: SDP is parsed before return. Both strings are NUL terminated.
        check(unsafe { ffi::rtcSetRemoteDescription(self.id, text.as_ptr(), kind.as_ptr()) })?;
        if kind == c"answer" && !lock(&self.events.buffer).arrivals.is_empty() {
            return Err(Error::InvalidSdp);
        }
        Ok(())
    }

    fn local(&self, kind: &CStr) -> Result<String, Error> {
        // SAFETY: kind is a static NUL-terminated offer or answer string.
        check(unsafe { ffi::rtcSetLocalDescription(self.id, kind.as_ptr()) })?;
        let start = Instant::now();
        while !lock(&self.events.buffer).gathered {
            if start.elapsed() >= Duration::from_secs(8) {
                return Err(Error::Timeout);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut buf = vec![0u8; sdp::MAX_SDP + 1];
        // SAFETY: passed length equals the allocated writable size.
        let n = check(unsafe {
            ffi::rtcGetLocalDescription(self.id, buf.as_mut_ptr().cast(), buf.len() as i32)
        })?;
        if n <= 1 || n as usize > buf.len() {
            return Err(Error::InvalidSdp);
        }
        buf.truncate(n as usize - 1);
        String::from_utf8(buf).map_err(|_| Error::InvalidSdp)
    }

    pub fn remove(&mut self, mid: &str) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(offer, _, _)| offer == mid)
        {
            // SAFETY: undo a rejected publication while retaining other tracks.
            let result = unsafe { ffi::rtcSetLocalDescription(self.id, c"rollback".as_ptr()) };
            if result < 0 {
                lock(&self.events.buffer).state = State::Failed;
            }
            self.pending = None;
        }
        if let Some(channel) = self.tracks.remove(mid) {
            self.retired.insert(mid.to_owned());
            let mut buffer = lock(&self.events.buffer);
            buffer.senders.remove(&channel.track.0);
            buffer.inbox.remove(channel.track.0);
            if channel.kind == Kind::Screen {
                buffer.needs_keyframe = false;
                self.viewer_since = None;
            }
            // Drop the guard before the native track to avoid callback deadlock.
            drop(buffer);
        }
    }

    pub fn send(&mut self, mid: &str, data: &[u8], tick: u32) -> Result<(), Error> {
        self.tracks
            .get(mid)
            .ok_or(Error::MissingTrack)?
            .send(data, tick)?;
        self.tx_bytes += data.len() as u64;
        Ok(())
    }

    pub fn recv(&mut self) -> Option<Frame> {
        let mut events = lock(&self.events.buffer);
        let frame = events.inbox.pop();
        let due = self.viewer_since.and_then(|start| {
            events
                .inbox
                .keyframe_due(start.elapsed().as_millis() as u64)
        });
        drop(events);
        if let Some(id) = due {
            // SAFETY: id belongs to an active screen track. PLI before the
            // first SSRC is known may not reach the publisher, so retry on
            // the media worker up to twice per second until IDR arrives.
            unsafe { ffi::rtcRequestKeyframe(id) };
        }
        frame
    }

    pub fn state(&self) -> State {
        lock(&self.events.buffer).state
    }

    pub fn take_keyframe_request(&mut self) -> bool {
        std::mem::take(&mut lock(&self.events.buffer).needs_keyframe)
    }

    pub fn stats(&self) -> Stats {
        let data = lock(&self.events.buffer);
        Stats {
            tx_bytes: self.tx_bytes,
            rtt_ms: data.rtt_ms,
            ..data.inbox.stats()
        }
    }
}

fn create(servers: &[String]) -> Result<i32, Error> {
    if servers.len() > 16
        || servers.iter().any(|s| {
            s.len() > 4096
                || !s.bytes().all(|b| b.is_ascii_graphic())
                || !["stun:", "turn:", "turns:"]
                    .iter()
                    .any(|p| s.starts_with(p))
        })
    {
        return Err(Error::InvalidIce);
    }
    let list = servers
        .iter()
        .map(|s| CString::new(s.as_str()).map_err(|_| Error::InvalidIce))
        .collect::<Result<Vec<_>, _>>()?;
    let urls = list.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
    let config = ffi::Config {
        servers: if urls.is_empty() {
            std::ptr::null()
        } else {
            urls.as_ptr()
        },
        count: urls.len() as i32,
        manual_sdp: true,
        ..Default::default()
    };
    let mut count = lock(&ACTIVE);
    // SAFETY: initialization/cleanup serialized globally. libdatachannel reads
    // config and copies ICE URIs synchronously. Fingerprint checks stay enabled.
    let id = unsafe {
        if *count == 0 {
            ffi::rtcInitLogger(0, None);
            check(ffi::rtcSetThreadPoolSize(2))?;
        }
        check(ffi::rtcCreatePeerConnection(&config))?
    };
    *count += 1;
    Ok(id)
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.events.unregister();
        self.tracks.clear();
        let pending = std::mem::take(&mut lock(&self.events.buffer).arrivals);
        drop(pending);
        let mut count = lock(&ACTIVE);
        // SAFETY: exactly one owner, no subsequent calls can use this ID.
        // Global cleanup runs only after all Peer instances have closed.
        unsafe {
            ffi::rtcDeletePeerConnection(self.id);
            *count -= 1;
            if *count == 0 {
                ffi::rtcCleanup();
            }
        }
    }
}
