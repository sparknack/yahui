//! Harness for the live tests: a private Herdr server (isolated HOME/XDG in
//! a short /tmp dir, started detached with `setsid herdr server` like
//! `herdr` itself and core/herdr-client's tests), the real `yahui-gateway`
//! binary (`source --backend herdr`, reached through `bridge`), a small
//! synchronous JSON-RPC client and a catalog mirror maintained from a watch.
//! Waits are conditions with timeouts; fixed sleeps appear only in explicit
//! "nothing happened" assertions.

#![allow(dead_code)]

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use yahui_protocol::catalog::{
    CatalogPatch, CatalogSnapshot, CatalogState, PaneLayout, Runtime, WatchEvent, WatchEventData,
};
use yahui_protocol::frame::{encode_frame, read_frame};

pub const SKIP: &str = "set HERDR_BIN to a herdr v0.9.5 binary to run";
pub const TIMEOUT: Duration = Duration::from_secs(20);

static UNIQUE: AtomicU64 = AtomicU64::new(1);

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
        // target/<profile>/deps/<this test>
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
// A private Herdr server

pub fn herdr_bin() -> PathBuf {
    PathBuf::from(std::env::var("HERDR_BIN").expect(SKIP))
}

/// Herdr's error response.
#[derive(Debug, Clone)]
pub struct HerdrError {
    pub code: String,
    pub message: String,
}

/// One Herdr server (session) in a private home.
pub struct Herdr {
    /// Owned by the default-session server; shared by named sessions.
    dir: Option<TempDir>,
    home: PathBuf,
    /// `None`: the default session.
    session: Option<String>,
    child: Option<Child>,
}

impl Herdr {
    /// A fresh home; the server is not started.
    pub fn new() -> Herdr {
        let dir = tempfile::Builder::new()
            .prefix("ybh")
            .tempdir_in("/tmp")
            .unwrap();
        // The real path: on macOS /tmp is a symlink to /private/tmp, and Herdr,
        // hc and git report folders resolved.
        let home = dir.path().canonicalize().unwrap();
        for sub in [".config", ".state", ".data", ".cache", "run", "work"] {
            std::fs::create_dir_all(home.join(sub)).unwrap();
        }
        let rc = "PS1='$ '\nPROMPT_COMMAND=\nHISTFILE=/dev/null\n";
        std::fs::write(home.join(".bashrc"), rc).unwrap();
        std::fs::write(home.join(".bash_profile"), ". ~/.bashrc\n").unwrap();
        Herdr {
            dir: Some(dir),
            home,
            session: None,
            child: None,
        }
    }

    pub fn started() -> Herdr {
        let mut h = Herdr::new();
        h.start();
        h
    }

    /// The named session `name` in the same home (not started). Drop it
    /// before the default-session `Herdr` that owns the home.
    pub fn named(&self, name: &str) -> Herdr {
        Herdr {
            dir: None,
            home: self.home.clone(),
            session: Some(name.to_owned()),
            child: None,
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn config_home(&self) -> PathBuf {
        self.home().join(".config")
    }

    pub fn work(&self) -> PathBuf {
        self.home().join("work")
    }

    fn data_dir(&self) -> PathBuf {
        match &self.session {
            None => self.config_home().join("herdr"),
            Some(s) => self.config_home().join("herdr/sessions").join(s),
        }
    }

    /// The PID of the running `herdr server` process (started by `start`).
    pub fn server_pid(&self) -> u32 {
        self.child.as_ref().expect("server started").id()
    }

    pub fn api_socket(&self) -> PathBuf {
        self.data_dir().join("herdr.sock")
    }

    fn log_name(&self) -> String {
        format!(
            "server-{}.log",
            self.session.as_deref().unwrap_or("default")
        )
    }

    pub fn log(&self) -> String {
        let a = std::fs::read_to_string(self.home().join(self.log_name())).unwrap_or_default();
        let b =
            std::fs::read_to_string(self.data_dir().join("herdr-server.log")).unwrap_or_default();
        format!("{a}\n{b}")
    }

    pub fn start(&mut self) {
        assert!(self.child.is_none());
        let home = self.home().to_owned();
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(home.join(self.log_name()))
            .unwrap();
        let mut cmd = Command::new(herdr_bin());
        if let Some(s) = &self.session {
            cmd.args(["--session", s]);
        }
        cmd.arg("server")
            .current_dir(&home)
            .env_clear()
            .env("HOME", &home)
            .env(
                "USER",
                std::env::var("USER").unwrap_or_else(|_| "test".into()),
            )
            .env(
                "PATH",
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            )
            .env("SHELL", "/bin/bash")
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_STATE_HOME", home.join(".state"))
            .env("XDG_DATA_HOME", home.join(".data"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn().expect("spawn herdr server");
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if self.call("ping", json!({})).is_ok()
                && self.data_dir().join("herdr-client.sock").exists()
            {
                break;
            }
            if let Some(st) = child.try_wait().unwrap() {
                panic!("herdr exited early: {st}; log:\n{}", self.log());
            }
            assert!(
                Instant::now() < deadline,
                "herdr did not start:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        self.child = Some(child);
    }

    /// `server.stop` and wait for the process to exit.
    pub fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = self.call("server.stop", json!({}));
        let deadline = Instant::now() + Duration::from_secs(15);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One JSON API request (one connection, one response line).
    pub fn call(&self, method: &str, params: Value) -> Result<Value, HerdrError> {
        let io = |e: std::io::Error| HerdrError {
            code: "io".into(),
            message: e.to_string(),
        };
        let mut s = UnixStream::connect(self.api_socket()).map_err(io)?;
        s.set_read_timeout(Some(Duration::from_secs(60)))
            .map_err(io)?;
        let req = json!({"id": unique("t"), "method": method, "params": params});
        s.write_all(format!("{req}\n").as_bytes()).map_err(io)?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).map_err(io)?;
        let v: Value = serde_json::from_str(&line).map_err(|e| HerdrError {
            code: "json".into(),
            message: format!("{e}: {line}"),
        })?;
        if let Some(e) = v.get("error") {
            return Err(HerdrError {
                code: e["code"].as_str().unwrap_or_default().into(),
                message: e["message"].as_str().unwrap_or_default().into(),
            });
        }
        Ok(v["result"].clone())
    }

    pub fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("herdr {method}: {e:?}"))
    }

    pub fn snapshot(&self) -> Value {
        self.ok("session.snapshot", json!({}))["snapshot"].clone()
    }

    /// Workspaces → tabs → layout, labels only, from Herdr's own API.
    pub fn shape(&self) -> Shape {
        let s = self.snapshot();
        let mut out = Vec::new();
        let panes = s["panes"].as_array().unwrap();
        let label_of = |pid: &str| -> String {
            panes
                .iter()
                .find(|p| p["pane_id"] == pid)
                .and_then(|p| p["label"].as_str())
                .unwrap_or("-")
                .to_owned()
        };
        for w in s["workspaces"].as_array().unwrap() {
            let mut tabs = Vec::new();
            for t in s["tabs"].as_array().unwrap() {
                if t["workspace_id"] != w["workspace_id"] {
                    continue;
                }
                let tid = t["tab_id"].as_str().unwrap();
                let lay = match self.call("layout.export", json!({"tab_id": tid})) {
                    Ok(r) => herdr_layout(&r["layout"]["root"], &label_of),
                    Err(e) => format!("<{}>", e.code),
                };
                tabs.push((t["label"].as_str().unwrap().to_owned(), lay));
            }
            out.push((w["label"].as_str().unwrap().to_owned(), tabs));
        }
        out
    }

    pub fn workspace_count(&self) -> usize {
        self.snapshot()["workspaces"].as_array().unwrap().len()
    }
}

impl Drop for Herdr {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `[(workspace label, [(tab label, layout)])]`.
pub type Shape = Vec<(String, Vec<(String, String)>)>;

fn herdr_layout(n: &Value, label: &dyn Fn(&str) -> String) -> String {
    match n["type"].as_str() {
        Some("pane") => label(n["pane_id"].as_str().unwrap_or("")),
        Some("split") => format!(
            "({} {:.2} {} {})",
            if n["direction"] == "right" { "H" } else { "V" },
            n["ratio"].as_f64().unwrap(),
            herdr_layout(&n["first"], label),
            herdr_layout(&n["second"], label)
        ),
        _ => "?".into(),
    }
}

fn yahui_layout(st: &CatalogState, l: &PaneLayout) -> String {
    match l {
        PaneLayout::Pane { pane_id } => st
            .pane(pane_id.as_str())
            .and_then(|p| p.title.clone())
            .unwrap_or_else(|| "-".into()),
        PaneLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => format!(
            "({} {:.2} {} {})",
            if axis.as_str() == "horizontal" {
                "H"
            } else {
                "V"
            },
            ratio,
            yahui_layout(st, first),
            yahui_layout(st, second)
        ),
    }
}

/// The same shape from the Yahui catalog.
pub fn catalog_shape(st: &CatalogState, rt: &str) -> Shape {
    let mut ws: Vec<_> = st
        .workspaces()
        .filter(|w| w.runtime_id.as_str() == rt)
        .collect();
    ws.sort_by_key(|w| w.order);
    ws.into_iter()
        .map(|w| {
            let mut tabs: Vec<_> = st.tabs().filter(|t| t.workspace_id == w.id).collect();
            tabs.sort_by_key(|t| t.order);
            (
                w.label.clone(),
                tabs.into_iter()
                    .map(|t| {
                        let l = t
                            .layout
                            .as_ref()
                            .map(|l| yahui_layout(st, l))
                            .unwrap_or_else(|| "<empty>".into());
                        (t.label.clone(), l)
                    })
                    .collect(),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The source daemon

pub struct Gateway {
    pub dir: TempDir,
    pub state: PathBuf,
    pub cache: PathBuf,
    pub socket: PathBuf,
    pub herdr_config: PathBuf,
    pub extra: Vec<String>,
}

impl Gateway {
    pub fn new(herdr: &Herdr) -> Gateway {
        let dir = tempfile::Builder::new()
            .prefix("ybg")
            .tempdir_in("/tmp")
            .unwrap();
        // The real path: on macOS /tmp is a symlink to /private/tmp, and Herdr,
        // hc and git report folders resolved.
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        Gateway {
            state: root.join("state"),
            cache: root.join("cache"),
            socket: root.join("run/source.sock"),
            herdr_config: herdr.config_home(),
            extra: Vec::new(),
            dir,
        }
    }

    pub fn arg(mut self, a: &str) -> Gateway {
        self.extra.push(a.to_owned());
        self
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
                "herdr",
                "--log-level",
                "debug",
            ])
            .args(&self.extra)
            .env_clear()
            .env(
                "PATH",
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            )
            .env("HOME", root.join("home"))
            .env("XDG_CONFIG_HOME", &self.herdr_config)
            .env("XDG_STATE_HOME", root.join("xdg-state"))
            .env("XDG_CACHE_HOME", root.join("xdg-cache"))
            .env("XDG_RUNTIME_DIR", root.join("xdg-run"))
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
        std::thread::spawn(move || loop {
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
            w: Some(w),
            rx,
            notifications: VecDeque::new(),
            responses: HashMap::new(),
            next: 1,
            child,
        }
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
// Catalog mirror

pub struct Mirror {
    pub machine: String,
    pub watch_id: String,
    pub seq: u64,
    pub state: CatalogState,
    /// Patches applied so far.
    pub patches: usize,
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

    /// Applies patches until the catalog's shape equals Herdr's (re-read
    /// on every patch).
    pub fn converge(&mut self, c: &mut Client, herdr: &Herdr, rt: &str) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let want = herdr.shape();
            if catalog_shape(&self.state, rt) == want {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!(
                    "catalog never matched herdr:\n herdr:   {want:?}\n catalog: {:?}",
                    catalog_shape(&self.state, rt)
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
        assert_eq!(rts.len(), 1, "one herdr runtime");
        rts[0].clone()
    }

    pub fn runtime_named(&self, session: &str) -> Runtime {
        self.state
            .runtimes()
            .find(|r| r.session_name == session)
            .unwrap_or_else(|| panic!("no runtime {session}"))
            .clone()
    }

    pub fn ws_by_label(&self, label: &str) -> String {
        self.state
            .workspaces()
            .find(|w| w.label == label)
            .unwrap_or_else(|| panic!("no workspace {label}"))
            .id
            .to_string()
    }

    pub fn tab_by_label(&self, ws: &str, label: &str) -> String {
        self.state
            .tabs()
            .find(|t| t.workspace_id.as_str() == ws && t.label == label)
            .unwrap_or_else(|| panic!("no tab {label}"))
            .id
            .to_string()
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
}

/// Connects, says hello, watches; waits for the herdr runtime to exist.
pub fn connect(gw: &Gateway) -> (Client, Mirror) {
    let mut c = gw.bridge();
    let machine = c.hello();
    let mut m = Mirror::watch(&mut c, &machine);
    m.until(&mut c, "the herdr runtime", |s| s.runtimes().count() >= 1);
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

/// Submits a command with an explicit epoch and returns its final record.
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

pub fn submit(c: &mut Client, m: &Mirror, kind: &str, input: Value) -> Value {
    let epoch = m.runtime().epoch;
    submit_with_epoch(c, m, &epoch, kind, input)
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
