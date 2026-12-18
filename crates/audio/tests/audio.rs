use pico_audio::{AudioQueue, Encoder, Error, Frame, SAMPLES, Voice, finish_mix};
use std::sync::Arc;

fn tone() -> Frame {
    std::array::from_fn(|i| 0.3 * (i as f32 * std::f32::consts::TAU / 96.0).sin())
}

#[test]
fn ring_retains_newest_and_zero_fills_unread_tail() {
    let q = AudioQueue::new();
    let n = q.capacity();
    q.push(&vec![0.1; n - 1]);
    q.push(&[0.25, 0.5, 0.75]);
    assert_eq!(q.len(), n);
    assert_eq!(q.dropped(), 2);
    let mut samples = vec![1.0; n + 2];
    assert_eq!(q.pop(&mut samples), n);
    assert_eq!(samples[0], 0.1);
    assert_eq!(samples[n - 3..], [0.25, 0.5, 0.75, 0.0, 0.0]);
    assert!(q.is_empty());
    q.push(&vec![0.2; n + 8]);
    assert_eq!(q.dropped(), 10);
    q.clear();
    assert_eq!(q.pop(&mut samples), 0);
    assert!(samples.iter().all(|&s| s == 0.0));
}

#[test]
fn lock_free_callbacks_deliver_consecutive_blocks_across_wrap() {
    let q = Arc::new(AudioQueue::new());
    let consumer = q.clone();
    let handle = std::thread::spawn(move || {
        for frame in 1..=500 {
            while consumer.len() < SAMPLES {
                std::thread::yield_now();
            }
            let mut pcm = [0.0; SAMPLES];
            assert_eq!(consumer.pop(&mut pcm), SAMPLES);
            assert!(pcm.iter().all(|&x| x == frame as f32 / 500.0));
        }
    });
    for frame in 1..=500 {
        while q.capacity() - q.len() < SAMPLES {
            std::thread::yield_now();
        }
        q.push(&[frame as f32 / 500.0; SAMPLES]);
    }
    handle.join().unwrap();
    assert_eq!(q.dropped(), 0);
}

#[test]
fn rejects_bad_bitrates_samples_gain_and_payload() -> Result<(), Error> {
    assert!(Encoder::new(23).is_err());
    assert!(Encoder::new(49).is_err());
    let mut e = Encoder::new(24)?;
    assert!(e.encode(&[f32::NAN; SAMPLES]).is_err());
    let mut v = Voice::new()?;
    for bad in [&[][..], &[255][..], &[0][..], &[0; 1276][..]] {
        assert!(v.push(0, bad).is_err());
    }
    for bad in [-0.1, 2.1, f32::NAN, f32::INFINITY] {
        assert!(v.mix(&mut tone(), bad).is_err());
    }
    Ok(())
}

#[test]
fn opus_roundtrip_reordering_wraparound_and_loss() -> Result<(), Error> {
    let mut e = Encoder::new(32)?;
    let mut v = Voice::new()?;
    let packets: Vec<_> = (0..6)
        .map(|_| e.encode(&tone()))
        .collect::<Result<_, _>>()?;
    for index in [1usize, 0, 1, 3, 5, 4] {
        let seq = 65534u16.wrapping_add(index as u16);
        v.push(seq, packets[index].as_slice())?;
    }
    for _ in 0..2 {
        let mut pcm = [0.0; SAMPLES];
        assert!(!v.mix(&mut pcm, 1.0)?);
        assert!(pcm.iter().all(|&x| x == 0.0));
    }
    for index in 0..6 {
        let mut pcm = [0.0; SAMPLES];
        let speaking = v.mix(&mut pcm, 1.0)?;
        if index != 2 {
            assert!(speaking);
            let rms = (pcm.iter().map(|x| x * x).sum::<f32>() / SAMPLES as f32).sqrt();
            assert!((0.05..0.4).contains(&rms));
        }
    }
    v.push(1, packets[3].as_slice())?;
    let s = v.stats();
    assert_eq!((s.received, s.late, s.duplicates), (5, 1, 1));
    assert_eq!((s.lost, s.concealed), (1, 1));
    Ok(())
}

#[test]
fn gain_mute_and_limiter() -> Result<(), Error> {
    let mut e = Encoder::new(48)?;
    let packet = e.encode(&tone())?;
    let play = |gain| -> Result<Frame, Error> {
        let mut v = Voice::new()?;
        v.push(555, packet.as_slice())?;
        let mut out = [0.0; SAMPLES];
        for _ in 0..3 {
            v.mix(&mut out, gain)?;
        }
        Ok(out)
    };
    assert_eq!(play(0.0)?, [0.0; SAMPLES]);
    assert_eq!(play(0.5)?, play(1.0)?.map(|v| v * 0.5));
    let mut loud = play(2.0)?.map(|v| v * 10.0);
    loud[0] = f32::NAN;
    finish_mix(&mut loud);
    assert!(loud.iter().all(|x| x.abs() <= 1.0));
    assert!(loud.iter().any(|x| x.abs() > 0.85));
    Ok(())
}

#[test]
fn reset_removes_encoder_lookahead_and_dtx_lowers_payload() -> Result<(), Error> {
    let mut e = Encoder::new(32)?;
    let mut fresh = Encoder::new(32)?;
    e.encode(&tone())?;
    e.reset()?;
    let silence = [0.0; SAMPLES];
    let mut dtx = false;
    for _ in 0..60 {
        let packet = e.encode(&silence)?;
        assert_eq!(packet.as_slice(), fresh.encode(&silence)?.as_slice());
        dtx |= packet.as_slice().len() <= 2;
    }
    assert!(dtx);
    Ok(())
}

#[test]
fn overflow_burst_and_long_pause_reprime_playout() -> Result<(), Error> {
    let mut e = Encoder::new(32)?;
    let packet = e.encode(&tone())?;
    let mut v = Voice::new()?;
    for seq in 0..20 {
        v.push(seq, packet.as_slice())?;
    }
    assert_eq!(v.stats().overflow, 14);
    for _ in 0..50 {
        v.mix(&mut [0.0; SAMPLES], 1.0)?;
    }
    assert!(v.stats().concealed <= 3);
    v.push(20, packet.as_slice())?;
    let mut pcm = [0.0; SAMPLES];
    assert!(!v.mix(&mut pcm, 1.0)?);
    assert!(!v.mix(&mut pcm, 1.0)?);
    assert!(v.mix(&mut pcm, 1.0)?);
    v.push(500, packet.as_slice())?;
    assert!(v.stats().lost > 10);
    Ok(())
}

#[test]
fn game_audio_has_its_own_state_and_keeps_quiet_passages() -> Result<(), Error> {
    let mut game = Encoder::music(48)?;
    let mut mic = Encoder::new(32)?;
    let mut voice = Voice::new()?;
    let mut silent = Voice::new()?;
    for i in 0..80 {
        let mut left = [0.0; SAMPLES];
        let mut right = [0.0; SAMPLES];
        let game_packet = game.encode(&[0.0; SAMPLES])?;
        assert!(game_packet.as_slice().len() > 2);
        silent.push(i, game_packet.as_slice())?;
        voice.push(i, mic.encode(&tone())?.as_slice())?;
        assert!(!silent.mix(&mut left, 2.0)?);
        assert_eq!(voice.mix(&mut right, 0.0)?, i >= 2);
        assert_eq!(right, [0.0; SAMPLES]);
    }
    assert_eq!(voice.stats().received, 80);
    assert_eq!(silent.stats().lost, 0);
    Ok(())
}

#[test]
fn empty_tick_only_counts_as_loss_after_sequence_gap() -> Result<(), Error> {
    let mut v = Voice::new()?;
    let mut e = Encoder::new(32)?;
    let packet = e.encode(&tone())?;
    v.push(0, packet.as_slice())?;
    for _ in 0..4 {
        v.mix(&mut [0.0; SAMPLES], 1.0)?;
    }
    assert_eq!((v.stats().lost, v.stats().concealed), (0, 1));
    v.push(2, packet.as_slice())?;
    v.mix(&mut [0.0; SAMPLES], 1.0)?;
    assert_eq!((v.stats().lost, v.stats().concealed), (1, 1));
    v.mix(&mut [0.0; SAMPLES], 1.0)?;
    v.push(3, packet.as_slice())?;
    v.mix(&mut [0.0; SAMPLES], 1.0)?;
    assert_eq!((v.stats().lost, v.stats().concealed), (1, 2));
    Ok(())
}
