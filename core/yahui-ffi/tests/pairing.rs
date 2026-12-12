//! The phone's pairing surface through the FFI: preview, pair, connect
//! with the credential, the route and address list in `hubs()`, errors.

use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use yahui_ffi::*;
use yahui_hub::{Hub, HubConfig};

struct H {
    _dir: tempfile::TempDir,
    owner: Arc<yahui_client::Connection>,
    hub: Arc<Hub>,
}

/// A hub with devices allowed, and its owner connection.
fn start(rt: &tokio::runtime::Runtime) -> H {
    rt.block_on(async {
        let dir = tempfile::Builder::new().prefix("yffi").tempdir().unwrap();
        let sock = dir.path().join("run/hub.sock");
        let mut cfg = HubConfig::new(dir.path().join("hub"), "127.0.0.1:0".parse().unwrap());
        cfg.listen = None;
        cfg.listen_settings = true;
        cfg.listen_unix = Some(sock.clone());
        cfg.offer_loopback = true;
        cfg.hub_name = "Desk Mac".into();
        cfg.interface_ips = Arc::new(|| vec!["127.0.0.1".parse().unwrap()]);
        let hub = Hub::new(cfg).unwrap();
        let h2 = hub.clone();
        tokio::spawn(async move { h2.run().await.unwrap() });
        let inv = yahui_client::Invite::local(hub.store().gateway_id(), &sock);
        let owner = loop {
            match yahui_client::Connection::connect(&inv, &Default::default()).await {
                Ok((c, _)) => break c,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        owner
            .request("hub.set_listening", json!({"enabled": true, "port": 0}))
            .await
            .unwrap();
        H {
            _dir: dir,
            owner,
            hub,
        }
    })
}

fn payload(rt: &tokio::runtime::Runtime, h: &H, permission: &str) -> String {
    rt.block_on(
        h.owner
            .request("pairing.start", json!({"permission": permission})),
    )
    .unwrap()["payload"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn block<F: std::future::Future>(f: F) -> F::Output {
    // UniFFI futures run on their own runtime; any executor can poll them.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

#[test]
fn a_phone_pairs_and_connects_through_the_ffi() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let h = start(&rt);
    let text = payload(&rt, &h, "read");
    let p = parse_pairing_text(text.clone()).unwrap();
    assert_eq!(p.hub_name, "Desk Mac");
    assert_eq!(p.gateway_id, h.hub.store().gateway_id());
    assert!(!p.addresses.is_empty());
    assert!(matches!(
        parse_pairing_text("not a code".into()),
        Err(PairingError::NotPairing { .. })
    ));

    let invite = block(pair_device(
        text.clone(),
        "Test Phone".into(),
        "iPhone".into(),
        default_client_config(),
    ))
    .unwrap();
    assert_eq!(invite.permission, "read");
    assert_eq!(invite.hub_name, "Desk Mac");
    assert!(
        !format!("{invite:?}").contains(&invite.device_key),
        "no key in logs"
    );
    // Used once (no other code open: the stranger key is refused in the handshake).

    let e = block(pair_device(
        text,
        "x".into(),
        "iPhone".into(),
        default_client_config(),
    ))
    .unwrap_err();
    assert_eq!(
        e,
        PairingError::Invalid {
            reason: "cancelled".into()
        }
    );

    let c = YahuiClient::from_invites(vec![invite.clone()], default_client_config()).unwrap();
    let mut hubs = c.hubs();
    for _ in 0..200 {
        if hubs[0].connected && hubs[0].address.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        hubs = c.hubs();
    }
    assert!(hubs[0].connected, "{hubs:?}");
    assert_eq!(hubs[0].route, "tls");
    assert_eq!(
        hubs[0].address.as_deref(),
        Some(invite.addresses[0].as_str())
    );
    assert_eq!(hubs[0].addresses[0], invite.addresses[0]);
    assert!(hubs[0].refusal.is_none());
    assert_eq!(c.hub_invite(0).unwrap().device_key, invite.device_key);
    c.network_changed();
    c.shutdown();
}

#[test]
fn pairing_errors_say_what_happened() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let h = start(&rt);
    let text = payload(&rt, &h, "control");
    // The QR code of another hub identity (a tampered fingerprint).
    let mut p = yahui_protocol::pairing::PairingPayload::decode(&text).unwrap();
    p.cert_sha256 = "ab".repeat(32);
    let e = block(pair_device(
        p.encode(),
        "x".into(),
        "iPhone".into(),
        default_client_config(),
    ))
    .unwrap_err();
    assert_eq!(e, PairingError::WrongHub);
    // Nobody listening there.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut p = yahui_protocol::pairing::PairingPayload::decode(&text).unwrap();
    p.addresses = vec![format!("127.0.0.1:{port}")];
    let e = block(pair_device(
        p.encode(),
        "x".into(),
        "iPhone".into(),
        default_client_config(),
    ))
    .unwrap_err();
    assert!(matches!(e, PairingError::Unreachable { .. }), "{e:?}");
}
