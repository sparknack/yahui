//! What a stranger on the network gets from a hub's device port
//! (docs/02-gateway/02.07, threat model "a machine with a public IP"):
//! only private and Tailscale addresses are ever listened on; an
//! unregistered key fails inside the TLS handshake
//! with no application data; nothing identifying is sent before mutual
//! TLS; failures from one address are rate limited, unauthenticated
//! connections are capped, and a handshake has a time limit.

#[path = "support/testhub.rs"]
mod testhub;

use serde_json::json;
use std::net::IpAddr;
use std::time::Duration;
use testhub::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_client::conn::{ConnectError, Connection};
use yahui_client::{pair, DeviceKey};

/// A hub with devices allowed, and one paired device.
async fn hub_with_device(
    tune: impl FnOnce(&mut yahui_hub::HubConfig),
) -> (TestHub, yahui_client::Invite) {
    let h = TestHub::start_with(tune).await;
    h.listen(true).await;
    let (pid, t) = h.start_pairing("control", None).await;
    let inv = pair(&t, "p", "iPhone", &opts()).await.unwrap();
    let _ = h.call("pairing.status", json!({"pairing_id": pid})).await;
    (h, inv)
}

/// Every byte the hub sends on a TLS connection made with `key` after one
/// hello frame (none: refused inside the handshake).
async fn bytes_for(addr: &str, pin: &str, key: &DeviceKey) -> Vec<u8> {
    let Ok(mut tls) = yahui_client::conn::connect_tls(addr, pin, key).await else {
        return Vec::new();
    };
    let hello = json!({"jsonrpc": "2.0", "id": "h", "method": "session.hello",
        "params": {"protocols": {}, "device_id": "x", "client": {"platform": "t", "version": "0"}}});
    let b = serde_json::to_vec(&hello).unwrap();
    let mut f = (b.len() as u32).to_be_bytes().to_vec();
    f.extend(b);
    let _ = tls.write_all(&f).await;
    let mut all = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut all)).await;
    all
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unregistered_key_gets_no_application_data() {
    let (h, inv) = hub_with_device(|_| {}).await;
    let addr = inv.addresses[0].clone();
    let stranger = DeviceKey::generate().unwrap();
    assert!(
        bytes_for(&addr, &inv.cert_sha256, &stranger)
            .await
            .is_empty(),
        "refused inside the handshake"
    );
    let e = Connection::connect(
        &yahui_client::Invite {
            device_key: stranger.to_base64(),
            ..inv.clone()
        },
        &opts(),
    )
    .await
    .err()
    .unwrap();
    assert!(matches!(e, ConnectError::NotAccepted(_)), "{e}");
    // A registered key gets its hello answer.
    let k = DeviceKey::from_base64(&inv.device_key).unwrap();
    assert!(!bytes_for(&addr, &inv.cert_sha256, &k).await.is_empty());
    drop(h);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_identifying_before_mutual_tls() {
    let (h, inv) = hub_with_device(|_| {}).await;
    // The certificate anyone can see names no machine, user or version.
    let cert = std::fs::read_to_string(h.hub.store().cert_path()).unwrap();
    let der = rustls::pki_types::CertificateDer::from(
        rustls::pki_types::pem::PemObject::from_pem_slice(cert.as_bytes())
            .map(|c: rustls::pki_types::CertificateDer| c.to_vec())
            .unwrap(),
    );
    let text = String::from_utf8_lossy(der.as_ref()).to_string();
    for secret in ["Desk Mac", "9.9.9", h.hub.store().gateway_id()] {
        assert!(!text.contains(secret), "the certificate shows {secret}");
    }
    // A revoked device still completes TLS (it is registered) but hears
    // only the refusal: no name, version or ids.
    h.call("devices.revoke", json!({"device_id": inv.device_id}))
        .await
        .unwrap();
    let k = DeviceKey::from_base64(&inv.device_key).unwrap();
    let reply = bytes_for(&inv.addresses[0], &inv.cert_sha256, &k).await;
    let text = String::from_utf8_lossy(&reply);
    assert!(text.contains("device_revoked"), "{text}");
    for secret in [
        "Desk Mac",
        "9.9.9",
        h.hub.store().gateway_id(),
        "machine",
        "version",
    ] {
        assert!(!text.contains(secret), "the refusal shows {secret}: {text}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn public_addresses_are_never_listened_on() {
    let h = TestHub::start().await;
    h.ips
        .lock()
        .unwrap()
        .extend(["203.0.113.9", "2001:db8::9"].map(|s| s.parse::<IpAddr>().unwrap()));
    let st = h.listen(true).await;
    let bound: Vec<String> = serde_json::from_value(st["listening"]["bound"].clone()).unwrap();
    assert!(
        bound.iter().all(|b| b.starts_with("127.0.0.1:")),
        "{bound:?}"
    );
    let addrs: Vec<String> = serde_json::from_value(st["addresses"].clone()).unwrap();
    assert!(
        addrs.iter().all(|a| a.starts_with("127.0.0.1:")),
        "{addrs:?}"
    );
    // There is no way to ask for them: an unknown field changes nothing.
    let st = h
        .call(
            "hub.set_listening",
            json!({"enabled": true, "public": true}),
        )
        .await
        .unwrap();
    let bound: Vec<String> = serde_json::from_value(st["listening"]["bound"].clone()).unwrap();
    assert!(
        bound.iter().all(|b| b.starts_with("127.0.0.1:")),
        "{bound:?}"
    );
    assert!(st["listening"]["error"].is_null(), "{st}");
    // Only public addresses left (the LAN went away): nothing is listened on.
    h.ips.lock().unwrap().retain(|ip| !ip.is_loopback());
    wait_for("listeners closed", || h.hub.bound().is_empty()).await;
    assert!(h.hub.addresses().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failures_from_one_address_are_rate_limited() {
    let (_h, inv) = hub_with_device(|c| c.failures_per_minute = 3).await;
    let stranger = DeviceKey::generate().unwrap();
    for _ in 0..3 {
        assert!(bytes_for(&inv.addresses[0], &inv.cert_sha256, &stranger)
            .await
            .is_empty());
    }
    // Now even the paired device is dropped from this address for a minute.
    let e = Connection::connect(&inv, &opts()).await.err().unwrap();
    assert!(
        !matches!(e, ConnectError::Refused(_)),
        "dropped unread: {e}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unauthenticated_connections_are_capped_and_timed_out() {
    let (_h, inv) = hub_with_device(|c| {
        c.max_unauthenticated = 2;
        c.handshake_timeout = Duration::from_millis(800);
        c.failures_per_minute = 100;
    })
    .await;
    let addr = inv.addresses[0].clone();
    let mut idle1 = tokio::net::TcpStream::connect(&addr).await.unwrap();
    let mut idle2 = tokio::net::TcpStream::connect(&addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        Connection::connect(&inv, &opts()).await.is_err(),
        "no room while two connections sit unauthenticated"
    );
    // The idle ones are cut at the handshake time limit…
    let mut b = [0u8; 1];
    let n = tokio::time::timeout(Duration::from_secs(3), idle1.read(&mut b))
        .await
        .expect("closed by the hub");
    assert!(matches!(n, Ok(0) | Err(_)));
    let _ = tokio::time::timeout(Duration::from_secs(3), idle2.read(&mut b)).await;
    // …and the device gets in.
    let (c, _n) = Connection::connect(&inv, &opts()).await.unwrap();
    assert_eq!(c.hello["device_id"], json!(inv.device_id));
}
