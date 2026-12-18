use super::*;
use crate::media::{Io, VideoQueue};
use crate::model::{Member, Room};
use std::ffi::CString;
use std::ptr;
use std::sync::mpsc::Receiver;

fn command(data: &str) -> bool {
    let bytes = CString::new(data).unwrap();
    // SAFETY: CString owns a valid terminated string throughout the call.
    unsafe { pico_command(bytes.as_ptr()) == 1 }
}

fn private_refresh_is_taken_once(shared: &Shared) {
    let secret = r#"{"endpoint":"https://vc.example.org","refresh":"dummy-value"}"#;
    *lock(&shared.vault) = Some(secret.to_owned());
    lock(&shared.view).rooms.push(Room {
        members: vec![Member {
            device_id: "d".into(),
            display_name: "ゆう".into(),
            ..Member::default()
        }],
        ..Room::default()
    });
    lock(&shared.io.levels).speaking.insert("d".into());
    let mut out = [0x55; 2048];
    // SAFETY: the exclusive output buffer covers all advertised capacities.
    let size = unsafe { pico_snapshot(out.as_mut_ptr(), out.len()) };
    assert!(size > 0);
    assert_eq!(out[size], 0);
    let view = std::str::from_utf8(&out[..size]).unwrap();
    assert!(!view.contains("refresh") && !view.contains("dummy-value"));
    let parsed: serde_json::Value = serde_json::from_str(view).unwrap();
    assert_eq!(parsed["rooms"][0]["members"][0]["speaking"], true);
    out.fill(0x55);
    // SAFETY: null tests rejection. All other pointers refer to our buffer.
    unsafe {
        assert_eq!(pico_take_refresh(ptr::null_mut(), 0), 0);
        assert_eq!(pico_take_refresh(out.as_mut_ptr(), secret.len()), 0);
        assert_eq!(out, [0x55; 2048]);
        let n = pico_take_refresh(out.as_mut_ptr(), secret.len() + 1);
        assert_eq!(n, secret.len());
        assert_eq!(&out[..n], secret.as_bytes());
        assert_eq!(&out[n..n + 2], &[0, 0x55]);
        out.fill(0x55);
        assert_eq!(pico_take_refresh(out.as_mut_ptr(), out.len()), 0);
        assert_eq!(out, [0x55; 2048]);
    }
    assert!(lock(&shared.vault).is_none());
}

fn audio_uses_separate_gates(io: &Io) {
    let input = [0.125; 4];
    let mut out = [1.0; 6];
    let oversized = [0.25; 8193];
    // SAFETY: sample counts match each distinct aligned buffer. Null checks
    // exercise explicit rejection without dereferencing any invalid address.
    unsafe {
        pico_input(input.as_ptr(), input.len());
        pico_game_audio(input.as_ptr(), input.len());
        pico_output(out.as_mut_ptr(), out.len());
        assert!(io.mic.is_empty() && io.game.is_empty());
        assert_eq!(out, [0.0; 6]);
        io.transmitting.store(true, Release);
        io.capturing.store(true, Release);
        io.audible.store(true, Release);
        pico_input(ptr::null(), 0);
        pico_game_audio(ptr::null(), 0);
        pico_output(ptr::null_mut(), 0);
        pico_input(oversized.as_ptr(), oversized.len());
        pico_game_audio(oversized.as_ptr(), oversized.len());
        assert!(io.mic.is_empty() && io.game.is_empty());
        io.pending.store(1, Release);
        pico_input(input.as_ptr(), input.len());
        pico_game_audio(input.as_ptr(), input.len());
        assert!(io.mic.is_empty());
        assert_eq!(io.game.len(), input.len());
        io.pending.store(0, Release);
        pico_input(input.as_ptr(), input.len());
        assert_eq!(io.mic.len(), input.len());
        io.speaker.push(&input);
        pico_output(out.as_mut_ptr(), out.len());
    }
    assert_eq!(&out[..4], &input);
    assert_eq!(&out[4..], &[0.0, 0.0]);
}

fn video_exchanges_complete_units_only(io: &Io) {
    let idr = [0, 0, 0, 1, 0x65, 0x88];
    let mut out = [7; 8];
    let mut tick = 42;
    // SAFETY: the unit is readable, and tick is separate from the output.
    unsafe {
        assert_eq!(pico_video_in(idr.as_ptr(), idr.len(), 1), 0);
        assert!(lock(&io.tx).is_none());
        *lock(&io.tx) = Some(VideoQueue {
            request: true,
            ..VideoQueue::default()
        });
        assert_eq!(pico_video_in(ptr::null(), 0, 1), 0);
        assert_eq!(pico_video_in(idr.as_ptr(), 0, 1), 0);
        assert_eq!(pico_video_in(idr.as_ptr(), idr.len(), 2), 1);
        assert_eq!(pico_video_in(idr.as_ptr(), idr.len(), 3), 0);
        assert_eq!(
            lock(&io.tx).as_mut().unwrap().pop(),
            Some((idr.to_vec(), 2))
        );

        let mut rx = VideoQueue::default();
        rx.push(idr.to_vec(), 6000);
        rx.push(idr.to_vec(), 9000);
        *lock(&io.rx) = Some(rx);
        io.watching.store(true, Release);
        assert_eq!(pico_video_out(ptr::null_mut(), 0, &mut tick), 0);
        assert_eq!(
            pico_video_out(out.as_mut_ptr(), out.len(), ptr::null_mut()),
            0
        );
        assert_eq!(
            pico_video_out(out.as_mut_ptr(), idr.len() - 1, &mut tick),
            0
        );
        assert_eq!((out, tick), ([7; 8], 42));
        assert_eq!(
            pico_video_out(out.as_mut_ptr(), out.len(), &mut tick),
            idr.len()
        );
        assert_eq!(&out[..idr.len()], &idr);
        assert_eq!(tick, 9000);
        assert_eq!(pico_video_out(out.as_mut_ptr(), out.len(), &mut tick), 0);
    }
}

fn control_barriers_are_immediate(io: &Io, rx: &Receiver<Command>) {
    assert!(!command(&" ".repeat(4097)));
    assert!(!command(r#"{"op":"mute","value":"yes"}"#));
    assert!(command(r#"{"op":"stop_share"}"#));
    assert!(lock(&io.tx).is_none() && io.game.is_empty());
    assert!(io.watching.load(Acquire));
    assert!(matches!(rx.try_recv(), Ok(Command::StopShare)));
    assert!(command(r#"{"op":"stop_watch"}"#));
    assert!(lock(&io.rx).is_none());
    assert!(matches!(rx.try_recv(), Ok(Command::StopWatch)));

    assert!(command(r#"{"op":"deafen","value":true}"#));
    assert!(!io.audible.load(Acquire) && !io.transmitting.load(Acquire));
    assert!(io.mic.is_empty());
    assert_eq!(io.pending.load(Acquire), 1);
    // The channel is full. Reject a second barrier without leaking its count.
    assert!(!command(r#"{"op":"mute","value":true}"#));
    assert_eq!(io.pending.load(Acquire), 1);
    assert!(matches!(rx.try_recv(), Ok(Command::Deafen { value: true })));
    io.pending.fetch_sub(1, AcqRel);
    assert!(command(r#"{"op":"leave"}"#));
    assert!(matches!(rx.try_recv(), Ok(Command::Leave)));
}

#[test]
fn ffi_singleton_preserves_privacy_and_validates_callback_buffers() {
    // One process-wide ABI fixture. Keep the command consumer under test
    // control. The desktop integration test runs a real worker in another process.
    let shared = Arc::new(Shared::default());
    let (commands, rx) = sync_channel(1);
    let engine = Engine {
        shared: shared.clone(),
        commands,
        worker: Mutex::new(None),
    };
    assert!(ENGINE.set(engine).is_ok());
    pico_init();
    private_refresh_is_taken_once(&shared);
    audio_uses_separate_gates(&shared.io);
    video_exchanges_complete_units_only(&shared.io);
    control_barriers_are_immediate(&shared.io, &rx);
    pico_shutdown();
    assert!(!command(r#"{"op":"loopback"}"#));
    assert!(shared.io.shutdown.load(Acquire));
    pico_shutdown();
}
