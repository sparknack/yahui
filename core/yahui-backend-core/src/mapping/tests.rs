//! Table-driven mapping tests: arrangements built by hc-backend's own
//! `arrange()` from a document and terminal records, mapped, then run
//! through the engine's ID derivation and `CatalogState` validation.

use super::*;
use hc_backend::document::classify;
use hc_backend::terminals::{Record, Terminals};
use serde_json::{json, Value};
use yahui_protocol::catalog::{Backend as Kind, CatalogSnapshot, CatalogState, Freshness, Runtime};
use yahui_protocol::MachineId;
use yahui_source::ids::IdDeriver;

const HOME: &str = "/home/u";

fn term(address: &str) -> Value {
    json!({
        "address": address, "argv": ["sh"], "cols": 80, "rows": 24, "created_ms": 1,
        "cwd": "/home/u/proj", "labels": {}, "pid": 10, "screen": "exact", "state": "live"
    })
}

fn with(mut v: Value, k: &str, x: Value) -> Value {
    v[k] = x;
    v
}

fn labeled(address: &str, space: &str, tab: Option<&str>) -> Value {
    let mut v = term(address);
    v["labels"]["herdr.space"] = space.into();
    if let Some(t) = tab {
        v["labels"]["herdr.tab"] = t.into();
    }
    v
}

fn finished(address: &str, reason: &str) -> Value {
    let mut v = term(address);
    v["state"] = "finished".into();
    v["reason"] = reason.into();
    v["exit_code"] = 0.into();
    v["pid"] = Value::Null;
    v
}

fn terminals(list: Vec<Value>) -> Terminals {
    list.into_iter()
        .map(|v| serde_json::from_value::<Record>(v).unwrap())
        .map(|t| (t.address.clone(), t))
        .collect()
}

fn block(id: &str, terminal: &str) -> Value {
    json!({"id": id, "type": "block", "content": {"terminal": terminal}})
}

fn snap(doc: Value, terms: Vec<Value>) -> hc_backend::Snapshot {
    hc_backend::Snapshot {
        connected: true,
        terminals: terminals(terms),
        document: hc_backend::DocSnapshot {
            state: classify(doc),
            version: 1,
        },
        ..Default::default()
    }
}

/// Maps, derives public IDs as the engine does, and validates.
fn mapped(s: &hc_backend::Snapshot) -> (NativeSnapshot, CatalogState) {
    let a = view(s, HOME);
    let mut st = Statuses::new();
    observe_statuses(&mut st, &a, "2026-01-01T00:00:00Z");
    let native = map_arrangement(&a, &a.document, &st);
    let d = IdDeriver::new(&[7; 32], MachineId::from("m_x"));
    let rt = d.runtime_id("herdr-core", "default");
    let (m, _) = yahui_source::idmap::map_snapshot(&d, &rt, native.clone());
    let runtime = Runtime {
        id: rt.clone(),
        machine_id: MachineId::from("m_x"),
        backend: Kind::HerdrCore,
        session_name: "default".into(),
        epoch: "e".into(),
        revision: 0.into(),
        freshness: Freshness::Live,
        observed_at: "2026-01-01T00:00:00Z".into(),
        capabilities: hc_backend::capabilities(&a.document),
        launchers: Vec::new(),
        backend_version: None,
        extra: Map::new(),
    };
    let state = CatalogState::from_snapshot(CatalogSnapshot {
        machine_id: MachineId::from("m_x"),
        revision: 0.into(),
        home: None,
        runtimes: vec![runtime],
        workspaces: m.workspaces,
        tabs: m.tabs,
        panes: m.panes,
        terminals: m.terminals,
    })
    .unwrap_or_else(|e| panic!("the engine would refuse this snapshot: {e:?}\n{native:#?}"));
    state.validate().unwrap();
    (native, state)
}

fn tab<'a>(n: &'a NativeSnapshot, id: &str) -> &'a Tab {
    n.tabs
        .iter()
        .find(|t| t.id.as_str() == id)
        .unwrap_or_else(|| panic!("no tab {id}: {n:#?}"))
}

fn pane_ids(t: &Tab) -> Vec<&str> {
    t.pane_ids.iter().map(|p| p.as_str()).collect()
}

fn terminal<'a>(n: &'a NativeSnapshot, id: &str) -> &'a Terminal {
    n.terminals
        .iter()
        .find(|t| t.id.as_str() == id)
        .unwrap_or_else(|| panic!("no terminal {id}"))
}

/// `(H r a b)` / `(V r a b)` / pane id, ratios to two decimals.
fn shape(l: &PaneLayout) -> String {
    match l {
        PaneLayout::Pane { pane_id } => pane_id.to_string(),
        PaneLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => format!(
            "({} {:.2} {} {})",
            if *axis == Axis::Horizontal { "H" } else { "V" },
            ratio,
            shape(first),
            shape(second)
        ),
    }
}

#[test]
fn n_ary_rows_and_columns_become_right_nested_splits() {
    // A row of three (weights 1, 2, 1) whose middle child is a column of
    // three equal panes; a stack shows its active child.
    let doc = json!({"spaces": [{"id": "s1", "name": "Work", "folder": "/home/u/proj", "tabs": [
        {"id": "tb1", "name": "", "root": {"id": "tb1", "type": "row", "children": [
            with(block("p1", "t1"), "size", json!({"weight": 1})),
            {"id": "c1", "type": "column", "size": {"weight": 2}, "children": [
                block("p2", "t2"), block("p3", "t3"), block("p4", "t4")]},
            with(block("p5", "t5"), "size", json!({"px": 300}))]}},
        {"id": "tb2", "name": "stacked", "root": {"id": "tb2", "type": "row", "children": [
            {"id": "st", "type": "stack", "active": "p7", "children": [block("p6", "t6"), block("p7", "t7")]}]}}
    ]}]});
    let terms = (1..=7).map(|i| term(&format!("t{i}"))).collect();
    let (n, _) = mapped(&snap(doc, terms));
    let t1 = tab(&n, "tb1");
    assert_eq!(
        shape(t1.layout.as_ref().unwrap()),
        "(H 0.25 p1 (H 0.67 (V 0.33 p2 (V 0.50 p3 p4)) p5))",
        "first child against the rest, ratios from weights (pixels count as weight 1)"
    );
    assert_eq!(pane_ids(t1), ["p1", "p2", "p3", "p4", "p5"], "depth-first");
    assert_eq!(t1.label, "1", "unnamed tab: its place");
    let t2 = tab(&n, "tb2");
    assert_eq!(t2.label, "stacked");
    assert_eq!(
        shape(t2.layout.as_ref().unwrap()),
        "p7",
        "a stack shows its active child"
    );
    assert_eq!(
        t2.extra["untiled_panes"],
        json!([{"floating": false, "title": null, "content": "terminal"}])
    );
    assert!(
        !n.panes.iter().any(|p| p.id.as_str() == "p6"),
        "the hidden stack child is not a catalog pane"
    );
    assert_eq!(n.terminals.len(), 7, "its terminal is still listed");
    let w = &n.workspaces[0];
    assert_eq!(
        (w.label.as_str(), w.order, w.extra["folder"].as_str()),
        ("Work", 0, Some("/home/u/proj"))
    );
    assert_eq!(w.extra["origin"], "document");
}

#[test]
fn non_terminal_panes_are_other_with_the_mod_name() {
    let doc = json!({"spaces": [{"id": "s1", "name": "", "folder": "/home/u", "tabs": [
        {"id": "tb1", "root": {"id": "tb1", "type": "row", "children": [
            block("p1", "t1"),
            {"id": "p2", "type": "block", "title": "Files", "content": {"mod": "files"}},
            {"id": "p3", "type": "block", "content": {"tab": "tb9"}}]}}]}]});
    let (n, _) = mapped(&snap(doc, vec![term("t1")]));
    let p2 = n.panes.iter().find(|p| p.id.as_str() == "p2").unwrap();
    assert_eq!(
        p2.content,
        PaneContent::Other {
            r#type: "files".into()
        }
    );
    assert_eq!(
        (p2.title.as_deref(), p2.extra["content_kind"].as_str()),
        (Some("Files"), Some("mod"))
    );
    let p3 = n.panes.iter().find(|p| p.id.as_str() == "p3").unwrap();
    assert_eq!(
        p3.content,
        PaneContent::Other {
            r#type: "tab".into()
        }
    );
    assert_eq!(pane_ids(tab(&n, "tb1")), ["p1", "p2", "p3"]);
    // An unnamed workspace in the home folder is `~` (herdr-app).
    assert_eq!(
        n.workspaces[0].label, "proj",
        "named after its first terminal's folder"
    );
}

#[test]
fn unplaced_children_and_finished_terminals_are_all_listed() {
    let doc = json!({"spaces": [{"id": "s1", "name": "W", "folder": "/home/u", "tabs": [
        {"id": "tb1", "root": {"id": "tb1", "type": "row", "children": [
            block("p1", "t1"), block("p2", "t2"), block("p3", "t3")]}}]}]});
    let terms = vec![
        term("t1"),
        finished("t2", "server_stop"), // keeps its pane (herdr-app `checked_closed`)
        finished("t3", "exited"),      // its pane is stale: dropped from the view
        term("t4"),                    // unplaced
        with(term("t5"), "parent", json!("t1")), // child of a placed terminal
        with(term("t6"), "parent", json!("mac/t3")), // parent on another machine
        with(term("t7"), "parent", json!("t99")), // parent gone
        finished("t8", "killed"),      // finished, never placed
    ];
    let (n, st) = mapped(&snap(doc, terms));
    assert_eq!(pane_ids(tab(&n, "tb1")), ["p1", "p2"]);
    assert_eq!(terminal(&n, "t2").lifecycle, Lifecycle::Finished);
    assert_eq!(terminal(&n, "t2").extra["end_reason"], "server_stop");
    assert_eq!(
        terminal(&n, "t3").lifecycle,
        Lifecycle::Finished,
        "listed until terminal.remove"
    );
    assert_eq!(n.terminals.len(), 8);
    assert_eq!(
        terminal(&n, "t5")
            .parent_terminal_id
            .as_ref()
            .map(|p| p.as_str()),
        Some("t1")
    );
    assert_eq!(terminal(&n, "t6").parent_terminal_id, None);
    assert_eq!(terminal(&n, "t6").extra["remote_parent"], "mac/t3");
    assert_eq!(
        terminal(&n, "t7")
            .parent_terminal_id
            .as_ref()
            .map(|p| p.as_str()),
        Some("t99")
    );
    assert_eq!(st.terminals().count(), 8);
    assert!(n.panes.iter().all(|p| p.content.terminal_id().is_some()));
}

#[test]
fn a_missing_document_shows_label_adoption_with_synthesized_ids_and_rows() {
    let terms = vec![
        labeled("t1", "sp1", Some("tbA")),
        labeled("t2", "sp1", Some("tbA")),
        labeled("t3", "sp1", None),
        labeled("t4", "sp2", Some("tbB")),
        finished("t5", "exited"),
    ];
    let s = snap(Value::Null, terms);
    let (n, _) = mapped(&s);
    assert_eq!(
        n.workspaces
            .iter()
            .map(|w| w.id.as_str())
            .collect::<Vec<_>>(),
        ["sp1", "sp2"]
    );
    assert!(n.workspaces.iter().all(|w| w.extra["origin"] == "labels"));
    let a = tab(&n, "tbA");
    assert_eq!(pane_ids(a), ["p-t1", "p-t2"]);
    assert_eq!(
        shape(a.layout.as_ref().unwrap()),
        "(H 0.50 p-t1 p-t2)",
        "the rows hc-backend would write first"
    );
    assert_eq!(
        pane_ids(tab(&n, "tb-t3")),
        ["p-t3"],
        "no herdr.tab: a synthesized tab"
    );
    assert_eq!(n.workspaces[0].label, "proj");
    // The same terminals once the document records them: the same ids.
    let doc = json!({"spaces": [{"id": "sp1", "name": "", "folder": "/home/u/proj", "tabs": [
        {"id": "tbA", "name": "", "root": {"id": "tbA", "type": "row", "children": [
            block("p-t1", "t1"), block("p-t2", "t2")]}}]}]});
    let (n2, _) = mapped(&snap(
        doc,
        s.terminals
            .values()
            .map(|t| serde_json::to_value(t).unwrap())
            .collect(),
    ));
    let ids = |n: &NativeSnapshot| {
        let mut v: Vec<String> = n
            .panes
            .iter()
            .map(|p| format!("{}/{}/{}", p.workspace_id, p.tab_id, p.id))
            .collect();
        v.sort();
        v
    };
    assert_eq!(ids(&n), ids(&n2));
}

#[test]
fn a_document_not_understood_is_shown_from_labels_and_shrinks_capabilities() {
    let doc = json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"id": "t", "type": "grid"}}]}]});
    let s = snap(doc, vec![labeled("t1", "sp1", Some("tb1")), term("t2")]);
    assert!(matches!(s.document.state.kind(), DocKind::NotUnderstood(_)));
    let (n, _) = mapped(&s);
    assert_eq!(pane_ids(tab(&n, "tb1")), ["p-t1"]);
    assert_eq!(n.tabs[0].extra["origin"], "labels");
    let full = hc_backend::capabilities(&DocKind::Missing);
    let caps = hc_backend::capabilities(&s.document.state.kind());
    assert!(caps.len() < full.len());
    for k in ["pane.split", "workspace.rename", "pane.close:keep"] {
        assert!(!caps.iter().any(|c| c == k), "{k}");
    }
    for k in [
        "workspace.create",
        "terminal.create",
        "terminal.create:unplaced",
        "terminal.end",
        "worktree.list",
    ] {
        assert!(caps.iter().any(|c| c == k), "{k}");
    }
    // The same pane id in two tabs is ambiguous to herdr-app: not understood.
    let dup = json!({"spaces": [{"id": "s", "tabs": [
        {"id": "a", "root": {"id": "a", "type": "row", "children": [block("p", "t1")]}},
        {"id": "b", "root": {"id": "b", "type": "row", "children": [block("p", "t2")]}}]}]});
    let s = snap(dup, vec![term("t1"), term("t2")]);
    assert!(matches!(s.document.state.kind(), DocKind::NotUnderstood(_)));
    mapped(&s);
}

#[test]
fn empty_tabs_and_floating_panes() {
    let doc = json!({"spaces": [{"id": "s1", "name": "W", "folder": "/home/u", "tabs": [
        {"id": "tb1", "name": "empty"},
        {"id": "tb2", "name": "empty row", "root": {"id": "tb2", "type": "row", "children": []}},
        {"id": "tb3", "root": {"id": "tb3", "type": "row",
            "floating": [{"id": "f1", "content": {"mod": "team"}, "edge": "left"}],
            "children": [block("p1", "t1")]}},
        {"id": "tb4", "root": {"id": "tb4", "type": "row", "children": [block("p2", "t2")]},
            "floating": [{"pane": block("pf", "t3")}]}]}]});
    let (n, _) = mapped(&snap(doc, vec![term("t1"), term("t2"), term("t3")]));
    for id in ["tb1", "tb2"] {
        let t = tab(&n, id);
        assert_eq!(
            (t.layout.as_ref(), t.pane_ids.len()),
            (None, 0),
            "{id} is an empty tab"
        );
    }
    assert_eq!(pane_ids(tab(&n, "tb3")), ["p1"]);
    assert_eq!(
        tab(&n, "tb3").extra["untiled_panes"],
        json!([{"floating": true, "title": null, "content": "team"}])
    );
    assert_eq!(pane_ids(tab(&n, "tb4")), ["p2"]);
    assert_eq!(
        tab(&n, "tb4").extra["untiled_panes"][0]["content"],
        "terminal"
    );
    assert_eq!(n.terminals.len(), 3);
}

#[test]
fn status_agent_and_title() {
    let mut t1 = term("t1");
    t1["status"] = json!({"state": "blocked", "kind": "permission", "app": "claude", "msg": "allow?", "title": "", "progress": 40});
    t1["title"] = "vim x".into();
    t1["name"] = "work".into();
    t1["foreground"] =
        json!({"pid": 11, "name": "vim", "argv": ["vim"], "cwd": "/home/u/proj/src"});
    let mut t2 = term("t2");
    t2["status"] = json!({"state": "thinking"});
    let s = snap(Value::Null, vec![t1, t2, term("t3")]);
    let a = view(&s, HOME);
    let mut st = Statuses::new();
    observe_statuses(&mut st, &a, "T1");
    let n = map_arrangement(&a, &a.document, &st);
    let x = terminal(&n, "t1");
    let status = x.status.as_ref().unwrap();
    assert_eq!(
        (
            status.state.as_str(),
            status.reason.as_deref(),
            &status.source,
            status.observed_at.as_str()
        ),
        (
            "blocked",
            Some("permission"),
            &StatusSource::ProgramReported,
            "T1"
        )
    );
    assert_eq!(
        (
            status.extra["message"].as_str(),
            status.extra["progress"].as_u64()
        ),
        (Some("allow?"), Some(40))
    );
    let agent = x.agent.as_ref().unwrap();
    assert_eq!(
        (agent.kind.as_str(), &agent.identified_by),
        ("claude", &IdentifiedBy::SelfReported)
    );
    assert_eq!(x.title.as_deref(), Some("vim x"));
    assert_eq!(
        x.cwd.as_deref(),
        Some("/home/u/proj/src"),
        "where it works now"
    );
    assert_eq!(x.extra["start_cwd"], "/home/u/proj");
    assert_eq!(x.extra["name"], "work");
    let y = terminal(&n, "t2");
    assert_eq!(
        y.status.as_ref().unwrap().state,
        "thinking",
        "kept verbatim"
    );
    assert_eq!(y.agent, None, "no app reported: no agent, no guessing");
    assert_eq!(terminal(&n, "t3").status, None);
    // observed_at stays while (state, reason) does.
    observe_statuses(&mut st, &a, "T2");
    assert_eq!(map_arrangement(&a, &a.document, &st), n);
}

#[test]
fn errors_get_yahui_codes() {
    use yahui_protocol::ApiErrorCode as C;
    let core = |kind: &str| {
        ApiError::new(C::from(kind), "x", Retry::Never)
            .with_details(json!({"backend_kind": kind}).as_object().unwrap().clone())
    };
    for (kind, code) in [
        ("not_found", "target_stale"),
        ("live", "invalid_input"),
        ("finished", "invalid_input"),
        ("spawn_failed", "invalid_input"),
        ("unavailable", "runtime_offline"),
        ("conflict", "layout_conflict"),
        ("name_taken", "name_taken"),
    ] {
        let e = map_error(core(kind));
        assert_eq!(e.code.as_str(), code, "{kind}");
        assert_eq!(e.details.as_ref().unwrap()["backend_kind"], kind);
    }
    let own = ApiError::new(C::LayoutConflict, "x", Retry::AfterResync);
    assert_eq!(map_error(own.clone()), own);
    assert_eq!(
        map_error(ApiError::new(C::WorktreeDirty, "x", Retry::UserAction)).code,
        C::WorktreeDirty
    );
}

/// A space's directory (`root`) is the one its automatic name follows (hc-backend `place`): its first
/// terminal's live folder (the foreground program's, a shell after `cd`), else the folder it was made in.
#[test]
fn workspace_root_is_the_first_terminals_live_folder_else_the_space_folder() {
    let doc = json!({"spaces": [
        {"id": "s1", "name": "", "folder": HOME, "tabs": [
            {"id": "tb1", "root": {"id": "tb1", "type": "row", "children": [block("p1", "t1"), block("p2", "t2")]}}]},
        {"id": "s2", "name": "", "folder": "/home/u/made", "tabs": [
            {"id": "tb2", "root": {"id": "tb2", "type": "row", "children": []}}]}
    ]});
    let shell = |cwd: &str| {
        let mut t = with(term("t1"), "cwd", HOME.into());
        t["foreground"] = json!({"pid": 10, "name": "sh", "argv": ["sh"], "cwd": cwd});
        t
    };
    let roots = |t1: Value| -> Vec<(String, Option<String>)> {
        let (n, _) = mapped(&snap(doc.clone(), vec![t1, term("t2")]));
        n.workspaces
            .into_iter()
            .map(|w| (w.label, w.root))
            .collect()
    };
    let some = |d: &str| Some(d.to_owned());
    assert_eq!(
        roots(shell(HOME)),
        [
            ("~".into(), some(HOME)),
            ("made".into(), some("/home/u/made"))
        ]
    );
    // `cd proj` in the first terminal: the name and the directory follow it.
    assert_eq!(
        roots(shell("/home/u/proj"))[0],
        ("proj".into(), some("/home/u/proj"))
    );
    assert_eq!(roots(shell(HOME))[0], ("~".into(), some(HOME)));
}
