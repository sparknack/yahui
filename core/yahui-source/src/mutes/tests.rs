use super::*;
use crate::engine::{Engine, EngineConfig};
use crate::fake::FakeBackend;
use crate::ids::IdDeriver;
use crate::journal::Journal;
use crate::server::{Source, SourceConfig};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::os::unix::fs::PermissionsExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use yahui_protocol::catalog::{CatalogState, Freshness};
use yahui_protocol::command::{ManagementSubmission, TabMute, TerminalMute};
use yahui_protocol::{CommandId, MachineId, Retry};

// ---------------------------------------------------------------------------
// The records and their pruning

fn rt(s: &str) -> RuntimeId {
    RuntimeId::from(s)
}

fn tab_rec(r: &str, t: &str) -> TabRecord {
    TabRecord { runtime_id: rt(r), tab_id: TabId::from(t) }
}

fn term_rec(r: &str, t: &str, epoch: &str) -> TerminalRecord {
    TerminalRecord { runtime_id: rt(r), terminal_id: TerminalId::from(t), epoch: epoch.into() }
}

fn tab_change(t: &str, muted: bool) -> Change {
    Change::Tab { runtime_id: rt("rt-1"), tab_id: TabId::from(t), muted }
}

fn term_change(t: &str, epoch: &str, muted: bool) -> Change {
    Change::Terminal { runtime_id: rt("rt-1"), terminal_id: TerminalId::from(t), epoch: epoch.into(), muted }
}

#[test]
fn setting_a_flag_to_the_value_it_has_changes_nothing() {
    let mut m = Mutes::default();
    assert!(m.apply(&tab_change("tab-2", true)));
    assert!(!m.apply(&tab_change("tab-2", true)));
    assert!(m.apply(&term_change("term-3", "run-4", true)));
    assert!(!m.apply(&term_change("term-3", "run-4", true)));
    assert!(!m.apply(&tab_change("tab-9", false)));
    assert!(!m.apply(&term_change("term-9", "run-4", false)));
    assert_eq!(m, Mutes { tabs: vec![tab_rec("rt-1", "tab-2")], terminals: vec![term_rec("rt-1", "term-3", "run-4")] });
    assert!(m.tab("rt-1", "tab-2") && !m.tab("rt-2", "tab-2"));
    assert!(m.terminal("rt-1", "term-3", "run-4"));
    assert!(!m.terminal("rt-1", "term-3", "run-5"), "another epoch's terminal");

    // Muted again at another epoch: one record, the new epoch.
    assert!(m.apply(&term_change("term-3", "run-5", true)));
    assert_eq!(m.terminals, vec![term_rec("rt-1", "term-3", "run-5")]);
    assert!(m.apply(&tab_change("tab-2", false)));
    assert!(m.apply(&term_change("term-3", "run-5", false)));
    assert!(m.is_empty());
}

fn live<'a>(epoch: &'a str, tabs: &[&'a str], terminals: &[&'a str]) -> Listed<'a> {
    Listed { epoch, live: Some((tabs.iter().copied().collect(), terminals.iter().copied().collect())) }
}

fn sample() -> Mutes {
    Mutes {
        tabs: vec![tab_rec("rt-1", "tab-1"), tab_rec("rt-1", "tab-2"), tab_rec("rt-2", "tab-1")],
        terminals: vec![
            term_rec("rt-1", "term-1", "run-4"),
            term_rec("rt-1", "term-2", "run-4"),
            term_rec("rt-1", "term-3", "run-3"),
            term_rec("rt-2", "term-1", "e-1"),
        ],
    }
}

#[test]
fn pruning_drops_what_a_valid_live_snapshot_no_longer_has() {
    let mut m = sample();
    let rts = HashMap::from([
        ("rt-1", live("run-4", &["tab-1"], &["term-1", "term-3"])),
        ("rt-2", live("e-1", &["tab-1"], &["term-1"])),
    ]);
    assert!(m.prune(Some(&rts)));
    // tab-2 closed; term-2 gone; term-3's record is of another epoch (the
    // backend gave its ID to a new terminal after a restart).
    assert_eq!(m.tabs, vec![tab_rec("rt-1", "tab-1"), tab_rec("rt-2", "tab-1")]);
    assert_eq!(m.terminals, vec![term_rec("rt-1", "term-1", "run-4"), term_rec("rt-2", "term-1", "e-1")]);
    assert!(!m.prune(Some(&rts)), "nothing more to drop");
}

#[test]
fn a_stale_runtime_keeps_its_mutes_and_an_unlisted_one_loses_them() {
    let mut m = sample();
    // rt-1 is stale, also at another epoch (an unreachable backend reports
    // no instance): nothing of it is dropped. rt-2 is no longer listed.
    let rts = HashMap::from([("rt-1", Listed { epoch: "none", live: None })]);
    assert!(m.prune(Some(&rts)));
    assert_eq!(m.tabs, vec![tab_rec("rt-1", "tab-1"), tab_rec("rt-1", "tab-2")]);
    assert_eq!(m.terminals.len(), 3);
    assert!(m.terminals.iter().all(|r| r.runtime_id.as_str() == "rt-1"));
}

#[test]
fn nothing_is_pruned_before_the_backend_listed_its_runtimes() {
    let mut m = sample();
    assert!(!m.prune(None));
    assert_eq!(m, sample());
}

// ---------------------------------------------------------------------------
// The store and its file

#[test]
fn a_change_is_in_the_file_before_it_takes_effect() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(FILE_NAME);
    let s = MuteStore::open(Some(path.clone()));
    assert!(!path.exists(), "nothing written before the first change");
    assert!(s.set(&tab_change("tab-2", true)).unwrap());
    assert!(s.set(&term_change("term-3", "run-4", true)).unwrap());
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        v,
        json!({"tabs": [{"runtime_id": "rt-1", "tab_id": "tab-2"}],
               "terminals": [{"runtime_id": "rt-1", "terminal_id": "term-3", "epoch": "run-4"}]})
    );
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert!(!s.set(&tab_change("tab-2", true)).unwrap(), "no change");
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), written, "and no write");
    assert_eq!(MuteStore::open(Some(path)).mutes(), s.mutes(), "read back");
}

#[test]
fn a_failed_write_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let s = MuteStore::open(Some(tmp.path().join("missing").join(FILE_NAME)));
    let e = s.set(&tab_change("tab-2", true)).unwrap_err();
    assert_eq!(e.retry, Retry::Safe);
    assert!(s.mutes().is_empty());
}

#[test]
fn a_damaged_file_is_set_aside_and_the_store_starts_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(FILE_NAME);
    std::fs::write(&path, b"{not json").unwrap();
    let s = MuteStore::open(Some(path.clone()));
    assert!(s.mutes().is_empty());
    assert_eq!(std::fs::read(tmp.path().join("mutes.json.bad")).unwrap(), b"{not json");
    s.set(&tab_change("tab-1", true)).unwrap();
    assert!(path.exists());
}

#[test]
fn pruning_changes_memory_and_the_writer_follows() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(FILE_NAME);
    let s = MuteStore::open(Some(path.clone()));
    s.set(&tab_change("tab-1", true)).unwrap();
    s.set(&tab_change("tab-2", true)).unwrap();
    let after = s.prune(|| Some(HashMap::from([("rt-1", live("run-4", &["tab-1"], &[]))])));
    assert_eq!(after.tabs, vec![tab_rec("rt-1", "tab-1")]);
    let on_disk: Mutes = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(on_disk.tabs.len(), 2, "pruning writes no file");
    s.flush().unwrap();
    let on_disk: Mutes = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(on_disk, after);
    // An empty store does not even ask for the listing.
    let empty = MuteStore::open(None);
    assert!(empty.prune(|| panic!("not asked")).is_empty());
}

// ---------------------------------------------------------------------------
// A source over the fake backend

/// One JSON-RPC connection to a source; pushes are kept until asked for.
pub(crate) struct Wire {
    rd: ReadHalf<DuplexStream>,
    wr: WriteHalf<DuplexStream>,
    next: u64,
    pushes: VecDeque<Value>,
}

impl Wire {
    async fn open(source: &Arc<Source>) -> Wire {
        let (a, b) = tokio::io::duplex(1 << 20);
        tokio::spawn(source.clone().serve(b));
        let (rd, wr) = tokio::io::split(a);
        let mut w = Wire { rd, wr, next: 0, pushes: VecDeque::new() };
        let hello = json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "test", "client": {"platform": "test", "version": "0"}});
        assert!(w.call("session.hello", hello).await.get("result").is_some());
        w
    }

    async fn read(&mut self) -> Value {
        let mut h = [0u8; 4];
        self.rd.read_exact(&mut h).await.unwrap();
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        self.rd.read_exact(&mut b).await.unwrap();
        serde_json::from_slice(&b).unwrap()
    }

    /// A request as a hub forwards it for a device with `permission`.
    pub(crate) async fn call_as(&mut self, permission: &str, method: &str, params: Value) -> Value {
        self.send(method, params, Some(json!({"client_id": "c1", "permission": permission}))).await
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.send(method, params, None).await
    }

    async fn send(&mut self, method: &str, params: Value, caller: Option<Value>) -> Value {
        self.next += 1;
        let id = format!("r{}", self.next);
        let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Some(c) = caller {
            req["caller"] = c;
        }
        let frame = yahui_protocol::frame::encode_message(&req).unwrap();
        self.wr.write_all(&frame).await.unwrap();
        loop {
            let m = self.read().await;
            if m["id"] == id.as_str() {
                return m;
            }
            self.pushes.push_back(m);
        }
    }

    /// The next push of `watch`.
    pub(crate) async fn event(&mut self, watch: &str) -> Value {
        loop {
            if let Some(i) = self.pushes.iter().position(|m| m["params"]["watch_id"] == watch) {
                return self.pushes.remove(i).unwrap();
            }
            let m = tokio::time::timeout(Duration::from_secs(5), self.read()).await.expect("a push");
            self.pushes.push_back(m);
        }
    }

    /// No push of `watch` arrives within a short while.
    pub(crate) async fn quiet(&mut self, watch: &str) {
        assert!(!self.pushes.iter().any(|m| m["params"]["watch_id"] == watch), "{:?}", self.pushes);
        if let Ok(m) = tokio::time::timeout(Duration::from_millis(300), self.read()).await {
            assert_ne!(m["params"]["watch_id"], watch, "unexpected push {m}");
            self.pushes.push_back(m);
        }
    }
}

/// A machine: the fake backend, its engine, and a source whose mutes and
/// seen marks are in `state` (the state directory), with the stores'
/// writers running as the daemon runs them.
pub(crate) struct Machine {
    pub(crate) fb: Arc<FakeBackend>,
    pub(crate) engine: Arc<Engine>,
    pub(crate) source: Arc<Source>,
    pub(crate) wire: Wire,
    n: u64,
    _journal: tempfile::TempDir,
}

impl Machine {
    pub(crate) async fn open(state: &Path) -> Machine {
        Self::open_with(state, Arc::new(FakeBackend::open(None).unwrap())).await
    }

    /// A machine over `fb`: a source started again over a backend that kept
    /// running.
    pub(crate) async fn open_with(state: &Path, fb: Arc<FakeBackend>) -> Machine {
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            fb.clone(),
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: None },
        );
        engine.refresh_all().await;
        let journal = tempfile::tempdir().unwrap();
        crate::store::ensure_private_dir(journal.path()).unwrap();
        let cfg = SourceConfig {
            mutes_file: Some(state.join(FILE_NAME)),
            seen_file: Some(state.join(crate::seen::FILE_NAME)),
            shown_file: Some(state.join(crate::shown::FILE_NAME)),
            hues_file: Some(state.join(crate::hues::FILE_NAME)),
            ..SourceConfig::default()
        };
        let source = Source::new(engine.clone(), Arc::new(Journal::open(journal.path()).unwrap()), None, cfg);
        tokio::spawn(source.mutes.clone().run());
        tokio::spawn(source.seen.clone().run());
        tokio::spawn(source.shown.clone().run());
        tokio::spawn(source.hues.clone().run());
        let wire = Wire::open(&source).await;
        Machine { fb, engine, source, wire, n: 0, _journal: journal }
    }

    /// The runtime of the fake's session `session` and its epoch now.
    pub(crate) fn runtime(&self, session: &str) -> (RuntimeId, String) {
        let snap = self.engine.snapshot();
        let r = snap
            .runtimes
            .iter()
            .find(|r| self.engine.runtime_view(r.id.as_str()).is_some_and(|v| v.session == session))
            .unwrap();
        (r.id.clone(), r.epoch.clone())
    }

    fn tab(&self, native: &str) -> TabId {
        self.engine.deriver().tab_id(&self.runtime("main").0, native)
    }

    pub(crate) fn term(&self, native: &str) -> TerminalId {
        self.engine.deriver().terminal_id(&self.runtime("main").0, native)
    }

    pub(crate) fn published(&self) -> CatalogState {
        CatalogState::from_snapshot(self.engine.snapshot()).unwrap()
    }

    pub(crate) async fn watch(&mut self) -> String {
        let w = self.wire.call("catalog.watch", json!({"machine_id": "m_t"})).await;
        w["result"]["watch_id"].as_str().unwrap_or_else(|| panic!("{w}")).to_owned()
    }

    /// Submits `command` to the runtime of `session` at its current epoch;
    /// the command record.
    pub(crate) async fn submit_to(&mut self, session: &str, command: ManagementCommand) -> Value {
        self.n += 1;
        let (runtime_id, runtime_epoch) = self.runtime(session);
        let sub = ManagementSubmission {
            machine_id: MachineId::from("m_t"),
            command_id: CommandId::from(format!("cmd_{:032x}", self.n)),
            runtime_id,
            runtime_epoch,
            command,
        };
        let r = self.wire.call("command.submit", serde_json::to_value(sub.to_params()).unwrap()).await;
        r["result"].clone()
    }

    pub(crate) async fn submit(&mut self, command: ManagementCommand) -> Value {
        self.submit_to("main", command).await
    }

    async fn mute_tab(&mut self, native: &str, muted: bool) -> Value {
        let tab_id = self.tab(native);
        self.submit(ManagementCommand::TabMute(TabMute { tab_id, muted })).await
    }

    async fn mute_term(&mut self, native: &str, muted: bool) -> Value {
        let terminal_id = self.term(native);
        self.submit(ManagementCommand::TerminalMute(TerminalMute { terminal_id, muted })).await
    }

    /// Another client of the backend does `kind` (native IDs); the source
    /// reads the runtime again.
    pub(crate) async fn external(&self, kind: &str, input: Value) -> Value {
        let cmd = ManagementCommand::parse(kind, &input).unwrap().unwrap();
        let r = self.fb.external("main", &cmd).unwrap().to_value();
        self.engine.reread("main").await;
        r
    }

    pub(crate) async fn control(&self, method: &str, p: Value) {
        self.fb.control(method, &p).unwrap().unwrap();
        self.engine.refresh_all().await;
    }

    fn file(&self, state: &Path) -> Mutes {
        serde_json::from_slice(&std::fs::read(state.join(FILE_NAME)).unwrap()).unwrap()
    }

    /// Waits (bounded) until the file holds what memory holds.
    async fn file_follows(&self, state: &Path) -> Mutes {
        let want = self.source.mutes.mutes();
        for _ in 0..100 {
            if self.file(state) == want {
                return want;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the file did not follow: {:?} != {want:?}", self.file(state));
    }
}

pub(crate) fn submitted(r: &Value) {
    assert_eq!(r["state"], "submitted", "{r}");
    assert_eq!(r["result"], json!({}), "{r}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_runtime_lists_the_mute_commands() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    let snap = m.engine.snapshot();
    assert_eq!(snap.runtimes.len(), 2);
    for r in &snap.runtimes {
        for k in MUTE_CAPABILITIES {
            assert!(r.capabilities.iter().any(|c| c == k), "{} lacks {k}: {:?}", r.session_name, r.capabilities);
        }
    }
    // The fake's small runtime runs them too.
    let (lite, _) = m.runtime("lite");
    let tab_id = m.engine.deriver().tab_id(&lite, "tab-1");
    submitted(&m.submit_to("lite", ManagementCommand::TabMute(TabMute { tab_id: tab_id.clone(), muted: true })).await);
    assert!(m.published().tab(tab_id.as_str()).unwrap().muted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tab_mute_is_published_once_and_taken_back() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    let w = m.watch().await;
    let tab = m.tab("tab-1");

    let r = m.mute_tab("tab-1", true).await;
    submitted(&r);
    assert_eq!(r["target"]["tab_id"], tab.as_str(), "{r}");
    let ev = m.wire.event(&w).await;
    let up = &ev["params"]["data"]["upserts"];
    assert_eq!(up["tabs"].as_array().unwrap().len(), 1, "{ev}");
    assert_eq!(up["tabs"][0]["id"], tab.as_str());
    assert_eq!(up["tabs"][0]["muted"], true, "{ev}");
    assert!(up["terminals"].as_array().is_none_or(|t| t.is_empty()), "only the tab: {ev}");
    assert_eq!(m.file(state.path()).tabs.len(), 1);

    // Again: a success and no patch.
    submitted(&m.mute_tab("tab-1", true).await);
    m.wire.quiet(&w).await;

    submitted(&m.mute_tab("tab-1", false).await);
    let ev = m.wire.event(&w).await;
    let t = &ev["params"]["data"]["upserts"]["tabs"][0];
    assert_eq!(t["id"], tab.as_str());
    assert!(t.get("muted").is_none(), "an unmuted tab writes no key: {t}");
    assert!(m.file(state.path()).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_mute_follows_its_terminal_across_moves() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    let w = m.watch().await;
    let term = m.term("term-1");
    submitted(&m.mute_term("term-1", true).await);
    let ev = m.wire.event(&w).await;
    let up = &ev["params"]["data"]["upserts"];
    assert_eq!(up["terminals"][0]["id"], term.as_str(), "{ev}");
    assert_eq!(up["terminals"][0]["muted"], true, "{ev}");
    let c = m.published();
    assert!(c.alerts_muted(term.as_str()));
    assert!(!c.alerts_muted(m.term("term-2").as_str()), "its tab's other pane");

    // To another tab of the workspace: same pane, same terminal.
    m.external("pane.move", json!({"pane_id": "pane-1", "destination": {"tab_id": "tab-2"}})).await;
    let c = m.published();
    assert_eq!(c.panes_of_terminal(term.as_str())[0].tab_id, m.tab("tab-2"));
    assert!(c.terminal(term.as_str()).unwrap().muted);
    assert!(c.alerts_muted(term.as_str()));

    // To another workspace: the pane gets a new ID, the terminal stays.
    let before = c.panes_of_terminal(term.as_str())[0].id.clone();
    m.external("pane.move", json!({"pane_id": "pane-1", "destination": {"tab_id": "tab-3"}})).await;
    let c = m.published();
    let pane = c.panes_of_terminal(term.as_str())[0];
    assert_ne!(pane.id, before, "a new pane ID");
    assert_eq!(pane.tab_id, m.tab("tab-3"));
    assert!(c.terminal(term.as_str()).unwrap().muted);
    assert!(c.alerts_muted(term.as_str()));
    assert_eq!(m.source.mutes.mutes().terminals.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_moved_into_a_muted_tab_is_muted_by_the_tab() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    submitted(&m.mute_tab("tab-2", true).await);
    let (t2, t3) = (m.term("term-2"), m.term("term-3"));
    let c = m.published();
    assert!(c.alerts_muted(t3.as_str()), "the tab's pane");
    assert!(!c.alerts_muted(t2.as_str()), "not in the tab yet");

    m.external("pane.move", json!({"pane_id": "pane-2", "destination": {"tab_id": "tab-2"}})).await;
    let c = m.published();
    assert!(c.alerts_muted(t2.as_str()), "a pane added later");
    assert!(!c.terminal(t2.as_str()).unwrap().muted, "by the tab, not by itself");

    // A new pane split in the tab too.
    let split = m
        .external("pane.split", json!({"pane_id": "pane-3", "direction": "right", "terminal": {}}))
        .await;
    let new_term = m.term(split["terminal_id"].as_str().unwrap());
    assert!(m.published().alerts_muted(new_term.as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_a_tab_drops_its_mute_and_rewrites_the_file() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    submitted(&m.mute_tab("tab-2", true).await);
    submitted(&m.mute_tab("tab-1", true).await);
    submitted(&m.mute_term("term-4", true).await);
    let t3 = m.term("term-3");
    assert!(m.published().alerts_muted(t3.as_str()));
    assert_eq!(m.file(state.path()).tabs.len(), 2);

    // tab-2's terminal survives unplaced, with no mute of its own.
    m.external("tab.close", json!({"tab_id": "tab-2", "terminals": "keep"})).await;
    let c = m.published();
    assert!(c.terminal(t3.as_str()).is_some() && c.panes_of_terminal(t3.as_str()).is_empty());
    assert!(!c.alerts_muted(t3.as_str()));
    let kept = m.file_follows(state.path()).await;
    assert_eq!(kept.tabs, vec![TabRecord { runtime_id: m.runtime("main").0, tab_id: m.tab("tab-1") }]);
    assert_eq!(kept.terminals.len(), 1, "term-4 is untouched");

    // A workspace closed with its tabs: their records go; another
    // workspace's terminal keeps its own.
    m.external("workspace.close", json!({"workspace_id": "ws-1", "terminals": "end"})).await;
    let kept = m.file_follows(state.path()).await;
    assert!(kept.tabs.is_empty());
    assert_eq!(kept.terminals.len(), 1);
    assert!(m.published().terminal(m.term("term-4").as_str()).unwrap().muted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stale_runtime_keeps_every_mute() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    submitted(&m.mute_tab("tab-1", true).await);
    submitted(&m.mute_term("term-3", true).await);
    let (tab, t3) = (m.tab("tab-1"), m.term("term-3"));
    let both = m.source.mutes.mutes();

    m.control("fake.liveness", json!({"session": "main", "state": "stale"})).await;
    let c = m.published();
    let main = m.runtime("main").0;
    assert_eq!(c.runtime(main.as_str()).unwrap().freshness, Freshness::Stale);
    assert!(c.tab(tab.as_str()).unwrap().muted && c.terminal(t3.as_str()).unwrap().muted);
    assert_eq!(m.source.mutes.mutes(), both);

    // Online again with an invalid snapshot: stale still.
    m.control("fake.liveness", json!({"session": "main", "state": "online"})).await;
    m.control("fake.corrupt", json!({"session": "main", "on": true})).await;
    m.engine.reread("main").await;
    assert_eq!(m.published().runtime(main.as_str()).unwrap().freshness, Freshness::Stale);
    assert_eq!(m.source.mutes.mutes(), both);

    m.control("fake.corrupt", json!({"session": "main", "on": false})).await;
    m.engine.reread("main").await;
    let c = m.published();
    assert_eq!(c.runtime(main.as_str()).unwrap().freshness, Freshness::Live);
    assert!(c.tab(tab.as_str()).unwrap().muted && c.terminal(t3.as_str()).unwrap().muted);
    assert_eq!(m.file(state.path()), both);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_epoch_drops_terminal_mutes_and_keeps_tab_mutes() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    submitted(&m.mute_tab("tab-1", true).await);
    submitted(&m.mute_term("term-3", true).await);
    let (tab, t3) = (m.tab("tab-1"), m.term("term-3"));
    let (_, epoch) = m.runtime("main");

    // The backend restarts and gives the old native IDs to new terminals.
    m.control("fake.restart", json!({"session": "main"})).await;
    assert_ne!(m.runtime("main").1, epoch);
    let c = m.published();
    assert!(c.terminal(t3.as_str()).is_some(), "the same ID");
    assert!(!c.terminal(t3.as_str()).unwrap().muted, "a new terminal is not muted");
    assert!(c.tab(tab.as_str()).unwrap().muted, "tab IDs survive a restart");
    let kept = m.file_follows(state.path()).await;
    assert!(kept.terminals.is_empty());
    assert_eq!(kept.tabs.len(), 1);

    // Muted again at the new epoch.
    submitted(&m.mute_term("term-3", true).await);
    assert!(m.published().terminal(t3.as_str()).unwrap().muted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mutes_survive_a_source_restart_and_a_cleared_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    crate::store::ensure_private_dir(&state).unwrap();
    let cache = tmp.path().join("cache");
    crate::store::ensure_private_dir(&cache).unwrap();
    let (tab, t3) = {
        let mut m = Machine::open(&state).await;
        submitted(&m.mute_tab("tab-1", true).await);
        submitted(&m.mute_term("term-3", true).await);
        (m.tab("tab-1"), m.term("term-3"))
    };
    std::fs::remove_dir_all(&cache).unwrap();
    let m = Machine::open(&state).await;
    let c = m.published();
    assert!(c.tab(tab.as_str()).unwrap().muted);
    assert!(c.terminal(t3.as_str()).unwrap().muted);
    assert!(c.alerts_muted(t3.as_str()));
}

/// A source whose first listing did not finish (the daemon bounds its first
/// refresh) knows no runtime yet: that is not "no longer listed".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mutes_are_kept_until_the_backend_lists_its_runtimes() {
    let state = tempfile::tempdir().unwrap();
    let d = IdDeriver::new(&[3; 32], MachineId::from("m_t"));
    let main = d.runtime_id("fake", "main");
    let stored = Mutes {
        tabs: vec![
            TabRecord { runtime_id: main.clone(), tab_id: d.tab_id(&main, "tab-1") },
            TabRecord { runtime_id: rt("rt_gone"), tab_id: TabId::from("tab_x") },
        ],
        terminals: vec![],
    };
    std::fs::write(state.path().join(FILE_NAME), serde_json::to_vec(&stored).unwrap()).unwrap();

    let engine = Engine::new(
        Arc::new(d),
        Arc::new(FakeBackend::open(None).unwrap()),
        "c_test".into(),
        EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: None },
    );
    let journal = tempfile::tempdir().unwrap();
    let cfg = SourceConfig { mutes_file: Some(state.path().join(FILE_NAME)), ..SourceConfig::default() };
    let source = Source::new(engine.clone(), Arc::new(Journal::open(journal.path()).unwrap()), None, cfg);
    assert_eq!(source.mutes.mutes(), stored, "nothing listed yet: nothing dropped");

    engine.refresh_all().await;
    assert_eq!(source.mutes.mutes().tabs, stored.tabs[..1].to_vec(), "a runtime the backend does not list");
    assert!(engine.snapshot().tabs.iter().any(|t| t.muted));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_target_is_stale() {
    let state = tempfile::tempdir().unwrap();
    let mut m = Machine::open(state.path()).await;
    for cmd in [
        ManagementCommand::TabMute(TabMute { tab_id: TabId::from("t_gone"), muted: true }),
        ManagementCommand::TerminalMute(TerminalMute { terminal_id: TerminalId::from("te_gone"), muted: true }),
    ] {
        let r = m.submit(cmd).await;
        assert_eq!(r["state"], "failed", "{r}");
        assert_eq!(r["error"]["code"], "target_stale", "{r}");
    }
    assert!(m.source.mutes.mutes().is_empty());
    assert!(!state.path().join(FILE_NAME).exists());
}
