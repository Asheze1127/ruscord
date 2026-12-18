use crate::codec::Decoder;
use crate::{Error, Frame, Packet, SAMPLES};

const WINDOW: usize = 6; // 120 ms hard cap
const PREFILL: u8 = 2; // 40 ms
const PAUSE: u8 = 3;
const SPEECH_RMS: f32 = 0.01;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub received: u64,
    pub lost: u64,
    pub late: u64,
    pub duplicates: u64,
    pub overflow: u64,
    pub concealed: u64,
    pub corrupt: u64,
}

/// One decoder per incoming track. The negotiated format carries exactly
/// one 20 ms Opus payload per RTP sequence number. Arithmetic is modulo 2^16.
pub struct Voice {
    decoder: Decoder,
    slots: [Option<Packet>; WINDOW],
    head: usize,
    next: Option<u16>,
    prefill: u8,
    empty_ticks: u8,
    stats: Stats,
}

impl Voice {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            decoder: Decoder::new()?,
            slots: std::array::from_fn(|_| None),
            head: 0,
            next: None,
            prefill: PREFILL,
            empty_ticks: 0,
            stats: Stats::default(),
        })
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Reset buffered audio and prediction, retaining lifetime statistics.
    pub fn reset(&mut self) -> Result<(), Error> {
        self.slots.fill_with(|| None);
        self.head = 0;
        self.next = None;
        self.prefill = PREFILL;
        self.empty_ticks = 0;
        self.decoder.reset()
    }

    pub fn push(&mut self, seq: u16, opus: &[u8]) -> Result<(), Error> {
        let packet = Packet::parse(opus)?;
        let first = *self.next.get_or_insert(seq);
        let delta = seq.wrapping_sub(first) as i16;
        if delta < 0 && !self.extend_start(seq, delta.unsigned_abs() as usize) {
            self.stats.late += 1;
            return Ok(());
        }

        // An empty-tick PLC was already rendered. If the next packet proves
        // a real gap, don't conceal that same missing frame twice. Otherwise
        // the extra tick absorbs sender/receiver clock skew.
        let distance = delta.max(0) as usize;
        let concealed = distance.min(self.empty_ticks as usize);
        self.advance(concealed);
        self.empty_ticks = 0;
        self.stats.lost += concealed as u64;

        let distance = distance - concealed;
        if distance >= WINDOW {
            self.trim(distance + 1 - WINDOW);
        }
        let slot = (self.head + distance.min(WINDOW - 1)) % WINDOW;
        if self.slots[slot].is_some() {
            self.stats.duplicates += 1;
        } else {
            self.slots[slot] = Some(packet);
            self.stats.received += 1;
        }
        Ok(())
    }

    // The first received packet may itself be out of order. Admit its
    // predecessors during prefill only, without evicting newer packets.
    fn extend_start(&mut self, seq: u16, count: usize) -> bool {
        if self.prefill == 0 || count >= WINDOW {
            return false;
        }
        let head = (self.head + WINDOW - count) % WINDOW;
        if (0..count).any(|i| self.slots[(head + i) % WINDOW].is_some()) {
            return false;
        }
        self.next = Some(seq);
        self.head = head;
        true
    }

    fn advance(&mut self, count: usize) {
        self.next = self.next.map(|v| v.wrapping_add(count as u16));
        self.head = (self.head + count) % WINDOW;
    }

    fn trim(&mut self, count: usize) {
        // A burst or faster sender may outrun playback. Skip only what's
        // necessary. Runtime remains bounded even for a large sequence jump.
        let mut removed = 0;
        for i in 0..count.min(WINDOW) {
            if self.slots[(self.head + i) % WINDOW].take().is_some() {
                removed += 1;
            }
        }
        self.stats.overflow += removed;
        self.stats.lost += count as u64 - removed;
        self.advance(count);
    }

    fn render(&mut self, pcm: &mut Frame) -> Result<(), Error> {
        let expected = self.slots[self.head].as_ref();
        let next = self.slots[(self.head + 1) % WINDOW].as_ref();
        let packet = expected.or(next);
        let fec = expected.is_none() && next.is_some();
        if expected.is_none() {
            self.stats.concealed += 1;
        }
        if let Err(e) = self.decoder.decode(packet, fec, pcm) {
            if packet.is_none() {
                return Err(e);
            }
            self.stats.corrupt += 1;
            self.stats.concealed += u64::from(expected.is_some());
            self.decoder.decode(None, false, pcm)?;
        }

        if self.slots.iter().all(Option::is_none) {
            self.empty_ticks += 1;
            if self.empty_ticks >= PAUSE {
                self.reset()?;
            }
        } else {
            self.stats.lost += u64::from(expected.is_none());
            self.slots[self.head] = None;
            self.advance(1);
        }
        Ok(())
    }

    /// Call every 20 ms per stream. Add to a shared accumulator and return
    /// speech activity before applying this listener's gain.
    pub fn mix(&mut self, out: &mut Frame, gain: f32) -> Result<bool, Error> {
        if !(0.0..=2.0).contains(&gain) {
            return Err(Error::InvalidGain);
        }
        if self.next.is_none() {
            return Ok(false);
        }
        if self.prefill > 0 {
            self.prefill -= 1;
            return Ok(false);
        }
        let mut pcm = [0.0; SAMPLES];
        self.render(&mut pcm)?;
        let mut energy = 0.0;
        for (target, sample) in out.iter_mut().zip(pcm) {
            *target += sample * gain;
            energy += sample * sample;
        }
        Ok(energy > SPEECH_RMS * SPEECH_RMS * SAMPLES as f32)
    }
}

/// Apply once after summing tracks. A soft knee at 80% preserves quiet
/// speech and avoids abrupt hard clipping when multiple people talk.
pub fn finish_mix(out: &mut Frame) {
    for sample in out {
        let abs = sample.abs();
        if !abs.is_finite() {
            *sample = 0.0;
        } else if abs > 0.8 {
            let limited = 1.0 - 0.2 / (1.0 + 5.0 * (abs - 0.8));
            *sample = limited.copysign(*sample);
        }
    }
}
