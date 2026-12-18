use super::*;

const HOST: &str = "127.0.0.1";

fn snapshot_until(feed: &mut Feed, ready: impl Fn(&Directory) -> bool) -> Directory {
    let limit = Instant::now() + Duration::from_secs(5);
    while Instant::now() < limit {
        if let Some(s) = feed.poll("lobby").expect("Worker WS snapshot")
            && ready(&s)
        {
            return s;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("expected snapshot did not arrive");
}

fn contains(s: &Directory, a: &str, b: Option<&str>) -> bool {
    let lobby = s.rooms.iter().find(|room| room.room_id == "lobby").unwrap();
    lobby.members.iter().any(|member| member.device_id == a)
        && b.is_none_or(|b| lobby.members.iter().any(|member| member.device_id == b))
}

#[test]
#[ignore = "requires a local HTTPS Worker; use infra/worker/scripts/rust-local-e2e.mjs"]
fn real_worker_tls_e2e() {
    let port: u16 = std::env::var("PICO_E2E_PORT").unwrap().parse().unwrap();
    assert!(port >= 1024);
    let authority = format!("{HOST}:{port}");
    let origin = format!("https://{authority}");
    let pem = std::fs::read(std::env::var_os("PICO_E2E_CA").unwrap()).unwrap();
    let roots = RootCerts::new_with_certs(&[ureq::tls::Certificate::from_pem(&pem).unwrap()]);
    let connector = || {
        TlsConnector::builder()
            .disable_built_in_roots(true)
            .add_root_certificate(native_tls::Certificate::from_pem(&pem).unwrap())
            .build()
            .unwrap()
    };
    let invite = |which: &str| std::env::var(format!("PICO_E2E_INVITE_{which}")).unwrap();
    let mut untrusted = Server::new(origin.clone(), String::new());
    assert_eq!(
        untrusted.authenticate(Some((invite("A"), "Untrusted".into()))),
        Err(Failure::Offline),
        "production HTTPS trust must reject the ephemeral CA"
    );

    let mut a = Server::with_roots(origin.clone(), String::new(), roots.clone());
    let mut b = Server::with_roots(origin, String::new(), roots);
    let (a_id, before) = a
        .authenticate(Some((invite("A"), "ひなた".into())))
        .unwrap();
    let (b_id, _) = b
        .authenticate(Some((invite("B"), "Pico E2E".into())))
        .unwrap();
    assert_ne!(a_id, b_id);
    assert_eq!(
        b.authenticate(Some((invite("A"), "Again".into()))),
        Err(Failure::Room),
        "used invitations must be refused"
    );
    assert_eq!(
        a.connect_to(HOST, port, &authority, TlsConnector::new().unwrap())
            .err(),
        Some(Failure::Offline),
        "production WS trust must reject the ephemeral CA"
    );

    let mut a_feed = a.connect_to(HOST, port, &authority, connector()).unwrap();
    let mut b_feed = b.connect_to(HOST, port, &authority, connector()).unwrap();
    assert_eq!(snapshot_until(&mut a_feed, |_| true).rooms.len(), 3);
    a_feed.send("join", "lobby", json!({"mute":false})).unwrap();
    let joined = snapshot_until(&mut a_feed, |s| contains(s, &a_id, None));
    b_feed.send("join", "lobby", json!({"mute":true})).unwrap();
    let both = snapshot_until(&mut a_feed, |s| contains(s, &a_id, Some(&b_id)));
    assert!(both.revision > joined.revision);
    snapshot_until(&mut b_feed, |s| contains(s, &a_id, Some(&b_id)));

    let (a_after_id, after) = a.authenticate(None).unwrap();
    assert_eq!(a_after_id, a_id);
    assert!(
        before != after,
        "refresh must rotate the locally stored token"
    );
    a_feed
        .send("mute_changed", "lobby", json!({"mute":true}))
        .unwrap();
    snapshot_until(&mut b_feed, |s| {
        s.rooms
            .iter()
            .flat_map(|r| &r.members)
            .any(|m| m.device_id == a_id && m.mute)
    });

    b_feed.send("leave", "lobby", json!({})).unwrap();
    snapshot_until(&mut a_feed, |s| {
        contains(s, &a_id, None) && !contains(s, &b_id, None)
    });
}
