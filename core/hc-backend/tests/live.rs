//! Against a real herdr-core. Ignored by default:
//!
//!   HC_BIN=/path/to/hc cargo test -p hc-backend -- --include-ignored
//!
//! Each test starts its own private core (temporary HOME and XDG dirs, its
//! own HC_SESSION and socket under a short /tmp path) and stops it.

#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../../../third_party/upstream/herdr-app/src/layout.rs"]
mod layout;
#[path = "../../../third_party/upstream/herdr-app/src/mirror.rs"]
mod mirror;
#[path = "../../../third_party/upstream/herdr-app/src/model.rs"]
mod model;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hc_backend::arrange::{Arrangement, Lifecycle, PaneContent};
use hc_backend::attach::{AttachItem, AttachOptions, Attachment, CloseReason, Key, KeyName};
use hc_backend::document::DocKind;
use hc_backend::{Backend, Config};
use hc_client::client::{Client, connect_unix};
use serde_json::{Value, json};
use yahui_protocol::command::{ManagementCommand, ManagementResult};
use yahui_protocol::{ApiError, ApiErrorCode};

const IGNORE: &str = "needs a built hc (HC_BIN)";
const WAIT: Duration = Duration::from_secs(20);

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Core {
    root: PathBuf,
    socket: PathBuf,
}

fn hc_bin() -> PathBuf {
    PathBuf::from(std::env::var_os("HC_BIN").expect("set HC_BIN to a built hc binary"))
}

impl Core {
    fn start() -> Core {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = PathBuf::from(format!("/tmp/hcb{}x{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "state", "config", "run"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        // The real path: on macOS /tmp is a symlink to /private/tmp, and Herdr,
        // hc and git report folders resolved.
        let root = root.canonicalize().unwrap();
        let core = Core { socket: root.join("run/c.sock"), root };
        let out = core.hc(&["server", "start"]);
        assert!(out.status.success(), "server start: {}", String::from_utf8_lossy(&out.stderr));
        core
    }

    fn command(&self, args: &[&str]) -> std::process::Command {
        let mut c = std::process::Command::new(hc_bin());
        c.args(args)
            .current_dir(self.home())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home())
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("HC_SESSION", "t")
            .env("HC_SOCKET", &self.socket);
        c
    }

    fn hc(&self, args: &[&str]) -> std::process::Output {
        self.command(args).output().unwrap()
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn config(&self) -> Config {
        Config {
            socket: Some(self.socket.clone()),
            home: self.home(),
            worktree_root: Some(self.root.join("home/wt")),
            ..Config::default()
        }
    }

    async fn backend(&self) -> Backend {
        Backend::connect(self.config()).await.expect("connect")
    }

    /// A second client, plain mode, for doing things behind the backend's back.
    async fn other(&self) -> Client {
        connect_unix(&self.socket).await.unwrap()
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.hc(&["server", "stop"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn cmd(kind: &str, input: Value) -> ManagementCommand {
    ManagementCommand::parse(kind, &input).unwrap().unwrap_or_else(|| panic!("{kind} is not a command"))
}

async fn exec(b: &Backend, kind: &str, input: Value) -> ManagementResult {
    match b.execute(&cmd(kind, input.clone())).await {
        Ok(r) => r,
        Err(e) => panic!("{kind} {input}: {e:?}"),
    }
}

async fn exec_err(b: &Backend, kind: &str, input: Value) -> ApiError {
    match b.execute(&cmd(kind, input.clone())).await {
        Ok(r) => panic!("{kind} {input} succeeded: {r:?}"),
        Err(e) => e,
    }
}

fn val(r: &ManagementResult) -> Value {
    r.to_value()
}

/// `space/tab: terminal,terminal` per tab ("~" for a non-terminal pane).
fn outline(a: &Arrangement) -> Vec<String> {
    a.workspaces
        .iter()
        .flat_map(|w| {
            w.tabs.iter().map(move |t| {
                let panes: Vec<&str> = t.panes.iter().map(|p| p.content.terminal().unwrap_or("~")).collect();
                format!("{}/{}: {}", w.id, t.id, panes.join(","))
            })
        })
        .collect()
}

async fn until<T>(b: &Backend, what: &str, f: impl FnMut(&Arrangement, &hc_backend::Snapshot) -> Option<T>) -> T {
    match b.wait_for(WAIT, f).await {
        Some(v) => v,
        None => panic!("timed out waiting for {what}; arrangement: {:#?}", b.arrangement()),
    }
}

async fn doc_get(c: &Client) -> (Value, u64) {
    let r = c.call_raw("doc.get", json!({"name": "herdr-app"})).await.unwrap();
    (r["value"].clone(), r["version"].as_u64().unwrap())
}

/// The core's document read by herdr-app's own reader: every pane we see
/// shows the terminal herdr-app would show there.
async fn upstream_agrees(c: &Client, a: &Arrangement) {
    let (value, _) = doc_get(c).await;
    let doc: mirror::Document = serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("herdr-app cannot read {value}: {e}"));
    let mut m = model::Model::default();
    doc.replace(&mut m, None);
    for w in &a.workspaces {
        assert!(m.space(&w.id).is_some(), "herdr-app has no space {}", w.id);
        for t in &w.tabs {
            for p in &t.panes {
                if let Some(addr) = p.content.terminal() {
                    assert_eq!(m.address_of(&p.id).as_deref(), Some(addr), "pane {} in {value}", p.id);
                }
            }
        }
    }
}

fn mkdir(p: &Path) -> String {
    std::fs::create_dir_all(p).unwrap();
    p.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn structural_commands_on_an_empty_core() {
    let core = Core::start();
    let b = core.backend().await;
    let other = core.other().await;
    let a = b.arrangement();
    assert_eq!(a.document, DocKind::Missing);
    assert!(a.workspaces.is_empty());
    let proj = mkdir(&core.home().join("proj"));

    // Tier 1: a workspace from labels alone; no document yet.
    let r = val(&exec(&b, "workspace.create", json!({"folder": proj})).await);
    let (ws, t1, p1, term1) = (r["workspace_id"].as_str().unwrap().to_owned(), r["tab_id"].as_str().unwrap().to_owned(), r["pane_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    until(&b, "the workspace from labels", |a, _| a.pane(&p1).map(|_| ())).await;
    let a = b.arrangement();
    assert_eq!(outline(&a), [format!("{ws}/{t1}: {term1}")]);
    assert_eq!(a.workspaces[0].display_name, "proj");
    assert_eq!(a.workspaces[0].tabs[0].layout, None, "no document: no splits");
    assert_eq!(doc_get(&other).await.0, Value::Null, "label-only commands do not write the document");
    let rec = &a.terminals[&term1];
    assert_eq!((rec.labels["herdr.space"].as_str(), rec.labels["herdr.tab"].as_str(), rec.labels["herdr.seen"].as_str(), rec.keep), (ws.as_str(), t1.as_str(), "0", true));

    // A second tab, also tier 1.
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws})).await);
    let (t2, term2) = (r["tab_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    until(&b, "the second tab", |a, _| a.tab(&t2).map(|_| ())).await;

    // The first structural write creates the document, with both tabs.
    let r = val(&exec(&b, "pane.split", json!({"pane_id": p1, "direction": "right", "ratio": 0.3, "terminal": {}})).await);
    let (p3, term3) = (r["pane_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    let a = until(&b, "the split", |a, _| (a.document == DocKind::Understood && a.pane(&p3).is_some()).then(|| a.clone())).await;
    assert_eq!(outline(&a), [format!("{ws}/{t1}: {term1},{term3}"), format!("{ws}/{t2}: {term2}")]);
    assert!(a.pending.is_empty(), "the adoptions were folded into the write: {:?}", a.pending);
    let tab = &a.tab(&t1).unwrap().1;
    let hc_backend::arrange::SplitTree::Split { ratio, .. } = tab.layout.as_ref().unwrap().to_split_tree() else { panic!() };
    assert!((ratio - 0.3).abs() < 1e-9);
    let (v, _) = doc_get(&other).await;
    assert_eq!(v["spaces"][0]["id"], ws.as_str());
    assert_eq!(v["spaces"][0]["folder"], proj.as_str());
    upstream_agrees(&other, &a).await;

    // Renames.
    exec(&b, "workspace.rename", json!({"workspace_id": ws, "label": "Work"})).await;
    exec(&b, "tab.rename", json!({"tab_id": t2, "label": "logs"})).await;
    exec(&b, "pane.rename", json!({"pane_id": p3, "title": "right"})).await;
    let a = until(&b, "the renames", |a, _| {
        let ok = a.workspace(&ws)?.display_name == "Work" && a.tab(&t2)?.1.display_name == "logs" && a.pane(&p3)?.2.title.as_deref() == Some("right");
        ok.then(|| a.clone())
    })
    .await;
    upstream_agrees(&other, &a).await;

    // A second workspace, named (tier 2), then moves.
    let r = val(&exec(&b, "workspace.create", json!({"folder": proj, "label": "Other"})).await);
    let ws2 = r["workspace_id"].as_str().unwrap().to_owned();
    until(&b, "the named workspace", |a, _| (a.workspaces.len() == 2).then_some(())).await;
    exec(&b, "workspace.move", json!({"workspace_id": ws2, "before_workspace_id": ws})).await;
    until(&b, "the workspace order", |a, _| (a.workspaces[0].id == ws2).then_some(())).await;
    exec(&b, "tab.move", json!({"tab_id": t2, "before_tab_id": t1})).await;
    until(&b, "the tab order", |a, _| (a.workspace(&ws)?.tabs[0].id == t2).then_some(())).await;
    // Move the split pane into the other tab, beside its pane, downwards.
    let p2 = b.arrangement().pane_of(&term2).unwrap().2.id.clone();
    let r = val(&exec(&b, "pane.move", json!({"pane_id": p3, "destination": {"tab_id": t2, "beside_pane_id": p2, "direction": "down"}})).await);
    assert_eq!(r["pane_id"], p3.as_str());
    let a = until(&b, "the pane move", |a, _| (a.tab(&t2)?.1.panes.len() == 2).then(|| a.clone())).await;
    assert_eq!(a.terminals[&term3].labels["herdr.tab"], t2, "the labels follow the pane");
    // Swap and set a ratio.
    exec(&b, "pane.swap", json!({"pane_id": p2, "with_pane_id": p3})).await;
    until(&b, "the swap", |a, _| (a.tab(&t2)?.1.panes[0].id == p3).then_some(())).await;
    exec(&b, "layout.set_ratio", json!({"tab_id": t2, "path": [], "ratio": 0.75})).await;
    let a = until(&b, "the ratio", |a, _| {
        let hc_backend::arrange::SplitTree::Split { ratio, .. } = a.tab(&t2)?.1.layout.as_ref()?.to_split_tree() else { return None };
        ((ratio - 0.75).abs() < 1e-9).then(|| a.clone())
    })
    .await;
    upstream_agrees(&other, &a).await;

    // Close: a pane keeping its terminal, a tab ending them, a workspace.
    exec(&b, "pane.close", json!({"pane_id": p3, "terminal": "keep"})).await;
    let a = until(&b, "the closed pane", |a, _| (a.pane(&p3).is_none() && a.unplaced.contains(&term3)).then(|| a.clone())).await;
    assert_eq!(a.terminals[&term3].lifecycle, Lifecycle::Live);
    assert!(!a.terminals[&term3].labels.contains_key("herdr.space"));
    exec(&b, "tab.close", json!({"tab_id": t2, "terminals": "end"})).await;
    let a = until(&b, "the closed tab", |a, _| {
        (a.tab(&t2).is_none() && a.terminals.get(&term2).is_none_or(|t| t.lifecycle == Lifecycle::Finished)).then(|| a.clone())
    })
    .await;
    assert_eq!(outline(&a).len(), 2);
    exec(&b, "workspace.close", json!({"workspace_id": ws, "terminals": "end"})).await;
    let a = until(&b, "the closed workspace", |a, _| a.workspace(&ws).is_none().then(|| a.clone())).await;
    assert_eq!(a.workspaces.len(), 1);
    assert_eq!(a.terminals[&term1].lifecycle, Lifecycle::Finished);
    upstream_agrees(&other, &a).await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn labels_rebuild_the_arrangement_without_the_document() {
    let core = Core::start();
    let b = core.backend().await;
    let other = core.other().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "Named"})).await);
    let (ws, t1, p1) = (r["workspace_id"].as_str().unwrap().to_owned(), r["tab_id"].as_str().unwrap().to_owned(), r["pane_id"].as_str().unwrap().to_owned());
    let r = val(&exec(&b, "pane.split", json!({"pane_id": p1, "direction": "down", "terminal": {}})).await);
    let term2 = r["terminal_id"].as_str().unwrap().to_owned();
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws, "label": "two"})).await);
    let (t2, term3) = (r["tab_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    let before = until(&b, "the arrangement", |a, _| (a.workspace(&ws)?.tabs.len() == 2 && a.pane_of(&term2).is_some()).then(|| a.clone())).await;
    let term1 = before.pane(&p1).unwrap().2.content.terminal().unwrap().to_owned();

    // Someone deletes the document.
    let (_, version) = doc_get(&other).await;
    other.call_raw("doc.set", json!({"name": "herdr-app", "value": null, "version": version})).await.unwrap();
    let a = until(&b, "the label-only view", |a, _| (a.document == DocKind::Missing).then(|| a.clone())).await;
    assert_eq!(outline(&a), [format!("{ws}/{t1}: {term1},{term2}"), format!("{ws}/{t2}: {term3}")], "membership from labels");
    let w = a.workspace(&ws).unwrap();
    assert_eq!(w.name, None, "names are not in labels");
    assert!(w.tabs.iter().all(|t| t.layout.is_none()), "nor are splits");

    // The next structural command writes a document again.
    exec(&b, "tab.rename", json!({"tab_id": t2, "label": "again"})).await;
    let a = until(&b, "a new document", |a, _| (a.document == DocKind::Understood && a.tab(&t2)?.1.display_name == "again").then(|| a.clone())).await;
    assert_eq!(outline(&a), [format!("{ws}/{t1}: {term1},{term2}"), format!("{ws}/{t2}: {term3}")]);
    let (v, _) = doc_get(&other).await;
    assert_eq!(v["spaces"].as_array().unwrap().len(), 1);
    upstream_agrees(&other, &a).await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn terminals_started_outside_are_adopted_unplaced_or_children() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "W"})).await);
    let (ws, t1) = (r["workspace_id"].as_str().unwrap().to_owned(), r["tab_id"].as_str().unwrap().to_owned());
    let parent = r["terminal_id"].as_str().unwrap().to_owned();

    let label = format!("herdr.space={ws}");
    let out = core.hc(&["run", "--bg", "--label", &label, "sleep", "300"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let tab_label = format!("herdr.tab={t1}");
    let out = core.hc(&["run", "--bg", "--label", &label, "--label", &tab_label, "sleep", "300"]);
    assert!(out.status.success());
    let out = core.hc(&["run", "--bg", "sleep", "300"]);
    assert!(out.status.success());
    let other = core.other().await;
    let child = other.call_raw("terminal.run", json!({"argv": ["sleep", "300"], "parent": parent})).await.unwrap();
    let child = child["address"].as_str().unwrap().to_owned();

    let a = until(&b, "adoption", |a, _| (a.terminals.len() == 5 && a.children_of.contains_key(&parent)).then(|| a.clone())).await;
    let addrs: Vec<String> = a.terminals.keys().cloned().collect();
    let new_tab = a.pending.adoptions.iter().find(|x| x.new_tab).expect("a new tab for the label without a tab");
    assert_eq!(new_tab.workspace, ws);
    let into_t1 = a.pending.adoptions.iter().find(|x| x.tab == t1).expect("adopted into t1");
    assert_eq!(a.tab(&t1).unwrap().1.panes.len(), 2, "split into the labeled tab");
    assert_eq!(a.pane_of(&into_t1.terminal).unwrap().0.id, ws);
    assert_eq!(a.unplaced.len(), 1, "the unlabeled one: {:?} of {addrs:?}", a.unplaced);
    assert_eq!(a.children_of[&parent], [child.clone()]);
    assert_eq!(a.terminals[&child].parent.as_deref(), Some(parent.as_str()));
    // Not written by itself.
    let (v, _) = doc_get(&other).await;
    assert_eq!(v["spaces"][0]["tabs"].as_array().unwrap().len(), 1);
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn a_second_writer_between_read_and_write() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "A"})).await);
    let ws = r["workspace_id"].as_str().unwrap().to_owned();
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "B"})).await);
    let ws_b = r["workspace_id"].as_str().unwrap().to_owned();
    until(&b, "two workspaces", |a, _| (a.workspaces.len() == 2).then_some(())).await;

    // The other writer adds unknown fields (everywhere) on our first attempt.
    let socket = core.socket.clone();
    b.set_write_hook(Some(Arc::new(move |attempt| {
        let socket = socket.clone();
        Box::pin(async move {
            if attempt > 0 {
                return;
            }
            let c = connect_unix(&socket).await.unwrap();
            let (mut v, version) = doc_get(&c).await;
            v["x_other"] = json!({"from": "another herdr-app"});
            v["spaces"][0]["x_space"] = json!(1);
            v["spaces"][0]["tabs"][0]["x_tab"] = json!(2);
            v["spaces"][0]["tabs"][0]["root"]["x_node"] = json!(3);
            v["spaces"][0]["tabs"][0]["root"]["children"][0]["x_block"] = json!(4);
            v["spaces"][0]["tabs"][0]["root"]["children"][0]["content"]["x_content"] = json!(5);
            c.call_raw("doc.set", json!({"name": "herdr-app", "value": v, "version": version})).await.unwrap();
        })
    })));
    exec(&b, "workspace.rename", json!({"workspace_id": ws, "label": "A2"})).await;
    let other = core.other().await;
    let (v, _) = doc_get(&other).await;
    assert_eq!(v["x_other"]["from"], "another herdr-app", "{v}");
    let s0 = &v["spaces"][0];
    assert_eq!((s0["name"].clone(), s0["x_space"].clone()), (json!("A2"), json!(1)));
    assert_eq!(s0["tabs"][0]["x_tab"], 2);
    assert_eq!(s0["tabs"][0]["root"]["x_node"], 3);
    assert_eq!(s0["tabs"][0]["root"]["children"][0]["x_block"], 4);
    assert_eq!(s0["tabs"][0]["root"]["children"][0]["content"]["x_content"], 5);

    // The other writer closes workspace B: its terminal is still labeled B,
    // so the reconcile brings B back (unnamed) and the rename applies, as
    // herdr-app's own reconcile would.
    let socket = core.socket.clone();
    let target = ws_b.clone();
    b.set_write_hook(Some(Arc::new(move |attempt| {
        let (socket, target) = (socket.clone(), target.clone());
        Box::pin(async move {
            if attempt > 0 {
                return;
            }
            let c = connect_unix(&socket).await.unwrap();
            let (mut v, version) = doc_get(&c).await;
            v["spaces"].as_array_mut().unwrap().retain(|s| s["id"] != target.as_str());
            c.call_raw("doc.set", json!({"name": "herdr-app", "value": v, "version": version})).await.unwrap();
        })
    })));
    exec(&b, "workspace.rename", json!({"workspace_id": ws_b, "label": "B2"})).await;
    until(&b, "B back, renamed", |a, _| (a.workspace(&ws_b)?.display_name == "B2").then_some(())).await;

    // The other writer takes the terminal out of the pane we are renaming
    // (herdr-app's "park": labels cleared, pane removed): no longer applicable.
    let a = b.arrangement();
    let pane = &a.workspace(&ws_b).unwrap().tabs[0].panes[0];
    let (pane_b, term_b) = (pane.id.clone(), pane.content.terminal().unwrap().to_owned());
    let socket = core.socket.clone();
    let target = pane_b.clone();
    b.set_write_hook(Some(Arc::new(move |attempt| {
        let (socket, target, term_b) = (socket.clone(), target.clone(), term_b.clone());
        Box::pin(async move {
            if attempt > 0 {
                return;
            }
            let c = connect_unix(&socket).await.unwrap();
            c.call_raw("terminal.label", json!({"terminal": term_b, "labels": {"herdr.space": "", "herdr.tab": ""}})).await.unwrap();
            let (mut v, version) = doc_get(&c).await;
            for s in v["spaces"].as_array_mut().unwrap() {
                for t in s["tabs"].as_array_mut().unwrap() {
                    t["root"]["children"].as_array_mut().unwrap().retain(|n| n["id"] != target.as_str());
                }
            }
            c.call_raw("doc.set", json!({"name": "herdr-app", "value": v, "version": version})).await.unwrap();
        })
    })));
    let e = exec_err(&b, "pane.rename", json!({"pane_id": pane_b, "title": "x"})).await;
    assert_eq!(e.code, ApiErrorCode::LayoutConflict, "{e:?}");

    // A writer that always gets in first: two conflicts, then layout_conflict.
    let socket = core.socket.clone();
    b.set_write_hook(Some(Arc::new(move |_| {
        let socket = socket.clone();
        Box::pin(async move {
            let c = connect_unix(&socket).await.unwrap();
            let (v, version) = doc_get(&c).await;
            c.call_raw("doc.set", json!({"name": "herdr-app", "value": v, "version": version})).await.unwrap();
        })
    })));
    let e = exec_err(&b, "workspace.rename", json!({"workspace_id": ws, "label": "A3"})).await;
    assert_eq!(e.code, ApiErrorCode::LayoutConflict, "{e:?}");
    b.set_write_hook(None);
    b.shutdown().await;
}

/// A write hook playing herdr-app's `adopt` (window.rs), on the first attempt
/// only: place every live labeled terminal the document does not show, under
/// the label's space and tab ids (made if unknown), with a pane id of its own
/// (`pfeed<address>`).
fn peer_adopts(socket: PathBuf) -> hc_backend::backend::WriteHook {
    Arc::new(move |attempt| {
        let socket = socket.clone();
        Box::pin(async move {
            if attempt > 0 {
                return;
            }
            let c = connect_unix(&socket).await.unwrap();
            let (mut v, version) = doc_get(&c).await;
            let list = c.call_raw("terminal.list", json!({"all": true})).await.unwrap();
            let text = v.to_string();
            for t in list["terminals"].as_array().unwrap() {
                let (addr, labels) = (t["address"].as_str().unwrap(), &t["labels"]);
                let Some(space) = labels["herdr.space"].as_str().filter(|s| !s.is_empty()) else { continue };
                if t["state"] != "live" || text.contains(&format!("\"terminal\":\"{addr}\"")) {
                    continue;
                }
                let tab = labels["herdr.tab"].as_str().unwrap();
                let block = json!({"id": format!("pfeed{addr}"), "type": "block", "content": {"terminal": addr}});
                let spaces = v["spaces"].as_array_mut().unwrap();
                match spaces.iter_mut().find(|s| s["id"] == space) {
                    None => spaces.push(json!({"id": space, "name": "", "folder": "/", "tabs": [
                        {"id": tab, "name": "", "root": {"id": tab, "type": "row", "children": [block]}}]})),
                    Some(s) => match s["tabs"].as_array_mut().unwrap().iter_mut().find(|t| t["id"] == tab) {
                        Some(t) => t["root"]["children"].as_array_mut().unwrap().push(block),
                        None => s["tabs"].as_array_mut().unwrap().push(json!(
                            {"id": tab, "name": "", "root": {"id": tab, "type": "row", "children": [block]}})),
                    },
                }
            }
            c.call_raw("doc.set", json!({"name": "herdr-app", "value": v, "version": version})).await.unwrap();
        })
    })
}

/// Panes (id, terminal) of the document, in order.
fn doc_blocks(v: &Value) -> Vec<(String, String)> {
    fn walk(n: &Value, out: &mut Vec<(String, String)>) {
        if n["type"] == "block" {
            if let Some(t) = n["content"]["terminal"].as_str() {
                out.push((n["id"].as_str().unwrap_or("").to_owned(), t.to_owned()));
            }
        }
        for c in n["children"].as_array().into_iter().flatten() {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for s in v["spaces"].as_array().into_iter().flatten() {
        for t in s["tabs"].as_array().into_iter().flatten() {
            walk(&t["root"], &mut out);
        }
    }
    out
}

/// A pane id in herdr-app's form (`Model::fresh_id`: `p` + 32 hex).
fn herdr_pane_id(id: &str) -> bool {
    id.len() == 33 && id.starts_with('p') && id[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// herdr-app adopts a terminal from its labels as soon as it sees it; when its
/// write lands between a command's `terminal.run` and the command's own write,
/// the command's re-read finds the terminal already placed. The terminal must
/// end up in exactly one pane, where the command puts it, under the pane id
/// the other client gave it (the command's result), and the document must stay
/// understood (no second space or tab under the same id).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn a_peer_adopting_the_new_terminal_first() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "A"})).await);
    let ws = r["workspace_id"].as_str().unwrap().to_owned();
    let pane_a = r["pane_id"].as_str().unwrap().to_owned();
    b.set_write_hook(Some(peer_adopts(core.socket.clone())));
    let once = |a: &Arrangement| {
        let mut all: Vec<String> = a.workspaces.iter().flat_map(|w| w.tabs.iter()).flat_map(|t| t.panes.iter()).filter_map(|p| p.content.terminal().map(str::to_owned)).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n, "a terminal in two panes: {:#?}", a.workspaces);
    };
    let ids = |r: &Value| (r["pane_id"].as_str().unwrap_or("").to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    // A named workspace: the peer made the space first, unnamed.
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "B"})).await);
    let ws_b = r["workspace_id"].as_str().unwrap().to_owned();
    let (pane_b, term_b) = ids(&r);
    // A named tab and a split: the peer put the terminal there first.
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws, "label": "T2"})).await);
    let tab2 = r["tab_id"].as_str().unwrap().to_owned();
    let (pane_t2, term_t2) = ids(&r);
    let r = val(&exec(&b, "pane.split", json!({"pane_id": pane_a, "direction": "down", "terminal": {}})).await);
    let (split_pane, split_term) = ids(&r);
    // Unnamed creates with a document: written in the command too, the same way.
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir})).await);
    let ws_c = r["workspace_id"].as_str().unwrap().to_owned();
    let (pane_c, term_c) = ids(&r);
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws})).await);
    let tab3 = r["tab_id"].as_str().unwrap().to_owned();
    let (pane_t3, term_t3) = ids(&r);
    let r = val(&exec(&b, "terminal.create", json!({"placement": {"workspace_id": ws, "tab_id": tab3}})).await);
    let term_p = r["terminal_id"].as_str().unwrap().to_owned();
    b.set_write_hook(None);
    let other = core.other().await;
    let (v, _) = doc_get(&other).await;
    let blocks = doc_blocks(&v);
    let made = [(&pane_b, &term_b), (&pane_t2, &term_t2), (&split_pane, &split_term), (&pane_c, &term_c), (&pane_t3, &term_t3)];
    for (pane, term) in made {
        assert_eq!(*pane, format!("pfeed{term}"), "the result names the pane the peer made: {v}");
        assert_eq!(blocks.iter().filter(|(_, t)| t == term).collect::<Vec<_>>(), [&(pane.clone(), term.clone())], "once, under that id: {v}");
    }
    assert_eq!(blocks.iter().filter(|(_, t)| *t == term_p).map(|(p, _)| p.clone()).collect::<Vec<_>>(), [format!("pfeed{term_p}")], "{v}");
    let space_ids: Vec<&str> = v["spaces"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(space_ids.iter().filter(|s| **s == ws_b).count(), 1, "{v}");
    assert_eq!(space_ids.iter().filter(|s| **s == ws_c).count(), 1, "{v}");
    let a = until(&b, "B named, T2, the split", |a, _| {
        let named = a.workspace(&ws_b)?.display_name == "B";
        let t2 = a.workspace(&ws)?.tabs.iter().any(|t| t.id == tab2 && t.name.as_deref() == Some("T2"));
        let split = a.workspace(&ws)?.tabs[0].panes.iter().any(|p| p.id == split_pane);
        (named && t2 && split).then(|| a.clone())
    })
    .await;
    once(&a);
    for (pane, term) in made {
        assert_eq!(a.pane(pane).map(|x| x.2.content.terminal()), Some(Some(term.as_str())), "{pane}");
    }
    assert_eq!(a.pane_of(&term_p).unwrap().1.id, tab3);
    assert_eq!(b.capabilities(), hc_backend::commands::capabilities(&DocKind::Understood), "the document stays understood");
    upstream_agrees(&other, &a).await;
    b.shutdown().await;
}

/// Creates that add a terminal by labels write the document in the same
/// command whenever a document exists and is understood: the
/// version goes up by one and the result's pane id is the one in the
/// document. Without a document, or with one not understood: labels only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn unnamed_creates_write_the_document_when_there_is_one() {
    let core = Core::start();
    let b = core.backend().await;
    let other = core.other().await;
    let dir = mkdir(&core.home().join("w"));
    let pane_term = |r: &Value| (r["pane_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());

    // No document: labels only, none created; synthesized pane ids.
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir})).await);
    let ws0 = r["workspace_id"].as_str().unwrap().to_owned();
    let (p0, t0) = pane_term(&r);
    assert_eq!(p0, format!("p-{t0}"));
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws0})).await);
    let (p1, t1) = pane_term(&r);
    assert_eq!(p1, format!("p-{t1}"));
    let r = val(&exec(&b, "terminal.create", json!({"placement": {"workspace_id": ws0}})).await);
    let t2 = r["terminal_id"].as_str().unwrap().to_owned();
    assert_eq!(doc_get(&other).await, (Value::Null, 0), "no document created");
    until(&b, "the label-only view", |a, _| (a.pane(&p0).is_some() && a.pane(&p1).is_some() && a.pane_of(&t2).is_some()).then_some(())).await;

    // A document (written by a named create: it records the adoptions too).
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "Named"})).await);
    let ws_n = r["workspace_id"].as_str().unwrap().to_owned();
    let (_, v0) = doc_get(&other).await;

    // workspace.create unnamed: one write; the result's pane is in it.
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir})).await);
    let (ws, tab) = (r["workspace_id"].as_str().unwrap().to_owned(), r["tab_id"].as_str().unwrap().to_owned());
    let (p, t) = pane_term(&r);
    let (v, v1) = doc_get(&other).await;
    assert_eq!(v1, v0 + 1, "one write");
    assert!(herdr_pane_id(&p), "herdr-app's id form: {p}");
    assert!(doc_blocks(&v).contains(&(p.clone(), t.clone())), "{p} in {v}");
    let s = v["spaces"].as_array().unwrap().iter().find(|s| s["id"] == ws.as_str()).unwrap();
    assert_eq!((s["name"].clone(), s["folder"].clone(), s["tabs"][0]["id"].clone()), (json!(""), json!(dir), json!(tab)));
    let a = b.arrangement();
    assert_eq!(a.pane(&p).map(|x| (x.0.id.clone(), x.1.id.clone())), Some((ws.clone(), tab.clone())), "the view right after the command");
    let rec = &a.terminals[&t];
    assert_eq!((rec.labels["herdr.space"].as_str(), rec.labels["herdr.tab"].as_str(), rec.keep), (ws.as_str(), tab.as_str(), true), "labels too");

    // tab.create unnamed: one write; at the end of the workspace.
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws_n})).await);
    let tab2 = r["tab_id"].as_str().unwrap().to_owned();
    let (p2, t2b) = pane_term(&r);
    let (v, v2) = doc_get(&other).await;
    assert_eq!(v2, v1 + 1, "one write");
    assert!(herdr_pane_id(&p2), "{p2}");
    assert!(doc_blocks(&v).contains(&(p2.clone(), t2b.clone())), "{p2} in {v}");
    let s = v["spaces"].as_array().unwrap().iter().find(|s| s["id"] == ws_n.as_str()).unwrap();
    assert_eq!(s["tabs"].as_array().unwrap().last().unwrap()["id"], tab2.as_str());

    // terminal.create placed in a tab: one write, split right of its last pane.
    let r = val(&exec(&b, "terminal.create", json!({"placement": {"workspace_id": ws_n, "tab_id": tab2}})).await);
    let t3 = r["terminal_id"].as_str().unwrap().to_owned();
    let (v, v3) = doc_get(&other).await;
    assert_eq!(v3, v2 + 1, "one write");
    let p3 = doc_blocks(&v).into_iter().find(|(_, x)| *x == t3).expect("in the document").0;
    assert!(herdr_pane_id(&p3), "{p3}");
    let a = b.arrangement();
    assert_eq!(a.tab(&tab2).unwrap().1.panes.iter().map(|p| p.id.clone()).collect::<Vec<_>>(), [p2.clone(), p3.clone()]);
    // Unplaced: no write.
    exec(&b, "terminal.create", json!({"folder": dir})).await;
    assert_eq!(doc_get(&other).await.1, v3, "an unplaced terminal does not touch the document");
    upstream_agrees(&other, &a).await;

    // Not understood: labels only, never written.
    let (mut v, version) = doc_get(&other).await;
    v["spaces"][0]["tabs"][0]["root"]["type"] = json!("hexgrid");
    other.call_raw("doc.set", json!({"name": "herdr-app", "value": v.clone(), "version": version})).await.unwrap();
    until(&b, "not understood", |a, _| matches!(a.document, DocKind::NotUnderstood(_)).then_some(())).await;
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir})).await);
    let ws_x = r["workspace_id"].as_str().unwrap().to_owned();
    let (px, tx) = pane_term(&r);
    assert_eq!(px, format!("p-{tx}"));
    let r = val(&exec(&b, "tab.create", json!({"workspace_id": ws_x})).await);
    let (py, ty) = pane_term(&r);
    assert_eq!(py, format!("p-{ty}"));
    exec(&b, "terminal.create", json!({"placement": {"workspace_id": ws_x}})).await;
    assert_eq!(doc_get(&other).await, (v, version + 1), "never written");
    until(&b, "the labelled workspace", |a, _| (a.pane(&px).is_some() && a.pane(&py).is_some()).then_some(())).await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn a_document_not_understood_is_never_written() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "W"})).await);
    let (ws, t1) = (r["workspace_id"].as_str().unwrap().to_owned(), r["tab_id"].as_str().unwrap().to_owned());
    let term1 = r["terminal_id"].as_str().unwrap().to_owned();
    let other = core.other().await;
    let (mut v, version) = doc_get(&other).await;
    v["spaces"][0]["tabs"][0]["root"]["type"] = json!("hexgrid");
    other.call_raw("doc.set", json!({"name": "herdr-app", "value": v.clone(), "version": version})).await.unwrap();
    let a = until(&b, "not understood", |a, _| matches!(a.document, DocKind::NotUnderstood(_)).then(|| a.clone())).await;
    assert_eq!(outline(&a), [format!("{ws}/{t1}: {term1}")], "the view falls back to labels");
    assert!(!b.capabilities().iter().any(|c| c == "workspace.rename"));
    assert!(b.capabilities().iter().any(|c| c == "terminal.create"));

    for (kind, input) in [
        ("workspace.rename", json!({"workspace_id": ws, "label": "x"})),
        ("tab.close", json!({"tab_id": t1, "terminals": "end"})),
        ("pane.split", json!({"pane_id": a.pane_of(&term1).unwrap().2.id, "direction": "right", "terminal": {}})),
        ("workspace.create", json!({"folder": dir, "label": "named needs the document"})),
    ] {
        let e = exec_err(&b, kind, input).await;
        assert_eq!(e.code, ApiErrorCode::CommandNotSupported, "{kind}: {e:?}");
    }
    // Tier 1 still works: a terminal into the workspace, by labels.
    let r = val(&exec(&b, "terminal.create", json!({"placement": {"workspace_id": ws, "tab_id": t1}})).await);
    let term2 = r["terminal_id"].as_str().unwrap().to_owned();
    until(&b, "the labeled terminal", |a, _| (a.pane_of(&term2)?.1.id == t1).then_some(())).await;
    exec(&b, "terminal.end", json!({"terminal_id": term2})).await;
    until(&b, "it ended", |a, _| (a.terminals.get(&term2)?.lifecycle == Lifecycle::Finished).then_some(())).await;
    exec(&b, "terminal.unplace", json!({"terminal_id": term1})).await;
    until(&b, "unplaced", |a, _| a.unplaced.contains(&term1).then_some(())).await;
    let (after, v2) = doc_get(&other).await;
    assert_eq!((after, v2), (v, version + 1), "never written");
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn terminal_lifecycle() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "W"})).await);
    let (p1, t1) = (r["pane_id"].as_str().unwrap().to_owned(), r["tab_id"].as_str().unwrap().to_owned());

    // A program that ends on its own: its pane leaves the view.
    let r = val(&exec(&b, "pane.split", json!({"pane_id": p1, "direction": "right", "terminal": {"argv": ["sh", "-c", "sleep 1"]}})).await);
    let (short_pane, short) = (r["pane_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    until(&b, "the split", |a, _| a.pane(&short_pane).map(|_| ())).await;
    let a = until(&b, "the finished pane dropped", |a, _| a.pane(&short_pane).is_none().then(|| a.clone())).await;
    assert_eq!(a.pending.stale_panes.iter().map(|s| s.pane.as_str()).collect::<Vec<_>>(), [short_pane.as_str()]);
    assert_eq!(a.terminals[&short].lifecycle, Lifecycle::Finished);
    assert!(a.unplaced.contains(&short));

    // terminal.end, then terminal.remove.
    let r = val(&exec(&b, "pane.split", json!({"pane_id": p1, "direction": "down", "terminal": {}})).await);
    let (p3, t3) = (r["pane_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    until(&b, "the second split", |a, _| a.pane(&p3).map(|_| ())).await;
    exec(&b, "terminal.end", json!({"terminal_id": t3})).await;
    until(&b, "ended", |a, _| (a.pane(&p3).is_none() && a.terminals.get(&t3)?.lifecycle == Lifecycle::Finished).then_some(())).await;
    exec(&b, "terminal.remove", json!({"terminal_id": t3})).await;
    exec(&b, "terminal.remove", json!({"terminal_id": short})).await;
    until(&b, "removed", |a, _| (!a.terminals.contains_key(&t3) && !a.terminals.contains_key(&short)).then_some(())).await;
    let e = exec_err(&b, "terminal.remove", json!({"terminal_id": r["terminal_id"].as_str().unwrap()})).await;
    assert!(e.code.as_str() == "not_found", "{e:?}");

    // terminal.create unplaced, then pane.split with it; terminal.unplace.
    let r = val(&exec(&b, "terminal.create", json!({"folder": dir})).await);
    let loose = r["terminal_id"].as_str().unwrap().to_owned();
    until(&b, "unplaced", |a, _| a.unplaced.contains(&loose).then_some(())).await;
    let r = val(&exec(&b, "pane.split", json!({"pane_id": p1, "direction": "right", "terminal": {"terminal_id": loose}})).await);
    let p4 = r["pane_id"].as_str().unwrap().to_owned();
    let a = until(&b, "placed", |a, _| (a.pane(&p4)?.2.content.terminal() == Some(loose.as_str())).then(|| a.clone())).await;
    assert_eq!(a.terminals[&loose].labels["herdr.tab"], t1);
    assert!(a.terminals[&loose].keep);
    let e = exec_err(&b, "pane.split", json!({"pane_id": p1, "direction": "right", "terminal": {"terminal_id": loose}})).await;
    assert_eq!(e.code.as_str(), "invalid_input", "already in a pane");
    exec(&b, "terminal.unplace", json!({"terminal_id": loose})).await;
    let a = until(&b, "unplaced again", |a, _| (a.pane(&p4).is_none() && a.unplaced.contains(&loose)).then(|| a.clone())).await;
    assert_eq!(a.terminals[&loose].lifecycle, Lifecycle::Live);
    assert!(!a.terminals[&loose].keep);
    b.shutdown().await;
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn worktrees() {
    let core = Core::start();
    let b = core.backend().await;
    let repo = core.home().join("repo");
    mkdir(&repo);
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "x\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let repo_s = repo.to_string_lossy().into_owned();

    let r = val(&exec(&b, "workspace.create", json!({"folder": repo_s})).await);
    let ws = r["workspace_id"].as_str().unwrap().to_owned();
    let info = until(&b, "repo info", |a, _| a.workspace(&ws)?.repo.clone()).await;
    assert_eq!((info.repo_name.as_str(), info.branch.as_deref(), info.is_linked_worktree), ("repo", Some("main"), false));
    assert_eq!(info.checkout_path, repo_s);

    let list = b.worktree_list(&ws).await.unwrap();
    assert_eq!(list.worktrees.len(), 1);
    assert_eq!(list.worktrees[0].workspace_id.as_ref().map(|w| w.as_str()), Some(ws.as_str()));

    let r = val(&exec(&b, "worktree.create", json!({"workspace_id": ws, "branch": "feat/one"})).await);
    let ws2 = r["workspace_id"].as_str().unwrap().to_owned();
    let path = core.root.join("home/wt/repo/feat-one").to_string_lossy().into_owned();
    let info = until(&b, "the worktree workspace", |a, _| a.workspace(&ws2)?.repo.clone()).await;
    assert_eq!((info.branch.as_deref(), info.is_linked_worktree, info.checkout_path.as_str(), info.repo_key.as_str()), (Some("feat/one"), true, path.as_str(), repo_s.as_str()));
    assert_eq!(b.arrangement().workspace(&ws2).unwrap().display_name, "feat-one");
    let list = b.worktree_list(&ws).await.unwrap();
    assert_eq!(list.worktrees.len(), 2);
    assert_eq!(list.worktrees[1].workspace_id.as_ref().map(|w| w.as_str()), Some(ws2.as_str()));
    let r = val(&exec(&b, "worktree.open", json!({"workspace_id": ws, "branch": "feat/one"})).await);
    assert_eq!((r["workspace_id"].as_str(), r["already_open"].as_bool()), (Some(ws2.as_str()), Some(true)));

    // Remove a clean one.
    exec(&b, "worktree.remove", json!({"workspace_id": ws2, "force": false})).await;
    until(&b, "the workspace closed", |a, _| a.workspace(&ws2).is_none().then_some(())).await;
    assert!(!Path::new(&path).exists());
    assert_eq!(b.worktree_list(&ws).await.unwrap().worktrees.len(), 1);

    // A dirty one: refused without force, removed with it.
    let r = val(&exec(&b, "worktree.create", json!({"workspace_id": ws, "branch": "dirty"})).await);
    let ws3 = r["workspace_id"].as_str().unwrap().to_owned();
    let path3 = core.root.join("home/wt/repo/dirty");
    until(&b, "the dirty workspace", |a, _| a.workspace(&ws3)?.repo.clone()).await;
    std::fs::write(path3.join("README"), "changed\n").unwrap();
    let e = exec_err(&b, "worktree.remove", json!({"workspace_id": ws3, "force": false})).await;
    assert_eq!(e.code, ApiErrorCode::WorktreeDirty, "{e:?}");
    assert!(b.arrangement().workspace(&ws3).is_some(), "nothing closed");
    exec(&b, "worktree.remove", json!({"workspace_id": ws3, "force": true})).await;
    until(&b, "closed", |a, _| a.workspace(&ws3).is_none().then_some(())).await;
    assert!(!path3.exists());
    // The main checkout is not a worktree.
    let e = exec_err(&b, "worktree.remove", json!({"workspace_id": ws, "force": true})).await;
    assert_eq!(e.code, ApiErrorCode::CommandNotSupported);
    // worktree.open of an existing checkout without a workspace makes one.
    git(&repo, &["worktree", "add", "-q", "-b", "side", &core.root.join("home/side").to_string_lossy()]);
    let r = val(&exec(&b, "worktree.open", json!({"workspace_id": ws, "branch": "side"})).await);
    assert_eq!(r["already_open"], false);
    b.shutdown().await;
}

/// Feeds the stream into a VT parser until `f` holds for the screen.
async fn read_until(att: &mut Attachment, vt: &mut vt100::Parser, what: &str, mut f: impl FnMut(&vt100::Screen) -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !f(vt.screen()) {
        let item = tokio::time::timeout_at(deadline, att.next()).await.unwrap_or_else(|_| panic!("timed out waiting for {what}; screen:\n{}", vt.screen().contents()));
        match item {
            Some(AttachItem::FirstPaint(b)) | Some(AttachItem::Bytes(b)) => vt.process(&b),
            Some(AttachItem::Resized { cols, rows }) => vt.set_size(rows, cols),
            Some(AttachItem::Closed(r)) => panic!("closed ({r:?}) waiting for {what}; screen:\n{}", vt.screen().contents()),
            None => panic!("stream over waiting for {what}"),
        }
    }
}

async fn wait_size(b: &Backend, address: &str, cols: u16, rows: u16) {
    until(b, &format!("{address} at {cols}x{rows}"), |a, _| {
        let t = a.terminals.get(address)?;
        (t.cols == cols && t.rows == rows).then_some(())
    })
    .await;
}

fn opts(cols: u16, rows: u16) -> AttachOptions {
    AttachOptions::new(cols, rows)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn attach_shell_output_and_sizes() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = core.home().join("files");
    mkdir(&dir);
    for f in ["alpha.txt", "beta.txt"] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let r = val(&exec(&b, "terminal.create", json!({"folder": dir.to_string_lossy(), "argv": ["sh"]})).await);
    let t = r["terminal_id"].as_str().unwrap().to_owned();
    let mut att = b.attach(&t, opts(100, 30)).await.unwrap();
    let mut vt = vt100::Parser::new(30, 100, 0);
    match att.next().await {
        Some(AttachItem::FirstPaint(p)) => vt.process(&p),
        other => panic!("first item {other:?}"),
    }
    wait_size(&b, &t, 100, 30).await;

    att.text("ls\r").unwrap();
    read_until(&mut att, &mut vt, "ls output", |s| s.contents().contains("alpha.txt") && s.contents().contains("beta.txt")).await;
    att.text("cat\r").unwrap();
    att.text("hello-from-cat\r").unwrap();
    read_until(&mut att, &mut vt, "cat echo", |s| s.contents().matches("hello-from-cat").count() >= 2).await;
    att.keys(&[Key::ctrl('d')]).await.unwrap();

    // Resize: the program sees it.
    att.resize(90, 20).unwrap();
    vt.set_size(20, 90);
    wait_size(&b, &t, 90, 20).await;
    att.text("stty size\r").unwrap();
    read_until(&mut att, &mut vt, "stty size", |s| s.contents().contains("20 90")).await;

    // A second viewer: the last active one sets the size.
    let mut second = b.attach(&t, opts(120, 40)).await.unwrap();
    wait_size(&b, &t, 120, 40).await;
    att.text(" ").unwrap();
    wait_size(&b, &t, 90, 20).await;
    second.focus(true).unwrap();
    wait_size(&b, &t, 120, 40).await;
    second.resize(110, 35).unwrap();
    wait_size(&b, &t, 110, 35).await;
    att.focus(true).unwrap();
    wait_size(&b, &t, 90, 20).await;
    second.close();
    match tokio::time::timeout(WAIT, async { loop { if let Some(AttachItem::Closed(r)) = second.next().await { break r; } } }).await {
        Ok(r) => assert!(matches!(r, CloseReason::Core { .. }), "{r:?}"),
        Err(_) => panic!("no CLOSE after detach"),
    }

    // An observer can neither type nor resize.
    let mut obs = b.attach(&t, AttachOptions { observe: true, ..AttachOptions::new(50, 10) }).await.unwrap();
    assert!(obs.text("x").is_err() && obs.resize(10, 10).is_err() && obs.focus(true).is_err());
    obs.send_unchecked(hc_client::wire::RESIZE, &[10, 0, 10, 0]).unwrap();
    obs.send_unchecked(hc_client::wire::DATA, b"echo observer-typed\r").unwrap();
    let mut ovt = vt100::Parser::new(20, 90, 0);
    att.text("echo viewer-typed\r").unwrap();
    read_until(&mut att, &mut vt, "the viewer's echo", |s| s.contents().matches("viewer-typed").count() >= 2).await;
    read_until(&mut obs, &mut ovt, "the observer sees it", |s| s.contents().contains("viewer-typed")).await;
    assert!(!vt.screen().contents().contains("observer-typed"), "observer input ignored:\n{}", vt.screen().contents());
    let a = b.arrangement();
    assert_eq!((a.terminals[&t].cols, a.terminals[&t].rows), (90, 20), "observer resize ignored");
    obs.close();
    att.close();
    b.shutdown().await;
}

/// vim with a status line: the file name is part of every redraw. (Its
/// startup message `"note.txt" [New]` is not: a resize after vim showed it
/// redraws the screen without it, so it is no proof that the stream works.)
fn vim(path: &str) -> Value {
    json!(["vim", "-u", "NONE", "-N", "-n", "-c", "set laststatus=2", path])
}

/// The row of the screen, trimmed.
fn row(s: &vt100::Screen, n: u16) -> String {
    s.rows(0, s.size().1).nth(n as usize).unwrap_or_default().trim_end().to_owned()
}

/// Regression: a viewer that attaches after the program painted, at another
/// size, gets the program's redraw for its size (first paint plus whatever
/// follows), and an observer sees the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn attach_after_the_program_painted_at_another_size() {
    let core = Core::start();
    let b = core.backend().await;
    let path = core.home().join("note.txt").to_string_lossy().into_owned();
    let r = val(&exec(&b, "terminal.create", json!({"folder": core.home().to_string_lossy(), "argv": vim(&path)})).await);
    let t = r["terminal_id"].as_str().unwrap().to_owned();
    // An observer does not resize: wait until vim drew at the headless size.
    let (hc, hr) = until(&b, "the record", |a, _| a.terminals.get(&t).map(|x| (x.cols, x.rows))).await;
    assert!((hc, hr) != (80, 24), "the terminal starts at the headless size, not 80x24");
    let mut obs = b.attach(&t, AttachOptions { observe: true, ..AttachOptions::new(hc, hr) }).await.unwrap();
    let mut ovt = vt100::Parser::new(hr, hc, 0);
    read_until(&mut obs, &mut ovt, "vim at the headless size", |s| row(s, hr - 2).starts_with("note.txt")).await;
    // Now a typing viewer at 80x24: the core resizes, vim redraws for it.
    let mut att = b.attach(&t, opts(80, 24)).await.unwrap();
    let mut vt = vt100::Parser::new(24, 80, 0);
    read_until(&mut att, &mut vt, "vim's redraw at 80x24", |s| row(s, 22).starts_with("note.txt") && row(s, 1) == "~").await;
    read_until(&mut obs, &mut ovt, "the observer sees the redraw", |s| s.size() == (24, 80) && row(s, 22).starts_with("note.txt")).await;
    b.shutdown().await;
}

/// Display facts answer the program's color query (the core answers it from
/// the active viewer's facts); automatic replies reach the program as
/// AUTOMATIC_INPUT and do not take the size; `resumed` does not either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn attach_display_facts_automatic_input_and_resumed() {
    let core = Core::start();
    let b = core.backend().await;
    let folder = core.home().to_string_lossy().into_owned();
    // OSC 11 is answered by the core: "ESC ] 11 ; rgb:RRRR/GGGG/BBBB ESC \" (25 bytes).
    let osc = "read go; stty raw -echo; printf '\\033]11;?\\033\\\\'; \
               r=$(dd bs=1 count=25 2>/dev/null | tr -d '\\033'); stty sane; printf '\\nbg:%s\\n' \"$r\"; sleep 600";
    let r = val(&exec(&b, "terminal.create", json!({"folder": folder, "argv": ["sh", "-c", osc]})).await);
    let t = r["terminal_id"].as_str().unwrap().to_owned();
    let mut att = b.attach(&t, opts(80, 24)).await.unwrap();
    assert!(att.automatic_input, "hc 0.1.21 confirms automatic_input");
    let mut vt = vt100::Parser::new(24, 80, 0);
    att.facts(&hc_backend::Display { bg: Some("#102030".into()), ..Default::default() }).unwrap();
    att.text("go\r").unwrap();
    read_until(&mut att, &mut vt, "the color reply", |s| s.contents().contains("bg:]11;rgb:1010/2020/3030")).await;
    att.close();

    // XTGETTCAP is passed to viewers; the reply goes back as automatic input.
    let reply: &[u8] = b"\x1bP1+r544e=7961\x1b\\";
    let ask = format!(
        "read go; stty raw -echo; printf '\\033P+q544e\\033\\\\'; r=$(dd bs=1 count={} 2>/dev/null | od -An -tx1 | tr -d ' \\n'); \
         stty sane; printf '\\ngot:%s\\n' \"$r\"; sleep 600",
        reply.len()
    );
    let r = val(&exec(&b, "terminal.create", json!({"folder": folder, "argv": ["sh", "-c", ask]})).await);
    let t = r["terminal_id"].as_str().unwrap().to_owned();
    let mut first = b.attach(&t, opts(80, 24)).await.unwrap();
    let mut vt = vt100::Parser::new(24, 80, 0);
    // A second, later viewer at another size: it is the size leader.
    let mut second = b.attach(&t, opts(100, 30)).await.unwrap();
    wait_size(&b, &t, 100, 30).await;
    first.text("go\r").unwrap();
    wait_size(&b, &t, 80, 24).await;
    second.focus(true).unwrap();
    wait_size(&b, &t, 100, 30).await;
    let mut raw = Vec::new();
    let deadline = tokio::time::Instant::now() + WAIT;
    while !raw.windows(9).any(|w| w == b"\x1bP+q544e\x1b") {
        match tokio::time::timeout_at(deadline, first.next()).await.expect("no query") {
            Some(AttachItem::Bytes(p)) | Some(AttachItem::FirstPaint(p)) => {
                vt.process(&p);
                raw.extend(p);
            }
            other => panic!("{other:?}"),
        }
    }
    first.automatic(reply).unwrap();
    let hex: String = reply.iter().map(|b| format!("{b:02x}")).collect();
    read_until(&mut first, &mut vt, "the program got the reply", |s| s.contents().contains(&format!("got:{hex}"))).await;
    tokio::time::sleep(Duration::from_millis(500)).await; // nothing happens
    assert_eq!(b.arrangement().terminals[&t].cols, 100, "automatic input is not activity");
    // A resumed viewer does not take the size either; typing does.
    let mut third = b.attach(&t, AttachOptions { resumed: true, ..AttachOptions::new(70, 20) }).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await; // nothing happens
    assert_eq!(b.arrangement().terminals[&t].cols, 100, "a resumed attach is not activity");
    third.text(" ").unwrap();
    wait_size(&b, &t, 70, 20).await;
    first.close();
    second.close();
    third.close();
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn attach_vim_with_semantic_keys() {
    let core = Core::start();
    let b = core.backend().await;
    let file = core.home().join("note.txt");
    let path = file.to_string_lossy().into_owned();
    let r = val(&exec(&b, "terminal.create", json!({"folder": core.home().to_string_lossy(), "argv": vim(&path)})).await);
    let t = r["terminal_id"].as_str().unwrap().to_owned();
    let mut att = b.attach(&t, opts(80, 24)).await.unwrap();
    let mut vt = vt100::Parser::new(24, 80, 0);
    read_until(&mut att, &mut vt, "vim", |s| s.contents().contains("note.txt")).await;
    att.keys(&[Key::plain(KeyName::Char('i'))]).await.unwrap();
    read_until(&mut att, &mut vt, "insert mode", |s| s.contents().contains("INSERT")).await;
    att.text("hello yahui").unwrap();
    read_until(&mut att, &mut vt, "typed text", |s| s.contents().contains("hello yahui")).await;
    att.keys(&[Key::plain(KeyName::Escape)]).await.unwrap();
    read_until(&mut att, &mut vt, "normal mode", |s| !s.contents().contains("INSERT")).await;
    att.text(":wq").unwrap();
    att.keys(&[Key::plain(KeyName::Enter)]).await.unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    let closed = loop {
        match tokio::time::timeout_at(deadline, att.next()).await.expect("vim did not exit") {
            Some(AttachItem::Closed(r)) => break r,
            Some(_) => {}
            None => panic!("no close"),
        }
    };
    assert!(matches!(&closed, CloseReason::Core { reason, .. } if reason == "exited"), "{closed:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello yahui\n");
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a built hc (HC_BIN)"]
async fn a_core_restart_keeps_terminal_ids_and_resyncs() {
    let core = Core::start();
    let b = core.backend().await;
    let dir = mkdir(&core.home().join("w"));
    let r = val(&exec(&b, "workspace.create", json!({"folder": dir, "label": "W"})).await);
    let (ws, p1, t1) = (r["workspace_id"].as_str().unwrap().to_owned(), r["pane_id"].as_str().unwrap().to_owned(), r["terminal_id"].as_str().unwrap().to_owned());
    let before = until(&b, "the workspace", |a, _| a.pane(&p1).map(|_| a.clone())).await;
    let epoch = b.epoch().unwrap();
    let pid = b.snapshot().core.unwrap().pid;

    let out = core.hc(&["server", "restart"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let s = until(&b, "a new core process", |_, s| (s.restarts == 1 && s.connected).then(|| s.clone())).await;
    assert_ne!(s.core.as_ref().unwrap().pid, pid);
    assert_ne!(b.epoch().unwrap(), epoch);
    assert_eq!(s.core.as_ref().unwrap().id, before_id(&before, &b));
    let after = b.arrangement();
    assert_eq!(outline(&after), outline(&before), "same ids after the restart");
    assert_eq!(after.terminals[&t1].lifecycle, Lifecycle::Live);
    // And it works on: a command after the restart.
    exec(&b, "workspace.rename", json!({"workspace_id": ws, "label": "after restart"})).await;
    until(&b, "the rename", |a, _| (a.workspace(&ws)?.display_name == "after restart").then_some(())).await;
    // Changes after the restart arrive on the new subscription.
    let out = core.hc(&["run", "--bg", "sleep", "100"]);
    assert!(out.status.success());
    until(&b, "a new terminal seen", |a, _| (a.terminals.len() == 2).then_some(())).await;
    b.shutdown().await;
}

fn before_id(_a: &Arrangement, b: &Backend) -> String {
    b.snapshot().core.unwrap().id
}
