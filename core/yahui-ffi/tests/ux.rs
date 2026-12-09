//! FFI shapes the management flows rely on: worktree groups in the
//! catalog and commands that
//! resolve after `submit` returned. Real hubs and fake sources.

#[path = "../../yahui-hub/tests/common/mod.rs"]
mod common;

use common::{wait_hub_online, World, TIMEOUT};
use serde_json::json;
use std::time::{Duration, Instant};
use yahui_ffi::*;

fn config() -> ClientConfig {
    ClientConfig {
        connect_timeout_ms: 3000,
        ..ClientConfig::default()
    }
}

async fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tracked_commands_resolve_on_the_client_channel_and_groups_reach_the_catalog() {
    let w = World::new();
    let a = w.source("A").start();
    let ha = w.hub("HA", &a, &[]).start();
    let am = a.machine_id();
    wait_hub_online(&ha, &[am.clone()]).await;
    let c =
        YahuiClient::from_invites(vec![ha.device("phone", "control").into()], config()).unwrap();
    let events = c.events();
    c.wait_discovery().await.unwrap();
    c.watch_catalog(am.clone()).unwrap();
    let cat = until("a live catalog", || c.catalog(am.clone()).filter(|c| !c.stale)).await;
    let alpha = cat
        .workspaces
        .iter()
        .find(|w| w.label == "alpha")
        .unwrap()
        .clone();
    assert!(alpha.worktree_group.is_none());

    // A linked worktree of alpha: both carry the group (G3/G4).
    let r = c
        .submit(
            am.clone(),
            "worktree.create".into(),
            json!({"workspace_id": alpha.id, "branch": "ffi-g"}).to_string(),
            RuntimeSelection::Automatic,
            20_000,
            None,
        )
        .await
        .unwrap();
    assert_eq!(r.status, SubmitStatus::Accepted, "{r:?}");
    let rec = r.command.as_ref().unwrap();
    assert_eq!(rec.workspace_id.as_deref(), Some(alpha.id.as_str()));
    let member: String =
        serde_json::from_str::<serde_json::Value>(rec.result_json.as_ref().unwrap()).unwrap()
            ["workspace_id"]
            .as_str()
            .unwrap()
            .to_owned();
    let cat = until("the group", || {
        c.catalog(am.clone()).filter(|cat| {
            cat.workspaces
                .iter()
                .any(|w| w.id == alpha.id && w.worktree_group.is_some())
        })
    })
    .await;
    let g = cat
        .workspaces
        .iter()
        .find(|w| w.id == alpha.id)
        .unwrap()
        .worktree_group
        .clone()
        .unwrap();
    assert_eq!(g.parent_workspace_id, alpha.id);
    assert_eq!(g.member_workspace_ids, vec![member.clone()]);
    assert!(!g.close_closes_group);
    let m = cat.workspaces.iter().find(|w| w.id == member).unwrap();
    assert_eq!(m.worktree_group.as_ref(), Some(&g));

    // Per-terminal status and agent reach the FFI catalog (G5): source →
    // hub → client → FFI.
    // (term-1 is the seed's first terminal of alpha, native id.)
    a.call(
        "fake.set_terminal",
        json!({"session": "main", "terminal_id": "term-1", "status": "blocked", "agent": "claude"}),
    );
    let t = until("status and agent", || {
        c.catalog(am.clone())
            .and_then(|cat| cat.terminals.into_iter().find(|t| t.agent.is_some()))
    })
    .await;
    assert!(t.placement.iter().any(|p| p.workspace_id == alpha.id), "{t:?}");
    assert_eq!(t.status.as_ref().unwrap().state, TerminalState::Blocked);
    assert_eq!(t.agent.as_ref().unwrap().kind, "claude");
    assert_eq!(t.agent.as_ref().unwrap().identified_by, IdentifiedBy::SelfReported);
    assert_eq!(t.busy, None);

    // A command still running when submit returns: tracked, then resolved
    // on the client-wide channel (G7).
    let tab = cat
        .tabs
        .iter()
        .find(|t| t.workspace_id == alpha.id)
        .unwrap()
        .clone();
    a.call("fake.hold", json!({"kind": "tab.rename"}));
    let r = c
        .submit(
            am.clone(),
            "tab.rename".into(),
            json!({"tab_id": tab.id, "label": "later"}).to_string(),
            RuntimeSelection::Automatic,
            300,
            None,
        )
        .await
        .unwrap();
    assert_eq!(r.status, SubmitStatus::OutcomeUnknown, "{r:?}");
    assert_eq!(r.error_code.as_deref(), Some("timeout"));
    assert!(r.tracked, "{r:?}");
    a.call("fake.release", json!({}));
    let deadline = Instant::now() + TIMEOUT;
    let resolved = loop {
        assert!(Instant::now() < deadline, "no CommandResolved");
        if let Ok(Some(ClientEvent::CommandResolved {
            machine_id,
            command,
        })) = tokio::time::timeout(Duration::from_millis(500), events.clone().next()).await
        {
            assert_eq!(machine_id, am);
            break command;
        }
    };
    assert_eq!(resolved.id, r.command_id);
    assert_eq!(resolved.state, CommandState::Submitted);
    assert_eq!(resolved.kind, "tab.rename");
    assert_eq!(resolved.tab_id.as_deref(), Some(tab.id.as_str()));
    c.shutdown();
}
