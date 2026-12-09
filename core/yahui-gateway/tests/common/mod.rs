//! Test harness: isolated environments (everything under one temp dir, HOME
//! and XDG variables pointing inside it), the real `yahui-gateway` binary,
//! and a small synchronous JSON-RPC client over the bridge or the socket.
//! Waits are on conditions with timeouts, never fixed sleeps.

#![allow(dead_code)]

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use yahui_protocol::catalog::{
    CatalogPatch, CatalogSnapshot, CatalogState, Runtime, WatchEvent, WatchEventData,
};
use yahui_protocol::frame::{encode_frame, read_frame};

pub const BIN: &str = env!("CARGO_BIN_EXE_yahui-gateway");
pub const TIMEOUT: Duration = Duration::from_secs(15);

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
    let mut delay = Duration::from_millis(2);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(50));
    }
}

/// Whether a process exists and is not a zombie.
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
        Ok(o) if o.status.success() => !String::from_utf8_lossy(&o.stdout).trim().starts_with('Z'),
        _ => false,
    }
}

pub struct Env {
    pub dir: TempDir,
    pub root: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
    pub socket: PathBuf,
    pub world: PathBuf,
    pub extra: Vec<String>,
}

impl Env {
    pub fn new() -> Env {
        let dir = tempfile::Builder::new().prefix("yg").tempdir().unwrap();
        let root = dir.path().to_owned();
        std::fs::create_dir_all(root.join("home")).unwrap();
        Env {
            state: root.join("state"),
            cache: root.join("cache"),
            socket: root.join("run/source.sock"),
            world: root.join("world.json"),
            root,
            dir,
            extra: Vec::new(),
        }
    }

    /// Same world file and socket, different state and cache dirs.
    pub fn with_state(mut self, state: &Path, cache: &Path) -> Env {
        self.state = state.to_owned();
        self.cache = cache.to_owned();
        self
    }

    pub fn arg(mut self, a: &str) -> Env {
        self.extra.push(a.to_owned());
        self
    }

    pub fn args(&self) -> Vec<String> {
        let mut v: Vec<String> = [
            "--state-dir",
            self.state.to_str().unwrap(),
            "--cache-dir",
            self.cache.to_str().unwrap(),
            "--socket",
            self.socket.to_str().unwrap(),
            "--backend",
            "fake",
            "--fake-world",
            self.world.to_str().unwrap(),
            "--log-level",
            "debug",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(self.extra.iter().cloned());
        v
    }

    pub fn command(&self, sub: &str) -> Command {
        let mut c = Command::new(BIN);
        c.arg(sub)
            .args(self.args())
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("XDG_STATE_HOME", self.root.join("xdg-state"))
            .env("XDG_CACHE_HOME", self.root.join("xdg-cache"))
            .env("XDG_RUNTIME_DIR", self.root.join("xdg-run"))
            .current_dir(&self.root);
        c
    }

    fn log(&self, name: &str) -> std::fs::File {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join(name))
            .unwrap()
    }

    /// Runs `source` in the foreground as our child; waits until it accepts.
    pub fn spawn_daemon(&self) -> Daemon {
        let child = self
            .command("source")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(self.log("daemon.log"))
            .spawn()
            .unwrap();
        let mut d = Daemon { child: Some(child) };
        wait_for("daemon socket", || {
            if let Some(st) = d.child.as_mut().unwrap().try_wait().unwrap() {
                panic!(
                    "daemon exited early: {st}; log:\n{}",
                    self.read_log("daemon.log")
                );
            }
            UnixStream::connect(&self.socket).ok()
        });
        d
    }

    pub fn read_log(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(name)).unwrap_or_default()
    }

    /// A client over `yahui-gateway bridge` (stdio pipes).
    pub fn bridge(&self) -> Client {
        let mut child = self
            .command("bridge")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(self.log("bridge.log"))
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        Client::new(Box::new(stdin), Box::new(stdout), Some(child))
    }

    /// A client on the socket directly.
    pub fn connect(&self) -> Client {
        let s = UnixStream::connect(&self.socket).unwrap();
        let r = s.try_clone().unwrap();
        Client::new(Box::new(s), Box::new(r), None)
    }

    /// The pid recorded by the daemon holding the state store.
    pub fn daemon_pid(&self) -> Option<i32> {
        std::fs::read_to_string(self.state.join("lock"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    pub fn fake_world(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.world).unwrap()).unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // Stop a daemon a bridge started (detached, not our child).
        if let Some(pid) = self.daemon_pid() {
            if alive(pid) {
                // SAFETY: plain signal to a process we started.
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

/// A daemon started as our child.
pub struct Daemon {
    pub child: Option<Child>,
}

impl Daemon {
    pub fn pid(&self) -> i32 {
        self.child.as_ref().unwrap().id() as i32
    }

    pub fn kill9(&mut self) {
        let mut c = self.child.take().unwrap();
        c.kill().unwrap();
        c.wait().unwrap();
    }

    /// SIGTERM and wait; returns the exit status.
    pub fn terminate(&mut self) -> std::process::ExitStatus {
        let mut c = self.child.take().unwrap();
        // SAFETY: signal to our own child.
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
        wait_for("daemon exit", || c.try_wait().unwrap())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub struct Client {
    w: Option<Box<dyn Write + Send>>,
    rx: Receiver<Value>,
    notifications: VecDeque<Value>,
    responses: HashMap<String, Value>,
    next: u64,
    child: Option<Child>,
    /// While true the reader thread stops reading (a "slow" client).
    paused: Arc<(Mutex<bool>, Condvar)>,
}

impl Client {
    fn new(w: Box<dyn Write + Send>, mut r: Box<dyn Read + Send>, child: Option<Child>) -> Client {
        let (tx, rx) = channel();
        let paused = Arc::new((Mutex::new(false), Condvar::new()));
        let gate = paused.clone();
        std::thread::spawn(move || loop {
            {
                let (m, cv) = &*gate;
                let mut p = m.lock().unwrap();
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
            w: Some(w),
            rx,
            notifications: VecDeque::new(),
            responses: HashMap::new(),
            next: 1,
            child,
            paused,
        }
    }

    /// Stops reading from the connection (at most one more frame is read).
    pub fn pause_reading(&self) {
        *self.paused.0.lock().unwrap() = true;
    }

    pub fn resume_reading(&self) {
        *self.paused.0.lock().unwrap() = false;
        self.paused.1.notify_all();
    }

    pub fn send_raw(&mut self, v: &Value) {
        let bytes = encode_frame(&serde_json::to_vec(v).unwrap()).unwrap();
        let w = self.w.as_mut().expect("open");
        w.write_all(&bytes).unwrap();
        w.flush().unwrap();
    }

    /// Sends a request, returns its id.
    pub fn send(&mut self, method: &str, params: Value) -> String {
        self.send_with(method, params, None)
    }

    pub fn send_with(&mut self, method: &str, params: Value, caller: Option<Value>) -> String {
        let id = format!("r{}", self.next);
        self.next += 1;
        let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Some(c) = caller {
            req["caller"] = c;
        }
        self.send_raw(&req);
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

    /// Waits for the response to `id`.
    pub fn response(&mut self, id: &str) -> Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(v) = self.responses.remove(id) {
                return v;
            }
            assert!(self.pump(deadline), "timed out waiting for response {id}");
        }
    }

    pub fn call_with(&mut self, method: &str, params: Value, caller: Option<Value>) -> Value {
        let id = self.send_with(method, params, caller);
        self.response(&id)
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        self.call_with(method, params, None)
    }

    pub fn ok(&mut self, method: &str, params: Value) -> Value {
        let r = self.call(method, params);
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    pub fn err(&mut self, method: &str, params: Value) -> Value {
        let r = self.call(method, params);
        assert!(
            r.get("result").is_none(),
            "{method} unexpectedly succeeded: {r}"
        );
        r["error"].clone()
    }

    pub fn hello(&mut self) -> Value {
        self.ok(
            "session.hello",
            json!({"protocols": {"catalog": [1, 1], "terminal": [1, 1], "agent": [1, 1]},
                   "device_id": "dev-test", "client": {"platform": "test", "version": "0"}}),
        )
    }

    /// Waits for the next notification matching `pred` (others stay queued).
    pub fn notification_where(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        self.try_notification_where(TIMEOUT, pred)
            .expect("timed out waiting for a notification")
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

    /// The next notification in arrival order (responses are kept for
    /// `response`), or `None` after `timeout`.
    pub fn next_notification(&mut self, timeout: Duration) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(n) = self.notifications.pop_front() {
                return Some(n);
            }
            if !self.pump(deadline) {
                return None;
            }
        }
    }

    /// Next `watch.event` of `watch_id`.
    pub fn watch_event(&mut self, watch_id: &str) -> WatchEvent {
        let n = self.notification_where(|n| {
            n["method"] == "watch.event" && n["params"]["watch_id"] == watch_id
        });
        serde_json::from_value(n["params"].clone()).unwrap()
    }

    pub fn close(&mut self) {
        self.w = None;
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

/// A client-side copy of one machine's catalog, maintained from a watch.
pub struct Mirror {
    pub machine_id: String,
    pub watch_id: String,
    pub seq: u64,
    pub state: CatalogState,
}

impl Mirror {
    pub fn watch(c: &mut Client, machine_id: &str) -> Mirror {
        let r = c.ok("catalog.watch", json!({"machine_id": machine_id}));
        assert_eq!(r["seq"], "0");
        let snap: CatalogSnapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
        Mirror {
            machine_id: machine_id.to_owned(),
            watch_id: r["watch_id"].as_str().unwrap().to_owned(),
            seq: 0,
            state: CatalogState::from_snapshot(snap).unwrap(),
        }
    }

    /// Applies the next event, which must be a patch with the next seq.
    pub fn next_patch(&mut self, c: &mut Client) -> CatalogPatch {
        let ev = c.watch_event(&self.watch_id);
        let seq = ev.seq.to_u64().unwrap();
        assert_eq!(seq, self.seq + 1, "seq must increase by one");
        self.seq = seq;
        match ev.typed().unwrap() {
            WatchEventData::CatalogPatch(p) => {
                assert_eq!(&p.base_revision, self.state.revision(), "patch base");
                self.state.apply_patch(&p).unwrap();
                p
            }
            other => panic!("expected a patch, got {other:?}"),
        }
    }

    /// Applies patches until `pred` holds.
    pub fn until(&mut self, c: &mut Client, pred: impl Fn(&CatalogState) -> bool) {
        while !pred(&self.state) {
            self.next_patch(c);
        }
    }

    /// The daemon's `catalog.get` equals this mirror once it has caught up.
    pub fn assert_matches_get(&mut self, c: &mut Client) {
        loop {
            let r = c.ok("catalog.get", json!({"machine_id": self.machine_id}));
            let snap: CatalogSnapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
            if &snap.revision == self.state.revision() {
                let normalized = CatalogState::from_snapshot(snap).unwrap().to_snapshot();
                assert_eq!(normalized, self.state.to_snapshot());
                return;
            }
            self.next_patch(c);
        }
    }

    pub fn runtime(&self, session: &str) -> Runtime {
        self.state
            .runtimes()
            .find(|r| r.session_name == session)
            .unwrap_or_else(|| panic!("no runtime {session}"))
            .clone()
    }
}

/// Hello + machine id.
pub fn hello_machine(c: &mut Client) -> String {
    c.hello()["machine_id"].as_str().unwrap().to_owned()
}

/// `command.submit` params for a management command.
pub fn submit_params(
    machine: &str,
    rt: &Runtime,
    command_id: &str,
    kind: &str,
    input: Value,
) -> Value {
    json!({
        "machine_id": machine,
        "command_id": command_id,
        "kind": kind,
        "target": {"runtime_id": rt.id},
        "preconditions": {"runtime_epoch": rt.epoch},
        "input": input,
    })
}

/// Submits and returns the command record (asserting the call succeeded).
pub fn submit(c: &mut Client, machine: &str, rt: &Runtime, kind: &str, input: Value) -> Value {
    let id = unique("cmd");
    c.ok(
        "command.submit",
        submit_params(machine, rt, &id, kind, input),
    )
}

/// Business error code of a JSON-RPC error object.
pub fn code(err: &Value) -> &str {
    err["data"]["code"].as_str().unwrap_or("<none>")
}

/// Native → public lookups through the mirror (by native label/title etc.)
pub fn ws_by_label<'a>(
    m: &'a Mirror,
    rt: &str,
    label: &str,
) -> &'a yahui_protocol::catalog::Workspace {
    m.state
        .workspaces()
        .find(|w| w.runtime_id.as_str() == rt && w.label == label)
        .unwrap_or_else(|| panic!("no workspace {label}"))
}
