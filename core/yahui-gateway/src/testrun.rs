//! `yahui-gateway testrun …`: Test Run, the app's developer window.
//!
//! - `testrun hub --home DIR`: a hub on `DIR/run/hub.sock` only (the
//!   owner's local socket: no TCP, no devices, no relay) whose one machine,
//!   "Test Run", is a fake source (`--backend fake --testrun-home`) playing
//!   recordings into the test home `DIR/home`, which is that source's
//!   `$HOME`. Nothing outside DIR is read or written for it. It prints one
//!   JSON line, `{"event":"ready","gateway_id","socket","source_socket",
//!   "machine_id","home","version"}` or `{"event":"error","code","message"}`,
//!   serves until its stdin closes or SIGTERM, then stops its source. DIR
//!   stays; the caller removes it.
//! - `testrun ctl --home DIR METHOD [PARAMS]`: one `fake.testrun.METHOD`
//!   call on DIR's source; prints the result on one line, or
//!   `{"error":{"code","message",…}}` and exits 1.
//! - `testrun watch --home DIR`: the player's state now and one line per
//!   change (`fake.testrun.wait`), until stdin closes.
//!
//! Layout of DIR (short: its sockets must fit a Unix socket address):
//! - `home/`: the test home (the agents' files; Test Run's marker);
//! - `source/`, `cache/`: the source's state (identity, journal, log) and
//!   cache;
//! - `hub/`: the hub's identity;
//! - `run/hub.sock`, `run/source.sock`, `run/testrun.lock` (one hub per DIR);
//! - `machines.json`: the hub's machine list (one entry).

use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use yahui_protocol::frame::{read_message, write_message};
use yahui_testrun::sink::MARKER;
use yahui_testrun::FsSink;

/// Variables that would point the source or the agents' readers away from
/// the test home; the source runs without them (and with `HOME` = the test
/// home).
const CLEARED_ENV: &[&str] = &[
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "PI_CODING_AGENT_DIR",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
];

/// Longest socket path (`sun_path` is 104 bytes on macOS, with its NUL).
const MAX_SOCKET_PATH: usize = 103;

const SOURCE_START: Duration = Duration::from_secs(15);
const HUB_START: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

struct Dir {
    root: PathBuf,
}

impl Dir {
    fn home(&self) -> PathBuf {
        self.root.join("home")
    }
    fn source_state(&self) -> PathBuf {
        self.root.join("source")
    }
    fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
    fn hub_state(&self) -> PathBuf {
        self.root.join("hub")
    }
    fn run(&self) -> PathBuf {
        self.root.join("run")
    }
    fn hub_socket(&self) -> PathBuf {
        self.run().join("hub.sock")
    }
    fn source_socket(&self) -> PathBuf {
        self.run().join("source.sock")
    }
    fn machines(&self) -> PathBuf {
        self.root.join("machines.json")
    }

    /// An existing Test Run DIR (for `ctl` and `watch`).
    fn existing(p: &Path) -> Result<Dir, Value> {
        let root = std::fs::canonicalize(p).map_err(|e| err("no_home", format!("{}: {e}", p.display())))?;
        let d = Dir { root };
        if !d.home().join(MARKER).is_file() {
            return Err(err("no_home", format!("{} is not a Test Run folder", p.display())));
        }
        Ok(d)
    }

    /// The source's options after `bridge` / `source`.
    fn source_args(&self, log_level: Option<&str>) -> Vec<String> {
        let s = |p: PathBuf| p.to_string_lossy().into_owned();
        let mut v = vec![
            "--backend".into(),
            "fake".into(),
            "--testrun-home".into(),
            s(self.home()),
            "--state-dir".into(),
            s(self.source_state()),
            "--cache-dir".into(),
            s(self.cache()),
            "--socket".into(),
            s(self.source_socket()),
        ];
        if let Some(l) = log_level {
            v.extend(["--log-level".into(), l.into()]);
        }
        v
    }

    /// The machine's bridge command: this binary's `bridge` with the test
    /// home as `HOME` and the agents' other locations unset.
    fn bridge_command(&self, log_level: Option<&str>) -> Vec<String> {
        let mut v: Vec<String> = vec!["/usr/bin/env".into()];
        for k in CLEARED_ENV {
            v.extend(["-u".into(), (*k).into()]);
        }
        v.push(format!("HOME={}", self.home().display()));
        v.push(yahui_hub::discovery::SELF_PLACEHOLDER.into());
        v.push("bridge".into());
        v.extend(self.source_args(log_level));
        v
    }
}

fn err(code: &str, message: impl Into<String>) -> Value {
    json!({"code": code, "message": message.into()})
}

/// Prints one JSON line.
fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

/// Prepares DIR: made 0700 (refused when it holds anything but an earlier
/// Test Run), the test home with its marker.
fn prepare(p: &Path) -> Result<Dir, Value> {
    if p.exists() {
        let m = std::fs::metadata(p).map_err(|e| err("bad_home", format!("{}: {e}", p.display())))?;
        if !m.is_dir() {
            return Err(err("bad_home", format!("{} is not a folder", p.display())));
        }
        let empty = std::fs::read_dir(p).map_err(|e| err("bad_home", format!("{}: {e}", p.display())))?.next().is_none();
        if !empty && !p.join("home").join(MARKER).is_file() {
            return Err(err("bad_home", format!("{} is not empty and not a Test Run folder", p.display())));
        }
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| err("bad_home", format!("{}: {e}", p.display())))?;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    let root = std::fs::canonicalize(p).map_err(|e| err("bad_home", format!("{}: {e}", p.display())))?;
    let d = Dir { root };
    for s in [d.hub_socket(), d.source_socket()] {
        if s.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(err("path_too_long", format!("{} is longer than {MAX_SOCKET_PATH} bytes; use a shorter folder", s.display())));
        }
    }
    for x in [d.run(), d.source_state(), d.cache(), d.hub_state()] {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&x)
            .map_err(|e| err("bad_home", format!("{}: {e}", x.display())))?;
    }
    FsSink::prepare(&d.home()).map_err(|e| err("bad_home", format!("{}: {e}", d.home().display())))?;
    Ok(d)
}

fn write_machines(d: &Dir, log_level: Option<&str>) -> Result<(), String> {
    let file = json!({"machines": [{
        "id": "testrun",
        "label": "Test Run",
        "transport": "local",
        "bridge_command": d.bridge_command(log_level),
    }]});
    let p = d.machines();
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(&serde_json::to_vec_pretty(&file).expect("serializes"))
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// Starts the source as the bridge would (detached, the same options and
/// environment) and waits until it answers; its machine id.
fn start_source(d: &Dir, log_level: Option<&str>) -> Result<String, Value> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(d.source_state().join("source.log"))
        .map_err(|e| err("source_failed", e.to_string()))?;
    let exe = std::env::current_exe().map_err(|e| err("source_failed", e.to_string()))?;
    let mut cmd = Command::new(exe);
    cmd.arg("source")
        .args(d.source_args(log_level))
        .env("HOME", d.home())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    for k in CLEARED_ENV {
        cmd.env_remove(k);
    }
    crate::bridge::spawn_detached(cmd).map_err(|e| err("source_failed", e.to_string()))?;
    let deadline = Instant::now() + SOURCE_START;
    loop {
        match hello(&d.source_socket()) {
            Ok((_, id)) => return Ok(id),
            Err(e) if Instant::now() >= deadline => {
                return Err(err(
                    "source_failed",
                    format!("the Test Run source did not start ({}); see {}", e["message"].as_str().unwrap_or(""), d.source_state().join("source.log").display()),
                ))
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// `testrun hub --home DIR`.
pub fn hub(home: &Path, log_level: Option<&str>) -> ExitCode {
    let fail = |e: Value| {
        emit(json!({"event": "error", "code": e["code"], "message": e["message"]}));
        ExitCode::FAILURE
    };
    let d = match prepare(home) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    yahui_hub::cli::init_logging(log_level);
    // One hub per DIR.
    let lock_path = d.run().join("testrun.lock");
    let lock = match std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&lock_path) {
        Ok(f) => f,
        Err(e) => return fail(err("hub_failed", format!("{}: {e}", lock_path.display()))),
    };
    // SAFETY: valid fd.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return fail(err("already_running", format!("a Test Run hub already runs in {}", d.root.display())));
    }
    // A source an earlier hub here left running (it was killed).
    let _ = crate::daemonctl::stop(&d.source_state(), Duration::from_secs(5));
    if let Err(e) = write_machines(&d, log_level) {
        return fail(err("hub_failed", e));
    }
    let machine_id = match start_source(&d, log_level) {
        Ok(id) => id,
        Err(e) => {
            let _ = crate::daemonctl::stop(&d.source_state(), Duration::from_secs(5));
            return fail(e);
        }
    };
    let gateway_id = match yahui_hub::store::HubStore::open(&d.hub_state()) {
        Ok(s) => s.gateway_id().to_owned(),
        Err(e) => {
            let _ = crate::daemonctl::stop(&d.source_state(), Duration::from_secs(5));
            return fail(err("hub_failed", e.to_string()));
        }
    };
    let mut cfg = yahui_hub::HubConfig::new(d.hub_state(), "127.0.0.1:0".parse().expect("valid"));
    cfg.listen = None;
    cfg.listen_unix = Some(d.hub_socket());
    cfg.version = crate::version();
    cfg.hub_name = "Test Run".into();
    cfg.poll_interval = Duration::from_millis(1000);
    cfg.providers = vec![Arc::new(yahui_hub::discovery::StaticFileProvider::new(d.machines(), None))];

    // `ready` once the hub's socket answers; `error` if the hub ends first.
    let said = Arc::new(AtomicBool::new(false));
    {
        let said = said.clone();
        let socket = d.hub_socket();
        let ready = json!({"event": "ready", "gateway_id": gateway_id, "socket": socket,
                           "source_socket": d.source_socket(), "machine_id": machine_id,
                           "home": d.home(), "version": crate::version()});
        std::thread::spawn(move || {
            let deadline = Instant::now() + HUB_START;
            while Instant::now() < deadline {
                if UnixStream::connect(&socket).is_ok() {
                    if !said.swap(true, Ordering::SeqCst) {
                        emit(ready);
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if !said.swap(true, Ordering::SeqCst) {
                emit(json!({"event": "error", "code": "hub_failed", "message": "the Test Run hub did not open its socket"}));
                // SAFETY: a signal to this process: the hub shuts down.
                unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
            }
        });
    }
    let code = yahui_hub::cli::run(cfg, true);
    if !said.swap(true, Ordering::SeqCst) {
        emit(json!({"event": "error", "code": "hub_failed", "message": "the Test Run hub stopped (see its log)"}));
    }
    let _ = crate::daemonctl::stop(&d.source_state(), Duration::from_secs(5));
    drop(lock);
    code
}

/// One connection to the source, `session.hello` done.
struct Conn {
    s: UnixStream,
    next: u64,
}

fn hello(socket: &Path) -> Result<(Conn, String), Value> {
    let s = UnixStream::connect(socket).map_err(|e| err("not_running", format!("{}: {e}", socket.display())))?;
    let mut c = Conn { s, next: 0 };
    let r = c.call(
        "session.hello",
        json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "testrun",
               "client": {"platform": "testrun", "version": crate::version()}}),
        CALL_TIMEOUT,
    )?;
    let id = r["machine_id"].as_str().or(r["gateway_id"].as_str()).unwrap_or_default().to_owned();
    Ok((c, id))
}

impl Conn {
    fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, Value> {
        self.next += 1;
        let id = format!("t{}", self.next);
        let lost = |e: String| err("connection_lost", e);
        self.s.set_read_timeout(Some(timeout)).map_err(|e| lost(e.to_string()))?;
        write_message(&mut self.s, &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).map_err(|e| lost(e.to_string()))?;
        loop {
            let m: Value = read_message(&mut self.s)
                .map_err(|e| lost(e.to_string()))?
                .ok_or_else(|| lost("the source closed the connection".into()))?;
            if m["id"] != id.as_str() {
                continue;
            }
            return match m.get("error") {
                Some(e) => Err(rpc_error(e)),
                None => Ok(m["result"].clone()),
            };
        }
    }
}

/// A JSON-RPC error as `{code, message, …}` (the business error in `data`
/// when there is one).
fn rpc_error(e: &Value) -> Value {
    match e.get("data").filter(|d| d.get("code").is_some()) {
        Some(d) => d.clone(),
        None => json!({"code": e["code"], "message": e["message"]}),
    }
}

fn method_name(m: &str) -> String {
    if m.starts_with("fake.testrun.") {
        m.to_owned()
    } else {
        format!("fake.testrun.{m}")
    }
}

/// `testrun ctl --home DIR METHOD [PARAMS]`.
pub fn ctl(home: &Path, method: &str, params: Option<&str>) -> ExitCode {
    let r = (|| -> Result<Value, Value> {
        let d = Dir::existing(home)?;
        let params: Value = match params {
            Some(p) => serde_json::from_str(p).map_err(|e| err("invalid_params", format!("PARAMS: {e}")))?,
            None => json!({}),
        };
        let timeout = CALL_TIMEOUT + Duration::from_millis(params.get("timeout_ms").and_then(Value::as_u64).unwrap_or(0));
        let (mut c, _) = hello(&d.source_socket())?;
        c.call(&method_name(method), params, timeout)
    })();
    match r {
        Ok(v) => {
            emit(v);
            ExitCode::SUCCESS
        }
        Err(e) => {
            emit(json!({"error": e}));
            ExitCode::FAILURE
        }
    }
}

/// `testrun watch --home DIR`.
pub fn watch(home: &Path) -> ExitCode {
    // Ends with stdin.
    std::thread::spawn(|| {
        let mut sink = [0u8; 256];
        loop {
            match std::io::Read::read(&mut std::io::stdin(), &mut sink) {
                Ok(0) => std::process::exit(0),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => std::process::exit(0),
                Ok(_) => {}
            }
        }
    });
    let r = (|| -> Result<std::convert::Infallible, Value> {
        let d = Dir::existing(home)?;
        let (mut c, _) = hello(&d.source_socket())?;
        let s = c.call("fake.testrun.state", json!({}), CALL_TIMEOUT)?;
        let mut version = s["version"].clone();
        emit(s);
        loop {
            let s = c.call("fake.testrun.wait", json!({"after": version, "timeout_ms": 20_000}), CALL_TIMEOUT)?;
            if s["version"] != version {
                version = s["version"].clone();
                emit(s);
            }
        }
    })();
    match r {
        Ok(never) => match never {},
        Err(e) => {
            emit(json!({"error": e}));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_runs_a_fake_source_in_the_test_home() {
        let d = Dir { root: "/tmp/ytr-x".into() };
        let b = d.bridge_command(Some("debug"));
        assert_eq!(b[0], "/usr/bin/env");
        for k in CLEARED_ENV {
            assert!(b.windows(2).any(|w| w[0] == "-u" && w[1] == *k), "{k} is not cleared: {b:?}");
        }
        assert!(b.contains(&"HOME=/tmp/ytr-x/home".to_owned()), "{b:?}");
        let at = b.iter().position(|a| a == "{self}").unwrap();
        assert_eq!(&b[at + 1..at + 6], ["bridge", "--backend", "fake", "--testrun-home", "/tmp/ytr-x/home"]);
        assert!(b.windows(2).any(|w| w[0] == "--state-dir" && w[1] == "/tmp/ytr-x/source"), "{b:?}");
        assert!(b.windows(2).any(|w| w[0] == "--socket" && w[1] == "/tmp/ytr-x/run/source.sock"), "{b:?}");
        // The hub reads it as its static machine list, `{self}` replaced.
        let file = json!({"machines": [{"id": "testrun", "label": "Test Run", "transport": "local", "bridge_command": b}]});
        let specs = yahui_hub::discovery::parse_static(file.to_string().as_bytes()).unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].transport, yahui_protocol::hub::Transport::Local);
        assert!(!specs[0].bridge.iter().any(|a| a == "{self}"));
    }

    #[test]
    fn a_folder_that_is_not_a_test_run_is_refused() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("keep.txt"), "x").unwrap();
        assert_eq!(prepare(t.path()).err().unwrap()["code"], "bad_home");
        let fresh = t.path().join("tr");
        let d = prepare(&fresh).unwrap();
        assert!(d.home().join(MARKER).is_file());
        let mode = std::fs::metadata(&fresh).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // An earlier Test Run's folder is taken again.
        prepare(&fresh).unwrap();
        let long = t.path().join("x".repeat(100));
        assert_eq!(prepare(&long).err().unwrap()["code"], "path_too_long");
    }
}
