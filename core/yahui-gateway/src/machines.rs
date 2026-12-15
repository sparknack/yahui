//! The Mac app's own hub and its machines (v0.0.1).
//!
//! The app carries this binary and runs `yahui-gateway app-hub --home DIR`
//! as its child: a hub on the owner's local socket only (no TCP port, no
//! pairing; yahui-hub `local`), whose machines are the ones the user added
//! in the app (`DIR/machines.json`, written by `yahui-gateway machines …`,
//! which the app runs as well). Everything is per OS user: `DIR` is in the
//! user's own Library, and so are the hub's socket and this Mac's source.
//!
//! Layout of `DIR` (`~/Library/Application Support/Yahui` by default;
//! `--home` or `YAHUI_HOME` override it, the tests always do):
//! - `hub/`: the hub's identity (its gateway id stays across launches);
//! - `run/hub.sock`: the owner's socket (0600 in the 0700 `run/`);
//!   `run/app-hub.lock`: one hub per home;
//! - `machines.json`: the machines the user added (see [`Entry`]);
//! - this Mac's source (Herdr's default session): the user's one source in
//!   `~/.yahui` (`state`, `cache`, `run/source.sock`), the same one another
//!   Mac reaches when it added this Mac over ssh (one source per machine:
//!   one identity, one journal, one write gate); a home given with
//!   `--home`/`YAHUI_HOME` (tests) keeps its own under `mac/` and
//!   `run/mac.sock`.
//!
//! The hub does not follow the app (docs/02-gateway/02.07 "Hub
//! lifecycle"): `hub-ctl start` runs it detached ([`crate::hubctl`]), the
//! app quitting leaves it running, and it stops only when asked (Settings ›
//! Hub, `hub-ctl stop`, a newer app replacing it) or with the login
//! session. When it stops it also stops this Mac's source. Remote sources
//! keep running on their machines, as designed (docs/02-gateway/02.01).
//! Devices reach it over the network only once the owner allowed it.

use crate::remote::{self, InstallDir, Problem, Ssh, DEFAULT_INSTALL_DIR};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// The app's directory.
#[derive(Debug, Clone)]
pub struct Home {
    pub root: PathBuf,
}

impl Home {
    pub fn resolve(given: Option<&Path>) -> Result<Home, String> {
        if let Some(p) = given {
            return Ok(Home { root: absolute(p)? });
        }
        if let Some(p) = std::env::var_os("YAHUI_HOME").filter(|v| !v.is_empty()) {
            return Ok(Home {
                root: absolute(Path::new(&p))?,
            });
        }
        Ok(Home {
            root: default_root().ok_or("HOME is not set; pass --home")?,
        })
    }

    /// The app's own folder in its usual place (not a `--home` or
    /// `YAHUI_HOME` of tests): its "This Mac" is the user's one source in
    /// `~/.yahui`, the same one a Mac that added this one over ssh reaches
    /// (docs/02-gateway/02.07 "Two Macs": one source per machine). A home
    /// elsewhere keeps a source of its own under it (`mac/`).
    pub fn shares_user_source(&self) -> bool {
        default_root().is_some_and(|d| d == self.root)
    }

    /// `~/.yahui` when this home shares the user's source (else `None`).
    pub fn shared_source_dir(&self) -> Option<PathBuf> {
        self.user_source_dir()
    }

    /// `~/.yahui`: the user's source and a managing Mac's install folder.
    fn user_source_dir(&self) -> Option<PathBuf> {
        if !self.shares_user_source() {
            return None;
        }
        Some(PathBuf::from(std::env::var_os("HOME")?).join(".yahui"))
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
    pub fn machines_file(&self) -> PathBuf {
        self.root.join("machines.json")
    }
    pub fn mac_state(&self) -> PathBuf {
        match self.user_source_dir() {
            Some(d) => d.join("state"),
            None => self.root.join("mac/state"),
        }
    }
    pub fn mac_cache(&self) -> PathBuf {
        match self.user_source_dir() {
            Some(d) => d.join("cache"),
            None => self.root.join("mac/cache"),
        }
    }
    pub fn mac_socket(&self) -> PathBuf {
        match self.user_source_dir() {
            Some(d) => d.join("run/source.sock"),
            None => self.run_dir().join("mac.sock"),
        }
    }

    fn ensure(&self) -> Result<(), String> {
        for d in [self.root.clone(), self.run_dir()] {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&d)
                .map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let _ = std::fs::set_permissions(&self.root, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(self.run_dir(), std::fs::Permissions::from_mode(0o700));
        Ok(())
    }
}

/// The app's folder in its usual place: `~/Library/Application
/// Support/Yahui` on a Mac, the XDG data folder elsewhere.
fn default_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    Some(if cfg!(target_os = "macos") {
        PathBuf::from(home).join("Library/Application Support/Yahui")
    } else {
        match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            Some(d) => PathBuf::from(d).join("yahui"),
            None => PathBuf::from(home).join(".local/share/yahui"),
        }
    })
}

/// The app's home in its usual place (whether or not the app is installed).
pub fn default_home() -> Option<Home> {
    default_root().map(|root| Home { root })
}

/// Whether the source of `state_dir` is also used by Macs that manage this
/// one (a machine hub's registry copies beside it, `../hub/replicas`):
/// then this app's hub leaves it running when it stops or forgets "This
/// Mac".
pub fn source_has_managers(state_dir: &Path) -> bool {
    let Some(dir) = state_dir.parent() else {
        return false;
    };
    std::fs::read_dir(dir.join("hub/replicas"))
        .map(|rd| {
            rd.flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
        .unwrap_or(false)
}

/// `n` random bytes as hex.
pub fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn absolute(p: &Path) -> Result<PathBuf, String> {
    if p.is_absolute() {
        Ok(p.to_owned())
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// This Mac: the logged-in user's Herdr (default session).
    Local,
    /// A machine reached with the user's ssh.
    Ssh,
}

/// One machine the user added. The hub reads the same file as a static
/// machine list (`id`, `label`, `bridge_command`, `transport`; `{self}` is
/// the hub's own executable, so a moved app keeps working).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub label: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_dir: Option<String>,
    /// This Mac's source state (stopped with the hub, removed with the machine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_dir: Option<PathBuf>,
    pub transport: String,
    pub bridge_command: Vec<String>,
    /// "Allow devices to connect directly" for this machine (step 2);
    /// default on (it takes effect only while the Mac allows devices).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_enabled: Option<bool>,
    /// How a paired device reaches this machine directly, as the last sync
    /// found it; the hub publishes it in its machine list (`direct`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct: Option<Direct>,
    /// "Reachable through relay" for this machine (step 3); default on
    /// (it takes effect only while the Mac has a relay).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_enabled: Option<bool>,
    /// The machine hub's random id on the relay (made by the Mac once).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_id: Option<String>,
}

/// A machine's own hub, for the machine directory devices receive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Direct {
    pub gateway_id: String,
    pub cert_sha256: String,
    pub addresses: Vec<String>,
    /// The machine listens for devices now.
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// Why it does not listen although asked to (a port in use).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Step 3: the machine hub's id on the Mac's relay, while it listens
    /// there (devices dial `relay:<the Mac's relay>#<id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_id: Option<String>,
}

/// `machines relay --id ID --set on|off`: "Reachable through relay".
pub fn set_relay_enabled(home: &Home, id: &str, on: bool) -> ExitCode {
    let r = (|| -> Result<Entry, String> {
        let _l = lock_home(home)?;
        let mut f = MachinesFile::load(home)?;
        let e = f
            .machines
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| format!("No machine {id}."))?;
        e.relay_enabled = Some(on);
        let out = e.clone();
        f.save(home)?;
        Ok(out)
    })();
    match r {
        Ok(e) => {
            emit(json!({"event": "done", "machine": e}));
            ExitCode::SUCCESS
        }
        Err(m) => problem(&plain(m)),
    }
}

/// The machine's relay id, made (and saved) the first time it is needed.
pub fn ensure_relay_id(home: &Home, id: &str) -> Result<String, String> {
    let _l = lock_home(home)?;
    let mut f = MachinesFile::load(home)?;
    let e = f
        .machines
        .iter_mut()
        .find(|m| m.id == id)
        .ok_or_else(|| format!("No machine {id}."))?;
    if let Some(r) = e.relay_id.clone().filter(|r| yahui_relay::is_relay_id(r)) {
        return Ok(r);
    }
    let r = yahui_relay::new_relay_id();
    e.relay_id = Some(r.clone());
    f.save(home)?;
    Ok(r)
}

/// Sets (or clears) a machine's `direct` entry; writes only on a change.
pub fn set_direct(home: &Home, id: &str, direct: Option<Direct>) -> Result<(), String> {
    let _l = lock_home(home)?;
    let mut f = MachinesFile::load(home)?;
    let Some(e) = f.machines.iter_mut().find(|m| m.id == id) else {
        return Ok(());
    };
    if e.direct == direct {
        return Ok(());
    }
    e.direct = direct;
    f.save(home)
}

/// `machines direct --id ID --on|--off`: the machine's own setting.
pub fn set_direct_enabled(home: &Home, id: &str, on: bool) -> ExitCode {
    let r = (|| -> Result<Entry, String> {
        let _l = lock_home(home)?;
        let mut f = MachinesFile::load(home)?;
        let e = f
            .machines
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| format!("No machine {id}."))?;
        e.direct_enabled = Some(on);
        let out = e.clone();
        f.save(home)?;
        Ok(out)
    })();
    match r {
        Ok(e) => {
            emit(json!({"event": "done", "machine": e}));
            ExitCode::SUCCESS
        }
        Err(m) => problem(&plain(m)),
    }
}

impl Entry {
    /// The hub's key of this machine (`machines.watch` `hub_key`).
    pub fn hub_key(&self) -> String {
        format!("static:{}", self.id)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MachinesFile {
    #[serde(default)]
    pub machines: Vec<Entry>,
}

pub const LOCAL_ID: &str = "this-mac";

impl MachinesFile {
    pub fn load(home: &Home) -> Result<MachinesFile, String> {
        let p = home.machines_file();
        match std::fs::read(&p) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(MachinesFile::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    pub fn save(&self, home: &Home) -> Result<(), String> {
        home.ensure()?;
        let p = home.machines_file();
        let tmp = home
            .root
            .join(format!(".machines.json.{}.tmp", std::process::id()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.write_all(&serde_json::to_vec_pretty(self).expect("serializes"))
            .and_then(|_| f.sync_all())
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.machines.iter().find(|m| m.id == id)
    }
}

/// The entry of this Mac.
pub fn local_entry(home: &Home, label: &str) -> Entry {
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    Entry {
        id: LOCAL_ID.into(),
        label: label.into(),
        kind: Kind::Local,
        target: None,
        install_dir: None,
        state_dir: Some(home.mac_state()),
        transport: "local".into(),
        bridge_command: {
            let args: Vec<String> = vec![
                "--backend".into(),
                "herdr".into(),
                "--state-dir".into(),
                s(home.mac_state()),
                "--cache-dir".into(),
                s(home.mac_cache()),
                "--socket".into(),
                s(home.mac_socket()),
            ];
            // The usual home: the user's one source in `~/.yahui`, through the
            // never-downgrade rule (crate::localsrc); a test home: its own.
            match home.shared_source_dir() {
                Some(d) => [
                    "{self}".into(),
                    "local-bridge".into(),
                    "--dir".into(),
                    s(d),
                    "--".into(),
                ]
                .into_iter()
                .chain(args)
                .collect(),
                None => ["{self}".into(), "bridge".into()]
                    .into_iter()
                    .chain(args)
                    .collect(),
            }
        },
        direct_enabled: None,
        direct: None,
        relay_enabled: None,
        relay_id: None,
    }
}

pub fn ssh_entry(id: &str, label: &str, target: &str, dir: &InstallDir) -> Entry {
    Entry {
        id: id.into(),
        label: label.into(),
        kind: Kind::Ssh,
        target: Some(target.into()),
        install_dir: Some(dir.as_str().into()),
        state_dir: None,
        transport: "ssh".into(),
        bridge_command: vec![
            "{self}".into(),
            "remote-bridge".into(),
            "--target".into(),
            target.into(),
            "--install-dir".into(),
            dir.as_str().into(),
        ],
        direct_enabled: None,
        direct: None,
        relay_enabled: None,
        relay_id: None,
    }
}

/// Serializes writers of one home (`machines.lock`).
struct HomeLock(#[allow(dead_code)] std::fs::File);

fn lock_home(home: &Home) -> Result<HomeLock, String> {
    home.ensure()?;
    let p = home.root.join("machines.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    // SAFETY: valid fd; blocking lock, released on close.
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
    Ok(HomeLock(f))
}

fn new_id() -> String {
    let mut b = [0u8; 4];
    getrandom(&mut b);
    format!(
        "m-{}",
        b.iter().map(|x| format!("{x:02x}")).collect::<String>()
    )
}

fn getrandom(b: &mut [u8]) {
    use std::io::Read;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(b).is_ok() {
            return;
        }
    }
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        ^ u64::from(std::process::id());
    for (i, x) in b.iter_mut().enumerate() {
        *x = (n >> (i * 8)) as u8;
    }
}

/// Prints one JSON line (the app reads them as they come).
fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn step(step: &str, message: impl Into<String>) {
    emit(json!({"event": "step", "step": step, "message": message.into()}));
}

fn problem(p: &Problem) -> ExitCode {
    emit(json!({"event": "error", "code": p.code, "message": p.message, "remedy": p.remedy}));
    ExitCode::FAILURE
}

fn plain(msg: impl Into<String>) -> Problem {
    Problem::new("failed", msg, "")
}

/// `machines add-local`: this Mac's Herdr (default session).
pub fn add_local(home: &Home, label: Option<&str>, even_without_herdr: bool) -> ExitCode {
    let status = crate::herdr_status::status();
    step(
        "herdr",
        format!("Herdr on this Mac: {}", status.state.word()),
    );
    if status.state != crate::herdr_status::State::Running && !even_without_herdr {
        return problem(&herdr_problem("this Mac", &status.to_json(), None));
    }
    let r = (|| -> Result<Entry, Problem> {
        let _l = lock_home(home).map_err(plain)?;
        let mut f = MachinesFile::load(home).map_err(plain)?;
        if f.get(LOCAL_ID).is_some() {
            return Err(Problem::new(
                "already_added",
                "This Mac is already in Yahui.",
                "",
            ));
        }
        let e = local_entry(
            home,
            label.filter(|l| !l.trim().is_empty()).unwrap_or("This Mac"),
        );
        f.machines.insert(0, e.clone());
        f.save(home).map_err(plain)?;
        Ok(e)
    })();
    match r {
        Ok(e) => {
            emit(json!({"event": "done", "machine": e, "hub_key": e.hub_key()}));
            ExitCode::SUCCESS
        }
        Err(p) => problem(&p),
    }
}

/// What to tell the user when Herdr is missing or stopped on a machine.
pub fn herdr_problem(machine: &str, status: &Value, target: Option<&str>) -> Problem {
    let on = match target {
        Some(t) => format!(" (in a terminal on that machine, e.g. after `ssh {t}`)"),
        None => " in Terminal".into(),
    };
    match status["state"].as_str() {
        Some("not_running") => Problem::new(
            "herdr_not_running",
            format!("Herdr is installed on {machine} but not running."),
            format!("Start it{on} with `herdr`, then check again. Yahui never starts Herdr itself."),
        ),
        _ => Problem::new(
            "herdr_not_installed",
            format!("Herdr is not installed on {machine}."),
            format!("Install it{on} with `curl -fsSL https://herdr.dev/install.sh | sh` (or `brew install herdr`), start it with `herdr`, then check again. Yahui never installs Herdr itself."),
        ),
    }
}

/// `machines add --target T`: reach it, look at it, put the gateway there,
/// find Herdr, save. Progress as JSON lines.
pub fn add_ssh(
    home: &Home,
    target: &str,
    label: Option<&str>,
    dir: &str,
    payloads: Option<&Path>,
    even_without_herdr: bool,
) -> ExitCode {
    let target = match remote::validate_target(target) {
        Ok(t) => t,
        Err(p) => return problem(&p),
    };
    let dir = match InstallDir::parse(dir) {
        Ok(d) => d,
        Err(p) => return problem(&p),
    };
    if let Ok(f) = MachinesFile::load(home) {
        if let Some(e) = f.machines.iter().find(|m| {
            m.target.as_deref() == Some(target.as_str())
                && m.install_dir.as_deref() == Some(dir.as_str())
        }) {
            return problem(&Problem::new(
                "already_added",
                format!("{target} is already in Yahui as “{}”.", e.label),
                "",
            ));
        }
    }
    let ssh = Ssh::new(&target);
    let payloads = remote::payload_dir(payloads);
    step("connect", format!("Connecting to {target}…"));
    let ensured = remote::ensure(&ssh, &dir, &payloads, &mut |what, info| {
        step(
            "upload",
            format!(
                "{} Yahui's gateway for {} {} to {}…",
                if what == "updating" {
                    "Updating"
                } else {
                    "Copying"
                },
                info.os,
                info.arch,
                dir.as_str()
            ),
        );
    });
    let ensured = match ensured {
        Ok(e) => e,
        Err(p) => return problem(&p),
    };
    emit(
        json!({"event": "step", "step": "detect", "message": format!("{} {}", ensured.info.os, ensured.info.arch),
                "os": ensured.info.os, "arch": ensured.info.arch, "uploaded": ensured.uploaded}),
    );
    step("herdr", format!("Looking for Herdr on {target}…"));
    let herdr = match remote::herdr_status(&ssh, &dir) {
        Ok(v) => v,
        Err(p) => return problem(&p),
    };
    if herdr["state"] != "running" && !even_without_herdr {
        return problem(&herdr_problem(&target, &herdr, Some(&target)));
    }
    let r = (|| -> Result<Entry, Problem> {
        let _l = lock_home(home).map_err(plain)?;
        let mut f = MachinesFile::load(home).map_err(plain)?;
        let label = label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .unwrap_or(&target);
        let e = ssh_entry(&new_id(), label, &target, &dir);
        f.machines.push(e.clone());
        f.save(home).map_err(plain)?;
        Ok(e)
    })();
    match r {
        Ok(e) => {
            emit(
                json!({"event": "done", "machine": e, "hub_key": e.hub_key(),
                        "herdr": herdr["state"], "version": ensured.version}),
            );
            ExitCode::SUCCESS
        }
        Err(p) => problem(&p),
    }
}

pub fn rename(home: &Home, id: &str, label: &str) -> ExitCode {
    let label = label.trim();
    if label.is_empty() {
        return problem(&Problem::new("bad_name", "A machine needs a name.", ""));
    }
    let r = (|| -> Result<Entry, Problem> {
        let _l = lock_home(home).map_err(plain)?;
        let mut f = MachinesFile::load(home).map_err(plain)?;
        let e = f
            .machines
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| plain(format!("No machine {id}.")))?;
        e.label = label.into();
        let e = e.clone();
        f.save(home).map_err(plain)?;
        Ok(e)
    })();
    match r {
        Ok(e) => {
            emit(json!({"event": "done", "machine": e}));
            ExitCode::SUCCESS
        }
        Err(p) => problem(&p),
    }
}

/// `machines remove --id ID [--delete-remote-files]`: out of the list (the
/// hub closes its link), Yahui's process there stopped; its files on a
/// remote stay unless asked, and the result says which.
pub fn remove(home: &Home, id: &str, delete_remote: bool) -> ExitCode {
    let r = (|| -> Result<Value, Problem> {
        let _l = lock_home(home).map_err(plain)?;
        let mut f = MachinesFile::load(home).map_err(plain)?;
        let Some(i) = f.machines.iter().position(|m| m.id == id) else {
            return Err(plain(format!("No machine {id}.")));
        };
        let e = f.machines.remove(i);
        f.save(home).map_err(plain)?;
        Ok(json!(e))
    })();
    let e: Entry = match r {
        Ok(v) => serde_json::from_value(v).expect("an entry"),
        Err(p) => return problem(&p),
    };
    // The running hub reads the file on its next poll: until it has closed
    // the machine's link, its bridge would start the source again right
    // after it is stopped (seen as a this-Mac source left running after
    // Remove). Wait for the link to go first (a hub that does
    // not answer has no link to wait for).
    wait_link_gone(home, &e.hub_key(), Duration::from_secs(10));
    match e.kind {
        Kind::Local => {
            // Another Mac that manages this one uses the same source.
            if let Some(s) = e.state_dir.as_ref().filter(|s| !source_has_managers(s)) {
                let _ = crate::daemonctl::stop(s, Duration::from_secs(5));
            }
            emit(json!({"event": "done", "removed": e.id,
                        "message": "This Mac was removed from Yahui. Herdr and your agents keep running."}));
        }
        Kind::Ssh => {
            let target = e.target.clone().unwrap_or_default();
            let dir = InstallDir::parse(e.install_dir.as_deref().unwrap_or(DEFAULT_INSTALL_DIR));
            // This Mac leaves the machine: its registry copy, relay and
            // listening wish there go; another Mac that manages it keeps
            // everything (docs/02-gateway/02.07 "Two Macs").
            let manager = yahui_hub::store::HubStore::open(&home.hub_state())
                .map(|s| s.gateway_id().to_owned())
                .unwrap_or_default();
            let gone = match dir {
                Ok(dir) => {
                    let ssh = Ssh::new(&target);
                    remote::remove(&ssh, &dir, &manager, delete_remote).map_err(|p| (p, dir))
                }
                Err(p) => Err((p, InstallDir::parse(DEFAULT_INSTALL_DIR).unwrap())),
            };
            let shown = e
                .install_dir
                .clone()
                .unwrap_or_else(|| DEFAULT_INSTALL_DIR.into());
            let (files, message) = match gone {
                Ok(r) if r.managers_left > 0 => ("kept_shared", format!("{} was removed from Yahui. Another Mac still uses Yahui there, so its files in {shown} stay.", e.label)),
                Ok(r) if r.gone => ("deleted", format!("{} was removed from Yahui, and Yahui's files in {shown} on it were deleted.", e.label)),
                Ok(_) if delete_remote => ("kept_other", format!("{} was removed from Yahui. Yahui's files in {shown} were deleted; the folder stays because it holds other files.", e.label)),
                Ok(_) => ("kept", format!("{} was removed from Yahui. Yahui's files stay on it in {shown}; delete that folder there to remove them.", e.label)),
                Err((p, _)) => ("unknown", format!("{} was removed from Yahui, but Yahui could not reach it ({}) — its files stay in {shown} there.", e.label, p.message)),
            };
            emit(
                json!({"event": "done", "removed": e.id, "remote_files": files, "message": message}),
            );
        }
    }
    ExitCode::SUCCESS
}

/// Waits (at most `limit`) until the running hub no longer has a link for
/// `key`; returns at once when no hub answers.
fn wait_link_gone(home: &Home, key: &str, limit: Duration) {
    let deadline = std::time::Instant::now() + limit;
    loop {
        let has = match hub_links(&home.socket()) {
            Ok(l) => l["links"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x["key"] == key)),
            Err(_) => false,
        };
        if !has || std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // The link's task has been told to stop; give its bridge a moment to end.
    std::thread::sleep(Duration::from_millis(300));
}

/// `machines list`: the file, with each machine's link from the running
/// hub (`hub.links` on the owner's socket) when it answers.
pub fn list(home: &Home) -> ExitCode {
    let f = match MachinesFile::load(home) {
        Ok(f) => f,
        Err(e) => return problem(&plain(e)),
    };
    let links = hub_links(&home.socket()).ok();
    let machines: Vec<Value> = f
        .machines
        .iter()
        .map(|e| {
            let link = links.as_ref().and_then(|l| {
                l["links"]
                    .as_array()?
                    .iter()
                    .find(|x| x["key"] == e.hub_key())
                    .cloned()
            });
            json!({"machine": e, "hub_key": e.hub_key(), "link": link})
        })
        .collect();
    emit(json!({"event": "list", "machines": machines, "hub": links.is_some()}));
    ExitCode::SUCCESS
}

/// One request to the hub on the owner's socket (framed JSON-RPC).
pub fn hub_links(socket: &Path) -> Result<Value, String> {
    use std::io::Read;
    let mut s = std::os::unix::net::UnixStream::connect(socket).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let mut send = |v: Value| -> Result<(), String> {
        let b = serde_json::to_vec(&v).unwrap();
        let mut f = (b.len() as u32).to_be_bytes().to_vec();
        f.extend(b);
        s.write_all(&f).map_err(|e| e.to_string())
    };
    send(
        json!({"jsonrpc": "2.0", "id": "hello", "method": "session.hello",
                "params": {"protocols": {}, "device_id": crate::OWNER_DEVICE,
                           "client": {"platform": "yahui-gateway", "version": crate::VERSION}}}),
    )?;
    send(json!({"jsonrpc": "2.0", "id": "links", "method": "hub.links", "params": {}}))?;
    loop {
        let mut h = [0u8; 4];
        s.read_exact(&mut h).map_err(|e| e.to_string())?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
        if v["id"] == "hello" && v.get("error").is_some() {
            return Err(v["error"].to_string());
        }
        if v["id"] == "links" {
            return v.get("result").cloned().ok_or_else(|| v.to_string());
        }
    }
}

/// The name devices show for this hub: the Mac's Computer Name
/// (`scutil --get ComputerName`), else the host name.
pub fn computer_name() -> String {
    if cfg!(target_os = "macos") {
        if let Ok(o) = std::process::Command::new("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .stderr(std::process::Stdio::null())
            .output()
        {
            let n = String::from_utf8_lossy(&o.stdout).trim().to_owned();
            if o.status.success() && !n.is_empty() {
                return n;
            }
        }
    }
    let mut buf = [0u8; 256];
    // SAFETY: buf is writable for its length.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let s = String::from_utf8_lossy(&buf[..end]).trim().to_owned();
        if !s.is_empty() {
            return s;
        }
    }
    "Yahui".into()
}

/// `app-hub --home DIR`: the app's hub. Prints one JSON line
/// `{"event":"ready","gateway_id","socket","version"}` once its identity
/// exists, then serves until `hub.stop` or a signal (never with its parent).
pub fn app_hub(home: &Home, log_level: Option<&str>) -> ExitCode {
    yahui_hub::cli::init_logging(log_level);
    let fail = |msg: String| {
        emit(json!({"event": "error", "code": "hub_failed", "message": msg, "remedy": ""}));
        ExitCode::FAILURE
    };
    if let Err(e) = home.ensure() {
        return fail(e);
    }
    // One hub per home.
    let lock_path = home.run_dir().join("app-hub.lock");
    let lock = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
    {
        Ok(f) => f,
        Err(e) => return fail(format!("{}: {e}", lock_path.display())),
    };
    // SAFETY: valid fd.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        emit(json!({"event": "error", "code": "already_running",
                    "message": "Yahui's hub is already running for this user.",
                    "remedy": "Stop it in Settings › Hub first."}));
        return ExitCode::from(3);
    }
    // The holder's pid, so `hub-ctl stop` can signal a hub that no longer answers.
    {
        let mut f = &lock;
        let _ = f.set_len(0);
        let _ = writeln!(f, "{}", std::process::id());
        let _ = f.flush();
    }
    // What the hub's bind would refuse, said before "ready" (the app waits for it).
    let sock = home.socket();
    if sock.as_os_str().len() > yahui_hub::local::MAX_SOCKET_PATH {
        emit(json!({"event": "error", "code": "path_too_long",
                    "message": format!("Yahui's folder is too deep for its socket ({}).", sock.display()),
                    "remedy": "Start Yahui with a shorter --home."}));
        return ExitCode::FAILURE;
    }
    if let Err(e) = yahui_hub::local::check_private_dir(&home.run_dir()) {
        return fail(e);
    }
    if !home.machines_file().exists() {
        if let Err(e) = MachinesFile::default().save(home) {
            return fail(e);
        }
    }
    // An older app's This Mac (its own source) moves to the user's one source.
    match crate::localsrc::migrate(home) {
        Ok(true) => tracing::info!("this Mac moved to the shared source in ~/.yahui"),
        Ok(false) => {}
        Err(e) => tracing::warn!("this Mac's entry could not be moved to the shared source: {e}"),
    }
    let default_tcp = "127.0.0.1:0".parse().expect("valid");
    let mut cfg = yahui_hub::HubConfig::new(home.hub_state(), default_tcp);
    cfg.listen = None;
    // Devices connect only once the owner allows it (Settings › Devices).
    cfg.listen_settings = true;
    cfg.listen_unix = Some(home.socket());
    cfg.version = crate::version();
    cfg.hub_name = computer_name();
    cfg.names = yahui_hub::addresses::local_host_name()
        .into_iter()
        .collect();
    if std::env::var_os("YAHUI_NO_TAILSCALE").is_none() {
        cfg.tailscale_cli = yahui_hub::addresses::default_tailscale_cli();
    }
    // Tests pair over loopback on one computer (debug builds only).
    #[cfg(debug_assertions)]
    {
        cfg.offer_loopback = std::env::var_os("YAHUI_GATEWAY_TEST_LOOPBACK").is_some();
        crate::test_loopback_only(&mut cfg);
    }
    cfg.poll_interval = Duration::from_millis(1000);
    // Herdr's saved machines on this Mac name the machines (read only).
    cfg.providers = vec![std::sync::Arc::new(
        yahui_hub::discovery::StaticFileProvider::new(
            home.machines_file(),
            yahui_hub::discovery::default_herdr_endpoints(),
        ),
    )];
    let gateway_id = match yahui_hub::store::HubStore::open(&home.hub_state()) {
        Ok(s) => s.gateway_id().to_owned(),
        Err(e) => return fail(e.to_string()),
    };
    emit(
        json!({"event": "ready", "gateway_id": gateway_id, "socket": home.socket(),
                "version": crate::version()}),
    );
    // Step 2: the device registry and direct access on every machine.
    let code = yahui_hub::cli::run_with(cfg, false, |hub| {
        crate::replicate::spawn(home.clone(), std::sync::Arc::downgrade(hub))
    });
    // This Mac's source stops with the hub (remote ones keep running
    // there), unless another Mac manages this one through the same source.
    if let Ok(f) = MachinesFile::load(home) {
        for e in f.machines.iter().filter(|e| e.kind == Kind::Local) {
            if let Some(s) = e.state_dir.as_ref().filter(|s| !source_has_managers(s)) {
                let _ = crate::daemonctl::stop(s, Duration::from_secs(5));
            }
        }
    }
    drop(lock);
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_the_hubs_static_list() {
        let t = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(t.path())).unwrap();
        let mut f = MachinesFile::default();
        f.machines.push(local_entry(&home, "This Mac"));
        f.machines.push(ssh_entry(
            "m-1",
            "me@box",
            "me@box",
            &InstallDir::parse("~/.yahui").unwrap(),
        ));
        f.save(&home).unwrap();
        let mode = std::fs::metadata(home.machines_file())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let bytes = std::fs::read(home.machines_file()).unwrap();
        let specs = yahui_hub::discovery::parse_static(&bytes).unwrap();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].key, "static:this-mac");
        assert_eq!(specs[0].transport, yahui_protocol::hub::Transport::Local);
        assert_eq!(specs[1].key, "static:m-1");
        assert_eq!(specs[1].transport, yahui_protocol::hub::Transport::Ssh);
        // `{self}` is the hub's own executable.
        assert_ne!(specs[1].bridge[0], "{self}");
        assert_eq!(&specs[1].bridge[1..3], ["remote-bridge", "--target"]);
        assert_eq!(MachinesFile::load(&home).unwrap().machines, f.machines);
    }
}
