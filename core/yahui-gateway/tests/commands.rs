//! Every management command of 02.06 against the fake backend, capability
//! and precondition checks, idempotency and the read-permission caller.

mod common;

use common::*;
use serde_json::{json, Value};
use yahui_protocol::catalog::{CatalogState, Lifecycle, PaneLayout, Runtime};

struct T {
    c: Client,
    m: Mirror,
    machine: String,
}

impl T {
    fn new(env: &Env) -> T {
        let mut c = env.connect();
        let machine = hello_machine(&mut c);
        let m = Mirror::watch(&mut c, &machine);
        T { c, m, machine }
    }

    fn rt(&self, session: &str) -> Runtime {
        self.m.runtime(session)
    }

    /// Submits a command on `main`; it must be submitted. Returns its result.
    fn run(&mut self, kind: &str, input: Value) -> Value {
        self.run_on("main", kind, input)
    }

    fn run_on(&mut self, session: &str, kind: &str, input: Value) -> Value {
        let rt = self.rt(session);
        let rec = submit(&mut self.c, &self.machine, &rt, kind, input);
        assert_eq!(rec["state"], "submitted", "{kind}: {rec}");
        assert_eq!(rec["kind"], kind);
        assert_eq!(rec["target"]["runtime_id"], rt.id.as_str());
        // The response says only whether it was accepted and which IDs are
        // new; it carries no catalog objects.
        let result = rec["result"].clone();
        for (k, v) in result.as_object().unwrap() {
            assert!(
                k.ends_with("_id") || k == "already_open",
                "{kind} result carries {k}: {v}"
            );
        }
        result
    }

    /// Submits and expects a failed record with `code`.
    fn fails(&mut self, session: &str, kind: &str, input: Value, code: &str) -> Value {
        let rt = self.rt(session);
        let rec = submit(&mut self.c, &self.machine, &rt, kind, input);
        assert_eq!(rec["state"], "failed", "{kind}: {rec}");
        assert_eq!(rec["error"]["code"], code, "{kind}: {rec}");
        rec
    }

    fn until(&mut self, pred: impl Fn(&CatalogState) -> bool) {
        self.m.until(&mut self.c, pred);
    }

    fn s(&self) -> &CatalogState {
        &self.m.state
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap().to_owned()
}

fn root_ratio(st: &CatalogState, tab: &str) -> Option<f64> {
    match st.tab(tab)?.layout.as_ref()? {
        PaneLayout::Split { ratio, .. } => Some(*ratio),
        _ => None,
    }
}

#[test]
fn every_management_command() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let main = t.rt("main").id.clone();
    let alpha = ws_by_label(&t.m, main.as_str(), "alpha").id.clone();
    let beta = ws_by_label(&t.m, main.as_str(), "Beta").id.clone();
    let tab_of = |st: &CatalogState, ws: &str, label: &str| {
        st.tabs()
            .find(|x| x.workspace_id.as_str() == ws && x.label == label)
            .map(|x| x.id.clone())
    };
    let edit = tab_of(t.s(), alpha.as_str(), "edit").unwrap();
    let run_tab = tab_of(t.s(), alpha.as_str(), "run").unwrap();
    let loose = t
        .s()
        .unplaced_terminals(Some(main.as_str()))
        .into_iter()
        .find(|x| x.lifecycle == Lifecycle::Live)
        .unwrap()
        .id
        .clone();

    // --- workspace.*
    let r = t.run(
        "workspace.create",
        json!({"folder": "/w/new", "label": "New"}),
    );
    let new_ws = s(&r["workspace_id"]);
    let (nt, np, nterm) = (s(&r["tab_id"]), s(&r["pane_id"]), s(&r["terminal_id"]));
    t.until(|st| st.workspace(&new_ws).is_some());
    assert_eq!(t.s().workspace(&new_ws).unwrap().label, "New");
    assert_eq!(t.s().tab(&nt).unwrap().pane_ids[0].as_str(), np);
    assert_eq!(
        t.s()
            .pane(&np)
            .unwrap()
            .content
            .terminal_id()
            .unwrap()
            .as_str(),
        nterm
    );
    assert_eq!(
        t.s().terminal(&nterm).unwrap().cwd.as_deref(),
        Some("/w/new")
    );

    t.run(
        "workspace.rename",
        json!({"workspace_id": new_ws, "label": "Renamed"}),
    );
    t.until(|st| st.workspace(&new_ws).unwrap().label == "Renamed");
    t.run(
        "workspace.rename",
        json!({"workspace_id": new_ws, "label": ""}),
    );
    t.until(|st| st.workspace(&new_ws).unwrap().label == "new");

    t.run(
        "workspace.move",
        json!({"workspace_id": new_ws, "before_workspace_id": alpha}),
    );
    t.until(|st| {
        st.workspace(&new_ws).unwrap().order < st.workspace(alpha.as_str()).unwrap().order
    });
    t.run("workspace.move", json!({"workspace_id": new_ws}));
    t.until(|st| st.workspace(&new_ws).unwrap().order > st.workspace(beta.as_str()).unwrap().order);

    // --- tab.*
    let r = t.run("tab.create", json!({"workspace_id": alpha, "label": "T3"}));
    let t3 = s(&r["tab_id"]);
    let t3_pane = s(&r["pane_id"]);
    t.until(|st| st.tab(&t3).is_some());
    assert_eq!(t.s().tab(&t3).unwrap().workspace_id, alpha);
    t.run("tab.rename", json!({"tab_id": t3, "label": "T3b"}));
    t.until(|st| st.tab(&t3).unwrap().label == "T3b");
    t.run("tab.move", json!({"tab_id": t3, "before_tab_id": edit}));
    t.until(|st| st.tab(&t3).unwrap().order < st.tab(edit.as_str()).unwrap().order);

    // --- pane.split (new terminal, then an existing unplaced one)
    let r = t.run(
        "pane.split",
        json!({"pane_id": t3_pane, "direction": "right", "ratio": 0.25, "terminal": {"folder": "/x"}}),
    );
    let split_pane = s(&r["pane_id"]);
    let split_term = s(&r["terminal_id"]);
    t.until(|st| st.tab(&t3).unwrap().pane_ids.len() == 2);
    assert_eq!(root_ratio(t.s(), &t3), Some(0.25));
    assert_eq!(
        t.s().terminal(&split_term).unwrap().cwd.as_deref(),
        Some("/x")
    );
    assert_eq!(t.s().pane(&split_pane).unwrap().tab_id.as_str(), t3);

    let r = t.run(
        "pane.split",
        json!({"pane_id": split_pane, "direction": "down", "terminal": {"terminal_id": loose}}),
    );
    let loose_pane = s(&r["pane_id"]);
    assert_eq!(s(&r["terminal_id"]), loose.as_str());
    t.until(|st| !st.panes_of_terminal(loose.as_str()).is_empty());
    assert!(t
        .s()
        .unplaced_terminals(Some(main.as_str()))
        .iter()
        .all(|x| x.id != loose));

    // --- layout.set_ratio, pane.rename, pane.swap
    t.run(
        "layout.set_ratio",
        json!({"tab_id": t3, "path": [], "ratio": 0.7}),
    );
    t.until(|st| root_ratio(st, &t3) == Some(0.7));
    t.run(
        "layout.set_ratio",
        json!({"tab_id": t3, "path": ["second"], "ratio": 0.4}),
    );
    t.until(|st| match st.tab(&t3).unwrap().layout.as_ref().unwrap() {
        PaneLayout::Split { second, .. } => {
            matches!(**second, PaneLayout::Split { ratio, .. } if ratio == 0.4)
        }
        _ => false,
    });
    t.run("pane.rename", json!({"pane_id": t3_pane, "title": "P"}));
    t.until(|st| st.pane(&t3_pane).unwrap().title.as_deref() == Some("P"));
    t.run("pane.rename", json!({"pane_id": t3_pane, "title": ""}));
    t.until(|st| st.pane(&t3_pane).unwrap().title.is_none());
    let before: Vec<String> = t
        .s()
        .tab(&t3)
        .unwrap()
        .pane_ids
        .iter()
        .map(|p| p.to_string())
        .collect();
    t.run(
        "pane.swap",
        json!({"pane_id": before[0], "with_pane_id": before[2]}),
    );
    t.until(|st| st.tab(&t3).unwrap().pane_ids[0].as_str() == before[2]);
    assert_eq!(t.s().tab(&t3).unwrap().pane_ids[2].as_str(), before[0]);

    // --- pane.move: same workspace keeps the ID, another workspace renumbers it.
    let r = t.run(
        "pane.move",
        json!({"pane_id": loose_pane, "destination": {"tab_id": run_tab, "direction": "down"}}),
    );
    assert_eq!(s(&r["pane_id"]), loose_pane);
    t.until(|st| st.pane(&loose_pane).is_some_and(|p| p.tab_id == run_tab));
    let r = t.run(
        "pane.move",
        json!({"pane_id": loose_pane, "destination": {"new_tab_in": beta}}),
    );
    let moved = s(&r["pane_id"]);
    assert_ne!(moved, loose_pane);
    t.until(|st| st.pane(&moved).is_some());
    let p = t.s().pane(&moved).unwrap();
    assert_eq!(p.workspace_id, beta);
    assert_eq!(
        p.content.terminal_id().unwrap(),
        &loose,
        "terminal identity survives the move"
    );
    assert!(t.s().pane(&loose_pane).is_none());
    let r = t.run(
        "pane.move",
        json!({"pane_id": moved, "destination": {"new_workspace": true}}),
    );
    let moved2 = s(&r["pane_id"]);
    t.until(|st| st.pane(&moved2).is_some());
    let ws3 = t.s().pane(&moved2).unwrap().workspace_id.clone();
    assert!(ws3 != alpha && ws3 != beta && ws3.as_str() != new_ws);

    // --- pane.close keep: the terminal stays live and unplaced.
    t.run("pane.close", json!({"pane_id": moved2, "terminal": "keep"}));
    t.until(|st| st.pane(&moved2).is_none());
    assert_eq!(
        t.s().terminal(loose.as_str()).unwrap().lifecycle,
        Lifecycle::Live
    );
    assert!(t
        .s()
        .unplaced_terminals(Some(main.as_str()))
        .iter()
        .any(|x| x.id == loose));
    // The tab it left is now empty (layout null).
    let empty_tab = t
        .s()
        .tabs()
        .find(|x| x.workspace_id == ws3)
        .unwrap()
        .id
        .clone();
    assert!(t.s().tab(empty_tab.as_str()).unwrap().layout.is_none());

    // --- terminal.*
    let r = t.run("terminal.create", json!({"name": "loose2", "folder": "/l"}));
    let l2 = s(&r["terminal_id"]);
    t.until(|st| st.terminal(&l2).is_some());
    assert!(t
        .s()
        .unplaced_terminals(Some(main.as_str()))
        .iter()
        .any(|x| x.id.as_str() == l2));
    let r = t.run(
        "terminal.create",
        json!({"placement": {"workspace_id": alpha, "tab_id": t3}}),
    );
    let placed = s(&r["terminal_id"]);
    t.until(|st| !st.panes_of_terminal(&placed).is_empty());
    let r = t.run(
        "terminal.create",
        json!({"placement": {"workspace_id": beta}}),
    );
    let in_new_tab = s(&r["terminal_id"]);
    t.until(|st| !st.panes_of_terminal(&in_new_tab).is_empty());
    t.run("terminal.unplace", json!({"terminal_id": placed}));
    t.until(|st| st.panes_of_terminal(&placed).is_empty());
    assert_eq!(t.s().terminal(&placed).unwrap().lifecycle, Lifecycle::Live);
    t.run("terminal.end", json!({"terminal_id": placed}));
    t.until(|st| st.terminal(&placed).unwrap().lifecycle == Lifecycle::Finished);
    t.run("terminal.remove", json!({"terminal_id": placed}));
    t.until(|st| st.terminal(&placed).is_none());

    // --- tab.close end: its terminals finish.
    let t3_terms: Vec<String> = t
        .s()
        .panes()
        .filter(|p| p.tab_id.as_str() == t3)
        .filter_map(|p| p.content.terminal_id().map(|x| x.to_string()))
        .collect();
    assert!(!t3_terms.is_empty());
    t.run("tab.close", json!({"tab_id": t3, "terminals": "end"}));
    t.until(|st| st.tab(&t3).is_none());
    for x in &t3_terms {
        assert_eq!(t.s().terminal(x).unwrap().lifecycle, Lifecycle::Finished);
    }

    // --- worktree.list / create / open / remove
    let main_rt = t.rt("main");
    let list = t.c.ok(
        "worktree.list",
        json!({"machine_id": t.machine, "runtime_id": main_rt.id, "workspace_id": alpha}),
    );
    let wts = list["worktrees"].as_array().unwrap();
    assert_eq!(wts.len(), 3);
    assert_eq!(wts[0]["workspace_id"], alpha.as_str());
    assert_eq!(wts[1]["workspace_id"], Value::Null);

    let r = t.run(
        "worktree.create",
        json!({"workspace_id": alpha, "branch": "b2", "label": "B2"}),
    );
    let b2 = s(&r["workspace_id"]);
    t.until(|st| st.workspace(&b2).is_some());
    let w = t.s().workspace(&b2).unwrap();
    assert_eq!(w.branch.as_deref(), Some("b2"));
    assert!(w.worktree.as_ref().unwrap().is_linked_worktree);
    t.fails(
        "main",
        "worktree.create",
        json!({"workspace_id": alpha, "branch": "b2"}),
        "name_taken",
    );

    let r = t.run(
        "worktree.open",
        json!({"workspace_id": alpha, "branch": "feature"}),
    );
    assert_eq!(r["already_open"], false);
    let feature = s(&r["workspace_id"]);
    t.until(|st| st.workspace(&feature).is_some());
    let r = t.run(
        "worktree.open",
        json!({"workspace_id": alpha, "path": "/home/u/alpha-wt/feature"}),
    );
    assert_eq!(r["already_open"], true);
    assert_eq!(s(&r["workspace_id"]), feature);

    t.run(
        "worktree.remove",
        json!({"workspace_id": feature, "force": false}),
    );
    t.until(|st| st.workspace(&feature).is_none());
    let r = t.run(
        "worktree.open",
        json!({"workspace_id": alpha, "branch": "dirty-work"}),
    );
    let dirty = s(&r["workspace_id"]);
    t.until(|st| st.workspace(&dirty).is_some());
    t.fails(
        "main",
        "worktree.remove",
        json!({"workspace_id": dirty, "force": false}),
        "worktree_dirty",
    );
    t.run(
        "worktree.remove",
        json!({"workspace_id": dirty, "force": true}),
    );
    t.until(|st| st.workspace(&dirty).is_none());

    // --- workspace.close keep: its terminals stay live.
    let beta_terms: Vec<String> = t
        .s()
        .panes()
        .filter(|p| p.workspace_id == beta)
        .filter_map(|p| p.content.terminal_id().map(|x| x.to_string()))
        .collect();
    t.run(
        "workspace.close",
        json!({"workspace_id": beta, "terminals": "keep"}),
    );
    t.until(|st| st.workspace(beta.as_str()).is_none());
    for x in &beta_terms {
        assert_eq!(t.s().terminal(x).unwrap().lifecycle, Lifecycle::Live);
    }
    t.run(
        "workspace.close",
        json!({"workspace_id": new_ws, "terminals": "end"}),
    );
    t.until(|st| st.workspace(&new_ws).is_none());
    assert_eq!(
        t.s().terminal(&nterm).unwrap().lifecycle,
        Lifecycle::Finished
    );

    t.m.assert_matches_get(&mut t.c);
}

#[test]
fn capabilities_and_preconditions_are_checked_before_dispatch() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let lite = t.rt("lite");
    let lite_pane = t
        .s()
        .panes()
        .find(|p| p.runtime_id == lite.id)
        .unwrap()
        .id
        .clone();
    let lite_ws = t
        .s()
        .workspaces()
        .find(|w| w.runtime_id == lite.id)
        .unwrap()
        .id
        .clone();
    let lite_term = t
        .s()
        .terminals()
        .find(|x| x.runtime_id == lite.id)
        .unwrap()
        .id
        .clone();
    let exec_before = t.c.ok("fake.exec_log", json!({})).as_array().unwrap().len();

    // Options and kinds the Herdr-like runtime does not list.
    for (kind, input) in [
        (
            "pane.close",
            json!({"pane_id": lite_pane, "terminal": "keep"}),
        ),
        (
            "workspace.close",
            json!({"workspace_id": lite_ws, "terminals": "keep"}),
        ),
        ("terminal.create", json!({})),
        (
            "pane.split",
            json!({"pane_id": lite_pane, "direction": "right", "terminal": {"terminal_id": lite_term}}),
        ),
        ("terminal.unplace", json!({"terminal_id": lite_term})),
        ("terminal.remove", json!({"terminal_id": lite_term})),
    ] {
        let rec = t.fails("lite", kind, input, "command_not_supported");
        assert_eq!(rec["result"], Value::Null);
    }
    // An agent intent must name the conversation binding it is for.
    let rec = t.c.ok(
        "command.submit",
        json!({"machine_id": t.machine, "command_id": unique("c"), "kind": "prompt.submit",
               "target": {"terminal_id": lite_term}, "preconditions": {"runtime_epoch": lite.epoch},
               "input": {"text": "hi"}}),
    );
    assert_eq!(rec["state"], "failed");
    assert_eq!(rec["error"]["code"], "invalid_input");
    assert_eq!(rec["error"]["details"]["reason"], "binding_changed");
    // An answer without the binding preconditions: refused like a prompt.
    let rec = t.c.ok(
        "command.submit",
        json!({"machine_id": t.machine, "command_id": unique("c"), "kind": "request.answer",
               "target": {"terminal_id": lite_term}, "preconditions": {"runtime_epoch": lite.epoch},
               "input": {"request_id": "r", "option_id": "o"}}),
    );
    assert_eq!(rec["state"], "failed");
    assert_eq!(rec["error"]["details"]["reason"], "binding_changed");

    // Stale epoch → target_stale; unknown IDs → target_stale; unknown runtime too.
    let mut stale = lite.clone();
    stale.epoch = "e-old".into();
    let rec = submit(
        &mut t.c,
        &t.machine,
        &stale,
        "pane.rename",
        json!({"pane_id": lite_pane, "title": "x"}),
    );
    assert_eq!(rec["error"]["code"], "target_stale");
    t.fails(
        "lite",
        "pane.rename",
        json!({"pane_id": "pane_nonexistent", "title": "x"}),
        "target_stale",
    );
    let mut nort = lite.clone();
    nort.id = "rt_nope".into();
    let rec = submit(
        &mut t.c,
        &t.machine,
        &nort,
        "pane.rename",
        json!({"pane_id": lite_pane, "title": "x"}),
    );
    assert_eq!(rec["error"]["code"], "target_stale");
    // worktree.list is gated the same way (lite lists it, but has no repo).
    let e = t.c.err(
        "worktree.list",
        json!({"machine_id": t.machine, "runtime_id": lite.id, "workspace_id": "ws_nope"}),
    );
    assert_eq!(code(&e), "target_stale");

    // Malformed management input is an invalid-params error, not a command.
    let e = t.c.err(
        "command.submit",
        json!({"machine_id": t.machine, "command_id": unique("c"), "kind": "tab.rename",
               "target": {"runtime_id": lite.id}, "preconditions": {"runtime_epoch": lite.epoch},
               "input": {"label": 3}}),
    );
    assert_eq!(e["code"], -32602);

    // None of this reached the backend.
    assert_eq!(
        t.c.ok("fake.exec_log", json!({})).as_array().unwrap().len(),
        exec_before
    );
    // A supported command on the same runtime still works.
    t.run_on(
        "lite",
        "pane.rename",
        json!({"pane_id": lite_pane, "title": "ok"}),
    );
    t.until(|st| st.pane(lite_pane.as_str()).unwrap().title.as_deref() == Some("ok"));
}

/// `pane.zoom` on the Herdr-like runtime: the catalog names the zoomed
/// pane, unzoom clears it; the herdr-core-like runtime has no zoom.
#[test]
fn pane_zoom_is_shared_state_in_the_catalog() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let lite = t.rt("lite");
    let first = t
        .s()
        .panes()
        .find(|p| p.runtime_id == lite.id)
        .unwrap()
        .clone();
    // One pane: nothing to zoom.
    t.fails(
        "lite",
        "pane.zoom",
        json!({"pane_id": first.id, "zoomed": true}),
        "layout_conflict",
    );
    let r = t.run_on(
        "lite",
        "pane.split",
        json!({"pane_id": first.id, "direction": "right", "terminal": {}}),
    );
    let second = s(&r["pane_id"]);
    let tab = first.tab_id.to_string();
    t.until(|st| st.tab(&tab).is_some_and(|x| x.pane_ids.len() == 2));
    assert!(t.s().tab(&tab).unwrap().zoomed_pane_id.is_none());

    t.run_on(
        "lite",
        "pane.zoom",
        json!({"pane_id": second, "zoomed": true}),
    );
    t.until(|st| {
        st.tab(&tab)
            .unwrap()
            .zoomed_pane_id
            .as_ref()
            .map(|p| p.as_str())
            == Some(second.as_str())
    });
    // The layout keeps every pane.
    assert_eq!(t.s().tab(&tab).unwrap().pane_ids.len(), 2);
    // Zooming another pane moves the zoom.
    t.run_on(
        "lite",
        "pane.zoom",
        json!({"pane_id": first.id, "zoomed": true}),
    );
    t.until(|st| {
        st.tab(&tab)
            .unwrap()
            .zoomed_pane_id
            .as_ref()
            .map(|p| p.as_str())
            == Some(first.id.as_str())
    });
    t.run_on(
        "lite",
        "pane.zoom",
        json!({"pane_id": first.id, "zoomed": false}),
    );
    t.until(|st| st.tab(&tab).unwrap().zoomed_pane_id.is_none());
    // Already unzoomed: a success.
    t.run_on(
        "lite",
        "pane.zoom",
        json!({"pane_id": first.id, "zoomed": false}),
    );

    // The herdr-core-like runtime does not list it.
    assert!(!t.rt("main").capabilities.iter().any(|c| c == "pane.zoom"));
    let main_pane = t
        .s()
        .panes()
        .find(|p| p.runtime_id == t.rt("main").id)
        .unwrap()
        .id
        .clone();
    t.fails(
        "main",
        "pane.zoom",
        json!({"pane_id": main_pane, "zoomed": true}),
        "command_not_supported",
    );
}

#[test]
fn idempotent_submission() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let rt = t.rt("main");
    let ws = ws_by_label(&t.m, rt.id.as_str(), "Beta").id.clone();
    let id = unique("cmd");
    let params = submit_params(
        &t.machine,
        &rt,
        &id,
        "tab.create",
        json!({"workspace_id": ws, "label": "once"}),
    );
    let first = t.c.ok("command.submit", params.clone());
    assert_eq!(first["state"], "submitted");
    t.until(|st| st.tabs().any(|x| x.label == "once"));

    // Same ID and request, from this and from another connection: the same record.
    let again = t.c.ok("command.submit", params.clone());
    assert_eq!(again, first);
    let mut other = env.connect();
    hello_machine(&mut other);
    assert_eq!(other.ok("command.submit", params.clone()), first);
    assert_eq!(
        other.ok(
            "command.get",
            json!({"machine_id": t.machine, "command_id": id})
        ),
        first
    );
    // Key order does not matter (canonical digest).
    let reordered: Value = serde_json::from_str(&format!(
        r#"{{"input":{{"label":"once","workspace_id":"{ws}"}},"preconditions":{{"runtime_epoch":"{}"}},"target":{{"runtime_id":"{}"}},"kind":"tab.create","command_id":"{id}","machine_id":"{}"}}"#,
        rt.epoch, rt.id, t.machine
    ))
    .unwrap();
    assert_eq!(t.c.ok("command.submit", reordered), first);

    // Executed exactly once.
    let log = t.c.ok("fake.exec_log", json!({}));
    let n = log
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "tab.create" && e["input"]["label"] == "once")
        .count();
    assert_eq!(n, 1);
    assert_eq!(t.s().tabs().filter(|x| x.label == "once").count(), 1);

    // Same ID, different request → idempotency_conflict, nothing executed.
    let mut changed = params.clone();
    changed["input"]["label"] = json!("twice");
    let e = t.c.err("command.submit", changed);
    assert_eq!(code(&e), "idempotency_conflict");
    let mut changed = params.clone();
    changed["preconditions"]["runtime_epoch"] = json!("e-other");
    assert_eq!(
        code(&t.c.err("command.submit", changed)),
        "idempotency_conflict"
    );
    assert_eq!(
        t.c.ok(
            "command.get",
            json!({"machine_id": t.machine, "command_id": id})
        ),
        first
    );
    // A failed command is deduplicated too.
    let fid = unique("cmd");
    let bad = submit_params(
        &t.machine,
        &rt,
        &fid,
        "tab.rename",
        json!({"tab_id": "tab_gone", "label": "x"}),
    );
    let f1 = t.c.ok("command.submit", bad.clone());
    assert_eq!(f1["state"], "failed");
    assert_eq!(t.c.ok("command.submit", bad), f1);
    // Unknown command IDs.
    let e = t.c.err(
        "command.get",
        json!({"machine_id": t.machine, "command_id": "never"}),
    );
    assert_eq!(code(&e), "command_not_found");
}

#[test]
fn read_permission_caller_cannot_submit() {
    let env = Env::new();
    let _d = env.spawn_daemon();
    let mut t = T::new(&env);
    let rt = t.rt("main");
    let ws = ws_by_label(&t.m, rt.id.as_str(), "Beta").id.clone();
    let id = unique("cmd");
    let params = submit_params(
        &t.machine,
        &rt,
        &id,
        "workspace.rename",
        json!({"workspace_id": ws, "label": "RO"}),
    );
    let read = json!({"client_id": "hub-conn-1", "permission": "read"});
    let r =
        t.c.call_with("command.submit", params.clone(), Some(read.clone()));
    assert_eq!(code(&r["error"]), "forbidden");
    // Not journaled: the same ID is still free and nothing ran.
    let r = t.c.call_with(
        "command.get",
        json!({"machine_id": t.machine, "command_id": id}),
        Some(read.clone()),
    );
    assert_eq!(code(&r["error"]), "command_not_found");
    // Reads are allowed for a read caller.
    let r =
        t.c.call_with("catalog.get", json!({"machine_id": t.machine}), Some(read));
    assert!(r.get("result").is_some());
    // An unknown permission word is read-only as well.
    let r = t.c.call_with(
        "command.submit",
        params.clone(),
        Some(json!({"client_id": "x", "permission": "owner"})),
    );
    assert_eq!(code(&r["error"]), "forbidden");
    // A control caller (and a local caller without envelope) may submit.
    let r = t.c.call_with(
        "command.submit",
        params,
        Some(json!({"client_id": "hub-conn-2", "permission": "control"})),
    );
    assert_eq!(r["result"]["state"], "submitted");
    t.until(|st| st.workspaces().any(|w| w.label == "RO"));
}
