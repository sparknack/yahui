mod common;

use common::fixture;
use serde_json::{json, Value};
use yahui_protocol::catalog::*;

fn snapshot() -> CatalogSnapshot {
    serde_json::from_value(fixture("catalog_snapshot.json")).unwrap()
}

fn state() -> CatalogState {
    CatalogState::from_snapshot(snapshot()).unwrap()
}

fn patch(base: &str, rev: &str, upserts: Value, deletes: Value) -> CatalogPatch {
    serde_json::from_value(json!({
        "machine_id": "machine-1", "base_revision": base, "revision": rev,
        "upserts": upserts, "deletes": deletes
    }))
    .unwrap()
}

fn leaf(id: &str) -> Value {
    json!({"kind": "pane", "pane_id": id})
}

fn split(axis: &str, ratio: f64, a: Value, b: Value) -> Value {
    json!({"kind": "split", "axis": axis, "ratio": ratio, "first": a, "second": b})
}

fn tab(id: &str, ws: &str, pane_ids: &[&str], layout: Value) -> Value {
    json!({"id": id, "workspace_id": ws, "label": id, "order": 0, "pane_ids": pane_ids, "layout": layout, "revision": "1"})
}

fn pane(id: &str, rt: &str, ws: &str, tab: &str, terminal: &str) -> Value {
    json!({"id": id, "runtime_id": rt, "workspace_id": ws, "tab_id": tab, "title": null,
           "content": {"kind": "terminal", "terminal_id": terminal}, "revision": "1"})
}

fn terminal(id: &str, rt: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "runtime_id": rt, "lifecycle": "live", "parent_terminal_id": parent, "cwd": null,
           "title": null, "status": null, "agent": null, "active_conversation_id": null,
           "chat_binding": {"state": "unavailable", "revision": "0", "reason": "no_agent"},
           "write_gate": "free", "transcript_state": "unsupported", "capabilities": [], "revision": "1"})
}

fn ids<'a, T: 'a>(items: impl IntoIterator<Item = &'a T>, id: impl Fn(&T) -> &str) -> Vec<String> {
    items.into_iter().map(|x| id(x).to_owned()).collect()
}

/// Applies a patch that must fail and checks that nothing changed.
fn rejected(s: &mut CatalogState, p: &CatalogPatch) -> CatalogError {
    let before = s.clone();
    let err = s.apply_patch(p).unwrap_err();
    assert_eq!(*s, before, "state must be unchanged after {err}");
    assert!(err.requires_resync());
    err
}

#[test]
fn snapshot_installs() {
    let s = state();
    assert_eq!(s.revision().as_str(), "41");
    assert_eq!(s.runtimes().count(), 2);
    assert_eq!(s.terminals().count(), 5);
    assert_eq!(
        s.tab("tab-1")
            .unwrap()
            .layout
            .as_ref()
            .unwrap()
            .leaves()
            .len(),
        2
    );
    // Snapshot export re-imports to the same state.
    assert_eq!(CatalogState::from_snapshot(s.to_snapshot()).unwrap(), s);
}

#[test]
fn home_is_optional_and_survives_patches() {
    // An older source does not send `home`: it still parses, and re-encodes without it.
    let old: CatalogSnapshot =
        serde_json::from_value(json!({"machine_id": "m", "revision": "0"})).unwrap();
    assert_eq!(old.home, None);
    assert!(serde_json::to_value(&old).unwrap().get("home").is_none());
    assert_eq!(CatalogState::from_snapshot(old).unwrap().home(), None);

    // A newer source's home is kept by the state, through patches and export.
    let mut s = state();
    assert_eq!(s.home(), Some("/home/dev"));
    s.apply_patch(&patch("41", "42", json!({}), json!([]))).unwrap();
    assert_eq!(s.revision().as_str(), "42");
    assert_eq!(s.home(), Some("/home/dev"));
    assert_eq!(s.to_snapshot().home.as_deref(), Some("/home/dev"));
}

#[test]
fn empty_snapshot_installs() {
    let s: CatalogSnapshot =
        serde_json::from_value(json!({"machine_id": "m", "revision": "0"})).unwrap();
    let st = CatalogState::from_snapshot(s).unwrap();
    assert!(st.unplaced_terminals(None).is_empty());
}

#[test]
fn unplaced_terminals_and_children() {
    let s = state();
    // term-3: no pane, no parent. term-4/term-5 have parents (term-5's is on another machine).
    assert_eq!(
        ids(s.unplaced_terminals(None), |t| t.id.as_str()),
        ["term-3"]
    );
    assert_eq!(
        ids(s.unplaced_terminals(Some("rt-core")), |t| t.id.as_str()),
        ["term-3"]
    );
    assert!(s.unplaced_terminals(Some("rt-herdr")).is_empty());
    assert_eq!(ids(s.children_of("term-1"), |t| t.id.as_str()), ["term-4"]);
    assert_eq!(
        ids(s.children_of("term-on-machine-2"), |t| t.id.as_str()),
        ["term-5"]
    );
    assert!(s.children_of("term-3").is_empty());
    assert_eq!(
        ids(s.panes_of_terminal("term-1"), |p| p.id.as_str()),
        ["pane-1"]
    );
}

#[test]
fn panes_with_non_terminal_content() {
    let s = state();
    let p3 = s.pane("pane-3").unwrap();
    assert_eq!(
        p3.content,
        PaneContent::Other {
            r#type: "diff".into()
        }
    );
    assert!(p3.content.terminal_id().is_none());
    assert!(matches!(
        s.pane("pane-4").unwrap().content,
        PaneContent::Unknown(_)
    ));
}

#[test]
fn patch_removes_pane() {
    let mut s = state();
    let ev: WatchEvent =
        serde_json::from_value(fixture("messages/catalog_patch_event.json")["params"].clone())
            .unwrap();
    let WatchEventData::CatalogPatch(p) = ev.typed().unwrap() else {
        panic!()
    };
    s.apply_patch(&p).unwrap();
    assert_eq!(s.revision().as_str(), "42");
    assert!(s.pane("pane-2").is_none());
    assert!(s.terminal("term-2").is_none());
    assert_eq!(
        s.tab("tab-1").unwrap().pane_ids,
        vec![PaneId::from("pane-1")]
    );
}

use yahui_protocol::PaneId;

#[test]
fn patch_adds_pane_with_new_terminal() {
    let mut s = state();
    let layout = split(
        "horizontal",
        0.5,
        leaf("pane-1"),
        split("vertical", 0.3, leaf("pane-2"), leaf("pane-5")),
    );
    let p = patch(
        "41",
        "42",
        json!({
            "tabs": [tab("tab-1", "ws-1", &["pane-1", "pane-2", "pane-5"], layout)],
            "panes": [pane("pane-5", "rt-herdr", "ws-1", "tab-1", "term-6")],
            "terminals": [terminal("term-6", "rt-herdr", None)]
        }),
        json!([]),
    );
    s.apply_patch(&p).unwrap();
    assert_eq!(s.panes_of_terminal("term-6").len(), 1);
    assert_eq!(s.tab("tab-1").unwrap().pane_ids.len(), 3);
}

#[test]
fn patch_moves_pane_to_new_tab_keeping_id() {
    let mut s = state();
    let p = patch(
        "41",
        "42",
        json!({
            "tabs": [tab("tab-1", "ws-1", &["pane-1"], leaf("pane-1")), tab("tab-3", "ws-1", &["pane-2"], leaf("pane-2"))],
            "panes": [pane("pane-2", "rt-herdr", "ws-1", "tab-3", "term-2")]
        }),
        json!([]),
    );
    s.apply_patch(&p).unwrap();
    assert_eq!(s.pane("pane-2").unwrap().tab_id.as_str(), "tab-3");
}

#[test]
fn patch_moves_pane_with_new_id_terminal_unchanged() {
    // Herdr: moving across workspaces changes the pane ID, the terminal stays.
    let mut s = state();
    let p = patch(
        "41",
        "42",
        json!({
            "workspaces": [{"id": "ws-3", "runtime_id": "rt-herdr", "label": "other", "order": 2,
                            "active_tab_id": null, "worktree": null, "branch": null, "revision": "1"}],
            "tabs": [tab("tab-1", "ws-1", &["pane-1"], leaf("pane-1")), tab("tab-4", "ws-3", &["pane-7"], leaf("pane-7"))],
            "panes": [pane("pane-7", "rt-herdr", "ws-3", "tab-4", "term-2")]
        }),
        json!([{"entity": "pane", "id": "pane-2"}]),
    );
    s.apply_patch(&p).unwrap();
    assert!(s.pane("pane-2").is_none());
    assert_eq!(
        ids(s.panes_of_terminal("term-2"), |p| p.id.as_str()),
        ["pane-7"]
    );
}

#[test]
fn patch_places_unplaced_terminal() {
    let mut s = state();
    let layout = split(
        "vertical",
        0.25,
        leaf("pane-3"),
        split("horizontal", 0.5, leaf("pane-4"), leaf("pane-8")),
    );
    let p = patch(
        "41",
        "42",
        json!({
            "tabs": [tab("tab-2", "ws-2", &["pane-3", "pane-4", "pane-8"], layout)],
            "panes": [pane("pane-8", "rt-core", "ws-2", "tab-2", "term-3")]
        }),
        json!([]),
    );
    s.apply_patch(&p).unwrap();
    assert!(s.unplaced_terminals(None).is_empty());
}

#[test]
fn base_revision_mismatch_requires_resync() {
    let mut s = state();
    let p = patch(
        "40",
        "42",
        json!({}),
        json!([{"entity": "pane", "id": "pane-2"}]),
    );
    let err = rejected(&mut s, &p);
    assert!(matches!(err, CatalogError::BaseRevisionMismatch { .. }));
}

#[test]
fn machine_mismatch_rejected() {
    let mut s = state();
    let mut p = patch("41", "42", json!({}), json!([]));
    p.machine_id = "machine-2".into();
    assert!(matches!(
        rejected(&mut s, &p),
        CatalogError::MachineMismatch { .. }
    ));
}

#[test]
fn integrity_violations_keep_old_state() {
    let cases: Vec<(&str, CatalogPatch)> = vec![
        (
            "delete terminal still shown in a pane",
            patch(
                "41",
                "42",
                json!({}),
                json!([{"entity": "terminal", "id": "term-1"}]),
            ),
        ),
        (
            "delete pane still in layout",
            patch(
                "41",
                "42",
                json!({}),
                json!([{"entity": "pane", "id": "pane-1"}]),
            ),
        ),
        (
            "delete workspace with tabs",
            patch(
                "41",
                "42",
                json!({}),
                json!([{"entity": "workspace", "id": "ws-1"}]),
            ),
        ),
        (
            "delete runtime with workspaces",
            patch(
                "41",
                "42",
                json!({}),
                json!([{"entity": "runtime", "id": "rt-core"}]),
            ),
        ),
        (
            "pane_ids differ from layout leaves",
            patch(
                "41",
                "42",
                json!({"tabs": [tab("tab-1", "ws-1", &["pane-1"], split("horizontal", 0.5, leaf("pane-1"), leaf("pane-2")))]}),
                json!([]),
            ),
        ),
        (
            "pane_ids in non depth-first order",
            patch(
                "41",
                "42",
                json!({"tabs": [tab("tab-1", "ws-1", &["pane-2", "pane-1"], split("horizontal", 0.5, leaf("pane-1"), leaf("pane-2")))]}),
                json!([]),
            ),
        ),
        (
            "duplicate leaf",
            patch(
                "41",
                "42",
                json!({"tabs": [tab("tab-1", "ws-1", &["pane-1", "pane-1"], split("horizontal", 0.5, leaf("pane-1"), leaf("pane-1")))]}),
                json!([{"entity": "pane", "id": "pane-2"}]),
            ),
        ),
        (
            "ratio out of range",
            patch(
                "41",
                "42",
                json!({"tabs": [tab("tab-1", "ws-1", &["pane-1", "pane-2"], split("horizontal", 1.0, leaf("pane-1"), leaf("pane-2")))]}),
                json!([]),
            ),
        ),
        (
            "tab in missing workspace",
            patch(
                "41",
                "42",
                json!({"tabs": [tab("tab-9", "ws-missing", &[], leaf("pane-x"))]}),
                json!([]),
            ),
        ),
        (
            "pane in missing tab",
            patch(
                "41",
                "42",
                json!({"panes": [pane("pane-9", "rt-herdr", "ws-1", "tab-missing", "term-1")]}),
                json!([]),
            ),
        ),
        (
            "pane not listed by its tab",
            patch(
                "41",
                "42",
                json!({"panes": [pane("pane-9", "rt-herdr", "ws-1", "tab-1", "term-1")]}),
                json!([]),
            ),
        ),
        (
            "pane workspace disagrees with tab",
            patch(
                "41",
                "42",
                json!({"panes": [pane("pane-1", "rt-herdr", "ws-2", "tab-1", "term-1")]}),
                json!([]),
            ),
        ),
        (
            "pane references missing terminal",
            patch(
                "41",
                "42",
                json!({"panes": [pane("pane-1", "rt-herdr", "ws-1", "tab-1", "term-missing")]}),
                json!([]),
            ),
        ),
        (
            "pane references terminal of another runtime",
            patch(
                "41",
                "42",
                json!({"panes": [pane("pane-1", "rt-herdr", "ws-1", "tab-1", "term-3")]}),
                json!([]),
            ),
        ),
        (
            "terminal in missing runtime",
            patch(
                "41",
                "42",
                json!({"terminals": [terminal("term-9", "rt-missing", None)]}),
                json!([]),
            ),
        ),
        (
            "runtime of another machine",
            patch(
                "41",
                "42",
                json!({"runtimes": [{"id": "rt-x", "machine_id": "machine-2", "backend": "herdr", "session_name": "s",
                "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "t", "capabilities": []}]}),
                json!([]),
            ),
        ),
        (
            "duplicate upsert",
            patch(
                "41",
                "42",
                json!({"terminals": [terminal("term-9", "rt-core", None), terminal("term-9", "rt-core", None)]}),
                json!([]),
            ),
        ),
        (
            "upsert and delete the same entity",
            patch(
                "41",
                "42",
                json!({"terminals": [terminal("term-3", "rt-core", None)]}),
                json!([{"entity": "terminal", "id": "term-3"}]),
            ),
        ),
    ];
    // The rule each case must trip (Debug name of the error variant), in order.
    let expected = [
        "PaneTerminal",
        "TabPane",
        "TabWorkspace",
        "WorkspaceRuntime",
        "LayoutLeaves",
        "LayoutLeaves",
        "LayoutLeaves",
        "LayoutRatio",
        "TabWorkspace",
        "PaneTab",
        "PaneNotInTab",
        "PaneParents",
        "PaneTerminal",
        "PaneTerminalRuntime",
        "TerminalRuntime",
        "RuntimeMachine",
        "DuplicateId",
        "UpsertAndDelete",
    ];
    assert_eq!(cases.len(), expected.len());
    for ((name, p), want) in cases.into_iter().zip(expected) {
        let mut s = state();
        let before = s.clone();
        let err = s.apply_patch(&p).expect_err(name);
        assert_eq!(s, before, "{name}: state changed after {err}");
        assert!(err.requires_resync(), "{name}");
        let got = format!("{err:?}");
        assert!(
            got.contains(&format!("{want} {{")) || got.contains(&format!("{want}(")),
            "{name}: expected {want}, got {got}"
        );
    }
}

#[test]
fn parent_outside_machine_is_not_validated() {
    let mut s = state();
    let p = patch(
        "41",
        "42",
        json!({"terminals": [terminal("term-9", "rt-core", Some("somewhere-else"))]}),
        json!([]),
    );
    s.apply_patch(&p).unwrap();
    assert!(s
        .unplaced_terminals(None)
        .iter()
        .all(|t| t.id.as_str() != "term-9"));
    assert_eq!(s.children_of("somewhere-else").len(), 1);
}

#[test]
fn deletes_of_unknown_entities_or_missing_ids_are_ignored() {
    let mut s = state();
    let p = patch(
        "41",
        "42",
        json!({}),
        json!([{"entity": "sidebar_node", "id": "x"}, {"entity": "terminal", "id": "term-never-existed"}]),
    );
    s.apply_patch(&p).unwrap();
    assert_eq!(s.revision().as_str(), "42");
    assert_eq!(s.terminals().count(), 5);
}

#[test]
fn invalid_snapshot_keeps_old_state() {
    let mut s = state();
    let before = s.clone();
    let mut bad = snapshot();
    bad.revision = "99".parse_rev();
    bad.terminals.retain(|t| t.id.as_str() != "term-1"); // pane-1 now dangles
    assert!(matches!(
        s.install_snapshot(bad),
        Err(CatalogError::Integrity(IntegrityError::PaneTerminal { .. }))
    ));
    assert_eq!(s, before);

    let mut dup = snapshot();
    dup.panes.push(dup.panes[0].clone());
    assert!(matches!(
        s.install_snapshot(dup),
        Err(CatalogError::Integrity(IntegrityError::DuplicateId { .. }))
    ));
    assert_eq!(s, before);

    // A valid newer snapshot replaces the authoritative sets (repairing missed deletes).
    let mut newer = snapshot();
    newer.revision = "100".parse_rev();
    newer.terminals.retain(|t| t.id.as_str() != "term-3");
    s.install_snapshot(newer).unwrap();
    assert!(s.terminal("term-3").is_none());
    assert_eq!(s.revision().as_str(), "100");
}

trait ParseRev {
    fn parse_rev(self) -> yahui_protocol::Revision;
}
impl ParseRev for &str {
    fn parse_rev(self) -> yahui_protocol::Revision {
        yahui_protocol::Revision::parse(self).unwrap()
    }
}

#[test]
fn unknown_fields_and_words_survive_state_and_patches() {
    let mut s = state();
    let original = fixture("catalog_snapshot.json");
    // Through the state: every object re-encodes exactly as received (order by ID aside).
    let exported = serde_json::to_value(s.to_snapshot()).unwrap();
    for coll in ["runtimes", "workspaces", "tabs", "panes", "terminals"] {
        let mut a = original[coll].as_array().unwrap().clone();
        let mut b = exported[coll].as_array().unwrap().clone();
        a.sort_by_key(|x| x["id"].as_str().unwrap().to_owned());
        b.sort_by_key(|x| x["id"].as_str().unwrap().to_owned());
        assert_eq!(a, b, "{coll}");
    }
    // An upsert carrying unknown fields and an unknown status word replaces the object whole.
    let mut t = terminal("term-3", "rt-core", None);
    t["status"] = json!({"state": "compacting", "reason": "context", "source": "program_reported", "observed_at": "t", "eta": 3});
    t["sandbox"] = json!({"kind": "container"});
    t["write_gate"] = json!("draining");
    s.apply_patch(&patch(
        "41",
        "42",
        json!({"terminals": [t.clone()]}),
        json!([]),
    ))
    .unwrap();
    let term = s.terminal("term-3").unwrap();
    assert_eq!(
        term.status.as_ref().unwrap().known_state(),
        KnownState::Unknown
    );
    assert_eq!(term.write_gate, WriteGate::Unknown("draining".into()));
    assert_eq!(serde_json::to_value(term).unwrap(), t);
}

#[test]
fn empty_tab_has_null_layout_and_no_panes() {
    let mut s = state();
    // Removing both panes of tab-1 leaves an empty tab (layout null).
    let p = patch(
        "41",
        "42",
        json!({"tabs": [tab("tab-1", "ws-1", &[], Value::Null)]}),
        json!([{"entity": "pane", "id": "pane-1"}, {"entity": "pane", "id": "pane-2"}]),
    );
    s.apply_patch(&p).unwrap();
    let t = s.tab("tab-1").unwrap();
    assert!(t.layout.is_none());
    assert!(t.pane_ids.is_empty());
    // `layout` is encoded explicitly as null and survives a snapshot round trip.
    let v = serde_json::to_value(t).unwrap();
    assert_eq!(v.get("layout"), Some(&Value::Null));
    assert_eq!(CatalogState::from_snapshot(s.to_snapshot()).unwrap(), s);
}

#[test]
fn empty_tab_with_pane_ids_is_rejected() {
    let mut s = state();
    let p = patch(
        "41",
        "42",
        json!({"tabs": [tab("tab-1", "ws-1", &["pane-1", "pane-2"], Value::Null)]}),
        json!([]),
    );
    assert!(matches!(
        rejected(&mut s, &p),
        CatalogError::Integrity(IntegrityError::LayoutLeaves { .. })
    ));
    // A pane that still points at a now-empty tab is not listed there: rejected.
    let p = patch(
        "41",
        "42",
        json!({"tabs": [tab("tab-1", "ws-1", &[], Value::Null)]}),
        json!([{"entity": "pane", "id": "pane-2"}]),
    );
    assert!(matches!(
        rejected(&mut s, &p),
        CatalogError::Integrity(IntegrityError::PaneNotInTab { .. })
    ));
}

#[test]
fn alerts_muted_is_the_terminals_own_flag_or_a_muted_tab_showing_it() {
    let muted = |mut tab: Value| {
        tab["muted"] = json!(true);
        tab
    };
    let tab1 = |pane_ids: &[&str], layout: Value| muted(tab("tab-1", "ws-1", pane_ids, layout));
    let mut s = state();

    // Own flag: term-3 is unplaced and muted itself.
    assert!(s.terminal("term-3").unwrap().muted);
    assert!(s.alerts_muted("term-3"));
    // A muted tab mutes every terminal its panes show, without their own flag.
    assert!(s.tab("tab-1").unwrap().muted);
    assert!(!s.terminal("term-1").unwrap().muted);
    assert!(s.alerts_muted("term-1"));
    assert!(s.alerts_muted("term-2"));
    // Neither: not muted. A terminal the catalog does not have: not muted.
    assert!(!s.tab("tab-2").unwrap().muted);
    assert!(!s.alerts_muted("term-5"));
    assert!(!s.alerts_muted("term-unknown"));

    // term-1 also shown by a pane of an unmuted tab: still muted by tab-1.
    s.apply_patch(&patch(
        "41",
        "42",
        json!({
            "tabs": [tab("tab-3", "ws-1", &["pane-5"], leaf("pane-5"))],
            "panes": [pane("pane-5", "rt-herdr", "ws-1", "tab-3", "term-1")]
        }),
        json!([]),
    ))
    .unwrap();
    assert!(s.alerts_muted("term-1"));

    // term-2 taken out of the muted tab (unplaced): only its own flag counts.
    s.apply_patch(&patch(
        "42",
        "43",
        json!({"tabs": [tab1(&["pane-1"], leaf("pane-1"))]}),
        json!([{"entity": "pane", "id": "pane-2"}]),
    ))
    .unwrap();
    assert_eq!(
        ids(s.unplaced_terminals(Some("rt-herdr")), |t| t.id.as_str()),
        ["term-2"]
    );
    assert!(!s.alerts_muted("term-2"));
    assert!(s.alerts_muted("term-1"));

    // tab-1 unmuted: term-1 is in two panes of unmuted tabs.
    s.apply_patch(&patch(
        "43",
        "44",
        json!({"tabs": [tab("tab-1", "ws-1", &["pane-1"], leaf("pane-1"))]}),
        json!([]),
    ))
    .unwrap();
    assert!(!s.alerts_muted("term-1"));

    // A muted terminal placed in an unmuted tab keeps its own mute.
    let layout = split(
        "vertical",
        0.25,
        leaf("pane-3"),
        split("horizontal", 0.5, leaf("pane-4"), leaf("pane-8")),
    );
    s.apply_patch(&patch(
        "44",
        "45",
        json!({
            "tabs": [tab("tab-2", "ws-2", &["pane-3", "pane-4", "pane-8"], layout)],
            "panes": [pane("pane-8", "rt-core", "ws-2", "tab-2", "term-3")]
        }),
        json!([]),
    ))
    .unwrap();
    assert!(s.alerts_muted("term-3"));
}
