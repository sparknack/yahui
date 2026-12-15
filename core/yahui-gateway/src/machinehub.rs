//! A machine's own hub for direct device access (docs/02-gateway/02.07,
//! step 2): `yahui-gateway machine-hub run|sync|stop|forget --home DIR`.
//!
//! On a machine the Mac added over ssh (`DIR` = `~/.yahui`), this is a hub
//! like the Mac's: the same secure channel, the same owner socket
//! (`DIR/run/hub.sock`), its own identity (`DIR/hub/`, the machine's
//! fingerprint), one machine (this one, through the same local source the
//! Mac's bridge uses), and no pairing of its own: it accepts the devices
//! of the registries its managers copied to it (`DIR/hub/replicas/`).
//!
//! `sync` is what the Mac runs over ssh: it starts the hub when it is not
//! running (detached, in its own session: it survives the ssh session and
//! the Mac's sleep), applies the manager's registry from stdin when newer,
//! records what this manager wants (listening, its relay) and applies what
//! all managers want together, and prints the hub's state. After a reboot
//! of the machine nothing runs until a Mac connects again and syncs (no
//! systemd unit, no crontab, nothing outside `DIR`).
//!
//! Several Macs may manage one machine (docs/02-gateway/02.07 "Two Macs").
//! Everything a manager sets is kept per manager (`DIR/hub/replicas/<gw>`,
//! `DIR/hub/managers/<gw>.json`, `DIR/hub/relays/<gw>.json`), so no Mac's
//! sync undoes another's: the hub listens for devices while any manager
//! wants it (on the port of the first such manager by id), listens on each
//! manager's relay under that manager's id, and accepts the devices of
//! every manager's registry. `forget` removes one manager's part; the hub
//! and the source stop only when no manager is left.
//!
//! A machine that is also a Mac running the Yahui app (Mac B, added over
//! ssh by Mac A): the app's own hub keeps the default device port and this
//! hub takes the next one ([`listen_port`]); both use the one source in
//! `~/.yahui` (crate::machines: the app's "This Mac" is that source too),
//! and the source is never stopped or deleted here while the app is there.

use crate::hubctl::OwnerConn;
use crate::DaemonArgs;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

/// The machine hub's places under `DIR`.
pub struct MachineHome {
    pub root: PathBuf,
}

impl MachineHome {
    pub fn new(root: &Path) -> Result<MachineHome, String> {
        let root = if root.is_absolute() {
            root.to_owned()
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(root)
        };
        Ok(MachineHome { root })
    }
    pub fn hub_state(&self) -> PathBuf {
        self.root.join("hub")
    }
    pub fn run_dir(&self) -> PathBuf {
        self.root.join("run")
    }
    pub fn socket(&self) -> PathBuf {
        self.run_dir().join("hub.sock")
    }
    pub fn lock(&self) -> PathBuf {
        self.run_dir().join("machine-hub.lock")
    }
    pub fn log(&self) -> PathBuf {
        self.root.join("hub.log")
    }
    fn ensure(&self) -> Result<(), String> {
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

fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn fail(code: &str, message: impl Into<String>) -> ExitCode {
    emit(json!({"event": "error", "code": code, "message": message.into(), "remedy": ""}));
    ExitCode::FAILURE
}

/// The source this machine's hub links to: the one the Mac's bridge uses
/// (`DIR/state`, `DIR/cache`, `DIR/run/source.sock`) unless given.
fn with_defaults(home: &MachineHome, mut d: DaemonArgs) -> DaemonArgs {
    d.state_dir.get_or_insert_with(|| home.root.join("state"));
    d.cache_dir.get_or_insert_with(|| home.root.join("cache"));
    d.socket
        .get_or_insert_with(|| home.run_dir().join("source.sock"));
    d
}

/// The arguments that describe the source (passed from `sync` to `run`).
fn source_args(d: &DaemonArgs) -> Result<Vec<std::ffi::OsString>, String> {
    let r = d.resolve()?;
    let mut v = d.daemon_argv(&r);
    v.remove(0); // "source"
    Ok(v)
}

/// `machine-hub run`: the hub in the foreground (what `sync` starts detached).
pub fn run(home: &MachineHome, daemon: DaemonArgs) -> ExitCode {
    yahui_hub::cli::init_logging(daemon.log_level.as_deref());
    let daemon = with_defaults(home, daemon);
    if let Err(e) = home.ensure() {
        return fail("hub_failed", e);
    }
    let lock = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(home.lock())
    {
        Ok(f) => f,
        Err(e) => return fail("hub_failed", format!("{}: {e}", home.lock().display())),
    };
    // SAFETY: a valid descriptor.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        emit(json!({"event": "error", "code": "already_running",
                    "message": "This machine's hub is already running.", "remedy": ""}));
        return ExitCode::from(3);
    }
    {
        let mut f = &lock;
        let _ = f.set_len(0);
        let _ = writeln!(f, "{}", std::process::id());
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return fail("hub_failed", e.to_string()),
    };
    let mut bridge = vec![exe.to_string_lossy().into_owned(), "bridge".into()];
    match source_args(&daemon) {
        Ok(a) => bridge.extend(a.into_iter().map(|s| s.to_string_lossy().into_owned())),
        Err(e) => return fail("hub_failed", e),
    }
    let mut cfg =
        yahui_hub::HubConfig::new(home.hub_state(), "127.0.0.1:0".parse().expect("valid"));
    cfg.listen = None;
    cfg.listen_settings = true;
    cfg.listen_unix = Some(home.socket());
    cfg.version = crate::version();
    cfg.hub_name = crate::machines::computer_name();
    cfg.names = yahui_hub::addresses::local_host_name()
        .into_iter()
        .collect();
    if std::env::var_os("YAHUI_NO_TAILSCALE").is_none() {
        cfg.tailscale_cli = yahui_hub::addresses::default_tailscale_cli();
    }
    #[cfg(debug_assertions)]
    {
        cfg.offer_loopback = std::env::var_os("YAHUI_GATEWAY_TEST_LOOPBACK").is_some();
        crate::test_loopback_only(&mut cfg);
    }
    cfg.poll_interval = Duration::from_millis(1000);
    cfg.providers = vec![std::sync::Arc::new(yahui_hub::discovery::LocalProvider {
        label: cfg.hub_name.clone(),
        herdr_name: Some(yahui_hub::discovery::local_herdr_name()),
        bridge,
    })];
    let gateway_id = match yahui_hub::store::HubStore::open(&home.hub_state()) {
        Ok(s) => s.gateway_id().to_owned(),
        Err(e) => return fail("hub_failed", e.to_string()),
    };
    emit(
        json!({"event": "ready", "gateway_id": gateway_id, "socket": home.socket(),
                "version": crate::version()}),
    );
    let code = yahui_hub::cli::run(cfg, false);
    drop(lock);
    code
}

fn holder(home: &MachineHome) -> Option<i32> {
    crate::daemonctl::holder(&home.lock()).ok().flatten()
}

fn status(home: &MachineHome) -> Option<Value> {
    OwnerConn::connect(&home.socket(), Duration::from_secs(3))
        .ok()?
        .call("hub.status", json!({}))
        .ok()
}

/// Starts `run` detached unless a hub of this version answers; one of
/// another version (the Mac updated the gateway) is replaced.
fn ensure_running(home: &MachineHome, daemon: &DaemonArgs) -> Result<Value, String> {
    if let Some(s) = status(home) {
        if s["version"] == json!(crate::version()) {
            return Ok(s);
        }
        stop_hub(home)?;
    } else if holder(home).is_some() {
        std::thread::sleep(Duration::from_millis(1500));
        if let Some(s) = status(home) {
            return Ok(s);
        }
        stop_hub(home)?;
    }
    home.ensure()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(home.log())
        .map_err(|e| e.to_string())?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe);
    c.arg("machine-hub")
        .arg("run")
        .arg("--home")
        .arg(&home.root)
        .args(source_args(daemon)?)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log2);
    // SAFETY: setsid only, before exec: the hub leaves the ssh session.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    drop(c.spawn().map_err(|e| e.to_string())?);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(s) = status(home) {
            return Ok(s);
        }
        if Instant::now() >= deadline {
            return Err("this machine's hub did not start (see ~/.yahui/hub.log)".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn stop_hub(home: &MachineHome) -> Result<bool, String> {
    let asked = OwnerConn::connect(&home.socket(), Duration::from_secs(3))
        .and_then(|mut c| c.call("hub.stop", json!({})))
        .is_ok();
    let Some(pid) = holder(home) else {
        return Ok(asked);
    };
    if !asked {
        // SAFETY: the holder of this directory's hub lock only.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if holder(home).is_none() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: as above.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    std::thread::sleep(Duration::from_millis(300));
    Ok(true)
}

/// The machine id this hub's local link reports (once it has connected).
fn machine_id(home: &MachineHome) -> Option<String> {
    let v = OwnerConn::connect(&home.socket(), Duration::from_secs(3))
        .ok()?
        .call("hub.links", json!({}))
        .ok()?;
    v["links"]
        .as_array()?
        .iter()
        .find_map(|l| l["machine_id"].as_str().map(str::to_owned))
}

/// What one manager wants of this machine's hub (`hub/managers/<gw>.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Wish {
    /// "Allow devices to connect directly", as that Mac decided.
    pub listen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

fn managers_dir(home: &MachineHome) -> PathBuf {
    home.hub_state().join("managers")
}

fn save_wish(home: &MachineHome, manager: &str, w: &Wish) -> Result<(), String> {
    let dir = managers_dir(home);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    yahui_hub::store::write_private(
        &dir.join(format!("{manager}.json")),
        &serde_json::to_vec(w).expect("serializes"),
    )
    .map_err(|e| e.to_string())
}

/// Every manager's wish, by manager id (sorted).
pub fn load_wishes(home: &MachineHome) -> Vec<(String, Wish)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(managers_dir(home)) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Some(m) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        if let Some(w) = std::fs::read(&p)
            .ok()
            .and_then(|b| serde_json::from_slice::<Wish>(&b).ok())
        {
            out.push((m, w));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// What all managers want together: listening while any wants it, on the
/// port of the first of those by manager id (ids are random, so this is
/// stable and the same whichever Mac synced last).
pub fn combined(wishes: &[(String, Wish)]) -> (bool, Option<u16>) {
    match wishes.iter().find(|(_, w)| w.listen) {
        Some((_, w)) => (true, w.port),
        None => (false, None),
    }
}

/// Whether this OS user also runs the Yahui app here (a Mac that is both
/// an app host and another Mac's machine): its home has a hub identity.
pub fn app_home_here() -> bool {
    crate::machines::default_home().is_some_and(|h| h.hub_state().join("identity.json").is_file())
}

/// The port this hub listens on: the managers' port, except on a host
/// where the Yahui app runs too, whose own hub keeps that port (the
/// device port the owner paired with); this hub takes the next one. The
/// port reaches devices in the machine directory, so they need not guess.
pub fn listen_port(wanted: Option<u16>, app_here: bool) -> Option<u16> {
    let p = wanted.unwrap_or(yahui_hub::store::DEFAULT_PORT);
    if app_here && p != 0 {
        Some(p.saturating_add(1))
    } else {
        wanted
    }
}

/// Every manager this machine has: a registry copy or a wish.
fn managers(home: &MachineHome) -> Vec<String> {
    let mut v: Vec<String> = load_wishes(home).into_iter().map(|(m, _)| m).collect();
    if let Ok(s) = yahui_hub::store::HubStore::open(&home.hub_state()) {
        v.extend(s.load_replicas().into_iter().map(|(m, _)| m));
    }
    v.sort();
    v.dedup();
    v
}

/// Whether `root` is a machine hub's folder: a Mac manages this machine
/// through it (that Mac's registry copy or listening wish is there). A
/// relay of the folder's own reaches no device there: a device learns the
/// relay of the hub it paired with, and a machine hub pairs none.
pub fn is_machine_hub(root: &Path) -> bool {
    let hub = root.join("hub");
    ["replicas", "managers"].iter().any(|d| {
        std::fs::read_dir(hub.join(d)).is_ok_and(|rd| {
            rd.flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
    })
}

/// Applies what all managers want to a running hub (listening).
fn apply_combined(home: &MachineHome) -> Result<(), String> {
    let (listen, port) = combined(&load_wishes(home));
    let mut p = json!({"enabled": listen});
    if let Some(port) = listen_port(port, app_home_here()) {
        p["port"] = json!(port);
    }
    OwnerConn::connect(&home.socket(), Duration::from_secs(5))
        .and_then(|mut c| c.call("hub.set_listening", p))
        .map(|_| ())
}

/// `machine-hub sync --manager GW --listen on|off [--port N]` with the
/// manager's `devices.json` on stdin. Prints one `synced` line.
pub fn sync(
    home: &MachineHome,
    daemon: DaemonArgs,
    manager: &str,
    listen: bool,
    port: Option<u16>,
) -> ExitCode {
    let daemon = with_defaults(home, daemon);
    let mut input = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut input) {
        return fail("sync_failed", format!("stdin: {e}"));
    }
    // Stdin: `{registry, relay}` (step 3), or a bare registry (a Mac of
    // step 2; the relay setting is left as it is).
    let v: Value = match serde_json::from_slice(&input) {
        Ok(v) => v,
        Err(e) => return fail("sync_failed", format!("not a device registry: {e}")),
    };
    let (registry, relay) = match v.get("registry") {
        Some(r) => (r.clone(), Some(v["relay"].clone())),
        None => (v, None),
    };
    let registry: yahui_hub::store::DeviceFile = match serde_json::from_value(registry) {
        Ok(f) => f,
        Err(e) => return fail("sync_failed", format!("not a device registry: {e}")),
    };
    if let Err(e) = ensure_running(home, &daemon) {
        return fail("hub_failed", e);
    }
    let held = match yahui_hub::store::HubStore::open(&home.hub_state())
        .and_then(|s| s.apply_replica(manager, &registry))
    {
        Ok(r) => r,
        Err(e) => return fail("sync_failed", e.to_string()),
    };
    // This manager's wish, then what all managers want together.
    if let Err(e) = save_wish(home, manager, &Wish { listen, port }) {
        return fail("sync_failed", e);
    }
    let listen_error = apply_combined(home).err();
    // This manager's relay (null: none, or "Reachable through relay" off
    // for this machine); the other managers' relays are not touched.
    let relay_error = match relay {
        None => None,
        Some(r) => {
            let mut p = if r.is_object() {
                r
            } else {
                json!({"clear": true})
            };
            p["manager"] = json!(manager);
            OwnerConn::connect(&home.socket(), Duration::from_secs(5))
                .and_then(|mut c| c.call("hub.set_relay", p))
                .err()
        }
    };
    let Some(mut s) = status(home) else {
        return fail("hub_failed", "this machine's hub stopped answering");
    };
    let mine = |s: &Value| {
        let r = &s["manager_relays"][manager];
        if r.is_object() {
            r.clone()
        } else {
            json!({"configured": false, "state": "off"})
        }
    };
    // A relay listener just (re)started: report where it got to.
    let deadline = Instant::now() + Duration::from_secs(5);
    while mine(&s)["state"] == "connecting" && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        match status(home) {
            Some(n) => s = n,
            None => break,
        }
    }
    // The machine id needs the hub's link to the source; give it a moment.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut mid = machine_id(home);
    while mid.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        mid = machine_id(home);
    }
    emit(
        json!({"event": "synced", "revision": held, "gateway_id": s["gateway_id"],
                "cert_sha256": s["cert_sha256"], "version": s["version"],
                "machine_id": mid, "addresses": s["addresses"],
                "listening": s["listening"], "listen_error": listen_error,
                "relay": mine(&s), "relay_error": relay_error,
                "managers": managers(home),
                "connected_devices": s["connected_devices"]}),
    );
    ExitCode::SUCCESS
}

pub fn stop(home: &MachineHome) -> ExitCode {
    match stop_hub(home) {
        Ok(was) => {
            emit(json!({"event": "stopped", "was_running": was}));
            ExitCode::SUCCESS
        }
        Err(e) => fail("stop_failed", e),
    }
}

/// `forget --manager GW [--delete-files]`: that Mac removed this machine.
/// Its devices are refused from now on, its relay listener stops and its
/// listening wish goes; another manager's registry, relay and listener
/// stay, and so do the hub, the source and the files. With no manager
/// left the hub stops, the source stops (unless the Yahui app on this
/// machine uses it) and `--delete-files` removes Yahui's files here.
pub fn forget(home: &MachineHome, manager: &str, delete: bool) -> ExitCode {
    if !yahui_hub::store::valid_manager(manager) {
        return fail("failed", format!("invalid manager id {manager:?}"));
    }
    let s = match yahui_hub::store::HubStore::open(&home.hub_state()) {
        Ok(s) => s,
        Err(e) => return fail("failed", e.to_string()),
    };
    s.remove_replica(manager);
    let _ = std::fs::remove_file(managers_dir(home).join(format!("{manager}.json")));
    let running = status(home).is_some();
    if running {
        let _ = OwnerConn::connect(&home.socket(), Duration::from_secs(5))
            .and_then(|mut c| c.call("hub.set_relay", json!({"manager": manager, "clear": true})));
    } else {
        let _ = s.change_relay(Some(manager), |r| *r = None);
    }
    let left = managers(home);
    let app_here = app_home_here();
    let mut source_stopped = false;
    let mut deleted = false;
    if left.is_empty() {
        let _ = stop_hub(home);
        // The source is the Yahui app's "This Mac" too when the app is here.
        if !app_here {
            source_stopped =
                crate::daemonctl::stop(&home.root.join("state"), Duration::from_secs(10))
                    .is_ok_and(|s| !matches!(s, crate::daemonctl::Stopped::NotRunning));
        }
        if delete {
            deleted = delete_files(home, app_here);
        }
    } else if running {
        let _ = apply_combined(home);
    }
    emit(json!({"event": "forgotten", "managers_left": left.len(),
                "source_stopped": source_stopped, "deleted": deleted}));
    ExitCode::SUCCESS
}

/// Removes Yahui's files in `DIR` (only those), then `DIR` if empty. With
/// the Yahui app on this machine its source's state, cache and socket stay.
fn delete_files(home: &MachineHome, app_here: bool) -> bool {
    let r = &home.root;
    let mut names: Vec<String> = [
        "yahui-gateway",
        "yahui-gateway.prev",
        "yahui-gateway.new",
        "hub",
        "hub.log",
    ]
    .map(String::from)
    .to_vec();
    if let Ok(rd) = std::fs::read_dir(r) {
        names.extend(
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("yahui-gateway.new.")),
        );
    }
    if !app_here {
        // The source's state, cache, socket and attachment store (beside its
        // state directory: `DIR/attachments`; docs/01-overview/01.07).
        names.extend(["state", "cache", "run", "attachments"].map(String::from));
    }
    let remove = |p: &Path| {
        let _ = if p.is_dir() {
            std::fs::remove_dir_all(p)
        } else {
            std::fs::remove_file(p)
        };
    };
    for n in names {
        remove(&r.join(n));
    }
    std::fs::remove_dir(r).is_ok()
}

#[cfg(test)]
mod delete_tests {
    use super::*;

    /// "Remove machine and delete files": the source's attachment store goes with its
    /// state (it lives beside it, `DIR/attachments`); with the app here both stay;
    /// nothing outside `DIR` is touched.
    #[test]
    fn delete_files_removes_the_store_beside_the_state() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir_all(outside.join("attachments")).unwrap();
        for app_here in [true, false] {
            let r = t.path().join(if app_here { "with-app" } else { "alone" });
            for d in ["state", "cache", "run", "attachments/att_x", "hub"] {
                std::fs::create_dir_all(r.join(d)).unwrap();
            }
            std::fs::write(r.join("attachments/att_x/f.png"), b"x").unwrap();
            let home = MachineHome { root: r.clone() };
            let gone = delete_files(&home, app_here);
            assert_eq!(gone, !app_here);
            assert_eq!(
                r.join("attachments").exists(),
                app_here,
                "app here: {app_here}"
            );
            assert_eq!(r.join("state").exists(), app_here);
            assert!(!r.join("hub").exists());
        }
        assert!(outside.join("attachments").exists());
    }
}
