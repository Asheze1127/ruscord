//! Real-time synthetic codec load. No microphone, network, SFU or video.
//! A single encoder feeds N-1 decoders with different packet offsets. The
//! same signal is replayed for every user, so this is not an acceptance run.
use pico_audio::{AudioQueue, Encoder, Error, Frame, Packet, RATE, SAMPLES, Voice, finish_mix};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const USAGE: &str = "pico-loopback [--peers 2..10] [--seconds 1..86400] \
    [--loss-percent 0..100] [--kbps 24..48] [--silent]";
const TICKS: usize = RATE / SAMPLES;
const PERIOD: Duration = Duration::from_millis(20);

struct Config {
    peers: usize,
    seconds: usize,
    loss: usize,
    kbps: u32,
    silent: bool,
}

impl Config {
    fn parse() -> Result<Self, &'static str> {
        let mut cfg = Self {
            peers: 5,
            seconds: 10,
            loss: 0,
            kbps: 32,
            silent: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            if flag == "--silent" {
                cfg.silent = true;
                continue;
            }
            let value = args.next().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
            match (flag.as_str(), value) {
                ("--peers", 2..=10) => cfg.peers = value,
                ("--seconds", 1..=86400) => cfg.seconds = value,
                ("--loss-percent", 0..=100) => cfg.loss = value,
                ("--kbps", 24..=48) => cfg.kbps = value as u32,
                _ => return Err(USAGE),
            }
        }
        Ok(cfg)
    }
}

fn fixture(tick: usize, silent: bool) -> Frame {
    if silent {
        return [0.0; SAMPLES];
    }
    std::array::from_fn(|i| {
        let t = std::f32::consts::TAU * (tick * SAMPLES + i) as f32 / RATE as f32;
        let phase = 181.0 * t + 4.0 * (5.0 * t).sin();
        let envelope = 0.08 + 0.05 * (3.0 * t).cos();
        envelope * (phase.sin() + 0.4 * (3.0 * phase).sin() + 0.2 * (7.0 * phase).sin())
    })
}

struct Loopback {
    input: AudioQueue,
    output: AudioQueue,
    encoder: Encoder,
    history: VecDeque<Packet>,
    listeners: Vec<Voice>,
    signal: Vec<Frame>,
}

#[derive(Default)]
struct Metrics {
    tx: usize,
    rx: usize,
    drops: usize,
    concealed: u64,
    peak: f32,
}

impl Loopback {
    fn new(cfg: &Config) -> Result<Self, Error> {
        let mut encoder = Encoder::new(cfg.kbps)?;
        let signal: Vec<_> = (0..TICKS).map(|i| fixture(i, cfg.silent)).collect();
        let count = cfg.peers - 1;
        let mut history = VecDeque::with_capacity(count);
        for frame in &signal[TICKS - count..] {
            history.push_front(encoder.encode(frame)?);
        }
        Ok(Self {
            input: AudioQueue::new(),
            output: AudioQueue::new(),
            encoder,
            history,
            signal,
            listeners: (0..count).map(|_| Voice::new()).collect::<Result<_, _>>()?,
        })
    }

    fn tick(&mut self, tick: usize, loss: usize, totals: &mut Metrics) -> Result<(), Error> {
        let mut pcm = [0.0; SAMPLES];
        self.input.push(&self.signal[tick % TICKS]);
        self.input.pop(&mut pcm);
        let packet = self.encoder.encode(&pcm)?;
        totals.tx += packet.as_slice().len();
        self.history.pop_back();
        self.history.push_front(packet);
        pcm.fill(0.0);
        for (i, listener) in self.listeners.iter_mut().enumerate() {
            let bytes = self.history[i].as_slice();
            // Deterministic, different loss pattern per track.
            if (tick * 37 + i * 53) % 100 < loss {
                totals.drops += 1;
            } else {
                listener.push(tick as u16, bytes)?;
                totals.rx += bytes.len();
            }
            let before = listener.stats().concealed;
            listener.mix(&mut pcm, 1.0)?;
            totals.concealed += listener.stats().concealed - before;
        }
        finish_mix(&mut pcm);
        self.output.push(&pcm);
        self.output.pop(&mut pcm);
        for sample in pcm {
            totals.peak = totals.peak.max(sample.abs());
        }
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Config::parse()?;
    let mut engine = Loopback::new(&cfg)?;
    println!(
        "second,peers,tx_payload_bytes,rx_payload_bytes,dropped_packets,\
        concealed_frames,peak,compute_p95_us,deadline_misses"
    );
    let mut due = Instant::now();
    for second in 0..cfg.seconds {
        let mut totals = Metrics::default();
        let mut micros = [0u128; TICKS];
        let mut missed = 0;
        for (index, sample) in micros.iter_mut().enumerate() {
            due += PERIOD;
            let start = Instant::now();
            engine.tick(second * TICKS + index, cfg.loss, &mut totals)?;
            *sample = start.elapsed().as_micros();
            let now = Instant::now();
            if now >= due {
                missed += 1;
            } else {
                std::thread::sleep(due - now);
            }
        }
        micros.sort_unstable();
        println!(
            "{},{},{},{},{},{},{:.6},{},{}",
            second + 1,
            cfg.peers,
            totals.tx,
            totals.rx,
            totals.drops,
            totals.concealed,
            totals.peak,
            micros[(95 * TICKS).div_ceil(100) - 1],
            missed,
        );
    }
    Ok(())
}
