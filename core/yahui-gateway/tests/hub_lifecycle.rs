//! The app's hub as its own process (docs/02-gateway/02.07 "Hub
//! lifecycle"): `hub-ctl start` leaves a hub that outlives it, a second
//! start finds it, stop/start, a hub of another version is replaced,
//! "Allow devices to connect", pairing through `pair` (the code withdrawn
//! when its stdin closes), the device list and revocation, and the login
//! LaunchAgent written only where it is told to.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn gateway() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .map(|d| d.join("yahui-gateway"))
        .find(|p| p.is_file())
        .expect("yahui-gateway is built by `cargo test`")
}

struct W {
    dir: tempfile::TempDir,
}

impl W {
    fn new() -> W {
        let w = W {
            dir: tempfile::Builder::new().prefix("yhub").tempdir().unwrap(),
        };
        std::fs::create_dir_all(w.dir.path().join("home")).unwrap();
        w
    }
    fn home(&self) -> PathBuf {
        self.dir.path().join("app")
    }
    fn cmd(&self, extra_env: &[(&str, &str)]) -> Command {
        let mut c = Command::new(gateway());
        c.env_clear()
            .env("HOME", self.dir.path().join("home"))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("YAHUI_NO_TAILSCALE", "1")
            .env("YAHUI_GATEWAY_TEST_LOOPBACK", "1");
        for (k, v) in extra_env {
            c.env(k, v);
        }
        c
    }
    /// Runs a command; its JSON lines.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Vec<Value> {
        let out = self
            .cmd(env)
            .args(args)
            .arg("--home")
            .arg(self.home())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
            .collect()
    }
    fn last(&self, args: &[&str]) -> Value {
        self.run(args, &[]).pop().unwrap_or(Value::Null)
    }
    fn status(&self) -> Value {
        self.last(&["hub-ctl", "status"])
    }
}

impl Drop for W {
    fn drop(&mut self) {
        let _ = self.run(&["hub-ctl", "stop"], &[]);
        if std::thread::panicking() {
            eprintln!(
                "===== hub.log =====\n{}",
                std::fs::read_to_string(self.home().join("logs/hub.log")).unwrap_or_default()
            );
        }
    }
}

/// Running (an exited hub whose zombie nobody reaped yet counts as gone:
/// in a container, init may not reap orphans promptly).
fn pid_alive(pid: i64) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let state = stat.rsplit(')').next().unwrap_or("").trim_start();
        return !state.starts_with('Z');
    }
    // SAFETY: signal 0 only checks for existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[test]
fn the_hub_outlives_its_starter_and_stops_and_starts() {
    let w = W::new();
    assert_eq!(w.status()["running"], false);
    let ready = w.last(&["hub-ctl", "start"]);
    assert_eq!(ready["event"], "ready", "{ready}");
    let pid = ready["pid"].as_i64().unwrap();
    // The starter has exited; the hub runs on in its own session.
    assert!(pid_alive(pid));
    // SAFETY: getsid of another process has no preconditions.
    assert_eq!(
        unsafe { libc::getsid(pid as i32) },
        pid as i32,
        "own session"
    );
    let s = w.status();
    assert_eq!(s["running"], true);
    assert_eq!(s["pid"], ready["pid"]);
    assert_eq!(s["listening"]["enabled"], false, "devices off by default");
    assert_eq!(s["connected_devices"], 0);
    // Opening the app again finds it.
    let again = w.last(&["hub-ctl", "start"]);
    assert_eq!(again["already"], true);
    assert_eq!(again["pid"], ready["pid"]);
    assert_eq!(again["gateway_id"], ready["gateway_id"]);
    // Stop, then start: a new process, the same identity.
    let st = w.last(&["hub-ctl", "stop"]);
    assert_eq!(st["was_running"], true);
    assert_eq!(w.status()["running"], false);
    let deadline = Instant::now() + Duration::from_secs(5);
    while pid_alive(pid) {
        assert!(Instant::now() < deadline, "the old hub exited");
        std::thread::sleep(Duration::from_millis(20));
    }
    let r2 = w.last(&["hub-ctl", "start"]);
    assert_ne!(r2["pid"], ready["pid"]);
    assert_eq!(r2["gateway_id"], ready["gateway_id"]);
    assert_eq!(w.last(&["hub-ctl", "stop"])["was_running"], true);
    assert_eq!(w.last(&["hub-ctl", "stop"])["was_running"], false);
}

#[test]
fn a_hub_of_another_version_is_replaced() {
    let w = W::new();
    let old = w
        .run(
            &["hub-ctl", "start"],
            &[("YAHUI_GATEWAY_TEST_VERSION", "0.0.0-old")],
        )
        .pop()
        .unwrap();
    assert_eq!(old["version"], "0.0.0-old");
    let ours = w.last(&["hub-ctl", "start"]);
    assert_eq!(ours["event"], "ready", "{ours}");
    assert_eq!(ours["replaced"], "0.0.0-old");
    assert_ne!(ours["pid"], old["pid"]);
    assert!(!pid_alive(old["pid"].as_i64().unwrap()));
    let s = w.status();
    assert_ne!(s["version"], "0.0.0-old");
    assert_eq!(s["gateway_id"], old["gateway_id"], "the identity stays");
}

fn read_line(r: &mut impl BufRead) -> Value {
    let mut l = String::new();
    r.read_line(&mut l).unwrap();
    serde_json::from_str(&l).unwrap_or_else(|e| panic!("{e}: {l:?}"))
}

#[test]
fn pairing_devices_and_revocation_through_the_commands() {
    let w = W::new();
    w.last(&["hub-ctl", "start"]);
    // Without "Allow devices to connect" there is nothing to pair with.
    let e = w.last(&["pair", "--permission", "control"]);
    assert_eq!(e["code"], "pairing_unavailable", "{e}");
    let s = w.last(&["hub-ctl", "listen", "--on", "--port", "0"]);
    assert_eq!(s["listening"]["enabled"], true, "{s}");
    assert!(!s["addresses"].as_array().unwrap().is_empty());

    let rt = tokio::runtime::Runtime::new().unwrap();
    let opts = yahui_client::ConnectOptions {
        timeout: Duration::from_secs(3),
        ..Default::default()
    };

    // A pairing whose sheet closes: the code is withdrawn.
    let mut p = w
        .cmd(&[])
        .args(["pair", "--permission", "read", "--home"])
        .arg(w.home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(p.stdout.take().unwrap());
    let ev = read_line(&mut out);
    assert_eq!(ev["event"], "pairing", "{ev}");
    let withdrawn = ev["payload"].as_str().unwrap().to_owned();
    drop(p.stdin.take());
    let st = p.wait().unwrap();
    assert!(st.success());
    let e = rt
        .block_on(yahui_client::pair(&withdrawn, "x", "iPhone", &opts))
        .unwrap_err();
    assert_eq!(e, yahui_client::PairError::Invalid("cancelled".into()));

    // A pairing that completes.
    let mut p = w
        .cmd(&[])
        .args(["pair", "--permission", "control", "--home"])
        .arg(w.home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(p.stdout.take().unwrap());
    let ev = read_line(&mut out);
    let text = ev["payload"].as_str().unwrap().to_owned();
    let invite = rt
        .block_on(yahui_client::pair(&text, "Test Phone", "iPhone", &opts))
        .unwrap();
    let done = read_line(&mut out);
    assert_eq!(done["event"], "paired", "{done}");
    assert_eq!(done["device"]["name"], "Test Phone");
    assert_eq!(done["device"]["permission"], "control");
    let _ = p.wait();

    let (conn, _n) = rt
        .block_on(yahui_client::Connection::connect(&invite, &opts))
        .unwrap();
    let list = w.last(&["devices", "list"]);
    assert_eq!(list["hub"], true);
    let d = &list["devices"][0];
    assert_eq!(d["name"], "Test Phone");
    assert_eq!(d["connections"].as_array().unwrap().len(), 1);
    assert_eq!(w.status()["connected_devices"], 1);

    let r = w.last(&["devices", "revoke", "--id", invite.device_id.as_str()]);
    assert_eq!(r["event"], "revoked");
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(3), conn.closed())
            .await
            .expect("revoked at once")
    });
    let e = rt
        .block_on(yahui_client::Connection::connect(&invite, &opts))
        .err()
        .unwrap();
    assert_eq!(e.api().unwrap().code.as_str(), "device_revoked");

    // Listening survives a restart of the hub.
    w.last(&["hub-ctl", "stop"]);
    w.last(&["hub-ctl", "start"]);
    assert_eq!(w.status()["listening"]["enabled"], true);
    // And the registry is readable without a hub.
    w.last(&["hub-ctl", "stop"]);
    let list = w.last(&["devices", "list"]);
    assert_eq!(list["hub"], false);
    assert_eq!(list["devices"][0]["revoked"], true);
}

#[test]
fn start_at_login_writes_only_where_it_is_told() {
    let w = W::new();
    let agents = w.dir.path().join("agents");
    let a = agents.to_str().unwrap();
    let s = w.last(&["login-item", "status", "--launch-agents-dir", a]);
    assert_eq!(s["enabled"], false);
    let s = w.last(&["login-item", "enable", "--launch-agents-dir", a]);
    assert_eq!(s["enabled"], true);
    assert_eq!(s["up_to_date"], true);
    let plist = std::fs::read_to_string(agents.join("local.yahui.hub.plist")).unwrap();
    assert!(plist.contains(&gateway().to_string_lossy().into_owned()));
    assert!(plist.contains("<string>app-hub</string>"));
    assert!(plist.contains(&w.home().to_string_lossy().into_owned()));
    // Enabling again is harmless; disabling removes it.
    w.last(&["login-item", "enable", "--launch-agents-dir", a]);
    let s = w.last(&["login-item", "disable", "--launch-agents-dir", a]);
    assert_eq!(s["enabled"], false);
    assert!(!agents.join("local.yahui.hub.plist").exists());
    // The test HOME's own LaunchAgents were never touched.
    assert!(!Path::new(&w.dir.path().join("home/Library/LaunchAgents")).exists());
}
