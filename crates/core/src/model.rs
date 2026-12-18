use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Failure {
    Auth,
    Offline,
    Protocol,
    Device,
    Transport,
    Room,
    Screen,
    Budget,
    Rate,
    Unsupported,
}

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Self::Auth => "招待コードまたは認証の有効期限を確認してください",
            Self::Offline => "サーバーに接続できません。接続先とネットワークを確認してください",
            Self::Protocol => "サーバーからの応答を確認できません",
            Self::Device => "音声処理を開始できません",
            Self::Transport => "通話回線を確立できません。ネットワークを確認してください",
            Self::Room => "参加できません。登録状態とルームの空きを確認してください",
            Self::Screen => "共有を開始できません。参加状態と他の共有者を確認してください",
            Self::Budget => "通信量の上限に達しました",
            Self::Rate => "操作が多すぎます。少し待ってからお試しください",
            Self::Unsupported => {
                "このビルドでは通信機能を利用できません。音声テストをお使いください"
            }
        }
    }
}
pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Login {
        endpoint: String,
        invite: String,
        name: String,
    },
    Resume {
        endpoint: String,
        refresh: String,
    },
    Join {
        room: String,
    },
    Leave,
    Loopback,
    Mute {
        value: bool,
    },
    Deafen {
        value: bool,
    },
    Volume {
        device: String,
        gain: f32,
    },
    Share {
        quality: u16,
        audio: bool,
    },
    StopShare,
    Watch {
        track: String,
    },
    StopWatch,
    Logout,
}

pub fn token(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn origin(s: &str) -> bool {
    s.strip_prefix("https://").is_some_and(|host| {
        host.len() <= 253
            && host.contains('.')
            && host.split('.').all(|s| {
                (1..=63).contains(&s.len())
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
    })
}

pub fn id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn display(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 32 && !s.chars().any(char::is_control)
}

impl Command {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let cmd: Self = serde_json::from_slice(bytes).ok()?;
        let valid = match &cmd {
            Self::Login {
                endpoint,
                invite,
                name,
            } => origin(endpoint) && token(invite) && display(name),
            Self::Resume { endpoint, refresh } => origin(endpoint) && token(refresh),
            Self::Join { room } => matches!(room.as_str(), "lobby" | "work" | "game"),
            Self::Volume { device, gain } => id(device) && (0.0..=2.0).contains(gain),
            Self::Share { quality, .. } => matches!(quality, 720 | 1080),
            Self::Watch { track } => id(track),
            _ => true,
        };
        valid.then_some(cmd)
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Member {
    pub member_id: String,
    pub device_id: String,
    pub display_name: String,
    pub mute: bool,
    pub deafen: bool,
    #[serde(skip_deserializing)]
    pub speaking: bool,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub kind: String,
    pub owner_device_id: String,
    pub viewers: u8,
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Room {
    pub room_id: String,
    pub name: String,
    pub members: Vec<Member>,
    pub tracks: Vec<Track>,
}

#[derive(Deserialize)]
pub struct Directory {
    pub revision: u64,
    pub rooms: Vec<Room>,
}

impl Directory {
    pub fn validate(&self) -> Result<()> {
        let mut rooms = HashSet::new();
        let mut devices = HashSet::new();
        let mut tracks = HashSet::new();
        for r in &self.rooms {
            if !matches!(r.room_id.as_str(), "lobby" | "game" | "work")
                || !rooms.insert(&r.room_id)
                || !display(&r.name)
                || r.members.len() > 10
                || r.tracks.len() > 12
            {
                return Err(Failure::Protocol);
            }
            for m in &r.members {
                if !devices.insert(&m.device_id)
                    || !id(&m.device_id)
                    || !id(&m.member_id)
                    || !display(&m.display_name)
                {
                    return Err(Failure::Protocol);
                }
            }
            for t in &r.tracks {
                if !id(&t.id)
                    || !tracks.insert(&t.id)
                    || !r.members.iter().any(|m| m.device_id == t.owner_device_id)
                    || !matches!(t.kind.as_str(), "mic" | "screen" | "screen_audio")
                {
                    return Err(Failure::Protocol);
                }
            }
        }
        (rooms.len() == 3).then_some(()).ok_or(Failure::Protocol)
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Metrics {
    pub sent: u64,
    pub received: u64,
    pub rtt_ms: u32,
    pub jitter_ms: u32,
    pub loss_pct: f32,
    pub overruns: u64,
}

#[derive(Default, Clone, Serialize)]
pub struct Snapshot {
    pub state: &'static str,
    pub error: &'static str,
    pub device_id: String,
    pub room: String,
    pub mute: bool,
    pub deafen: bool,
    pub audio: bool,
    pub sharing: bool,
    pub capture: bool,
    pub watching: bool,
    pub quality: u16,
    pub game_audio: bool,
    pub rooms: Vec<Room>,
    pub stats: Metrics,
}

impl Snapshot {
    pub fn offline() -> Self {
        Self {
            state: "offline",
            quality: 720,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strict_command_contract() {
        for host in [
            "http://foo.test",
            "https://foo.test:1",
            "https://a.b/?",
            "https://a@b.c",
            "https://x..com",
            "https://a.b\r\n",
            "https://a.b#c",
            "https://x-.y",
        ] {
            assert!(!origin(host));
        }
        for name in ["太郎", "Alice"] {
            let v = json!({"op":"login","endpoint":"https://vc.example.com","name":name,"invite":"a".repeat(64)});
            assert!(Command::parse(v.to_string().as_bytes()).is_some());
        }
        assert!(!display(&"あ".repeat(33)));
        assert!(!display(" \n"));
        assert!(Command::parse(br#"{"op":"share","quality":480,"audio":false}"#).is_none());
        assert!(Command::parse(br#"{"op":"join","room":"other"}"#).is_none());
    }

    #[test]
    fn no_orphan_tracks_or_multiple_rooms() {
        let rooms = ["lobby", "work", "game"].map(|s| Room {
            room_id: s.to_string(),
            name: s.to_string(),
            ..Room::default()
        });
        let mut d = Directory {
            revision: 1,
            rooms: rooms.into(),
        };
        let m = Member {
            member_id: "m".into(),
            device_id: "d".into(),
            display_name: "me".into(),
            ..Member::default()
        };
        d.rooms[0].members.push(m.clone());
        assert!(d.validate().is_ok());
        d.rooms[1].members.push(m);
        assert!(d.validate().is_err());
        d.rooms[1].members.clear();
        d.rooms[1].tracks.push(Track {
            id: "track".into(),
            kind: "mic".into(),
            owner_device_id: "d".into(),
            ..Track::default()
        });
        assert!(d.validate().is_err());
    }
}
