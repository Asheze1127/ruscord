use crate::model::{Failure, Result, Track};
use crate::net::{Api, field};
use pico_rtc::{Frame, Kind, Peer, State, Stats};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub trait Transport: Send {
    fn offer(&mut self, kind: Kind) -> Result<(String, String)>;
    fn accept(&mut self, sdp: &str) -> Result<()>;
    fn answer(&mut self, sdp: &str, mid: &str, kind: Kind) -> Result<String>;
    fn remove(&mut self, mid: &str);
    fn state(&self) -> State;
    fn send(&mut self, mid: &str, data: &[u8], tick: u32) -> Result<()>;
    fn recv(&mut self) -> Option<Frame>;
    fn stats(&self) -> Stats;
    fn pli(&mut self) -> bool;
}

impl Transport for Peer {
    fn offer(&mut self, kind: Kind) -> Result<(String, String)> {
        self.offer(kind).map_err(|_| Failure::Transport)
    }
    fn accept(&mut self, sdp: &str) -> Result<()> {
        self.accept(sdp).map_err(|_| Failure::Transport)
    }
    fn answer(&mut self, sdp: &str, mid: &str, kind: Kind) -> Result<String> {
        self.answer(sdp, mid, kind).map_err(|_| Failure::Transport)
    }
    fn remove(&mut self, mid: &str) {
        self.remove(mid);
    }
    fn state(&self) -> State {
        self.state()
    }
    fn send(&mut self, mid: &str, data: &[u8], tick: u32) -> Result<()> {
        self.send(mid, data, tick).map_err(|_| Failure::Transport)
    }
    fn recv(&mut self) -> Option<Frame> {
        self.recv()
    }
    fn stats(&self) -> Stats {
        self.stats()
    }
    fn pli(&mut self) -> bool {
        self.take_keyframe_request()
    }
}

pub type Link = Arc<Mutex<dyn Transport>>;

#[derive(Clone)]
pub struct Route {
    pub id: String,
    pub mid: String,
    pub owner: String,
    pub kind: Kind,
    pub local: bool,
}

pub struct Session {
    id: String,
    pub link: Link,
    pub routes: Vec<Route>,
    started: Instant,
}

impl Session {
    pub fn open(api: &impl Api, room: &str) -> Result<Self> {
        if !cfg!(feature = "native") {
            return Err(Failure::Unsupported);
        }
        let servers = api.servers(room)?;
        let peer = Peer::new(&servers).map_err(|_| Failure::Transport)?;
        Self::create(api, room, Arc::new(Mutex::new(peer)))
    }

    pub fn create(api: &impl Api, room: &str, link: Link) -> Result<Self> {
        let v = api.post("rtc/session", json!({"room_id":room}))?;
        let id = field(&v, "session")?.to_string();
        Ok(Self {
            id,
            link,
            routes: Vec::new(),
            started: Instant::now(),
        })
    }

    pub fn ready(&self) -> Result<bool> {
        let peer = self.link.lock().map_err(|_| Failure::Transport)?;
        match peer.state() {
            State::Connected => Ok(true),
            State::Connecting | State::New if self.started.elapsed().as_secs() < 20 => Ok(false),
            _ => Err(Failure::Transport),
        }
    }

    // Peer locks never span a network request.
    pub fn publish(&mut self, api: &impl Api, kind: Kind) -> Result<String> {
        let (mid, sdp) = self
            .link
            .lock()
            .map_err(|_| Failure::Transport)?
            .offer(kind)?;
        let name = match kind {
            Kind::Mic => "mic",
            Kind::Screen => "screen",
            Kind::ScreenAudio => "screen_audio",
        };
        let v = api.post(
            "rtc/publish",
            json!({"session":self.id,"kind":name,"mid":mid,"sdp":sdp,"defer":true}),
        )?;
        let id = field(&v, "track_id")?.to_owned();
        self.link
            .lock()
            .map_err(|_| Failure::Transport)?
            .accept(field(&v, "sdp")?)?;
        self.routes.push(Route {
            id: id.clone(),
            mid,
            owner: String::new(),
            kind,
            local: true,
        });
        Ok(id)
    }

    pub fn reveal(&self, api: &impl Api, kind: Kind) -> Result<()> {
        if !self.ready()? {
            return Err(Failure::Transport);
        }
        let r = self
            .routes
            .iter()
            .find(|r| r.local && r.kind == kind)
            .ok_or(Failure::Protocol)?;
        api.post("rtc/ready", json!({"session":self.id, "track_id":r.id}))?;
        Ok(())
    }

    pub fn subscribe(&mut self, api: &impl Api, track: &Track) -> Result<()> {
        if self.routes.iter().any(|r| r.id == track.id) {
            return Ok(());
        }
        let kind = match track.kind.as_str() {
            "mic" => Kind::Mic,
            "screen" if !track.waiting => Kind::Screen,
            "screen_audio" => Kind::ScreenAudio,
            _ => return Err(Failure::Protocol),
        };
        let v = api.post(
            "rtc/subscribe",
            json!({"session":self.id,"track_ids":[track.id]}),
        )?;
        let mut added = None;
        let negotiated = (|| {
            let mid = field(&v, "mid")?;
            if self.routes.iter().any(|r| r.mid == mid) {
                return Err(Failure::Protocol);
            }
            added = Some(mid);
            let answer = self.link.lock().map_err(|_| Failure::Transport)?.answer(
                field(&v, "sdp")?,
                mid,
                kind,
            )?;
            api.post("rtc/renegotiate", json!({"session":self.id,"sdp":answer}))?;
            Ok(mid)
        })();
        let mid = match negotiated {
            Ok(mid) => mid,
            Err(e) => {
                if let Some(mid) = added
                    && let Ok(mut peer) = self.link.lock()
                {
                    peer.remove(mid);
                }
                api.post(
                    "rtc/unsubscribe",
                    json!({"session":self.id,"track_ids":[track.id]}),
                )?;
                return Err(e);
            }
        };
        self.routes.push(Route {
            id: track.id.clone(),
            mid: mid.into(),
            owner: track.owner_device_id.clone(),
            kind,
            local: false,
        });
        Ok(())
    }

    pub fn prune(&mut self, api: &impl Api, tracks: &[Track], watch: Option<&str>) -> Result<()> {
        let mut failed = None;
        self.routes.retain(|route| {
            let exists = tracks.iter().any(|t| route.id == t.id);
            if route.local || (exists && (route.kind == Kind::Mic || watch == Some(&route.owner))) {
                return true;
            }
            if let Ok(mut peer) = self.link.lock() {
                peer.remove(&route.mid);
            }
            // Removing a publication already tears down remote subscriptions.
            if exists
                && route.kind == Kind::Screen
                && let Err(e) = api.post(
                    "rtc/unsubscribe",
                    json!({"session":self.id,"track_ids":[route.id]}),
                )
            {
                failed = Some(e);
            }
            false
        });
        failed.map_or(Ok(()), Err)
    }

    pub fn close(self, api: &impl Api) -> Result<()> {
        drop(self.link);
        api.post("rtc/close", json!({"session":self.id}))
            .map(|_| ())
    }
}
