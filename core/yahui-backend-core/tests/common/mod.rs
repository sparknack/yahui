//! Harness for the live tests: a private herdr-core (`hc server start` with
//! its own HOME/XDG dirs, HC_SESSION and socket under a short /tmp path, as
//! core/hc-backend's live tests do), the real `yahui-gateway` binary
//! (`source --backend herdr-core`, reached through `bridge`), a small
//! synchronous JSON-RPC client, a catalog mirror maintained from a watch,
//! and an oracle: the catalog the core's own state implies (terminal list
//! and document read straight from the core, hc-backend's reconcile, the
//! mapping, and the source's ID derivation with the key from its state
//! store).
//!
//! Waits are conditions with timeouts; fixed sleeps appear only in explicit
//! "nothing happened" assertions.

#![allow(dead_code)]

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use yahui_protocol::catalog::{
    CatalogPatch, CatalogSnapshot, CatalogState, Runtime, WatchEvent, WatchEventData,
};
use yahui_protocol::frame::{encode_frame, read_frame};
use yahui_protocol::MachineId;
use yahui_source::ids::IdDeriver;

pub const SKIP: &str = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run";
pub const TIMEOUT: Duration = Duration::from_secs(20);
pub const SESSION: &str = "t";

static UNIQUE: AtomicU64 = AtomicU64::new(1);
static NEXT_CORE: AtomicUsize = AtomicUsize::new(0);

pub fn unique(prefix: &str) -> String {
    let n = UNIQUE.fetch_add(1, Ordering::SeqCst);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}-{}-{n}-{t}", std::process::id())
}

/// Polls `f` until it returns `Some` or the timeout passes.
pub fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    let mut delay = Duration::from_millis(5);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(100));
    }
}

pub fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks for existence.
    if unsafe { libc::kill(pid, 0) } != 0 {
        return false;
    }
    // `ps` reports the state on Linux and macOS alike (no /proc on macOS).
    match std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
    {
        Ok(o) if o.status.success() => {
            !String::from_utf8_lossy(&o.stdout).trim().starts_with('Z')
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// The gateway binary

/// The `yahui-gateway` binary of this workspace, built once per test
/// process (`cargo build -p yahui-gateway` into the same target directory;
/// a no-op when it is up to date). `YAHUI_GATEWAY_BIN` overrides.
pub fn gateway_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Ok(p) = std::env::var("YAHUI_GATEWAY_BIN") {
            return PathBuf::from(p);
        }
        let exe = std::env::current_exe().unwrap();
        // target/<profile>/…/<this test>: the depth depends on the Cargo version.
        let profile_dir = exe
            .ancestors()
            .find(|d| d.file_name().is_some_and(|n| n == "debug" || n == "release"))
            .expect("the test runs from a Cargo target directory")
            .to_owned();
        let target_dir = profile_dir.parent().unwrap().to_owned();
        let release = profile_dir.file_name().is_some_and(|n| n == "release");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let mut cmd = Command::new(cargo);
        cmd.args([
            "build",
            "--quiet",
            "-p",
            "yahui-gateway",
            "--bin",
            "yahui-gateway",
        ])
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
        if release {
            cmd.arg("--release");
        }
        let st = cmd.status().expect("run cargo build");
        assert!(st.success(), "building yahui-gateway failed");
        let bin = profile_dir.join("yahui-gateway");
        assert!(bin.exists(), "{} missing", bin.display());
        bin
    })
    .clone()
}

// ---------------------------------------------------------------------------
// A private herdr-core

pub fn hc_bin() -> PathBuf {
    PathBuf::from(std::env::var_os("HC_BIN").expect(SKIP))
}

/// One core in a private home. Stopped and removed on drop.
pub struct Core {
    pub root: PathBuf,
    pub socket: PathBuf,
}

impl Core {
    /// A fresh home; the core is not started.
    pub fn new() -> Core {
        let n = NEXT_CORE.fetch_add(1, Ordering::SeqCst);
        let root = PathBuf::from(format!("/tmp/ybc{}x{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home/work", "state", "config", "run"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        // The real path: on macOS /tmp is a symlink to /private/tmp, and Herdr,
        // hc and git report folders resolved.
        let root = root.canonicalize().unwrap();
        Core {
            socket: root.join("run/c.sock"),
            root,
        }
    }

    pub fn started() -> Core {
        let c = Core::new();
        c.start();
        c
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn work(&self) -> PathBuf {
        self.home().join("work")
    }

    /// The environment `hc` and the source share (the source finds the
    /// socket the way `hc` does: `HC_SOCKET`).
    pub fn env(&self, c: &mut Command) {
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home())
            .env("SHELL", "/bin/sh")
            .env("LANG", "C.UTF-8")
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .env("HC_SESSION", SESSION)
            .env("HC_SOCKET", &self.socket)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid");
    }

    pub fn hc(&self, args: &[&str]) -> Output {
        let mut c = Command::new(hc_bin());
        c.args(args).current_dir(self.home());
        self.env(&mut c);
        c.stdin(Stdio::null()).output().unwrap()
    }

    /// `hc <args> --json`, which must succeed.
    pub fn hc_json(&self, args: &[&str]) -> Value {
        // `--json` right after the subcommand: anything after a program
        // name is the program's own argv.
        let mut a = args.to_vec();
        a.insert(1.min(a.len()), "--json");
        let out = self.hc(&a);
        assert!(
            out.status.success(),
            "hc {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!("hc {args:?}: {e}: {}", String::from_utf8_lossy(&out.stdout))
        })
    }

    /// `hc run --bg ...`; the new terminal's address.
    pub fn run_bg(&self, args: &[&str]) -> String {
        let mut a = vec!["run", "--bg"];
        a.extend_from_slice(args);
        self.hc_json(&a)["address"].as_str().unwrap().to_owned()
    }

    pub fn start(&self) {
        let out = self.hc(&["server", "start"]);
        assert!(
            out.status.success(),
            "server start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        wait_for("the core to answer", || {
            self.call("server.status", json!({})).ok()
        });
    }

    pub fn stop(&self) {
        let _ = self.hc(&["server", "stop"]);
        wait_for("the core to stop", || {
            std::os::unix::net::UnixStream::connect(&self.socket)
                .is_err()
                .then_some(())
        });
    }

    pub fn pid(&self) -> u64 {
        self.call("server.status", json!({})).unwrap()["pid"]
            .as_u64()
            .unwrap()
    }

    /// One API call on a fresh plain connection.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let c = hc_client::client::connect_unix(&self.socket)
                .await
                .map_err(|e| e.to_string())?;
            tokio::time::timeout(Duration::from_secs(30), c.call_raw(method, params))
                .await
                .map_err(|_| format!("{method}: timeout"))?
                .map_err(|e| format!("{method}: {e}"))
        })
    }

    pub fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("core {method}: {e}"))
    }

    /// Every local terminal record (finished ones too), by address.
    pub fn terminals(&self) -> BTreeMap<String, Value> {
        let r = self.ok("terminal.list", json!({"all": true}));
        r["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| !t["address"].as_str().unwrap().contains('/'))
            .map(|t| (t["address"].as_str().unwrap().to_owned(), t.clone()))
            .collect()
    }

    pub fn terminal(&self, address: &str) -> Value {
        self.terminals()
            .remove(address)
            .unwrap_or_else(|| panic!("no terminal {address}"))
    }

    pub fn labels(&self, address: &str) -> Value {
        self.terminal(address)["labels"].clone()
    }

    /// `(value, version)` of the `herdr-app` document.
    pub fn doc(&self) -> (Value, u64) {
        let r = self.ok("doc.get", json!({"name": "herdr-app"}));
        (r["value"].clone(), r["version"].as_u64().unwrap_or(0))
    }

    /// Writes the document as another client would (compare-and-set).
    pub fn doc_set(&self, value: Value) {
        let (_, version) = self.doc();
        self.ok(
            "doc.set",
            json!({"name": "herdr-app", "value": value, "version": version}),
        );
    }

    /// What hc-backend makes of the core's state right now.
    pub fn backend_snapshot(&self) -> hc_backend::Snapshot {
        let (value, version) = self.doc();
        let terminals = self
            .terminals()
            .into_values()
            .map(|v| serde_json::from_value::<hc_backend::terminals::Record>(v).unwrap())
            .map(|t| (t.address.clone(), t))
            .collect();
        let state = hc_backend::document::classify(value);
        // Repository facts as hc-backend asks git for them: every
        // terminal's live folder and every space's folder.
        let mut folders: Vec<String> = terminals_folders(&terminals);
        if let Some(d) = state.document() {
            folders.extend(d.spaces().iter().filter_map(|s| s.folder.clone()));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let repos = folders
            .into_iter()
            .filter(|f| !f.is_empty())
            .map(|f| {
                let info = rt.block_on(hc_backend::repo::repo_info(&f)).ok().flatten();
                (f, info)
            })
            .collect();
        hc_backend::Snapshot {
            connected: true,
            terminals,
            document: hc_backend::DocSnapshot { state, version },
            repos,
            ..Default::default()
        }
    }
}

fn terminals_folders(t: &hc_backend::terminals::Terminals) -> Vec<String> {
    t.values()
        .map(|t| hc_backend::terminals::live_cwd(t).to_owned())
        .collect()
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.hc(&["server", "stop"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

// ---------------------------------------------------------------------------
// The source daemon

pub struct Gateway {
    pub dir: TempDir,
    pub state: PathBuf,
    pub cache: PathBuf,
    pub socket: PathBuf,
    pub core_root: PathBuf,
    pub core_socket: PathBuf,
    pub home: PathBuf,
}

impl Gateway {
    pub fn new(core: &Core) -> Gateway {
        let dir = tempfile::Builder::new()
            .prefix("ybg")
            .tempdir_in("/tmp")
            .unwrap();
        // The real path: on macOS /tmp is a symlink to /private/tmp, and Herdr,
        // hc and git report folders resolved.
        let root = dir.path().canonicalize().unwrap();
        Gateway {
            state: root.join("state"),
            cache: root.join("cache"),
            socket: root.join("run/source.sock"),
            core_root: core.root.clone(),
            core_socket: core.socket.clone(),
            home: core.home(),
            dir,
        }
    }

    pub fn command(&self, sub: &str) -> Command {
        let root = self.dir.path();
        let mut c = Command::new(gateway_bin());
        c.arg(sub)
            .args([
                "--state-dir",
                self.state.to_str().unwrap(),
                "--cache-dir",
                self.cache.to_str().unwrap(),
                "--socket",
                self.socket.to_str().unwrap(),
                "--backend",
                "herdr-core",
                "--core-session",
                SESSION,
                "--log-level",
                "debug",
            ])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("XDG_STATE_HOME", root.join("xdg-state"))
            .env("XDG_CACHE_HOME", root.join("xdg-cache"))
            .env("XDG_CONFIG_HOME", self.core_root.join("config"))
            .env("XDG_RUNTIME_DIR", self.core_root.join("run"))
            .env("HC_SOCKET", &self.core_socket)
            .current_dir(root);
        c
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.state.join("source.log")).unwrap_or_default()
    }

    /// A client over `yahui-gateway bridge`, which starts the daemon.
    pub fn bridge(&self) -> Client {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.path().join("bridge.log"))
            .unwrap();
        let mut child = self
            .command("bridge")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        Client::new(Box::new(stdin), Box::new(stdout), Some(child))
    }

    pub fn daemon_pid(&self) -> Option<i32> {
        std::fs::read_to_string(self.state.join("lock"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// The source's ID derivation (key and machine from its state store).
    pub fn deriver(&self) -> IdDeriver {
        let key = std::fs::read(self.state.join("id_key")).unwrap();
        let key: [u8; 32] = key.try_into().expect("32-byte id_key");
        let machine = std::fs::read_to_string(self.state.join("machine_id")).unwrap();
        IdDeriver::new(&key, MachineId::from(machine.trim()))
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        if std::thread::panicking() || std::env::var_os("YAHUI_TEST_DUMP_LOG").is_some() {
            eprintln!("---- source.log ----\n{}", self.log());
        }
        if let Some(pid) = self.daemon_pid() {
            if alive(pid) {
                // SAFETY: plain signal to the daemon this test started.
                unsafe { libc::kill(pid, libc::SIGTERM) };
                let deadline = Instant::now() + Duration::from_secs(5);
                while alive(pid) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                if alive(pid) {
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// JSON-RPC client

pub struct Client {
    /// While true, the reader thread stops reading the connection (a slow
    /// client: the pipe and the source's buffers fill up).
    paused: Arc<(Mutex<bool>, Condvar)>,
    w: Option<Box<dyn Write + Send>>,
    rx: Receiver<Value>,
    notifications: VecDeque<Value>,
    responses: HashMap<String, Value>,
    next: u64,
    child: Option<Child>,
}

impl Client {
    fn new(w: Box<dyn Write + Send>, mut r: Box<dyn Read + Send>, child: Option<Child>) -> Client {
        let (tx, rx) = channel();
        let paused: Arc<(Mutex<bool>, Condvar)> = Arc::default();
        let gate = paused.clone();
        std::thread::spawn(move || loop {
            {
                let (lock, cv) = &*gate;
                let mut p = lock.lock().unwrap();
                while *p {
                    p = cv.wait(p).unwrap();
                }
            }
            match read_frame(&mut r) {
                Ok(Some(frame)) => {
                    let v: Value = serde_json::from_slice(&frame).expect("server sent JSON");
                    if tx.send(v).is_err() {
                        return;
                    }
                }
                _ => return,
            }
        });
        Client {
            paused,
            w: Some(w),
            rx,
            notifications: VecDeque::new(),
            responses: HashMap::new(),
            next: 1,
            child,
        }
    }

    /// Stops reading the connection (after the frame being read, if any).
    pub fn pause_reading(&self) {
        *self.paused.0.lock().unwrap() = true;
    }

    pub fn resume_reading(&self) {
        *self.paused.0.lock().unwrap() = false;
        self.paused.1.notify_all();
    }

    pub fn send(&mut self, method: &str, params: Value) -> String {
        let id = format!("r{}", self.next);
        self.next += 1;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let bytes = encode_frame(&serde_json::to_vec(&req).unwrap()).unwrap();
        let w = self.w.as_mut().expect("open");
        w.write_all(&bytes).unwrap();
        w.flush().unwrap();
        id
    }

    fn pump(&mut self, deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.rx.recv_timeout(left) {
            Ok(v) => {
                if v.get("method").is_some() {
                    self.notifications.push_back(v);
                } else {
                    let id = v["id"].as_str().unwrap_or("null").to_owned();
                    self.responses.insert(id, v);
                }
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => panic!("connection closed"),
        }
    }

    pub fn response(&mut self, id: &str) -> Value {
        let deadline = Instant::now() + TIMEOUT * 4;
        loop {
            if let Some(v) = self.responses.remove(id) {
                return v;
            }
            assert!(self.pump(deadline), "timed out waiting for response {id}");
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        self.response(&id)
    }

    pub fn ok(&mut self, method: &str, params: Value) -> Value {
        let r = self.call(method, params);
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    pub fn hello(&mut self) -> String {
        let r = self.ok(
            "session.hello",
            json!({"protocols": {"catalog": [1, 1], "terminal": [1, 1]}, "device_id": "dev-test",
                   "client": {"platform": "test", "version": "0"}}),
        );
        r["machine_id"].as_str().unwrap().to_owned()
    }

    pub fn try_notification_where(
        &mut self,
        timeout: Duration,
        pred: impl Fn(&Value) -> bool,
    ) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(i) = self.notifications.iter().position(&pred) {
                return self.notifications.remove(i);
            }
            if !self.pump(deadline) {
                return None;
            }
        }
    }

    pub fn try_watch_event(&mut self, watch_id: &str, timeout: Duration) -> Option<WatchEvent> {
        let n = self.try_notification_where(timeout, |n| {
            n["method"] == "watch.event" && n["params"]["watch_id"] == watch_id
        })?;
        Some(serde_json::from_value(n["params"].clone()).unwrap())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.w = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

// ---------------------------------------------------------------------------
// Catalog mirror and the oracle

pub struct Mirror {
    pub machine: String,
    pub watch_id: String,
    pub seq: u64,
    pub state: CatalogState,
    /// Patches applied so far.
    pub patches: usize,
}

/// The parts of a catalog that the core's state determines (no revisions,
/// observation times, cwd or terminal titles).
pub fn projection(st: &CatalogState) -> Value {
    let mut ws: Vec<Value> = st
        .workspaces()
        .map(|w| json!([w.id, w.order, w.label, w.worktree, w.branch]))
        .collect();
    ws.sort_by_key(|v| v.to_string());
    let mut tabs: Vec<Value> = st
        .tabs()
        .map(|t| json!([t.id, t.workspace_id, t.order, t.label, t.pane_ids, t.layout]))
        .collect();
    tabs.sort_by_key(|v| v.to_string());
    let mut panes: Vec<Value> = st
        .panes()
        .map(|p| json!([p.id, p.workspace_id, p.tab_id, p.content, p.title]))
        .collect();
    panes.sort_by_key(|v| v.to_string());
    let mut terms: Vec<Value> = st
        .terminals()
        .map(|t| {
            json!([
                t.id,
                t.lifecycle,
                t.parent_terminal_id,
                t.extra.get("labels"),
                t.agent,
                t.status.as_ref().map(|s| (&s.state, &s.reason))
            ])
        })
        .collect();
    terms.sort_by_key(|v| v.to_string());
    json!({"workspaces": ws, "tabs": tabs, "panes": panes, "terminals": terms})
}

/// The catalog the core's state implies, with the source's public IDs.
pub fn expected(core: &Core, gw: &Gateway, m: &Mirror) -> Value {
    let snap = core.backend_snapshot();
    let a = yahui_backend_core::mapping::view(&snap, &core.home().to_string_lossy());
    let mut statuses = yahui_backend_core::mapping::Statuses::new();
    yahui_backend_core::mapping::observe_statuses(&mut statuses, &a, "");
    let native = yahui_backend_core::mapping::map_arrangement(&a, &a.document, &statuses);
    let d = gw.deriver();
    let rt = m.runtime();
    let (mapped, _) = yahui_source::idmap::map_snapshot(&d, &rt.id, native);
    let st = CatalogState::from_snapshot(CatalogSnapshot {
        machine_id: rt.machine_id.clone(),
        revision: 0.into(),
        home: None,
        runtimes: vec![rt],
        workspaces: mapped.workspaces,
        tabs: mapped.tabs,
        panes: mapped.panes,
        terminals: mapped.terminals,
    })
    .expect("the oracle's catalog is valid");
    st.validate().unwrap();
    projection(&st)
}

impl Mirror {
    pub fn watch(c: &mut Client, machine: &str) -> Mirror {
        let r = c.ok("catalog.watch", json!({"machine_id": machine}));
        let snap: CatalogSnapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
        Mirror {
            machine: machine.to_owned(),
            watch_id: r["watch_id"].as_str().unwrap().to_owned(),
            seq: 0,
            state: CatalogState::from_snapshot(snap).unwrap(),
            patches: 0,
        }
    }

    /// Applies the next patch if one arrives within `timeout`.
    pub fn try_next_patch(&mut self, c: &mut Client, timeout: Duration) -> Option<CatalogPatch> {
        let ev = c.try_watch_event(&self.watch_id, timeout)?;
        let seq = ev.seq.to_u64().unwrap();
        assert_eq!(seq, self.seq + 1, "seq must increase by one");
        self.seq = seq;
        match ev.typed().unwrap() {
            WatchEventData::CatalogPatch(p) => {
                assert_eq!(&p.base_revision, self.state.revision(), "patch base");
                self.state.apply_patch(&p).unwrap();
                self.patches += 1;
                Some(p)
            }
            other => panic!("expected a patch, got {other:?}"),
        }
    }

    /// Applies patches until `pred` holds.
    pub fn until(&mut self, c: &mut Client, what: &str, pred: impl Fn(&CatalogState) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !pred(&self.state) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                self.try_next_patch(c, left).is_some(),
                "timed out waiting for {what}; catalog: {:#?}",
                self.state.to_snapshot()
            );
        }
    }

    /// Applies patches until the catalog equals what the core's own state
    /// implies (the core re-read on every patch).
    pub fn converge(&mut self, c: &mut Client, core: &Core, gw: &Gateway) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let want = expected(core, gw, self);
            let have = projection(&self.state);
            if have == want {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!(
                    "catalog never matched the core:\n core:    {}\n catalog: {}",
                    serde_json::to_string_pretty(&want).unwrap(),
                    serde_json::to_string_pretty(&have).unwrap()
                );
            }
            self.try_next_patch(c, left.min(Duration::from_millis(500)));
        }
    }

    /// `catalog.get` equals this mirror once it has caught up.
    pub fn assert_matches_get(&mut self, c: &mut Client) {
        loop {
            let r = c.ok("catalog.get", json!({"machine_id": self.machine}));
            let snap: CatalogSnapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
            if &snap.revision == self.state.revision() {
                let normalized = CatalogState::from_snapshot(snap).unwrap().to_snapshot();
                assert_eq!(normalized, self.state.to_snapshot());
                return;
            }
            assert!(
                self.try_next_patch(c, TIMEOUT).is_some(),
                "no patch to catch up with catalog.get"
            );
        }
    }

    pub fn runtime(&self) -> Runtime {
        let rts: Vec<_> = self.state.runtimes().collect();
        assert_eq!(rts.len(), 1, "one herdr-core runtime");
        rts[0].clone()
    }

    pub fn tabs_of(&self, ws: &str) -> Vec<String> {
        let mut v: Vec<_> = self
            .state
            .tabs()
            .filter(|t| t.workspace_id.as_str() == ws)
            .collect();
        v.sort_by_key(|t| t.order);
        v.into_iter().map(|t| t.id.to_string()).collect()
    }

    pub fn workspaces(&self) -> Vec<String> {
        let mut v: Vec<_> = self.state.workspaces().collect();
        v.sort_by_key(|w| w.order);
        v.into_iter().map(|w| w.id.to_string()).collect()
    }

    pub fn panes_of_tab(&self, tab: &str) -> Vec<String> {
        self.state
            .tab(tab)
            .map(|t| t.pane_ids.iter().map(|p| p.to_string()).collect())
            .unwrap_or_default()
    }

    /// Entity IDs by kind.
    pub fn ids(&self) -> BTreeMap<&'static str, Vec<String>> {
        let mut m = BTreeMap::new();
        let mut put = |k: &'static str, mut v: Vec<String>| {
            v.sort();
            m.insert(k, v);
        };
        put(
            "workspace",
            self.state.workspaces().map(|x| x.id.to_string()).collect(),
        );
        put("tab", self.state.tabs().map(|x| x.id.to_string()).collect());
        put(
            "pane",
            self.state.panes().map(|x| x.id.to_string()).collect(),
        );
        put(
            "terminal",
            self.state.terminals().map(|x| x.id.to_string()).collect(),
        );
        m
    }

    /// The public ID of a native terminal address.
    pub fn term_id(&self, gw: &Gateway, address: &str) -> String {
        gw.deriver()
            .terminal_id(&self.runtime().id, address)
            .to_string()
    }

    pub fn ws_id(&self, gw: &Gateway, native: &str) -> String {
        gw.deriver()
            .workspace_id(&self.runtime().id, native)
            .to_string()
    }

    pub fn tab_id(&self, gw: &Gateway, native: &str) -> String {
        gw.deriver().tab_id(&self.runtime().id, native).to_string()
    }

    pub fn pane_id(&self, gw: &Gateway, native: &str) -> String {
        gw.deriver().pane_id(&self.runtime().id, native).to_string()
    }
}

/// Connects, says hello, watches; waits for the runtime to exist.
pub fn connect(gw: &Gateway) -> (Client, Mirror) {
    let mut c = gw.bridge();
    let machine = c.hello();
    let mut m = Mirror::watch(&mut c, &machine);
    m.until(&mut c, "the herdr-core runtime", |s| {
        s.runtimes().count() >= 1
    });
    (c, m)
}

// ---------------------------------------------------------------------------
// Commands

pub fn submit_params(machine: &str, rt: &Runtime, kind: &str, input: Value) -> Value {
    json!({
        "machine_id": machine,
        "command_id": unique("cmd"),
        "kind": kind,
        "target": {"runtime_id": rt.id},
        "preconditions": {"runtime_epoch": rt.epoch},
        "input": input,
    })
}

/// Submits to `rt` (with its epoch) and returns the final record.
pub fn submit_to(c: &mut Client, m: &Mirror, rt: &Runtime, kind: &str, input: Value) -> Value {
    let p = submit_params(&m.machine, rt, kind, input);
    let id = p["command_id"].as_str().unwrap().to_owned();
    let mut rec = c.ok("command.submit", p);
    let deadline = Instant::now() + TIMEOUT * 4;
    while rec["state"] == "dispatching" || rec["state"] == "accepted" {
        assert!(Instant::now() < deadline, "command {kind} never finished");
        std::thread::sleep(Duration::from_millis(50));
        rec = c.ok(
            "command.get",
            json!({"machine_id": m.machine, "command_id": id}),
        );
    }
    rec
}

pub fn submit_with_epoch(
    c: &mut Client,
    m: &Mirror,
    epoch: &str,
    kind: &str,
    input: Value,
) -> Value {
    let mut rt = m.runtime();
    rt.epoch = epoch.to_owned();
    submit_to(c, m, &rt, kind, input)
}

pub fn submit(c: &mut Client, m: &Mirror, kind: &str, input: Value) -> Value {
    let rt = m.runtime();
    submit_to(c, m, &rt, kind, input)
}

/// Submits; must be `submitted`. Returns the result.
pub fn run(c: &mut Client, m: &Mirror, kind: &str, input: Value) -> Value {
    let rec = submit(c, m, kind, input);
    assert_eq!(rec["state"], "submitted", "{kind}: {rec}");
    rec["result"].clone()
}

/// Submits; must fail with `code`.
pub fn fails(c: &mut Client, m: &Mirror, kind: &str, input: Value, code: &str) -> Value {
    let rec = submit(c, m, kind, input);
    assert_eq!(rec["state"], "failed", "{kind}: {rec}");
    assert_eq!(rec["error"]["code"], code, "{kind}: {rec}");
    rec
}

pub fn s(v: &Value) -> String {
    v.as_str()
        .unwrap_or_else(|| panic!("not a string: {v}"))
        .to_owned()
}

/// Every ID in a command result resolves in the catalog (after the patch
/// that carries it has arrived).
pub fn ids_resolve(m: &mut Mirror, c: &mut Client, result: &Value) {
    let result = result.clone();
    m.until(c, &format!("the ids of {result}"), |st| {
        result
            .as_object()
            .into_iter()
            .flatten()
            .all(|(k, v)| match (k.as_str(), v.as_str()) {
                ("workspace_id", Some(id)) => st.workspace(id).is_some(),
                ("tab_id", Some(id)) => st.tab(id).is_some(),
                ("pane_id", Some(id)) => st.pane(id).is_some(),
                ("terminal_id", Some(id)) => st.terminal(id).is_some(),
                _ => true,
            })
    });
}

/// Runs git in `dir` with a fixed identity.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}
