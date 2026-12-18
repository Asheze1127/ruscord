//! Contract tests between room signaling and a serialized RTC transport.
//! No sockets, credentials or devices. SDP is opaque at the Session boundary.
use crate::model::{Failure, Result, Track};
use crate::net::Api;
use crate::session::{Session, Transport};
use pico_rtc::{Frame, Kind, State, Stats};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct TestPeer {
    state: State,
    offered: Vec<Kind>,
    answered: Vec<(String, Kind)>,
    accepted: usize,
    removed: Vec<String>,
}

impl Transport for TestPeer {
    fn offer(&mut self, kind: Kind) -> Result<(String, String)> {
        if self.state == State::Failed {
            return Err(Failure::Transport);
        }
        let mid = self.offered.len().to_string();
        self.offered.push(kind);
        Ok((mid, "local offer".into()))
    }

    fn accept(&mut self, sdp: &str) -> Result<()> {
        if sdp != "remote answer" {
            return Err(Failure::Transport);
        }
        self.accepted += 1;
        Ok(())
    }

    fn answer(&mut self, sdp: &str, mid: &str, kind: Kind) -> Result<String> {
        if sdp != "remote offer" {
            return Err(Failure::Transport);
        }
        self.answered.push((mid.to_owned(), kind));
        Ok("local answer".into())
    }

    fn remove(&mut self, mid: &str) {
        self.removed.push(mid.to_owned());
    }

    fn state(&self) -> State {
        self.state
    }

    fn send(&mut self, _: &str, _: &[u8], _: u32) -> Result<()> {
        panic!("signaling must not write media")
    }

    fn recv(&mut self) -> Option<Frame> {
        panic!("signaling must not poll media")
    }

    fn stats(&self) -> Stats {
        Stats::default()
    }

    fn pli(&mut self) -> bool {
        false
    }
}

struct Exchange {
    path: &'static str,
    request: Value,
    response: Result<Value>,
}

#[derive(Default)]
struct Script {
    peer: Arc<Mutex<TestPeer>>,
    expected: Mutex<VecDeque<Exchange>>,
}

impl Api for Script {
    fn post(&self, path: &str, data: Value) -> Result<Value> {
        assert!(self.peer.try_lock().is_ok(), "RTC locked during {path}");
        let step = self.expected.lock().unwrap().pop_front();
        let step = step.unwrap_or_else(|| panic!("unexpected request {path}"));
        assert_eq!(path, step.path);
        assert_eq!(data, step.request);
        step.response
    }
}

impl Script {
    fn expect(&self, path: &'static str, request: Value, response: Result<Value>) {
        self.expected.lock().unwrap().push_back(Exchange {
            path,
            request,
            response,
        });
    }

    fn begin(&self) -> Result<Session> {
        self.expect(
            "rtc/session",
            json!({"room_id": "game"}),
            Ok(json!({"session": "sid"})),
        );
        Session::create(self, "game", self.peer.clone())
    }

    fn publication(&self, kind: &str, mid: &str, response: Result<Value>) {
        self.expect(
            "rtc/publish",
            json!({"session":"sid", "kind":kind, "mid":mid, "sdp":"local offer", "defer":true}),
            response,
        );
    }

    fn subscription(&self, track: &Track, mid: &str, result: Result<Value>) {
        self.expect(
            "rtc/subscribe",
            json!({"session":"sid", "track_ids":[track.id]}),
            Ok(json!({"mid":mid, "sdp":"remote offer"})),
        );
        self.expect(
            "rtc/renegotiate",
            json!({"session":"sid","sdp":"local answer"}),
            result,
        );
    }

    fn finish(&self, session: Session) -> Result<()> {
        self.expect(
            "rtc/close",
            json!({"session":"sid"}),
            Ok(json!({"ok":true})),
        );
        session.close(self)?;
        assert!(self.expected.lock().unwrap().is_empty());
        Ok(())
    }
}

fn track(kind: &str) -> Track {
    Track {
        id: format!("remote-{kind}"),
        owner_device_id: "companion".into(),
        kind: kind.into(),
        ..Track::default()
    }
}

#[test]
fn voice_only_signaling_publishes_and_subscribes_once() -> Result<()> {
    let api = Script::default();
    let mut session = api.begin()?;
    api.publication(
        "mic",
        "0",
        Ok(json!({"track_id":"my-mic","sdp":"remote answer"})),
    );
    assert_eq!(session.publish(&api, Kind::Mic)?, "my-mic");
    let tracks = [track("mic"), track("screen"), track("screen_audio")];
    api.subscription(&tracks[0], "3", Ok(json!({"ok":true})));
    session.subscribe(&api, &tracks[0])?;
    session.subscribe(&api, &tracks[0])?;
    session.prune(&api, &tracks, None)?;
    assert_eq!(session.routes.len(), 2);
    assert!(session.routes[0].local);
    assert!(!session.routes[1].local);
    assert_eq!(session.routes[1].owner, "companion");
    {
        let peer = api.peer.lock().unwrap();
        assert_eq!(peer.offered, [Kind::Mic]);
        assert_eq!(peer.accepted, 1);
        assert_eq!(peer.answered, [("3".to_owned(), Kind::Mic)]);
    }
    // Participant left. Server already closed their track.
    session.prune(&api, &[], None)?;
    assert_eq!(api.peer.lock().unwrap().removed, ["3"]);
    assert_eq!(session.routes.len(), 1);
    assert_eq!(session.routes[0].id, "my-mic");
    api.finish(session)
}

#[test]
fn sharing_publishes_game_audio_on_its_own_mid() -> Result<()> {
    let api = Script::default();
    let mut session = api.begin()?;
    for (kind, name, mid) in [
        (Kind::Screen, "screen", "0"),
        (Kind::ScreenAudio, "screen_audio", "1"),
    ] {
        let response = json!({"track_id":name,"sdp":"remote answer"});
        api.publication(name, mid, Ok(response));
        assert_eq!(session.publish(&api, kind)?, name);
    }
    session.prune(&api, &[], None)?;
    assert_eq!(session.routes.len(), 2);
    assert_eq!(session.routes[0].mid, "0");
    assert_eq!(session.routes[1].mid, "1");
    assert_eq!(api.peer.lock().unwrap().accepted, 2);
    api.finish(session)
}

#[test]
fn waiting_or_unknown_tracks_never_reach_sfu() -> Result<()> {
    let api = Script::default();
    let mut session = api.begin()?;
    let waiting = Track {
        waiting: true,
        ..track("screen")
    };
    for denied in [waiting, track("unsupported")] {
        assert_eq!(session.subscribe(&api, &denied), Err(Failure::Protocol));
    }
    assert!(session.routes.is_empty());
    assert!(api.peer.lock().unwrap().answered.is_empty());
    api.finish(session)
}

#[test]
fn watch_change_detaches_both_share_tracks_but_keeps_voice() -> Result<()> {
    let api = Script::default();
    let mut session = api.begin()?;
    let tracks = [track("mic"), track("screen"), track("screen_audio")];
    for (i, track) in tracks.iter().enumerate() {
        api.subscription(track, &i.to_string(), Ok(json!({"ok":true})));
        session.subscribe(&api, track)?;
    }
    session.prune(&api, &tracks, Some("companion"))?;
    assert_eq!(session.routes.len(), 3);
    assert!(api.peer.lock().unwrap().removed.is_empty());

    // Worker detaches dependent game audio as part of screen unsubscribe.
    api.expect(
        "rtc/unsubscribe",
        json!({"session":"sid","track_ids":["remote-screen"]}),
        Ok(json!({"ok":true})),
    );
    session.prune(&api, &tracks, Some("other"))?;
    session.prune(&api, &tracks, None)?;
    assert_eq!(session.routes.len(), 1);
    assert_eq!(session.routes[0].kind, Kind::Mic);
    assert_eq!(api.peer.lock().unwrap().removed, ["1", "2"]);
    api.finish(session)
}

#[test]
fn local_stop_survives_upstream_failure() -> Result<()> {
    let api = Script::default();
    let mut session = api.begin()?;
    let screen = [track("screen")];
    api.subscription(&screen[0], "4", Ok(json!({"ok":true})));
    session.subscribe(&api, &screen[0])?;
    api.expect(
        "rtc/unsubscribe",
        json!({"session":"sid","track_ids":["remote-screen"]}),
        Err(Failure::Offline),
    );
    assert_eq!(session.prune(&api, &screen, None), Err(Failure::Offline));
    assert!(session.routes.is_empty());
    assert_eq!(api.peer.lock().unwrap().removed, ["4"]);
    api.finish(session)
}

#[test]
fn failed_publication_never_installs_a_route() -> Result<()> {
    for (response, expected) in [
        (Err(Failure::Auth), Failure::Auth),
        (Ok(json!({"track_id":"mine"})), Failure::Protocol),
        (Ok(json!({"sdp":"remote answer"})), Failure::Protocol),
        (
            Ok(json!({"sdp":"invalid","track_id":"mine"})),
            Failure::Transport,
        ),
    ] {
        let api = Script::default();
        let mut session = api.begin()?;
        api.publication("mic", "0", response);
        assert_eq!(session.publish(&api, Kind::Mic), Err(expected));
        assert!(session.routes.is_empty());
        assert_eq!(api.peer.lock().unwrap().accepted, 0);
        api.finish(session)?;
    }
    Ok(())
}

#[test]
fn failed_subscriptions_never_install_a_route() -> Result<()> {
    let mic = track("mic");
    for (response, expected) in [
        (Err(Failure::Room), Failure::Room),
        (Ok(json!({"mid":"3"})), Failure::Protocol),
        (
            Ok(json!({"sdp":"remote offer","mid":""})),
            Failure::Protocol,
        ),
        (Ok(json!({"sdp":"invalid","mid":"3"})), Failure::Transport),
    ] {
        let api = Script::default();
        let mut session = api.begin()?;
        api.expect(
            "rtc/subscribe",
            json!({"session":"sid","track_ids":[mic.id]}),
            response,
        );
        if expected != Failure::Room {
            api.expect(
                "rtc/unsubscribe",
                json!({"session":"sid","track_ids":[mic.id]}),
                Ok(json!({})),
            );
        }
        assert_eq!(session.subscribe(&api, &mic), Err(expected));
        assert!(session.routes.is_empty());
        api.finish(session)?;
    }
    let api = Script::default();
    let mut session = api.begin()?;
    api.subscription(&mic, "3", Err(Failure::Rate));
    api.expect(
        "rtc/unsubscribe",
        json!({"session":"sid","track_ids":[mic.id]}),
        Ok(json!({})),
    );
    assert_eq!(session.subscribe(&api, &mic), Err(Failure::Rate));
    assert_eq!(api.peer.lock().unwrap().removed, ["3"]);
    assert!(session.routes.is_empty());
    api.finish(session)
}

#[test]
fn failed_setup_and_peer_state_transitions() -> Result<()> {
    let api = Script::default();
    #[cfg(not(feature = "native"))]
    assert!(matches!(
        Session::open(&api, "game"),
        Err(Failure::Unsupported)
    ));
    api.expect(
        "rtc/session",
        json!({"room_id":"game"}),
        Ok(json!({"session":""})),
    );
    let invalid = Session::create(&api, "game", api.peer.clone());
    assert!(matches!(invalid, Err(Failure::Protocol)));
    let mut session = api.begin()?;
    for (state, expected) in [
        (State::New, Ok(false)),
        (State::Connecting, Ok(false)),
        (State::Connected, Ok(true)),
        (State::Disconnected, Err(Failure::Transport)),
        (State::Closed, Err(Failure::Transport)),
        (State::Failed, Err(Failure::Transport)),
    ] {
        api.peer.lock().unwrap().state = state;
        assert_eq!(session.ready(), expected);
    }
    assert_eq!(session.publish(&api, Kind::Mic), Err(Failure::Transport));
    assert!(session.routes.is_empty());
    api.expect("rtc/close", json!({"session":"sid"}), Err(Failure::Offline));
    assert_eq!(session.close(&api), Err(Failure::Offline));
    Ok(())
}
