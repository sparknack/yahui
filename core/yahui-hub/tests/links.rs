//! Per-machine protocol versions and link loss / recovery.

mod common;

use common::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use yahui_client::{ConnectOptions, Connection};
use yahui_protocol::version::{ProtocolRanges, VersionRange};
use yahui_protocol::MachineId;

fn too_old(m: &Value) -> Vec<(String, Vec<String>)> {
    m["upgrade_required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            (
                u["protocol"].as_str().unwrap().to_owned(),
                u["too_old"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p.as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn machines_report_per_machine_versions_and_who_must_upgrade() {
    let w = World::new();
    let a = w.source("A").start();
    // A source that only speaks a future catalog version.
    let v = w
        .source_env(
            "V",
            &[("YAHUI_TEST_SOURCE_PROTOCOLS", r#"{"catalog":[2,2]}"#)],
        )
        .start();
    let ha = w.hub("HA", &a, &[&v]).start();
    let inv = ha.device("phone", "read");

    // The library client: V is listed (not offline, no empty catalog) and
    // flagged; A works.
    let cl = client(vec![inv.clone()]);
    wait_machines(&cl, &[a.machine_id(), v.machine_id()]).await;
    let vm = cl.machine(&MachineId::from(v.machine_id())).unwrap();
    let up = vm.upgrade_required();
    assert_eq!(up.len(), 1, "{up:?}");
    assert_eq!(up[0].protocol, "catalog");
    let who: Vec<&str> = up[0].too_old.iter().map(|p| p.as_str()).collect();
    assert_eq!(who, vec!["client", "hub"]);
    assert!(!vm.routes[0].protocols.contains_key("catalog"));
    assert_eq!(vm.routes[0].connection.as_str(), "online");
    let am = cl.machine(&MachineId::from(a.machine_id())).unwrap();
    assert!(am.upgrade_required().is_empty());
    assert_eq!(am.routes[0].protocols.get("catalog"), Some(&1));
    wait_catalog(&cl, &a.machine_id(), "A works", |_| true).await;

    // Raw requests: catalog methods to V are `protocol_unavailable`.
    let (raw, _n) = Connection::connect(&inv, &ConnectOptions::default())
        .await
        .unwrap();
    for (m, p) in [
        ("catalog.get", json!({"machine_id": v.machine_id()})),
        ("catalog.watch", json!({"machine_id": v.machine_id()})),
        (
            "command.get",
            json!({"machine_id": v.machine_id(), "command_id": "c"}),
        ),
    ] {
        let e = raw.request(m, p).await.unwrap_err();
        assert_eq!(e.code().as_deref(), Some("protocol_unavailable"), "{m}");
    }
    raw.request("catalog.get", json!({"machine_id": a.machine_id()}))
        .await
        .unwrap();

    // A client that only speaks an older catalog version is the one too old,
    // for every machine.
    let mut ranges = ProtocolRanges::new();
    ranges.insert("catalog".into(), VersionRange::new(0, 0));
    let (old, _n) = Connection::connect(
        &inv,
        &ConnectOptions {
            ranges,
            ..ConnectOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(old.hello["protocols"], json!({}));
    let r = old.request("machines.watch", json!({})).await.unwrap();
    let by_id: BTreeMap<String, Value> = r["snapshot"]["machines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["id"].as_str().unwrap().to_owned(), m.clone()))
        .collect();
    assert_eq!(
        too_old(&by_id[&a.machine_id()]),
        vec![("catalog".to_owned(), vec!["client".to_owned()])]
    );
    assert_eq!(
        too_old(&by_id[&v.machine_id()]),
        vec![(
            "catalog".to_owned(),
            vec!["client".to_owned(), "hub".to_owned()]
        )]
    );
    let e = old
        .request("catalog.get", json!({"machine_id": a.machine_id()}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("protocol_unavailable"));
}

/// One `machines.watch` snapshot: the entry of machine `id`.
async fn listed(raw: &Connection, id: &str) -> Value {
    let r = raw.request("machines.watch", json!({})).await.unwrap();
    raw.request("watch.close", json!({"watch_id": r["watch_id"]}))
        .await
        .unwrap();
    r["snapshot"]["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} is not listed: {r}"))
}

/// Each machine lists the version line of the gateway its source runs, next
/// to `upgrade_required` when no catalog version is common, and keeps it
/// while its link is down.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn machines_list_the_gateway_version_of_their_source() {
    let w = World::new();
    let a = w.source("A").start();
    let mut v = w
        .source_env(
            "V",
            &[
                ("YAHUI_GATEWAY_TEST_VERSION", "9.9.9 (test)"),
                ("YAHUI_TEST_SOURCE_PROTOCOLS", r#"{"catalog":[2,2]}"#),
            ],
        )
        .start();
    let ha = w.hub("HA", &a, &[&v]).start();
    let inv = ha.device("phone", "read");
    let cl = client(vec![inv.clone()]);
    wait_machines(&cl, &[a.machine_id(), v.machine_id()]).await;
    let (raw, _n) = Connection::connect(&inv, &ConnectOptions::default())
        .await
        .unwrap();
    let flagged = vec![(
        "catalog".to_owned(),
        vec!["client".to_owned(), "hub".to_owned()],
    )];

    let vm = listed(&raw, &v.machine_id()).await;
    assert_eq!(vm["connection"], "online", "{vm}");
    assert_eq!(vm["gateway_version"], "9.9.9 (test)", "{vm}");
    assert_eq!(too_old(&vm), flagged, "{vm}");
    // A's source names the version line of this build.
    let am = listed(&raw, &a.machine_id()).await;
    let own = am["gateway_version"].as_str().unwrap_or_default();
    assert!(!own.is_empty() && own != "9.9.9 (test)", "{am}");

    // V's source stops: V stays listed with the last connection's version.
    v.kill();
    let deadline = std::time::Instant::now() + TIMEOUT;
    let vm = loop {
        let vm = listed(&raw, &v.machine_id()).await;
        if vm["connection"] != "online" {
            break vm;
        }
        assert!(std::time::Instant::now() < deadline, "V stays online: {vm}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    assert!(
        matches!(vm["connection"].as_str(), Some("reconnecting" | "attention")),
        "{vm}"
    );
    assert_eq!(vm["gateway_version"], "9.9.9 (test)", "{vm}");
    assert_eq!(too_old(&vm), flagged, "{vm}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn link_loss_closes_watches_and_recovery_resyncs() {
    let w = World::new();
    let a = w.source("A").start();
    let mut b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let inv = ha.device("phone", "read");
    let cl = client(vec![inv.clone()]);
    let bm = MachineId::from(b.machine_id());
    wait_machines(&cl, &[a.machine_id(), b.machine_id()]).await;
    let before = wait_catalog(&cl, bm.as_str(), "B", |_| true).await;

    // A raw watch to observe the hub's own notifications.
    let (raw, mut notes) = Connection::connect(&inv, &ConnectOptions::default())
        .await
        .unwrap();
    let mw = raw.request("machines.watch", json!({})).await.unwrap();
    let r = raw
        .request("catalog.watch", json!({"machine_id": b.machine_id()}))
        .await
        .unwrap();
    let wid = r["watch_id"].as_str().unwrap().to_owned();
    assert_ne!(
        wid,
        mw["watch_id"].as_str().unwrap(),
        "watch ids are per connection"
    );

    b.kill();
    // The watch is closed with resync_required and the next seq.
    let closed = tokio::time::timeout(TIMEOUT, async {
        loop {
            let n = notes.recv().await.expect("connection open");
            if n["method"] == "watch.event" && n["params"]["watch_id"] == json!(wid) {
                return n;
            }
        }
    })
    .await
    .expect("watch.closed");
    assert_eq!(closed["params"]["type"], "watch.closed");
    assert_eq!(closed["params"]["data"]["reason"], "resync_required");
    assert_eq!(closed["params"]["seq"], "1");
    // Requests to B now fail with the documented error.
    let e = raw
        .request("catalog.get", json!({"machine_id": b.machine_id()}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("runtime_offline"));
    // The machine stays listed, not online, with the bridge's last words.
    let m = cl
        .wait_for(TIMEOUT, |c| {
            c.machine(&bm).filter(|m| {
                !m.reachable
                    && m.routes.len() == 1
                    && matches!(
                        m.routes[0].connection.as_str(),
                        "reconnecting" | "attention"
                    )
            })
        })
        .await
        .expect("B offline but listed");
    assert_eq!(m.label, "B");
    // Reconnect attempts record the bridge's last words.
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        let listed = raw.request("machines.watch", json!({})).await.unwrap();
        raw.request("watch.close", json!({"watch_id": listed["watch_id"]}))
            .await
            .unwrap();
        let bl = listed["snapshot"]["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == json!(b.machine_id()))
            .cloned()
            .expect("B stays listed");
        assert_ne!(bl["connection"], "online");
        let msg = bl["last_error"]["message"].as_str().unwrap_or_default();
        if msg.contains("machine B is down") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "last_error: {bl}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // B comes back: the link recovers and the client resyncs; IDs unchanged.
    b.restart();
    wait_machines(&cl, &[a.machine_id(), b.machine_id()]).await;
    b.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "back"}),
    );
    let after = wait_catalog(&cl, bm.as_str(), "B again", |v| ws_label(&v.state, "back")).await;
    assert_eq!(entity_ids(&after.state), entity_ids(&before.state));
    raw.request("catalog.get", json!({"machine_id": b.machine_id()}))
        .await
        .unwrap();
}
