//! Visibility across hubs (ABCDE), catalog equality through the hub,
//! patches, commands and device permissions.

mod common;

use common::*;
use serde_json::json;
use std::time::Duration;
use yahui_client::{ConnectOptions, Connection, SubmitError};
use yahui_protocol::command::{ManagementCommand, TabRename};
use yahui_protocol::MachineId;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn abcde_union_and_single_hub_visibility() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let e = w.source("E").start();
    let ha = w.hub("HA", &a, &[&b, &d]).start();
    let hc = w.hub("HC", &c, &[&d, &e]).start();
    let ia = ha.device("phone", "control");
    let ic = hc.device("phone", "control");
    wait_hub_online(&ha, &[a.machine_id(), b.machine_id(), d.machine_id()]).await;

    // Paired with both hubs: all five machines, D once with two routes.
    let both = client(vec![ia.clone(), ic.clone()]);
    let all: Vec<String> = [&a, &b, &c, &d, &e]
        .iter()
        .map(|s| s.machine_id())
        .collect();
    wait_machines(&both, &all).await;
    let dmid = MachineId::from(d.machine_id());
    both.wait_for(TIMEOUT, |c| {
        c.machine(&dmid)
            .filter(|m| m.routes.iter().filter(|r| r.hub_online).count() == 2)
    })
    .await
    .expect("D is listed by both hubs");
    let ms = both.machines();
    assert_eq!(ms.len(), 5);
    let dm = ms.iter().find(|m| m.id.as_str() == d.machine_id()).unwrap();
    let hubs: Vec<usize> = dm.routes.iter().map(|r| r.hub).collect();
    assert_eq!(hubs, vec![0, 1], "D is reachable through both hubs");
    assert_eq!(dm.routes[0].gateway_id, ia.gateway_id);
    assert_eq!(dm.routes[1].gateway_id, ic.gateway_id);
    assert_eq!(
        dm.selected_hub,
        Some(0),
        "the first hub in order is preferred"
    );
    for (s, label) in [(&a, "A"), (&b, "B"), (&c, "C"), (&d, "D"), (&e, "E")] {
        let m = ms.iter().find(|m| m.id.as_str() == s.machine_id()).unwrap();
        assert_eq!(m.label, label);
        assert!(m.upgrade_required().is_empty());
    }
    for (s, n) in [(&a, 1), (&b, 1), (&c, 1), (&e, 1)] {
        let m = ms.iter().find(|m| m.id.as_str() == s.machine_id()).unwrap();
        assert_eq!(m.routes.len(), n, "{} has one route", m.label);
    }

    // Paired with HA only: A, B, D.
    let only_a = client(vec![ia]);
    wait_machines(&only_a, &[a.machine_id(), b.machine_id(), d.machine_id()]).await;
    assert_eq!(
        only_a.machines()[0].id.as_str(),
        a.machine_id(),
        "the hub's own machine first"
    );

    // Same machine, same entity IDs through either hub.
    let via_a = wait_catalog(&only_a, &d.machine_id(), "D via HA", |_| true).await;
    let only_c = client(vec![ic]);
    let via_c = wait_catalog(&only_c, &d.machine_id(), "D via HC", |_| true).await;
    assert_eq!(via_a.state.to_snapshot(), via_c.state.to_snapshot());
    drop((both, only_a, only_c, ha, hc));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn catalog_through_the_hub_equals_the_source_and_patches_arrive() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let c = client(vec![ha.device("laptop", "read")]);
    wait_machines(&c, &[a.machine_id(), b.machine_id()]).await;

    let direct = b.catalog();
    let v = wait_catalog(&c, &b.machine_id(), "first snapshot", |_| true).await;
    assert_eq!(v.state.revision(), direct.revision(), "same revision");
    assert_eq!(
        v.state.to_snapshot(),
        direct.to_snapshot(),
        "same content and IDs"
    );

    // A change in B's world reaches the client as a patch.
    let mut events = c.subscribe();
    b.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "Renamed"}),
    );
    let v = wait_catalog(&c, &b.machine_id(), "renamed workspace", |v| {
        ws_label(&v.state, "Renamed")
    })
    .await;
    // The event that carried it (published right after the state).
    tokio::time::timeout(TIMEOUT, async {
        loop {
            match events.recv().await.expect("event stream") {
                yahui_client::Event::CatalogPatched { machine, .. }
                    if machine.as_str() == b.machine_id() =>
                {
                    return;
                }
                yahui_client::Event::CatalogReset { machine, .. }
                    if machine.as_str() == b.machine_id() =>
                {
                    panic!("the change must arrive as a patch, not a new snapshot")
                }
                _ => {}
            }
        }
    })
    .await
    .expect("a CatalogPatched event");
    let direct = b.catalog();
    assert_eq!(v.state.to_snapshot(), direct.to_snapshot());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sources_home_reaches_the_client_through_the_hub() {
    let w = World::new();
    // A runs with HOME set (the harness's `<dir>/home`); B without a usable
    // HOME, so it falls back to the passwd entry of the user running the test.
    let a = w.source("A").start();
    let b = w.source_env("B", &[("HOME", "")]).start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let c = client(vec![ha.device("laptop", "read")]);
    wait_machines(&c, &[a.machine_id(), b.machine_id()]).await;

    let a_home = a.dir.join("home").to_str().unwrap().to_owned();
    let v = wait_catalog(&c, &a.machine_id(), "A's snapshot", |_| true).await;
    assert_eq!(v.state.home(), Some(a_home.as_str()), "HOME of A's source");
    assert_eq!(a.catalog().home(), Some(a_home.as_str()), "as A says it");

    let v = wait_catalog(&c, &b.machine_id(), "B's snapshot", |_| true).await;
    let b_home = v.state.home().expect("B reports its passwd home").to_owned();
    assert!(b_home.starts_with('/') && b_home != a_home, "{b_home}");
    assert_eq!(b.catalog().home(), Some(b_home.as_str()), "unchanged by the hub");

    // A patch does not lose it.
    a.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "Renamed"}),
    );
    let v = wait_catalog(&c, &a.machine_id(), "renamed workspace", |v| {
        ws_label(&v.state, "Renamed")
    })
    .await;
    assert_eq!(v.state.home(), Some(a_home.as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commands_through_the_hub_and_device_permissions() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let ha = w.hub("HA", &a, &[&b]).start();
    let control = client(vec![ha.device("desk", "control")]);
    let read_invite = ha.device("viewer", "read");
    let reader = client(vec![read_invite.clone()]);
    let mid = MachineId::from(b.machine_id());
    wait_machines(&control, &[a.machine_id(), b.machine_id()]).await;
    wait_machines(&reader, &[a.machine_id(), b.machine_id()]).await;

    let v = wait_catalog(&control, mid.as_str(), "snapshot", |_| true).await;
    let rt = v
        .state
        .runtimes()
        .find(|r| r.session_name == "main")
        .unwrap()
        .clone();
    let tab = tab_of(&v.state, &rt);
    let cmd = || {
        ManagementCommand::TabRename(TabRename {
            tab_id: tab.id.clone(),
            label: "through-the-hub".into(),
        })
    };

    // read: refused with `forbidden`, nothing executed.
    match reader
        .submit(&mid, &rt.id, cmd(), Duration::from_secs(10))
        .await
    {
        Err(SubmitError::Refused(e)) => assert_eq!(e.code().as_deref(), Some("forbidden")),
        other => panic!("read device must be refused, got {other:?}"),
    }
    let (raw, _notes) = Connection::connect(&read_invite, &ConnectOptions::default())
        .await
        .unwrap();
    let e = raw
        .request(
            "command.submit",
            json!({"machine_id": mid, "command_id": "cmd_read_1", "kind": "tab.rename",
                   "target": {"runtime_id": rt.id}, "preconditions": {"runtime_epoch": rt.epoch},
                   "input": {"tab_id": tab.id, "label": "x"}}),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("forbidden"));
    // Reads are fine for a read device.
    raw.request("catalog.get", json!({"machine_id": mid}))
        .await
        .unwrap();
    raw.request(
        "command.get",
        json!({"machine_id": mid, "command_id": "cmd_read_1"}),
    )
    .await
    .unwrap_err(); // never recorded

    // control: submitted, and the catalog changes.
    let out = control
        .submit(&mid, &rt.id, cmd(), Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(out.command.state.as_str(), "submitted", "{:?}", out.command);
    wait_catalog(&control, mid.as_str(), "renamed tab", |v| {
        v.state
            .tab(tab.id.as_str())
            .is_some_and(|t| t.label == "through-the-hub")
    })
    .await;
    let log = b.call("fake.exec_log", json!({}));
    assert_eq!(
        log.as_array().unwrap().len(),
        1,
        "exactly one execution: {log}"
    );

    // The same id can be queried through the hub afterwards.
    let rec = control.command_get(&mid, &out.command.id).await.unwrap();
    assert_eq!(rec.state.as_str(), "submitted");

    // A machine this hub does not reach: the documented business error.
    let e = raw
        .request("catalog.get", json!({"machine_id": "m_not_here"}))
        .await
        .unwrap_err();
    assert_eq!(e.code().as_deref(), Some("runtime_offline"));
    // A method without machine_id that the hub does not implement.
    let e = raw.request("nope.nope", json!({})).await.unwrap_err();
    assert!(
        matches!(e, yahui_client::CallError::Rpc(ref r) if r.code == -32601),
        "{e:?}"
    );
}
