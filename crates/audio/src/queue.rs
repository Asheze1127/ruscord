use crate::SAMPLES;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

const CAPACITY: usize = SAMPLES * 6;

/// Single producer, single consumer. Use separate queues for independent
/// sources. Both sides perform bounded work and never wait for the other.
/// One slot per mono sample, in PCM order. Construct before starting the OS
/// callback. The 64-bit sample cursors outlive a call by millions of years.
pub struct AudioQueue {
    slots: Box<[AtomicU32]>,
    read: AtomicU64,
    write: AtomicU64,
    dropped: AtomicU64,
}

impl Default for AudioQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioQueue {
    pub fn new() -> Self {
        Self {
            slots: (0..CAPACITY).map(|_| AtomicU32::new(0)).collect(),
            read: AtomicU64::new(0),
            write: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        CAPACITY
    }

    pub fn len(&self) -> usize {
        let end = self.write.load(Ordering::Acquire);
        let start = self.read.load(Ordering::Acquire);
        (end.saturating_sub(start) as usize).min(CAPACITY)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Discard all published samples. Gate capture before clearing on mute.
    pub fn clear(&self) {
        let end = self.write.load(Ordering::Acquire);
        self.read.fetch_max(end, Ordering::AcqRel);
    }

    pub fn push(&self, pcm: &[f32]) {
        let start = self.write.load(Ordering::Relaxed);
        let end = start + pcm.len() as u64;
        let floor = end.saturating_sub(CAPACITY as u64);
        if floor > self.read.load(Ordering::Acquire) {
            let old = self.read.fetch_max(floor, Ordering::AcqRel);
            self.dropped
                .fetch_add(floor.saturating_sub(old), Ordering::Relaxed);
        }

        // Acquire/release on individual slots makes a concurrent overwrite
        // observable at the reader's compare_exchange even on weakly ordered CPUs.
        let skip = pcm.len().saturating_sub(CAPACITY);
        for (i, sample) in pcm[skip..].iter().enumerate() {
            let index = (start as usize + skip + i) % CAPACITY;
            self.slots[index].store(sample.to_bits(), Ordering::Release);
        }
        self.write.store(end, Ordering::Release);
    }

    /// Returns the number read. Silence fills any shortage. If a producer
    /// discarded the oldest block during this read, suppress the entire block.
    pub fn pop(&self, out: &mut [f32]) -> usize {
        let start = self.read.load(Ordering::Acquire);
        let end = self.write.load(Ordering::Acquire);
        let count = out.len().min(end.saturating_sub(start) as usize);
        for (i, sample) in out[..count].iter_mut().enumerate() {
            let index = (start as usize + i) % CAPACITY;
            *sample = f32::from_bits(self.slots[index].load(Ordering::Acquire));
        }
        let committed = self.read.compare_exchange(
            start,
            start + count as u64,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        let copied = if committed.is_ok() { count } else { 0 };
        out[copied..].fill(0.0);
        copied
    }
}
