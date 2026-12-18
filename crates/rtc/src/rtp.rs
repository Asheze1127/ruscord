//! Only inspect plaintext delivered by libdatachannel after DTLS-SRTP.
//! RFC 3550 sections 5.1, 6.4.1, A.8. Do not assume a fixed RTP header.
fn word(p: &[u8], start: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        p.get(start..start + 4)?.try_into().ok()?,
    ))
}
fn short(p: &[u8], start: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        p.get(start..start + 2)?.try_into().ok()?,
    ))
}

pub fn opus(p: &[u8], pt: u8) -> Option<(u16, u32, &[u8])> {
    if p.len() < 12 || p[0] >> 6 != 2 || p[1] & 0x7f != pt {
        return None;
    }
    let mut start = 12 + 4 * usize::from(p[0] & 0xf);
    if p[0] & 0x10 != 0 {
        start += 4 + 4 * usize::from(short(p, start + 2)?);
    }
    let mut end = p.len();
    if p[0] & 0x20 != 0 {
        let padding = usize::from(*p.last()?);
        if padding == 0 {
            return None;
        }
        end = end.checked_sub(padding)?;
    }
    let body = p.get(start..end)?;
    if body.is_empty() || body.len() > 1275 {
        return None;
    }
    Some((short(p, 2)?, word(p, 4)?, body))
}

/// Compound RTCP RR/SR. All three quantities use NTP middle 32 bits.
pub fn rtt(mut p: &[u8], ssrc: u32, now: u32) -> Option<u32> {
    while p.len() >= 4 && p[0] >> 6 == 2 {
        let size = (usize::from(short(p, 2)?) + 1) * 4;
        let (part, rest) = p.split_at_checked(size)?;
        p = rest;
        let start = match part[1] {
            201 => 8,
            200 => 28,
            _ => continue,
        };
        let count = usize::from(part[0] & 31);
        for block in part.get(start..start + 24 * count)?.chunks_exact(24) {
            let last = word(block, 16)?;
            if word(block, 0)? == ssrc && last != 0 {
                let units = now.wrapping_sub(last).wrapping_sub(word(block, 20)?);
                // Clock steps or stale reports must not produce impossible RTT.
                if units < 30 << 16 {
                    return Some((units * 1000 + 32768) >> 16);
                }
            }
        }
    }
    None
}

#[derive(Default)]
pub struct Quality {
    pub expected: u64,
    pub received: u64,
    pub jitter_ms: f32,
    highest: u16,
    seen: u64,
    previous: Option<(u32, f64)>,
}

impl Quality {
    pub fn observe(&mut self, seq: u16, tick: u32, arrival_ms: f64) -> bool {
        let delta = seq.wrapping_sub(self.highest) as i16;
        if self.seen == 0 {
            self.expected = 1;
            self.seen = 1;
            self.highest = seq;
        } else if delta > 0 {
            self.highest = seq;
            self.expected += delta as u64;
            self.seen = self.seen.checked_shl(delta as u32).unwrap_or(0) | 1;
        } else {
            let back = u32::from(delta.unsigned_abs());
            if back >= 64 || u64::from(back) >= self.expected || self.seen & (1 << back) != 0 {
                return false;
            }
            self.seen |= 1 << back;
        }
        self.received += 1;
        if let Some((prev_tick, prev_ms)) = self.previous {
            let spacing = f64::from(tick.wrapping_sub(prev_tick) as i32) / 48.0;
            let deviation = (arrival_ms - prev_ms - spacing).abs() as f32;
            self.jitter_ms += (deviation - self.jitter_ms) / 16.0;
        }
        self.previous = Some((tick, arrival_ms));
        true
    }
}
