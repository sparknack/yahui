//! JSON API and event subscription scenarios against a real Herdr server.
//! Run with `HERDR_BIN=/path/to/herdr cargo test -p herdr-client -- --include-ignored`.

mod common;

use std::collections::HashSet;
use std::process::Command;
use std::time::Duration;

use common::*;
use herdr_client::events::directory_subscriptions;
use herdr_client::wire::api::schema::{
    EventData, EventKind, LayoutNode, LayoutSetSplitRatioParams, PaneSplitParams, PaneSwapParams,
    ReadFormat, ReadSource, SplitDirection, TabCreateParams, WorkspaceCreateParams,
    WorktreeListParams,
};
use herdr_client::{EventItem, EventStream, StreamEnd};

const WAIT: Duration = Duration::from_secs(15);

fn ws_params(server: &TestServer, label: &str) -> WorkspaceCreateParams {
    WorkspaceCreateParams {
        source_workspace_id: None,
        cwd: Some(server.work().display().to_string()),
        focus: false,
        label: Some(label.into()),
        env: Default::default(),
    }
}

/// Reads events until every kind in `wanted` has been seen.
async fn collect_until(stream: &mut EventStream, wanted: &[EventKind]) -> Vec<EventData> {
    let mut missing: HashSet<String> = wanted.iter().map(|k| format!("{k:?}")).collect();
    let mut seen = Vec::new();
    let work = async {
        while !missing.is_empty() {
            match stream.next().await {
                Some(EventItem::Event(e)) => {
                    missing.remove(&format!("{:?}", e.event));
                    seen.push(e.data);
                }
                Some(EventItem::End(end)) => panic!("stream ended: {end:?}"),
                Some(_) => {}
                None => panic!("stream over"),
            }
        }
    };
    if tokio::time::timeout(WAIT, work).await.is_err() {
        panic!("events missing: {missing:?}; seen {seen:#?}");
    }
    seen
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn directory_operations_snapshot_layout_and_events() {
    let mut server = TestServer::start().await;
    let api = server.api();
    let mut events = api.subscribe(directory_subscriptions()).await.unwrap();

    // Create: workspace, second tab, split.
    let (ws, tab1, pane1) = api
        .workspace_create(ws_params(&server, "alpha"))
        .await
        .unwrap();
    let ws_id = ws.workspace_id.clone();
    let (tab2, pane2) = api
        .tab_create(TabCreateParams {
            workspace_id: Some(ws_id.clone()),
            cwd: None,
            focus: false,
            label: Some("second".into()),
            env: Default::default(),
        })
        .await
        .unwrap();
    let pane3 = api
        .pane_split(PaneSplitParams {
            workspace_id: Some(ws_id.clone()),
            target_pane_id: Some(pane1.pane_id.clone()),
            direction: SplitDirection::Right,
            ratio: Some(0.5),
            cwd: None,
            focus: false,
            right_click: Default::default(),
            env: Default::default(),
        })
        .await
        .unwrap();
    collect_until(
        &mut events,
        &[
            EventKind::WorkspaceCreated,
            EventKind::TabCreated,
            EventKind::PaneCreated,
        ],
    )
    .await;

    // session.snapshot reflects it.
    let snap = api.session_snapshot().await.unwrap();
    assert!(snap
        .workspaces
        .iter()
        .any(|w| w.workspace_id == ws_id && w.label == "alpha"));
    let tabs: Vec<_> = snap
        .tabs
        .iter()
        .filter(|t| t.workspace_id == ws_id)
        .collect();
    assert_eq!(tabs.len(), 2);
    let pane_tab = |id: &str| {
        snap.panes
            .iter()
            .find(|p| p.pane_id == id)
            .map(|p| p.tab_id.clone())
    };
    assert_eq!(pane_tab(&pane1.pane_id), Some(tab1.tab_id.clone()));
    assert_eq!(pane_tab(&pane3.pane_id), Some(tab1.tab_id.clone()));
    assert_eq!(pane_tab(&pane2.pane_id), Some(tab2.tab_id.clone()));
    let layout1 = snap
        .layouts
        .iter()
        .find(|l| l.tab_id == tab1.tab_id)
        .unwrap();
    assert_eq!(layout1.panes.len(), 2);
    assert_eq!(layout1.splits.len(), 1);

    // layout.export reflects it.
    let layout = api.layout_export(Some(&tab1.tab_id), None).await.unwrap();
    match &layout.root {
        LayoutNode::Split {
            direction: SplitDirection::Right,
            first,
            second,
            ..
        } => {
            let id = |n: &LayoutNode| match n {
                LayoutNode::Pane { pane } => pane.pane_id.clone(),
                other => panic!("{other:?}"),
            };
            assert_eq!(id(first), Some(pane1.pane_id.clone()));
            assert_eq!(id(second), Some(pane3.pane_id.clone()));
        }
        other => panic!("unexpected layout {other:?}"),
    }
    let ratio = api
        .layout_set_split_ratio(LayoutSetSplitRatioParams {
            tab_id: Some(tab1.tab_id.clone()),
            pane_id: None,
            path: vec![],
            ratio: 0.3,
        })
        .await
        .unwrap();
    match ratio.root {
        LayoutNode::Split { ratio, .. } => assert!((ratio - 0.3).abs() < 0.01, "{ratio}"),
        other => panic!("{other:?}"),
    }

    // Process info and pane read.
    let info = api.pane_process_info(&pane1.pane_id).await.unwrap();
    assert!(info.shell_pid.is_some(), "{info:?}");
    api.pane_send_input(&pane1.pane_id, "echo api-input-ok", &["Enter"])
        .await
        .unwrap();
    eventually(WAIT, "pane.read sees input", || async {
        let read = api
            .pane_read(
                &pane1.pane_id,
                ReadSource::Visible,
                None,
                ReadFormat::Text,
                true,
            )
            .await
            .ok()?;
        read.text
            .lines()
            .any(|l| l.trim_end() == "api-input-ok")
            .then_some(())
    })
    .await;

    // Rename, move, swap, close.
    assert_eq!(
        api.workspace_rename(&ws_id, "renamed").await.unwrap().label,
        "renamed"
    );
    assert_eq!(
        api.tab_rename(&tab2.tab_id, "tab-two").await.unwrap().label,
        "tab-two"
    );
    assert_eq!(
        api.pane_rename(&pane3.pane_id, Some("side"))
            .await
            .unwrap()
            .label
            .as_deref(),
        Some("side")
    );
    let (ws2, _, _) = api
        .workspace_create(ws_params(&server, "beta"))
        .await
        .unwrap();
    api.workspace_move(&ws2.workspace_id, 0).await.unwrap();
    api.tab_move(&tab2.tab_id, 0).await.unwrap();
    let swap = api
        .pane_swap(PaneSwapParams {
            pane_id: None,
            direction: None,
            source_pane_id: Some(pane1.pane_id.clone()),
            target_pane_id: Some(pane3.pane_id.clone()),
        })
        .await
        .unwrap();
    assert!(swap.changed, "{swap:?}");
    let snap = api.session_snapshot().await.unwrap();
    assert_eq!(snap.workspaces[0].workspace_id, ws2.workspace_id);
    let order: Vec<_> = snap
        .tabs
        .iter()
        .filter(|t| t.workspace_id == ws_id)
        .map(|t| t.label.clone())
        .collect();
    assert_eq!(
        order.first().map(String::as_str),
        Some("tab-two"),
        "{order:?}"
    );
    collect_until(
        &mut events,
        &[
            EventKind::WorkspaceRenamed,
            EventKind::TabRenamed,
            EventKind::WorkspaceMoved,
            EventKind::TabMoved,
            EventKind::LayoutUpdated,
        ],
    )
    .await;

    api.pane_close(&pane3.pane_id).await.unwrap();
    api.tab_close(&tab2.tab_id).await.unwrap();
    api.workspace_close(&ws2.workspace_id).await.unwrap();
    let closed = collect_until(
        &mut events,
        &[
            EventKind::PaneClosed,
            EventKind::TabClosed,
            EventKind::WorkspaceClosed,
        ],
    )
    .await;
    assert!(closed
        .iter()
        .any(|d| matches!(d, EventData::TabClosed { tab_id, .. } if *tab_id == tab2.tab_id)));
    let snap = api.session_snapshot().await.unwrap();
    assert!(!snap.panes.iter().any(|p| p.pane_id == pane3.pane_id));
    assert!(!snap.tabs.iter().any(|t| t.tab_id == tab2.tab_id));
    assert!(!snap
        .workspaces
        .iter()
        .any(|w| w.workspace_id == ws2.workspace_id));

    // Herdr's error codes come through.
    let err = api.tab_close("w999:t9").await.unwrap_err();
    assert!(err.code().is_some(), "{err:?}");

    // Raw escape hatch.
    let raw = api
        .call_raw("workspace.list", serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(raw["type"], "workspace_list");

    // The subscription ends with a terminal item when the server goes away.
    server.stop().await;
    let end = tokio::time::timeout(WAIT, async {
        loop {
            match events.next().await {
                Some(EventItem::End(end)) => return end,
                Some(_) => continue,
                None => panic!("no terminal item"),
            }
        }
    })
    .await
    .expect("terminal item");
    assert!(
        matches!(end, StreamEnd::Disconnected | StreamEnd::Io(_)),
        "{end:?}"
    );
    assert!(events.next().await.is_none());
}

#[tokio::test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
async fn worktree_list_on_a_git_repository() {
    let server = TestServer::start().await;
    let repo = server.work().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("HOME", server.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README"), "hi\n").unwrap();
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "init"]);
    let linked = server.work().join("repo-feature");
    git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feature",
        linked.to_str().unwrap(),
    ]);

    let (source, worktrees) = server
        .api()
        .worktree_list(WorktreeListParams {
            workspace_id: None,
            cwd: Some(repo.display().to_string()),
            trust_repository: true,
        })
        .await
        .unwrap();
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
    assert_eq!(canon(std::path::Path::new(&source.repo_root)), canon(&repo));
    let paths: Vec<_> = worktrees
        .iter()
        .map(|w| canon(std::path::Path::new(&w.path)))
        .collect();
    assert!(paths.contains(&canon(&repo)), "{worktrees:?}");
    assert!(paths.contains(&canon(&linked)), "{worktrees:?}");
    let feature = worktrees
        .iter()
        .find(|w| w.branch.as_deref().is_some_and(|b| b.ends_with("feature")))
        .expect("feature worktree");
    assert!(feature.is_linked_worktree);
}
