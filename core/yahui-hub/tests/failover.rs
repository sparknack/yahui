//! Route failover between hubs and commands that outlive the hub they were
//! submitted through.

mod common;

use common::*;
use serde_json::json;
use std::time::Duration;
use yahui_protocol::command::{ManagementCommand, TabRename};
use yahui_protocol::MachineId;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failover_switches_route_and_keeps_entity_ids() {
    let w = World::new();
    let a = w.source("A").start();
    let b = w.source("B").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let e = w.source("E").start();
    let mut ha = w.hub("HA", &a, &[&b, &d]).start();
    let hc = w.hub("HC", &c, &[&d, &e]).start();
    wait_hub_online(&ha, &[a.machine_id(), b.machine_id(), d.machine_id()]).await;
    let cl = client(vec![ha.device("phone", "read"), hc.device("phone", "read")]);
    let all: Vec<String> = [&a, &b, &c, &d, &e]
        .iter()
        .map(|s| s.machine_id())
        .collect();
    wait_machines(&cl, &all).await;
    let dm = MachineId::from(d.machine_id());

    let before = wait_catalog(&cl, dm.as_str(), "D via HA", |v| v.hub == 0).await;
    let ids_before = entity_ids(&before.state);
    assert!(!ids_before.is_empty());

    ha.kill();
    // D moves to HC and resyncs; its IDs are unchanged.
    let after = wait_catalog(&cl, dm.as_str(), "D via HC", |v| v.hub == 1).await;
    assert_eq!(entity_ids(&after.state), ids_before);
    assert_eq!(after.state.to_snapshot(), before.state.to_snapshot());
    assert_eq!(cl.machine(&dm).unwrap().selected_hub, Some(1));

    // A and B are shown as unreachable, not removed.
    let gone = cl
        .wait_for(TIMEOUT, |c| {
            let ms = c.machines();
            let ab: Vec<_> = ms
                .iter()
                .filter(|m| [a.machine_id(), b.machine_id()].contains(&m.id.to_string()))
                .collect();
            (ms.len() == 5 && ab.len() == 2 && ab.iter().all(|m| !m.reachable)).then_some(())
        })
        .await;
    assert!(
        gone.is_some(),
        "A and B must stay listed as unreachable: {:?}",
        cl.machines()
    );
    for m in cl.machines() {
        let expect = ![a.machine_id(), b.machine_id()].contains(&m.id.to_string());
        assert_eq!(m.reachable, expect, "{}", m.label);
    }

    // Changes on D keep flowing through HC.
    d.apply(
        "workspace.rename",
        json!({"workspace_id": "ws-2", "label": "via-hc"}),
    );
    wait_catalog(&cl, dm.as_str(), "patch via HC", |v| {
        v.hub == 1 && ws_label(&v.state, "via-hc")
    })
    .await;

    // HA comes back: A and B return. Routes are sticky: D
    // stays on HC (no route change, no resync) although HA lists it again.
    let mut rx = cl.subscribe();
    ha.spawn();
    wait_machines(&cl, &all).await;
    cl.wait_for(TIMEOUT, |c| {
        c.machine(&dm).filter(|m| {
            m.routes
                .iter()
                .any(|r| r.hub == 0 && r.hub_online && r.connection.as_str() == "online")
        })
    })
    .await
    .expect("HA lists D again");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(cl.machine(&dm).unwrap().selected_hub, Some(1));
    let still = cl.catalog(&dm).unwrap();
    assert!(still.hub == 1 && !still.stale && ws_label(&still.state, "via-hc"));
    while let Ok(e) = rx.try_recv() {
        match e {
            yahui_client::Event::RouteChanged { ref machine, .. }
            | yahui_client::Event::CatalogResync { ref machine, .. }
            | yahui_client::Event::CatalogReset { ref machine, .. }
                if *machine == dm =>
            {
                panic!("D must not move back to HA: {e:?}")
            }
            _ => {}
        }
    }
    // A fresh client starts on the first hub, with the same IDs.
    let fresh = client(vec![
        ha.device("phone2", "read"),
        hc.device("phone2", "read"),
    ]);
    wait_machines(&fresh, &all).await;
    let back = wait_catalog(&fresh, dm.as_str(), "D via HA for a fresh client", |v| {
        v.hub == 0 && ws_label(&v.state, "via-hc")
    })
    .await;
    assert_eq!(entity_ids(&back.state), ids_before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_result_is_obtained_through_another_hub_without_resubmitting() {
    let w = World::new();
    let a = w.source("A").start();
    let c = w.source("C").start();
    let d = w.source("D").start();
    let mut ha = w.hub("HA", &a, &[&d]).start();
    let hc = w.hub("HC", &c, &[&d]).start();
    wait_hub_online(&ha, &[a.machine_id(), d.machine_id()]).await;
    let cl = client(vec![
        ha.device("phone", "control"),
        hc.device("phone", "control"),
    ]);
    wait_machines(&cl, &[a.machine_id(), c.machine_id(), d.machine_id()]).await;
    let dm = MachineId::from(d.machine_id());
    let v = wait_catalog(&cl, dm.as_str(), "D via HA", |v| v.hub == 0).await;
    let rt = v
        .state
        .runtimes()
        .find(|r| r.session_name == "main")
        .unwrap()
        .clone();
    let tab = tab_of(&v.state, &rt);

    d.call("fake.hold", json!({"kind": "tab.rename"}));
    let submit = {
        let cl = cl.clone();
        let dm = dm.clone();
        let rt = rt.id.clone();
        let tab = tab.id.clone();
        tokio::spawn(async move {
            cl.submit(
                &dm,
                &rt,
                ManagementCommand::TabRename(TabRename {
                    tab_id: tab,
                    label: "held".into(),
                }),
                Duration::from_secs(30),
            )
            .await
        })
    };
    // The command is executing (held) on D: kill the hub it went through
    // before the result is known.
    wait_sync("held execution", || {
        let log = d.call("fake.exec_log", json!({}));
        (log.as_array().unwrap().len() == 1).then_some(())
    });
    ha.kill();
    d.call("fake.release", json!({}));

    let out = submit.await.unwrap().expect("final result through HC");
    assert_eq!(out.command.state.as_str(), "submitted", "{:?}", out.command);
    assert_eq!(out.submitted_via, 0, "submitted through HA");
    assert_eq!(out.resolved_via, 1, "resolved through HC");
    let log = d.call("fake.exec_log", json!({}));
    assert_eq!(
        log.as_array().unwrap().len(),
        1,
        "exactly one execution: {log}"
    );
    assert_eq!(log[0]["kind"], "tab.rename");
    wait_catalog(&cl, dm.as_str(), "renamed", |v| {
        v.state
            .tab(tab.id.as_str())
            .is_some_and(|t| t.label == "held")
    })
    .await;
    // The same id through HC: the same record.
    let rec = cl.command_get(&dm, &out.command.id).await.unwrap();
    assert_eq!(rec, out.command);
}
