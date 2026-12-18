//! Drive production Mixer ticks directly, independent of clocks and device I/O.
use super::*;
use crate::session::Transport;
use pico_rtc::{Frame as Packet, State, Stats};

type Handle = Arc<Mutex<Wire>>;
const IDR: &[u8] = &[0, 0, 0, 1, 0x65, 0x88, 0x84];

#[derive(Default)]
struct Wire {
    incoming: VecDeque<Packet>,
    sent: Vec<Packet>,
    fail: Option<&'static str>,
    request: bool,
    stats: Stats,
}

impl Transport for Wire {
    fn offer(&mut self, _: Kind) -> Result<(String, String)> {
        panic!("mixer must not negotiate")
    }

    fn accept(&mut self, _: &str) -> Result<()> {
        panic!("mixer must not negotiate")
    }

    fn answer(&mut self, _: &str, _: &str, _: Kind) -> Result<String> {
        panic!("mixer must not negotiate")
    }

    fn remove(&mut self, _: &str) {
        panic!("mixer must not control subscriptions")
    }

    fn state(&self) -> State {
        State::Connected
    }

    fn send(&mut self, mid: &str, data: &[u8], tick: u32) -> Result<()> {
        if self.fail == Some(mid) {
            return Err(Failure::Transport);
        }
        self.sent.push(Packet {
            mid: mid.to_owned(),
            seq: self.sent.len() as u16,
            tick,
            data: data.to_vec(),
        });
        Ok(())
    }

    fn recv(&mut self) -> Option<Packet> {
        self.incoming.pop_front()
    }

    fn stats(&self) -> Stats {
        self.stats
    }

    fn pli(&mut self) -> bool {
        std::mem::take(&mut self.request)
    }
}

fn incoming(peer: &Handle, mid: &str, seq: u16, tick: u32, bytes: &[u8]) {
    lock(peer).incoming.push_back(Packet {
        mid: mid.to_owned(),
        seq,
        tick,
        data: bytes.to_vec(),
    });
}

fn route(mid: &str, kind: Kind, local: bool) -> Route {
    Route {
        id: format!("track-{mid}"),
        mid: mid.into(),
        owner: if local { "me" } else { "peer" }.into(),
        kind,
        local,
    }
}

fn settings() -> Settings {
    Settings {
        routes: vec![route("tx", Kind::Mic, true), route("rx", Kind::Mic, false)],
        me: "me".into(),
        ..Settings::default()
    }
}

fn tone() -> Frame {
    std::array::from_fn(|i| 0.23 * (i as f32 * std::f32::consts::TAU / 96.0).sin())
}

fn peak(samples: &Frame) -> f32 {
    samples.iter().fold(0.0_f32, |p, x| p.max(x.abs()))
}

fn output(io: &Io) -> Frame {
    let mut pcm = [0.0; SAMPLES];
    assert_eq!(io.speaker.pop(&mut pcm), SAMPLES);
    pcm
}

fn begin_share(io: &Io, video: &Handle) -> Settings {
    *lock(&io.tx) = Some(VideoQueue::default());
    io.capturing.store(true, Release);
    let routes = vec![
        route("screen", Kind::Screen, true),
        route("game", Kind::ScreenAudio, true),
    ];
    Settings {
        sender: Some((video.clone(), routes)),
        ..settings()
    }
}

#[test]
fn microphone_barriers_clear_lookahead_and_only_allow_silent_keepalives() -> Result<()> {
    let io = Io::default();
    let peer = Handle::default();
    let cfg = settings();
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    io.transmitting.store(true, Release);
    io.mic.push(&tone());
    mix.tick(&cfg)?;
    assert_eq!(lock(&peer).sent.len(), 1);
    io.pending.store(1, Release);
    io.mic.push(&tone());
    mix.tick(&cfg)?;
    io.silence();
    io.pending.store(0, Release);
    io.mic.push(&tone()); // Simulate a late callback from the previous generation.
    mix.tick(&cfg)?;
    assert!(io.mic.is_empty());
    assert_eq!(lock(&peer).sent.len(), 1);
    mix.n = 500;
    mix.tick(&cfg)?;
    io.transmitting.store(true, Release);
    io.mic.push(&[0.0; SAMPLES]);
    mix.tick(&cfg)?;
    let peer = lock(&peer);
    assert_eq!(peer.sent.len(), 3);
    assert_eq!(peer.sent[0].mid, "tx");
    assert_eq!(peer.sent[1].data, [0xf8, 0xff, 0xfe]);
    assert_eq!(peer.sent[2].tick, 501 * 960);
    let silence = Encoder::new(32)?.encode(&[0.0; SAMPLES])?;
    assert_eq!(peer.sent[2].data, silence.as_slice());
    assert!(lock(&io.tx).is_none() && lock(&io.rx).is_none());
    assert!(mix.music.is_none());
    Ok(())
}

#[test]
fn malformed_packets_do_not_interrupt_other_audio_or_open_video() -> Result<()> {
    let io = Io::default();
    io.audible.store(true, Release);
    let peer = Handle::default();
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    let mut cfg = settings();
    let mut codec = Encoder::new(32)?;
    cfg.routes.push(route("broken", Kind::Mic, false));
    for i in 0..5 {
        incoming(&peer, "broken", i, 0, &[255]);
        incoming(&peer, "unknown", i, 0, IDR);
        incoming(&peer, "tx", i, 0, IDR);
        incoming(&peer, "rx", i, 0, codec.encode(&tone())?.as_slice());
        mix.tick(&cfg)?;
        let pcm = output(&io);
        assert_eq!(peak(&pcm) > 0.04, i >= 2);
    }
    assert_eq!(mix.voices.len(), 2);
    assert_eq!(mix.voices["broken"].stats().received, 0);
    assert_eq!(mix.voices["rx"].stats().received, 5);
    assert!(lock(&io.levels).speaking.contains("peer"));
    assert!(lock(&io.rx).is_none());
    io.audible.store(false, Release);
    cfg.routes.clear();
    mix.tick(&cfg)?;
    assert!(mix.voices.is_empty() && io.speaker.is_empty());
    Ok(())
}

#[test]
fn watched_video_is_bounded_and_game_volume_is_independent_of_voice() -> Result<()> {
    let io = Io::default();
    io.audible.store(true, Release);
    *lock(&io.rx) = Some(VideoQueue::default());
    let peer = Handle::default();
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    let mut cfg = settings();
    cfg.routes.push(route("v", Kind::Screen, false));
    cfg.routes.push(route("g", Kind::ScreenAudio, false));
    cfg.gains.insert("peer".into(), 0.0);
    let mut game = Encoder::music(48)?;
    let mut mic = Encoder::new(32)?;
    for i in 0..10 {
        if i == 2 {
            io.watching.store(true, Release);
        }
        if i == 7 {
            cfg.gains.insert("screen_audio".into(), 0.0);
        }
        if i == 8 {
            cfg.gains.insert("peer".into(), 1.0);
        }
        incoming(&peer, "v", i, u32::from(i) * 3000, IDR);
        incoming(&peer, "g", i, 0, game.encode(&tone())?.as_slice());
        incoming(&peer, "rx", i, 0, mic.encode(&tone())?.as_slice());
        mix.tick(&cfg)?;
        assert_eq!(peak(&output(&io)) > 0.04, (4..7).contains(&i) || i >= 8);
        if i < 2 {
            assert!(lock(&io.rx).as_mut().unwrap().pop().is_none());
        }
    }
    assert_eq!(
        lock(&io.rx).as_mut().unwrap().pop(),
        Some((IDR.to_vec(), 21000))
    );
    io.stop_watch();
    incoming(&peer, "v", 10, 30000, IDR);
    mix.tick(&cfg)?;
    assert!(lock(&io.rx).is_none());
    Ok(())
}

#[test]
fn game_capture_and_keyframe_requests_stop_independently_of_mic() -> Result<()> {
    let io = Io::default();
    let peer = Handle::default();
    let video = Handle::default();
    let cfg = begin_share(&io, &video);
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    lock(&video).request = true;
    lock(&io.tx).as_mut().unwrap().push(IDR.to_vec(), 9000);
    io.game.push(&tone());
    mix.tick(&cfg)?;
    assert!(lock(&io.tx).as_ref().unwrap().request);
    {
        let sender = lock(&video);
        assert_eq!(sender.sent.len(), 2);
        assert_eq!(sender.sent[0].mid, "screen");
        assert_eq!(sender.sent[0].tick, 9000);
        assert_eq!(sender.sent[0].data, IDR);
        assert_eq!(sender.sent[1].mid, "game");
        let mut decoded = Voice::new()?;
        decoded.push(0, &sender.sent[1].data)?;
        let mut pcm = [0.0; SAMPLES];
        for _ in 0..3 {
            decoded.mix(&mut pcm, 1.0)?;
        }
        assert!(peak(&pcm) > 0.04);
    }
    io.stop_share();
    mix.tick(&cfg)?;
    mix.tick(&settings())?;
    assert!(mix.music.is_none() && io.game.is_empty());
    assert_eq!(lock(&video).sent.len(), 2);
    assert!(!io.transmitting.load(Acquire));
    Ok(())
}

#[test]
fn screen_failure_does_not_evict_voice_and_voice_failure_is_reported() -> Result<()> {
    let io = Io::default();
    let peer = Handle::default();
    let video = Handle::default();
    let cfg = begin_share(&io, &video);
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    lock(&video).fail = Some("screen");
    lock(&io.tx).as_mut().unwrap().push(IDR.to_vec(), 42);
    io.transmitting.store(true, Release);
    for _ in 0..2 {
        io.mic.push(&tone());
        mix.tick(&cfg)?;
    }
    assert!(io.screen_failed.load(Acquire));
    assert!(!io.capturing.load(Acquire));
    assert!(lock(&io.tx).is_none());
    assert_eq!(lock(&peer).sent.len(), 2);
    lock(&peer).fail = Some("tx");
    io.mic.push(&tone());
    assert_eq!(mix.tick(&cfg), Err(Failure::Transport));
    Ok(())
}

#[test]
fn control_contention_never_blocks_mixer_and_stats_are_published_at_one_hz() -> Result<()> {
    let io = Io::default();
    let peer = Handle::default();
    let video = Handle::default();
    let cfg = begin_share(&io, &video);
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    lock(&peer).stats = Stats {
        tx_bytes: 100,
        rx_bytes: 500,
        rtt_ms: Some(25),
        loss_percent: 1.25,
        jitter_ms: 3.8,
    };
    lock(&video).stats.tx_bytes = 2048;
    {
        let _voice_negotiating = lock(&peer);
        let _video_negotiating = lock(&video);
        mix.tick(&cfg)?;
    }
    for _ in 1..49 {
        mix.tick(&cfg)?;
    }
    assert_eq!(lock(&io.levels).stats.sent, 0);
    mix.tick(&cfg)?;
    let stats = lock(&io.levels).stats.clone();
    assert_eq!((stats.sent, stats.received), (2148, 500));
    assert_eq!((stats.rtt_ms, stats.jitter_ms), (25, 4));
    assert_eq!(stats.loss_pct, 1.25);
    Ok(())
}

#[test]
fn inbound_burst_has_a_work_limit_and_invalid_video_is_discarded() -> Result<()> {
    let io = Io::default();
    let peer = Handle::default();
    let mut mix = Mixer::new(&io, Some(peer.clone()))?;
    let mut cfg = settings();
    cfg.routes.push(route("screen", Kind::Screen, false));
    io.watching.store(true, Release);
    *lock(&io.rx) = Some(VideoQueue::default());
    for i in 0..64 {
        incoming(&peer, "unknown", i, 0, IDR);
    }
    incoming(&peer, "screen", 64, 77, &[]);
    incoming(&peer, "screen", 65, 78, IDR);
    mix.tick(&cfg)?;
    assert_eq!(lock(&peer).incoming.len(), 2);
    assert!(lock(&io.rx).as_mut().unwrap().pop().is_none());
    mix.tick(&cfg)?;
    assert!(lock(&peer).incoming.is_empty());
    let mut rx = lock(&io.rx);
    let queue = rx.as_mut().unwrap();
    assert_eq!(queue.pop(), Some((IDR.to_vec(), 78)));
    queue.push(vec![1; MAX_VIDEO + 1], 79);
    assert!(queue.pop().is_none());
    Ok(())
}
