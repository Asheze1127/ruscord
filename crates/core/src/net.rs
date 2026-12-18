use crate::model::{Directory, Failure, Result, id, token};
use native_tls::{TlsConnector, TlsStream};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use tungstenite::client::{IntoClientRequest, client_with_config};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

type Socket = WebSocket<TlsStream<TcpStream>>;
const TIMEOUT: Duration = Duration::from_secs(8);

pub fn request_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Device)?;
    Ok(format!("{:032x}", u128::from_ne_bytes(bytes)))
}

pub fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Failure::Protocol)
}

pub trait Api {
    fn post(&self, path: &str, data: Value) -> Result<Value>;
    fn servers(&self, room: &str) -> Result<Vec<String>> {
        let v = self.post("rtc/turn", json!({"room_id": room}))?;
        ice(&v)
    }
}

pub struct Server {
    pub origin: String,
    agent: ureq::Agent,
    access: String,
    refresh: String,
    renewed: Instant,
    relay: RefCell<Option<(Instant, String, Vec<String>)>>,
}

impl Api for Server {
    fn servers(&self, room: &str) -> Result<Vec<String>> {
        if let Some((at, id, urls)) = self.relay.borrow().as_ref()
            && id == room
            && at.elapsed().as_secs() < 300
        {
            return Ok(urls.clone());
        }
        let urls = match self.post("rtc/turn", json!({"room_id":room})) {
            Ok(v) => ice(&v)?,
            Err(Failure::Offline) => return Ok(vec!["stun:stun.cloudflare.com:3478".to_string()]),
            Err(err) => return Err(err),
        };
        self.relay
            .replace(Some((Instant::now(), room.into(), urls.clone())));
        Ok(urls)
    }

    fn post(&self, path: &str, mut data: Value) -> Result<Value> {
        data["request_id"] = request_id()?.into();
        let mut req = self
            .agent
            .post(format!("{}/v1/{path}", self.origin))
            .header("Content-Type", "application/json");
        if !self.access.is_empty() && path.starts_with("rtc/") {
            req = req.header("Authorization", format!("Bearer {}", self.access));
        }
        let mut response = req.send(data.to_string()).map_err(|_| Failure::Offline)?;
        let status = response.status().as_u16();
        let bytes = response
            .body_mut()
            .with_config()
            .limit(256 * 1024)
            .read_to_vec()
            .map_err(|_| Failure::Protocol)?;
        decode(status, &bytes)
    }
}

fn budget(code: &Value) -> bool {
    matches!(code.as_str(), Some("BUDGET_EXHAUSTED" | "VIDEO_BUDGET"))
}

fn decode(status: u16, bytes: &[u8]) -> Result<Value> {
    let value = serde_json::from_slice::<Value>(bytes);
    match status {
        200..300 => value.map_err(|_| Failure::Protocol),
        401 => Err(Failure::Auth),
        429 if value.as_ref().is_ok_and(|v| budget(&v["error"]["code"])) => Err(Failure::Budget),
        429 => Err(Failure::Rate),
        400 | 403 | 409 => Err(Failure::Room),
        _ => Err(Failure::Offline),
    }
}

impl Server {
    pub fn new(origin: String, refresh: String) -> Self {
        Self::with_roots(origin, refresh, RootCerts::PlatformVerifier)
    }

    fn with_roots(origin: String, refresh: String, roots: RootCerts) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(roots)
            .build();
        let agent = ureq::config::Config::builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .build()
            .new_agent();
        Self {
            origin,
            agent,
            access: String::new(),
            refresh,
            renewed: Instant::now(),
            relay: RefCell::new(None),
        }
    }

    pub fn due(&self) -> bool {
        self.renewed.elapsed().as_secs() >= 720
    }

    pub fn authenticate(&mut self, invite: Option<(String, String)>) -> Result<(String, String)> {
        let v = match invite {
            Some((code, name)) => {
                self.post("invites/redeem", json!({"invite":code,"display_name":name}))
            }
            None => self.post("auth/refresh", json!({"refresh":self.refresh})),
        }?;
        self.accept(&v)
    }

    /// Validates a token response and only then replaces the held credentials.
    fn accept(&mut self, v: &Value) -> Result<(String, String)> {
        let (access, refresh) = (field(v, "access")?, field(v, "refresh")?);
        let device = field(v, "device_id")?;
        if !id(device) || !token(access) || !token(refresh) {
            return Err(Failure::Protocol);
        }
        self.access = access.to_string();
        self.refresh = refresh.to_string();
        self.renewed = Instant::now();
        let vault = json!({"endpoint":self.origin,"refresh":refresh});
        Ok((device.to_string(), vault.to_string()))
    }

    pub fn connect(&self) -> Result<Feed> {
        let host = self
            .origin
            .strip_prefix("https://")
            .ok_or(Failure::Protocol)?;
        self.connect_to(
            host,
            443,
            host,
            TlsConnector::new().map_err(|_| Failure::Device)?,
        )
    }

    fn connect_to(
        &self,
        host: &str,
        port: u16,
        authority: &str,
        connector: TlsConnector,
    ) -> Result<Feed> {
        let mut addrs = (host, port)
            .to_socket_addrs()
            .map_err(|_| Failure::Offline)?;
        let tcp = addrs
            .by_ref()
            .take(4)
            .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(3)).ok())
            .ok_or(Failure::Offline)?;
        tcp.set_read_timeout(Some(TIMEOUT))
            .map_err(|_| Failure::Offline)?;
        tcp.set_write_timeout(Some(TIMEOUT))
            .map_err(|_| Failure::Offline)?;
        let tls = connector.connect(host, tcp).map_err(|_| Failure::Offline)?;
        let mut req = format!("wss://{authority}/v1/ws")
            .into_client_request()
            .map_err(|_| Failure::Protocol)?;
        let auth = format!("Bearer {}", self.access)
            .parse()
            .map_err(|_| Failure::Auth)?;
        req.headers_mut().insert("Authorization", auth);
        let cfg = WebSocketConfig {
            max_message_size: Some(65536),
            max_frame_size: Some(65536),
            max_write_buffer_size: 65536,
            write_buffer_size: 0,
            ..Default::default()
        };
        // Direct handshake only. A redirect must never receive the bearer header.
        let (ws, _) = client_with_config(req, tls, Some(cfg)).map_err(|e| match e {
            tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response))
                if response.status() == 401 =>
            {
                Failure::Auth
            }
            _ => Failure::Offline,
        })?;
        ws.get_ref()
            .get_ref()
            .set_nonblocking(true)
            .map_err(|_| Failure::Offline)?;
        Ok(Feed {
            ws,
            ping: Instant::now(),
            seen: Instant::now(),
        })
    }
}

pub struct Feed {
    ws: Socket,
    ping: Instant,
    seen: Instant,
}

impl Feed {
    pub fn send(&mut self, kind: &str, room: &str, payload: Value) -> Result<()> {
        let v = json!({"v":1,"type":kind,"request_id":request_id()?,"room_id":room,"revision":0,"payload":payload});
        self.ws
            .send(Message::Text(v.to_string()))
            .map_err(|_| Failure::Offline)
    }

    pub fn poll(&mut self, room: &str) -> Result<Option<Directory>> {
        if self.seen.elapsed().as_secs() > 90 {
            return Err(Failure::Offline);
        }
        if self.ping.elapsed().as_secs() >= 30 {
            self.send("ping", room, json!({}))?;
            self.ping = Instant::now();
        }
        let mut last = None;
        for _ in 0..32 {
            match self.ws.read() {
                Ok(Message::Text(data)) => {
                    self.seen = Instant::now();
                    if let Some(snapshot) = parse_event(&data)? {
                        last = Some(snapshot);
                    }
                }
                Ok(Message::Close(_)) => return Err(Failure::Offline),
                Ok(_) => (),
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return Err(Failure::Offline),
            }
        }
        Ok(last)
    }
}

fn parse_event(data: &str) -> Result<Option<Directory>> {
    let mut v: Value = serde_json::from_str(data).map_err(|_| Failure::Protocol)?;
    if v["v"] != 1 {
        return Err(Failure::Protocol);
    }
    match field(&v, "type")? {
        "snapshot" => {
            let d: Directory =
                serde_json::from_value(v["payload"].take()).map_err(|_| Failure::Protocol)?;
            d.validate()?;
            Ok(Some(d))
        }
        "error" if budget(&v["payload"]["code"]) => Err(Failure::Budget),
        "error" => Err(Failure::Room),
        _ => Ok(None), // Every change is followed by a complete snapshot.
    }
}

#[derive(Deserialize)]
struct Ice {
    urls: Vec<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    credential: String,
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

pub fn ice(v: &Value) -> Result<Vec<String>> {
    let servers: Vec<Ice> =
        serde_json::from_value(v["iceServers"].clone()).map_err(|_| Failure::Protocol)?;
    let mut out = Vec::new();
    for s in servers {
        for u in &s.urls {
            if matches!(
                u.as_str(),
                "stun:stun.cloudflare.com:3478" | "stun:stun.cloudflare.com:443"
            ) {
                out.push(u.clone());
            } else if matches!(
                u.as_str(),
                "turn:turn.cloudflare.com:3478?transport=udp"
                    | "turn:turn.cloudflare.com:443?transport=udp"
            ) && !s.username.is_empty()
                && !s.credential.is_empty()
            {
                out.push(format!(
                    "turn:{}:{}@{}",
                    escape(&s.username),
                    escape(&s.credential),
                    &u[5..]
                ));
            }
        }
    }
    if out.is_empty() || out.len() > 8 {
        return Err(Failure::Protocol);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "local_worker_test.rs"]
mod local_worker_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_events_and_untrusted_ice_hosts() {
        assert!(parse_event(r#"{"v":2,"type":"snapshot"}"#).is_err());
        assert!(parse_event(r#"{"v":1,"type":"error"}"#).is_err());
        assert!(parse_event(r#"{"v":1,"type":"pong"}"#).unwrap().is_none());
        let v = json!({"iceServers":[{"urls":["turn:turn.cloudflare.com:3478?transport=udp","turn:evil/"],"username":"a:b","credential":"+@/="}]});
        assert_eq!(
            ice(&v).unwrap(),
            ["turn:a%3Ab:%2B%40%2F%3D@turn.cloudflare.com:3478?transport=udp"]
        );
        assert!(ice(&json!({"iceServers":[]})).is_err());
    }

    #[test]
    fn sanitized_failures_and_unique_ids() {
        assert_ne!(request_id().unwrap(), request_id().unwrap());
        for (code, err) in [
            (401, Failure::Auth),
            (429, Failure::Rate),
            (403, Failure::Room),
            (503, Failure::Offline),
        ] {
            assert_eq!(decode(code, b"secret"), Err(err));
        }
        assert!(decode(200, b"secret").is_err());
    }

    #[test]
    fn decode_separates_budget_from_rate_limits_and_hides_bodies() {
        assert_eq!(decode(200, br#"{"ok":true}"#).unwrap()["ok"], true);
        assert_eq!(decode(204, b""), Err(Failure::Protocol));
        for code in ["BUDGET_EXHAUSTED", "VIDEO_BUDGET"] {
            let body = json!({"error":{"code":code,"message":"secret"}}).to_string();
            assert_eq!(decode(429, body.as_bytes()), Err(Failure::Budget), "{code}");
        }
        assert_eq!(
            decode(429, br#"{"error":{"code":"RATE_LIMITED"}}"#),
            Err(Failure::Rate)
        );
        assert_eq!(decode(429, b"<html>"), Err(Failure::Rate));
        assert_eq!(
            decode(401, br#"{"error":{"code":"BUDGET_EXHAUSTED"}}"#),
            Err(Failure::Auth)
        );
        for status in [400, 403, 409] {
            assert_eq!(decode(status, b"{}"), Err(Failure::Room), "{status}");
        }
        for status in [0, 302, 404, 500, 503] {
            assert_eq!(decode(status, b"{}"), Err(Failure::Offline), "{status}");
        }
    }

    fn snapshot(rooms: Value) -> String {
        json!({"v":1,"type":"snapshot","revision":7,"payload":{"revision":7,"rooms":rooms}})
            .to_string()
    }

    fn rooms_with(lobby: Value) -> Value {
        json!([
            {"room_id":"lobby","name":"雑談","members":lobby["members"],"tracks":lobby["tracks"]},
            {"room_id":"game","name":"ゲーム","members":[],"tracks":[]},
            {"room_id":"work","name":"作業","members":[],"tracks":[]}
        ])
    }

    fn member(device: &str) -> Value {
        json!({"member_id":format!("m-{device}"),"device_id":device,"display_name":"Aki","mute":false,"deafen":false})
    }

    #[test]
    fn snapshots_are_validated_before_they_reach_the_controller() {
        let good = rooms_with(json!({"members":[member("d1"), member("d2")],
            "tracks":[{"id":"t1","kind":"screen","owner_device_id":"d1","viewers":1}]}));
        let dir = parse_event(&snapshot(good)).unwrap().expect("snapshot");
        assert_eq!(dir.revision, 7);
        assert_eq!(dir.rooms[0].members.len(), 2);

        let bad = [
            json!({"members":[member("d1"), member("d1")],"tracks":[]}),
            json!({"members":[member("d1")],"tracks":[{"id":"t1","kind":"screen","owner_device_id":"ghost","viewers":0}]}),
            json!({"members":[member("d1")],"tracks":[{"id":"t1","kind":"video","owner_device_id":"d1","viewers":0}]}),
            json!({"members":[member("bad/id")],"tracks":[]}),
            json!({"members":[{"member_id":"m","device_id":"d","display_name":"  ","mute":false,"deafen":false}],"tracks":[]}),
        ];
        for lobby in bad {
            assert_eq!(
                parse_event(&snapshot(rooms_with(lobby))).err(),
                Some(Failure::Protocol)
            );
        }
        let missing_room = json!([{"room_id":"lobby","name":"雑談","members":[],"tracks":[]}]);
        assert_eq!(
            parse_event(&snapshot(missing_room)).err(),
            Some(Failure::Protocol)
        );
        let unknown_room = json!([
            {"room_id":"lobby","name":"a","members":[],"tracks":[]},
            {"room_id":"game","name":"b","members":[],"tracks":[]},
            {"room_id":"secret","name":"c","members":[],"tracks":[]}
        ]);
        assert_eq!(
            parse_event(&snapshot(unknown_room)).err(),
            Some(Failure::Protocol)
        );
    }

    #[test]
    fn server_errors_map_to_budget_or_room_and_junk_is_a_protocol_failure() {
        for code in ["BUDGET_EXHAUSTED", "VIDEO_BUDGET"] {
            let event = json!({"v":1,"type":"error","payload":{"code":code}}).to_string();
            assert_eq!(parse_event(&event).err(), Some(Failure::Budget));
        }
        let other = json!({"v":1,"type":"error","payload":{"code":"ROOM_FULL"}}).to_string();
        assert_eq!(parse_event(&other).err(), Some(Failure::Room));
        for junk in [
            "not json",
            "[]",
            r#"{"v":1}"#,
            r#"{"v":1,"type":""}"#,
            r#"{"type":"snapshot"}"#,
        ] {
            assert_eq!(parse_event(junk).err(), Some(Failure::Protocol), "{junk}");
        }
        for ignored in [
            "member_joined",
            "member_left",
            "member_updated",
            "track_added",
            "track_removed",
            "pong",
        ] {
            let event = json!({"v":1,"type":ignored,"payload":{}}).to_string();
            assert!(parse_event(&event).unwrap().is_none(), "{ignored}");
        }
    }

    #[test]
    fn ice_accepts_only_pinned_hosts_and_bounds_the_list() {
        let stun = json!({"urls":["stun:stun.cloudflare.com:3478","stun:stun.cloudflare.com:443","stun:evil.example:3478"]});
        assert_eq!(
            ice(&json!({"iceServers":[stun]})).unwrap(),
            [
                "stun:stun.cloudflare.com:3478",
                "stun:stun.cloudflare.com:443"
            ]
        );

        let relay = |urls: Value, user: &str, pass: &str| json!({"iceServers":[{"urls":urls,"username":user,"credential":pass}]});
        let tcp = relay(
            json!(["turn:turn.cloudflare.com:3478?transport=tcp"]),
            "u",
            "p",
        );
        assert_eq!(ice(&tcp).err(), Some(Failure::Protocol));
        let anonymous = relay(
            json!(["turn:turn.cloudflare.com:443?transport=udp"]),
            "",
            "",
        );
        assert_eq!(ice(&anonymous).err(), Some(Failure::Protocol));
        let half = relay(
            json!(["turn:turn.cloudflare.com:443?transport=udp"]),
            "user",
            "",
        );
        assert_eq!(ice(&half).err(), Some(Failure::Protocol));
        let ok = relay(
            json!(["turn:turn.cloudflare.com:443?transport=udp"]),
            "user",
            "pass",
        );
        assert_eq!(
            ice(&ok).unwrap(),
            ["turn:user:pass@turn.cloudflare.com:443?transport=udp"]
        );

        let many = json!({"iceServers": (0..5).map(|_| stun.clone()).collect::<Vec<_>>()});
        assert_eq!(
            ice(&many).err(),
            Some(Failure::Protocol),
            "ten entries exceed the limit"
        );
        let eight = json!({"iceServers": (0..4).map(|_| stun.clone()).collect::<Vec<_>>()});
        assert_eq!(ice(&eight).unwrap().len(), 8);
        for malformed in [
            json!({}),
            json!({"iceServers":"x"}),
            json!({"iceServers":[{"urls":"stun:a"}]}),
        ] {
            assert_eq!(ice(&malformed).err(), Some(Failure::Protocol));
        }
        assert_eq!(escape("aZ09-_.~ /:@+="), "aZ09-_.~%20%2F%3A%40%2B%3D");
        assert_eq!(field(&json!({"k":""}), "k"), Err(Failure::Protocol));
        assert_eq!(field(&json!({"k":3}), "k"), Err(Failure::Protocol));
    }

    struct Fake(RefCell<Vec<(String, Value)>>, Value);

    impl Api for Fake {
        fn post(&self, path: &str, data: Value) -> Result<Value> {
            self.0.borrow_mut().push((path.into(), data));
            Ok(self.1.clone())
        }
    }

    #[test]
    fn default_servers_requests_turn_for_the_requested_room_only() {
        let fake = Fake(
            RefCell::new(Vec::new()),
            json!({"iceServers":[{"urls":["stun:stun.cloudflare.com:3478"]}]}),
        );
        assert_eq!(
            fake.servers("game").unwrap(),
            ["stun:stun.cloudflare.com:3478"]
        );
        let calls = fake.0.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "rtc/turn");
        assert_eq!(calls[0].1, json!({"room_id":"game"}));
    }

    fn server() -> Server {
        Server::new("https://pico.example.com".into(), "r".repeat(64))
    }

    #[test]
    fn authenticate_accepts_only_well_formed_credentials_and_keeps_state_on_failure() {
        let (access, refresh) = ("a".repeat(64), "b".repeat(64));
        let mut s = server();
        let reply = json!({"access":access,"refresh":refresh,"device_id":"dev-1.x"});
        let (device, vault) = s.accept(&reply).unwrap();
        assert_eq!(device, "dev-1.x");
        let vault: Value = serde_json::from_str(&vault).unwrap();
        assert_eq!(vault["endpoint"], "https://pico.example.com");
        assert_eq!(vault["refresh"], refresh);
        assert_eq!(
            (s.access.as_str(), s.refresh.as_str()),
            (access.as_str(), refresh.as_str())
        );

        let rejected = [
            json!({"access":"short","refresh":refresh,"device_id":"d"}),
            json!({"access":access,"refresh":"z".repeat(64),"device_id":"d"}),
            json!({"access":access,"refresh":refresh,"device_id":"bad/device"}),
            json!({"access":access,"refresh":refresh,"device_id":""}),
            json!({"access":access,"refresh":refresh}),
            json!({"refresh":refresh,"device_id":"d"}),
        ];
        let mut fresh = server();
        let before = fresh.refresh.clone();
        for reply in rejected {
            assert_eq!(
                fresh.accept(&reply).err(),
                Some(Failure::Protocol),
                "{reply}"
            );
            assert!(
                fresh.access.is_empty(),
                "a rejected reply must not install credentials"
            );
            assert_eq!(fresh.refresh, before);
        }
    }

    #[test]
    fn relay_cache_and_origin_checks_make_no_network_calls() {
        let s = server();
        assert!(!s.due(), "fresh credentials are not due for renewal");
        s.relay.replace(Some((
            Instant::now(),
            "lobby".into(),
            vec!["stun:stun.cloudflare.com:3478".into()],
        )));
        assert_eq!(
            s.servers("lobby").unwrap(),
            ["stun:stun.cloudflare.com:3478"]
        );

        let plain = Server::new("http://pico.example.com".into(), "r".repeat(64));
        assert_eq!(
            plain.connect().err(),
            Some(Failure::Protocol),
            "wss needs an https origin"
        );
        let mut plain = plain;
        plain.access = "a".repeat(64);
        // The agent is built with https_only, so an http origin never yields a response.
        // (A refused connection would map to Offline too, so this checks the outcome only.)
        assert_eq!(
            plain.post("rtc/session", json!({"room_id":"lobby"})),
            Err(Failure::Offline)
        );
    }
}
