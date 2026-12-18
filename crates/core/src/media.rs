use crate::model::{Failure, Metrics, Result};
use crate::session::{Link, Route};
use pico_audio::{AudioQueue, Encoder, Frame, SAMPLES, Voice, finish_mix};
use pico_rtc::Kind;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU64, Ordering::*},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub const MAX_VIDEO: usize = 4 << 20;

#[derive(Default)]
pub struct VideoQueue {
    pub(super) units: VecDeque<(Vec<u8>, u32)>,
    pub request: bool,
}

impl VideoQueue {
    pub fn push(&mut self, bytes: Vec<u8>, tick: u32) {
        if bytes.is_empty() || bytes.len() > MAX_VIDEO {
            return;
        }
        if self.units.len() == 3 {
            self.units.pop_front();
            self.request = true;
        }
        self.units.push_back((bytes, tick));
    }

    pub fn pop(&mut self) -> Option<(Vec<u8>, u32)> {
        self.units.pop_front()
    }
}

#[derive(Default)]
pub struct Io {
    pub mic: AudioQueue,
    pub speaker: AudioQueue,
    pub game: AudioQueue,
    pub transmitting: AtomicBool,
    pub audible: AtomicBool,
    pub capturing: AtomicBool,
    pub watching: AtomicBool,
    pub generation: AtomicU64,
    pub pending: AtomicU64,
    pub screen_failed: AtomicBool,
    pub shutdown: AtomicBool,
    pub tx: Mutex<Option<VideoQueue>>,
    pub rx: Mutex<Option<VideoQueue>>,
    pub levels: Mutex<Levels>,
}

#[derive(Default)]
pub struct Levels {
    pub speaking: HashSet<String>,
    pub stats: Metrics,
}

impl Io {
    pub fn silence(&self) {
        self.transmitting.store(false, Release);
        self.generation.fetch_add(1, AcqRel);
        self.mic.clear();
    }

    pub fn stop(&self) {
        self.silence();
        self.audible.store(false, Release);
        self.speaker.clear();
        self.stop_share();
        self.stop_watch();
        *lock(&self.levels) = Levels::default();
    }

    pub fn stop_share(&self) {
        self.capturing.store(false, Release);
        *lock(&self.tx) = None;
        self.game.clear();
    }

    pub fn stop_watch(&self) {
        self.watching.store(false, Release);
        *lock(&self.rx) = None;
    }
}

#[derive(Default, Clone)]
pub struct Settings {
    pub gains: HashMap<String, f32>,
    pub routes: Vec<Route>,
    pub sender: Option<(Link, Vec<Route>)>,
    pub me: String,
}

pub struct Media {
    settings: Arc<Mutex<Arc<Settings>>>,
    done: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Media {
    pub fn start(io: Arc<Io>, link: Option<Link>, settings: Settings) -> Result<Self> {
        let settings = Arc::new(Mutex::new(Arc::new(settings)));
        let done = Arc::new(AtomicBool::new(false));
        let (stop, cfg) = (done.clone(), settings.clone());
        let task = thread::Builder::new()
            .name("pico-mix".into())
            .spawn(move || {
                let mut engine = Mixer::new(&io, link)?;
                let mut deadline = Instant::now();
                while !stop.load(Acquire) && !io.shutdown.load(Acquire) {
                    let current = lock(&cfg).clone();
                    engine.tick(&current)?;
                    deadline += Duration::from_millis(20);
                    let now = Instant::now();
                    if deadline <= now {
                        deadline = now;
                    } else {
                        thread::sleep(deadline - now);
                    }
                }
                Ok(())
            })
            .map_err(|_| Failure::Device)?;
        Ok(Self {
            settings,
            done,
            thread: Some(task),
        })
    }

    pub fn update(&self, settings: Settings) {
        *lock(&self.settings) = Arc::new(settings);
    }

    pub fn failed(&self) -> bool {
        self.thread.as_ref().is_none_or(|h| h.is_finished())
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        self.done.store(true, Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Mixer<'a> {
    io: &'a Io,
    link: Option<Link>,
    codec: Encoder,
    music: Option<Encoder>,
    voices: HashMap<String, Voice>,
    generation: u64,
    n: u32,
    talking: HashSet<String>,
    metrics: Metrics,
}

impl From<pico_audio::Error> for Failure {
    fn from(_: pico_audio::Error) -> Self {
        Self::Device
    }
}

impl<'a> Mixer<'a> {
    fn new(io: &'a Io, link: Option<Link>) -> Result<Self> {
        Ok(Self {
            io,
            link,
            codec: Encoder::new(32)?,
            music: None,
            voices: HashMap::new(),
            generation: io.generation.load(Acquire),
            n: 0,
            talking: HashSet::new(),
            metrics: Metrics::default(),
        })
    }

    fn tick(&mut self, cfg: &Settings) -> Result<()> {
        let generation = self.io.generation.load(Acquire);
        if self.generation != generation {
            self.codec.reset()?;
            self.generation = generation;
            self.io.mic.clear();
        }
        self.send_mic(cfg)?;
        if let Some((link, routes)) = &cfg.sender {
            if self.share(link, routes).is_err() {
                self.io.stop_share();
                self.io.screen_failed.store(true, Release);
            }
        } else {
            self.music = None;
        }
        self.receive(cfg)?;
        self.play(cfg)?;
        self.n = self.n.wrapping_add(1);
        if self.n.is_multiple_of(5) {
            let mut levels = lock(&self.io.levels);
            std::mem::swap(&mut levels.speaking, &mut self.talking);
            self.talking.clear();
            if self.n.is_multiple_of(50) {
                self.metrics.overruns = self.io.mic.dropped() + self.io.speaker.dropped();
                levels.stats = self.metrics.clone();
            }
        }
        Ok(())
    }

    fn send_mic(&mut self, cfg: &Settings) -> Result<()> {
        let mut pcm = [0.0; SAMPLES];
        let enabled = self.io.transmitting.load(Acquire) && self.io.pending.load(Acquire) == 0;
        let mut packet = None;
        if enabled && self.io.mic.pop(&mut pcm) > 0 {
            if pcm.iter().any(|x| x.abs() >= 0.035) && !self.talking.contains(&cfg.me) {
                self.talking.insert(cfg.me.clone());
            }
            packet = Some(self.codec.encode(&pcm)?);
        }
        // Keep an idle publication alive without sending microphone samples.
        let data = match &packet {
            Some(p)
                if self.io.transmitting.load(Acquire)
                    && self.io.pending.load(Acquire) == 0
                    && self.io.generation.load(Acquire) == self.generation =>
            {
                p.as_slice()
            }
            None if self.link.is_some() && self.n.is_multiple_of(500) => &[0xf8, 0xff, 0xfe],
            _ => return Ok(()),
        };
        if let Some(link) = &self.link {
            if let Some(route) = cfg.routes.iter().find(|r| r.local && r.kind == Kind::Mic)
                && let Ok(mut peer) = link.try_lock()
            {
                peer.send(&route.mid, data, self.n.wrapping_mul(SAMPLES as u32))?;
            }
        } else if let Some(voice) = self.voices.get_mut("local") {
            voice.push(self.n as u16, data)?;
            self.metrics.sent += data.len() as u64;
            self.metrics.received = self.metrics.sent;
        }
        Ok(())
    }

    fn share(&mut self, link: &Link, routes: &[Route]) -> Result<()> {
        if !self.io.capturing.load(Acquire) {
            return Ok(());
        }
        let Ok(mut peer) = link.try_lock() else {
            return Ok(());
        };
        for route in routes {
            if route.kind == Kind::Screen {
                let unit = lock(&self.io.tx).as_mut().and_then(|q| {
                    q.request |= peer.pli();
                    q.pop()
                });
                if let Some((bytes, tick)) = unit
                    && self.io.capturing.load(Acquire)
                {
                    peer.send(&route.mid, &bytes, tick)?;
                }
            } else if route.kind == Kind::ScreenAudio {
                if self.music.is_none() {
                    self.music = Some(Encoder::music(48)?);
                }
                let mut pcm = [0.0; SAMPLES];
                self.io.game.pop(&mut pcm);
                if let Some(codec) = &mut self.music {
                    let packet = codec.encode(&pcm)?;
                    if self.io.capturing.load(Acquire) {
                        peer.send(&route.mid, packet.as_slice(), self.n.wrapping_mul(960))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, cfg: &Settings) -> Result<()> {
        self.voices
            .retain(|mid, _| cfg.routes.iter().any(|r| !r.local && r.mid == *mid));
        for r in &cfg.routes {
            if !r.local && r.kind != Kind::Screen && !self.voices.contains_key(&r.mid) {
                self.voices.insert(r.mid.clone(), Voice::new()?);
            }
        }
        let Some(link) = &self.link else {
            return Ok(());
        };
        let Ok(mut peer) = link.try_lock() else {
            return Ok(());
        };
        for _ in 0..64 {
            let Some(frame) = peer.recv() else { break };
            let Some(route) = cfg.routes.iter().find(|r| !r.local && r.mid == frame.mid) else {
                continue;
            };
            if route.kind == Kind::Screen {
                if self.io.watching.load(Acquire)
                    && let Some(q) = lock(&self.io.rx).as_mut()
                {
                    q.push(frame.data, frame.tick);
                }
            } else if let Some(voice) = self.voices.get_mut(&route.mid) {
                // Corrupt packets are treated as loss, never fatal to other speakers.
                let _ = voice.push(frame.seq, &frame.data);
            }
        }
        if self.n % 50 == 49 {
            let s = peer.stats();
            self.metrics = Metrics {
                sent: s.tx_bytes,
                received: s.rx_bytes,
                rtt_ms: s.rtt_ms.unwrap_or(0),
                jitter_ms: s.jitter_ms.round() as u32,
                loss_pct: s.loss_percent,
                overruns: 0,
            };
            if let Some((video, _)) = &cfg.sender
                && let Ok(sender) = video.try_lock()
            {
                let vs = sender.stats();
                self.metrics.sent += vs.tx_bytes;
                self.metrics.received += vs.rx_bytes;
            }
        }
        Ok(())
    }

    fn play(&mut self, cfg: &Settings) -> Result<()> {
        let mut pcm: Frame = [0.0; SAMPLES];
        for r in cfg.routes.iter().filter(|r| !r.local) {
            let Some(voice) = self.voices.get_mut(&r.mid) else {
                continue;
            };
            let key = if r.kind == Kind::ScreenAudio {
                "screen_audio"
            } else {
                &r.owner
            };
            if r.kind == Kind::ScreenAudio && !self.io.watching.load(Acquire) {
                continue;
            }
            let gain = cfg.gains.get(key).copied().unwrap_or(1.0);
            if voice.mix(&mut pcm, gain)? && r.kind == Kind::Mic && !self.talking.contains(key) {
                self.talking.insert(key.into());
            }
        }
        if self.io.audible.load(Acquire) {
            finish_mix(&mut pcm);
            self.io.speaker.push(&pcm);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_is_demand_only_bounded_and_released() {
        let io = Io::default();
        assert!(lock(&io.rx).is_none() && lock(&io.tx).is_none());
        let mut q = VideoQueue::default();
        for i in 0..5 {
            q.push(vec![1], i);
        }
        assert_eq!(q.pop().unwrap().1, 2);
        assert!(q.request);
        *lock(&io.tx) = Some(q);
        io.stop();
        assert!(lock(&io.tx).is_none());
    }
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod media_tests;
