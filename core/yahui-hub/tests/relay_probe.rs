//! A relayed device tries the hub's direct addresses again now and then
//! (step 3, docs/02-gateway/02.08-relay.md). A direct address that takes
//! the connection and never answers holds such a try for the whole connect
//! timeout; the hub's notifications meanwhile (here a catalog change) reach
//! the device at once, not after the try.

mod common;
#[path = "support/testhub.rs"]
mod testhub;

use common::*;
use serde_json::json;
use std::time::{Duration, Instant};
use yahui_protocol::MachineId;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_catalog_change_does_not_wait_for_a_try_of_the_direct_addresses() {
    use yahui_relay::server::TestRelay;
    let w = World::new();
    let src = w.source("R").start();
    let token = yahui_relay::new_token();
    let relay = TestRelay::start(
        "127.0.0.1:0".parse().unwrap(),
        vec![yahui_relay::token_sha256(&token)],
    )
    .await
    .unwrap();
    let bridge = src.bridge();
    let label = src.name.clone();
    let h = testhub::TestHub::start_with(move |cfg| {
        cfg.providers = vec![std::sync::Arc::new(yahui_hub::discovery::LocalProvider {
            label,
            herdr_name: None,
            bridge,
        })];
        cfg.poll_interval = Duration::from_millis(200);
    })
    .await;
    h.listen(true).await;
    let rid = yahui_relay::new_relay_id();
    h.call(
        "hub.set_relay",
        json!({"url": relay.url(), "token": token, "relay_id": rid}),
    )
    .await
    .unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while h.call("hub.status", json!({})).await.unwrap()["relay"]["state"] != "connected" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (_, t) = h.start_pairing("control", None).await;
    let inv = yahui_client::pair(&t, "Phone", "iPhone", &testhub::opts())
        .await
        .unwrap();
    // The hub announces no address of its own (its hello would replace the device's list).
    h.listen(false).await;

    // The only direct address takes connections and never answers.
    let hole = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hole_addr = hole.local_addr().unwrap().to_string();
    let (accepted, mut tries) = tokio::sync::mpsc::unbounded_channel();
    let holder = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = hole.accept().await {
            held.push(s);
            let _ = accepted.send(());
        }
    });
    let mut o = fast_options();
    o.connect.relay_delay = Duration::from_millis(50);
    // A try of the direct address lasts this long; the next starts after it.
    o.connect.timeout = Duration::from_secs(6);
    o.connect.direct_probe = Duration::from_millis(100);
    let cl = yahui_client::Client::start(
        vec![yahui_client::Invite {
            addresses: vec![hole_addr],
            ..inv
        }],
        o,
    );
    let m = src.machine_id();
    wait_machines(&cl, std::slice::from_ref(&m)).await;
    assert!(cl.hub_connection(0).unwrap().is_relayed());
    wait_catalog(&cl, &m, "the first catalog", |_| true).await;

    // The next try (the one under way ends first) holds the address for six seconds from now.
    while tries.try_recv().is_ok() {}
    tokio::time::timeout(Duration::from_secs(10), tries.recv())
        .await
        .expect("a try of the direct address while relayed")
        .unwrap();

    let folder = std::fs::canonicalize(w.root()).unwrap().join("during-try");
    std::fs::create_dir_all(&folder).unwrap();
    let began = Instant::now();
    src.apply(
        "workspace.create",
        json!({"folder": folder.to_str().unwrap()}),
    );
    let id = MachineId::from(m.as_str());
    let seen = cl
        .wait_for(Duration::from_secs(3), |c| {
            c.catalog(&id)
                .filter(|v| !v.stale && ws_label(&v.state, "during-try"))
                .map(|_| ())
        })
        .await;
    assert!(
        seen.is_some(),
        "the catalog change waited for the try: not there after {:?}",
        began.elapsed()
    );
    assert!(cl.hub_connection(0).unwrap().is_relayed());
    cl.shutdown();
    holder.abort();
}
