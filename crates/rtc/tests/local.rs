//! End-to-end ICE, DTLS-SRTP, RTP and renegotiation. Never contacts the SFU.
use pico_rtc::Peer;

#[test]
fn transport_can_move_between_threads() {
    fn check<T: Send>() {}
    check::<Peer>();
}

#[cfg(not(feature = "native"))]
#[test]
fn unavailable_transport_never_connects() {
    assert!(matches!(Peer::new(&[]), Err(pico_rtc::Error::Unavailable)));
}

#[cfg(feature = "native")]
#[test]
fn encrypted_loopback_and_late_share() {
    use pico_rtc::{Kind, State};
    use std::time::{Duration, Instant};

    let mut a = Peer::new(&[]).unwrap();
    let mut b = Peer::new(&[]).unwrap();
    let (mic, offer) = a.offer(Kind::Mic).unwrap();
    assert!(!offer.contains("m=video"));
    assert!(offer.contains("a=fingerprint:"));
    a.accept(&b.answer(&offer, &mic, Kind::Mic).unwrap())
        .unwrap();
    let start = Instant::now();
    while a.state() != State::Connected || b.state() != State::Connected {
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(10));
    }
    fn exchange(a: &mut Peer, b: &mut Peer, mid: &str, data: &[u8], rate: u32) {
        for n in 1..=200 {
            // Track opening is asynchronous after the peer connects.
            match a.send(mid, data, n * rate) {
                Ok(()) | Err(pico_rtc::Error::NotReady) => {}
                Err(error) => panic!("{error}"),
            }
            std::thread::sleep(Duration::from_millis(20));
            while let Some(f) = b.recv() {
                if f.mid == mid {
                    assert_eq!(f.data, data);
                    assert_eq!(f.tick % rate, 0);
                    return;
                }
            }
        }
        panic!("missing media")
    }
    let opus = &[0xf8, 0xff, 0xfe];
    exchange(&mut a, &mut b, &mic, opus, 960);
    let (aborted, _) = b.offer(Kind::Screen).unwrap();
    b.remove(&aborted);
    let (screen, offer) = b.offer(Kind::Screen).unwrap();
    assert_ne!(mic, screen);
    assert_ne!(aborted, screen);
    b.accept(&a.answer(&offer, &screen, Kind::Screen).unwrap())
        .unwrap();
    let mut annex = vec![0, 0, 0, 1, 0x65];
    annex.resize(3300, 0xab);
    exchange(&mut b, &mut a, &screen, &annex, 3000);
    a.remove(&screen);
    b.remove(&screen);
    exchange(&mut a, &mut b, &mic, opus, 960);
    assert!(a.stats().tx_bytes > 0);
    assert!(a.stats().rx_bytes > 0);
}
