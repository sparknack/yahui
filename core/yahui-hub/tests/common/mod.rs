//! Test harness: fake-backend source daemons, hub processes and clients,
//! all under one temp dir, all local (no ssh, no docker). Every wait is on
//! a condition with a timeout. Processes are killed on drop; logs of a
//! failing test are printed.
//!
//! The `yahui-gateway` binary is taken from the same target directory as
//! the test executable; `cargo test --workspace` builds it.

#![allow(dead_code)]

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use yahui_client::{Client, ClientOptions, ConnectOptions, Invite};
use yahui_protocol::catalog::CatalogState;
use yahui_protocol::frame::{read_message, write_message};

pub const TIMEOUT: Duration = Duration::from_secs(20);

/// How long a move nothing in the catalog shows (no agent or status change)
/// takes to reach the capabilities at most: the source probes a settled
/// binding again only once its last probe is the recheck interval (30 s)
/// old, at the next bind tick (2 s). A send is refused at once all the same:
/// its admission proves the binding afresh.
pub const SETTLED_RECHECK: Duration = Duration::from_secs(45);

pub fn bin(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    // The binary sits in target/<profile>/, some levels above the test
    // executable; how many depends on the Cargo version's build layout.
    exe.ancestors()
        .skip(1)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| {
            panic!(
                "{name} not found above {}: build it first (`cargo test --workspace` does)",
                exe.display()
            )
        })
}

pub fn gateway() -> PathBuf {
    bin("yahui-gateway")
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

/// Polls `f` until it returns `Some` (sync).
pub fn wait_sync<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until a hub (`child`) logs "hub listening for devices" in `log`
/// after byte `from`, and returns the `bound=` address of that line. The
/// line comes after the listener is bound and listening (and after the
/// hub's state is set up). Panics at once if the hub exits first.
pub fn wait_listening(child: &mut Child, log: &Path, from: u64) -> SocketAddr {
    wait_sync("hub listening", || {
        if let Some(st) = child.try_wait().unwrap() {
            panic!("hub exited before listening: {st}");
        }
        listening_addr(log, from)
    })
}

fn listening_addr(log: &Path, from: u64) -> Option<SocketAddr> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(log).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    // Whole lines only: the hub may be writing the last one.
    text.split_inclusive('\n')
        .filter(|l| l.ends_with('\n') && l.contains("hub listening for devices"))
        .find_map(|l| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix("bound="))?
                .parse()
                .ok()
        })
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The temp root of one test; prints every log in it if the test fails.
pub struct World {
    pub dir: TempDir,
}

impl World {
    pub fn new() -> World {
        World {
            dir: tempfile::Builder::new().prefix("yhub").tempdir().unwrap(),
        }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub fn source(&self, name: &str) -> Src {
        Src::new(self.root(), name, Vec::new())
    }

    pub fn source_env(&self, name: &str, env: &[(&str, &str)]) -> Src {
        Src::new(
            self.root(),
            name,
            env.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    /// A hub whose own machine is `local` and whose static config lists `remotes`.
    pub fn hub(&self, name: &str, local: &Src, remotes: &[&Src]) -> HubProc {
        HubProc::new(self.root(), name, local, remotes)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if std::env::var_os("YAHUI_TEST_KEEP").is_some() {
            eprintln!("keeping {}", self.dir.path().display());
            let d = std::mem::replace(&mut self.dir, tempfile::tempdir().unwrap());
            let _ = d.keep();
        }
        if std::thread::panicking() {
            let mut logs: Vec<_> = walk(self.dir.path())
                .into_iter()
                .filter(|p| p.extension().is_some_and(|e| e == "log"))
                .collect();
            logs.sort();
            for l in logs {
                let text = std::fs::read_to_string(&l).unwrap_or_default();
                let tail: Vec<&str> = text.lines().rev().take(80).collect();
                eprintln!("===== {} (tail) =====", l.display());
                for line in tail.into_iter().rev() {
                    eprintln!("{line}");
                }
            }
        }
    }
}

fn walk(p: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// One machine: a source daemon with the fake backend, run as our child.
pub struct Src {
    pub name: String,
    pub dir: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
    pub socket: PathBuf,
    pub world: PathBuf,
    /// While this file exists the machine's bridge refuses to connect
    /// (plays "host unreachable" so that it does not auto-start the daemon).
    pub down: PathBuf,
    env: Vec<(String, String)>,
    child: Option<Child>,
    machine_id: Option<String>,
}

impl Src {
    fn new(root: &Path, name: &str, env: Vec<(String, String)>) -> Src {
        let dir = root.join(format!("src-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        Src {
            name: name.to_owned(),
            state: dir.join("state"),
            cache: dir.join("cache"),
            socket: dir.join("run/s.sock"),
            world: dir.join("world.json"),
            down: dir.join("DOWN"),
            dir,
            env,
            child: None,
            machine_id: None,
        }
    }

    pub fn args(&self) -> Vec<String> {
        [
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
        .collect()
    }

    /// Starts the daemon (our child) and waits for its socket.
    pub fn start(mut self) -> Src {
        self.spawn();
        self
    }

    fn spawn(&mut self) {
        let _ = std::fs::remove_file(&self.down);
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("daemon.log"))
            .unwrap();
        let mut cmd = Command::new(gateway());
        cmd.arg("source")
            .args(self.args())
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
        let socket = self.socket.clone();
        wait_sync("source socket", || {
            if let Some(st) = child.try_wait().unwrap() {
                panic!("source exited early: {st}");
            }
            UnixStream::connect(&socket).ok()
        });
        self.child = Some(child);
        let id = self.call("session.hello", hello_params())["machine_id"]
            .as_str()
            .unwrap()
            .to_owned();
        if let Some(prev) = &self.machine_id {
            assert_eq!(prev, &id, "machine identity must survive a restart");
        }
        self.machine_id = Some(id);
    }

    /// Kills the daemon and keeps the machine unreachable until [`Src::restart`].
    pub fn kill(&mut self) {
        std::fs::write(&self.down, b"").unwrap();
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Starts the daemon again after [`Src::kill`]. A daemon still running
    /// holds the state lock, so a second one would exit at once while the
    /// old socket kept answering: nothing would have restarted.
    pub fn restart(&mut self) {
        assert!(self.child.is_none(), "restart {}: kill it first", self.name);
        self.spawn();
    }

    pub fn machine_id(&self) -> String {
        self.machine_id.clone().unwrap()
    }

    /// The bridge argv a hub uses for this machine (a plain local bridge).
    pub fn bridge(&self) -> Vec<String> {
        let args: Vec<String> = self.args().iter().map(|a| sh_quote(a)).collect();
        vec![
            "sh".into(),
            "-c".into(),
            format!(
                "if [ -e {down} ]; then echo 'machine {name} is down' >&2; exit 1; fi; exec {bin} bridge {args}",
                down = sh_quote(self.down.to_str().unwrap()),
                name = self.name,
                bin = sh_quote(gateway().to_str().unwrap()),
                args = args.join(" ")
            ),
        ]
    }

    /// A one-shot request on the source's own socket (hello first). Used for
    /// the `fake.*` control methods and to read the source directly.
    pub fn call(&self, method: &str, params: Value) -> Value {
        let mut s = UnixStream::connect(&self.socket).unwrap();
        s.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut send = |id: &str, m: &str, p: Value| {
            write_message(
                &mut s,
                &json!({"jsonrpc": "2.0", "id": id, "method": m, "params": p}),
            )
            .unwrap();
        };
        if method == "session.hello" {
            send("x", method, params);
        } else {
            send("h", "session.hello", hello_params());
            send("x", method, params);
        }
        loop {
            let v: Value = read_message(&mut s).unwrap().expect("source closed");
            if v["id"] == "x" {
                if let Some(e) = v.get("error") {
                    panic!("{method} failed on {}: {e}", self.name);
                }
                return v["result"].clone();
            }
        }
    }

    pub fn catalog(&self) -> CatalogState {
        let r = self.call("catalog.get", json!({"machine_id": self.machine_id()}));
        CatalogState::from_snapshot(serde_json::from_value(r["snapshot"].clone()).unwrap()).unwrap()
    }

    /// Applies a management command with native IDs as an external client would.
    pub fn apply(&self, kind: &str, input: Value) -> Value {
        self.call(
            "fake.apply",
            json!({"session": "main", "kind": kind, "input": input}),
        )
    }

    pub fn daemon_pid(&self) -> Option<i32> {
        std::fs::read_to_string(self.state.join("lock"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

impl Drop for Src {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.down, b"");
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        // A daemon a bridge may have started (detached, not our child).
        if let Some(pid) = self.daemon_pid() {
            if alive(pid) {
                // SAFETY: plain signal to a process of this test.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }
}

pub fn hello_params() -> Value {
    json!({"protocols": {"catalog": [1, 1]}, "device_id": "test",
           "client": {"platform": "test", "version": "0"}})
}

/// A hub process (`yahui-gateway hub run`).
pub struct HubProc {
    pub name: String,
    pub dir: PathBuf,
    pub state: PathBuf,
    /// The device port the first start got; later starts ask for it again.
    port: Option<u16>,
    pub config: PathBuf,
    pub local_bridge: Vec<String>,
    pub local_label: String,
    pub extra: Vec<String>,
    /// `--herdr-endpoints` / `--hc-socket` (default `off`: isolated from the host).
    pub herdr: String,
    pub hc: String,
    child: Option<Child>,
}

impl HubProc {
    fn new(root: &Path, name: &str, local: &Src, remotes: &[&Src]) -> HubProc {
        let dir = root.join(format!("hub-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("machines.json");
        let machines: Vec<Value> = remotes
            .iter()
            .map(|s| json!({"label": s.name, "bridge_command": s.bridge()}))
            .collect();
        std::fs::write(&config, json!({ "machines": machines }).to_string()).unwrap();
        HubProc {
            name: name.to_owned(),
            state: dir.join("state"),
            port: None,
            config,
            local_bridge: local.bridge(),
            local_label: local.name.clone(),
            dir,
            extra: Vec::new(),
            herdr: "off".into(),
            hc: "off".into(),
            child: None,
        }
    }

    pub fn arg(mut self, a: &str) -> HubProc {
        self.extra.push(a.to_owned());
        self
    }

    /// The address devices dial; known once the hub has started.
    pub fn addr(&self) -> String {
        let port = self
            .port
            .unwrap_or_else(|| panic!("hub {}: no address before its first start", self.name));
        format!("127.0.0.1:{port}")
    }

    pub fn start(mut self) -> HubProc {
        self.spawn();
        self
    }

    /// Starts the hub and waits until it listens. The first start takes
    /// port 0 (the system picks the port); later starts ask for that port
    /// again, since devices of the test hold the address.
    pub fn spawn(&mut self) {
        let log_path = self.dir.join("hub.log");
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .unwrap();
        let from = log.metadata().unwrap().len();
        let listen = format!("127.0.0.1:{}", self.port.unwrap_or(0));
        let mut cmd = Command::new(gateway());
        cmd.args(["hub", "run", "--state-dir"])
            .arg(&self.state)
            .args(["--listen", &listen])
            .args([
                "--local-bridge",
                &serde_json::to_string(&self.local_bridge).unwrap(),
            ])
            .args(["--local-label", &self.local_label])
            .arg("--machines-config")
            .arg(&self.config)
            .args(["--herdr-endpoints", &self.herdr, "--hc-socket", &self.hc])
            .args(["--poll-interval-ms", "200", "--backoff-base-ms", "50"])
            .args(["--backoff-max-ms", "400", "--log-level", "debug"])
            .args(&self.extra)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        // Held before the wait, so that a hub that never gets ready is
        // killed with the test.
        let child = self.child.insert(cmd.spawn().unwrap());
        let bound = wait_listening(child, &log_path, from);
        self.port = Some(bound.port());
    }

    /// SIGKILL: the hub vanishes without any goodbye.
    pub fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// SIGTERM and wait for a clean exit.
    pub fn terminate(&mut self) -> std::process::ExitStatus {
        let mut c = self.child.take().unwrap();
        // SAFETY: signal to our own child.
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
        wait_sync("hub exit", || c.try_wait().unwrap())
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|c| c.id())
    }

    fn cli(&self, args: &[&str]) -> Value {
        let out = Command::new(gateway())
            .arg("hub")
            .args(args)
            .arg("--state-dir")
            .arg(&self.state)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "hub {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// A device registered by its public key (the command-line route; a
    /// phone pairs with a code instead, tests/pairing.rs), with the
    /// credential a client keeps.
    pub fn device(&self, name: &str, permission: &str) -> Invite {
        // The harness route (`--generate-key`):
        // the whole credential on stdout, the public key in the hub's state.
        let v = self.cli(&[
            "device",
            "add",
            "--name",
            name,
            "--permission",
            permission,
            "--generate-key",
            "--address",
            &self.addr(),
        ]);
        let invite: Invite = serde_json::from_value(v).unwrap();
        let raw = std::fs::read_to_string(self.state.join("devices.json")).unwrap();
        assert!(
            !raw.contains(&invite.device_key),
            "only the public key is stored"
        );
        invite
    }

    /// The device of `like` (its key) registered on this hub too: one
    /// device paired with two hubs.
    pub fn device_like(&self, name: &str, permission: &str, like: &Invite) -> Invite {
        let key = yahui_client::DeviceKey::from_base64(&like.device_key).unwrap();
        let v = self.cli(&[
            "device",
            "add",
            "--name",
            name,
            "--permission",
            permission,
            "--public-key",
            &key.public_key_base64(),
            "--address",
            &self.addr(),
        ]);
        let mut invite = like.clone();
        invite.gateway_id = v["gateway_id"].as_str().unwrap().to_owned();
        invite.cert_sha256 = v["cert_sha256"].as_str().unwrap().to_owned();
        invite.addresses = vec![self.addr()];
        invite.device_id = v["device_id"].as_str().unwrap().to_owned();
        invite
    }

    pub fn revoke(&self, id: &str) {
        self.cli(&["device", "revoke", id]);
    }

    pub fn devices(&self) -> Value {
        self.cli(&["device", "list"])
    }

    pub fn info(&self) -> Value {
        self.cli(&["info"])
    }
}

impl Drop for HubProc {
    fn drop(&mut self) {
        self.kill();
    }
}

pub fn fast_options() -> ClientOptions {
    ClientOptions {
        connect: ConnectOptions {
            timeout: Duration::from_secs(3),
            ..ConnectOptions::default()
        },
        reconnect_base: Duration::from_millis(50),
        reconnect_max: Duration::from_millis(400),
        command_poll: Duration::from_millis(100),
        resync_retry: Duration::from_millis(100),
        discovery_limit: Duration::from_secs(3),
        ..ClientOptions::default()
    }
}

pub fn client(invites: Vec<Invite>) -> Client {
    Client::start(invites, fast_options())
}

/// Waits until the client lists exactly `ids` (as a set), all reachable.
pub async fn wait_machines(c: &Client, ids: &[String]) {
    let want: BTreeSet<String> = ids.iter().cloned().collect();
    let ok = c
        .wait_for(TIMEOUT, |c| {
            let ms = c.machines();
            let got: BTreeSet<String> = ms.iter().map(|m| m.id.to_string()).collect();
            (got == want && ms.iter().all(|m| m.reachable)).then_some(())
        })
        .await;
    assert!(
        ok.is_some(),
        "expected machines {want:?}, got {:?}",
        c.machines()
            .iter()
            .map(|m| (m.label.clone(), m.reachable))
            .collect::<Vec<_>>()
    );
}

/// Waits until `hub` lists every machine of `ids` online (through a
/// throwaway client of its own). Routes are sticky: a client that starts
/// while the first hub's link to a machine is still connecting settles on
/// another hub and stays there, so tests that expect a start on the first
/// hub wait for this before starting clients.
pub async fn wait_hub_online(hub: &HubProc, ids: &[String]) {
    let probe = client(vec![hub.device("probe", "read")]);
    wait_machines(&probe, ids).await;
    probe.shutdown();
}

/// Waits for the catalog of `m` to satisfy `f` (with a live watch).
pub async fn wait_catalog(
    c: &Client,
    m: &str,
    what: &str,
    f: impl Fn(&yahui_client::CatalogView) -> bool,
) -> yahui_client::CatalogView {
    let id = yahui_protocol::MachineId::from(m);
    c.watch_catalog(&id);
    match c
        .wait_for(TIMEOUT, |c| c.catalog(&id).filter(|v| !v.stale && f(v)))
        .await
    {
        Some(v) => v,
        None => panic!(
            "timed out waiting for catalog of {m}: {what}; now {:?}",
            c.catalog(&id)
                .map(|v| (v.hub, v.stale, v.state.revision().clone()))
        ),
    }
}

/// All entity IDs of a catalog, by kind.
pub fn entity_ids(s: &CatalogState) -> BTreeSet<String> {
    let mut v = BTreeSet::new();
    v.extend(s.runtimes().map(|x| format!("rt:{}", x.id)));
    v.extend(s.workspaces().map(|x| format!("ws:{}", x.id)));
    v.extend(s.tabs().map(|x| format!("tab:{}", x.id)));
    v.extend(s.panes().map(|x| format!("pane:{}", x.id)));
    v.extend(s.terminals().map(|x| format!("term:{}", x.id)));
    v
}

pub fn ws_label(s: &CatalogState, label: &str) -> bool {
    s.workspaces().any(|w| w.label == label)
}

/// A tab of runtime `rt` (IDs are opaque, so "the first tab" may belong to
/// another runtime).
pub fn tab_of(
    s: &CatalogState,
    rt: &yahui_protocol::catalog::Runtime,
) -> yahui_protocol::catalog::Tab {
    s.tabs()
        .find(|t| {
            s.workspace(t.workspace_id.as_str())
                .is_some_and(|w| w.runtime_id == rt.id)
        })
        .expect("a tab of the runtime")
        .clone()
}

// ---------------------------------------------------------------------------
// Terminal views (fake sessions: `main` serves stream views, `lite` rendered
// views; native IDs of the seed world: main tab-1 "edit" (term-1 | term-2),
// tab-2 "run" (term-3); lite tab-1 "1" (term-1)).

/// A tab of the runtime whose session is `session`, by label.
pub fn tab_by_label(s: &CatalogState, session: &str, label: &str) -> yahui_protocol::TabId {
    let rt = s
        .runtimes()
        .find(|r| r.session_name == session)
        .unwrap_or_else(|| panic!("no runtime {session}"))
        .id
        .clone();
    s.tabs()
        .find(|t| {
            t.label == label
                && s.workspace(t.workspace_id.as_str())
                    .is_some_and(|w| w.runtime_id == rt)
        })
        .unwrap_or_else(|| panic!("no tab {label} in {session}"))
        .id
        .clone()
}

/// Public terminal IDs of a tab, in layout order.
pub fn tab_terminals(
    s: &CatalogState,
    tab: &yahui_protocol::TabId,
) -> Vec<yahui_protocol::TerminalId> {
    s.tab(tab.as_str())
        .unwrap()
        .pane_ids
        .iter()
        .filter_map(|p| {
            s.pane(p.as_str())
                .and_then(|p| p.content.terminal_id().cloned())
        })
        .collect()
}

/// Opens an 80x24 view of a tab (by session and label) of machine `m`.
pub async fn open_tab(
    c: &Client,
    m: &str,
    session: &str,
    label: &str,
) -> (yahui_client::View, Vec<yahui_protocol::TerminalId>) {
    let id = yahui_protocol::MachineId::from(m);
    let cat = wait_catalog(c, m, "catalog for a view", |_| true).await;
    let tab = tab_by_label(&cat.state, session, label);
    let terms = tab_terminals(&cat.state, &tab);
    let v = c
        .open_view(&id, yahui_client::Target::Tab(tab), 80, 24, light_theme(), TIMEOUT)
        .await
        .unwrap_or_else(|e| panic!("open {session}/{label} on {m}: {e}"));
    (v, terms)
}

/// A light terminal theme, as a client opens a view with.
pub fn light_theme() -> yahui_protocol::terminal::Theme {
    yahui_protocol::terminal::Theme {
        appearance: "light".into(),
        foreground: "#24292f".into(),
        background: "#ffffff".into(),
        palette: vec!["#24292f".into(); 16],
    }
}

/// The open fake views of a source.
pub fn fake_views(s: &Src) -> Vec<Value> {
    s.call("fake.views", json!({}))["views"]
        .as_array()
        .unwrap()
        .clone()
}

/// Waits until the source has exactly `n` open views.
pub fn wait_fake_views(s: &Src, n: usize) {
    wait_sync(&format!("{n} open views on {}", s.name), || {
        (fake_views(s).len() == n).then_some(())
    });
}

/// Takes events until the library reopened the view by itself (a
/// `Reset { reopened: true }`, its recovery count above `before`) and every
/// member has a frame again. Panics when the view ends instead. Returns the
/// reason of the last recovery.
pub async fn wait_reopened(v: &mut yahui_client::View, before: u64) -> String {
    let deadline = Instant::now() + TIMEOUT;
    let mut saw_reset = false;
    while !saw_reset {
        let left = deadline.saturating_duration_since(Instant::now());
        match v.next_event(left).await {
            Some(yahui_client::ViewEvent::Reset { reopened: true, .. }) => saw_reset = true,
            Some(yahui_client::ViewEvent::Closed { code, message }) => {
                panic!("the view ended instead of reopening: {code}: {message}")
            }
            Some(_) => {}
            None => panic!("the view was not reopened in time"),
        }
    }
    let r = v.recoveries();
    assert!(r.count > before, "{r:?}");
    let ids: Vec<String> = v
        .members()
        .iter()
        .map(|m| m.terminal_id.0.clone())
        .collect();
    for t in ids {
        v.wait_ready(&t, TIMEOUT)
            .await
            .unwrap_or_else(|e| panic!("no frame of {t} after the reopen: {e}"));
    }
    r.last_reason.unwrap_or_default()
}

/// Takes events until the view is being reopened (or panics).
pub async fn wait_recovering(v: &mut yahui_client::View) {
    let deadline = Instant::now() + TIMEOUT;
    while !v.recovering() {
        assert!(
            Instant::now() < deadline,
            "the view did not start reopening"
        );
        v.drain();
        assert!(v.closed().is_none(), "{:?}", v.closed());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
