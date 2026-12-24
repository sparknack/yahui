//! Unit tests of the pure mapping, with values of the upstream Herdr types
//! (decoded from JSON exactly as Herdr v0.9.5 sends them).

use super::*;
use herdr_client::wire::api::schema::{LayoutDescription, SessionSnapshot};
use serde_json::json;
use yahui_protocol::catalog::{CatalogSnapshot, CatalogState, Runtime};

fn pane(id: &str, term: &str, tab: &str, extra: Value) -> Value {
    let ws = id.split(':').next().unwrap();
    let mut v = json!({
        "pane_id": id, "terminal_id": term, "workspace_id": ws, "tab_id": tab,
        "focused": false, "cwd": "/w", "agent_status": "unknown", "revision": 7
    });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn rect(x: u16, y: u16, w: u16, h: u16) -> Value {
    json!({"x": x, "y": y, "width": w, "height": h})
}

/// Workspace w1 ("alpha", a linked worktree) with tab w1:t1 (three panes:
/// p1 | (p2 / p3)) and tab w1:t2 (one pane), workspace w2 ("beta") with one
/// tab and an agent pane.
fn snapshot() -> SessionSnapshot {
    serde_json::from_value(json!({
        "version": "0.9.5", "protocol": 22,
        "focused_workspace_id": "w1", "focused_tab_id": "w1:t1", "focused_pane_id": "w1:p1",
        "workspaces": [
            {"workspace_id": "w1", "number": 1, "label": "alpha", "focused": true,
             "pane_count": 4, "tab_count": 2, "active_tab_id": "w1:t2", "agent_status": "unknown",
             "worktree": {"repo_key": "/r/.git", "repo_name": "r", "repo_root": "/r",
                          "checkout_path": "/wt/feat", "is_linked_worktree": true}},
            {"workspace_id": "w2", "number": 2, "label": "beta", "focused": false,
             "pane_count": 1, "tab_count": 1, "active_tab_id": "w2:t1", "agent_status": "blocked"}
        ],
        "tabs": [
            {"tab_id": "w1:t1", "workspace_id": "w1", "number": 1, "label": "one", "focused": true,
             "pane_count": 3, "agent_status": "unknown"},
            {"tab_id": "w1:t2", "workspace_id": "w1", "number": 2, "label": "two", "focused": false,
             "pane_count": 1, "agent_status": "unknown"},
            {"tab_id": "w2:t1", "workspace_id": "w2", "number": 1, "label": "1", "focused": false,
             "pane_count": 1, "agent_status": "blocked"}
        ],
        "panes": [
            pane("w1:p1", "term_a", "w1:t1", json!({"label": "editor", "foreground_cwd": "/w/src"})),
            pane("w1:p2", "term_b", "w1:t1", json!({"terminal_title": "raw", "terminal_title_stripped": "bash"})),
            pane("w1:p3", "term_c", "w1:t1", json!({})),
            pane("w1:p4", "term_d", "w1:t2", json!({})),
            pane("w2:p1", "term_e", "w2:t1", json!({
                "agent": "claude", "display_agent": "Claude Code", "agent_status": "blocked",
                "title": "Fix bug", "state_labels": {"blocked": "permission"}
            }))
        ],
        "layouts": [
            {"workspace_id": "w1", "tab_id": "w1:t1", "zoomed": false, "area": rect(0,0,120,40),
             "focused_pane_id": "w1:p1",
             "panes": [
                {"pane_id": "w1:p1", "focused": true, "rect": rect(0,0,36,40)},
                {"pane_id": "w1:p2", "focused": false, "rect": rect(36,0,84,20)},
                {"pane_id": "w1:p3", "focused": false, "rect": rect(36,20,84,20)}],
             "splits": [
                {"id": "split_0_root", "direction": "right", "ratio": 0.3, "rect": rect(0,0,120,40)},
                {"id": "split_1_1", "direction": "down", "ratio": 0.5, "rect": rect(36,0,84,40)}]},
            {"workspace_id": "w1", "tab_id": "w1:t2", "zoomed": false, "area": rect(0,0,120,40),
             "focused_pane_id": "w1:p4",
             "panes": [{"pane_id": "w1:p4", "focused": true, "rect": rect(0,0,120,40)}], "splits": []},
            {"workspace_id": "w2", "tab_id": "w2:t1", "zoomed": false, "area": rect(0,0,120,40),
             "focused_pane_id": "w2:p1",
             "panes": [{"pane_id": "w2:p1", "focused": true, "rect": rect(0,0,120,40)}], "splits": []}
        ],
        "agents": [
            {"terminal_id": "term_e", "name": "reviewer", "agent": "claude", "agent_status": "blocked",
             "workspace_id": "w2", "tab_id": "w2:t1", "pane_id": "w2:p1", "focused": false, "revision": 3}
        ]
    }))
    .expect("a Herdr v0.9.5 session snapshot")
}

/// `layout.export` of w1:t1, as Herdr returns it.
fn export_t1() -> LayoutNode {
    let d: LayoutDescription = serde_json::from_value(json!({
        "workspace_id": "w1", "tab_id": "w1:t1", "zoomed": false, "focused_pane_id": "w1:p1",
        "root": {"type": "split", "direction": "right", "ratio": 0.3,
            "first": {"type": "pane", "pane_id": "w1:p1", "cwd": "/w"},
            "second": {"type": "split", "direction": "down", "ratio": 0.5,
                "first": {"type": "pane", "pane_id": "w1:p2"},
                "second": {"type": "pane", "pane_id": "w1:p3"}}}
    }))
    .unwrap();
    d.root
}

fn inputs(snap: &SessionSnapshot) -> MapInputs {
    let mut i = MapInputs::default();
    i.layouts.insert("w1:t1".into(), export_t1());
    i.branches.insert("/wt/feat".into(), Some("feat".into()));
    observe_statuses(&mut i.statuses, snap, "2026-01-01T00:00:00Z");
    i
}

#[test]
fn maps_workspaces_tabs_layouts_panes_and_terminals() {
    let snap = snapshot();
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();

    // Workspaces: order, label, active tab, repo info and branch.
    assert_eq!(n.workspaces.len(), 2);
    let w1 = &n.workspaces[0];
    assert_eq!(
        (w1.id.as_str(), w1.label.as_str(), w1.order),
        ("w1", "alpha", 0)
    );
    assert_eq!(w1.active_tab_id.as_ref().unwrap().as_str(), "w1:t2");
    let wt = w1.worktree.as_ref().unwrap();
    assert_eq!(wt.checkout_path, "/wt/feat");
    assert!(wt.is_linked_worktree);
    assert_eq!(wt.repo_key, "/r/.git");
    assert_eq!(wt.extra["repo_root"], "/r");
    assert_eq!(w1.branch.as_deref(), Some("feat"));
    let w2 = &n.workspaces[1];
    assert_eq!((w2.label.as_str(), w2.order), ("beta", 1));
    assert!(w2.worktree.is_none() && w2.branch.is_none());

    // Tabs: order within the workspace, DFS pane order, layout tree.
    let t1 = &n.tabs[0];
    assert_eq!(
        (t1.id.as_str(), t1.label.as_str(), t1.order),
        ("w1:t1", "one", 0)
    );
    let ids: Vec<&str> = t1.pane_ids.iter().map(|p| p.as_str()).collect();
    assert_eq!(ids, ["w1:p1", "w1:p2", "w1:p3"]);
    assert_eq!(
        t1.layout.as_ref().unwrap(),
        &PaneLayout::split(
            Axis::Horizontal,
            0.3,
            PaneLayout::leaf("w1:p1"),
            PaneLayout::split(
                Axis::Vertical,
                0.5,
                PaneLayout::leaf("w1:p2"),
                PaneLayout::leaf("w1:p3")
            )
        )
    );
    assert_eq!(n.tabs[1].order, 1);
    assert_eq!(n.tabs[1].layout, Some(PaneLayout::leaf("w1:p4")));
    assert_eq!(n.tabs[2].order, 0, "order restarts per workspace");

    // Panes: manual label as title, content = terminal.
    let p1 = n.panes.iter().find(|p| p.id.as_str() == "w1:p1").unwrap();
    assert_eq!(p1.title.as_deref(), Some("editor"));
    assert_eq!(p1.content.terminal_id().unwrap().as_str(), "term_a");
    assert_eq!(p1.tab_id.as_str(), "w1:t1");
    assert!(n
        .panes
        .iter()
        .find(|p| p.id.as_str() == "w1:p2")
        .unwrap()
        .title
        .is_none());

    // Terminals.
    let ta = n
        .terminals
        .iter()
        .find(|t| t.id.as_str() == "term_a")
        .unwrap();
    assert_eq!(ta.lifecycle, Lifecycle::Live);
    assert_eq!(ta.cwd.as_deref(), Some("/w"));
    assert_eq!(ta.extra["foreground_cwd"], "/w/src");
    let st = ta.status.as_ref().unwrap();
    assert_eq!((st.state.as_str(), st.reason.as_deref()), ("unknown", None));
    assert_eq!(st.source, StatusSource::BackendDetected);
    assert_eq!(st.observed_at, "2026-01-01T00:00:00Z");
    assert!(ta.agent.is_none());
    let tb = n
        .terminals
        .iter()
        .find(|t| t.id.as_str() == "term_b")
        .unwrap();
    assert_eq!(tb.title.as_deref(), Some("bash"));
    let te = n
        .terminals
        .iter()
        .find(|t| t.id.as_str() == "term_e")
        .unwrap();
    assert_eq!(te.title.as_deref(), Some("Fix bug"));
    let st = te.status.as_ref().unwrap();
    assert_eq!(
        (st.state.as_str(), st.reason.as_deref()),
        ("blocked", Some("permission"))
    );
    let ag = te.agent.as_ref().unwrap();
    assert_eq!(ag.kind, "claude");
    assert_eq!(ag.name.as_deref(), Some("reviewer"));
    assert_eq!(ag.identified_by, IdentifiedBy::Backend);
    // Fields Yahui has no source for stay empty.
    assert!(te.parent_terminal_id.is_none() && te.active_conversation_id.is_none());
    assert!(matches!(te.chat_binding, yahui_protocol::agent::ChatBinding::Unavailable { .. }));
}

#[test]
fn linked_worktrees_keep_herdr_labels_and_report_branches_separately() {
    let wt = |path: &str, linked: bool| {
        json!({"repo_key": "/src/MyRepo/.git", "repo_name": "MyRepo", "repo_root": "/src/MyRepo",
               "checkout_path": path, "is_linked_worktree": linked})
    };
    let ws = |id: &str, label: &str, worktree: Value| {
        json!({"workspace_id": id, "number": 1, "label": label, "focused": false, "pane_count": 0,
               "tab_count": 0, "active_tab_id": format!("{id}:t1"), "agent_status": "unknown",
               "worktree": worktree})
    };
    let snap = |workspaces: Vec<Value>| -> SessionSnapshot {
        serde_json::from_value(json!({"version": "0.9.5", "protocol": 22, "workspaces": workspaces,
            "tabs": [], "panes": [], "layouts": [], "agents": []}))
        .unwrap()
    };
    let main = ws("w1", "MyRepo", wt("/src/MyRepo", false));
    let same_as_folder = ws("w2", "feature-x", wt("/wt/MyRepo/feature-x", true));
    let generated = ws("w3", "worktree-calm-river-0a1b", wt("/wt/MyRepo/worktree-calm-river-0a1b", true));
    let named = ws("w4", "review", wt("/wt/MyRepo/fix", true));
    let mut i = MapInputs::default();
    i.branches.insert("/wt/MyRepo/feature-x".into(), Some("Feature-X".into()));
    i.branches.insert("/wt/MyRepo/worktree-calm-river-0a1b".into(), Some("worktree/calm-river-0a1b".into()));
    i.branches.insert("/wt/MyRepo/fix".into(), Some("Fix".into()));
    let s = snap(vec![main, same_as_folder, generated, named]);
    let workspaces = map_snapshot(&s, &i).unwrap().workspaces;
    let labels: Vec<&str> = workspaces.iter().map(|w| w.label.as_str()).collect();
    assert_eq!(labels, ["MyRepo", "feature-x", "worktree-calm-river-0a1b", "review"]);
    assert_eq!(workspaces[2].branch.as_deref(), Some("worktree/calm-river-0a1b"));

    i.branches.insert("/wt/MyRepo/feature-x".into(), Some("review/feature-x".into()));
    let workspaces = map_snapshot(&s, &i).unwrap().workspaces;
    assert_eq!(workspaces[1].label, "feature-x");
    assert_eq!(workspaces[1].branch.as_deref(), Some("review/feature-x"));
}

#[test]
fn mapped_snapshot_is_a_valid_catalog() {
    let snap = snapshot();
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();
    let rt: Runtime = serde_json::from_value(json!({
        "id": "", "machine_id": "m", "backend": "herdr", "session_name": "default",
        "epoch": "e", "revision": "0", "freshness": "live", "observed_at": "", "capabilities": []
    }))
    .unwrap();
    CatalogState::from_snapshot(CatalogSnapshot {
        machine_id: "m".into(),
        revision: 0.into(),
        home: None,
        runtimes: vec![rt],
        workspaces: n.workspaces,
        tabs: n.tabs,
        panes: n.panes,
        terminals: n.terminals,
    })
    .expect("valid catalog");
}

#[test]
fn a_zoomed_tab_names_its_focused_pane_and_follows_focus() {
    let mut snap = snapshot();
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();
    assert!(n.tabs.iter().all(|t| t.zoomed_pane_id.is_none()));

    // Herdr zooms w1:t1 on its focused pane (p2).
    snap.layouts[0].zoomed = true;
    snap.layouts[0].focused_pane_id = "w1:p2".into();
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();
    assert_eq!(n.tabs[0].zoomed_pane_id.as_ref().unwrap().as_str(), "w1:p2");
    // The layout is the whole tree: the zoom hides panes, it does not remove them.
    assert_eq!(n.tabs[0].pane_ids.len(), 3);

    // Focus moves in the zoomed tab: the zoom moves with it.
    snap.layouts[0].focused_pane_id = "w1:p3".into();
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();
    assert_eq!(n.tabs[0].zoomed_pane_id.as_ref().unwrap().as_str(), "w1:p3");

    // A zoom flag on a one-pane tab is not shown.
    snap.layouts[1].zoomed = true;
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();
    assert!(n.tabs[1].zoomed_pane_id.is_none());

    // The catalog's integrity check accepts it.
    let rt: Runtime = serde_json::from_value(json!({
        "id": "", "machine_id": "m", "backend": "herdr", "session_name": "default",
        "epoch": "e", "revision": "0", "freshness": "live", "observed_at": "", "capabilities": []
    }))
    .unwrap();
    let tabs0 = n.tabs.clone();
    CatalogState::from_snapshot(CatalogSnapshot {
        machine_id: "m".into(),
        revision: 0.into(),
        home: None,
        runtimes: vec![rt.clone()],
        workspaces: n.workspaces.clone(),
        tabs: n.tabs,
        panes: n.panes.clone(),
        terminals: n.terminals.clone(),
    })
    .expect("valid catalog");
    // A zoomed pane outside the tab, or in a one-pane tab, is not.
    for (tab, pane) in [(0, "w1:p4"), (1, "w1:p4")] {
        let mut tabs = tabs0.clone();
        tabs[tab].zoomed_pane_id = Some(pane.into());
        assert!(CatalogState::from_snapshot(CatalogSnapshot {
            machine_id: "m".into(),
            revision: 0.into(),
            home: None,
            runtimes: vec![rt.clone()],
            workspaces: n.workspaces.clone(),
            tabs,
            panes: n.panes.clone(),
            terminals: n.terminals.clone(),
        })
        .is_err());
    }
}

#[test]
fn layout_that_disagrees_with_the_snapshot_is_rejected() {
    let snap = snapshot();
    let mut i = inputs(&snap);
    // An export from after p3 closed.
    let d: LayoutDescription = serde_json::from_value(json!({
        "workspace_id": "w1", "tab_id": "w1:t1", "zoomed": false, "focused_pane_id": "w1:p1",
        "root": {"type": "split", "direction": "right", "ratio": 0.3,
            "first": {"type": "pane", "pane_id": "w1:p1"},
            "second": {"type": "pane", "pane_id": "w1:p2"}}
    }))
    .unwrap();
    i.layouts.insert("w1:t1".into(), d.root);
    assert_eq!(
        map_snapshot(&snap, &i),
        Err(MapError::Inconsistent("w1:t1".into()))
    );
    i.layouts.clear();
    assert_eq!(
        map_snapshot(&snap, &i),
        Err(MapError::MissingLayout("w1:t1".into()))
    );
}

#[test]
fn only_multi_pane_tabs_need_an_export() {
    assert_eq!(tabs_needing_export(&snapshot()), ["w1:t1"]);
}

#[test]
fn layout_signature_ignores_focus_but_not_shape() {
    let snap = snapshot();
    let base = &snap.layouts[0];
    let mut refocused = base.clone();
    refocused.focused_pane_id = "w1:p3".into();
    for p in &mut refocused.panes {
        p.focused = p.pane_id == "w1:p3";
    }
    assert_eq!(layout_signature(base), layout_signature(&refocused));
    let mut ratio = base.clone();
    ratio.splits[0].ratio = 0.6;
    assert_ne!(layout_signature(base), layout_signature(&ratio));
    let mut swapped = base.clone();
    let (a, b) = (swapped.panes[1].rect, swapped.panes[2].rect);
    swapped.panes[1].rect = b;
    swapped.panes[2].rect = a;
    assert_ne!(layout_signature(base), layout_signature(&swapped));
}

#[test]
fn status_observed_at_moves_only_on_change() {
    let mut snap = snapshot();
    let mut obs = HashMap::new();
    observe_statuses(&mut obs, &snap, "t1");
    observe_statuses(&mut obs, &snap, "t2");
    assert_eq!(obs["term_e"].observed_at, "t1");
    snap.panes[4].agent_status = AgentStatus::Working;
    observe_statuses(&mut obs, &snap, "t3");
    assert_eq!(obs["term_e"].observed_at, "t3");
    assert_eq!(obs["term_e"].state, "working");
    assert_eq!(obs["term_e"].reason, None);
    assert_eq!(obs["term_a"].observed_at, "t1");
    snap.panes.truncate(1);
    observe_statuses(&mut obs, &snap, "t4");
    assert_eq!(obs.len(), 1, "gone terminals are dropped");
}

#[test]
fn ratios_are_rounded_and_inside_the_open_interval() {
    assert_eq!(ratio_to_catalog(0.3), 0.3);
    assert_eq!(ratio_to_catalog(0.5), 0.5);
    assert_eq!(ratio_to_catalog(0.1), 0.1);
    assert!(ratio_to_catalog(0.0) > 0.0);
    assert!(ratio_to_catalog(1.0) < 1.0);
}

/// Herdr's own reorder (upstream `AppState::move_workspace` /
/// `Workspace::move_tab`), to check `insert_index` against it.
fn herdr_move(list: &[&str], source: usize, insert: usize) -> Vec<String> {
    let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
    if source >= v.len() || insert > v.len() {
        return v;
    }
    let target = if source < insert { insert - 1 } else { insert };
    if source == target {
        return v;
    }
    let x = v.remove(source);
    v.insert(target, x);
    v
}

/// Yahui's `before_*_id` semantics (02.06): the item ends up immediately
/// before `before`, or at the end.
fn yahui_move(list: &[&str], item: &str, before: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
    if before == Some(item) {
        return v;
    }
    let i = v.iter().position(|x| x == item).unwrap();
    let x = v.remove(i);
    let at = match before {
        Some(b) => v.iter().position(|x| x == b).unwrap(),
        None => v.len(),
    };
    v.insert(at, x);
    v
}

#[test]
fn before_id_to_insert_index_matches_herdr_reordering() {
    let list = ["a", "b", "c", "d"];
    assert_eq!(insert_index(&list, None), Some(4));
    assert_eq!(insert_index(&list, Some("c")), Some(2));
    assert_eq!(insert_index(&list, Some("zz")), None);
    for (src, item) in list.iter().enumerate() {
        for before in list.iter().map(Some).chain([None]) {
            if before == Some(item) {
                continue; // a no-op handled before Herdr is called
            }
            let at = insert_index(&list, before.copied()).unwrap();
            assert_eq!(
                herdr_move(&list, src, at),
                yahui_move(&list, item, before.copied()),
                "move {item} before {before:?}"
            );
        }
    }
}

#[test]
fn layout_paths_and_directions() {
    assert_eq!(
        split_path(&[SplitBranch::First, SplitBranch::Second]).unwrap(),
        vec![false, true]
    );
    assert!(split_path(&[SplitBranch::Unknown("third".into())]).is_err());
    assert_eq!(
        split_direction(&PaneDirection::Down).unwrap(),
        SplitDirection::Down
    );
    // A new pane goes right of or below its pane only.
    for d in [PaneDirection::Left, PaneDirection::Up] {
        let e = split_direction(&d).unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Unknown("invalid_input".into()));
    }
    // A moved pane lands on any side: left and up are Herdr's right and
    // down with the pane first.
    assert_eq!(move_side(&PaneDirection::Right).unwrap(), (SplitDirection::Right, false));
    assert_eq!(move_side(&PaneDirection::Down).unwrap(), (SplitDirection::Down, false));
    assert_eq!(move_side(&PaneDirection::Left).unwrap(), (SplitDirection::Right, true));
    assert_eq!(move_side(&PaneDirection::Up).unwrap(), (SplitDirection::Down, true));
    assert!(move_side(&PaneDirection::Unknown("back".into())).is_err());
    assert_eq!(axis_of(&SplitDirection::Right), Axis::Horizontal);
    assert_eq!(axis_of(&SplitDirection::Down), Axis::Vertical);
    assert!(
        check_ratio(0.0).is_err() && check_ratio(1.0).is_err() && check_ratio(f64::NAN).is_err()
    );
    assert_eq!(check_ratio(0.25).unwrap(), 0.25f32);
}

/// A ratio Herdr would clamp is refused (`invalid_input`) instead of kept
/// at the clamp; its ends are kept as they are.
#[test]
fn a_ratio_outside_the_range_herdr_keeps_is_refused() {
    for r in [0.05, 0.099, 0.901, 0.95] {
        let e = check_ratio(r).unwrap_err();
        assert_eq!(e.code.as_str(), "invalid_input", "{r}");
    }
    assert_eq!(check_ratio(0.1).unwrap(), 0.1f32);
    assert_eq!(check_ratio(0.9).unwrap(), 0.9f32);
    assert_eq!(ratio_range(), RatioRange::new(0.1, 0.9));
}

#[test]
fn herdr_errors_map_to_yahui_codes() {
    let c = |code: &str, msg: &str| map_herdr_error(code, msg).code.as_str().to_owned();
    for gone in [
        "pane_not_found",
        "tab_not_found",
        "workspace_not_found",
        "layout_not_found",
        "target_pane_not_found",
    ] {
        assert_eq!(c(gone, "x"), "target_stale", "{gone}");
    }
    assert_eq!(c("split_not_found", "x"), "layout_conflict");
    assert_eq!(c("dirty_worktree_requires_force", "x"), "worktree_dirty");
    assert_eq!(
        c(
            "worktree_create_failed",
            "fatal: a branch named 'feat' already exists"
        ),
        "name_taken"
    );
    assert_eq!(
        c(
            "worktree_create_failed",
            "fatal: 'feat' is already checked out at '/r'"
        ),
        "name_taken"
    );
    assert_eq!(
        c("worktree_create_failed", "fatal: invalid reference: nope"),
        "worktree_create_failed"
    );
    assert_eq!(c("invalid_request", "x"), "invalid_input");
    assert_eq!(c("not_linked_worktree", "x"), "invalid_input");
    assert_eq!(c("pane_split_failed", "x"), "pane_split_failed");
    let e = map_herdr_error("pane_not_found", "no pane");
    assert_eq!(e.retry, Retry::AfterResync);
    assert_eq!(e.details.unwrap()["herdr_code"], "pane_not_found");

    let refused =
        herdr_client::ApiError::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
    assert_eq!(
        map_transport_error(&refused).code,
        ApiErrorCode::RuntimeOffline
    );
    assert_eq!(
        map_transport_error(&herdr_client::ApiError::Timeout).code,
        ApiErrorCode::OutcomeUnknown
    );
    assert_eq!(
        map_transport_error(&herdr_client::ApiError::Herdr {
            code: "tab_not_found".into(),
            message: "m".into()
        })
        .code,
        ApiErrorCode::TargetStale
    );
}

#[test]
fn capability_list_has_no_unsupported_options() {
    let caps = capabilities();
    for absent in [
        "pane.close:keep",
        "tab.close:keep",
        "workspace.close:keep",
        "pane.split:existing",
        "tab.create:existing",
        "terminal.create:unplaced",
        "terminal.unplace",
        "terminal.remove",
        // Herdr removes only an open linked worktree, and keeps an empty
        // label as empty.
        "worktree.remove:path",
        "workspace.rename:auto",
        "tab.rename:auto",
        // Herdr itself moves a pane only right of or below a pane of
        // another tab, and swaps only within one tab.
        "pane.move:same_tab",
        "pane.move:left_up",
        "pane.swap:cross_tab",
    ] {
        assert!(!caps.iter().any(|c| c == absent), "{absent}");
    }
    // The worktree-group options (workspace.move_block, close_group) and
    // the moves composed from several Herdr commands.
    for present in [
        "workspace.close:group",
        "workspace.move:group",
        "pane.zoom",
        "pane.move:other_workspace",
        "pane.move:composed_left_up",
        "pane.move:composed_same_tab",
        "pane.move:composed_same_tab_left_up",
    ] {
        assert!(caps.iter().any(|c| c == present), "{present}");
    }
    // Every entry is a known management kind (with an option, its bare kind
    // is listed too), the worktree.list read or terminal views.
    for c in &caps {
        let (kind, opt) = yahui_protocol::command::split_capability(c);
        if opt.is_some() {
            assert!(caps.iter().any(|k| k == kind), "{c} without {kind}");
        }
        let known = yahui_protocol::command::CommandKind::from(kind).is_known();
        assert!(
            known
                || c == "worktree.list"
                || c == yahui_source::backend::TERMINAL_VIEW_CAPABILITY
                || c == yahui_source::backend::AGENT_INPUT_CAPABILITY
                || c == yahui_source::backend::AGENT_PASTE_CAPABILITY,
            "{c}"
        );
    }
    assert!(caps
        .iter()
        .any(|c| c == yahui_source::backend::TERMINAL_VIEW_CAPABILITY));
}

#[test]
fn input_errors_split_refusals_from_unknown_outcomes() {
    use herdr_client::ApiError as H;
    let herdr = |code: &str| H::Herdr { code: code.into(), message: "m".into() };
    let reason = |e: &ApiError| e.details.as_ref().and_then(|d| d.get("reason")).and_then(|v| v.as_str()).map(str::to_owned);
    let e = map_input_error(&herdr("agent_blocked"));
    assert_eq!((e.code.as_str(), reason(&e).as_deref()), ("agent_blocked", Some("at_terminal_prompt")));
    let e = map_input_error(&herdr("agent_not_ready"));
    assert_eq!(reason(&e).as_deref(), Some("not_ready"));
    let e = map_input_error(&herdr("agent_not_found"));
    assert_eq!((e.code.as_str(), reason(&e).as_deref()), ("binding_changed", Some("binding_changed")));
    // A failed submission may have typed part of it.
    assert_eq!(map_input_error(&herdr("agent_prompt_failed")).code.as_str(), "outcome_unknown");
    assert_eq!(map_input_error(&H::Timeout).code.as_str(), "outcome_unknown");
    assert_eq!(map_input_error(&H::NoResponse).code.as_str(), "outcome_unknown");
    let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    assert_eq!(map_input_error(&H::Io(refused)).code.as_str(), "runtime_offline");
}

/// Every agent Yahui can start has a Herdr kind whose executable is the
/// one the launch definition names; names follow `kind`, `kind-2`…
#[test]
fn launchable_agents_have_herdr_kinds_and_names() {
    for (agent, launch) in yahui_agents::launch::launchable() {
        let kind = herdr_kind(agent.kind).unwrap_or_else(|| panic!("no herdr kind for {}", agent.kind));
        assert_eq!(kind, launch.executable, "herdr types its own executable for {kind}");
    }
    assert_eq!(herdr_kind("gemini"), None);
    assert_eq!(agent_name("claude", &[]), "claude");
    assert_eq!(agent_name("claude", &["claude", "claude-2", "codex"]), "claude-3");
    assert_eq!(agent_name("codex", &["claude"]), "codex");
}

#[test]
fn launch_errors_split_refusals_from_unknown_outcomes() {
    use herdr_client::ApiError as H;
    let herdr = |code: &str| H::Herdr { code: code.into(), message: "m".into() };
    let reason = |e: &ApiError| e.details.as_ref().and_then(|d| d.get("reason")).and_then(|v| v.as_str()).map(str::to_owned);
    for busy in ["agent_pane_busy", "agent_start_input_failed"] {
        let e = map_launch_error(&herdr(busy));
        assert_eq!((e.code.as_str(), reason(&e).as_deref()), ("capability_unavailable", Some("terminal_busy")), "{busy}");
    }
    let e = map_launch_error(&herdr("unsupported_agent_kind"));
    assert_eq!((e.code.as_str(), reason(&e).as_deref()), ("command_not_supported", Some("agent_unknown")));
    assert_eq!(map_launch_error(&herdr("agent_pane_not_found")).code.as_str(), "target_stale");
    assert_eq!(map_launch_error(&herdr("invalid_agent_argument")).code.as_str(), "command_not_supported");
    // Sent and not answered: it may have been typed.
    assert_eq!(map_launch_error(&H::Timeout).code.as_str(), "outcome_unknown");
    assert_eq!(map_launch_error(&H::NoResponse).code.as_str(), "outcome_unknown");
    let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    assert_eq!(map_launch_error(&H::Io(refused)).code.as_str(), "runtime_offline");
}

#[test]
fn workspaces_tabs_and_panes_carry_herdrs_own_ids() {
    // `extra.native_id`: Herdr's public IDs as its CLI takes them (Copy Herdr Address).
    let snap = snapshot();
    let n = map_snapshot(&snap, &inputs(&snap)).unwrap();
    let ids = |v: Vec<&Map<String, Value>>| {
        v.into_iter()
            .map(|e| e["native_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(n.workspaces.iter().map(|w| &w.extra).collect()), ["w1", "w2"]);
    assert_eq!(ids(n.tabs.iter().map(|t| &t.extra).collect()), ["w1:t1", "w1:t2", "w2:t1"]);
    assert_eq!(
        ids(n.panes.iter().map(|p| &p.extra).collect()),
        ["w1:p1", "w1:p2", "w1:p3", "w1:p4", "w2:p1"]
    );
}

/// A workspace's directory (`root`) is Herdr's: the cwd Herdr reports for the
/// root pane of its first tab, the directory its automatic label follows. A
/// workspace made in the home directory whose root pane cd's into a project
/// leaves home, and comes back with the next `cd ~`; the other panes and tabs
/// (even the active one) do not count.
#[test]
fn workspace_root_is_the_first_tabs_root_pane_cwd_and_follows_it() {
    const HOME: &str = "/Users/example";
    // w1: tab t1 = p1 (root) | p2, tab t2 = p3 (active). w2: one pane.
    let snap = |p1: &str, label: &str| -> SessionSnapshot {
        serde_json::from_value(json!({
            "version": "0.9.5", "protocol": 22,
            "workspaces": [
                {"workspace_id": "w1", "number": 1, "label": label, "focused": true,
                 "pane_count": 3, "tab_count": 2, "active_tab_id": "w1:t2", "agent_status": "unknown"},
                {"workspace_id": "w2", "number": 2, "label": "proj", "focused": false,
                 "pane_count": 1, "tab_count": 1, "active_tab_id": "w2:t1", "agent_status": "unknown"}
            ],
            "tabs": [
                {"tab_id": "w1:t1", "workspace_id": "w1", "number": 1, "label": "1", "focused": false,
                 "pane_count": 2, "agent_status": "unknown"},
                {"tab_id": "w1:t2", "workspace_id": "w1", "number": 2, "label": "2", "focused": true,
                 "pane_count": 1, "agent_status": "unknown"},
                {"tab_id": "w2:t1", "workspace_id": "w2", "number": 1, "label": "1", "focused": false,
                 "pane_count": 1, "agent_status": "unknown"}
            ],
            "panes": [
                pane("w1:p1", "term_a", "w1:t1", json!({"cwd": p1})),
                pane("w1:p2", "term_b", "w1:t1", json!({"cwd": "/Users/example/src/other"})),
                pane("w1:p3", "term_c", "w1:t2", json!({"cwd": HOME})),
                pane("w2:p1", "term_d", "w2:t1", json!({"cwd": "/Users/example/src/proj"}))
            ],
            "layouts": [], "agents": []
        }))
        .unwrap()
    };
    let mut i = MapInputs::default();
    i.layouts.insert(
        "w1:t1".into(),
        serde_json::from_value::<LayoutDescription>(json!({
            "workspace_id": "w1", "tab_id": "w1:t1", "zoomed": false, "focused_pane_id": "w1:p2",
            "root": {"type": "split", "direction": "right", "ratio": 0.5,
                "first": {"type": "pane", "pane_id": "w1:p1"},
                "second": {"type": "pane", "pane_id": "w1:p2"}}
        }))
        .unwrap()
        .root,
    );
    let roots = |s: SessionSnapshot| -> Vec<Option<String>> {
        map_snapshot(&s, &i)
            .unwrap()
            .workspaces
            .into_iter()
            .map(|w| w.root)
            .collect()
    };
    let some = |d: &str| Some(d.to_owned());

    // Made in the home directory (Herdr labels it `~`).
    assert_eq!(
        roots(snap(HOME, "~")),
        [some(HOME), some("/Users/example/src/proj")]
    );
    // Its root pane cd'ed into a project (OSC 7 or the shell's cwd): Herdr's
    // label becomes the project's, and so does the directory.
    assert_eq!(
        roots(snap("/Users/example/src/app", "app")),
        [
            some("/Users/example/src/app"),
            some("/Users/example/src/proj")
        ]
    );
    // Back home; a hand-set label does not change the directory.
    assert_eq!(
        roots(snap(HOME, "notes")),
        [some(HOME), some("/Users/example/src/proj")]
    );
}
