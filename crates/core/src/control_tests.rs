//! Full session controller with scripted room events and in-memory RTC signaling.
use super::*;
use crate::model::{Directory, Member, Room};
use crate::session::Transport;
use pico_rtc::{Frame, State, Stats};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
};

#[derive(Default)]
struct FakePeer {
    serial: usize,
}

impl Transport for FakePeer {
    fn offer(&mut self, _: Kind) -> Result<(String, String)> {
        self.serial += 1;
        Ok((format!("p{}", self.serial), "offer".into()))
    }
    fn accept(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    fn answer(&mut self, _: &str, _: &str, _: Kind) -> Result<String> {
        Ok("answer".into())
    }
    fn state(&self) -> State {
        State::Connected
    }
    fn remove(&mut self, _: &str) {}
    fn send(&mut self, _: &str, _: &[u8], _: u32) -> Result<()> {
        Ok(())
    }
    fn recv(&mut self) -> Option<Frame> {
        None
    }
    fn stats(&self) -> Stats {
        Stats::default()
    }
    fn pli(&mut self) -> bool {
        false
    }
}

#[derive(Default)]
struct Events {
    queue: VecDeque<Directory>,
    sent: Vec<(String, String, Value)>,
}

#[derive(Default)]
struct Backend {
    requests: RefCell<Vec<(String, Value)>>,
    expired: Cell<bool>,
    due: bool,
    failed: Cell<bool>,
    refreshes: usize,
}

impl Api for Backend {
    fn post(&self, path: &str, data: Value) -> Result<Value> {
        self.requests.borrow_mut().push((path.into(), data.clone()));
        if self.failed.get() {
            return Err(Failure::Offline);
        }
        Ok(match path {
            "rtc/session" => json!({"session":"s"}),
            "rtc/announce" => json!({"track_id":"wait"}),
            "rtc/publish" => {
                assert_eq!(data["defer"], true);
                json!({"track_id":data["kind"],"sdp":"answer"})
            }
            "rtc/subscribe" => json!({"sdp":"offer","mid":data["track_ids"][0]}),
            "rtc/ready" | "rtc/watch" | "rtc/close" | "rtc/unsubscribe" | "rtc/renegotiate" => {
                json!({})
            }
            _ => panic!("unexpected API {path}"),
        })
    }
}

impl Service for Backend {
    type Events = Events;
    fn login(_: String, _: String) -> Result<Self> {
        Ok(Self::default())
    }
    fn authenticate(&mut self, _: Option<(String, String)>) -> Result<(String, String)> {
        self.due = false;
        self.refreshes += 1;
        Ok(("me".into(), format!("vault{}", self.refreshes)))
    }
    fn due(&self) -> bool {
        self.due
    }
    fn connect(&self) -> Result<Events> {
        if self.expired.replace(false) {
            return Err(Failure::Auth);
        }
        let mut events = Events::default();
        events.queue.push_back(directory(1, Vec::new(), ""));
        Ok(events)
    }
    fn send(events: &mut Events, kind: &str, room: &str, data: Value) -> Result<()> {
        events.sent.push((kind.into(), room.into(), data));
        Ok(())
    }
    fn read(events: &mut Events, _: &str) -> Result<Option<Directory>> {
        Ok(events.queue.pop_front())
    }
    fn open(&self, room: &str) -> Result<Session> {
        Session::create(self, room, Arc::new(Mutex::new(FakePeer::default())))
    }
}

fn directory(revision: u64, tracks: Vec<Track>, room: &str) -> Directory {
    let rooms = ["game", "work", "lobby"]
        .iter()
        .map(|id| {
            let mut r = Room {
                room_id: (*id).into(),
                name: (*id).into(),
                ..Room::default()
            };
            if *id == room {
                r.tracks = tracks.clone();
                r.members = ["me", "other"]
                    .iter()
                    .map(|d| Member {
                        device_id: (*d).into(),
                        display_name: (*d).into(),
                        member_id: (*d).into(),
                        ..Member::default()
                    })
                    .collect();
            }
            r
        })
        .collect();
    Directory { revision, rooms }
}

fn track(kind: &str, owner: &str, waiting: bool, viewers: u8) -> Track {
    Track {
        id: if waiting {
            "wait".into()
        } else {
            format!("{owner}-{kind}")
        },
        kind: kind.into(),
        owner_device_id: owner.into(),
        waiting,
        viewers,
    }
}

type Client = Controller<Backend>;

fn event(c: &mut Client, revision: u64, tracks: Vec<Track>) -> Result<()> {
    c.feed
        .as_mut()
        .unwrap()
        .queue
        .push_back(directory(revision, tracks, "game"));
    c.poll()
}

fn connected() -> Result<Client> {
    let mut c = Client::new(Arc::default());
    c.command(Command::Login {
        endpoint: "https://example.org".into(),
        name: "me".into(),
        invite: "fake".into(),
    })?;
    c.poll()?;
    assert_eq!(c.view.state, "ready");
    c.command(Command::Join {
        room: "game".into(),
    })?;
    assert_eq!(c.view.state, "connecting");
    event(&mut c, 2, vec![track("mic", "other", false, 0)])?;
    assert!(!c.view.audio);
    c.poll()?;
    assert!(c.view.audio && c.shared.io.transmitting.load(Acquire));
    assert_eq!(c.view.state, "connected");
    assert_eq!(c.cfg.routes.len(), 2);
    assert!(c.cfg.routes.iter().all(|r| r.kind == Kind::Mic));
    Ok(c)
}

#[test]
fn recovery_preserves_manual_mute_and_explicit_leave() -> Result<()> {
    let mut c = connected()?;
    c.command(Command::Mute { value: true })?;
    c.command(Command::Deafen { value: true })?;
    c.command(Command::Deafen { value: false })?;
    c.command(Command::Volume {
        device: "other".into(),
        gain: 0.5,
    })?;
    c.lost(Failure::Offline);
    assert!(!c.shared.io.transmitting.load(Acquire));
    assert_eq!(c.view.state, "reconnecting");
    c.poll()?;
    assert!(c.feed.is_none());
    c.retry = Instant::now();
    c.server.as_mut().unwrap().expired.set(true);
    c.poll()?;
    let events = c.feed.as_ref().unwrap();
    assert_eq!(events.sent[0].2["mute"], true);
    assert_eq!(events.sent[0].2["deafen"], false);
    event(&mut c, 3, vec![])?;
    c.poll()?;
    assert!(c.view.audio && c.view.mute);
    assert!(!c.shared.io.transmitting.load(Acquire));
    assert_eq!(c.cfg.gains["other"], 0.5);
    c.server.as_mut().unwrap().due = true;
    c.poll()?;
    assert_eq!(lock(&c.shared.vault).as_deref(), Some("vault3"));
    c.lost(Failure::Transport);
    c.command(Command::Leave)?;
    c.retry = Instant::now();
    c.poll()?;
    assert!(c.feed.as_ref().unwrap().sent.is_empty());
    assert!(!c.view.audio);
    c.command(Command::Logout)?;
    assert!(c.server.is_none() && lock(&c.shared.vault).is_none());
    Ok(())
}

#[test]
fn demand_activates_and_zero_viewers_releases_screen_without_voice_loss() -> Result<()> {
    let mut c = connected()?;
    c.command(Command::Share {
        quality: 1080,
        audio: true,
    })?;
    assert!(c.view.sharing && !c.view.capture);
    assert!(c.screen.is_none() && lock(&c.shared.io.tx).is_none());
    event(&mut c, 3, vec![track("screen", "me", true, 0)])?;
    assert!(c.screen.is_none());
    event(&mut c, 4, vec![track("screen", "me", true, 1)])?;
    assert!(c.view.capture && c.view.game_audio);
    assert_eq!(c.screen.as_ref().unwrap().routes.len(), 2);
    let reveals = c
        .server
        .as_ref()
        .unwrap()
        .requests
        .borrow()
        .iter()
        .filter(|r| r.0 == "rtc/ready")
        .map(|r| r.1["track_id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(reveals, ["mic", "screen", "screen_audio"]);
    event(&mut c, 5, vec![track("screen", "me", false, 0)])?;
    assert!(c.view.sharing && !c.view.capture && c.view.audio);
    assert!(c.screen.is_none() && lock(&c.shared.io.tx).is_none());
    c.command(Command::StopShare)?;
    assert!(!c.view.sharing && !c.view.game_audio);
    Ok(())
}

#[test]
fn explicit_viewing_is_owner_scoped_and_cancellable() -> Result<()> {
    let mut c = connected()?;
    let wait = track("screen", "other", true, 0);
    event(&mut c, 4, vec![wait.clone()])?;
    assert!(
        c.command(Command::Watch {
            track: "bogus".into()
        })
        .is_err()
    );
    c.command(Command::Watch {
        track: "wait".into(),
    })?;
    c.poll()?;
    assert!(c.view.watching && !c.shared.io.watching.load(Acquire));
    c.command(Command::StopWatch)?;
    c.command(Command::Watch {
        track: "wait".into(),
    })?;
    let live = track("screen", "other", false, 1);
    let audio = track("screen_audio", "other", false, 1);
    event(&mut c, 8, vec![audio, live])?;
    assert!(c.shared.io.watching.load(Acquire));
    assert_eq!(c.cfg.routes.len(), 3);
    event(&mut c, 5, vec![wait])?;
    assert_eq!(c.revision, Some(8));
    c.command(Command::StopWatch)?;
    assert!(lock(&c.shared.io.rx).is_none());
    assert_eq!(c.cfg.routes.len(), 1);
    assert!(c.view.audio);
    Ok(())
}

#[test]
fn failed_share_leaves_call_running_and_revocation_clears_room() -> Result<()> {
    let mut c = connected()?;
    c.announce(720, false)?;
    c.server.as_ref().unwrap().failed.set(true);
    event(&mut c, 3, vec![track("screen", "me", true, 1)])?;
    assert!(c.view.audio && !c.view.sharing && !c.view.error.is_empty());
    c.lost(Failure::Auth);
    assert_eq!(c.view.state, "offline");
    assert!(c.server.is_none() && !c.view.audio && c.view.room.is_empty());
    Ok(())
}
