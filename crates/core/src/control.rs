use crate::media::{Io, Media, Settings, VideoQueue, lock};
use crate::model::{Command, Failure, Result, Snapshot, Track};
use crate::net::{Api, Feed, Server, field};
use crate::session::{Route, Session};
use pico_rtc::Kind;
use serde_json::json;
use std::sync::{
    Arc, Mutex,
    atomic::Ordering::*,
    mpsc::{Receiver, RecvTimeoutError},
};
use std::time::{Duration, Instant};

pub struct Shared {
    pub io: Arc<Io>,
    pub view: Mutex<Snapshot>,
    pub vault: Mutex<Option<String>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            io: Arc::default(),
            view: Mutex::new(Snapshot::offline()),
            vault: Mutex::new(None),
        }
    }
}

struct Watch {
    owner: String,
    id: String,
    since: Instant,
    pending: bool,
}

// Signaling and media have separate lifetimes. Tests inject an in-memory
// service using the same controller, including authentication and recovery.
trait Service: Api + Sized {
    type Events;
    fn login(origin: String, refresh: String) -> Result<Self>;
    fn authenticate(&mut self, invite: Option<(String, String)>) -> Result<(String, String)>;
    fn due(&self) -> bool;
    fn connect(&self) -> Result<Self::Events>;
    fn send(feed: &mut Self::Events, kind: &str, room: &str, data: serde_json::Value)
    -> Result<()>;
    fn read(feed: &mut Self::Events, room: &str) -> Result<Option<crate::model::Directory>>;
    fn open(&self, room: &str) -> Result<Session>;
}

impl Service for Server {
    type Events = Feed;
    fn login(origin: String, refresh: String) -> Result<Self> {
        if !cfg!(feature = "native") {
            return Err(Failure::Unsupported);
        }
        Ok(Self::new(origin, refresh))
    }
    fn authenticate(&mut self, invite: Option<(String, String)>) -> Result<(String, String)> {
        self.authenticate(invite)
    }
    fn due(&self) -> bool {
        self.due()
    }
    fn connect(&self) -> Result<Feed> {
        self.connect()
    }
    fn send(feed: &mut Feed, kind: &str, room: &str, data: serde_json::Value) -> Result<()> {
        feed.send(kind, room, data)
    }
    fn read(feed: &mut Feed, room: &str) -> Result<Option<crate::model::Directory>> {
        feed.poll(room)
    }
    fn open(&self, room: &str) -> Result<Session> {
        Session::open(self, room)
    }
}

struct Controller<S: Service> {
    shared: Arc<Shared>,
    view: Snapshot,
    server: Option<S>,
    feed: Option<S::Events>,
    voice: Option<Session>,
    screen: Option<Session>,
    media: Option<Media>,
    watch: Option<Watch>,
    announcement: Option<String>,
    retry: Instant,
    attempts: u8,
    revision: Option<u64>,
    cfg: Settings,
    resubscribe: Option<Instant>,
}

pub fn run(shared: Arc<Shared>, commands: Receiver<Command>) {
    let mut c = Controller::<Server>::new(shared);
    while !c.shared.io.shutdown.load(Acquire) {
        let interval = if c.feed.is_some() { 100 } else { 500 };
        match commands.recv_timeout(Duration::from_millis(interval)) {
            Ok(command) => {
                c.view.error = "";
                let barrier = command.barrier();
                let screen_op = matches!(
                    command,
                    Command::Share { .. }
                        | Command::Watch { .. }
                        | Command::StopShare
                        | Command::StopWatch
                );
                let result = c.command(command);
                if barrier {
                    c.shared.io.pending.fetch_sub(1, AcqRel);
                }
                if let Err(err) = result {
                    c.view.error = err.message();
                    if err == Failure::Offline && c.server.is_some() && !screen_op {
                        c.lost(err);
                    }
                }
                c.show();
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => (),
        }
        if let Err(err) = c.poll() {
            c.lost(err);
        }
    }
    c.leave();
}

impl<S: Service> Controller<S> {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            view: Snapshot::offline(),
            server: None,
            feed: None,
            voice: None,
            screen: None,
            media: None,
            watch: None,
            announcement: None,
            retry: Instant::now(),
            attempts: 0,
            revision: None,
            cfg: Settings::default(),
            resubscribe: None,
        }
    }

    fn show(&self) {
        *lock(&self.shared.view) = self.view.clone();
    }

    fn update_media(&mut self) {
        if let Some(s) = &self.voice {
            self.cfg.routes = s.routes.clone();
        }
        self.cfg.sender = self
            .screen
            .as_ref()
            .filter(|_| self.view.capture)
            .map(|s| (s.link.clone(), s.routes.clone()));
        if let Some(m) = &self.media {
            m.update(self.cfg.clone());
        }
    }

    fn gates(&self) {
        let io = &self.shared.io;
        io.silence();
        io.speaker.clear();
        let play = self.view.audio && !self.view.deafen && !io.shutdown.load(Acquire);
        io.audible.store(play, Release);
        io.transmitting.store(play && !self.view.mute, Release);
    }

    fn command(&mut self, cmd: Command) -> Result<()> {
        match cmd {
            Command::Login {
                endpoint,
                invite,
                name,
            } => self.login(endpoint, String::new(), Some((invite, name)))?,
            Command::Resume { endpoint, refresh } => self.login(endpoint, refresh, None)?,
            Command::Logout => {
                self.leave();
                self.feed = None;
                self.server = None;
                self.view = Snapshot::offline();
                self.cfg = Settings::default();
                *lock(&self.shared.vault) = None;
            }
            Command::Join { room } => {
                if self.feed.is_none() {
                    return Err(Failure::Room);
                }
                self.stop_media();
                self.view.rooms.clear();
                self.view.room = room;
                self.join()?;
            }
            Command::Leave => self.leave(),
            Command::Loopback => self.loopback()?,
            Command::Mute { value } => {
                self.view.mute = value;
                self.gates();
                self.presence("mute_changed")?;
            }
            Command::Deafen { value } => {
                self.view.deafen = value;
                self.gates();
                self.presence("deafen_changed")?;
            }
            Command::Volume { device, gain } => {
                if self.cfg.gains.len() >= 256 && !self.cfg.gains.contains_key(&device) {
                    return Err(Failure::Rate);
                }
                self.cfg.gains.insert(device, gain);
                self.update_media();
            }
            Command::Share { quality, audio } => self.announce(quality, audio)?,
            Command::Watch { track } => self.watch(track)?,
            Command::StopShare => self.end_share()?,
            Command::StopWatch => self.end_watch()?,
        }
        Ok(())
    }

    fn login(
        &mut self,
        endpoint: String,
        refresh: String,
        invite: Option<(String, String)>,
    ) -> Result<()> {
        if self.server.is_some() || self.media.is_some() {
            return Err(Failure::Room);
        }
        self.view.state = "connecting";
        self.show();
        self.view.state = "offline";
        let mut server = S::login(endpoint, refresh)?;
        let (device, vault) = server.authenticate(invite)?;
        *lock(&self.shared.vault) = Some(vault);
        self.view.device_id = device.clone();
        self.cfg.me = device;
        self.server = Some(server);
        self.attempts = 0;
        self.retry = Instant::now();
        self.view.state = "connecting";
        Ok(())
    }

    fn presence(&mut self, event: &str) -> Result<()> {
        if !self.view.room.is_empty()
            && let Some(feed) = &mut self.feed
        {
            S::send(
                feed,
                event,
                &self.view.room,
                json!({"mute":self.view.mute,"deafen":self.view.deafen}),
            )?;
        }
        Ok(())
    }

    fn join(&mut self) -> Result<()> {
        self.view.state = "connecting";
        self.presence("join")
    }

    fn loopback(&mut self) -> Result<()> {
        if self.server.is_some() || self.media.is_some() {
            return Err(Failure::Room);
        }
        self.cfg.routes = vec![Route {
            mid: "local".into(),
            id: "self".into(),
            owner: "self".into(),
            kind: Kind::Mic,
            local: false,
        }];
        self.media = Some(Media::start(
            self.shared.io.clone(),
            None,
            self.cfg.clone(),
        )?);
        self.view.state = "loopback";
        self.view.audio = true;
        self.gates();
        Ok(())
    }

    fn stop_media(&mut self) {
        self.shared.io.stop();
        self.media = None;
        self.cfg.sender = None;
        self.cfg.routes.clear();
        self.voice = None;
        self.screen = None;
        self.watch = None;
        self.announcement = None;
        self.view.audio = false;
        self.view.capture = false;
        self.view.game_audio = false;
        self.view.sharing = false;
        self.view.watching = false;
    }

    fn leave(&mut self) {
        self.stop_media();
        // Leave invalidates all SFU sessions, subscriptions and pending intents in one operation.
        if self.presence("leave").is_err() {
            self.feed = None;
        }
        self.view.room.clear();
        self.view.state = if self.server.is_some() {
            "ready"
        } else {
            "offline"
        };
        self.attempts = 0;
    }

    fn lost(&mut self, err: Failure) {
        self.stop_media();
        self.feed = None;
        self.view.rooms.clear();
        self.view.error = err.message();
        if matches!(err, Failure::Room | Failure::Budget | Failure::Unsupported) {
            self.view.room.clear();
        }
        if err == Failure::Auth || self.server.is_none() {
            self.view.state = "offline";
            self.server = None;
            self.view.device_id.clear();
            self.view.room.clear();
        } else {
            self.view.state = "reconnecting";
            let jitter = getrandom::u32().unwrap_or(500) % 1000;
            let ms = 1000u64 << self.attempts.min(5);
            self.retry =
                Instant::now() + Duration::from_millis((ms + u64::from(jitter)).min(30000));
            self.attempts = self.attempts.saturating_add(1);
        }
        self.show();
    }

    fn poll(&mut self) -> Result<()> {
        if self.media.as_ref().is_some_and(Media::failed) {
            return Err(Failure::Transport);
        }
        if Instant::now() < self.retry {
            return Ok(());
        }
        let Some(server) = self.server.as_mut() else {
            return Ok(());
        };
        if server.due() {
            let (device, vault) = server.authenticate(None)?;
            if self.view.device_id != device {
                return Err(Failure::Auth);
            }
            *lock(&self.shared.vault) = Some(vault);
        }
        if self.feed.is_none() {
            let connected = match server.connect() {
                Err(Failure::Auth) => {
                    let (device, vault) = server.authenticate(None)?;
                    if self.view.device_id != device {
                        return Err(Failure::Auth);
                    }
                    *lock(&self.shared.vault) = Some(vault);
                    server.connect()?
                }
                result => result?,
            };
            self.feed = Some(connected);
            self.revision = None;
            if !self.view.room.is_empty() {
                self.join()?;
            }
        }
        let feed = self.feed.as_mut().ok_or(Failure::Offline)?;
        let snapshot = S::read(feed, &self.view.room)?;
        let changed = snapshot.is_some();
        if let Some(d) = snapshot
            && self.revision.is_none_or(|old| d.revision >= old)
        {
            self.revision = Some(d.revision);
            self.view.rooms = d.rooms;
            if self.view.room.is_empty() {
                self.view.state = "ready";
                self.attempts = 0;
            }
            self.show();
        }
        if !self.view.room.is_empty() {
            self.sync(changed)?;
        }
        Ok(())
    }

    fn tracks(&self) -> Option<&[Track]> {
        self.view
            .rooms
            .iter()
            .find(|r| {
                r.room_id == self.view.room
                    && r.members.iter().any(|m| m.device_id == self.view.device_id)
            })
            .map(|r| r.tracks.as_slice())
    }

    fn sync(&mut self, changed: bool) -> Result<()> {
        let changed = changed || self.resubscribe.is_some_and(|at| at <= Instant::now());
        let Some(tracks) = self.tracks() else {
            if self.voice.is_some() {
                return Err(Failure::Room);
            }
            return Ok(());
        };
        let fresh = self.media.is_none();
        if !fresh && !changed && self.screen.is_none() && self.watch.is_none() {
            return self
                .voice
                .as_ref()
                .ok_or(Failure::Transport)?
                .ready()
                .and_then(|ready| ready.then_some(()).ok_or(Failure::Transport));
        }
        let tracks = tracks.to_vec();
        let api = self.server.as_ref().ok_or(Failure::Offline)?;
        if self.voice.is_none() {
            let mut v = api.open(&self.view.room)?;
            v.publish(api, Kind::Mic)?;
            self.voice = Some(v);
            return Ok(());
        }
        let voice = self.voice.as_mut().ok_or(Failure::Transport)?;
        if !voice.ready()? {
            return Ok(());
        }
        if fresh {
            voice.reveal(api, Kind::Mic)?;
            self.cfg.routes = voice.routes.clone();
            self.media = Some(Media::start(
                self.shared.io.clone(),
                Some(voice.link.clone()),
                self.cfg.clone(),
            )?);
            self.view.audio = true;
            self.view.state = "connected";
            self.view.error = "";
            self.attempts = 0;
            self.gates();
            self.show();
        }
        if changed || fresh {
            let voice = self.voice.as_mut().ok_or(Failure::Transport)?;
            voice.prune(api, &tracks, self.watch.as_ref().map(|w| w.owner.as_str()))?;
            self.resubscribe = None;
            for t in tracks
                .iter()
                .filter(|t| t.kind == "mic" && t.owner_device_id != self.view.device_id)
            {
                if let Err(e) = voice.subscribe(api, t) {
                    if e == Failure::Auth {
                        return Err(e);
                    }
                    self.view.error = e.message();
                    self.resubscribe = Some(Instant::now() + Duration::from_secs(5));
                }
            }
            self.update_media();
            self.show();
        }
        self.sync_screen(&tracks, changed);
        Ok(())
    }
}

include!("sharing.rs");

#[cfg(test)]
#[path = "control_tests.rs"]
mod control_tests;
