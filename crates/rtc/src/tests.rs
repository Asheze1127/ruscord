use crate::inbox::Inbox;
use crate::rtp::{self, Quality};
use crate::{Kind, sdp};

const SDP: &str = concat!(
    "v=0\r\n",
    "a=fingerprint:sha-256 AB:CD\r\n",
    "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n",
    "a=mid:0\r\n",
    "a=rtpmap:111 opus/48000/2\r\n",
    "a=sendonly\r\n",
    "m=video 9 UDP/TLS/RTP/SAVPF 102\r\n",
    "a=mid:1\r\n",
    "a=rtpmap:102 H264/90000\r\n",
    "a=sendonly\r\n",
);

#[test]
fn sdp_selects_mid_kind_and_payload() {
    assert_eq!(sdp::payload(SDP, "0", Kind::Mic), Ok(111));
    assert_eq!(sdp::payload(SDP, "0", Kind::ScreenAudio), Ok(111));
    assert_eq!(sdp::payload(SDP, "1", Kind::Screen), Ok(102));
    assert!(sdp::payload(SDP, "0", Kind::Screen).is_err());
    assert!(sdp::payload(SDP, "unknown", Kind::Mic).is_err());
    for invalid in [
        SDP.replace("sha-256", "md5"),
        SDP.replace("sendonly", "inactive"),
        SDP.replace("111 opus", "255 opus"),
        SDP.replace("111 opus", "109 opus"),
        SDP.replace("mid:1", "mid:0"),
        SDP.replace("UDP/TLS/RTP/SAVPF", "RTP/AVP"),
        SDP.replace("audio 9", "audio 0"),
        SDP.replace("opus", "PCMA"),
        SDP.replace("mid:1", "mid:1\0"),
        SDP.repeat(1024),
    ] {
        assert!(sdp::payload(&invalid, "0", Kind::Mic).is_err());
    }
}

#[test]
fn rtp_validates_lengths_and_padding() {
    let p = [
        0xb1, 0xef, 0, 17, 0, 0, 3, 192, 0, 0, 0, 1, 0, 0, 0, 2, 0xbe, 0xde, 0, 1, 0, 0, 0, 0,
        0xf8, 0xff, 0xff, 0, 2,
    ];
    assert_eq!(rtp::opus(&p, 111), Some((17, 960, &p[24..27])));
    assert_eq!(rtp::opus(&p, 112), None);
    for size in 0..p.len() {
        assert_eq!(rtp::opus(&p[..size], 111), None);
    }
    let mut q = p;
    q[0] = 0x71;
    assert_eq!(rtp::opus(&q, 111), None);
    q = p;
    q[28] = 0;
    assert_eq!(rtp::opus(&q, 111), None);
}

#[test]
fn rtcp_rtt_includes_dlsr_across_wrap() {
    let mut rr = vec![
        0x80, 202, 0, 1, 0, 0, 0, 0, 0x81, 201, 0, 7, 0, 0, 0, 1, 0, 0, 0, 2,
    ];
    rr.extend([0; 12]);
    rr.extend([255, 255, 0, 0, 0, 1, 0, 0]);
    assert_eq!(rtp::rtt(&rr, 2, 8192), Some(125));
    assert_eq!(rtp::rtt(&rr, 3, 8192), None);
    assert_eq!(rtp::rtt(&rr, 2, u32::MAX), None);
    for size in 0..rr.len() {
        assert_eq!(rtp::rtt(&rr[..size], 2, 8192), None);
    }
}

#[test]
fn jitter_and_reordering_ignore_duplicates() {
    let mut q = Quality::default();
    assert!(q.observe(65535, u32::MAX - 959, 0.));
    assert!(q.observe(1, 960, 56.));
    assert!(!q.observe(1, 960, 56.));
    assert_eq!(q.expected, 3);
    assert_eq!(q.received, 2);
    assert_eq!(q.jitter_ms, 1.);
    assert!(q.observe(0, 0, 57.));
    assert_eq!(q.received, 3);
    assert!(!q.observe(0, 0, 57.));
    assert!(q.observe(128, 122880, 2580.));
    assert!(!q.observe(0, 0, 2581.));
}

#[test]
fn audio_prioritized_and_queues_bounded() {
    let mut inbox = Inbox::default();
    inbox.add(1, "mic", Kind::Mic, 111);
    inbox.add(2, "screen", Kind::Screen, 102);
    for seq in 0..9 {
        inbox.video(2, seq, 102, &[0, 0, 0, 1, 5]);
        inbox.audio(
            1,
            &[0x80, 111, 0, seq as u8, 0, 0, 0, 0, 0, 0, 0, 1, 0xf8],
            0.,
        );
    }
    let f = inbox.pop().unwrap();
    assert_eq!((f.mid.as_str(), f.seq), ("mic", 3));
    inbox.remove(1);
    inbox.audio(1, &[0x80, 111, 0, 9, 0, 0, 0, 0, 0, 0, 0, 1, 0xf8], 0.);
    assert_eq!(inbox.pop().unwrap().tick, 6);
    inbox.video(2, 10, 120, &[0, 0, 0, 1, 5]);
    inbox.remove(2);
    assert!(inbox.pop().is_none());
    assert_eq!(inbox.stats().rx_bytes, 9 * 6);
}

#[test]
fn publication_requires_recv_direction_and_matching_pt() {
    let answer = SDP.replace("sendonly", "recvonly");
    assert_eq!(sdp::accept(&answer, "0", Kind::Mic, 111), Ok(()));
    assert!(sdp::accept(&answer, "0", Kind::Mic, 112).is_err());
    assert!(sdp::accept(SDP, "0", Kind::Mic, 111).is_err());
    assert!(sdp::accept(&answer.replace("audio 9", "audio 0"), "0", Kind::Mic, 111).is_err());
    assert!(sdp::validate(&format!("{SDP}a=fingerprint:sha-1 AB:CD\r\n")).is_err());
}

#[test]
fn viewer_waits_for_idr_after_overflow_and_retries_pli() {
    let mut inbox = Inbox::default();
    inbox.add(1, "video", Kind::Screen, 102);
    let predicted = [0, 0, 0, 1, 0x41];
    inbox.video(1, 42, 102, &predicted);
    assert!(inbox.pop().is_none());
    assert_eq!(inbox.keyframe_due(0), Some(1));
    assert_eq!(inbox.keyframe_due(100), None);
    assert_eq!(inbox.keyframe_due(500), Some(1));
    inbox.video(1, 43, 102, &[0, 0, 0, 1, 0x67, 9, 0, 0, 0, 1, 0x65]);
    assert_eq!(inbox.keyframe_due(1000), None);
    assert_eq!(inbox.pop().unwrap().tick, 43);
    for tick in 44..=47 {
        inbox.video(1, tick, 102, &predicted);
    }
    assert!(inbox.pop().is_none());
    assert_eq!(inbox.keyframe_due(1500), Some(1));
    inbox.remove(1);
    assert_eq!(inbox.keyframe_due(2000), None);
}
