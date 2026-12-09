//! "This Mac" in the user's one source in `~/.yahui` (docs/02-gateway/02.07
//! "Two Macs": one source per machine).
//!
//! The app's This Mac runs `yahui-gateway local-bridge --dir ~/.yahui -- <bridge
//! args>`. Before it bridges, the same rule a Mac applies to a machine's
//! gateway over ssh ([`remote::decide`]) is applied here, locally, to the
//! gateway in that folder (which another Mac that manages this one may have
//! installed, and whose source may already run):
//! - none, or older than this app's: this app's gateway is installed there
//!   (renamed into place, the old one kept as `.prev`), and the source (and
//!   machine hub) the old one ran are stopped, so the bridge starts the new
//!   source; another Mac's bridge reconnects to it by itself;
//! - the same, or newer and still taking this app's commands: used as it is;
//! - newer and no longer taking them: nothing is touched, and This Mac says
//!   "This Mac runs a newer Yahui (x.y.z) installed by another Mac. Update
//!   Yahui on this Mac." (the bridge's last stderr line is the link's error).
//!
//! The bridge then runs from that folder's gateway, so every manager of this
//! Mac uses one source of one build.
//!
//! [`migrate`]: at hub start, a This Mac entry an older app wrote (its own
//! source under the app's folder, `mac/state`) is moved to the shared source;
//! its old source is stopped (by its own state folder's lock), and its state
//! moves along when the shared one has none yet (the machine keeps its id).

use crate::remote::{self, Build, Decision, Problem};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

/// Test variables of this process (a debug build playing another version)
/// that must not leak into the folder's gateway when it is asked.
const TEST_VARS: [&str; 3] = [
    "YAHUI_GATEWAY_TEST_VERSION",
    "YAHUI_GATEWAY_TEST_MANAGE",
    "YAHUI_GATEWAY_TEST_BUILD_NUMBER",
];

/// What the gateway in `dir` says it is (`None`: no gateway there).
pub fn installed(dir: &Path) -> Option<Build> {
    let bin = dir.join("yahui-gateway");
    if !bin.is_file() {
        return None;
    }
    let ask = |arg: &str| {
        let mut c = Command::new(&bin);
        c.arg(arg).stdin(Stdio::null()).stderr(Stdio::null());
        for v in TEST_VARS {
            c.env_remove(v);
        }
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    if let Some(b) = ask("build-info").and_then(|s| {
        s.lines()
            .rev()
            .find_map(|l| serde_json::from_str::<Build>(l.trim()).ok())
    }) {
        return Some(b);
    }
    ask("--version")
        .and_then(|s| s.lines().next().map(str::to_owned))
        .filter(|l| !l.trim().is_empty())
        .map(|l| Build::legacy(&l))
}

/// The file this app installs into `dir`: its own gateway (debug builds: a
/// payload of this platform in `YAHUI_PAYLOAD_DIR`, a test playing another
/// app's build).
fn own_payload() -> Result<PathBuf, Problem> {
    #[cfg(debug_assertions)]
    {
        if let Some(d) = std::env::var_os("YAHUI_PAYLOAD_DIR").filter(|v| !v.is_empty()) {
            let os = if cfg!(target_os = "macos") {
                "darwin"
            } else {
                "linux"
            };
            let p = Path::new(&d).join(format!("yahui-gateway-{os}-{}", std::env::consts::ARCH));
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    std::env::current_exe().map_err(|e| Problem::new("payload_missing", e.to_string(), ""))
}

/// "This Mac runs a newer Yahui (x.y.z) installed by another Mac."
pub fn newer_problem(b: &Build) -> Problem {
    Problem::new(
        "newer_yahui",
        format!(
            "This Mac runs a newer Yahui ({}) installed by another Mac.",
            b.product()
        ),
        "Update Yahui on this Mac.",
    )
}

struct Lock(#[allow(dead_code)] std::fs::File);

fn lock(dir: &Path) -> Result<Lock, Problem> {
    let p = dir.join(".install.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&p)
        .map_err(|e| Problem::new("failed", format!("{}: {e}", p.display()), ""))?;
    // SAFETY: valid fd; blocking lock, released on close.
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
    Ok(Lock(f))
}

/// What [`ensure`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    Replaced { previous: String },
    Used { newer: bool },
}

/// Applies the never-downgrade rule to the gateway in `dir` (see the module).
pub fn ensure(dir: &Path) -> Result<Outcome, Problem> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| Problem::new("failed", format!("{}: {e}", dir.display()), ""))?;
    let ours = Build::this();
    let _l = lock(dir)?;
    let before = installed(dir);
    match remote::decide(before.as_ref(), &ours) {
        Decision::Current => return Ok(Outcome::Used { newer: false }),
        Decision::Newer => return Ok(Outcome::Used { newer: true }),
        Decision::NewerIncompatible => {
            return Err(newer_problem(before.as_ref().expect("installed")))
        }
        Decision::Install | Decision::Replace => {}
    }
    let src = own_payload()?;
    let new = dir.join(format!(
        "yahui-gateway.new.{}-{}",
        std::process::id(),
        crate::machines::random_hex(4)
    ));
    let fail = |e: String| Problem::new("failed", e, "");
    std::fs::copy(&src, &new).map_err(|e| fail(format!("{}: {e}", new.display())))?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| fail(e.to_string()))?;
    // What it says it is must be this build (else every connection would replace it again).
    let got = Command::new(&new)
        .arg("build-info")
        .env_remove(TEST_VARS[0])
        .env_remove(TEST_VARS[1])
        .env_remove(TEST_VARS[2])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .rev()
                .find_map(|l| serde_json::from_str::<Build>(l.trim()).ok())
        });
    if got.as_ref().map(|b| b.version.as_str()) != Some(ours.version.as_str()) {
        let _ = std::fs::remove_file(&new);
        return Err(Problem::new(
            "upload_failed",
            format!(
                "The gateway copied to {} reports “{}” instead of “{}”.",
                dir.display(),
                got.map(|b| b.version).unwrap_or_default(),
                ours.version
            ),
            "Download Yahui again.",
        ));
    }
    // Another Mac may have put a newer one there meanwhile (over ssh, no lock): asked again.
    let again = installed(dir);
    if !matches!(
        remote::decide(again.as_ref(), &ours),
        Decision::Install | Decision::Replace
    ) {
        let _ = std::fs::remove_file(&new);
        return match remote::decide(again.as_ref(), &ours) {
            Decision::NewerIncompatible => Err(newer_problem(again.as_ref().expect("installed"))),
            d => Ok(Outcome::Used {
                newer: d == Decision::Newer,
            }),
        };
    }
    let bin = dir.join("yahui-gateway");
    if bin.exists() {
        let _ = std::fs::rename(&bin, dir.join("yahui-gateway.prev"));
    }
    std::fs::rename(&new, &bin).map_err(|e| fail(format!("{}: {e}", bin.display())))?;
    let Some(prev) = before else {
        return Ok(Outcome::Installed);
    };
    // The old build's source (and machine hub) stop; the bridge below starts
    // the new source, and another Mac's hub reconnects to it.
    let _ = crate::daemonctl::stop(&dir.join("state"), Duration::from_secs(10));
    let _ = Command::new(&bin)
        .args(["machine-hub", "stop", "--home"])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    Ok(Outcome::Replaced {
        previous: prev.version,
    })
}

/// `local-bridge --dir D -- ARGS`: [`ensure`], then `D/yahui-gateway bridge ARGS`.
pub fn bridge(dir: &Path, args: &[String]) -> ExitCode {
    match ensure(dir) {
        Ok(o) => {
            if let Outcome::Replaced { previous } = &o {
                eprintln!("yahui-gateway: replaced {previous} in {}", dir.display());
            }
        }
        Err(p) => {
            eprintln!("{}", p.line());
            let _ = std::io::stderr().flush();
            return ExitCode::FAILURE;
        }
    }
    let err = Command::new(dir.join("yahui-gateway"))
        .arg("bridge")
        .args(args)
        .exec();
    eprintln!(
        "yahui-gateway: could not run the bridge in {}: {err}",
        dir.display()
    );
    ExitCode::FAILURE
}

/// An older entry's bridge command on the shared source: the wanted prefix
/// (`{self} local-bridge --dir D --`), then the old bridge's arguments with
/// its folders (`--state-dir`, `--cache-dir`, `--socket`) the wanted ones.
fn rewritten(old: &[String], want: &[String]) -> Vec<String> {
    let (Some(k), Some(w)) = (
        old.iter().position(|a| a == "bridge"),
        want.iter().position(|a| a == "--"),
    ) else {
        return want.to_vec();
    };
    let wanted = |flag: &str| {
        want.iter()
            .position(|a| a == flag)
            .and_then(|i| want.get(i + 1))
            .cloned()
    };
    let mut out: Vec<String> = want[..=w].to_vec();
    let mut tail = old[k + 1..].iter();
    while let Some(a) = tail.next() {
        out.push(a.clone());
        if matches!(a.as_str(), "--state-dir" | "--cache-dir" | "--socket") {
            let v = tail.next();
            out.push(wanted(a).or_else(|| v.cloned()).unwrap_or_default());
        }
    }
    out
}

/// The app's This Mac entry, rewritten to the shared source when an older
/// app stored its own (see the module). Returns whether the file changed.
pub fn migrate(home: &crate::machines::Home) -> Result<bool, String> {
    use crate::machines::{local_entry, Kind, MachinesFile};
    if !home.shares_user_source() {
        return Ok(false);
    }
    let mut f = MachinesFile::load(home)?;
    let mut changed = false;
    for e in f.machines.iter_mut().filter(|e| e.kind == Kind::Local) {
        let want = local_entry(home, &e.label);
        let shared = e.state_dir.as_deref() == want.state_dir.as_deref()
            && e.bridge_command.get(1).map(String::as_str) == Some("local-bridge");
        if shared {
            continue;
        }
        let new_state = want.state_dir.clone().expect("a local entry has its state");
        if let Some(old) = e.state_dir.clone().filter(|o| *o != new_state) {
            // Only that source: the daemon of that state folder, by its own lock and pid.
            let _ = crate::daemonctl::stop(&old, Duration::from_secs(10));
            // Its state moves along when the shared source has none yet: the machine keeps its id.
            if !new_state.exists() && old.is_dir() {
                if let Some(p) = new_state.parent() {
                    let _ = std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(p);
                }
                let _ = std::fs::rename(&old, &new_state);
                if let (Some(oc), Some(nc)) = (
                    old.parent().map(|p| p.join("cache")),
                    new_state.parent().map(|p| p.join("cache")),
                ) {
                    if oc.is_dir() && !nc.exists() {
                        let _ = std::fs::rename(oc, nc);
                    }
                }
            }
        }
        // The same id, label and settings; the shared source's paths and command
        // (the old bridge's other arguments kept: its backend).
        e.bridge_command = rewritten(&e.bridge_command, &want.bridge_command);
        e.state_dir = want.state_dir;
        changed = true;
    }
    if changed {
        f.save(home)?;
    }
    Ok(changed)
}
