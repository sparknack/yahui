//! Pairing through the relay (docs/02-gateway/02.08-relay.md "Pairing
//! through the relay"): a hub with a relay also waits at a one-time
//! rendezvous there while its pairing window is open; a device whose direct
//! addresses all fail pairs through it, after the owner approves on the
//! Mac. Runs against the in-process test relay, and against `relay serve`
//! as a process with `YAHUI_TEST_RELAY_SERVE=<yahui-gateway>`.

#[path = "support/testhub.rs"]
mod testhub;

use base64::Engine;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use testhub::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_client::conn::{ConnectOptions, Connection};
use yahui_client::{pair, pair_observed, Invite, PairError, PairProgress};
use yahui_protocol::pairing::PairingPayload;
use yahui_relay::server::TestRelay;

fn relay_opts() -> ConnectOptions {
    ConnectOptions {
        timeout: Duration::from_secs(5),
        stagger: Duration::from_millis(100),
        relay_delay: Duration::from_millis(100),
        ..ConnectOptions::default()
    }
}

struct World {
    relay: TestRelay,
    token: String,
    h: TestHub,
    relay_id: String,
}

async fn world_with(tune: impl FnOnce(&mut yahui_hub::HubConfig)) -> World {
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let h = TestHub::start_with(tune).await;
    let relay_id = yahui_relay::new_relay_id();
    h.call(
        "hub.set_relay",
        json!({"url": relay.url(), "token": token, "relay_id": relay_id}),
    )
    .await
    .unwrap();
    let deadline = tokio::time::Instant::now() + T;
    loop {
        let s = h.call("hub.status", json!({})).await.unwrap();
        if s["relay"]["state"] == "connected" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{s}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    World {
        relay,
        token,
        h,
        relay_id,
    }
}

async fn world() -> World {
    world_with(|_| {}).await
}

/// The code with every direct address unreachable.
fn unreachable(text: &str) -> String {
    let mut p = PairingPayload::decode(text).unwrap();
    if !p.addresses.is_empty() {
        p.addresses = vec!["127.0.0.1:1".into()];
    }
    p.encode()
}

async fn status(h: &TestHub, pid: &str) -> Value {
    h.call("pairing.status", json!({"pairing_id": pid}))
        .await
        .unwrap()
}

async fn wait_state(h: &TestHub, pid: &str, state: &str) -> Value {
    let deadline = tokio::time::Instant::now() + T;
    loop {
        let s = status(h, pid).await;
        if s["state"] == state {
            return s;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "waiting for {state}: {s}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn wait_relay(h: &TestHub, pid: &str, relay: &str) -> Value {
    let deadline = tokio::time::Instant::now() + T;
    loop {
        let s = status(h, pid).await;
        if s["relay"] == relay {
            return s;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "waiting for relay {relay}: {s}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

/// A device pairing in the background; `waiting` turns true when it hears
/// that the Mac must approve.
fn device(
    text: String,
    name: &'static str,
) -> (
    tokio::task::JoinHandle<Result<Invite, PairError>>,
    Arc<AtomicBool>,
) {
    let waiting = Arc::new(AtomicBool::new(false));
    let w = waiting.clone();
    let task = tokio::spawn(async move {
        pair_observed(&text, name, "iPhone", &relay_opts(), move |p| {
            assert!(
                matches!(p, PairProgress::WaitingForApproval { timeout_secs } if timeout_secs > 0)
            );
            w.store(true, Ordering::SeqCst);
        })
        .await
    });
    (task, waiting)
}

fn relay_only(inv: &Invite) -> Invite {
    Invite {
        addresses: vec![],
        ..inv.clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_pairs_through_the_relay_after_the_owner_approves() {
    let w = world().await;
    w.h.listen(true).await;
    let (pid, text) = w.h.start_pairing("read", None).await;
    let p = PairingPayload::decode(&text).unwrap();
    // The code names the relay and a ticket; nothing long-lived: no relay
    // credential, hash or relay id.
    assert_eq!(p.relay_url, w.relay.url());
    assert_eq!(p.relay_ticket.len(), 22);
    let raw = String::from_utf8(
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(
                text.strip_prefix(yahui_protocol::pairing::PAYLOAD_PREFIX)
                    .unwrap(),
            )
            .unwrap(),
    )
    .unwrap();
    for secret in [
        w.token.clone(),
        yahui_relay::token_sha256(&w.token),
        w.relay_id.clone(),
    ] {
        assert!(!raw.contains(&secret), "{raw}");
    }
    assert!(
        text.len() < 400,
        "a comfortable QR code: {} characters",
        text.len()
    );
    wait_relay(&w.h, &pid, "ready").await;

    // Every direct address fails; the relay carries the claim, which waits.
    let (task, waiting) = device(unreachable(&text), "Anna's iPhone");
    let s = wait_state(&w.h, &pid, "approval").await;
    assert_eq!(s["device"]["name"], "Anna's iPhone");
    assert_eq!(s["device"]["kind"], "iPhone");
    assert_eq!(s["via"], "relay");
    assert!(s["approval_expires_at_unix"].as_u64().unwrap() > 0);
    // The rendezvous took its one session and is closed.
    assert_eq!(s["relay"], "used");
    wait_for("the device hears it waits for approval", || {
        waiting.load(Ordering::SeqCst)
    })
    .await;
    assert!(
        w.h.devices().await.is_empty(),
        "nothing registered before approval"
    );
    // Only the sheet that opened the window answers it.
    let other = Connection::connect(
        &Invite::local(
            w.h.hub.store().gateway_id(),
            &w.h._dir.path().join("run/hub.sock"),
        ),
        &ConnectOptions::default(),
    )
    .await
    .unwrap()
    .0;
    let e = other
        .request("pairing.approve", json!({"pairing_id": pid, "allow": true}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"), "{e}");
    // The owner allows it.
    let r =
        w.h.call("pairing.approve", json!({"pairing_id": pid, "allow": true}))
            .await
            .unwrap();
    assert_eq!(r["allowed"], true);
    let inv = tokio::time::timeout(T, task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(inv.permission.as_str(), "read");
    let relay = inv
        .relay
        .clone()
        .expect("the relay credential in the claim result");
    assert_eq!(
        (
            relay.url.as_str(),
            relay.relay_id.as_str(),
            relay.token.as_str()
        ),
        (
            w.relay.url().as_str(),
            w.relay_id.as_str(),
            w.token.as_str()
        )
    );
    let s = wait_state(&w.h, &pid, "paired").await;
    assert_eq!(s["device"]["name"], "Anna's iPhone");
    // From now on the ordinary relay route, with the device's key.
    let (c, _n) = Connection::connect(&relay_only(&inv), &relay_opts())
        .await
        .unwrap();
    assert!(c.is_relayed());
    assert_eq!(c.hello["device_id"], json!(inv.device_id));
    assert_eq!(c.hello["permission"], "read");
    // Approving again: nothing waits.
    assert!(w
        .h
        .call("pairing.approve", json!({"pairing_id": pid, "allow": true}))
        .await
        .is_err());
    // The relay saw TLS records only: not the code, the claim or the name.
    let seen = w.relay.seen();
    let all: Vec<u8> = seen.frames.concat();
    for s in [p.code.as_str(), "pairing.claim", "Anna's iPhone", "jsonrpc"] {
        assert!(
            !all.windows(s.len()).any(|x| x == s.as_bytes()),
            "{s} in clear"
        );
    }
}

/// With nothing listening on the network at all, a hub with a relay still
/// offers a code (relay only), and it pairs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_any_direct_address_the_code_names_only_the_relay() {
    let w = world().await;
    let (pid, text) = w.h.start_pairing("control", None).await;
    let p = PairingPayload::decode(&text).unwrap();
    assert!(p.addresses.is_empty(), "{p:?}");
    assert!(!p.relay_url.is_empty());
    wait_relay(&w.h, &pid, "ready").await;
    let (task, _) = device(text, "Tablet");
    wait_state(&w.h, &pid, "approval").await;
    w.h.call("pairing.approve", json!({"pairing_id": pid, "allow": true}))
        .await
        .unwrap();
    let inv = tokio::time::timeout(T, task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(inv.addresses.is_empty());
    assert_eq!(inv.permission.as_str(), "control");
    assert!(Connection::connect(&inv, &relay_opts()).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_owner_declines_or_does_not_answer_in_time() {
    // Declined.
    let w = world().await;
    w.h.listen(true).await;
    let (pid, text) = w.h.start_pairing("control", None).await;
    wait_relay(&w.h, &pid, "ready").await;
    let (task, waiting) = device(unreachable(&text), "Stranger's phone");
    wait_state(&w.h, &pid, "approval").await;
    wait_for("waiting", || waiting.load(Ordering::SeqCst)).await;
    w.h.call(
        "pairing.approve",
        json!({"pairing_id": pid, "allow": false}),
    )
    .await
    .unwrap();
    let e = tokio::time::timeout(T, task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(e, PairError::Invalid("declined".into()));
    let s = wait_state(&w.h, &pid, "declined").await;
    assert_eq!(s["reason"], "declined");
    assert!(w.h.devices().await.is_empty());
    // The code is spent: the same device cannot try again on any route.
    let again = pair(&text, "Again", "iPhone", &relay_opts())
        .await
        .unwrap_err();
    assert!(
        matches!(again, PairError::Invalid(_) | PairError::Unreachable(_)),
        "{again:?}"
    );

    // Not answered in time.
    let w = world_with(|c| c.pairing_approval_timeout = Duration::from_secs(1)).await;
    let (pid, text) = w.h.start_pairing("control", None).await;
    wait_relay(&w.h, &pid, "ready").await;
    let (task, _) = device(text, "Phone");
    let e = tokio::time::timeout(T, task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(e, PairError::Invalid("timeout".into()));
    assert_eq!(
        wait_state(&w.h, &pid, "declined").await["reason"],
        "timeout"
    );
    assert!(w.h.devices().await.is_empty());

    // The sheet closes while a claim waits: declined.
    let w = world().await;
    let sock = w.h._dir.path().join("run/hub.sock");
    let sheet = Connection::connect(
        &Invite::local(w.h.hub.store().gateway_id(), &sock),
        &ConnectOptions::default(),
    )
    .await
    .unwrap()
    .0;
    let r = sheet
        .request("pairing.start", json!({"permission": "read"}))
        .await
        .unwrap();
    let pid = r["pairing_id"].as_str().unwrap().to_owned();
    assert_eq!(r["relay"]["url"], json!(w.relay.url()));
    wait_relay(&w.h, &pid, "ready").await;
    let (task, _) = device(r["payload"].as_str().unwrap().to_owned(), "Phone");
    wait_state(&w.h, &pid, "approval").await;
    drop(sheet);
    let e = tokio::time::timeout(T, task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(e, PairError::Invalid("declined".into()));
}

/// Without the code nothing is found; a second device on the same window
/// finds nothing either; the rendezvous closes with the window (cancelled,
/// the sheet gone, expired).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_code_finds_the_rendezvous_once_and_only_while_the_window_is_open() {
    let w = world().await;
    let (pid, text) = w.h.start_pairing("control", None).await;
    let p = PairingPayload::decode(&text).unwrap();
    wait_relay(&w.h, &pid, "ready").await;
    // Another code with this code's ticket: the relay refuses it as it
    // refuses a stranger (no credential), the window stays open.
    let wrong = PairingPayload {
        code: "0000000000000000000000000Z".into(),
        ..p.clone()
    };
    let e = pair(&wrong.encode(), "Guess", "iPhone", &relay_opts())
        .await
        .unwrap_err();
    match &e {
        PairError::Unreachable(m) => {
            assert!(m.starts_with(yahui_client::NOT_REACHABLE), "{m}");
            assert!(m.contains("refused the credential"), "{m}");
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(status(&w.h, &pid).await["state"], "pending");
    assert_eq!(status(&w.h, &pid).await["relay"], "ready");
    // The right device, then a second one with the same code.
    let (first, _) = device(text.clone(), "First");
    wait_state(&w.h, &pid, "approval").await;
    let second = pair(&text, "Second", "iPhone", &relay_opts())
        .await
        .unwrap_err();
    assert!(
        matches!(&second, PairError::Unreachable(m) if m.contains("not on the relay")),
        "{second:?}"
    );
    w.h.call("pairing.approve", json!({"pairing_id": pid, "allow": true}))
        .await
        .unwrap();
    let inv = tokio::time::timeout(T, first)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let devices = w.h.devices().await;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["id"], json!(inv.device_id));

    // Cancelled on the Mac: the rendezvous closes at once.
    let (pid, text) = w.h.start_pairing("control", None).await;
    wait_relay(&w.h, &pid, "ready").await;
    w.h.call("pairing.cancel", json!({"pairing_id": pid}))
        .await
        .unwrap();
    wait_relay(&w.h, &pid, "closed").await;
    let e = pair(&text, "Late", "iPhone", &relay_opts())
        .await
        .unwrap_err();
    assert!(matches!(e, PairError::Unreachable(_)), "{e:?}");

    // Expired: closed, and the relay refuses the ticket after its expiry.
    let (pid, text) = w.h.start_pairing("control", Some(2)).await;
    wait_relay(&w.h, &pid, "ready").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    wait_relay(&w.h, &pid, "closed").await;
    let e = pair(&text, "Late", "iPhone", &relay_opts())
        .await
        .unwrap_err();
    assert!(matches!(e, PairError::Unreachable(_)), "{e:?}");
    assert!(w.h.devices().await.len() == 1);
}

/// A direct pairing needs no approval, even with a relay; it spends the
/// code, so the rendezvous closes. The rendezvous session carries a claim
/// only: a paired device cannot use it as a route.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_pairing_needs_no_approval_and_the_rendezvous_carries_claims_only() {
    let w = world().await;
    w.h.listen(true).await;
    let (pid, text) = w.h.start_pairing("control", None).await;
    wait_relay(&w.h, &pid, "ready").await;
    let waited = Arc::new(AtomicBool::new(false));
    let w2 = waited.clone();
    let inv = pair_observed(&text, "Desk Phone", "iPhone", &relay_opts(), move |_| {
        w2.store(true, Ordering::SeqCst)
    })
    .await
    .unwrap();
    assert!(
        !waited.load(Ordering::SeqCst),
        "no approval for a direct pairing"
    );
    assert_eq!(
        wait_state(&w.h, &pid, "paired").await["device"]["name"],
        "Desk Phone"
    );
    wait_relay(&w.h, &pid, "closed").await;

    // A new window; its rendezvous is dialled and a hello sent instead of
    // a claim: refused, and the device stays as it was.
    let (pid, text) = w.h.start_pairing("control", None).await;
    let p = PairingPayload::decode(&text).unwrap();
    wait_relay(&w.h, &pid, "ready").await;
    let ws = yahui_relay::dial_pairing(
        &p.relay_url,
        &p.code,
        &p.relay_ticket,
        p.expires_at_unix,
        yahui_relay::Batching::default(),
    )
    .await
    .unwrap();
    let key = yahui_client::DeviceKey::from_base64(&inv.device_key).unwrap();
    let mut tls = yahui_client::conn::tls_over(ws, &p.cert_sha256, &key)
        .await
        .unwrap();
    let hello = serde_json::to_vec(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "session.hello",
        "params": {"device_id": inv.device_id}}),
    )
    .unwrap();
    let mut f = (hello.len() as u32).to_be_bytes().to_vec();
    f.extend(hello);
    tls.write_all(&f).await.unwrap();
    let mut h4 = [0u8; 4];
    tls.read_exact(&mut h4).await.unwrap();
    let mut b = vec![0u8; u32::from_be_bytes(h4) as usize];
    tls.read_exact(&mut b).await.unwrap();
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert!(v["error"].to_string().contains("pairing only"), "{v}");
    assert_eq!(status(&w.h, &pid).await["state"], "pending");
}
