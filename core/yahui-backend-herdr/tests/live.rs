//! `yahui-gateway source --backend herdr` against a real, private Herdr
//! server, driven through `yahui-gateway bridge` with yahui-protocol
//! messages. Run with
//! `HERDR_BIN=/path/to/herdr cargo test -p yahui-backend-herdr -- --include-ignored`.

mod common;

use common::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use yahui_backend_herdr::mapping::CAPABILITIES;
use yahui_protocol::catalog::{CatalogState, Freshness, PaneLayout};

fn live(st: &CatalogState) -> bool {
    st.runtimes().any(|r| r.freshness == Freshness::Live)
}

/// The backend's capabilities as the catalog lists them: with the mute
/// commands the source runs itself.
fn catalog_capabilities() -> Vec<String> {
    let c: Vec<String> = CAPABILITIES.iter().map(|k| (*k).to_owned()).collect();
    yahui_source::mutes::with_mute_capabilities(&c)
}

fn root_ratio(st: &CatalogState, tab: &str) -> Option<f64> {
    match st.tab(tab)?.layout.as_ref()? {
        PaneLayout::Split { ratio, .. } => Some(*ratio),
        _ => None,
    }
}

fn term_of(st: &CatalogState, pane: &str) -> String {
    st.pane(pane)
        .unwrap_or_else(|| panic!("no pane {pane}"))
        .content
        .terminal_id()
        .unwrap()
        .to_string()
}

/// Whether Herdr logged a ClientShell connection with surface inactive.
fn inactive_client_connected(h: &Herdr) -> bool {
    h.log()
        .lines()
        .any(|l| l.contains("client connected") && l.contains("surface_active=false"))
}

/// Applies patches until none arrives for `quiet`.
fn settle(c: &mut Client, m: &mut Mirror, quiet: Duration) {
    while m.try_next_patch(c, quiet).is_some() {}
}

/// Focus as Herdr reports it: focused workspace/tab/pane and every
/// workspace's active tab.
fn herdr_focus(h: &Herdr) -> Value {
    let s = h.snapshot();
    let active: Vec<Value> = s["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| json!([w["workspace_id"], w["active_tab_id"]]))
        .collect();
    json!({
        "workspace": s["focused_workspace_id"],
        "tab": s["focused_tab_id"],
        "pane": s["focused_pane_id"],
        "active_tabs": active,
    })
}

#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn empty_server_shows_runtime_and_nothing_is_created() {
    let h = Herdr::started();
    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime();
    assert_eq!(rt.backend.as_str(), "herdr");
    assert_eq!(rt.session_name, "default");
    assert_eq!(rt.capabilities, catalog_capabilities());
    assert_ne!(rt.epoch, "none");
    assert_eq!(m.state.workspaces().count(), 0);
    // The machine's home: the HOME the source (and its backend) runs with.
    assert_eq!(m.state.home(), gw.dir.path().join("home").to_str());

    // Nothing happened: three seconds later Herdr still has no workspace,
    // and the source opened no ClientShell connection.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(h.workspace_count(), 0, "the source created a workspace");
    assert!(!inactive_client_connected(&h));
    m.assert_matches_get(&mut c);
    assert_eq!(m.state.workspaces().count(), 0);

    // The first workspace: the boot evidence connection opens now and
    // confirms the epoch (it must not change), and creates nothing.
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": h.work(), "label": "first"}),
    );
    let ws = s(&r["workspace_id"]);
    m.until(&mut c, "first workspace", |st| st.workspace(&ws).is_some());
    wait_for("inactive ClientShell connection", || {
        inactive_client_connected(&h).then_some(())
    });
    // Nothing happened: no epoch change, no extra workspace.
    std::thread::sleep(Duration::from_secs(1));
    settle(&mut c, &mut m, Duration::from_millis(200));
    assert_eq!(
        m.runtime().epoch,
        rt.epoch,
        "boot evidence changed the epoch"
    );
    assert_eq!(h.workspace_count(), 1);
    assert!(live(&m.state));
}

/// Every supported command, through Yahui: each change arrives as a patch,
/// the watched catalog equals a fresh `catalog.get`, and Herdr's own
/// snapshot has the same shape.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn structure_through_commands() {
    let h = Herdr::started();
    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    let work = h.work();

    macro_rules! check {
        () => {{
            m.converge(&mut c, &h, &rt);
            m.assert_matches_get(&mut c);
        }};
    }

    // workspace.create ×2
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": work, "label": "alpha"}),
    );
    let alpha = s(&r["workspace_id"]);
    let tab1 = s(&r["tab_id"]);
    let p1 = s(&r["pane_id"]);
    let t1 = s(&r["terminal_id"]);
    let before = m.patches;
    check!();
    assert!(m.patches > before, "the change arrived as a patch");
    assert_eq!(m.state.workspace(&alpha).unwrap().label, "alpha");
    assert_eq!(m.panes_of_tab(&tab1), std::slice::from_ref(&p1));
    assert_eq!(term_of(&m.state, &p1), t1);
    assert_eq!(m.state.terminal(&t1).unwrap().cwd.as_deref(), work.to_str());
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": work, "label": "beta"}),
    );
    let beta = s(&r["workspace_id"]);
    check!();

    // tab.create
    let r = run(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": alpha, "label": "second"}),
    );
    let tab2 = s(&r["tab_id"]);
    let p_tab2 = s(&r["pane_id"]);
    check!();
    assert_eq!(m.tabs_of(&alpha), [tab1.clone(), tab2.clone()]);

    // pane.split right (ratio 0.3), then down.
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "ratio": 0.3, "terminal": {}}),
    );
    let p2 = s(&r["pane_id"]);
    check!();
    assert_eq!(m.panes_of_tab(&tab1), [p1.clone(), p2.clone()]);
    assert_eq!(term_of(&m.state, &p2), s(&r["terminal_id"]));
    assert_eq!(root_ratio(&m.state, &tab1), Some(0.3));
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p2, "direction": "down", "terminal": {"folder": "/tmp"}}),
    );
    let p3 = s(&r["pane_id"]);
    let t3 = s(&r["terminal_id"]);
    check!();
    assert_eq!(m.panes_of_tab(&tab1), [p1.clone(), p2.clone(), p3.clone()]);
    match m.state.tab(&tab1).unwrap().layout.as_ref().unwrap() {
        PaneLayout::Split { axis, second, .. } => {
            assert_eq!(axis.as_str(), "horizontal");
            assert!(
                matches!(&**second, PaneLayout::Split { axis, .. } if axis.as_str() == "vertical")
            );
        }
        other => panic!("{other:?}"),
    }
    // Herdr reports the folder resolved (on macOS /tmp is /private/tmp).
    let tmp = std::fs::canonicalize("/tmp").unwrap();
    assert_eq!(m.state.terminal(&t3).unwrap().cwd.as_deref(), tmp.to_str());

    // Renames (an empty pane title clears it).
    run(
        &mut c,
        &m,
        "workspace.rename",
        json!({"workspace_id": alpha, "label": "alpha2"}),
    );
    run(
        &mut c,
        &m,
        "tab.rename",
        json!({"tab_id": tab2, "label": "zwei"}),
    );
    run(
        &mut c,
        &m,
        "pane.rename",
        json!({"pane_id": p3, "title": "three"}),
    );
    check!();
    assert_eq!(m.state.workspace(&alpha).unwrap().label, "alpha2");
    assert_eq!(m.state.tab(&tab2).unwrap().label, "zwei");
    assert_eq!(m.state.pane(&p3).unwrap().title.as_deref(), Some("three"));
    run(
        &mut c,
        &m,
        "pane.rename",
        json!({"pane_id": p3, "title": ""}),
    );
    check!();
    assert_eq!(m.state.pane(&p3).unwrap().title, None);
    run(
        &mut c,
        &m,
        "pane.rename",
        json!({"pane_id": p3, "title": "three"}),
    );
    run(
        &mut c,
        &m,
        "pane.rename",
        json!({"pane_id": p1, "title": "one"}),
    );
    check!();

    // Moves.
    run(
        &mut c,
        &m,
        "workspace.move",
        json!({"workspace_id": beta, "before_workspace_id": alpha}),
    );
    check!();
    assert_eq!(m.state.workspace(&beta).unwrap().order, 0);
    run(&mut c, &m, "workspace.move", json!({"workspace_id": beta}));
    check!();
    assert_eq!(m.state.workspace(&beta).unwrap().order, 1);
    run(
        &mut c,
        &m,
        "tab.move",
        json!({"tab_id": tab2, "before_tab_id": tab1}),
    );
    check!();
    assert_eq!(m.tabs_of(&alpha), [tab2.clone(), tab1.clone()]);
    run(&mut c, &m, "tab.move", json!({"tab_id": tab2}));
    check!();
    assert_eq!(m.tabs_of(&alpha), [tab1.clone(), tab2.clone()]);

    // Swap within a tab.
    run(
        &mut c,
        &m,
        "pane.swap",
        json!({"pane_id": p1, "with_pane_id": p3}),
    );
    check!();
    assert_eq!(m.panes_of_tab(&tab1), [p3.clone(), p2.clone(), p1.clone()]);

    // Ratios: the root split and the nested one.
    run(
        &mut c,
        &m,
        "layout.set_ratio",
        json!({"tab_id": tab1, "path": [], "ratio": 0.6}),
    );
    run(
        &mut c,
        &m,
        "layout.set_ratio",
        json!({"tab_id": tab1, "path": ["second"], "ratio": 0.25}),
    );
    check!();
    assert_eq!(root_ratio(&m.state, &tab1), Some(0.6));
    match m.state.tab(&tab1).unwrap().layout.as_ref().unwrap() {
        PaneLayout::Split { second, .. } => {
            assert!(matches!(&**second, PaneLayout::Split { ratio, .. } if *ratio == 0.25));
        }
        other => panic!("{other:?}"),
    }
    // A path that does not lead to a split.
    fails(
        &mut c,
        &m,
        "layout.set_ratio",
        json!({"tab_id": tab1, "path": ["first"], "ratio": 0.5}),
        "layout_conflict",
    );

    // pane.move within its own tab, beside a pane it is stacked with (not side by side): Herdr has
    // no such move, so it goes out into a new tab and back, right of the target. That tab is gone
    // afterwards and the terminal is the same.
    let t2 = term_of(&m.state, &p2);
    let r = run(
        &mut c,
        &m,
        "pane.move",
        json!({"pane_id": p2, "destination": {"tab_id": tab1, "beside_pane_id": p1}}),
    );
    let p2 = s(&r["pane_id"]);
    check!();
    assert_eq!(m.panes_of_tab(&tab1), [p3.clone(), p1.clone(), p2.clone()]);
    assert_eq!(
        term_of(&m.state, &p2),
        t2,
        "the terminal moved with the pane"
    );
    assert_eq!(m.tabs_of(&alpha), [tab1.clone(), tab2.clone()]);
    // The same drop again: the pane is already there, nothing moves.
    let r = run(
        &mut c,
        &m,
        "pane.move",
        json!({"pane_id": p2, "destination": {"tab_id": tab1, "beside_pane_id": p1}}),
    );
    assert_eq!(s(&r["pane_id"]), p2);
    check!();
    assert_eq!(m.panes_of_tab(&tab1), [p3.clone(), p1.clone(), p2.clone()]);
    // Left of the pane it is beside: the two swap places.
    let r = run(
        &mut c,
        &m,
        "pane.move",
        json!({"pane_id": p2, "destination": {"tab_id": tab1, "beside_pane_id": p1, "direction": "left"}}),
    );
    assert_eq!(s(&r["pane_id"]), p2);
    check!();
    assert_eq!(m.panes_of_tab(&tab1), [p3.clone(), p2.clone(), p1.clone()]);
    // To another tab of the same workspace, below a given pane.
    let r = run(
        &mut c,
        &m,
        "pane.move",
        json!({"pane_id": p2, "destination": {"tab_id": tab2, "beside_pane_id": p_tab2, "direction": "down"}}),
    );
    let p2b = s(&r["pane_id"]);
    check!();
    assert_eq!(m.panes_of_tab(&tab2), [p_tab2.clone(), p2b.clone()]);
    assert_eq!(
        term_of(&m.state, &p2b),
        t2,
        "the terminal moved with the pane"
    );
    // To a new tab in another workspace: a new pane ID, the same terminal.
    let t3 = term_of(&m.state, &p3);
    let r = run(
        &mut c,
        &m,
        "pane.move",
        json!({"pane_id": p3, "destination": {"new_tab_in": beta}}),
    );
    let p3b = s(&r["pane_id"]);
    check!();
    assert_ne!(p3b, p3, "a pane moved across workspaces gets a new ID");
    assert!(m.state.pane(&p3).is_none());
    assert_eq!(m.state.pane(&p3b).unwrap().workspace_id.as_str(), beta);
    assert_eq!(term_of(&m.state, &p3b), t3);
    assert_eq!(m.tabs_of(&beta).len(), 2);
    // To a new workspace.
    let r = run(
        &mut c,
        &m,
        "pane.move",
        json!({"pane_id": p2b, "destination": {"new_workspace": true}}),
    );
    let p2c = s(&r["pane_id"]);
    check!();
    assert_eq!(m.state.workspaces().count(), 3);
    assert_eq!(term_of(&m.state, &p2c), t2);

    // pane.close, terminal.create/end, tab.close, workspace.close.
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "down", "terminal": {}}),
    );
    let p4 = s(&r["pane_id"]);
    let t4 = s(&r["terminal_id"]);
    check!();
    run(
        &mut c,
        &m,
        "pane.close",
        json!({"pane_id": p4, "terminal": "end"}),
    );
    check!();
    assert!(m.state.pane(&p4).is_none() && m.state.terminal(&t4).is_none());
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"placement": {"workspace_id": alpha, "tab_id": tab1}, "name": "made"}),
    );
    let t5 = s(&r["terminal_id"]);
    check!();
    let p5 = m.state.panes_of_terminal(&t5)[0].id.to_string();
    assert_eq!(m.state.pane(&p5).unwrap().tab_id.as_str(), tab1);
    assert_eq!(m.state.pane(&p5).unwrap().title.as_deref(), Some("made"));
    run(&mut c, &m, "terminal.end", json!({"terminal_id": t5}));
    check!();
    assert!(m.state.terminal(&t5).is_none());
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"placement": {"workspace_id": alpha}}),
    );
    let t6 = s(&r["terminal_id"]);
    check!();
    assert_eq!(m.tabs_of(&alpha).len(), 3);
    assert!(m.state.terminal(&t6).is_some());
    run(
        &mut c,
        &m,
        "tab.close",
        json!({"tab_id": tab2, "terminals": "end"}),
    );
    check!();
    assert!(m.state.tab(&tab2).is_none());
    run(
        &mut c,
        &m,
        "workspace.close",
        json!({"workspace_id": beta, "terminals": "end"}),
    );
    check!();
    assert!(m.state.workspace(&beta).is_none());
    assert_eq!(m.state.workspaces().count(), 2);

    // A target that is gone.
    fails(
        &mut c,
        &m,
        "tab.rename",
        json!({"tab_id": tab2, "label": "x"}),
        "target_stale",
    );
    assert!(live(&m.state));
}

/// Changes made with Herdr's own API arrive as patches; reading the
/// catalog changes no focus, active tab or anything else in Herdr.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn external_changes_arrive_and_reading_changes_nothing() {
    let h = Herdr::started();
    let work = h.work().display().to_string();
    let r = h.ok(
        "workspace.create",
        json!({"cwd": work, "label": "ext", "focus": true}),
    );
    let w1 = s(&r["workspace"]["workspace_id"]);
    let p1 = s(&r["root_pane"]["pane_id"]);
    let r = h.ok(
        "tab.create",
        json!({"workspace_id": w1, "label": "t2", "focus": false}),
    );
    let t2 = s(&r["tab"]["tab_id"]);
    h.ok(
        "pane.split",
        json!({"target_pane_id": p1, "direction": "right", "focus": false}),
    );
    let focus_before = herdr_focus(&h);

    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    m.converge(&mut c, &h, &rt);
    wait_for("inactive ClientShell connection", || {
        inactive_client_connected(&h).then_some(())
    });
    // Reads and the boot evidence connection changed nothing in Herdr.
    m.assert_matches_get(&mut c);
    assert_eq!(herdr_focus(&h), focus_before);
    assert_eq!(h.workspace_count(), 1);

    macro_rules! ext {
        ($method:expr, $params:expr) => {{
            let before = m.patches;
            let r = h.ok($method, $params);
            // Every change below changes the catalog: a patch must come.
            assert!(
                m.try_next_patch(&mut c, TIMEOUT).is_some(),
                "{} produced no patch",
                $method
            );
            assert!(m.patches > before);
            m.converge(&mut c, &h, &rt);
            r
        }};
    }
    let r = ext!(
        "workspace.create",
        json!({"cwd": work, "label": "ext2", "focus": false})
    );
    let w2 = s(&r["workspace"]["workspace_id"]);
    let w2p = s(&r["root_pane"]["pane_id"]);
    ext!(
        "workspace.rename",
        json!({"workspace_id": w1, "label": "renamed"})
    );
    ext!("tab.rename", json!({"tab_id": t2, "label": "t2b"}));
    let r = ext!(
        "pane.split",
        json!({"target_pane_id": w2p, "direction": "down", "ratio": 0.4, "focus": false})
    );
    let w2p2 = s(&r["pane"]["pane_id"]);
    // (`pane.rename` emits no event in Herdr: see
    // `external_change_without_event_is_reconciled`.)
    let w2t = s(&r["pane"]["tab_id"]);
    ext!(
        "layout.set_split_ratio",
        json!({"tab_id": w2t, "path": [], "ratio": 0.7})
    );
    ext!(
        "pane.swap",
        json!({"source_pane_id": w2p, "target_pane_id": w2p2})
    );
    ext!(
        "workspace.move",
        json!({"workspace_id": w2, "insert_index": 0})
    );
    ext!("tab.move", json!({"tab_id": t2, "insert_index": 0}));
    ext!(
        "pane.move",
        json!({"pane_id": w2p2, "destination": {"type": "new_tab", "workspace_id": w1}})
    );
    ext!("pane.close", json!({"pane_id": w2p}));
    ext!("tab.close", json!({"tab_id": t2}));
    ext!("workspace.close", json!({"workspace_id": w1}));
    m.assert_matches_get(&mut c);
}

/// Herdr's `pane.rename` emits no event (upstream `handle_pane_rename`);
/// such changes reach the catalog through the periodic reconcile (here 2 s
/// instead of the default 30 s).
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn external_change_without_event_is_reconciled() {
    let h = Herdr::started();
    let r = h.ok(
        "workspace.create",
        json!({"cwd": h.work(), "label": "quiet", "focus": false}),
    );
    let p = s(&r["root_pane"]["pane_id"]);
    let gw = Gateway::new(&h).arg("--herdr-reconcile-secs").arg("2");
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    m.converge(&mut c, &h, &rt);
    settle(&mut c, &mut m, Duration::from_millis(300));
    let before = m.patches;
    let t0 = Instant::now();
    h.ok("pane.rename", json!({"pane_id": p, "label": "named"}));
    m.until(&mut c, "the renamed pane", |st| {
        st.panes().any(|x| x.title.as_deref() == Some("named"))
    });
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert_eq!(m.patches, before + 1, "one patch for one change");
    m.converge(&mut c, &h, &rt);
    m.assert_matches_get(&mut c);
}

/// Each pane has a terminal; output in a pane produces no patch storm.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn terminals_and_output_without_patch_storm() {
    let h = Herdr::started();
    let r = h.ok(
        "workspace.create",
        json!({"cwd": h.work(), "label": "out", "focus": false}),
    );
    let p1 = s(&r["root_pane"]["pane_id"]);
    h.ok(
        "pane.split",
        json!({"target_pane_id": p1, "direction": "right", "focus": false}),
    );
    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    m.converge(&mut c, &h, &rt);
    wait_for("inactive ClientShell connection", || {
        inactive_client_connected(&h).then_some(())
    });
    settle(&mut c, &mut m, Duration::from_millis(500));

    // Every pane references a live terminal with Herdr's status.
    assert_eq!(m.state.panes().count(), 2);
    for p in m.state.panes() {
        let t = m
            .state
            .terminal(p.content.terminal_id().expect("terminal content").as_str())
            .expect("the terminal is in the catalog");
        assert_eq!(t.lifecycle.as_str(), "live");
        let st = t.status.as_ref().unwrap();
        assert_eq!(st.source.as_str(), "backend_detected");
        assert_eq!(t.cwd.as_deref(), h.work().to_str());
    }

    let before = m.patches;
    let started = Instant::now();
    h.ok(
        "pane.send_input",
        json!({"pane_id": p1, "text": "for i in $(seq 1 3000); do echo line $i; done", "keys": ["Enter"]}),
    );
    wait_for("the output", || {
        let r = h
            .call(
                "pane.read",
                json!({"pane_id": p1, "source": "recent", "lines": 5}),
            )
            .ok()?;
        r["read"]["text"]
            .as_str()?
            .contains("line 3000")
            .then_some(())
    });
    // Nothing (structural) happened: count patches over three seconds.
    let until = started + Duration::from_secs(3);
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if m.try_next_patch(&mut c, left).is_none() {
            break;
        }
    }
    let n = m.patches - before;
    eprintln!("catalog patches during the output: {n}");
    assert!(n <= 3, "{n} catalog patches for one pane's output");
    m.assert_matches_get(&mut c);
}

/// Herdr restart: structure IDs survive, terminals are new, the epoch
/// changes, the runtime goes stale and comes back, old-epoch commands fail.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn herdr_restart_keeps_structure_and_changes_epoch() {
    let mut h = Herdr::started();
    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": h.work(), "label": "keep"}),
    );
    let ws = s(&r["workspace_id"]);
    let p1 = s(&r["pane_id"]);
    // Commands name objects the catalog has published.
    m.converge(&mut c, &h, &rt);
    run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "terminal": {}}),
    );
    let r = run(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": ws, "label": "two"}),
    );
    let tab2 = s(&r["tab_id"]);
    m.converge(&mut c, &h, &rt);
    let ids = m.ids();
    let epoch0 = m.runtime().epoch;
    assert_eq!(ids["pane"].len(), 3);

    h.stop();
    m.until(&mut c, "stale runtime", |st| !live(st));
    assert_eq!(m.ids(), ids, "a stale runtime keeps its last entities");
    assert_eq!(m.runtime().epoch, epoch0);
    fails(
        &mut c,
        &m,
        "tab.rename",
        json!({"tab_id": tab2, "label": "x"}),
        "runtime_offline",
    );

    h.start();
    m.until(&mut c, "live runtime with a new epoch", |st| {
        st.runtimes()
            .any(|r| r.freshness == Freshness::Live && r.epoch != epoch0)
    });
    m.until(&mut c, "restored session", |st| {
        st.terminals().count() == 3
            && st
                .terminals()
                .all(|t| !ids["terminal"].contains(&t.id.to_string()))
    });
    m.converge(&mut c, &h, &rt);
    let after = m.ids();
    assert_eq!(after["workspace"], ids["workspace"]);
    assert_eq!(after["tab"], ids["tab"]);
    assert_eq!(after["pane"], ids["pane"]);
    let old: BTreeSet<_> = ids["terminal"].iter().collect();
    assert!(after["terminal"].iter().all(|t| !old.contains(t)));
    let epoch1 = m.runtime().epoch;
    assert_ne!(epoch1, epoch0);

    // A command carrying the old epoch is refused; the new one works.
    fails_with_epoch(
        &mut c,
        &m,
        &epoch0,
        "tab.rename",
        json!({"tab_id": tab2, "label": "x"}),
    );
    run(
        &mut c,
        &m,
        "tab.rename",
        json!({"tab_id": tab2, "label": "renamed"}),
    );
    m.converge(&mut c, &h, &rt);
    assert_eq!(m.state.tab(&tab2).unwrap().label, "renamed");
}

fn fails_with_epoch(c: &mut Client, m: &Mirror, epoch: &str, kind: &str, input: Value) {
    let rec = submit_with_epoch(c, m, epoch, kind, input);
    assert_eq!(rec["state"], "failed", "{rec}");
    assert_eq!(rec["error"]["code"], "target_stale", "{rec}");
}

/// Commands and options Herdr does not support fail with
/// `command_not_supported`, are absent from the capability list, and change
/// nothing.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn unsupported_commands_and_options() {
    let h = Herdr::started();
    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": h.work(), "label": "u"}),
    );
    let ws = s(&r["workspace_id"]);
    let tab = s(&r["tab_id"]);
    let pane = s(&r["pane_id"]);
    let term = s(&r["terminal_id"]);
    m.converge(&mut c, &h, &rt);
    let r = run(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": ws, "label": "other"}),
    );
    let other_pane = s(&r["pane_id"]);
    m.converge(&mut c, &h, &rt);
    let shape = h.shape();
    let caps = m.runtime().capabilities;

    // Not in the capability list: rejected before reaching the backend.
    let cases = [
        (
            "workspace.close",
            json!({"workspace_id": ws, "terminals": "keep"}),
            "workspace.close:keep",
        ),
        (
            "tab.close",
            json!({"tab_id": tab, "terminals": "keep"}),
            "tab.close:keep",
        ),
        (
            "pane.close",
            json!({"pane_id": pane, "terminal": "keep"}),
            "pane.close:keep",
        ),
        (
            "pane.split",
            json!({"pane_id": pane, "direction": "right", "terminal": {"terminal_id": term}}),
            "pane.split:existing",
        ),
        (
            "terminal.create",
            json!({"folder": h.work()}),
            "terminal.create:unplaced",
        ),
        (
            "terminal.unplace",
            json!({"terminal_id": term}),
            "terminal.unplace",
        ),
        (
            "terminal.remove",
            json!({"terminal_id": term}),
            "terminal.remove",
        ),
    ];
    for (kind, input, cap) in cases {
        assert!(!caps.iter().any(|c| c == cap), "{cap} is advertised");
        fails(&mut c, &m, kind, input, "command_not_supported");
    }
    // Advertised kinds whose particular variant Herdr cannot do.
    fails(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": pane, "direction": "right", "terminal": {"argv": ["top"]}}),
        "command_not_supported",
    );
    fails(
        &mut c,
        &m,
        "pane.swap",
        json!({"pane_id": pane, "with_pane_id": other_pane}),
        "command_not_supported",
    );
    // Nothing changed.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(h.shape(), shape);
    m.converge(&mut c, &h, &rt);
}

/// Worktrees on a temporary git repository.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn worktrees() {
    let h = Herdr::started();
    let repo = h.work().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "x\n").unwrap();
    git(&repo, &["add", "README"]);
    git(&repo, &["commit", "-q", "-m", "init"]);

    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime().id.to_string();
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": repo, "label": "repo"}),
    );
    let src = s(&r["workspace_id"]);
    m.converge(&mut c, &h, &rt);

    let list = |c: &mut Client, m: &Mirror| -> Vec<Value> {
        c.ok(
            "worktree.list",
            json!({"machine_id": m.machine, "runtime_id": rt, "workspace_id": src}),
        )["worktrees"]
            .as_array()
            .unwrap()
            .clone()
    };
    let l = list(&mut c, &m);
    assert_eq!(l.len(), 1, "{l:?}");
    assert_eq!(l[0]["path"], repo.to_str().unwrap());
    assert_eq!(l[0]["branch"], "main");

    // create: a new workspace with repo info and its branch.
    let feat_path = h.home().join("wt-feat");
    let r = run(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat", "path": feat_path}),
    );
    let feat_ws = s(&r["workspace_id"]);
    m.until(&mut c, "worktree workspace with branch", |st| {
        st.workspace(&feat_ws)
            .is_some_and(|w| w.branch.as_deref() == Some("feat"))
    });
    let w = m.state.workspace(&feat_ws).unwrap().clone();
    let info = w.worktree.as_ref().expect("repo info");
    assert!(info.is_linked_worktree);
    assert_eq!(info.checkout_path, feat_path.to_str().unwrap());
    assert!(m.state.tab(&s(&r["tab_id"])).is_some());
    assert!(m.state.terminal(&s(&r["terminal_id"])).is_some());
    m.converge(&mut c, &h, &rt);
    // The source workspace now carries repo info too (Herdr's membership).
    if let Some(i) = &m.state.workspace(&src).unwrap().worktree {
        assert!(!i.is_linked_worktree);
        assert_eq!(
            m.state.workspace(&src).unwrap().branch.as_deref(),
            Some("main")
        );
    }
    let l = list(&mut c, &m);
    let feat = l
        .iter()
        .find(|e| e["branch"] == "feat")
        .expect("feat listed");
    assert_eq!(feat["workspace_id"], feat_ws.as_str());

    // An existing branch name is taken.
    fails(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat", "path": h.home().join("wt-dup")}),
        "name_taken",
    );

    // open: already open, by branch.
    let r = run(
        &mut c,
        &m,
        "worktree.open",
        json!({"workspace_id": src, "branch": "feat"}),
    );
    assert_eq!(r["already_open"], true);
    assert_eq!(s(&r["workspace_id"]), feat_ws);
    // open: an existing checkout that is not open, by path.
    let other_path = h.home().join("wt-other");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            other_path.to_str().unwrap(),
        ],
    );
    let r = run(
        &mut c,
        &m,
        "worktree.open",
        json!({"workspace_id": src, "path": other_path}),
    );
    assert_eq!(r["already_open"], false);
    let other_ws = s(&r["workspace_id"]);
    m.until(&mut c, "opened worktree workspace", |st| {
        st.workspace(&other_ws)
            .is_some_and(|w| w.branch.as_deref() == Some("other"))
    });
    m.converge(&mut c, &h, &rt);

    // remove a clean checkout: the workspace and the directory are gone.
    run(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": other_ws, "force": false}),
    );
    m.until(&mut c, "removed workspace", |st| {
        st.workspace(&other_ws).is_none()
    });
    assert!(!other_path.exists());
    m.converge(&mut c, &h, &rt);

    // remove a dirty checkout: refused without force, done with it.
    std::fs::write(feat_path.join("dirty.txt"), "uncommitted\n").unwrap();
    fails(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": feat_ws, "force": false}),
        "worktree_dirty",
    );
    assert!(feat_path.exists());
    m.converge(&mut c, &h, &rt);
    assert!(m.state.workspace(&feat_ws).is_some());
    run(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": feat_ws, "force": true}),
    );
    m.until(&mut c, "force-removed workspace", |st| {
        st.workspace(&feat_ws).is_none()
    });
    assert!(!feat_path.exists());
    m.converge(&mut c, &h, &rt);
    m.assert_matches_get(&mut c);
}

/// The source starts while Herdr is down: the runtime is listed stale; it
/// comes alive when the server starts (and nothing is created).
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn server_down_at_source_start() {
    let mut h = Herdr::new();
    let gw = Gateway::new(&h);
    let (mut c, mut m) = connect(&gw);
    let rt = m.runtime();
    assert_eq!(rt.freshness, Freshness::Stale);
    assert_eq!(rt.capabilities, catalog_capabilities());
    fails(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": h.work()}),
        "runtime_offline",
    );

    h.start();
    m.until(&mut c, "live runtime", live);
    assert_ne!(m.runtime().epoch, rt.epoch);
    m.assert_matches_get(&mut c);
    assert_eq!(m.state.workspaces().count(), 0);
    assert_eq!(h.workspace_count(), 0);
}

/// `--herdr-session` (repeated): one runtime per Herdr session, each with
/// its own epoch and liveness.
#[test]
#[ignore = "set HERDR_BIN to a herdr v0.9.5 binary to run"]
fn one_runtime_per_configured_session() {
    let h = Herdr::started();
    let mut work = h.named("work");
    work.start();
    let gw = Gateway::new(&h)
        .arg("--herdr-session")
        .arg("default")
        .arg("--herdr-session")
        .arg("work");
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "two live runtimes", |st| {
        st.runtimes().count() == 2 && st.runtimes().all(|r| r.freshness == Freshness::Live)
    });
    let def = m.runtime_named("default");
    let wrt = m.runtime_named("work");
    assert_ne!(def.id, wrt.id);
    assert_ne!(def.epoch, wrt.epoch, "two server processes");

    let rec = submit_to(
        &mut c,
        &m,
        &wrt,
        "workspace.create",
        json!({"folder": h.work(), "label": "in-work"}),
    );
    assert_eq!(rec["state"], "submitted", "{rec}");
    let ws = s(&rec["result"]["workspace_id"]);
    m.until(&mut c, "workspace in the work runtime", |st| {
        st.workspace(&ws).is_some_and(|w| w.runtime_id == wrt.id)
    });
    assert_eq!(work.workspace_count(), 1);
    assert_eq!(h.workspace_count(), 0);
    m.converge(&mut c, &work, wrt.id.as_str());

    // Only the stopped session goes stale.
    work.stop();
    m.until(&mut c, "work stale", |st| {
        st.runtimes()
            .any(|r| r.session_name == "work" && r.freshness == Freshness::Stale)
    });
    assert_eq!(m.runtime_named("default").freshness, Freshness::Live);
    assert!(m.state.workspace(&ws).is_some(), "stale keeps entities");
    drop(work);
}
