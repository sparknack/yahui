//! Recent across devices (docs/02-gateway/02.05-catalog.md, Recent): the
//! time a workspace was last shown belongs to its machine. Device A shows a
//! workspace through hub A; device B, a read device on hub B, gets the time
//! in its catalog and B's Recent lists the workspace. The hubs only route
//! `workspace.shown` by `machine_id`.
//!
//! Real: source (fake backend), two hubs, two client libraries.

mod common;

use common::*;
use std::time::{SystemTime, UNIX_EPOCH};
use yahui_client::recent::Shown;
use yahui_protocol::MachineId;

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn listed(r: &[Shown]) -> Vec<String> {
    r.iter().map(|s| format!("{}/{}", s.machine_id, s.workspace_id)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_workspace_shown_on_one_device_is_recent_on_another() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("MacA", &a, &[]).start();
    let hb = w.hub("MacB", &a, &[]).start();
    let m = a.machine_id();
    let mid = MachineId::from(m.as_str());
    wait_hub_online(&ha, &[m.clone()]).await;
    wait_hub_online(&hb, &[m.clone()]).await;
    let da = client(vec![ha.device("mac", "read")]);
    let db = client(vec![hb.device("phone", "read")]);
    wait_machines(&da, &[m.clone()]).await;
    wait_machines(&db, &[m.clone()]).await;

    let v = wait_catalog(&da, &m, "a workspace on A", |v| v.state.workspaces().next().is_some()).await;
    let ws = v.state.workspaces().next().unwrap().clone();
    let rt = v.state.runtime(ws.runtime_id.as_str()).unwrap();
    assert!(rt.capabilities.iter().any(|c| c == "workspace.shown"), "{:?}", rt.capabilities);
    assert!(ws.shown_at.is_none(), "never shown yet");
    let key = format!("{m}/{}", ws.id);
    wait_catalog(&db, &m, "the workspace on B", |v| v.state.workspace(ws.id.as_str()).is_some()).await;
    assert!(db.recent(&[], now_ms()).is_empty(), "nothing shown on any device yet");

    // Device A shows it: one send; again within the minute, none.
    let before = now_ms();
    assert!(da.workspace_shown(&mid, &ws.id).await.unwrap(), "sent and answered");
    assert!(!da.workspace_shown(&mid, &ws.id).await.unwrap(), "not again within the minute");

    // Device B's catalog gets the time through the other hub.
    let v = wait_catalog(&db, &m, "shown_at on B", |v| {
        v.state.workspace(ws.id.as_str()).is_some_and(|w| w.shown_at.is_some())
    })
    .await;
    let at = v.state.workspace(ws.id.as_str()).unwrap().shown_at.clone().unwrap();
    // B's Recent lists it with the machine's time; B never showed it.
    let r = db.recent(&[], now_ms());
    assert_eq!(listed(&r), [key.clone()]);
    assert!(r[0].at_ms >= before - 5_000 && r[0].at_ms <= now_ms() + 5_000, "{at}");
    // B's own later visit is the later of the two; a day later neither counts.
    let mine = Shown { machine_id: mid.clone(), workspace_id: ws.id.clone(), at_ms: r[0].at_ms + 1_000 };
    assert_eq!(db.recent(&[mine.clone()], now_ms())[0].at_ms, mine.at_ms);
    assert!(db.recent(&[mine], r[0].at_ms + 2_000 + yahui_client::recent::WINDOW_MS).is_empty());
    // A, which sent it, lists it as well.
    let v = wait_catalog(&da, &m, "shown_at on A", |v| {
        v.state.workspace(ws.id.as_str()).is_some_and(|w| w.shown_at.is_some())
    })
    .await;
    assert_eq!(v.state.workspace(ws.id.as_str()).unwrap().shown_at.as_deref(), Some(at.as_str()));
    assert_eq!(listed(&da.recent(&[], now_ms())), [key]);
    da.shutdown();
    db.shutdown();
}
