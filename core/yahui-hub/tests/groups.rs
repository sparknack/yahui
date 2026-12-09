//! Workspace Groups through two hubs on one source
//! (docs/01-overview/01.08-workspace-groups.md "Sync"): the store is the
//! source; the hubs only route `groups.*` by `machine_id` and check the
//! device's permission. A write through hub A reaches a watcher on hub B;
//! a read device on hub B watches but is refused writes by its hub; the
//! store outlives a source restart with its epoch.
//!
//! Real: source (fake backend), two hubs, raw client connections.

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use yahui_client::{ConnectOptions, Connection};

const G1: &str = "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e";
const ANSWER: Duration = Duration::from_secs(15);

async fn call(c: &Connection, method: &str, params: Value) -> Result<Value, String> {
    match tokio::time::timeout(ANSWER, c.request(method, params)).await {
        Err(_) => panic!("{method}: no answer in {ANSWER:?}"),
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(e.code().unwrap_or_else(|| e.to_string())),
    }
}

/// The next `watch.event` of `watch_id` (other notifications are skipped).
async fn event(rx: &mut UnboundedReceiver<Value>, watch_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + ANSWER;
    loop {
        let n = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("no event for {watch_id}"))
            .expect("the connection closed");
        if n["method"] == "watch.event" && n["params"]["watch_id"] == watch_id {
            return n["params"].clone();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_through_one_hub_reaches_a_watcher_on_the_other() {
    let w = World::new();
    let mut a = w.source("A").start();
    let ha = w.hub("MacA", &a, &[]).start();
    let hb = w.hub("MacB", &a, &[]).start();
    let m = a.machine_id();
    wait_hub_online(&ha, &[m.clone()]).await;
    wait_hub_online(&hb, &[m.clone()]).await;

    let (ca, _na) = Connection::connect(&ha.device("mac-a", "control"), &ConnectOptions::default())
        .await
        .unwrap();
    let (cb, mut nb) = Connection::connect(&hb.device("mac-b", "control"), &ConnectOptions::default())
        .await
        .unwrap();
    let (rb, mut nr) = Connection::connect(&hb.device("phone", "read"), &ConnectOptions::default())
        .await
        .unwrap();

    // Capabilities by permission.
    let groups_caps = |c: &Connection| {
        c.hello_capabilities()
            .into_iter()
            .filter(|x| x.starts_with("groups."))
            .collect::<Vec<_>>()
    };
    assert_eq!(groups_caps(&rb), ["groups.watch"]);
    assert_eq!(groups_caps(&ca).len(), 6, "{:?}", groups_caps(&ca));

    // Both devices on hub B watch the store; it is empty.
    let wb = call(&cb, "groups.watch", json!({"machine_id": m})).await.unwrap();
    assert_eq!(wb["revision"], "0", "{wb}");
    assert_eq!(wb["groups"], json!([]));
    let epoch = wb["cache_epoch"].as_str().unwrap().to_owned();
    let wb_id = wb["watch_id"].as_str().unwrap().to_owned();
    let wr = call(&rb, "groups.watch", json!({"machine_id": m})).await.unwrap();
    let wr_id = wr["watch_id"].as_str().unwrap().to_owned();
    assert_eq!(wr["cache_epoch"], epoch.as_str());

    // A write through hub A.
    let r = call(
        &ca,
        "groups.create",
        json!({"machine_id": m, "group_id": G1, "name": "Release",
               "members": [{"machine_id": m, "workspace_id": "ws_1"}]}),
    )
    .await
    .unwrap();
    assert_eq!(r, json!({"revision": "1"}));
    for (rx, id) in [(&mut nb, &wb_id), (&mut nr, &wr_id)] {
        let ev = event(rx, id).await;
        assert_eq!(ev["type"], "groups.changed", "{ev}");
        assert_eq!(ev["cache_epoch"], epoch.as_str());
        assert_eq!(ev["data"]["revision"], "1");
        assert_eq!(ev["data"]["groups"][0]["name"], "Release");
    }

    // The read device on hub B: refused by its hub, nothing changes.
    let e = call(
        &rb,
        "groups.rename",
        json!({"machine_id": m, "group_id": G1, "name": "Other"}),
    )
    .await
    .unwrap_err();
    assert_eq!(e, "forbidden");
    // A control device on hub B changes it; the read device sees the
    // change that follows revision 1 (the refused rename made none).
    let r = call(
        &cb,
        "groups.add_member",
        json!({"machine_id": m, "group_id": G1, "member": {"machine_id": "m_other", "workspace_id": "ws_9"}}),
    )
    .await
    .unwrap();
    assert_eq!(r["revision"], "2");
    for (rx, id) in [(&mut nb, &wb_id), (&mut nr, &wr_id)] {
        let ev = event(rx, id).await;
        assert_eq!(ev["type"], "groups.changed", "{ev}");
        assert_eq!(ev["data"]["revision"], "2", "the rename was never applied");
        assert_eq!(ev["data"]["groups"][0]["name"], "Release");
        assert_eq!(ev["data"]["groups"][0]["members"].as_array().unwrap().len(), 2);
    }

    // The source restarts: watches end with resync_required; a new watch
    // finds the store as it was, under the same epoch.
    a.kill();
    a.restart();
    let ev = event(&mut nb, &wb_id).await;
    assert_eq!(ev["type"], "watch.closed", "{ev}");
    assert_eq!(ev["data"]["reason"], "resync_required");
    let deadline = tokio::time::Instant::now() + ANSWER;
    let again = loop {
        match call(&cb, "groups.watch", json!({"machine_id": m})).await {
            Ok(v) => break v,
            Err(code) if tokio::time::Instant::now() < deadline => {
                assert!(
                    code == "runtime_offline" || code == "protocol_unavailable",
                    "{code}"
                );
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(code) => panic!("no watch after the restart: {code}"),
        }
    };
    assert_eq!(again["cache_epoch"], epoch.as_str());
    assert_eq!(again["revision"], "2");
    assert_eq!(again["groups"][0]["id"], G1);
}
