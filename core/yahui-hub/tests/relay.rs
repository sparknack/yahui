//! A hub on a relay (step 3, docs/02-gateway/02.08-relay.md), in this
//! process: the in-process test relay, and the real Worker when
//! `relay/cloudflare/test-local.sh` runs it (YAHUI_TEST_WORKER_URL and
//! YAHUI_TEST_WORKER_TOKEN; skipped otherwise).
//!
//! A relayed device gets exactly the channel of a direct one (mutual TLS,
//! the same hello and permissions; the device list says "relay"); an
//! unregistered key is refused inside the relayed handshake; a wrong
//! credential is refused by the relay; the hub tells devices its relay.

#[path = "support/testhub.rs"]
mod testhub;

use base64::Engine;
use serde_json::json;
use std::time::Duration;
use testhub::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_client::conn::{ConnectError, ConnectOptions, Connection};
use yahui_client::{pair, DeviceKey, Invite};
use yahui_relay::server::TestRelay;

fn relay_opts() -> ConnectOptions {
    ConnectOptions {
        timeout: Duration::from_secs(5),
        stagger: Duration::from_millis(100),
        relay_delay: Duration::from_millis(100),
        ..ConnectOptions::default()
    }
}

/// Puts the hub on the relay at `url` with `token`; waits until it listens.
async fn on_relay(h: &TestHub, url: &str, token: &str) -> String {
    let id = yahui_relay::new_relay_id();
    let s = h
        .call(
            "hub.set_relay",
            json!({"url": url, "token": token, "relay_id": id}),
        )
        .await
        .unwrap();
    assert_eq!(s["relay"]["configured"], true, "{s}");
    let deadline = tokio::time::Instant::now() + T;
    loop {
        let s = h.call("hub.status", json!({})).await.unwrap();
        if s["relay"]["state"] == "connected" {
            assert_eq!(s["relay"]["relay_id"], json!(id));
            assert!(s["relay"].get("token").is_none(), "never the credential");
            return id;
        }
        assert!(tokio::time::Instant::now() < deadline, "{s}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The same device, reachable only through the relay.
fn relay_only(inv: &Invite) -> Invite {
    Invite {
        addresses: vec![],
        ..inv.clone()
    }
}

async fn the_relayed_channel_is_the_direct_one(url: &str, token: &str) {
    let h = TestHub::start().await;
    h.listen(true).await;
    let id = on_relay(&h, url, token).await;
    // The pairing code carries no long-term secret: the relay's URL and a
    // rendezvous ticket at most (docs 02.08 "Pairing through the relay"),
    // never the credential, its hash or the hub's relay id.
    let (pid, t) = h.start_pairing("read", None).await;
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(
            t.strip_prefix(yahui_protocol::pairing::PAYLOAD_PREFIX)
                .unwrap(),
        )
        .unwrap();
    let raw = String::from_utf8(raw).unwrap();
    assert!(
        !raw.contains(token)
            && !raw.contains(&yahui_relay::token_sha256(token))
            && !raw.contains(&id),
        "{raw}"
    );
    // A claim through the hub's ordinary relay id is refused (only the
    // window's own rendezvous carries claims), even with the open code and
    // an accepted relay credential.
    let cfg = yahui_relay::RelayConfig {
        url: url.into(),
        token: token.into(),
    };
    let ws = yahui_relay::dial(&cfg, &id, yahui_relay::Batching::default())
        .await
        .unwrap();
    let p = yahui_protocol::pairing::PairingPayload::decode(&t).unwrap();
    let mut tls = yahui_client::conn::tls_over(ws, &p.cert_sha256, &DeviceKey::generate().unwrap())
        .await
        .unwrap();
    let claim = serde_json::to_vec(
        &json!({"jsonrpc": "2.0", "id": "c", "method": "pairing.claim",
        "params": {"code": p.code, "name": "x", "kind": "iPhone"}}),
    )
    .unwrap();
    let mut f = (claim.len() as u32).to_be_bytes().to_vec();
    f.extend(claim);
    tls.write_all(&f).await.unwrap();
    let mut h4 = [0u8; 4];
    tls.read_exact(&mut h4).await.unwrap();
    let mut b = vec![0u8; u32::from_be_bytes(h4) as usize];
    tls.read_exact(&mut b).await.unwrap();
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert!(
        v["error"]["data"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("same network or Tailscale"),
        "{v}"
    );
    // Directly it pairs, and the claim result hands the relay over.
    let inv = pair(&t, "Phone", "iPhone", &opts()).await.unwrap();
    let _ = h.call("pairing.status", json!({"pairing_id": pid})).await;
    let r = inv.relay.clone().expect("the relay");
    assert_eq!((r.url.as_str(), r.relay_id.as_str()), (url, id.as_str()));

    // Through the relay only: the same hello, permission and identity.
    let (c, _n) = Connection::connect(&relay_only(&inv), &relay_opts())
        .await
        .unwrap();
    assert!(c.is_relayed(), "{}", c.address());
    assert_eq!(c.hello["permission"], "read");
    assert_eq!(c.hello["device_id"], json!(inv.device_id));
    assert_eq!(c.hello_relay().map(|r| r.relay_id), Some(id.clone()));
    // Read-only holds through the relay.
    let e = c
        .request("hub.set_listening", json!({"enabled": false}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"), "{e}");
    // The device list shows the connection as relayed.
    let deadline = tokio::time::Instant::now() + T;
    loop {
        let d = h.devices().await;
        let conns = d[0]["connections"].as_array().cloned().unwrap_or_default();
        if conns
            .iter()
            .any(|x| x["via"] == "relay" && x["from"] == "relay")
        {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{d:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Turning the network listener off keeps relayed devices.
    h.listen(false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !c.is_closed(),
        "a relayed device stays when the listener stops"
    );
    assert!(c.request("hub.ping", json!({})).await.is_ok());

    // An unregistered key reaches the hub through the relay and is refused
    // inside the TLS handshake.
    let stranger = Invite {
        device_key: DeviceKey::generate().unwrap().to_base64(),
        ..relay_only(&inv)
    };
    let e = Connection::connect(&stranger, &relay_opts())
        .await
        .err()
        .unwrap();
    assert!(matches!(e, ConnectError::NotAccepted(_)), "{e:?}");

    // A wrong credential: refused by the relay itself.
    let mut wrong = relay_only(&inv);
    wrong.relay.as_mut().unwrap().token = yahui_relay::new_token();
    let e = Connection::connect(&wrong, &relay_opts())
        .await
        .err()
        .unwrap();
    assert!(
        matches!(
            e,
            ConnectError::Relay(yahui_relay::RelayError::Unauthorized)
        ),
        "{e:?}"
    );

    // Removing the relay: devices are told (no relay any more).
    let s = h
        .call("hub.set_relay", json!({"clear": true}))
        .await
        .unwrap();
    assert_eq!(s["relay"]["state"], "off", "{s}");
    let e = Connection::connect(&relay_only(&inv), &relay_opts())
        .await
        .err()
        .unwrap();
    assert!(
        matches!(
            e,
            ConnectError::Relay(yahui_relay::RelayError::NotListening)
        ),
        "{e:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn through_the_test_relay() {
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    the_relayed_channel_is_the_direct_one(&relay.url(), &token).await;
    // The relay saw TLS records only: no JSON-RPC, no names.
    let seen = relay.seen();
    let all: Vec<u8> = seen.frames.concat();
    for s in ["session.hello", "hub.ping", "Phone", "jsonrpc"] {
        assert!(
            !all.windows(s.len()).any(|w| w == s.as_bytes()),
            "{s} in clear"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn through_the_local_worker() {
    let (Ok(url), Ok(token)) = (
        std::env::var("YAHUI_TEST_WORKER_URL"),
        std::env::var("YAHUI_TEST_WORKER_TOKEN"),
    ) else {
        eprintln!("skipped: no local Worker (relay/cloudflare/test-local.sh)");
        return;
    };
    the_relayed_channel_is_the_direct_one(&url, &token).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bad_relay_settings_are_refused() {
    let h = TestHub::start().await;
    for p in [
        json!({"url": "ftp://x", "token": "t".repeat(43), "relay_id": "0".repeat(32)}),
        json!({"url": "https://x", "token": "t".repeat(43), "relay_id": "machine-1"}),
        json!({"url": "https://x", "token": "short", "relay_id": "0".repeat(32)}),
        json!({"url": "https://x"}),
    ] {
        assert!(h.call("hub.set_relay", p.clone()).await.is_err(), "{p}");
    }
    let s = h.call("hub.status", json!({})).await.unwrap();
    assert_eq!(s["relay"]["configured"], false, "{s}");
}

/// A cold start: paired with no relay; the relay is
/// set up afterwards and reaches the running client; what the client keeps
/// (its records, as the phone and the CLI save them) carries it; a start
/// from those records with no direct route connects through the relay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_set_after_pairing_is_kept_for_a_cold_start() {
    use yahui_client::{Client, ClientOptions};
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let h = TestHub::start().await;
    h.listen(true).await;
    let (_, t) = h.start_pairing("control", None).await;
    let inv = pair(&t, "Phone", "iPhone", &opts()).await.unwrap();
    assert!(inv.relay.is_none(), "no relay at pairing");
    let mut o = ClientOptions::default();
    o.connect = relay_opts();
    let cl = Client::start(vec![inv], o.clone());
    cl.wait_for(T, |c| c.hub_connection(0).map(|_| ()))
        .await
        .expect("connected directly");
    // The relay arrives while running (hub.addresses): the record follows.
    let id = on_relay(&h, &relay.url(), &token).await;
    let kept = cl
        .wait_for(T, |c| {
            c.hub_invites()
                .into_iter()
                .next()
                .filter(|i| i.relay.is_some())
        })
        .await
        .expect("the relay reached the client's record");
    assert_eq!(kept.relay.as_ref().unwrap().relay_id, id);
    // Saved as the CLI and the phone keep it (one JSON object per line), then dropped.
    let text = cl
        .hub_invites()
        .iter()
        .map(|i| serde_json::to_string(i).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    cl.shutdown();
    // Cold start: every direct address unreachable.
    let mut back = yahui_client::parse_invites(&text).unwrap();
    back[0].addresses = vec!["127.0.0.1:1".into()];
    let cold = Client::start(back, o);
    let c = cold
        .wait_for(T, |c| c.hub_connection(0))
        .await
        .expect("connected through the relay");
    assert!(c.is_relayed());
    cold.shutdown();
}
