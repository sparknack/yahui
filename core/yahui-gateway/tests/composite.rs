//! One source daemon serving two backends of different kinds
//! (`yahui_source::composite`), in process: two fake backends reporting the
//! kinds `herdr` and `herdr-core`, each with the same seed world (sessions
//! `main` and `lite` with the same native ids), behind one daemon.
//!
//! Checks: the catalog shows all four runtimes under one machine with
//! distinct ids and no colliding entity ids; a runtime has the same ids as
//! when its backend runs alone on the same state; commands, `worktree.list`,
//! change hints and terminal views reach only the owning backend; one
//! backend's runtime going stale leaves the other's live.

mod common;

use common::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use yahui_protocol::catalog::{Backend as BackendKind, Freshness};
use yahui_source::backend::Backend;
use yahui_source::composite::CompositeBackend;
use yahui_source::daemon::{BackendChoice, DaemonConfig, ProvidedBackend};
use yahui_source::engine::EngineConfig;
use yahui_source::fake::FakeBackend;
use yahui_source::server::SourceConfig;

/// A daemon running in this process until dropped.
struct InProcess {
    lock: std::path::PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl InProcess {
    fn start(env: &Env, backend: Arc<dyn Backend>) -> InProcess {
        let cfg = DaemonConfig {
            state_dir: env.state.clone(),
            cache_dir: env.cache.clone(),
            socket: env.socket.clone(),
            backend: BackendChoice::Provided(ProvidedBackend(backend)),
            engine: EngineConfig::default(),
            source: SourceConfig::default(),
        };
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                tokio::select! {
                    r = yahui_source::daemon::run(cfg) => r.unwrap(),
                    _ = rx => {}
                }
            });
            rt.shutdown_timeout(Duration::from_secs(2));
        });
        let socket = env.socket.clone();
        wait_for("the in-process daemon's socket", || {
            std::os::unix::net::UnixStream::connect(&socket).ok()
        });
        InProcess {
            lock: env.state.join("lock"),
            stop: Some(tx),
            thread: Some(thread),
        }
    }
}

impl Drop for InProcess {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // The state lock names this test process; `Env`'s drop would signal it.
        let _ = std::fs::write(&self.lock, b"");
    }
}

fn fake(kind: &str) -> Arc<FakeBackend> {
    Arc::new(FakeBackend::open(None).unwrap().with_kind(kind))
}

fn composite(h: &Arc<FakeBackend>, k: &Arc<FakeBackend>) -> Arc<dyn Backend> {
    Arc::new(
        CompositeBackend::new(vec![
            (BackendKind::Herdr, h.clone() as Arc<dyn Backend>),
            (BackendKind::HerdrCore, k.clone() as Arc<dyn Backend>),
        ])
        .unwrap(),
    )
}

fn rt_of(m: &Mirror, kind: &str, session: &str) -> yahui_protocol::catalog::Runtime {
    m.state
        .runtimes()
        .find(|r| r.backend.as_str() == kind && r.session_name == session)
        .unwrap_or_else(|| panic!("no runtime {kind}/{session}"))
        .clone()
}

/// Every entity id of one runtime (workspaces, tabs, panes, terminals).
fn ids_of_runtime(m: &Mirror, rt: &str) -> BTreeSet<String> {
    let s = &m.state;
    let ws: Vec<_> = s
        .workspaces()
        .filter(|w| w.runtime_id.as_str() == rt)
        .collect();
    let mut out = BTreeSet::new();
    for w in &ws {
        out.insert(w.id.0.clone());
    }
    for t in s.tabs() {
        if ws.iter().any(|w| w.id == t.workspace_id) {
            out.insert(t.id.0.clone());
        }
    }
    for p in s.panes() {
        if ws.iter().any(|w| w.id == p.workspace_id) {
            out.insert(p.id.0.clone());
        }
    }
    for t in s.terminals() {
        if t.runtime_id.as_str() == rt {
            out.insert(t.id.0.clone());
        }
    }
    out
}

fn workspace_labels(m: &Mirror, rt: &str) -> Vec<String> {
    m.state
        .workspaces()
        .filter(|w| w.runtime_id.as_str() == rt)
        .map(|w| w.label.clone())
        .collect()
}

#[test]
fn two_backends_in_one_daemon() {
    let env = Env::new();

    // Alone first: herdr-core's runtime ids on this state dir.
    let alone_ids;
    let alone_rt;
    {
        let k = fake("herdr-core");
        let _d = InProcess::start(&env, k.clone());
        let mut c = env.connect();
        let machine = hello_machine(&mut c);
        let m = Mirror::watch(&mut c, &machine);
        assert_eq!(m.state.runtimes().count(), 2);
        alone_rt = rt_of(&m, "herdr-core", "main").id.0.clone();
        alone_ids = ids_of_runtime(&m, &alone_rt);
        assert!(alone_ids.len() >= 8, "{alone_ids:?}");
    }

    let h = fake("herdr");
    let k = fake("herdr-core");
    let _d = InProcess::start(&env, composite(&h, &k));
    let mut c = env.connect();
    let machine = hello_machine(&mut c);
    let mut m = Mirror::watch(&mut c, &machine);

    // --- catalog: four runtimes under one machine, nothing collides.
    let rts: Vec<_> = m.state.runtimes().cloned().collect();
    assert_eq!(rts.len(), 4, "{rts:?}");
    let pairs: BTreeSet<(String, String)> = rts
        .iter()
        .map(|r| (r.backend.as_str().to_owned(), r.session_name.clone()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("herdr", "lite"),
            ("herdr", "main"),
            ("herdr-core", "lite"),
            ("herdr-core", "main")
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
    );
    assert!(rts.iter().all(|r| r.machine_id.as_str() == machine));
    assert!(rts.iter().all(|r| r.freshness == Freshness::Live));
    let per_rt: Vec<BTreeSet<String>> = rts.iter().map(|r| ids_of_runtime(&m, &r.id.0)).collect();
    let all: BTreeSet<&String> = per_rt.iter().flatten().collect();
    assert_eq!(
        all.len(),
        per_rt.iter().map(BTreeSet::len).sum::<usize>(),
        "entity ids collide across runtimes"
    );
    // Same native ids in both fakes, yet herdr/main and herdr-core/main differ in every id.
    let hm = rt_of(&m, "herdr", "main");
    let km = rt_of(&m, "herdr-core", "main");
    assert_ne!(hm.id, km.id);
    assert_eq!(
        ids_of_runtime(&m, &hm.id.0).len(),
        ids_of_runtime(&m, &km.id.0).len()
    );
    // A runtime keeps its ids whether its backend runs alone or next to another one.
    assert_eq!(km.id.0, alone_rt);
    assert_eq!(ids_of_runtime(&m, &km.id.0), alone_ids);

    // --- a command on herdr-core/main reaches only that backend.
    let h_before = h.world();
    let ws1 = m
        .state
        .workspaces()
        .find(|w| w.runtime_id == km.id && w.branch.is_some())
        .map(|w| w.id.0.clone())
        .unwrap();
    let rec = submit(
        &mut c,
        &machine,
        &km,
        "workspace.rename",
        json!({"workspace_id": ws1, "label": "core-renamed"}),
    );
    assert_eq!(rec["state"], "submitted", "{rec}");
    m.until(&mut c, |s| {
        s.workspace(&ws1).is_some_and(|w| w.label == "core-renamed")
    });
    assert_eq!(h.world(), h_before, "the herdr fake was not touched");
    assert!(!workspace_labels(&m, &hm.id.0).contains(&"core-renamed".to_owned()));
    let kw = serde_json::to_value(k.world()).unwrap();
    assert!(
        kw.to_string().contains("core-renamed"),
        "the herdr-core fake has the new label"
    );

    // --- an external change in the herdr fake's `lite` session shows up there only.
    let hl = rt_of(&m, "herdr", "lite");
    let lite_ws_native = k_or_h_first_ws(&h, "lite");
    h.external(
        "lite",
        &yahui_protocol::command::ManagementCommand::parse(
            "workspace.rename",
            &json!({"workspace_id": lite_ws_native, "label": "herdr-lite-ext"}),
        )
        .unwrap()
        .unwrap(),
    )
    .unwrap();
    m.until(&mut c, |s| {
        s.workspaces().any(|w| w.label == "herdr-lite-ext")
    });
    let w = m
        .state
        .workspaces()
        .find(|w| w.label == "herdr-lite-ext")
        .unwrap();
    assert_eq!(w.runtime_id, hl.id);

    // --- worktree.list on herdr-core/main answers with that runtime's workspaces.
    let list = c.ok(
        "worktree.list",
        json!({"machine_id": machine, "runtime_id": km.id, "workspace_id": ws1}),
    );
    let ids: Vec<String> = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["workspace_id"].as_str().map(str::to_owned))
        .collect();
    assert!(!ids.is_empty(), "{list}");
    for id in &ids {
        assert_eq!(m.state.workspace(id).unwrap().runtime_id, km.id, "{list}");
    }

    // --- views: one per backend, each opened on its own fake, in its own mode.
    let tab_of = |m: &Mirror, rt: &str| {
        m.state
            .tabs()
            .find(|t| {
                !t.pane_ids.is_empty()
                    && m.state
                        .workspace(t.workspace_id.as_str())
                        .is_some_and(|w| w.runtime_id.as_str() == rt)
            })
            .unwrap()
            .id
            .0
            .clone()
    };
    let open = |c: &mut Client, rt: &yahui_protocol::catalog::Runtime, tab: &str| -> Value {
        c.ok(
            "terminal.view.open",
            json!({"machine_id": machine, "runtime_epoch": rt.epoch, "tab_id": tab, "cols": 80, "rows": 24, "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"}}),
        )
    };
    let views = |b: &FakeBackend| b.control("fake.views", &json!({})).unwrap().unwrap();
    let kl = rt_of(&m, "herdr-core", "lite");
    let v1 = open(&mut c, &kl, &tab_of(&m, &kl.id.0));
    assert_eq!(
        v1["mode"], "rendered",
        "the fake's lite session is rendered"
    );
    assert_eq!(views(&k)["open"], 1);
    assert_eq!(views(&k)["views"][0]["session"], "lite");
    assert_eq!(views(&h)["open"], 0);
    let v2 = open(&mut c, &hm, &tab_of(&m, &hm.id.0));
    assert_eq!(v2["mode"], "stream", "the fake's main session is stream");
    assert_eq!(views(&h)["open"], 1);
    assert_eq!(views(&h)["views"][0]["session"], "main");
    assert_eq!(views(&k)["open"], 1);
    // Membership comes back with the opened runtime's public terminal ids.
    for (v, rt) in [(&v1, &kl), (&v2, &hm)] {
        for t in v["terminals"].as_array().unwrap() {
            let id = t["terminal_id"].as_str().unwrap();
            assert_eq!(m.state.terminal(id).unwrap().runtime_id, rt.id, "{v}");
        }
    }
    for v in [&v1, &v2] {
        c.ok("terminal.view.close", json!({"view_id": v["view_id"]}));
    }
    wait_for("views closed", || {
        (views(&h)["open"] == 0 && views(&k)["open"] == 0).then_some(())
    });

    // --- one backend's runtime going stale leaves the other's live.
    k.control(
        "fake.liveness",
        &json!({"session": "main", "state": "stale"}),
    )
    .unwrap()
    .unwrap();
    m.until(&mut c, |s| {
        s.runtimes()
            .find(|r| r.id == km.id)
            .is_some_and(|r| r.freshness == Freshness::Stale)
    });
    for r in m.state.runtimes() {
        let want = if r.id == km.id {
            Freshness::Stale
        } else {
            Freshness::Live
        };
        assert_eq!(
            r.freshness,
            want,
            "{}/{}",
            r.backend.as_str(),
            r.session_name
        );
    }
    // Its entities are kept; the other backend still takes commands.
    assert!(m.state.workspace(&ws1).is_some());
    let rec = submit(
        &mut c,
        &machine,
        &hm,
        "workspace.rename",
        json!({"workspace_id": m.state.workspaces().find(|w| w.runtime_id == hm.id).unwrap().id, "label": "herdr-still-works"}),
    );
    assert_eq!(rec["state"], "submitted", "{rec}");
    let rec = submit(
        &mut c,
        &machine,
        &km,
        "workspace.rename",
        json!({"workspace_id": ws1, "label": "nope"}),
    );
    assert_eq!(rec["state"], "failed", "{rec}");
    assert_eq!(rec["error"]["code"], "runtime_offline", "{rec}");
    m.assert_matches_get(&mut c);
}

/// The first workspace's native id of a fake session.
fn k_or_h_first_ws(b: &FakeBackend, session: &str) -> String {
    let w = serde_json::to_value(b.world()).unwrap();
    w["sessions"][session]["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}
