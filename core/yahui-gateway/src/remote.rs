//! Machines reached over ssh (v0.0.1 "Add Machine"): reachability, the
//! remote's OS and architecture, the matching gateway binary uploaded to an
//! install directory there (`~/.yahui` by default), Herdr detected there,
//! and the bridge that brings the machine online.
//!
//! ssh is the user's own: their `~/.ssh/config`, keys and agent. Yahui
//! never asks for or stores a password or key: every ssh runs with
//! `BatchMode=yes`, so a login that would need interaction fails, and the
//! failure is turned into what the user should do in a terminal first
//! ([`classify`]). `YAHUI_SSH` replaces the `ssh` program (tests use a fake
//! that runs the remote command locally).
//!
//! Layout of the install directory (created 0700):
//! - `yahui-gateway`: the gateway; replaced by upload to
//!   `yahui-gateway.new.<tag>` (one per attempt, removed again when the
//!   attempt fails; ones left by an attempt that was cut off go with the
//!   next upload, [`upload_script`]) and a rename (the former one stays as
//!   `yahui-gateway.prev`);
//! - `state/`, `cache/`, `run/source.sock`: the source daemon's.
//!
//! Updates: `yahui-gateway remote-bridge` (the hub's bridge command for such
//! a machine) asks the remote gateway what it is (`build-info`) before every
//! connection. A machine is never given an older gateway (several Macs may
//! manage one machine with different Yahui versions, docs/02-gateway/02.07
//! "Two Macs"): when the remote's is older (or missing) it uploads this
//! one, renames it into place and stops only the old source daemon and
//! machine hub of that install directory, never Herdr or an agent; while it
//! does, it reports `yahui-status: updating` on stderr, which the hub shows
//! as the machine's activity. A newer one is used as it is when it still
//! accepts this gateway's management commands ([`MANAGE_VERSION`]),
//! otherwise the machine is refused with "runs a newer Yahui" ([`decide`]).

use serde::Serialize;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

/// The interface a managing gateway uses on a machine over ssh: the
/// `bridge`, `stop` and `machine-hub sync|stop|forget` command lines, the
/// sync's stdin and its answer. A gateway accepts managers of every
/// version in its `manage` range; one that changes the interface
/// incompatibly raises this and its range's minimum.
pub const MANAGE_VERSION: u32 = 1;

/// The build number as a marker in the executable, `yahui-build-number=YYYYMMDD.HHMM`: the
/// packaging scripts check the Linux gateways, which they cannot run, by it (a plain use of
/// the number is folded into the code and leaves no string to find).
#[used]
static BUILD_NUMBER_MARK: &str = concat!("yahui-build-number=", env!("YAHUI_BUILD_NUMBER"));

/// What a gateway says of itself (`yahui-gateway build-info`, one JSON line).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Build {
    /// The product version and commit (`0.0.3 (1a2b3c4d5e6f)`).
    pub version: String,
    /// The build number: when this build was made, UTC `YYYYMMDD.HHMM`
    /// (the Mac app's CFBundleVersion of the same build); empty unknown.
    #[serde(default)]
    pub build_number: String,
    /// The managing gateways it accepts ([`MANAGE_VERSION`]s, inclusive);
    /// `[0, 0]` for a gateway that predates `build-info`.
    #[serde(default)]
    pub manage: [u32; 2],
}

impl Build {
    /// This build (debug builds: `YAHUI_GATEWAY_TEST_VERSION`,
    /// `YAHUI_GATEWAY_TEST_BUILD_NUMBER`, `YAHUI_GATEWAY_TEST_MANAGE` "min-max",
    /// so tests can play other versions).
    pub fn this() -> Build {
        #[allow(unused_mut)]
        let mut b = Build {
            version: crate::version(),
            build_number: env!("YAHUI_BUILD_NUMBER").to_owned(),
            manage: [MANAGE_VERSION, MANAGE_VERSION],
        };
        #[cfg(debug_assertions)]
        {
            if let Ok(n) = std::env::var("YAHUI_GATEWAY_TEST_BUILD_NUMBER") {
                b.build_number = n;
            }
            if let Some((lo, hi)) = std::env::var("YAHUI_GATEWAY_TEST_MANAGE")
                .ok()
                .and_then(|v| {
                    let (a, z) = v.split_once('-')?;
                    Some((a.parse().ok()?, z.parse().ok()?))
                })
            {
                b.manage = [lo, hi];
            }
        }
        b
    }

    /// A gateway that only has a `--version` line (before `build-info`).
    pub fn legacy(line: &str) -> Build {
        let line = line.trim();
        Build {
            version: line
                .strip_prefix("yahui-gateway ")
                .unwrap_or(line)
                .to_owned(),
            build_number: String::new(),
            manage: [0, 0],
        }
    }

    /// The product version (`0.0.3`, `0.0.1-dev`).
    pub fn product(&self) -> &str {
        self.version.split(" (").next().unwrap_or("").trim()
    }

    pub fn accepts_manager(&self, manage: u32) -> bool {
        self.manage[0] <= manage && manage <= self.manage[1]
    }
}

/// Orders two builds: the product version (numbers, then a release above
/// its pre-releases), then the build number (when the build was made; an
/// unknown one is the oldest).
pub fn compare(a: &Build, b: &Build) -> std::cmp::Ordering {
    fn key(v: &str) -> (Vec<u64>, bool, String) {
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (v, None),
        };
        let nums = core
            .split('.')
            .map(|n| n.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>();
        (nums, pre.is_none(), pre.unwrap_or("").to_owned())
    }
    let (mut an, ar, ap) = key(a.product());
    let (mut bn, br, bp) = key(b.product());
    let len = an.len().max(bn.len());
    an.resize(len, 0);
    bn.resize(len, 0);
    an.cmp(&bn)
        .then(ar.cmp(&br))
        .then(ap.cmp(&bp))
        .then(build_key(&a.build_number).cmp(&build_key(&b.build_number)))
}

/// A build number `YYYYMMDD.HHMM` as (date, time); `(0, 0)` unknown.
fn build_key(n: &str) -> (u64, u64) {
    n.split_once('.')
        .and_then(|(d, t)| Some((d.parse().ok()?, t.parse().ok()?)))
        .unwrap_or((0, 0))
}

/// What a managing gateway does with the gateway it finds on a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// None there: upload this one.
    Install,
    /// This very build, or another build of the same rank: keep it.
    Current,
    /// An older one: replace it with this one.
    Replace,
    /// A newer one that accepts this manager: use it as it is.
    Newer,
    /// A newer one that does not accept this manager: leave it alone and
    /// say "runs a newer Yahui: update Yahui on this Mac".
    NewerIncompatible,
}

/// The rule that cannot flap between two managers of different versions:
/// a machine's gateway only ever moves up, so each new version replaces
/// it once and the older manager then uses it (or, when the newer one no
/// longer accepts its commands, says so and touches nothing).
pub fn decide(installed: Option<&Build>, ours: &Build) -> Decision {
    let Some(i) = installed else {
        return Decision::Install;
    };
    if i.version == ours.version {
        return Decision::Current;
    }
    if i.manage == [0, 0] {
        // Before `build-info`: older than any manager that asks for it.
        return Decision::Replace;
    }
    match compare(i, ours) {
        std::cmp::Ordering::Less => Decision::Replace,
        std::cmp::Ordering::Equal => Decision::Current,
        std::cmp::Ordering::Greater if i.accepts_manager(MANAGE_VERSION) => Decision::Newer,
        std::cmp::Ordering::Greater => Decision::NewerIncompatible,
    }
}

/// Something the user can act on: what happened and what to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
    pub remedy: String,
}

impl Problem {
    pub fn new(code: &str, message: impl Into<String>, remedy: impl Into<String>) -> Problem {
        Problem {
            code: code.into(),
            message: message.into(),
            remedy: remedy.into(),
        }
    }

    /// One line (the hub shows a bridge's last stderr line as the error).
    pub fn line(&self) -> String {
        if self.remedy.is_empty() {
            self.message.clone()
        } else {
            format!("{} {}", self.message, self.remedy)
        }
    }
}

/// `user@host`, `host` or an ssh config alias. Refuses what ssh would
/// read as an option or what cannot be a destination.
pub fn validate_target(t: &str) -> Result<String, Problem> {
    let t = t.trim();
    let bad = || {
        Problem::new(
            "bad_target",
            format!("“{t}” is not an ssh destination."),
            "Enter it as user@host (or a host name from your ~/.ssh/config).",
        )
    };
    if t.is_empty() || t.starts_with('-') || t.len() > 255 {
        return Err(bad());
    }
    // Herdr's saved machines may use ssh's URI form, `ssh://[user@]host[:port]`
    // (ssh takes it as the destination as it is).
    let rest = t.strip_prefix("ssh://").unwrap_or(t);
    let ok = rest
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "@._-:[]%".contains(c));
    if rest.is_empty()
        || rest.starts_with('-')
        || !ok
        || rest.matches('@').count() > 1
        || rest.ends_with('@')
    {
        return Err(bad());
    }
    Ok(t.to_owned())
}

/// The host part of a destination (for messages).
pub fn host_of(target: &str) -> &str {
    let t = target.strip_prefix("ssh://").unwrap_or(target);
    t.rsplit('@').next().unwrap_or(t)
}

/// An install directory on the remote: `~/…` (under the remote user's
/// home) or absolute, of plain characters only (it is put into a shell
/// line in double quotes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallDir(String);

pub const DEFAULT_INSTALL_DIR: &str = "~/.yahui";

impl InstallDir {
    pub fn parse(s: &str) -> Result<InstallDir, Problem> {
        let s = s.trim().trim_end_matches('/');
        let bad = || {
            Problem::new(
                "bad_install_dir",
                format!("“{s}” cannot be Yahui's folder on the machine."),
                "Use a path under ~/ or an absolute path, of letters, digits, '.', '_', '-' and '/'.",
            )
        };
        let rooted = s.starts_with("~/") || (s.starts_with('/') && s.len() > 1);
        let plain = s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/~".contains(c));
        let tilde_ok = !s.get(1..).unwrap_or_default().contains('~');
        let no_dots = s.split('/').all(|c| c != ".." && c != ".");
        if !rooted || !plain || !tilde_ok || !no_dots || s == "~" {
            return Err(bad());
        }
        Ok(InstallDir(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The directory as a double-quoted shell word on the remote.
    pub fn sh(&self) -> String {
        match self.0.strip_prefix("~/") {
            Some(rest) => format!("\"$HOME/{rest}\""),
            None => format!("\"{}\"", self.0),
        }
    }
}

/// How one remote command ended.
#[derive(Debug)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The user's ssh, non-interactive.
#[derive(Debug, Clone)]
pub struct Ssh {
    pub program: String,
    pub target: String,
}

impl Ssh {
    pub fn new(target: &str) -> Ssh {
        Ssh {
            program: std::env::var("YAHUI_SSH")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "ssh".into()),
            target: target.to_owned(),
        }
    }

    /// `ssh … target "sh -c '<script>'"`: the script runs in `sh` whatever
    /// the remote user's login shell is. Scripts never contain a single quote.
    pub fn command(&self, script: &str) -> Command {
        assert!(
            !script.contains('\''),
            "remote scripts are single-quote free"
        );
        let mut c = Command::new(&self.program);
        c.args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "--",
            &self.target,
            &format!("sh -c '{script}'"),
        ]);
        c
    }

    /// Runs `script` there with `stdin` (a file to send) and a time limit.
    pub fn run(
        &self,
        script: &str,
        stdin: Option<&Path>,
        timeout: Duration,
    ) -> Result<Output, Problem> {
        let mut cmd = self.command(script);
        cmd.stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            Problem::new(
                "no_ssh",
                format!("Yahui could not run ssh ({}: {e}).", self.program),
                "Yahui uses the ssh that comes with macOS (/usr/bin/ssh).",
            )
        })?;
        let feeder = stdin.map(|p| {
            let mut to = child.stdin.take().expect("piped");
            let p = p.to_owned();
            std::thread::spawn(move || -> std::io::Result<()> {
                let mut f = std::fs::File::open(&p)?;
                std::io::copy(&mut f, &mut to)?;
                to.flush()
            })
        });
        let mut out = child.stdout.take().expect("piped");
        let mut err = child.stderr.take().expect("piped");
        let out_t = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = out.read_to_string(&mut s);
            s
        });
        let err_t = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => break None,
            }
        };
        if let Some(f) = feeder {
            let _ = f.join();
        }
        let stdout = out_t.join().unwrap_or_default();
        let stderr = err_t.join().unwrap_or_default();
        match status {
            None => Err(Problem::new(
                "timeout",
                format!("{} did not answer in time.", host_of(&self.target)),
                format!(
                    "Check that `ssh {}` works in Terminal, then try again.",
                    self.target
                ),
            )),
            Some(st) => Ok(Output {
                status: st.code(),
                stdout,
                stderr,
            }),
        }
    }

    /// Like [`Ssh::run`], but an ssh failure (exit 255) or a failing
    /// script is a [`Problem`].
    pub fn run_ok(
        &self,
        script: &str,
        stdin: Option<&Path>,
        timeout: Duration,
        what: &str,
    ) -> Result<String, Problem> {
        let o = self.run(script, stdin, timeout)?;
        match o.status {
            Some(0) => Ok(o.stdout),
            Some(255) | None => Err(classify(&o.stderr, &self.target)),
            Some(code) => Err(Problem::new(
                "remote_failed",
                format!(
                    "{what} failed on {} ({}).",
                    host_of(&self.target),
                    last_line(&o.stderr).unwrap_or(&format!("exit status {code}"))
                ),
                "",
            )),
        }
    }
}

fn last_line(s: &str) -> Option<&str> {
    s.lines().map(str::trim).rfind(|l| !l.is_empty())
}

/// What an ssh failure means for the user, and what they should run in a
/// terminal before trying again.
pub fn classify(stderr: &str, target: &str) -> Problem {
    let host = host_of(target);
    let s = stderr.to_ascii_lowercase();
    let has = |n: &str| s.contains(n);
    if has("remote host identification has changed") {
        return Problem::new(
            "host_key_changed",
            format!("The host key of {host} changed since you last connected."),
            format!("If you expect that, run `ssh-keygen -R {host}` in Terminal, then `ssh {target}` once to accept the new key, and try again."),
        );
    }
    if has("host key verification failed") || has("no ") && has("host key is known") {
        return Problem::new(
            "host_key_unknown",
            format!("ssh does not know {host} yet."),
            format!("Open Terminal, run `ssh {target}` once and answer “yes”, then try again."),
        );
    }
    if has("permission denied") || has("too many authentication failures") {
        return Problem::new(
            "auth",
            format!("ssh could not log in to {target} without a password or passphrase prompt."),
            format!("Yahui never asks for passwords. In Terminal, set up a key (`ssh-copy-id {target}`) or add yours to the agent (`ssh-add`), check that `ssh {target}` logs in without a prompt, then try again."),
        );
    }
    if has("could not resolve hostname")
        || has("name or service not known")
        || has("nodename nor servname")
    {
        return Problem::new(
            "unknown_host",
            format!("{host} is not a known host name."),
            "Check the name, or add the host to your ~/.ssh/config.",
        );
    }
    if has("connection refused") {
        return Problem::new(
            "refused",
            format!("{host} refused the ssh connection."),
            "Check that an ssh server runs there (on a Mac: System Settings › General › Sharing › Remote Login).",
        );
    }
    if has("timed out")
        || has("no route to host")
        || has("network is unreachable")
        || has("host is down")
    {
        return Problem::new(
            "unreachable",
            format!("{host} cannot be reached."),
            "Check that it is on and on your network (or VPN), then try again.",
        );
    }
    let detail = last_line(stderr).unwrap_or("ssh failed");
    Problem::new(
        "ssh_failed",
        format!("ssh to {target} failed: {detail}"),
        format!("Run `ssh {target}` in Terminal to see what it needs, then try again."),
    )
}

/// What the probe learned about the remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoteInfo {
    /// `uname -s`: `Linux`, `Darwin`.
    pub os: String,
    /// `uname -m`: `x86_64`, `aarch64`, `arm64`.
    pub arch: String,
    pub home: String,
    /// The installed gateway's `--version` line, if there is one.
    pub installed: Option<String>,
    /// What the installed gateway says of itself (`build-info`; one from
    /// before it: made from its version line).
    pub build: Option<Build>,
}

const TAG: &str = "yahui-probe-";

pub fn probe_script(dir: &InstallDir) -> String {
    format!(
        "D={}; echo \"{TAG}os=$(uname -s)\"; echo \"{TAG}arch=$(uname -m)\"; echo \"{TAG}home=$HOME\"; \
         if [ -x \"$D/yahui-gateway\" ]; then echo \"{TAG}version=$(\"$D/yahui-gateway\" --version 2>/dev/null | head -n 1)\"; \
         echo \"{TAG}build=$(\"$D/yahui-gateway\" build-info 2>/dev/null | head -n 1)\"; fi",
        dir.sh()
    )
}

pub fn parse_probe(out: &str) -> Option<RemoteInfo> {
    let get = |k: &str| {
        out.lines()
            .filter_map(|l| l.trim().strip_prefix(TAG))
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_owned)
    };
    let installed = get("version").filter(|v| !v.trim().is_empty());
    let build = get("build")
        .and_then(|b| serde_json::from_str::<Build>(b.trim()).ok())
        .or_else(|| installed.as_deref().map(Build::legacy));
    Some(RemoteInfo {
        os: get("os")?,
        arch: get("arch")?,
        home: get("home").unwrap_or_default(),
        installed,
        build,
    })
}

pub fn probe(ssh: &Ssh, dir: &InstallDir) -> Result<RemoteInfo, Problem> {
    let out = ssh.run_ok(
        &probe_script(dir),
        None,
        Duration::from_secs(30),
        "Looking at the machine",
    )?;
    parse_probe(&out).ok_or_else(|| {
        Problem::new(
            "probe_failed",
            format!("{} did not say what system it runs.", host_of(&ssh.target)),
            "Yahui needs a Unix shell (sh, uname) on the machine.",
        )
    })
}

/// The gateway build a remote needs: `linux-x86_64`, `linux-aarch64`, or
/// this Mac's own (`darwin-<this arch>`).
pub fn platform(info: &RemoteInfo) -> Result<String, Problem> {
    let arch = match info.arch.as_str() {
        "x86_64" | "amd64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        other => other,
    };
    let os = info.os.to_ascii_lowercase();
    match (os.as_str(), arch) {
        ("linux", "x86_64" | "aarch64") => Ok(format!("linux-{arch}")),
        ("darwin", a) if a == std::env::consts::ARCH => Ok(format!("darwin-{a}")),
        _ => Err(Problem::new(
            "unsupported_platform",
            format!("Yahui does not run on {} {} yet.", info.os, info.arch),
            "Yahui runs on Linux (x86_64 or arm64) and on Macs with Apple silicon.",
        )),
    }
}

/// Where the gateways for other machines are: `--payload-dir`,
/// `YAHUI_PAYLOAD_DIR`, else beside this executable (`../Resources/remote`
/// in the app bundle, `remote/` in a plain directory).
pub fn payload_dir(given: Option<&Path>) -> PathBuf {
    if let Some(p) = given {
        return p.to_owned();
    }
    if let Some(p) = std::env::var_os("YAHUI_PAYLOAD_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(Path::to_owned).unwrap_or_default();
    let bundled = dir.join("../Resources/remote");
    if bundled.is_dir() {
        return bundled;
    }
    dir.join("remote")
}

/// The local file to upload for `platform`.
pub fn payload(platform: &str, dir: &Path) -> Result<PathBuf, Problem> {
    if platform == format!("darwin-{}", std::env::consts::ARCH) && cfg!(target_os = "macos") {
        // Debug builds: a payload of this platform in `YAHUI_PAYLOAD_DIR` (a
        // test playing another Mac's build, tests/two_macs.rs) goes instead.
        #[cfg(debug_assertions)]
        {
            let p = dir.join(format!("yahui-gateway-{platform}"));
            if std::env::var_os("YAHUI_PAYLOAD_DIR").is_some() && p.is_file() {
                return Ok(p);
            }
        }
        return std::env::current_exe()
            .map_err(|e| Problem::new("payload_missing", e.to_string(), ""));
    }
    let p = dir.join(format!("yahui-gateway-{platform}"));
    if p.is_file() {
        Ok(p)
    } else {
        Err(Problem::new(
            "payload_missing",
            format!(
                "This Yahui has no gateway for {platform} (looked for {}).",
                p.display()
            ),
            "Download the full Yahui app again; it carries the gateways for Linux machines.",
        ))
    }
}

/// What [`ensure`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ensured {
    pub info: RemoteInfo,
    pub platform: String,
    /// The version now installed (this build's, or a newer one kept).
    pub version: String,
    /// The version line replaced, when there was one.
    pub previous: Option<String>,
    pub uploaded: bool,
    /// The machine runs a newer gateway than this one, used as it is.
    pub newer: bool,
}

/// "Runs a newer Yahui": the machine's gateway is newer than this one and
/// no longer takes this one's commands. Nothing there is touched.
pub fn newer_problem(target: &str, installed: &Build) -> Problem {
    Problem::new(
        "newer_yahui",
        format!(
            "{} runs a newer Yahui ({}).",
            host_of(target),
            installed.product()
        ),
        "Update Yahui on this Mac to use it.",
    )
}

/// An upload's name on the machine until it is renamed into place:
/// `yahui-gateway.new.<tag>`, one per attempt.
pub const UPLOAD_PREFIX: &str = "yahui-gateway.new.";

/// An upload left this long untouched is an earlier attempt's, ended before
/// it could remove its file; a running upload (another manager's) grows all
/// the time, and ssh gives up on a link silent for about a minute.
pub const STALE_UPLOAD_MINUTES: u32 = 2;

/// The script that uploads stdin (`size` bytes) as `new` in `dir` and prints
/// what it says it is (`build-info`). Stale uploads go first ([`UPLOAD_PREFIX`]
/// directly in `dir`, older than [`STALE_UPLOAD_MINUTES`]); `new` goes again
/// when anything fails, also when the stream ends early (the Mac side was
/// stopped mid-upload), so an attempt leaves no partial file behind.
pub fn upload_script(dir: &InstallDir, new: &str, size: u64) -> String {
    format!(
        "D={}; N=\"$D/{new}\"; mkdir -p \"$D\" && chmod 700 \"$D\" || exit 1; \
         find \"$D\" -maxdepth 1 -type f -name \"{UPLOAD_PREFIX}*\" -mmin +{STALE_UPLOAD_MINUTES} \
         -exec rm -f {{}} + 2>/dev/null; \
         if cat > \"$N\" && S=$(wc -c < \"$N\") && [ $S -eq {size} ] && chmod 755 \"$N\" && \
         \"$N\" build-info; then :; else rm -f \"$N\"; exit 1; fi",
        dir.sh()
    )
}

fn kept(info: RemoteInfo, platform: String, newer: bool) -> Ensured {
    let version = info
        .build
        .as_ref()
        .map(|b| b.version.clone())
        .unwrap_or_default();
    Ensured {
        platform,
        version,
        previous: info.installed.clone(),
        uploaded: false,
        newer,
        info,
    }
}

/// Makes sure the remote has a gateway this one can use in `dir`
/// ([`decide`]): uploads this build when there is none or an older one,
/// renames it into place and stops only the old source daemon and machine
/// hub of `dir`; keeps a newer one. `progress` hears `installing` /
/// `updating` before an upload.
pub fn ensure(
    ssh: &Ssh,
    dir: &InstallDir,
    payloads: &Path,
    progress: &mut dyn FnMut(&str, &RemoteInfo),
) -> Result<Ensured, Problem> {
    let info = probe(ssh, dir)?;
    let platform = platform(&info)?;
    let ours = Build::this();
    match decide(info.build.as_ref(), &ours) {
        Decision::Current => return Ok(kept(info, platform, false)),
        Decision::Newer => return Ok(kept(info, platform, true)),
        Decision::NewerIncompatible => {
            return Err(newer_problem(
                &ssh.target,
                info.build.as_ref().expect("installed"),
            ))
        }
        Decision::Install | Decision::Replace => {}
    }
    let file = payload(&platform, payloads)?;
    let size = std::fs::metadata(&file)
        .map_err(|e| Problem::new("payload_missing", format!("{}: {e}", file.display()), ""))?
        .len();
    progress(
        if info.installed.is_some() {
            "updating"
        } else {
            "installing"
        },
        &info,
    );
    // Uploaded under a name of its own (another manager may be uploading
    // at the same time), checked, then put in place. Unless it got there,
    // it goes again, whatever ended the attempt.
    let new = format!(
        "{UPLOAD_PREFIX}{}-{}",
        std::process::id(),
        crate::machines::random_hex(4)
    );
    let r = replace(ssh, dir, &file, size, &new, info, platform, &ours);
    if !r.as_ref().is_ok_and(|e| e.uploaded) {
        let _ = ssh.run(
            &format!("D={}; rm -f \"$D/{new}\"", dir.sh()),
            None,
            Duration::from_secs(30),
        );
    }
    r
}

/// [`ensure`] from the upload of `file` as `new` on.
#[allow(clippy::too_many_arguments)]
fn replace(
    ssh: &Ssh,
    dir: &InstallDir,
    file: &Path,
    size: u64,
    new: &str,
    info: RemoteInfo,
    platform: String,
    ours: &Build,
) -> Result<Ensured, Problem> {
    let d = dir.sh();
    let got = ssh.run_ok(
        &upload_script(dir, new, size),
        Some(file),
        Duration::from_secs(600),
        "Copying Yahui's gateway",
    )?;
    let got_build = last_line(&got).and_then(|l| serde_json::from_str::<Build>(l).ok());
    if got_build.as_ref().map(|b| b.version.as_str()) != Some(ours.version.as_str()) {
        let got = last_line(&got).unwrap_or_default();
        return Err(Problem::new(
            "upload_failed",
            format!(
                "The gateway copied to {} reports “{got}” instead of “{}”.",
                host_of(&ssh.target),
                ours.version
            ),
            "Try again; if it repeats, the machine may not be able to run it.",
        ));
    }
    // Another manager may have put a newer one there meanwhile: never
    // replace that (the rule above, asked again just before the rename).
    let again = probe(ssh, dir)?;
    match decide(again.build.as_ref(), ours) {
        Decision::NewerIncompatible => {
            return Err(newer_problem(
                &ssh.target,
                again.build.as_ref().expect("installed"),
            ))
        }
        dec @ (Decision::Current | Decision::Newer) => {
            return Ok(kept(again, platform, dec == Decision::Newer))
        }
        Decision::Install | Decision::Replace => {}
    }
    // Into place by rename; then, when it replaced an older one, the old
    // daemon (if one runs) stops, so the next bridge starts the new one.
    // Only Yahui's own processes. A first install stops nothing: a source
    // running there then is the Yahui app's own on that machine (a Mac that
    // is also an app host), started from the app.
    let stop_old = if info.build.is_some() {
        " && ./yahui-gateway stop --state-dir \"$D/state\" && \
         { ./yahui-gateway machine-hub stop --home \"$D\" >/dev/null 2>&1 || true; }"
    } else {
        ""
    };
    let finish = format!(
        "D={d}; cd \"$D\" && if [ -e yahui-gateway ]; then mv -f yahui-gateway yahui-gateway.prev; fi && \
         mv -f {new} yahui-gateway{stop_old}"
    );
    ssh.run_ok(
        &finish,
        None,
        Duration::from_secs(60),
        "Starting the new gateway",
    )?;
    Ok(Ensured {
        platform,
        version: ours.version.clone(),
        previous: info.installed.clone(),
        uploaded: true,
        newer: false,
        info,
    })
}

/// The shell line that runs the bridge in `dir` (the source's default
/// backends: Herdr and herdr-core, one session each).
pub fn bridge_script(dir: &InstallDir) -> String {
    format!(
        "D={}; exec \"$D/yahui-gateway\" bridge --state-dir \"$D/state\" \
         --cache-dir \"$D/cache\" --socket \"$D/run/source.sock\"",
        dir.sh()
    )
}

/// Herdr's and herdr-core's state on the remote (its `backend-status`).
pub fn backend_status(ssh: &Ssh, dir: &InstallDir) -> Result<Value, Problem> {
    let out = ssh.run_ok(
        &format!("D={}; \"$D/yahui-gateway\" backend-status", dir.sh()),
        None,
        Duration::from_secs(30),
        "Looking for Herdr and herdr-core",
    )?;
    serde_json::from_str(last_line(&out).unwrap_or_default()).map_err(|_| {
        Problem::new(
            "probe_failed",
            format!(
                "Yahui could not read the state of Herdr and herdr-core on {}.",
                host_of(&ssh.target)
            ),
            "",
        )
    })
}

/// What [`remove`] did on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// `dir` is gone.
    pub gone: bool,
    /// Other Macs still manage the machine: their registries, relay,
    /// listener, the source and the gateway stay.
    pub managers_left: u64,
}

/// This manager leaves the machine (`machine-hub forget`): its registry
/// copy, relay and listening wish go there. Only when no manager is left
/// do the machine hub and (unless the Mac app on that machine uses it) the
/// source stop, and with `delete` Yahui's files in `dir` go (only those:
/// the gateway, its state, cache and socket directories, then `dir` itself
/// if nothing else is in it).
pub fn remove(
    ssh: &Ssh,
    dir: &InstallDir,
    manager: &str,
    delete: bool,
) -> Result<Removed, Problem> {
    let d = dir.sh();
    if manager.is_empty()
        || !manager
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(Problem::new(
            "failed",
            "This Mac's hub has no valid id.",
            "",
        ));
    }
    let script = format!(
        "D={d}; if [ -x \"$D/yahui-gateway\" ]; then \"$D/yahui-gateway\" machine-hub forget --home \"$D\" --manager {manager}{}; fi; \
         if [ -e \"$D\" ]; then echo yahui-dir=kept; else echo yahui-dir=gone; fi",
        if delete { " --delete-files" } else { "" }
    );
    let out = ssh.run_ok(
        &script,
        None,
        Duration::from_secs(60),
        "Removing Yahui's files",
    )?;
    let left = out
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .find(|v| v["event"] == "forgotten")
        .and_then(|v| v["managers_left"].as_u64())
        .unwrap_or(0);
    Ok(Removed {
        gone: out.contains("yahui-dir=gone"),
        managers_left: left,
    })
}

/// `yahui-gateway remote-bridge --target T [--install-dir D]`: the hub's
/// bridge command for a machine added over ssh. Brings the remote gateway
/// to this build's version, then becomes `ssh T <bridge>` (stdio passed
/// through). Problems go to stderr as one line, which the hub shows.
pub fn run_bridge(target: &str, dir: &str, payloads: Option<&Path>) -> ExitCode {
    let fail = |p: Problem| {
        eprintln!("{}", p.line());
        ExitCode::FAILURE
    };
    let target = match validate_target(target) {
        Ok(t) => t,
        Err(p) => return fail(p),
    };
    let dir = match InstallDir::parse(dir) {
        Ok(d) => d,
        Err(p) => return fail(p),
    };
    let ssh = Ssh::new(&target);
    let payloads = payload_dir(payloads);
    let r = ensure(&ssh, &dir, &payloads, &mut |what, _| {
        eprintln!("{} {what}", yahui_hub::link::STATUS_PREFIX);
    });
    match r {
        Ok(e) => {
            if e.uploaded {
                eprintln!("{}", yahui_hub::link::STATUS_PREFIX);
            }
        }
        Err(p) => return fail(p),
    }
    use std::os::unix::process::CommandExt;
    let err = ssh.command(&bridge_script(&dir)).exec();
    fail(Problem::new(
        "no_ssh",
        format!("Yahui could not run ssh: {err}"),
        "",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_and_install_dirs_are_checked() {
        assert_eq!(validate_target(" me@box ").unwrap(), "me@box");
        assert!(validate_target("box.local").is_ok());
        assert!(validate_target("me@[::1]").is_ok());
        assert!(validate_target("ssh://me@box:2222").is_ok());
        assert!(validate_target("ssh://box").is_ok());
        assert_eq!(host_of("ssh://me@box:2222"), "box:2222");
        for bad in [
            "",
            "-oProxyCommand=x",
            "a b",
            "me@",
            "a@b@c",
            "x;y",
            "x'y",
            "ssh://",
            "ssh://-oX",
            "ssh://a/b",
        ] {
            assert!(validate_target(bad).is_err(), "{bad}");
        }
        assert_eq!(
            InstallDir::parse("~/.yahui").unwrap().sh(),
            "\"$HOME/.yahui\""
        );
        assert_eq!(
            InstallDir::parse("~/yahui-tmp/release-test/").unwrap().sh(),
            "\"$HOME/yahui-tmp/release-test\""
        );
        assert_eq!(InstallDir::parse("/opt/y").unwrap().sh(), "\"/opt/y\"");
        for bad in [
            "", "~", "rel/dir", "~/a b", "~/$(x)", "~/../x", "/", "~/a\"b", "~/a~b",
        ] {
            assert!(InstallDir::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ssh_failures_say_what_to_run() {
        let p = classify("Host key verification failed.\r\n", "me@box");
        assert_eq!(p.code, "host_key_unknown");
        assert!(p.remedy.contains("ssh me@box"), "{p:?}");
        let p = classify("me@box: Permission denied (publickey,password).", "me@box");
        assert_eq!(p.code, "auth");
        assert!(p.remedy.contains("ssh-copy-id me@box"), "{p:?}");
        assert_eq!(
            classify(
                "ssh: Could not resolve hostname box: nodename nor servname provided",
                "box"
            )
            .code,
            "unknown_host"
        );
        assert_eq!(
            classify(
                "ssh: connect to host box port 22: Connection refused",
                "box"
            )
            .code,
            "refused"
        );
        assert_eq!(
            classify(
                "ssh: connect to host box port 22: Operation timed out",
                "box"
            )
            .code,
            "unreachable"
        );
        assert_eq!(
            classify("@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@\nHost key verification failed.", "box").code,
            "host_key_changed"
        );
        let p = classify(
            "kex_exchange_identification: read: Connection reset by peer",
            "box",
        );
        assert_eq!(p.code, "ssh_failed");
        assert!(p.message.contains("Connection reset"), "{p:?}");
    }

    fn b(version: &str, n: &str, manage: [u32; 2]) -> Build {
        Build {
            version: version.into(),
            build_number: n.into(),
            manage,
        }
    }

    #[test]
    fn a_machine_gateway_only_moves_up() {
        let m = [MANAGE_VERSION, MANAGE_VERSION];
        let ours = b("0.0.3 (aaa)", "20261210.1000", m);
        assert_eq!(decide(None, &ours), Decision::Install);
        assert_eq!(decide(Some(&ours.clone()), &ours), Decision::Current);
        assert_eq!(
            decide(Some(&b("0.0.2 (bbb)", "20261210.1900", m)), &ours),
            Decision::Replace
        );
        assert_eq!(
            decide(Some(&b("0.0.4 (bbb)", "20261209.0500", m)), &ours),
            Decision::Newer
        );
        assert_eq!(
            decide(Some(&b("0.0.10 (b)", "20261201.0100", m)), &ours),
            Decision::Newer
        );
        assert_eq!(
            decide(
                Some(&b(
                    "0.1.0 (b)",
                    "20261201.0100",
                    [MANAGE_VERSION + 1, MANAGE_VERSION + 1]
                )),
                &ours
            ),
            Decision::NewerIncompatible
        );
        // One product version, two builds: the later build wins; same
        // rank: kept (two rebuilds never replace each other).
        assert_eq!(
            decide(Some(&b("0.0.3 (bbb)", "20261210.0959", m)), &ours),
            Decision::Replace
        );
        assert_eq!(
            decide(Some(&b("0.0.3 (bbb)", "20261210.1001", m)), &ours),
            Decision::Newer
        );
        assert_eq!(
            decide(Some(&b("0.0.3 (bbb)", "20261210.1000", m)), &ours),
            Decision::Current
        );
        // A release is above its pre-releases.
        assert_eq!(
            decide(Some(&b("0.0.3-dev (c)", "20261211.0500", m)), &ours),
            Decision::Replace
        );
        // Before build-info: always older.
        assert_eq!(
            decide(Some(&Build::legacy("yahui-gateway 9.9.9 (x)")), &ours),
            Decision::Replace
        );
        // Two managers of different versions never undo each other: each
        // decides on what the other left.
        let old = b("0.0.3 (a)", "20261201.0100", m);
        let new = b("0.0.4 (b)", "20261202.0100", m);
        assert_eq!(decide(Some(&old), &new), Decision::Replace);
        assert_eq!(decide(Some(&new), &old), Decision::Newer);
        assert_eq!(decide(Some(&new), &new), Decision::Current);
    }

    #[test]
    fn builds_of_one_version_are_ordered_by_build_number_not_commit_time() {
        // Commit times are rewritten (squashes, moved timestamps): the
        // installed build's commit looks later, but ours was built later.
        let parse = |s: &str| serde_json::from_str::<Build>(s).unwrap();
        let installed = parse(
            r#"{"version":"0.0.3 (bbb)","commit_time":200,"build_number":"20261210.0959","manage":[1,1]}"#,
        );
        let ours = parse(
            r#"{"version":"0.0.3 (aaa)","commit_time":100,"build_number":"20261210.1000","manage":[1,1]}"#,
        );
        assert_eq!(decide(Some(&installed), &ours), Decision::Replace);
        assert_eq!(decide(Some(&ours), &installed), Decision::Newer);
        // Across days, and an unknown build number is the oldest.
        let next_day = parse(
            r#"{"version":"0.0.3 (ccc)","commit_time":1,"build_number":"20261211.0001","manage":[1,1]}"#,
        );
        assert_eq!(decide(Some(&ours), &next_day), Decision::Replace);
        let unknown = parse(r#"{"version":"0.0.3 (ddd)","commit_time":9999,"manage":[1,1]}"#);
        assert_eq!(decide(Some(&unknown), &ours), Decision::Replace);
    }

    #[test]
    fn the_probe_reads_build_info() {
        let i = parse_probe("yahui-probe-os=Linux\nyahui-probe-arch=x86_64\nyahui-probe-version=yahui-gateway 0.0.4 (b)\nyahui-probe-build={\"version\":\"0.0.4 (b)\",\"build_number\":\"20261210.0700\",\"manage\":[1,2]}\n").unwrap();
        assert_eq!(i.build, Some(b("0.0.4 (b)", "20261210.0700", [1, 2])));
        // A gateway before build-info prints its version line (or nothing).
        let i = parse_probe("yahui-probe-os=Linux\nyahui-probe-arch=x86_64\nyahui-probe-version=yahui-gateway 0.0.0 (old)\nyahui-probe-build=yahui-gateway 0.0.0 (old)\n").unwrap();
        assert_eq!(i.build, Some(b("0.0.0 (old)", "", [0, 0])));
        let i = parse_probe("yahui-probe-os=Linux\nyahui-probe-arch=x86_64\n").unwrap();
        assert_eq!(i.build, None);
    }

    #[test]
    fn the_probe_is_parsed_through_noise() {
        let out =
            "Welcome!\nyahui-probe-os=Linux\nyahui-probe-arch=aarch64\nyahui-probe-home=/home/me\n";
        let i = parse_probe(out).unwrap();
        assert_eq!(i.installed, None);
        assert_eq!(platform(&i).unwrap(), "linux-aarch64");
        let i = parse_probe("yahui-probe-os=Linux\nyahui-probe-arch=x86_64\nyahui-probe-version=yahui-gateway 0.0.1 (abc)\n").unwrap();
        assert_eq!(i.installed.as_deref(), Some("yahui-gateway 0.0.1 (abc)"));
        assert_eq!(platform(&i).unwrap(), "linux-x86_64");
        let i = parse_probe("yahui-probe-os=FreeBSD\nyahui-probe-arch=amd64\n").unwrap();
        assert_eq!(platform(&i).unwrap_err().code, "unsupported_platform");
        assert!(parse_probe("nothing").is_none());
        assert!(!probe_script(&InstallDir::parse("~/.yahui").unwrap()).contains('\''));
        assert!(!bridge_script(&InstallDir::parse("~/.yahui").unwrap()).contains('\''));
        let up = upload_script(&InstallDir::parse("~/.yahui").unwrap(), "x", 1);
        assert!(!up.contains('\''));
    }

    /// A Linux x86_64 "machine" in a temporary directory: `ssh` runs the
    /// remote command here with HOME = `home` and a `uname` of that
    /// platform. With the file `cut` present, an upload gets only the first
    /// 40 bytes and the link then drops (every later ssh fails), as when the
    /// Mac side is stopped mid-upload. The payload is a script that says it
    /// is this build. Its ssh and payload are children of the test process:
    /// it holds `SPAWN_LOCK` while it lives.
    struct Machine {
        t: tempfile::TempDir,
        _spawns: std::sync::MutexGuard<'static, ()>,
    }

    impl Machine {
        fn new() -> Machine {
            use std::os::unix::fs::PermissionsExt;
            let _spawns = crate::SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let t = tempfile::tempdir().unwrap();
            let r = t.path().display().to_string();
            let exe = |rel: &str, body: String| {
                let p = t.path().join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, body).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            };
            exe(
                "bin/ssh",
                format!(
                    "#!/bin/sh\n\
                     while [ $# -gt 0 ]; do case \"$1\" in -o) shift 2;; --) shift; break;; *) break;; esac; done\n\
                     shift\n\
                     [ -e '{r}/dropped' ] && {{ echo 'ssh: connect to host box port 22: Operation timed out' >&2; exit 255; }}\n\
                     export PATH='{r}/fakebin':\"$PATH\" HOME='{r}/home'\n\
                     case \"$*\" in *'cat > '*) if [ -e '{r}/cut' ]; then\n\
                       head -c 40 | /bin/sh -c \"$*\"; : > '{r}/dropped'\n\
                       echo 'Connection to box closed by remote host.' >&2; exit 255; fi;; esac\n\
                     exec /bin/sh -c \"$*\"\n"
                ),
            );
            exe(
                "fakebin/uname",
                "#!/bin/sh\ncase \"$1\" in -m) echo x86_64;; *) echo Linux;; esac\n".into(),
            );
            let build = serde_json::to_string(&Build::this()).unwrap();
            exe(
                "payloads/yahui-gateway-linux-x86_64",
                format!(
                    "#!/bin/sh\n# A stand-in for the gateway, long enough to be cut short.\n\
                     case \"$1\" in\n  build-info) echo '{build}' ;;\n  \
                     --version) echo 'yahui-gateway {}' ;;\nesac\n",
                    Build::this().version
                ),
            );
            std::fs::create_dir_all(t.path().join("home/.yahui")).unwrap();
            Machine { t, _spawns }
        }

        fn ssh(&self) -> Ssh {
            Ssh {
                program: self.t.path().join("bin/ssh").display().to_string(),
                target: "box".into(),
            }
        }

        fn dir(&self) -> PathBuf {
            self.t.path().join("home/.yahui")
        }

        fn ensure(&self) -> Result<Ensured, Problem> {
            ensure(
                &self.ssh(),
                &InstallDir::parse(DEFAULT_INSTALL_DIR).unwrap(),
                &self.t.path().join("payloads"),
                &mut |_, _| {},
            )
        }

        fn uploads(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(self.dir())
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(UPLOAD_PREFIX))
                .collect();
            v.sort();
            v
        }
    }

    /// An attempt whose upload ends early (the Mac side stopped, the link
    /// gone, so the Mac cannot clean up afterwards) leaves no partial
    /// gateway on the machine.
    #[test]
    fn an_upload_cut_short_leaves_no_file() {
        let m = Machine::new();
        std::fs::write(m.t.path().join("cut"), b"").unwrap();
        let err = m.ensure().unwrap_err();
        assert_eq!(err.code, "ssh_failed", "{err:?}");
        assert_eq!(m.uploads(), Vec::<String>::new());
        assert!(!m.dir().join("yahui-gateway").exists());
    }

    /// An upload first removes earlier attempts' leftovers: only names of
    /// this pattern directly in the install directory, and only those left
    /// untouched for a while (a running upload of another manager stays).
    #[test]
    fn an_upload_removes_stale_uploads_first() {
        let m = Machine::new();
        let d = m.dir();
        let ago = |p: &Path, secs: u64| {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - Duration::from_secs(secs))
                .unwrap();
        };
        std::fs::create_dir_all(d.join("sub")).unwrap();
        for (name, secs) in [
            ("yahui-gateway.new.111-aaaaaaaa", 600),
            ("yahui-gateway.new.222-bbbbbbbb", 0),
            ("yahui-gateway.new", 600),
            ("notes-yahui-gateway.new.x", 600),
            ("sub/yahui-gateway.new.333-cccccccc", 600),
        ] {
            std::fs::write(d.join(name), b"partial").unwrap();
            ago(&d.join(name), secs);
        }
        let e = m.ensure().unwrap();
        assert!(e.uploaded);
        assert_eq!(m.uploads(), ["yahui-gateway.new.222-bbbbbbbb"]);
        for kept in [
            "yahui-gateway.new",
            "notes-yahui-gateway.new.x",
            "sub/yahui-gateway.new.333-cccccccc",
        ] {
            assert!(d.join(kept).exists(), "{kept}");
        }
        let got = std::process::Command::new(d.join("yahui-gateway"))
            .arg("build-info")
            .output()
            .unwrap();
        let got: Build = serde_json::from_slice(&got.stdout).unwrap();
        assert_eq!(got.version, Build::this().version);
    }
}
