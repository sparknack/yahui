//! Machine discovery from Herdr's saved endpoints and from herdr-core's
//! `machine.list`, re-read on change, through a running hub.

mod common;

use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use yahui_client::{ConnectOptions, Connection};
use yahui_protocol::MachineId;

/// A stand-in for a local herdr-core: answers `machine.list` (plain mode,
/// one JSON-RPC message per line) with whatever `machines` holds.
fn fake_hc_core(path: std::path::PathBuf, machines: Arc<Mutex<Value>>) {
    let listener = tokio::net::UnixListener::bind(path).unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = listener.accept().await else {
                return;
            };
            let machines = machines.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut lines = BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let reply = if req["method"] == "machine.list" {
                        json!({"jsonrpc": "2.0", "id": req["id"],
                               "result": {"machines": machines.lock().unwrap().clone()}})
                    } else {
                        json!({"jsonrpc": "2.0", "id": req["id"],
                               "error": {"code": -32601, "message": "nope", "data": {"kind": "usage", "hint": ""}}})
                    };
                    let mut b = serde_json::to_vec(&reply).unwrap();
                    b.push(b'\n');
                    if w.write_all(&b).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
}

async fn next_list(
    notes: &mut tokio::sync::mpsc::UnboundedReceiver<Value>,
    wid: &Value,
) -> Vec<Value> {
    loop {
        let n = tokio::time::timeout(TIMEOUT, notes.recv())
            .await
            .expect("machines.changed")
            .unwrap();
        if &n["params"]["watch_id"] == wid {
            assert_eq!(n["params"]["type"], "machines.changed");
            return n["params"]["data"]["machines"].as_array().unwrap().clone();
        }
    }
}

fn shq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn herdr_endpoints_and_hc_machines_are_discovered_and_reread() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let d = w.source("D").start();

    // Herdr's catalog file, in Herdr's own format.
    let endpoints = w.root().join("herdr-state/client/endpoints.json");
    std::fs::create_dir_all(endpoints.parent().unwrap()).unwrap();
    let write_endpoints = |label: &str, enabled: bool| {
        let v = json!({"version": 1, "selected_profile": null, "ssh": [
            {"id": "p1", "label": label, "target": "bhost", "session": "default", "enabled": enabled},
            {"id": "p2", "label": "disabled", "target": "nohost", "session": "x", "enabled": false}
        ]});
        let tmp = endpoints.with_extension("tmp");
        std::fs::write(&tmp, v.to_string()).unwrap();
        std::fs::rename(&tmp, &endpoints).unwrap();
    };
    write_endpoints("B-herdr", true);

    // herdr-core's machine list.
    let hc_sock = w.root().join("hc.sock");
    let hc_machines = Arc::new(Mutex::new(json!([
        {"name": "D-hc", "target": "dhost", "id": "core-d", "host": "d", "version": "0.1", "state": "connected"}
    ])));
    fake_hc_core(hc_sock.clone(), hc_machines.clone());

    // The "ssh" of this test: dispatch on the target to the local bridges.
    let script = format!(
        "case \"$1\" in bhost) exec sh -c {};; dhost) exec sh -c {};; *) echo \"no route to $1\" >&2; exit 1;; esac",
        shq(&b.bridge()[2]),
        shq(&d.bridge()[2])
    );
    let template = json!(["sh", "-c", script, "ssh", "{target}"]).to_string();
    let mut ha = w.hub("HA", &a, &[]);
    ha.herdr = endpoints.to_str().unwrap().to_owned();
    ha.hc = hc_sock.to_str().unwrap().to_owned();
    let ha = ha.arg("--ssh-template").arg(&template).start();
    let inv = ha.device("phone", "read");

    let cl = client(vec![inv.clone()]);
    wait_machines(&cl, &[a.machine_id(), b.machine_id(), d.machine_id()]).await;
    let labels: Vec<String> = cl.machines().iter().map(|m| m.label.clone()).collect();
    let (raw, mut notes) = Connection::connect(&inv, &ConnectOptions::default())
        .await
        .unwrap();
    let r = raw.request("machines.watch", json!({})).await.unwrap();
    let listed: Vec<(String, i64, String)> = r["snapshot"]["machines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["label"].as_str().unwrap().to_owned(),
                m["order"].as_i64().unwrap(),
                m["transport"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        vec![
            ("A".to_owned(), 0, "local".to_owned()),
            ("B-herdr".to_owned(), 1, "ssh".to_owned()),
            ("D-hc".to_owned(), 2, "ssh".to_owned()),
        ],
        "local first, then Herdr's endpoints, then herdr-core's machines ({labels:?})"
    );
    let wid = r["watch_id"].clone();
    // Re-read on change: a renamed profile, then a disabled one.
    write_endpoints("B-renamed", true);
    loop {
        let l = next_list(&mut notes, &wid).await;
        if l.iter().any(|m| m["label"] == "B-renamed") {
            break;
        }
    }
    write_endpoints("B-renamed", false);
    loop {
        let l = next_list(&mut notes, &wid).await;
        if !l.iter().any(|m| m["id"] == json!(b.machine_id())) {
            assert_eq!(l.len(), 2);
            break;
        }
    }
    // The client keeps B listed as unreachable.
    let bm = MachineId::from(b.machine_id());
    cl.wait_for(TIMEOUT, |c| c.machine(&bm).filter(|m| !m.reachable))
        .await
        .expect("B unreachable but listed");
    // Forgotten by the user (the Mac app's Remove…): it leaves the list.
    cl.forget_machine(&bm);
    cl.wait_for(TIMEOUT, |c| c.machine(&bm).is_none().then_some(()))
        .await
        .expect("B forgotten");
    // A forgotten machine its hub still lists stays until it is unlisted.
    let dm = MachineId::from(d.machine_id());
    cl.forget_machine(&dm);
    assert!(cl.machine(&dm).is_some(), "D is still listed by its hub");

    // herdr-core forgets D.
    *hc_machines.lock().unwrap() = json!([]);
    loop {
        let l = next_list(&mut notes, &wid).await;
        if l.len() == 1 {
            assert_eq!(l[0]["id"], json!(a.machine_id()));
            break;
        }
    }
    // ...and leaves the client's list once the hub stops listing it.
    cl.wait_for(TIMEOUT, |c| c.machine(&dm).is_none().then_some(()))
        .await
        .expect("D forgotten once unlisted");
}
