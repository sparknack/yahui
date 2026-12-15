//! `yahui-gateway source --backend herdr-core` against a real, private
//! herdr-core, driven through `yahui-gateway bridge` with yahui-protocol
//! messages. Run with
//! `HC_BIN=/path/to/hc cargo test -p yahui-backend-core -- --include-ignored`.
//!
//! After every change the watched catalog must converge to what the core's
//! own state implies (its terminal list and document, read straight from
//! the core; see `common::expected`) and equal a fresh `catalog.get`.

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;
use yahui_protocol::catalog::{CatalogState, Freshness, Lifecycle, PaneContent, PaneLayout};

fn live(st: &CatalogState) -> bool {
    st.runtimes().any(|r| r.freshness == Freshness::Live)
}

/// Every command kind, plus terminal views, agent input, the draft guard of
/// herdr-core's input and starting agents, and the mute commands the source
/// runs itself.
fn full_capabilities() -> Vec<String> {
    use yahui_source::backend as b;
    let mut c = hc_backend::capabilities(&hc_backend::document::DocKind::Missing);
    c.push(b::TERMINAL_VIEW_CAPABILITY.into());
    c.push(b::AGENT_INPUT_CAPABILITY.into());
    c.push(b::AGENT_DRAFT_GUARD_CAPABILITY.into());
    c.extend(b::LAUNCH_CAPABILITIES.iter().map(|k| (*k).to_owned()));
    yahui_source::mutes::with_mute_capabilities(&c)
}

/// The core address of a public terminal ID.
fn addr(core: &Core, gw: &Gateway, m: &Mirror, public: &str) -> String {
    core.terminals()
        .into_keys()
        .find(|a| m.term_id(gw, a) == public)
        .unwrap_or_else(|| panic!("no core terminal behind {public}"))
}

fn term_of(st: &CatalogState, pane: &str) -> String {
    st.pane(pane)
        .unwrap_or_else(|| panic!("no pane {pane}"))
        .content
        .terminal_id()
        .unwrap()
        .to_string()
}

/// Panes showing a terminal.
fn panes_showing(st: &CatalogState, terminal: &str) -> usize {
    st.panes()
        .filter(|p| {
            p.content
                .terminal_id()
                .is_some_and(|t| t.as_str() == terminal)
        })
        .count()
}

fn root_ratio(st: &CatalogState, tab: &str) -> Option<f64> {
    match st.tab(tab)?.layout.as_ref()? {
        PaneLayout::Split { ratio, .. } => Some(*ratio),
        _ => None,
    }
}

/// The native pane behind a create's result is in the document, showing the
/// result's terminal, and the catalog shows that pane with that terminal.
fn in_document(core: &Core, gw: &Gateway, m: &Mirror, doc: &Value, r: &Value) {
    fn blocks(n: &Value, out: &mut Vec<(String, String)>) {
        if let Some(t) = n["content"]["terminal"].as_str() {
            out.push((n["id"].as_str().unwrap_or("").to_owned(), t.to_owned()));
        }
        for c in n["children"].as_array().into_iter().flatten() {
            blocks(c, out);
        }
    }
    let mut all = Vec::new();
    for sp in doc["spaces"].as_array().into_iter().flatten() {
        for t in sp["tabs"].as_array().into_iter().flatten() {
            blocks(&t["root"], &mut all);
        }
    }
    let (pane, term) = (r["pane_id"].as_str().unwrap(), r["terminal_id"].as_str().unwrap());
    let a = addr(core, gw, m, term);
    let native: Vec<&String> = all.iter().filter(|(_, t)| *t == a).map(|(p, _)| p).collect();
    assert_eq!(native.len(), 1, "{a} once in {doc}");
    assert_eq!(m.pane_id(gw, native[0]), pane, "the result's pane is the document's");
    assert_eq!(term_of(&m.state, pane), term, "and the catalog's");
}

fn label(core: &Core, address: &str, key: &str) -> Option<String> {
    core.labels(address)[key]
        .as_str()
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn empty_core_shows_the_runtime_and_writes_nothing() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let rt = m.runtime();
    assert_eq!(rt.backend.as_str(), "herdr-core");
    assert_eq!(rt.session_name, SESSION);
    assert_eq!(rt.capabilities, full_capabilities());
    assert!(rt.capabilities.iter().any(|k| k == "worktree.list"));
    assert_ne!(rt.epoch, "none");
    // The version the core said in its hello.
    assert!(
        rt.backend_version.as_deref().is_some_and(|v| !v.is_empty()),
        "{:?}",
        rt.backend_version
    );
    assert_eq!(m.state.workspaces().count(), 0);
    assert_eq!(m.state.terminals().count(), 0);
    // The machine's home: the HOME the source (and its backend) runs with.
    assert_eq!(m.state.home(), gw.home.to_str());

    // Nothing happens: three seconds later the core has no document and no
    // terminal, and the catalog is unchanged.
    let (_, version) = core.doc();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        core.doc(),
        (Value::Null, version),
        "the source wrote the document"
    );
    assert!(core.terminals().is_empty(), "the source started a terminal");
    m.assert_matches_get(&mut c);
    assert_eq!(m.state.workspaces().count(), 0);
}

/// Every command through Yahui: the change arrives as a patch, the catalog
/// converges to the core's own state and equals `catalog.get`, and every
/// ID in a result resolves.
#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn every_command_through_yahui() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let work = core.work();
    let work_s = work.to_str().unwrap().to_owned();

    macro_rules! check {
        ($r:expr) => {{
            ids_resolve(&mut m, &mut c, &$r);
            m.converge(&mut c, &core, &gw);
            m.assert_matches_get(&mut c);
        }};
    }
    macro_rules! cmd {
        ($kind:expr, $input:expr) => {{
            let before = m.patches;
            let r = run(&mut c, &m, $kind, $input);
            check!(r);
            if m.patches == before {
                assert!(
                    m.try_next_patch(&mut c, TIMEOUT).is_some(),
                    "{}: the change arrived as a patch",
                    $kind
                );
                check!(r);
            }
            r
        }};
    }

    // workspace.create, unnamed, with no document: labels only, none created.
    let r = cmd!("workspace.create", json!({"folder": work}));
    let (alpha, tab1, p1, t1) = (
        s(&r["workspace_id"]),
        s(&r["tab_id"]),
        s(&r["pane_id"]),
        s(&r["terminal_id"]),
    );
    let a1 = addr(&core, &gw, &m, &t1);
    assert_eq!(m.panes_of_tab(&tab1), std::slice::from_ref(&p1));
    assert_eq!(term_of(&m.state, &p1), t1);
    assert_eq!(
        p1,
        m.pane_id(&gw, &format!("p-{a1}")),
        "the synthesized pane id"
    );
    assert_eq!(m.state.workspace(&alpha).unwrap().label, "work");
    assert_eq!(core.doc().0, Value::Null, "label-only: no document yet");
    assert_eq!(
        m.ws_id(&gw, &label(&core, &a1, "herdr.space").unwrap()),
        alpha
    );
    assert_eq!(
        m.tab_id(&gw, &label(&core, &a1, "herdr.tab").unwrap()),
        tab1
    );
    assert_eq!(
        m.state.terminal(&t1).unwrap().cwd.as_deref(),
        Some(work_s.as_str())
    );

    // workspace.create, named: tier 2, writes the document (with alpha).
    let r = cmd!("workspace.create", json!({"folder": work, "label": "beta"}));
    let beta = s(&r["workspace_id"]);
    assert_eq!(m.state.workspace(&beta).unwrap().label, "beta");
    assert_eq!(m.workspaces(), [alpha.clone(), beta.clone()]);
    assert_eq!(
        core.doc().0["spaces"].as_array().unwrap().len(),
        2,
        "the adoption was recorded too"
    );
    assert_eq!(
        m.panes_of_tab(&tab1),
        std::slice::from_ref(&p1),
        "ids survive being written down"
    );

    // workspace.create, unnamed, with a document: written in the same command.
    let (_, v0) = core.doc();
    let r = cmd!("workspace.create", json!({"folder": work}));
    let (doc, v1) = core.doc();
    assert_eq!(v1, v0 + 1, "workspace.create unnamed with a document: one write");
    in_document(&core, &gw, &m, &doc, &r);
    let delta = s(&r["workspace_id"]);
    assert_eq!(m.state.workspace(&delta).unwrap().label, "work");
    cmd!(
        "workspace.close",
        json!({"workspace_id": delta, "terminals": "end"})
    );
    assert_eq!(m.workspaces(), [alpha.clone(), beta.clone()]);

    // tab.create, unnamed and named. With a document, the unnamed one writes
    // it in the same command (one version), and the result's pane is the
    // document's.
    let (_, v0) = core.doc();
    let r = cmd!("tab.create", json!({"workspace_id": alpha}));
    let tab2 = s(&r["tab_id"]);
    let (doc, v1) = core.doc();
    assert_eq!(v1, v0 + 1, "tab.create unnamed with a document: one write");
    in_document(&core, &gw, &m, &doc, &r);
    let r = cmd!(
        "tab.create",
        json!({"workspace_id": alpha, "label": "logs"})
    );
    let tab3 = s(&r["tab_id"]);
    assert_eq!(
        m.tabs_of(&alpha),
        [tab1.clone(), tab2.clone(), tab3.clone()]
    );
    assert_eq!(m.state.tab(&tab3).unwrap().label, "logs");

    // pane.split right (ratio 0.3) and down.
    let r = cmd!(
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "ratio": 0.3, "terminal": {}})
    );
    let p2 = s(&r["pane_id"]);
    assert_eq!(m.panes_of_tab(&tab1), [p1.clone(), p2.clone()]);
    assert!((root_ratio(&m.state, &tab1).unwrap() - 0.3).abs() < 1e-9);
    let r = cmd!(
        "pane.split",
        json!({"pane_id": p2, "direction": "down", "terminal": {"folder": "/tmp"}})
    );
    let (p3, t3) = (s(&r["pane_id"]), s(&r["terminal_id"]));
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
    // The same directory: on macOS /tmp is a symlink, and depending on the
    // shell the core reports either spelling (/tmp or /private/tmp).
    let cwd = m.state.terminal(&t3).unwrap().cwd.clone().expect("cwd");
    assert_eq!(std::fs::canonicalize(&cwd).unwrap(), std::fs::canonicalize("/tmp").unwrap(), "{cwd}");

    // terminal.create, unplaced; then pane.split with it.
    let r = cmd!(
        "terminal.create",
        json!({"folder": work, "argv": ["sh"], "name": "loose"})
    );
    let tu = s(&r["terminal_id"]);
    let au = addr(&core, &gw, &m, &tu);
    assert_eq!(panes_showing(&m.state, &tu), 0, "unplaced");
    assert_eq!(label(&core, &au, "herdr.space"), None);
    assert_eq!(core.terminal(&au)["keep"], false);
    assert_eq!(m.state.terminal(&tu).unwrap().extra["name"], "loose");
    let r = cmd!(
        "pane.split",
        json!({"pane_id": p3, "direction": "right", "terminal": {"terminal_id": tu}})
    );
    let pu = s(&r["pane_id"]);
    assert_eq!(s(&r["terminal_id"]), tu);
    assert_eq!(term_of(&m.state, &pu), tu);
    assert_eq!(
        m.ws_id(&gw, &label(&core, &au, "herdr.space").unwrap()),
        alpha
    );
    assert_eq!(core.terminal(&au)["keep"], true);

    // terminal.create, placed (into a tab; into a new tab).
    let r = cmd!(
        "terminal.create",
        json!({"placement": {"workspace_id": alpha, "tab_id": tab2}})
    );
    let tp = s(&r["terminal_id"]);
    assert_eq!(panes_showing(&m.state, &tp), 1);
    assert_eq!(
        m.state
            .panes()
            .find(|p| p.content.terminal_id().is_some_and(|t| t.as_str() == tp))
            .unwrap()
            .tab_id
            .as_str(),
        tab2
    );
    let r = cmd!(
        "terminal.create",
        json!({"placement": {"workspace_id": beta}, "argv": ["sh"]})
    );
    let tq = s(&r["terminal_id"]);
    assert_eq!(m.tabs_of(&beta).len(), 2, "a new tab from its labels");
    assert_eq!(panes_showing(&m.state, &tq), 1);

    // Renames.
    cmd!(
        "workspace.rename",
        json!({"workspace_id": alpha, "label": "Alpha"})
    );
    cmd!("tab.rename", json!({"tab_id": tab2, "label": "second"}));
    cmd!("pane.rename", json!({"pane_id": p3, "title": "right"}));
    assert_eq!(m.state.workspace(&alpha).unwrap().label, "Alpha");
    assert_eq!(m.state.tab(&tab2).unwrap().label, "second");
    assert_eq!(m.state.pane(&p3).unwrap().title.as_deref(), Some("right"));
    cmd!(
        "workspace.rename",
        json!({"workspace_id": alpha, "label": ""})
    );
    assert_eq!(
        m.state.workspace(&alpha).unwrap().label,
        "work",
        "automatic name again"
    );

    // Moves, swap, ratio.
    cmd!(
        "workspace.move",
        json!({"workspace_id": beta, "before_workspace_id": alpha})
    );
    assert_eq!(m.workspaces(), [beta.clone(), alpha.clone()]);
    cmd!("tab.move", json!({"tab_id": tab3, "before_tab_id": tab1}));
    assert_eq!(
        m.tabs_of(&alpha),
        [tab3.clone(), tab1.clone(), tab2.clone()]
    );
    cmd!("pane.swap", json!({"pane_id": p2, "with_pane_id": p3}));
    assert_eq!(
        m.panes_of_tab(&tab1),
        [p1.clone(), p3.clone(), p2.clone(), pu.clone()]
    );
    cmd!(
        "layout.set_ratio",
        json!({"tab_id": tab1, "path": [], "ratio": 0.75})
    );
    assert!((root_ratio(&m.state, &tab1).unwrap() - 0.75).abs() < 1e-6);
    let tp_pane = m.panes_of_tab(&tab2)[0].clone();
    let r = cmd!(
        "pane.move",
        json!({"pane_id": p3, "destination": {"tab_id": tab2, "beside_pane_id": tp_pane, "direction": "down"}})
    );
    assert_eq!(s(&r["pane_id"]), p3, "the pane keeps its id");
    let in_tab2 = m.panes_of_tab(&tab2);
    assert_eq!(in_tab2.len(), 3);
    assert_eq!(
        in_tab2[..2],
        [tp_pane.clone(), p3.clone()],
        "below the pane it was moved beside"
    );
    assert_eq!(
        m.tab_id(
            &gw,
            &label(&core, &addr(&core, &gw, &m, &t3), "herdr.tab").unwrap()
        ),
        tab2,
        "labels follow"
    );
    let r = cmd!(
        "pane.move",
        json!({"pane_id": p3, "destination": {"new_tab_in": beta}})
    );
    assert_eq!(s(&r["pane_id"]), p3);
    assert_eq!(m.state.pane(&p3).unwrap().workspace_id.as_str(), beta);
    let r = cmd!(
        "pane.move",
        json!({"pane_id": p3, "destination": {"new_workspace": true}})
    );
    let gamma = m
        .state
        .pane(&s(&r["pane_id"]))
        .unwrap()
        .workspace_id
        .to_string();
    assert_eq!(m.workspaces().len(), 3);

    // terminal.unplace, terminal.end, terminal.remove.
    cmd!("terminal.unplace", json!({"terminal_id": tp}));
    let ap = addr(&core, &gw, &m, &tp);
    assert_eq!(panes_showing(&m.state, &tp), 0);
    assert_eq!(m.state.terminal(&tp).unwrap().lifecycle, Lifecycle::Live);
    assert_eq!(label(&core, &ap, "herdr.space"), None);
    fails(
        &mut c,
        &m,
        "terminal.remove",
        json!({"terminal_id": tp}),
        "invalid_input",
    );
    cmd!("terminal.end", json!({"terminal_id": tp}));
    assert_eq!(
        m.state.terminal(&tp).unwrap().lifecycle,
        Lifecycle::Finished
    );
    cmd!("terminal.remove", json!({"terminal_id": tp}));
    assert!(m.state.terminal(&tp).is_none());
    assert!(!core.terminals().contains_key(&ap), "removed from the core");

    // pane.close: keep, then end.
    cmd!("pane.close", json!({"pane_id": pu, "terminal": "keep"}));
    assert!(m.state.pane(&pu).is_none());
    assert_eq!(m.state.terminal(&tu).unwrap().lifecycle, Lifecycle::Live);
    assert_eq!(panes_showing(&m.state, &tu), 0);
    assert_eq!(label(&core, &au, "herdr.space"), None, "parked");
    let t2 = term_of(&m.state, &p2);
    cmd!("pane.close", json!({"pane_id": p2, "terminal": "end"}));
    assert!(m.state.pane(&p2).is_none());
    assert_eq!(
        core.terminal(&addr(&core, &gw, &m, &t2))["reason"],
        "killed"
    );
    assert_eq!(
        m.state.terminal(&t2).unwrap().lifecycle,
        Lifecycle::Finished
    );

    // tab.close with end; workspace.close with keep and with end.
    let tab2_terms: Vec<String> = m
        .panes_of_tab(&tab2)
        .iter()
        .map(|p| term_of(&m.state, p))
        .collect();
    cmd!("tab.close", json!({"tab_id": tab2, "terminals": "end"}));
    assert!(m.state.tab(&tab2).is_none());
    for t in &tab2_terms {
        assert_eq!(m.state.terminal(t).unwrap().lifecycle, Lifecycle::Finished);
    }
    let beta_terms: Vec<String> = m
        .state
        .panes()
        .filter(|p| p.workspace_id.as_str() == beta)
        .filter_map(|p| p.content.terminal_id().map(|t| t.to_string()))
        .collect();
    assert!(!beta_terms.is_empty());
    cmd!(
        "workspace.close",
        json!({"workspace_id": beta, "terminals": "keep"})
    );
    assert!(m.state.workspace(&beta).is_none());
    for t in &beta_terms {
        assert_eq!(
            m.state.terminal(t).unwrap().lifecycle,
            Lifecycle::Live,
            "kept"
        );
        assert_eq!(panes_showing(&m.state, t), 0, "unplaced");
    }
    // Nothing comes back by itself (the parked terminals stay unplaced).
    std::thread::sleep(Duration::from_millis(500));
    m.converge(&mut c, &core, &gw);
    assert!(m.state.workspace(&beta).is_none());
    let alpha_terms: Vec<String> = m
        .state
        .panes()
        .filter(|p| p.workspace_id.as_str() == alpha)
        .filter_map(|p| p.content.terminal_id().map(|t| t.to_string()))
        .collect();
    cmd!(
        "workspace.close",
        json!({"workspace_id": alpha, "terminals": "end"})
    );
    assert!(m.state.workspace(&alpha).is_none());
    for t in &alpha_terms {
        assert_eq!(m.state.terminal(t).unwrap().lifecycle, Lifecycle::Finished);
    }
    assert_eq!(m.workspaces(), [gamma]);
    // Unknown targets.
    fails(
        &mut c,
        &m,
        "tab.rename",
        json!({"tab_id": tab1, "label": "x"}),
        "target_stale",
    );
}

/// Changes made behind the source's back: other clients' terminals and
/// documents. Nothing the source does writes to the core.
#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn external_changes_follow_herdr_app_rules() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let work = core.work();
    let work_s = work.to_str().unwrap();

    // A labeled terminal on a core without a document: adopted into the
    // workspace and tab its labels name.
    let a1 = core.run_bg(&[
        "--cwd",
        work_s,
        "--label",
        "herdr.space=spx",
        "--label",
        "herdr.tab=tbx",
        "sh",
    ]);
    let a2 = core.run_bg(&["--cwd", work_s, "--label", "herdr.space=spx", "sh"]);
    let t1 = m.term_id(&gw, &a1);
    m.until(&mut c, "the adoption", |st| panes_showing(st, &t1) == 1);
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
    let ws = m.ws_id(&gw, "spx");
    assert_eq!(
        m.tabs_of(&ws),
        [m.tab_id(&gw, "tbx"), m.tab_id(&gw, &format!("tb-{a2}"))]
    );
    assert_eq!(
        m.panes_of_tab(&m.tab_id(&gw, "tbx")),
        [m.pane_id(&gw, &format!("p-{a1}"))]
    );
    // Reading wrote nothing: no document, labels and keep as they were.
    let before = (
        core.labels(&a1),
        core.terminal(&a1)["keep"].clone(),
        core.labels(&a2),
    );
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(core.doc().0, Value::Null, "the view wrote the document");
    assert_eq!(
        (
            core.labels(&a1),
            core.terminal(&a1)["keep"].clone(),
            core.labels(&a2)
        ),
        before
    );

    // Without labels: unplaced. A child: under its parent.
    let a3 = core.run_bg(&["--cwd", work_s, "sh"]);
    let a4 = core.run_bg(&["--cwd", work_s, "--parent", &a1, "sh"]);
    let (t3, t4) = (m.term_id(&gw, &a3), m.term_id(&gw, &a4));
    m.until(&mut c, "the new terminals", |st| {
        st.terminal(&t3).is_some() && st.terminal(&t4).is_some()
    });
    m.converge(&mut c, &core, &gw);
    assert_eq!(panes_showing(&m.state, &t3), 0);
    assert_eq!(panes_showing(&m.state, &t4), 0);
    assert_eq!(
        m.state
            .terminal(&t4)
            .unwrap()
            .parent_terminal_id
            .as_ref()
            .map(|p| p.to_string()),
        Some(t1.clone())
    );
    assert_eq!(m.state.terminal(&t3).unwrap().parent_terminal_id, None);

    // A program reporting its status (OSC 7501) and app: status and agent.
    let script =
        "printf '\\033]7501;state=blocked:kind=permission:app=demo\\033\\\\'; exec sleep 600";
    let a5 = core.run_bg(&[
        "--cwd",
        work_s,
        "--label",
        "herdr.space=spx",
        "--label",
        "herdr.tab=tbx",
        "sh",
        "-c",
        script,
    ]);
    let t5 = m.term_id(&gw, &a5);
    m.until(&mut c, "the reported status", |st| {
        st.terminal(&t5)
            .and_then(|t| t.status.as_ref())
            .is_some_and(|s| s.state == "blocked")
    });
    let t = m.state.terminal(&t5).unwrap().clone();
    let st = t.status.unwrap();
    assert_eq!(
        (st.reason.as_deref(), st.source.as_str()),
        (Some("permission"), "program_reported")
    );
    let agent = t.agent.expect("self-reported agent");
    assert_eq!(
        (agent.kind.as_str(), agent.identified_by.as_str()),
        ("demo", "self_reported")
    );
    assert_eq!(
        m.state.terminal(&t1).unwrap().agent,
        None,
        "no report: no agent"
    );
    m.converge(&mut c, &core, &gw);

    // A terminal finishing on its own: finished, its pane gone.
    let a6 = core.run_bg(&[
        "--cwd",
        work_s,
        "--label",
        "herdr.space=spx",
        "--label",
        "herdr.tab=tbx",
        "sh",
        "-c",
        "read x; exit 3",
    ]);
    let t6 = m.term_id(&gw, &a6);
    m.until(&mut c, "the placed terminal", |st| {
        panes_showing(st, &t6) == 1
    });
    core.hc_json(&["send", &a6, "go"]);
    m.until(&mut c, "the finished terminal", |st| {
        st.terminal(&t6)
            .is_some_and(|t| t.lifecycle == Lifecycle::Finished)
    });
    m.converge(&mut c, &core, &gw);
    assert_eq!(panes_showing(&m.state, &t6), 0);
    assert_eq!(m.state.terminal(&t6).unwrap().extra["exit_code"], 3);

    // Another client writes the document: names, order, splits.
    let doc = json!({"spaces": [
        {"id": "sp-other", "name": "Other", "folder": work_s, "tabs": [
            {"id": "tb-o", "name": "main", "root": {"id": "tb-o", "type": "column", "children": [
                {"id": "pa", "type": "block", "content": {"terminal": a3}, "size": {"weight": 1}},
                {"id": "pb", "type": "block", "content": {"mod": "files"}, "title": "Files", "size": {"weight": 3}}]}},
            {"id": "tb-empty", "name": "empty"}]},
        {"id": "spx", "name": "Labeled", "folder": work_s, "tabs": [
            {"id": "tbx", "name": "", "root": {"id": "tbx", "type": "row", "children": [
                {"id": format!("p-{a1}"), "type": "block", "content": {"terminal": a1}}]}}]}]});
    core.doc_set(doc);
    let other = m.ws_id(&gw, "sp-other");
    m.until(&mut c, "the other client's document", |st| {
        st.workspace(&other).is_some()
    });
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
    assert_eq!(m.workspaces(), [other.clone(), ws.clone()]);
    assert_eq!(m.state.workspace(&ws).unwrap().label, "Labeled");
    let tbo = m.tab_id(&gw, "tb-o");
    assert_eq!(
        m.panes_of_tab(&tbo),
        [m.pane_id(&gw, "pa"), m.pane_id(&gw, "pb")]
    );
    assert!((root_ratio(&m.state, &tbo).unwrap() - 0.25).abs() < 1e-9);
    assert_eq!(
        m.state.pane(&m.pane_id(&gw, "pb")).unwrap().content,
        PaneContent::Other {
            r#type: "files".into()
        }
    );
    let empty = m.state.tab(&m.tab_id(&gw, "tb-empty")).unwrap();
    assert_eq!(
        (empty.layout.as_ref(), empty.pane_ids.len()),
        (None, 0),
        "an empty tab already in the document"
    );
    // Labeled terminals the document lacks are still adopted (a2, a5).
    assert_eq!(panes_showing(&m.state, &m.term_id(&gw, &a2)), 1);
    assert_eq!(panes_showing(&m.state, &t5), 1);

    // The document deleted: label-only recovery (no names, a3 unplaced again).
    core.doc_set(Value::Null);
    m.until(&mut c, "the document gone", |st| {
        st.workspace(&other).is_none()
    });
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
    assert_eq!(m.workspaces(), std::slice::from_ref(&ws));
    assert_eq!(m.state.workspace(&ws).unwrap().label, "work");
    assert_eq!(panes_showing(&m.state, &t3), 0);
    assert_eq!(panes_showing(&m.state, &t1), 1);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(core.doc().0, Value::Null, "still nothing written");
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_document_not_understood_leaves_tier_one_only() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let work = core.work();
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": work, "label": "named"}),
    );
    let ws = s(&r["workspace_id"]);
    let p1 = s(&r["pane_id"]);
    ids_resolve(&mut m, &mut c, &r);
    let (good, _) = core.doc();

    // Another writer leaves a document this source cannot safely edit.
    let mut bad = good.clone();
    bad["spaces"][0]["tabs"][0]["root"]["type"] = "grid".into();
    core.doc_set(bad);
    let full = full_capabilities();
    m.until(&mut c, "the capabilities to shrink", |st| {
        st.runtimes()
            .next()
            .is_some_and(|r| r.capabilities.len() < full.len())
    });
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
    let caps = m.runtime().capabilities;
    assert!(!caps.iter().any(|k| k == "pane.split"));
    assert!(caps.iter().any(|k| k == "terminal.create"));
    // Shown from labels: the workspace is still there, under its label id.
    assert!(m.state.workspace(&ws).is_some());
    let (_, version) = core.doc();
    fails(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "right", "terminal": {}}),
        "command_not_supported",
    );
    fails(
        &mut c,
        &m,
        "workspace.rename",
        json!({"workspace_id": ws, "label": "x"}),
        "command_not_supported",
    );
    fails(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": work, "label": "x"}),
        "command_not_supported",
    );
    // Tier 1 still works.
    let r = run(
        &mut c,
        &m,
        "terminal.create",
        json!({"placement": {"workspace_id": ws}}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let t = s(&r["terminal_id"]);
    assert_eq!(panes_showing(&m.state, &t), 1);
    let r = run(&mut c, &m, "workspace.create", json!({"folder": work}));
    ids_resolve(&mut m, &mut c, &r);
    run(&mut c, &m, "terminal.end", json!({"terminal_id": t}));
    m.until(&mut c, "the ended terminal", |st| {
        st.terminal(&t)
            .is_some_and(|x| x.lifecycle == Lifecycle::Finished)
    });
    m.converge(&mut c, &core, &gw);
    assert_eq!(core.doc().1, version, "the document was not written");

    // A good document again: everything is back.
    core.doc_set(good);
    m.until(&mut c, "the capabilities back", |st| {
        st.runtimes().next().is_some_and(|r| r.capabilities == full)
    });
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_core_restart_keeps_ids_and_changes_the_epoch() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let work = core.work();
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": work, "label": "kept"}),
    );
    let p1 = s(&r["pane_id"]);
    ids_resolve(&mut m, &mut c, &r);
    let r = run(
        &mut c,
        &m,
        "pane.split",
        json!({"pane_id": p1, "direction": "down", "terminal": {}}),
    );
    ids_resolve(&mut m, &mut c, &r);
    let r = run(&mut c, &m, "terminal.create", json!({"folder": work}));
    let loose = s(&r["terminal_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.converge(&mut c, &core, &gw);
    let ids = m.ids();
    let old = m.runtime();
    let old_pid = core.pid();

    core.stop();
    m.until(&mut c, "a stale runtime", |st| {
        st.runtimes().all(|r| r.freshness == Freshness::Stale)
    });
    assert_eq!(m.ids(), ids, "entities are kept while stale");
    fails(
        &mut c,
        &m,
        "tab.create",
        json!({"workspace_id": m.workspaces()[0]}),
        "runtime_offline",
    );
    core.start();
    assert_ne!(core.pid(), old_pid);
    m.until(&mut c, "a live runtime with a new epoch", |st| {
        st.runtimes()
            .all(|r| r.freshness == Freshness::Live && r.epoch != old.epoch)
    });
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
    assert_eq!(m.ids(), ids, "every public id survives the restart");
    for t in m.state.panes().filter_map(|p| p.content.terminal_id()) {
        assert_eq!(
            m.state.terminal(t.as_str()).unwrap().lifecycle,
            Lifecycle::Live,
            "kept terminals run again"
        );
    }
    assert_eq!(
        m.state.terminal(&loose).unwrap().lifecycle,
        Lifecycle::Finished,
        "not kept: ended by the stop"
    );
    // A command for the old epoch is refused; one for the new epoch works.
    fails_with_epoch(
        &mut c,
        &m,
        &old.epoch,
        "workspace.rename",
        json!({"workspace_id": m.workspaces()[0], "label": "x"}),
        "target_stale",
    );
    let r = run(
        &mut c,
        &m,
        "workspace.rename",
        json!({"workspace_id": m.workspaces()[0], "label": "after"}),
    );
    let _ = r;
    m.until(&mut c, "the rename", |st| {
        st.workspaces().any(|w| w.label == "after")
    });
}

fn fails_with_epoch(c: &mut Client, m: &Mirror, epoch: &str, kind: &str, input: Value, code: &str) {
    let rec = submit_with_epoch(c, m, epoch, kind, input);
    assert_eq!(rec["state"], "failed", "{kind}: {rec}");
    assert_eq!(rec["error"]["code"], code, "{kind}: {rec}");
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn a_core_down_at_start_is_picked_up_when_it_starts() {
    let core = Core::new();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    let rt = m.runtime();
    assert_eq!(
        (rt.freshness.as_str(), rt.epoch.as_str()),
        ("stale", "none")
    );
    fails(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": core.work()}),
        "runtime_offline",
    );
    core.start();
    m.until(&mut c, "live runtime", live);
    assert_ne!(m.runtime().epoch, "none");
    let r = run(
        &mut c,
        &m,
        "workspace.create",
        json!({"folder": core.work()}),
    );
    ids_resolve(&mut m, &mut c, &r);
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
}

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn worktrees_on_a_git_repository() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", live);
    let repo = core.work().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    let repo_s = repo.to_str().unwrap().to_owned();

    let r = run(&mut c, &m, "workspace.create", json!({"folder": repo}));
    let src = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.until(&mut c, "repository facts", |st| {
        st.workspace(&src)
            .is_some_and(|w| w.worktree.is_some() && w.branch.is_some())
    });
    let w = m.state.workspace(&src).unwrap().clone();
    let wt = w.worktree.unwrap();
    // The main repository's git directory (02.05), whether the source or
    // hc-backend filled it first.
    let key = repo.join(".git").to_str().unwrap().to_owned();
    assert_eq!(
        (
            wt.repo_key.as_str(),
            wt.repo_name.as_str(),
            wt.is_linked_worktree
        ),
        (key.as_str(), "repo", false)
    );
    assert_eq!(w.branch.as_deref(), Some("main"));
    let rt = m.runtime().id.to_string();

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
    assert_eq!(
        (
            l[0]["path"].as_str(),
            l[0]["branch"].as_str(),
            l[0]["workspace_id"].as_str()
        ),
        (Some(repo_s.as_str()), Some("main"), Some(src.as_str()))
    );

    // create: a new workspace in a new checkout.
    let r = run(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat"}),
    );
    let feat = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.until(&mut c, "the worktree's facts", |st| {
        st.workspace(&feat)
            .is_some_and(|w| w.worktree.as_ref().is_some_and(|x| x.is_linked_worktree))
    });
    let feat_wt = m.state.workspace(&feat).unwrap().worktree.clone().unwrap();
    assert_eq!(feat_wt.repo_key, key, "under its main repository's key");
    let feat_path = feat_wt.checkout_path;
    assert_eq!(
        m.state.workspace(&feat).unwrap().branch.as_deref(),
        Some("feat")
    );
    let l = list(&mut c, &m);
    assert_eq!(l.len(), 2);
    assert!(l
        .iter()
        .any(|e| e["path"] == feat_path.as_str() && e["workspace_id"] == feat.as_str()));
    fails(
        &mut c,
        &m,
        "worktree.create",
        json!({"workspace_id": src, "branch": "feat", "base": "HEAD"}),
        "name_taken",
    );

    // open: already open, and a checkout made outside.
    let r = run(
        &mut c,
        &m,
        "worktree.open",
        json!({"workspace_id": src, "branch": "feat"}),
    );
    assert_eq!(
        (s(&r["workspace_id"]), r["already_open"].as_bool()),
        (feat.clone(), Some(true))
    );
    let other = core.work().join("other");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            other.to_str().unwrap(),
        ],
    );
    let r = run(
        &mut c,
        &m,
        "worktree.open",
        json!({"workspace_id": src, "path": other}),
    );
    assert_eq!(r["already_open"], false);
    let opened = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);

    // remove: clean; dirty without and with force; the main checkout.
    run(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": feat, "force": false}),
    );
    m.until(&mut c, "the removed worktree's workspace", |st| {
        st.workspace(&feat).is_none()
    });
    assert!(!std::path::Path::new(&feat_path).exists());
    m.until(&mut c, "the other worktree's facts", |st| {
        st.workspace(&opened)
            .is_some_and(|w| w.worktree.as_ref().is_some_and(|x| x.is_linked_worktree))
    });
    std::fs::write(other.join("dirty.txt"), "x\n").unwrap();
    fails(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": opened, "force": false}),
        "worktree_dirty",
    );
    assert!(
        m.state.workspace(&opened).is_some() && other.exists(),
        "neither happened"
    );
    run(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": opened, "force": true}),
    );
    m.until(&mut c, "the forced removal", |st| {
        st.workspace(&opened).is_none()
    });
    assert!(!other.exists());
    fails(
        &mut c,
        &m,
        "worktree.remove",
        json!({"workspace_id": src, "force": true}),
        "command_not_supported",
    );
    assert_eq!(list(&mut c, &m).len(), 1);
    m.converge(&mut c, &core, &gw);
    m.assert_matches_get(&mut c);
}
