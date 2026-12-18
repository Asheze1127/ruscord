use super::{Frame, Kind, Stats, rtp};
use std::collections::{BTreeMap, VecDeque};

const AUDIO_QUEUE: usize = 6;
const VIDEO_QUEUE: usize = 3;

struct Receiver {
    mid: String,
    kind: Kind,
    pt: u8,
    quality: rtp::Quality,
    queue: VecDeque<Frame>,
    video_seq: u16,
    waiting_idr: bool,
    last_request_ms: Option<u64>,
}

#[derive(Default)]
pub struct Inbox {
    tracks: BTreeMap<i32, Receiver>,
    rx_bytes: u64,
}

impl Inbox {
    pub fn add(&mut self, id: i32, mid: &str, kind: Kind, pt: u8) {
        let video = kind == Kind::Screen;
        let cap = if video { VIDEO_QUEUE } else { AUDIO_QUEUE };
        self.tracks.insert(
            id,
            Receiver {
                mid: mid.to_owned(),
                kind,
                pt,
                quality: rtp::Quality::default(),
                queue: VecDeque::with_capacity(cap),
                video_seq: 0,
                waiting_idr: video,
                last_request_ms: None,
            },
        );
    }

    pub fn remove(&mut self, id: i32) {
        self.tracks.remove(&id);
    }

    pub fn audio(&mut self, id: i32, raw: &[u8], arrival_ms: f64) {
        let Some(rx) = self.tracks.get_mut(&id) else {
            return;
        };
        let Some((seq, tick, data)) = rtp::opus(raw, rx.pt) else {
            return;
        };
        if rx.kind == Kind::Screen {
            return;
        }
        self.rx_bytes += data.len() as u64;
        if rx.quality.observe(seq, tick, arrival_ms) {
            if rx.queue.len() == AUDIO_QUEUE {
                rx.queue.pop_front();
            }
            rx.push(seq, tick, data);
        }
    }

    pub fn video(&mut self, id: i32, tick: u32, pt: u8, data: &[u8]) {
        let Some(rx) = self.tracks.get_mut(&id) else {
            return;
        };
        if rx.kind != Kind::Screen
            || rx.pt != pt
            || data.len() > 4 * 1024 * 1024
            || !data.starts_with(&[0, 0, 0, 1])
        {
            return;
        }
        self.rx_bytes += data.len() as u64;
        if rx.queue.len() == VIDEO_QUEUE {
            // Predictive frames after a local drop can reference an unseen image.
            rx.queue.clear();
            rx.waiting_idr = true;
        }
        if rx.waiting_idr {
            // The configured depacketizer always emits four-byte start codes.
            if !data
                .windows(5)
                .any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 31 == 5)
            {
                return;
            }
            rx.waiting_idr = false;
        }
        rx.video_seq = rx.video_seq.wrapping_add(1);
        rx.push(rx.video_seq, tick, data);
    }

    pub fn keyframe_due(&mut self, now_ms: u64) -> Option<i32> {
        let (id, rx) = self.tracks.iter_mut().find(|(_, rx)| rx.waiting_idr)?;
        if rx
            .last_request_ms
            .is_some_and(|t| now_ms.saturating_sub(t) < 500)
        {
            return None;
        }
        rx.last_request_ms = Some(now_ms);
        Some(*id)
    }

    pub fn pop(&mut self) -> Option<Frame> {
        self.tracks
            .values_mut()
            .filter(|r| r.kind != Kind::Screen)
            .find_map(|r| r.queue.pop_front())
            .or_else(|| self.tracks.values_mut().find_map(|r| r.queue.pop_front()))
    }

    pub fn stats(&self) -> Stats {
        let mut stats = Stats {
            rx_bytes: self.rx_bytes,
            ..Stats::default()
        };
        let mut expected = 0;
        let mut received = 0;
        for receiver in self.tracks.values() {
            expected += receiver.quality.expected;
            received += receiver.quality.received;
            stats.jitter_ms = stats.jitter_ms.max(receiver.quality.jitter_ms);
        }
        if expected != 0 {
            stats.loss_percent = 100.0 * (expected - received) as f32 / expected as f32;
        }
        stats
    }
}

impl Receiver {
    fn push(&mut self, seq: u16, tick: u32, data: &[u8]) {
        self.queue.push_back(Frame {
            mid: self.mid.clone(),
            seq,
            tick,
            data: data.to_vec(),
        });
    }
}
