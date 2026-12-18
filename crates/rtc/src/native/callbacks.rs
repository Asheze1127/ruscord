//! C callbacks use an integer registry key, never a pointer to Rust storage.
//! This also handles a callback racing peer shutdown. Neither registry nor
//! session locks are held across calls into libdatachannel.
use super::Track;
use super::ffi::{FrameInfo, Token};
use crate::{State, inbox::Inbox, rtp};
use std::collections::BTreeMap;
use std::ffi::c_char;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static PEERS: Mutex<BTreeMap<usize, Weak<Events>>> = Mutex::new(BTreeMap::new());

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
pub struct Buffer {
    pub state: State,
    pub gathered: bool,
    pub arrivals: Vec<Track>,
    pub senders: BTreeMap<i32, u32>,
    pub inbox: Inbox,
    pub rtt_ms: Option<u32>,
    pub needs_keyframe: bool,
}

pub struct Events {
    pub buffer: Mutex<Buffer>,
    start: Instant,
    key: usize,
}

impl Events {
    pub fn register(pc: i32) -> Arc<Self> {
        let key = pc as usize + 1;
        let events = Arc::new(Self {
            buffer: Mutex::default(),
            start: Instant::now(),
            key,
        });
        lock(&PEERS).insert(key, Arc::downgrade(&events));
        events
    }

    pub fn token(&self) -> Token {
        std::ptr::without_provenance_mut(self.key)
    }
    pub fn unregister(&self) {
        lock(&PEERS).remove(&self.key);
    }
}

fn lookup(key: Token) -> Option<Arc<Events>> {
    lock(&PEERS).get(&key.addr()).and_then(Weak::upgrade)
}

pub extern "C" fn on_state(_: i32, state: i32, key: Token) {
    if let Some(e) = lookup(key) {
        lock(&e.buffer).state = match state {
            0 => State::New,
            1 => State::Connecting,
            2 => State::Connected,
            3 => State::Disconnected,
            5 => State::Closed,
            _ => State::Failed,
        };
    }
}

pub extern "C" fn on_gather(_: i32, state: i32, key: Token) {
    if let Some(e) = lookup(key) {
        lock(&e.buffer).gathered = state == 2;
    }
}

pub extern "C" fn on_track(_: i32, id: i32, key: Token) {
    let track = Track(id);
    if let Some(e) = lookup(key) {
        lock(&e.buffer).arrivals.push(track);
    }
}

pub extern "C" fn on_pli(id: i32, key: Token) {
    if let Some(e) = lookup(key) {
        let mut buffer = lock(&e.buffer);
        if buffer.senders.contains_key(&id) {
            buffer.needs_keyframe = true;
        }
    }
}

// SAFETY: registered for rtcSetMessageCallback on binary media tracks.
// The callback slices are never retained, and null/oversize frames are rejected.
pub unsafe extern "C" fn on_message(id: i32, p: *const c_char, n: i32, key: Token) {
    if p.is_null() || !(1..=65535).contains(&n) {
        return;
    }
    let Some(e) = lookup(key) else { return };
    let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) };
    let mut buffer = lock(&e.buffer);
    if let Some(ssrc) = buffer.senders.get(&id) {
        if let Some(ms) = rtp::rtt(bytes, *ssrc, ntp_middle()) {
            buffer.rtt_ms = Some(ms);
        }
    } else {
        buffer
            .inbox
            .audio(id, bytes, e.start.elapsed().as_secs_f64() * 1000.0);
    }
}

fn ntp_middle() -> u32 {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = (t.as_secs() + 2_208_988_800) as u32;
    let fraction = (u64::from(t.subsec_nanos()) << 16) / 1_000_000_000;
    (seconds << 16) | fraction as u32
}

// SAFETY: registered for rtcSetFrameCallback. p and meta are borrowed from
// libdatachannel for the callback duration only.
pub unsafe extern "C" fn on_frame(
    id: i32,
    p: *const c_char,
    n: i32,
    meta: *const FrameInfo,
    key: Token,
) {
    if p.is_null() || meta.is_null() || !(1..=4 * 1024 * 1024).contains(&n) {
        return;
    }
    let Some(e) = lookup(key) else { return };
    let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) };
    let info = unsafe { &*meta };
    lock(&e.buffer).inbox.video(id, info.tick, info.pt, bytes);
}
