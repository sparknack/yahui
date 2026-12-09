//! Several clients on one hub, slow clients, device revocation, bad
//! credentials and hub restarts.

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use yahui_client::{ConnectError, ConnectOptions, Connection, Event};
use yahui_protocol::frame::encode_frame;
use yahui_protocol::MachineId;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_clients_get_patches_and_a_client_that_does_not_read_is_dropped() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w
        .hub("HA", &a, &[])
        .arg("--client-queue-bytes")
        .arg("1048576")
        .start();
    let am = MachineId::from(a.machine_id());
    let x = client(vec![ha.device("x", "read")]);
    let z = client(vec![ha.device("z", "read")]);
    wait_machines(&x, &[a.machine_id()]).await;
    wait_machines(&z, &[a.machine_id()]).await;
    wait_catalog(&x, am.as_str(), "x snapshot", |_| true).await;
    wait_catalog(&z, am.as_str(), "z snapshot", |_| true).await;
    let mut x_events = x.subscribe();

    // Both get a small change as a patch.
    a.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "both"}),
    );
    wait_catalog(&x, am.as_str(), "x sees it", |v| ws_label(&v.state, "both")).await;
    wait_catalog(&z, am.as_str(), "z sees it", |v| ws_label(&v.state, "both")).await;

    // A third client watches the catalog and then stops reading. Its
    // frames go uncompressed: the labels below would compress to almost
    // nothing and never fill a socket.
    let slow_invite = ha.device("slow", "read");
    let (slow, _notes) = Connection::connect(
        &slow_invite,
        &ConnectOptions {
            recv_buffer: Some(4096),
            compression: false,
            ..ConnectOptions::default()
        },
    )
    .await
    .unwrap();
    slow.request("catalog.watch", json!({"machine_id": am}))
        .await
        .unwrap();
    slow.pause_reading(true);

    // Large changes until the hub gives up on the slow client: its 1 MiB
    // queue plus whatever the kernel buffers (bounded by 200 x 192 KiB).
    let big = "x".repeat(192 * 1024);
    let overflowed = |ha: &HubProc| {
        std::fs::read_to_string(ha.dir.join("hub.log"))
            .unwrap()
            .lines()
            .any(|l| l.contains("outbound queue overflow") && l.contains(&slow_invite.device_id))
    };
    let mut last = String::new();
    for i in 0..200 {
        last = format!("{i}-{big}");
        a.apply(
            "workspace.rename",
            json!({"workspace_id": "ws-2", "label": last}),
        );
        wait_catalog(&x, am.as_str(), "x keeps up", |v| ws_label(&v.state, &last)).await;
        if overflowed(&ha) {
            break;
        }
    }
    assert!(overflowed(&ha), "the slow client must be dropped");
    wait_catalog(&z, am.as_str(), "z keeps up", |v| ws_label(&v.state, &last)).await;
    // The fast clients never had to resync.
    while let Ok(ev) = x_events.try_recv() {
        if let Event::CatalogResync { reason, .. } = ev {
            panic!("fast client resynced: {reason}");
        }
    }
    // The slow one was disconnected: once it reads again it finds the end.
    slow.pause_reading(false);
    let closed = tokio::time::timeout(TIMEOUT, slow.closed()).await;
    assert!(
        closed.is_ok(),
        "the hub must disconnect a client that does not read"
    );
    // Only the slow client was dropped.
    let log = std::fs::read_to_string(ha.dir.join("hub.log")).unwrap();
    assert_eq!(
        log.matches("outbound queue overflow").count(),
        1,
        "only one client dropped"
    );
    // x and z are still connected and current.
    a.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "after"}),
    );
    wait_catalog(&x, am.as_str(), "x after", |v| ws_label(&v.state, "after")).await;
    wait_catalog(&z, am.as_str(), "z after", |v| ws_label(&v.state, "after")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revocation_wrong_key_wrong_fingerprint_and_requests_before_hello() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let i1 = ha.device("one", "control");
    let i2 = ha.device("two", "read");
    let opts = ConnectOptions::default();
    let (c1, _n1) = Connection::connect(&i1, &opts).await.unwrap();
    let (c2, _n2) = Connection::connect(&i2, &opts).await.unwrap();
    assert_eq!(c1.hello["gateway_id"], json!(i1.gateway_id));
    c1.request("machines.watch", json!({})).await.unwrap();

    ha.revoke(&i1.device_id);
    tokio::time::timeout(Duration::from_secs(5), c1.closed())
        .await
        .expect("a revoked device is disconnected at once");
    match Connection::connect(&i1, &opts).await {
        Err(e @ ConnectError::Refused(_)) => {
            assert_eq!(e.api().unwrap().code.as_str(), "device_revoked")
        }
        Err(e) => panic!("a revoked key must be refused, got {e}"),
        Ok(_) => panic!("a revoked key must be refused"),
    }
    // The other device is unaffected.
    assert!(!c2.is_closed());
    c2.request("machines.watch", json!({})).await.unwrap();
    let devices = ha.devices();
    let revoked: Vec<bool> = devices
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["revoked"].as_bool().unwrap())
        .collect();
    assert_eq!(revoked, vec![true, false]);

    // A key the hub never saw, claiming the other device's id.
    let mut bad = i2.clone();
    bad.device_key = yahui_client::DeviceKey::generate().unwrap().to_base64();
    match Connection::connect(&bad, &opts).await {
        // Refused inside the TLS handshake: no application data.
        Err(ConnectError::NotAccepted(_)) => {}
        other => panic!("an unknown key must be refused: {:?}", other.err()),
    }
    // Wrong certificate fingerprint: the TLS handshake fails, nothing is sent.
    let mut bad = i2.clone();
    bad.cert_sha256 = "ab".repeat(32);
    match Connection::connect(&bad, &opts).await {
        Err(e @ ConnectError::Tls(_)) => assert!(e.is_identity_mismatch(), "{e}"),
        other => panic!("wrong fingerprint must fail TLS: {:?}", other.err()),
    }

    // Anything before a successful hello is refused and the connection closed.
    let k2 = yahui_client::DeviceKey::from_base64(&i2.device_key).unwrap();
    let mut tls = yahui_client::conn::connect_tls(&ha.addr(), &i2.cert_sha256, &k2)
        .await
        .unwrap();
    let req = json!({"jsonrpc": "2.0", "id": "1", "method": "catalog.get",
                     "params": {"machine_id": a.machine_id()}});
    tls.write_all(&encode_frame(&serde_json::to_vec(&req).unwrap()).unwrap())
        .await
        .unwrap();
    let mut all = Vec::new();
    tokio::time::timeout(TIMEOUT, tls.read_to_end(&mut all))
        .await
        .unwrap()
        .ok();
    let reply: Value = serde_json::from_slice(&all[4..]).unwrap();
    assert_eq!(reply["id"], "1");
    assert_eq!(reply["error"]["data"]["code"], "unauthorized");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hub_restart_keeps_identity_certificate_and_devices() {
    let w = World::new();
    let a = w.source("A").start();
    let mut ha = w.hub("HA", &a, &[]).start();
    let inv = ha.device("phone", "read");
    let info = ha.info();
    let cl = client(vec![inv.clone()]);
    wait_machines(&cl, &[a.machine_id()]).await;

    let status = ha.terminate();
    assert!(status.success(), "graceful shutdown: {status}");
    cl.wait_for(TIMEOUT, |c| c.hub_connection(0).is_none().then_some(()))
        .await
        .expect("client notices");
    ha.spawn();
    assert_eq!(ha.info()["gateway_id"], info["gateway_id"]);
    assert_eq!(ha.info()["cert_sha256"], info["cert_sha256"]);
    assert_eq!(info["cert_sha256"], json!(inv.cert_sha256));
    // The same invite works again (same id, same pinned certificate, same token).
    wait_machines(&cl, &[a.machine_id()]).await;
    wait_catalog(&cl, &a.machine_id(), "after restart", |_| true).await;
    assert_eq!(ha.devices().as_array().unwrap().len(), 1);
}

/// A device that offers compressed frames gets them: the catalog crosses
/// the wire in fewer bytes than its JSON. An older client that does not
/// offer them gets every frame as it is (protocol/README.md "Compressed
/// frames").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devices_get_compressed_frames_and_older_clients_do_not() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let inv = ha.device("phone", "read");
    let cl = client(vec![inv.clone()]);
    wait_machines(&cl, &[a.machine_id()]).await;
    for (offer, agreed) in [(true, Some("deflate")), (false, None)] {
        let (conn, _notes) = Connection::connect(
            &inv,
            &ConnectOptions {
                compression: offer,
                ..ConnectOptions::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(conn.hello["compression"].as_str(), agreed, "{}", conn.hello);
        let (rx0, _) = conn.wire();
        let r = conn
            .request("catalog.get", json!({"machine_id": a.machine_id()}))
            .await
            .unwrap();
        let (rx1, _) = conn.wire();
        let json_len = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": "r1", "result": r}))
            .unwrap()
            .len();
        assert!(json_len > 1024, "a catalog of {json_len} bytes");
        let on_wire = (rx1 - rx0) as usize;
        if offer {
            assert!(
                on_wire * 10 < json_len * 8,
                "{json_len} bytes of JSON, {on_wire} on the wire"
            );
        } else {
            assert!(
                on_wire > json_len,
                "{json_len} bytes of JSON, {on_wire} on the wire"
            );
        }
    }
}
