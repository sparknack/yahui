//! The Mac app's hub as a process of its own (docs/02-gateway/02.07
//! "Hub lifecycle"): the app starts it when it is not running and leaves it
//! running when it quits; a hub of another version is replaced by the
//! app's own. Also pairing, the device list and "start at login".
//!
//! Every command prints JSON lines on stdout, like `machines …`:
//! - `hub-ctl status` → `{"event":"status","running":bool, …hub.status}`
//! - `hub-ctl start`  → `{"event":"ready","gateway_id","socket","version","pid","replaced"?,"already"?}`
//! - `hub-ctl stop`   → `{"event":"stopped","was_running":bool}`
//! - `hub-ctl listen --on|--off [--port N]` → the new status
//! - `pair --permission control|read` → `{"event":"pairing","payload",…}`,
//!   then `{"event":"paired","device":{…}}` or `{"event":"expired"}`; it
//!   withdraws the code when its stdin closes (the sheet closed) or it ends.
//! - `devices list` → `{"event":"devices", …}`; `devices revoke --id ID`.
//! - `login-item enable|disable|status [--launch-agents-dir DIR]`: a
//!   per-user LaunchAgent that runs `app-hub` at login (no sudo).
//!
//! Errors: `{"event":"error","code","message","remedy"}` and exit 1.

use crate::machines::Home;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn fail(code: &str, message: impl Into<String>, remedy: &str) -> ExitCode {
    emit(json!({"event": "error", "code": code, "message": message.into(), "remedy": remedy}));
    ExitCode::FAILURE
}

/// One owner connection to the hub's local socket (framed JSON-RPC).
pub struct OwnerConn {
    s: std::os::unix::net::UnixStream,
    next: u64,
}

impl OwnerConn {
    pub fn connect(socket: &Path, timeout: Duration) -> Result<OwnerConn, String> {
        let s = std::os::unix::net::UnixStream::connect(socket).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(timeout)).ok();
        let mut c = OwnerConn { s, next: 1 };
        c.call(
            "session.hello",
            json!({"protocols": {}, "device_id": crate::OWNER_DEVICE,
                   "client": {"platform": "yahui-gateway", "version": crate::version()}}),
        )?;
        Ok(c)
    }

    fn send(&mut self, v: &Value) -> Result<(), String> {
        let b = serde_json::to_vec(v).unwrap();
        let mut f = (b.len() as u32).to_be_bytes().to_vec();
        f.extend(b);
        self.s.write_all(&f).map_err(|e| e.to_string())
    }

    fn read(&mut self) -> Result<Value, String> {
        let mut h = [0u8; 4];
        self.s.read_exact(&mut h).map_err(|e| e.to_string())?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        self.s.read_exact(&mut b).map_err(|e| e.to_string())?;
        serde_json::from_slice(&b).map_err(|e| e.to_string())
    }

    /// A request and its result; notifications in between are skipped.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = format!("c{}", self.next);
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let v = self.read()?;
            if v["id"] != json!(id) {
                continue;
            }
            if let Some(e) = v.get("error") {
                let msg = e["data"]["message"]
                    .as_str()
                    .or_else(|| e["message"].as_str())
                    .unwrap_or("error")
                    .to_owned();
                return Err(msg);
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// The running hub's `hub.status`, if one answers on the socket.
pub fn running_status(home: &Home) -> Option<Value> {
    let mut c = OwnerConn::connect(&home.socket(), Duration::from_secs(3)).ok()?;
    c.call("hub.status", json!({})).ok()
}

/// The pid holding the hub's lock (`run/app-hub.lock`), when one does.
fn lock_holder(home: &Home) -> Option<i32> {
    crate::daemonctl::holder(&home.run_dir().join("app-hub.lock"))
        .ok()
        .flatten()
}

pub fn status(home: &Home) -> ExitCode {
    match running_status(home) {
        Some(mut s) => {
            s["event"] = json!("status");
            s["running"] = json!(true);
            emit(s);
        }
        None => emit(json!({"event": "status", "running": false,
                            "version": crate::version(),
                            "starting": lock_holder(home).is_some()})),
    }
    ExitCode::SUCCESS
}

/// The `app-hub` processes of exactly this home (`… app-hub --home <root>`),
/// from the process list: the hub that holds the home's lock, also one of
/// an older version that never wrote its pid into the lock file (0.0.2, the
/// app's child then).
fn hub_processes(home: &Home) -> Vec<i32> {
    match std::process::Command::new("ps")
        .args(["-axo", "pid=,command="])
        .output()
    {
        Ok(o) => hub_pids_in(&String::from_utf8_lossy(&o.stdout), &home.root)
            .into_iter()
            .filter(|&p| p != std::process::id() as i32)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// From `ps -axo pid=,command=`: the pids of `…/yahui-gateway app-hub --home ROOT`.
fn hub_pids_in(ps: &str, root: &Path) -> Vec<i32> {
    let tail = format!("app-hub --home {}", root.display());
    ps.lines()
        .filter_map(|l| {
            let (pid, cmd) = l.trim().split_once(' ')?;
            let cmd = cmd.trim();
            let exe = cmd.strip_suffix(&tail)?.trim_end();
            (exe.ends_with("yahui-gateway") && !exe.contains(' '))
                .then(|| pid.trim().parse::<i32>().ok())
                .flatten()
        })
        .filter(|&p| p > 1)
        .collect()
}

/// Stops the hub of `home`: asks it (`hub.stop`), else signals the process
/// that is this home's hub. A pid is signalled only when the process list
/// shows it as `app-hub --home <this home>`: the lock file of a hub that
/// never wrote its pid (0.0.2) can name a process long gone, or reused.
fn stop_hub(home: &Home, timeout: Duration) -> Result<bool, String> {
    let asked = OwnerConn::connect(&home.socket(), Duration::from_secs(3))
        .and_then(|mut c| c.call("hub.stop", json!({})))
        .is_ok();
    let running = || lock_holder(home).is_some() || !hub_processes(home).is_empty();
    if !running() {
        return Ok(asked);
    }
    let targets = hub_processes(home);
    let deadline = Instant::now() + timeout;
    if !asked {
        for &pid in &targets {
            // SAFETY: a signal to this home's hub (checked by its command line).
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
    while Instant::now() < deadline {
        if !running() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    for &pid in &hub_processes(home) {
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !running() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(match targets.first() {
        Some(pid) => format!("the hub (pid {pid}) did not exit"),
        None => "Another Yahui hub holds this folder and could not be stopped (an older Yahui may still be open)."
            .to_owned(),
    })
}

pub fn stop(home: &Home) -> ExitCode {
    match stop_hub(home, Duration::from_secs(10)) {
        Ok(was) => {
            emit(json!({"event": "stopped", "was_running": was}));
            ExitCode::SUCCESS
        }
        Err(e) => fail("stop_failed", e, "Quit Yahui and try again."),
    }
}

/// The hub's log (kept to one previous file of up to 8 MiB).
fn open_log(home: &Home) -> Result<std::fs::File, String> {
    let dir = home.root.join("logs");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = dir.join("hub.log");
    if std::fs::metadata(&p)
        .map(|m| m.len() > 8 << 20)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&p, dir.join("hub.log.1"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// Starts `app-hub` detached from the caller: its own session, stdin from
/// /dev/null, output to the log. It outlives the process that started it.
fn spawn_detached(home: &Home) -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log = open_log(home)?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe);
    c.arg("app-hub")
        .arg("--home")
        .arg(&home.root)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log2);
    // SAFETY: setsid is async-signal-safe; nothing else runs in the child
    // before exec.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = c.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    // Never waited for: init reaps it once this process exits.
    drop(child);
    Ok(pid)
}

pub fn start(home: &Home) -> ExitCode {
    if let Err(e) = home.ensure_dirs() {
        return fail("hub_failed", e, "");
    }
    let ours = crate::version();
    let mut replaced = None;
    match running_status(home) {
        Some(s) if s["version"] == json!(ours) => {
            emit(
                json!({"event": "ready", "already": true, "gateway_id": s["gateway_id"],
                        "socket": home.socket(), "version": ours, "pid": s["pid"]}),
            );
            return ExitCode::SUCCESS;
        }
        Some(s) => {
            // Another version (the app was updated): ours replaces it.
            replaced = s["version"].as_str().map(str::to_owned);
            if let Err(e) = stop_hub(home, Duration::from_secs(10)) {
                return fail(
                    "hub_failed",
                    e,
                    "Quit every Yahui (an older version may still be open), then open Yahui again.",
                );
            }
        }
        None if lock_holder(home).is_some() => {
            // Starting, or hung: give it a moment, then replace it.
            std::thread::sleep(Duration::from_millis(1500));
            if let Some(s) = running_status(home) {
                if s["version"] == json!(ours) {
                    emit(
                        json!({"event": "ready", "already": true, "gateway_id": s["gateway_id"],
                                "socket": home.socket(), "version": ours, "pid": s["pid"]}),
                    );
                    return ExitCode::SUCCESS;
                }
            }
            if let Err(e) = stop_hub(home, Duration::from_secs(5)) {
                return fail("hub_failed", e, "Quit Yahui and try again.");
            }
        }
        None => {}
    }
    let pid = match spawn_detached(home) {
        Ok(p) => p,
        Err(e) => return fail("hub_failed", e, ""),
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(s) = running_status(home) {
            let mut r = json!({"event": "ready", "gateway_id": s["gateway_id"],
                               "socket": home.socket(), "version": s["version"], "pid": s["pid"]});
            if let Some(v) = &replaced {
                r["replaced"] = json!(v);
            }
            emit(r);
            return ExitCode::SUCCESS;
        }
        if Instant::now() >= deadline {
            let tail = std::fs::read_to_string(home.root.join("logs/hub.log"))
                .unwrap_or_default()
                .lines()
                .rev()
                .find(|l| l.contains("\"error\"") || l.contains("ERROR"))
                .map(str::to_owned)
                .unwrap_or_default();
            return fail(
                "hub_failed",
                format!("Yahui's hub (pid {pid}) did not start. {tail}"),
                "See ~/Library/Application Support/Yahui/logs/hub.log.",
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn owner(home: &Home) -> Result<OwnerConn, ExitCode> {
    OwnerConn::connect(&home.socket(), Duration::from_secs(5)).map_err(|_| {
        fail(
            "hub_not_running",
            "Yahui's hub is not running.",
            "Open Yahui, or start the hub in Settings › Hub.",
        )
    })
}

pub fn listen(home: &Home, on: bool, port: Option<u16>) -> ExitCode {
    let mut c = match owner(home) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let mut p = json!({"enabled": on});
    if let Some(port) = port {
        p["port"] = json!(port);
    }
    match c.call("hub.set_listening", p) {
        Ok(mut s) => {
            s["event"] = json!("status");
            s["running"] = json!(true);
            emit(s);
            ExitCode::SUCCESS
        }
        Err(e) => fail(
            "listen_failed",
            e,
            "Another program may use the port; quit it, or choose another port.",
        ),
    }
}

/// `pair`: opens a pairing window and follows it until it ends. The window
/// belongs to this process's owner connection, so it is withdrawn when the
/// process ends; the app ends it by closing stdin when the sheet closes.
pub fn pair(home: &Home, permission: &str, ttl_secs: Option<u64>) -> ExitCode {
    let mut c = match owner(home) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let mut p = json!({"permission": permission});
    if let Some(t) = ttl_secs {
        p["ttl_secs"] = json!(t);
    }
    let r = match c.call("pairing.start", p) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "pairing_unavailable",
                e,
                "Turn on Allow devices to connect in Settings › Devices.",
            )
        }
    };
    let id = r["pairing_id"].as_str().unwrap_or_default().to_owned();
    // `relay`: {url, state} when a device may also pair through the relay
    // (docs 02.08 "Pairing through the relay"), else null.
    emit(
        json!({"event": "pairing", "pairing_id": id, "payload": r["payload"],
                "expires_at_unix": r["expires_at_unix"], "addresses": r["addresses"],
                "hub_name": r["hub_name"], "relay": r["relay"]}),
    );
    // Stdin closing (the sheet closed, the app quit) ends this process,
    // which drops the connection and so withdraws the code. A line `allow`
    // or `decline` answers a claim that waits for approval.
    let (answers, answered) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let mut line = String::new();
        let mut stdin = std::io::stdin().lock();
        loop {
            line.clear();
            match std::io::BufRead::read_line(&mut stdin, &mut line) {
                Ok(0) | Err(_) => std::process::exit(0),
                Ok(_) => match line.trim() {
                    "allow" => {
                        let _ = answers.send(true);
                    }
                    "decline" => {
                        let _ = answers.send(false);
                    }
                    _ => {}
                },
            }
        }
    });
    let mut relay_state = r["relay"]["state"].as_str().map(str::to_owned);
    let mut asked = false;
    loop {
        if let Ok(allow) = answered.recv_timeout(Duration::from_millis(300)) {
            if let Err(e) = c.call("pairing.approve", json!({"pairing_id": id, "allow": allow})) {
                // Nothing waits (any more): the status below says why.
                emit(json!({"event": "approval_not_applied", "message": e}));
            }
        }
        let s = match c.call("pairing.status", json!({"pairing_id": id})) {
            Ok(s) => s,
            Err(e) => return fail("hub_gone", e, "Open Yahui again."),
        };
        // The relay rendezvous: connecting, ready, used, closed,
        // unsupported (the relay is older), unauthorized, over_quota, failed.
        if let Some(st) = s["relay"].as_str() {
            if relay_state.as_deref() != Some(st) {
                relay_state = Some(st.to_owned());
                emit(json!({"event": "relay", "state": st}));
            }
        }
        match s["state"].as_str() {
            Some("pending") => {}
            // A device came through the relay: the sheet asks the owner
            // (answer with a line `allow` or `decline` on stdin).
            Some("approval") => {
                if !asked {
                    asked = true;
                    emit(
                        json!({"event": "approval", "device": s["device"], "via": s["via"],
                                "expires_at_unix": s["approval_expires_at_unix"]}),
                    );
                }
            }
            Some("paired") => {
                emit(json!({"event": "paired", "device": s["device"]}));
                return ExitCode::SUCCESS;
            }
            Some("declined") => {
                emit(json!({"event": "declined", "reason": s["reason"]}));
                return ExitCode::SUCCESS;
            }
            Some(other) => {
                emit(json!({"event": other}));
                return ExitCode::SUCCESS;
            }
            None => return fail("hub_gone", "no state", ""),
        }
    }
}

pub fn devices_list(home: &Home) -> ExitCode {
    match running_status(home).and_then(|_| {
        OwnerConn::connect(&home.socket(), Duration::from_secs(5))
            .ok()?
            .call("devices.list", json!({}))
            .ok()
    }) {
        Some(mut v) => {
            v["event"] = json!("devices");
            v["hub"] = json!(true);
            v["machines"] = json!(crate::replicate::load_state(home));
            emit(v);
            ExitCode::SUCCESS
        }
        // Without a running hub: the registry as stored (no live connections).
        None => match yahui_hub::store::HubStore::open(&home.hub_state())
            .and_then(|s| s.load_devices().map(|f| (s, f)))
        {
            Ok((s, f)) => {
                let act = s.load_activity();
                let devices: Vec<Value> = f
                    .devices
                    .iter()
                    .map(|d| {
                        let a = act.get(&d.id);
                        json!({"id": d.id, "name": d.name, "kind": d.kind,
                           "permission": d.permission, "key_sha256": d.key_sha256,
                           "created_at_unix": d.created_at_unix, "revoked": d.is_revoked(),
                           "revoked_at_unix": d.revoked_at_unix,
                           "last_seen_unix": a.map(|a| a.last_seen_unix),
                           "last_via": a.map(|a| a.via.clone()), "connections": []})
                    })
                    .collect();
                emit(
                    json!({"event": "devices", "hub": false, "revision": f.revision,
                            "devices": devices, "machines": crate::replicate::load_state(home)}),
                );
                ExitCode::SUCCESS
            }
            Err(e) => fail("failed", e.to_string(), ""),
        },
    }
}

pub fn devices_rename(home: &Home, id: &str, name: &str) -> ExitCode {
    let via_hub = OwnerConn::connect(&home.socket(), Duration::from_secs(5))
        .and_then(|mut c| c.call("devices.rename", json!({"device_id": id, "name": name})));
    let r = match via_hub {
        Ok(_) => Ok(()),
        Err(_) if running_status(home).is_none() => {
            yahui_hub::store::HubStore::open(&home.hub_state())
                .and_then(|s| s.rename_device(id, name))
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        Err(e) => Err(e),
    };
    match r {
        Ok(()) => {
            emit(json!({"event": "renamed", "device_id": id}));
            ExitCode::SUCCESS
        }
        Err(e) => fail("failed", e, ""),
    }
}

pub fn devices_revoke(home: &Home, id: &str) -> ExitCode {
    let via_hub = OwnerConn::connect(&home.socket(), Duration::from_secs(5))
        .and_then(|mut c| c.call("devices.revoke", json!({"device_id": id})));
    let r = match via_hub {
        Ok(_) => Ok(()),
        // Not running: the registry file itself (the hub reads it at start).
        Err(_) if running_status(home).is_none() => {
            yahui_hub::store::HubStore::open(&home.hub_state())
                .and_then(|s| s.revoke_device(id))
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        Err(e) => Err(e),
    };
    match r {
        Ok(()) => {
            emit(json!({"event": "revoked", "device_id": id}));
            ExitCode::SUCCESS
        }
        Err(e) => fail("failed", e, ""),
    }
}

// ----------------------------------------------------------------------
// Start at login

/// The LaunchAgent's label (one per OS user; it names `--home`).
pub const AGENT_LABEL: &str = "local.yahui.hub";

pub fn default_launch_agents_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    Ok(PathBuf::from(home).join("Library/LaunchAgents"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The LaunchAgent plist: `app-hub` at login, not restarted when it stops
/// (Stop in Settings means stopped), in the background.
pub fn launch_agent_plist(exe: &Path, home: &Home) -> String {
    let log = home.root.join("logs/hub.log");
    let args = [
        exe.to_string_lossy().into_owned(),
        "app-hub".into(),
        "--home".into(),
        home.root.to_string_lossy().into_owned(),
    ];
    let args: String = args
        .iter()
        .map(|a| format!("\t\t<string>{}</string>\n", xml_escape(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
\t<key>Label</key>\n\t<string>{AGENT_LABEL}</string>\n\
\t<key>ProgramArguments</key>\n\t<array>\n{args}\t</array>\n\
\t<key>RunAtLoad</key>\n\t<true/>\n\
\t<key>KeepAlive</key>\n\t<false/>\n\
\t<key>ProcessType</key>\n\t<string>Background</string>\n\
\t<key>AbandonProcessGroup</key>\n\t<true/>\n\
\t<key>StandardOutPath</key>\n\t<string>{log}</string>\n\
\t<key>StandardErrorPath</key>\n\t<string>{log}</string>\n\
</dict>\n</plist>\n",
        log = xml_escape(&log.to_string_lossy())
    )
}

pub fn login_item(home: &Home, action: &str, dir: Option<&Path>) -> ExitCode {
    let dir = match dir
        .map(Path::to_owned)
        .map(Ok)
        .unwrap_or_else(default_launch_agents_dir)
    {
        Ok(d) => d,
        Err(e) => return fail("failed", e, ""),
    };
    let path = dir.join(format!("{AGENT_LABEL}.plist"));
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return fail("failed", e.to_string(), ""),
    };
    let want = launch_agent_plist(&exe, home);
    let r: Result<(), String> = match action {
        "enable" => (|| {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(&dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            let tmp = dir.join(format!(".{AGENT_LABEL}.plist.tmp"));
            std::fs::write(&tmp, &want).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
                .map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
        })(),
        "disable" => match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        },
        "status" => Ok(()),
        other => Err(format!("unknown action {other}")),
    };
    if let Err(e) = r {
        return fail("failed", e, "");
    }
    let current = std::fs::read_to_string(&path).ok();
    emit(
        json!({"event": "login_item", "enabled": current.is_some(), "path": path,
                // A plist naming another copy of the app (moved, updated) is
                // rewritten by `enable`; the app does so at launch.
                "up_to_date": current.as_deref() == Some(want.as_str())}),
    );
    ExitCode::SUCCESS
}

impl Home {
    pub fn ensure_dirs(&self) -> Result<(), String> {
        for d in [self.root.clone(), self.run_dir()] {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&d)
                .map_err(|e| format!("{}: {e}", d.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hub_processes_of_exactly_this_home() {
        let ps =
            "  101 /Applications/Yahui.app/Contents/Helpers/yahui-gateway app-hub --home /h/Yahui
  102 /old/Yahui.app/Contents/Helpers/yahui-gateway app-hub --home /h/Yahui-other
  103 /x/yahui-gateway source --state-dir /h/Yahui/mac/state
  104 /usr/bin/grep app-hub --home /h/Yahui
  105 /x/yahui-gateway app-hub --home /h/Yahui
";
        assert_eq!(
            super::hub_pids_in(ps, Path::new("/h/Yahui")),
            vec![101, 105]
        );
    }

    use super::*;

    #[test]
    fn the_launch_agent_names_this_home_and_never_restarts() {
        let home = Home {
            root: PathBuf::from("/Users/x/Library/Application Support/Yahui & co"),
        };
        let p = launch_agent_plist(
            Path::new("/Applications/Yahui.app/Contents/Helpers/yahui-gateway"),
            &home,
        );
        assert!(p.contains("<string>local.yahui.hub</string>"));
        assert!(p.contains("<string>app-hub</string>"));
        assert!(p.contains("Yahui &amp; co</string>"));
        assert!(p.contains("<key>KeepAlive</key>\n\t<false/>"));
        assert!(p.contains("<key>RunAtLoad</key>\n\t<true/>"));
    }
}
