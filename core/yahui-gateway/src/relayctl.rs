//! The relay on the Mac (step 3, docs/02-gateway/02.08-relay.md):
//! `yahui-gateway relay prepare|setup|show|rotate|remove|check`.
//!
//! The owner deploys the Worker into their own Cloudflare account with
//! Cloudflare's `cf` CLI (`relay/cloudflare`, `cf deploy`) and pastes its
//! URL here. Yahui makes the relay credential (a random secret) and writes
//! only its SHA-256 into a secrets file that `cf deploy --secrets-file`
//! uploads as the Worker's `RELAY_TOKEN_SHA256`: Yahui never holds
//! Cloudflare credentials, and the credential itself never leaves this Mac
//! except to the owner's machines (over ssh, with the registry) and paired
//! devices (inside their secure connection, after pairing).
//!
//! Or the owner runs the relay on their own server (`--kind selfhost`,
//! `yahui-gateway relay serve`): `relay prepare --kind selfhost` writes a
//! kit (the Linux gateway, Docker Compose with Caddy, a systemd unit, the
//! credentials file with only the hash) into `<home>/relay/selfhost` and
//! prints the commands that copy it to the server, start it, and later
//! replace the credentials file (rotation). Which kind the Mac uses is in
//! `hub/relay-kind.json`; without it, Cloudflare (the first kind).
//!
//! A self-hosted relay has a role (`relay-kind.json` `role`): the operator
//! (this Mac owns the server; its commands touch only its own entry in the
//! relay's users file) or a member (`relay join --url`: only its hash goes
//! to the operator; `relay check` sets it up once accepted). `relay prompt`
//! prepares a set-up and prints the prompt for the owner's coding agent,
//! which follows the bundled guide (`docs/guides/relay-setup.md`).
//!
//! Every command prints JSON lines on stdout, like `hub-ctl`:
//! - `relay prepare` → the credential is made before the first deploy;
//!   `{"event":"relay","pending":true,"deploy_command",…}` (selfhost:
//!   `"kind":"selfhost","kit_dir","copy_command","start_command",…`)
//! - `relay setup --url URL` → `{"event":"relay", …, "secret_command"}`
//! - `relay show` → `{"event":"relay", …}` (never the credential)
//! - `relay rotate` → a new credential waits beside the old one; the
//!   Worker is told to accept both (`secret_command`). `relay rotate
//!   --finish` moves everyone to it once the Worker accepts it and prints
//!   the command that retires the old one.
//! - `relay remove` → the Mac stops using the relay (machines follow).
//! - `relay check [--url URL]` → `{"event":"relay_check","version","gateway_version",
//!   "protocol","credential_accepted"}`: the Worker answers and takes the
//!   credential, without any Cloudflare credentials.
//!
//! Errors: `{"event":"error","code","message","remedy"}` and exit 1.

use crate::hubctl::OwnerConn;
use crate::machines::Home;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use yahui_hub::store::{HubStore, RelaySettings};

/// The Worker's name (`relay/cloudflare/cloudflare.config.ts`).
pub const WORKER: &str = "yahui-relay";

/// Which relay the owner runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The Worker in the owner's Cloudflare account.
    #[default]
    Cloudflare,
    /// `yahui-gateway relay serve` on the owner's own server.
    Selfhost,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Cloudflare => "cloudflare",
            Kind::Selfhost => "selfhost",
        }
    }
}

/// This Mac's part in a self-hosted relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// This Mac deploys and owns the server (its own entry in the users
    /// file; never the others').
    #[default]
    Operator,
    /// This Mac joins someone else's relay: the operator adds its hash.
    Member,
}

impl Role {
    fn word(self) -> &'static str {
        match self {
            Role::Operator => "operator",
            Role::Member => "member",
        }
    }
}

/// What `relay prompt` asks the owner's coding agent to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Task {
    Setup,
    Rotate,
    Upgrade,
    Remove,
}

/// `hub/relay-kind.json`: the kind and, for a self-hosted relay, the role
/// and what its commands name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct KindFile {
    kind: Kind,
    #[serde(default, skip_serializing_if = "is_operator")]
    role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arch: Option<String>,
    /// The relay's URL before it is set up (a member's relay, the
    /// operator's planned domain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

fn is_operator(r: &Role) -> bool {
    *r == Role::Operator
}

/// This Mac's label in a relay's users file: its computer name, reduced
/// to letters, digits, space, `.`, `_` and `-` (it goes into a shell
/// command line in double quotes), at most 60 characters.
pub fn own_label() -> String {
    let n: String = crate::machines::computer_name()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " ._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let n = n.trim().to_owned();
    if n.is_empty() {
        "Mac".into()
    } else {
        n
    }
}

fn kind_path(home: &Home) -> PathBuf {
    home.hub_state().join("relay-kind.json")
}

fn load_kind(home: &Home) -> KindFile {
    std::fs::read(kind_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_kind(home: &Home, k: Option<&KindFile>) -> Result<(), String> {
    match k {
        Some(k) => {
            std::fs::create_dir_all(home.hub_state()).map_err(|e| e.to_string())?;
            yahui_hub::store::write_private(&kind_path(home), &serde_json::to_vec(k).expect("json"))
                .map_err(|e| e.to_string())
        }
        None => match std::fs::remove_file(kind_path(home)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        },
    }
}

/// The self-hosted relay's kit (`relay/selfhost` of the checkout, built
/// into this gateway): name, contents, mode.
pub const KIT_FILES: &[(&str, &str, u32)] = &[
    (
        "Dockerfile",
        include_str!("../../../relay/selfhost/Dockerfile"),
        0o644,
    ),
    (
        "docker-compose.yml",
        include_str!("../../../relay/selfhost/docker-compose.yml"),
        0o644,
    ),
    (
        "Caddyfile",
        include_str!("../../../relay/selfhost/Caddyfile"),
        0o644,
    ),
    (
        "relay.env.example",
        include_str!("../../../relay/selfhost/relay.env.example"),
        0o644,
    ),
    (
        "start.sh",
        include_str!("../../../relay/selfhost/start.sh"),
        0o755,
    ),
    (
        "yahui-relay.service",
        include_str!("../../../relay/selfhost/yahui-relay.service"),
        0o644,
    ),
    (
        "README.md",
        include_str!("../../../relay/selfhost/README.md"),
        0o644,
    ),
];

/// The relay set-up guide (`docs/guides/relay-setup.md`), written next to
/// the files it names (the kit, the Worker project) as `relay-setup.md`:
/// the owner's coding agent follows it offline.
pub const GUIDE: &str = include_str!("../../../docs/guides/relay-setup.md");
pub const GUIDE_NAME: &str = "relay-setup.md";

/// Where the kit goes on the server (relative to the ssh user's home).
pub const SERVER_DIR: &str = "yahui-relay";

/// The kit on this Mac: `<home>/relay/selfhost`.
pub fn kit_dir(home: &Home) -> PathBuf {
    home.root.join("relay/selfhost")
}

/// The credentials file of the kit: the relay's users file (only hashes,
/// 0600), with this Mac's own entry.
pub fn kit_credentials(home: &Home) -> PathBuf {
    kit_dir(home).join("config/credentials")
}

fn set_mode(p: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
        .map_err(|e| format!("{}: {e}", p.display()))
}

fn write_if_changed(p: &Path, data: &[u8], mode: u32) -> Result<(), String> {
    if std::fs::read(p).ok().as_deref() != Some(data) {
        std::fs::write(p, data).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    set_mode(p, mode)
}

/// The host of a relay URL (`relay.example.com`).
fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split('/').next()?;
    let host = if let Some(h) = host.strip_prefix('[') {
        h.split(']').next()?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_owned())
}

/// `relay.env` with `RELAY_DOMAIN` set (other lines, e.g. a token the
/// owner added on the Mac, stay).
fn relay_env(existing: Option<&str>, domain: &str) -> String {
    let base = existing.unwrap_or(KIT_FILES[3].1);
    let mut out = String::new();
    let mut set = false;
    for line in base.lines() {
        if line.starts_with("RELAY_DOMAIN=") {
            out.push_str(&format!("RELAY_DOMAIN={domain}\n"));
            set = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !set {
        out.push_str(&format!("RELAY_DOMAIN={domain}\n"));
    }
    out
}

/// What [`write_kit`] did.
struct Kit {
    dir: PathBuf,
    binary: Option<PathBuf>,
    binary_error: Option<String>,
}

/// Puts this Mac's own entry (the user holding one of `hashes`) into the
/// users file at `path`: other users stay as they are.
fn put_own_entry(path: &Path, hashes: &[String]) -> Result<(), String> {
    let hs = crate::relayusers::parse_hashes(hashes)?;
    let mut f = crate::relayusers::read(path)?;
    let before = f.clone();
    crate::relayusers::put(&mut f, &own_label(), hs, &crate::relayusers::today());
    if f != before || !path.exists() || before.legacy {
        crate::relayusers::write(path, &f)?;
    }
    Ok(())
}

/// Writes the guide next to the files it names.
fn write_guide(dir: &Path) -> Result<PathBuf, String> {
    let p = dir.join(GUIDE_NAME);
    write_if_changed(&p, GUIDE.as_bytes(), 0o644)?;
    Ok(p)
}

/// Writes (refreshes) the kit: the static files, the guide, `relay.env`
/// for the relay's domain, the Linux gateway for `arch` from the app's
/// gateways for other machines, and this Mac's entry in the users file.
fn write_kit(
    home: &Home,
    k: &KindFile,
    url: Option<&str>,
    hashes: &[String],
) -> Result<Kit, String> {
    let dir = kit_dir(home);
    std::fs::create_dir_all(dir.join("config")).map_err(|e| format!("{}: {e}", dir.display()))?;
    set_mode(&dir, 0o700)?;
    set_mode(&dir.join("config"), 0o700)?;
    for (name, text, mode) in KIT_FILES {
        write_if_changed(&dir.join(name), text.as_bytes(), *mode)?;
    }
    write_guide(&dir)?;
    let env = dir.join("relay.env");
    let old = std::fs::read_to_string(&env).ok();
    if let Some(domain) = url.and_then(url_host) {
        write_if_changed(&env, relay_env(old.as_deref(), &domain).as_bytes(), 0o600)?;
    } else if old.is_none() {
        write_if_changed(&env, KIT_FILES[3].1.as_bytes(), 0o600)?;
    }
    // Only hashes, and only this Mac's entry (other users of the file
    // stay); no file without a hash (start.sh refuses to start).
    if !hashes.is_empty() {
        put_own_entry(&kit_credentials(home), hashes)?;
    }
    let arch = k.arch.clone().unwrap_or_else(|| "x86_64".into());
    let (binary, binary_error) =
        match crate::remote::payload(&format!("linux-{arch}"), &crate::remote::payload_dir(None)) {
            Ok(src) => {
                let dst = dir.join("yahui-gateway");
                let same = std::fs::metadata(&src).ok().map(|m| m.len())
                    == std::fs::metadata(&dst).ok().map(|m| m.len())
                    && std::fs::read(&src).ok() == std::fs::read(&dst).ok();
                if !same {
                    std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
                }
                set_mode(&dst, 0o755)?;
                (Some(dst), None)
            }
            Err(p) => (None, Some(p.message)),
        };
    Ok(Kit {
        dir,
        binary,
        binary_error,
    })
}

/// An ssh target the commands can name unquoted (`user@host`).
pub fn valid_ssh_target(t: &str) -> bool {
    !t.is_empty()
        && !t.starts_with('-')
        && t.len() <= 255
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@:[]".contains(&b))
}

/// `relay users put` for this Mac's entry, as run on the server (hashes
/// only; `label` holds no quote or `$`, see [`own_label`]).
pub fn put_args(label: &str, hashes: &[String]) -> String {
    let hs: Vec<String> = hashes.iter().map(|h| format!("--hash {h}")).collect();
    format!("--label \"{label}\" {}", hs.join(" "))
}

/// The commands for a self-hosted relay (the guide's steps use them; the
/// Mac app no longer shows them as a list). `credentials_command` adds or
/// updates only this Mac's own entry in the server's users file (with the
/// server's own gateway), never the other users.
pub fn selfhost_commands(kit: &Path, ssh: &str, hashes: &[String], label: &str) -> Value {
    let k = sh_quote(kit);
    let d = SERVER_DIR;
    let credentials = (!hashes.is_empty()).then(|| {
        format!(
            "ssh {ssh} '{d}/yahui-gateway relay users --file {d}/config/credentials put {}'",
            put_args(label, hashes)
        )
    });
    json!({
        "copy_command": format!("scp -rp {k} {ssh}:{d}"),
        "start_command": format!("ssh -t {ssh} 'cd {d} && ./start.sh'"),
        "start_command_systemd": format!(
            "ssh -t {ssh} 'cd {d} && sed -e \"s|@DIR@|$PWD|g\" -e \"s|@USER@|$(id -un)|g\" \
             yahui-relay.service | sudo tee /etc/systemd/system/yahui-relay.service >/dev/null \
             && sudo systemctl daemon-reload && sudo systemctl enable --now yahui-relay'"
        ),
        "credentials_command": credentials,
        "users_command": format!(
            "ssh {ssh} '{d}/yahui-gateway relay users --file {d}/config/credentials list'"
        ),
        "upgrade_command": format!(
            "scp -p {k}/yahui-gateway {ssh}:{d}/yahui-gateway && ssh -t {ssh} 'cd {d} && ./start.sh'"
        ),
        "logs_command": format!("ssh {ssh} 'cd {d} && docker compose logs --tail 200 relay'"),
        "stop_command": format!("ssh -t {ssh} 'cd {d} && docker compose down'"),
        "stop_command_systemd": format!("ssh -t {ssh} 'sudo systemctl disable --now yahui-relay'"),
    })
}

fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn fail(code: &str, message: impl Into<String>, remedy: &str) -> ExitCode {
    emit(json!({"event": "error", "code": code, "message": message.into(), "remedy": remedy}));
    ExitCode::FAILURE
}

/// A credential made by `prepare` (before the first deploy) or `rotate`,
/// waiting for `setup` / `rotate --finish` (`hub/relay-next.json`, 0600).
#[derive(Clone, Serialize, Deserialize)]
struct Next {
    token: String,
}

fn next_path(home: &Home) -> std::path::PathBuf {
    home.hub_state().join("relay-next.json")
}

fn load_next(home: &Home) -> Option<Next> {
    std::fs::read(next_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

fn save_next(home: &Home, n: Option<&Next>) -> Result<(), String> {
    match n {
        Some(n) => yahui_hub::store::write_private(
            &next_path(home),
            &serde_json::to_vec(n).expect("serializes"),
        )
        .map_err(|e| e.to_string()),
        None => match std::fs::remove_file(next_path(home)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        },
    }
}

/// The secrets file `cf deploy --secrets-file` uploads: only the
/// credentials' SHA-256 (`hub/relay-secrets.json`, 0600, JSON so nothing in
/// it is expanded).
pub fn secrets_path(home: &Home) -> std::path::PathBuf {
    home.hub_state().join("relay-secrets.json")
}

fn write_secrets(home: &Home, hashes: &[String]) -> Result<(), String> {
    if hashes.is_empty() {
        return match std::fs::remove_file(secrets_path(home)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    let v = json!({"RELAY_TOKEN_SHA256": hashes.join(",")});
    yahui_hub::store::write_private(&secrets_path(home), &serde_json::to_vec(&v).expect("json"))
        .map_err(|e| e.to_string())
}

/// A path for a shell command line (single quotes).
fn sh_quote(p: &std::path::Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"))
}

/// The Worker project's files (`relay/cloudflare`): what the app bundle
/// carries and what is copied to the owner's relay folder. No
/// `node_modules`: `npm ci` installs the pinned cf and Wrangler there.
pub const PROJECT_FILES: &[&str] = &[
    "package.json",
    "package-lock.json",
    "cloudflare.config.ts",
    "src/index.js",
    "src/auth.js",
];

/// The Worker project this gateway ships with: `$YAHUI_RELAY_PROJECT`, else
/// the app bundle's `Contents/Resources/relay/cloudflare` (beside
/// `Contents/Helpers/yahui-gateway`), else `relay/cloudflare` of the
/// checkout the executable was built in (development builds).
pub fn bundled_project() -> Option<PathBuf> {
    let complete = |d: &Path| PROJECT_FILES.iter().all(|f| d.join(f).is_file());
    if let Some(p) = std::env::var_os("YAHUI_RELAY_PROJECT").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(p);
        return complete(&p).then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let bundled = dir.join("../Resources/relay/cloudflare");
    if complete(&bundled) {
        return Some(bundled);
    }
    dir.ancestors()
        .map(|a| a.join("relay/cloudflare"))
        .find(|d| complete(d))
}

/// The owner's relay folder: `<home>/relay/cloudflare` (the app bundle is
/// read only and signed, and `npm ci` and `cf` write next to the project).
/// Its project files are refreshed from the bundled ones whenever they
/// differ (a newer app); `node_modules` and cf's own files stay. `None`
/// when this gateway carries no project.
pub fn worker_dir(home: &Home) -> Result<Option<PathBuf>, String> {
    let Some(src) = bundled_project() else {
        return Ok(None);
    };
    let dst = home.root.join("relay/cloudflare");
    for f in PROJECT_FILES {
        let from =
            std::fs::read(src.join(f)).map_err(|e| format!("{}: {e}", src.join(f).display()))?;
        let to = dst.join(f);
        if std::fs::read(&to).ok().as_deref() == Some(from.as_slice()) {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&to, &from).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(Some(dst))
}

/// A `cf` command line: in the relay folder with the pinned copy
/// (`./node_modules/.bin/cf`, what `npm ci` installed from the lockfile:
/// never another tool named `cf`, and not `npx`, which falls back to its own
/// cache, seen holding an unrelated `cf` 0.15.0), or plain `cf` when there
/// is no folder.
fn cf(dir: Option<&Path>, args: &str) -> String {
    match dir {
        Some(d) => format!("cd {} && ./node_modules/.bin/cf {args}", sh_quote(d)),
        None => format!("cf {args}"),
    }
}

/// What the owner runs once in the relay folder: the pinned cf and Wrangler.
pub fn install_command(dir: Option<&Path>) -> Option<String> {
    dir.map(|d| format!("cd {} && npm ci", sh_quote(d)))
}

/// Signs cf in to the owner's Cloudflare account (once, a browser opens).
pub fn login_command(dir: Option<&Path>) -> String {
    cf(dir, "auth login")
}

/// The command that deploys the Worker with the hashes it accepts (signed
/// in with `cf auth login`). The same command gives a deployed Worker new
/// hashes (rotation).
pub fn deploy_command(dir: Option<&Path>, secrets: &Path) -> String {
    cf(dir, &format!("deploy --secrets-file {}", sh_quote(secrets)))
}

/// What the owner runs first: builds and checks, uploads nothing.
pub fn dry_run_command(dir: Option<&Path>, secrets: &Path) -> String {
    cf(
        dir,
        &format!("deploy --dry-run --secrets-file {}", sh_quote(secrets)),
    )
}

/// `https://…` without a trailing slash; plain `http://` only for a
/// relay on this computer (tests, a local Worker).
pub fn normalize_url(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/').to_owned();
    let rest = if let Some(r) = u.strip_prefix("https://") {
        r
    } else if let Some(r) = u.strip_prefix("http://") {
        let host = r.split(['/', ':']).next().unwrap_or("");
        if !(host == "localhost" || host == "127.0.0.1" || host == "[::1]") {
            return Err("The relay URL must start with https://".into());
        }
        r
    } else {
        return Err("The relay URL must start with https://".into());
    };
    if rest.is_empty() || rest.contains(char::is_whitespace) || rest.contains('#') {
        return Err("This is not a relay URL.".into());
    }
    Ok(u)
}

/// Applies `s` to the running hub (which saves it), or saves it for the
/// hub's next start.
fn apply(home: &Home, s: Option<&RelaySettings>) -> Result<Option<Value>, String> {
    let params = match s {
        Some(s) => json!({"url": s.url, "token": s.token, "relay_id": s.relay_id,
                          "enabled": s.enabled}),
        None => json!({"clear": true}),
    };
    match OwnerConn::connect(&home.socket(), Duration::from_secs(5)) {
        Ok(mut c) => c.call("hub.set_relay", params).map(Some),
        Err(_) => {
            let store = HubStore::open(&home.hub_state()).map_err(|e| e.to_string())?;
            store
                .change_relay(None, |r| *r = s.cloned())
                .map_err(|e| e.to_string())?;
            Ok(None)
        }
    }
}

fn apply_if_running(home: &Home, s: &RelaySettings) -> Result<Value, String> {
    OwnerConn::connect(&home.socket(), Duration::from_secs(5))?.call(
        "hub.set_relay",
        json!({"url": s.url, "token": s.token, "relay_id": s.relay_id, "enabled": s.enabled}),
    )
}

fn stored(home: &Home) -> Result<(HubStore, Option<RelaySettings>), String> {
    let store = HubStore::open(&home.hub_state()).map_err(|e| e.to_string())?;
    let r = store.load_relay();
    Ok((store, r))
}

/// What `show` and the others print: never the credential. `in_use`:
/// devices of this folder's hub reach it through the relay now; `summary`:
/// whether a relay is configured and in use, in one line.
fn describe(home: &Home, s: Option<&RelaySettings>, status: Option<&Value>) -> Value {
    let machine_hub = crate::machinehub::is_machine_hub(&home.root);
    let mut v = if machine_hub {
        // Only what is set here: no Worker project or kit is written into
        // a machine hub's folder.
        let live = status
            .cloned()
            .or_else(|| crate::hubctl::running_status(home).map(|v| v["relay"].clone()));
        json!({
            "event": "relay",
            "configured": s.is_some(),
            "pending": false,
            "url": s.map(|s| s.url.clone()),
            "relay_id": s.map(|s| s.relay_id.clone()),
            "enabled": s.map(|s| s.enabled),
            "state": live.as_ref().and_then(|v| v["state"].as_str().map(str::to_owned)),
            "error": live.as_ref().and_then(|v| v["error"].as_str().map(str::to_owned)),
        })
    } else {
        describe_kind(home, s, status)
    };
    let (in_use, summary) = usage(home, machine_hub, &v);
    v["in_use"] = json!(in_use);
    v["summary"] = json!(summary);
    v
}

/// [`describe`]'s `in_use` and `summary`, from the rest of what it prints.
fn usage(home: &Home, machine_hub: bool, v: &Value) -> (bool, String) {
    let configured = v["configured"] == true;
    let url = v["url"].as_str().unwrap_or("its URL");
    let state = v["state"].as_str();
    if machine_hub {
        let line = if configured {
            format!("The relay at {url} is configured in a machine hub's folder and not in use: no device learns of it here. Remove it with relay remove, and set up the relay in the Yahui app's folder.")
        } else {
            "No relay is configured: this is a machine hub's folder, which uses the relay of each Mac that manages this machine.".to_owned()
        };
        return (false, line);
    }
    if !configured {
        let started = v["pending"] == true || kind_path(home).exists();
        let line = match (started, v["role"] == "member") {
            (false, _) => "No relay is configured.",
            (true, true) => "No relay is configured yet: the set-up waits for the relay's operator to add this Mac (relay check sets it up then).",
            (true, false) => "No relay is configured yet: a set-up was started but has no relay URL (relay setup --url URL finishes it).",
        };
        return (false, line.to_owned());
    }
    if v["enabled"] == false {
        return (false, format!("The relay at {url} is configured but turned off: not in use."));
    }
    let line = match state {
        Some("connected") => return (true, format!("The relay at {url} is configured and in use.")),
        None => format!("The relay at {url} is configured; not in use while the hub is not running."),
        Some("connecting") => format!("The relay at {url} is configured; the hub is connecting to it."),
        Some("unauthorized") => format!("The relay at {url} is configured but not in use: it does not accept this Mac's credential."),
        Some("over_quota") if v["kind"] == "selfhost" => format!("The relay at {url} is configured but not in use: it is busy."),
        Some("over_quota") => format!("The relay at {url} is configured but not in use: its daily quota is used up."),
        Some("failed") => format!(
            "The relay at {url} is configured but not in use: {}.",
            v["error"].as_str().unwrap_or("the hub cannot reach it")
        ),
        Some(_) => format!("The relay at {url} is configured but the running hub does not use it."),
    };
    (false, line)
}

fn describe_kind(home: &Home, s: Option<&RelaySettings>, status: Option<&Value>) -> Value {
    let next = load_next(home);
    let mut hashes: Vec<String> = Vec::new();
    if let Some(n) = &next {
        hashes.push(yahui_relay::token_sha256(&n.token));
    }
    if let Some(s) = s {
        hashes.push(yahui_relay::token_sha256(&s.token));
    }
    let live = status
        .cloned()
        .or_else(|| crate::hubctl::running_status(home).map(|v| v["relay"].clone()));
    let kind = load_kind(home);
    if kind.kind == Kind::Selfhost && kind.role == Role::Member {
        return describe_member(&kind, s, next.is_some(), &hashes, live.as_ref());
    }
    if kind.kind == Kind::Selfhost {
        return describe_selfhost(home, &kind, s, next.is_some(), &hashes, live.as_ref());
    }
    // The file the commands name always holds the hashes to accept now.
    let written = write_secrets(home, &hashes);
    let secrets = secrets_path(home);
    let project = worker_dir(home);
    if let Ok(Some(d)) = &project {
        let _ = write_guide(d);
    }
    let dir = project.as_ref().ok().cloned().flatten();
    let dir = dir.as_deref();
    json!({
        "event": "relay",
        "kind": "cloudflare",
        "configured": s.is_some(),
        "pending": s.is_none() && next.is_some(),
        "url": s.map(|s| s.url.clone()),
        "relay_id": s.map(|s| s.relay_id.clone()),
        "enabled": s.map(|s| s.enabled),
        "credential_sha256": s.map(|s| yahui_relay::token_sha256(&s.token)),
        "rotating": s.is_some() && next.is_some(),
        "secrets_file": if hashes.is_empty() { Value::Null } else { json!(secrets) },
        "secrets_error": written.err(),
        "project_dir": dir,
        "project_error": project.err(),
        "install_command": install_command(dir),
        "login_command": login_command(dir),
        "dry_run_command": dry_run_command(dir, &secrets),
        "deploy_command": deploy_command(dir, &secrets),
        "secret_command": if hashes.is_empty() { Value::Null } else { json!(deploy_command(dir, &secrets)) },
        "guide": dir.map(|d| d.join(GUIDE_NAME)),
        "state": live.as_ref().and_then(|v| v["state"].as_str().map(str::to_owned)),
        "error": live.as_ref().and_then(|v| v["error"].as_str().map(str::to_owned)),
    })
}

/// The text a member sends to the relay's operator: its label and the
/// hashes to accept now (both while rotating), and the operator's command.
/// Hashes only: they admit nobody.
fn operator_text(url: Option<&str>, label: &str, hashes: &[String]) -> String {
    let at = url.map(|u| format!(" at {u}")).unwrap_or_default();
    format!(
        "Please add my Mac to your Yahui relay{at}.\nLabel: {label}\nHash: {}\nOn the server: yahui-gateway relay users --file <users file> put {}",
        hashes.join(","),
        put_args(label, hashes)
    )
}

/// [`describe`] for a member of someone else's self-hosted relay: only
/// this Mac's hashes and the text for the operator; no kit, no server
/// commands.
fn describe_member(
    kind: &KindFile,
    s: Option<&RelaySettings>,
    next: bool,
    hashes: &[String],
    live: Option<&Value>,
) -> Value {
    let label = own_label();
    let url = kind.url.clone().or_else(|| s.map(|s| s.url.clone()));
    // Set up on the joined relay (not still on an earlier one).
    let s = s.filter(|s| Some(&s.url) == url.as_ref());
    let next = next || (s.is_none() && !hashes.is_empty());
    json!({
        "event": "relay",
        "kind": "selfhost",
        "role": "member",
        "configured": s.is_some(),
        "pending": s.is_none() && next,
        "url": url,
        "domain": url.as_deref().and_then(url_host),
        "relay_id": s.map(|s| s.relay_id.clone()),
        "enabled": s.map(|s| s.enabled),
        "credential_sha256": s.map(|s| yahui_relay::token_sha256(&s.token)),
        "rotating": s.is_some() && next,
        "label": label,
        "hashes": hashes,
        "send_to_operator": (!hashes.is_empty()).then(|| operator_text(url.as_deref(), &label, hashes)),
        "state": live.and_then(|v| v["state"].as_str().map(str::to_owned)),
        "error": live.and_then(|v| v["error"].as_str().map(str::to_owned)),
    })
}

/// [`describe`] for a self-hosted relay: the kit is refreshed (its
/// credentials file holds the hashes to accept now) and the commands name
/// it. No quota and no Cloudflare commands.
fn describe_selfhost(
    home: &Home,
    kind: &KindFile,
    s: Option<&RelaySettings>,
    next: bool,
    hashes: &[String],
    live: Option<&Value>,
) -> Value {
    // A file for the Worker is not wanted here.
    let _ = write_secrets(home, &[]);
    let url = s.map(|s| s.url.clone()).or_else(|| kind.url.clone());
    let kit = write_kit(home, kind, url.as_deref(), hashes);
    let label = own_label();
    let ssh = kind.ssh.clone().unwrap_or_else(|| "USER@SERVER".into());
    let (dir, binary, binary_error, kit_error) = match &kit {
        Ok(k) => (
            Some(k.dir.clone()),
            k.binary.clone(),
            k.binary_error.clone(),
            None,
        ),
        Err(e) => (None, None, None, Some(e.clone())),
    };
    let mut v = json!({
        "event": "relay",
        "kind": "selfhost",
        "role": "operator",
        "configured": s.is_some(),
        "pending": s.is_none() && next,
        "url": url,
        "domain": url.as_deref().and_then(url_host),
        "label": label,
        "guide": dir.as_ref().map(|d| d.join(GUIDE_NAME)),
        "relay_id": s.map(|s| s.relay_id.clone()),
        "enabled": s.map(|s| s.enabled),
        "credential_sha256": s.map(|s| yahui_relay::token_sha256(&s.token)),
        "rotating": s.is_some() && next,
        "kit_dir": dir,
        "kit_error": kit_error,
        "credentials_file": (!hashes.is_empty()).then(|| kit_credentials(home)),
        "binary": binary,
        "binary_error": binary_error,
        "arch": kind.arch.clone().unwrap_or_else(|| "x86_64".into()),
        "ssh": kind.ssh,
        "server_dir": SERVER_DIR,
        "state": live.and_then(|v| v["state"].as_str().map(str::to_owned)),
        "error": live.and_then(|v| v["error"].as_str().map(str::to_owned)),
    });
    if let Some(d) = &dir {
        let c = selfhost_commands(d, &ssh, hashes, &label);
        // `secret_command`: what makes the relay accept the hashes now
        // (the Worker's deploy; here the credentials file).
        v["secret_command"] = c["credentials_command"].clone();
        if let (Value::Object(m), Value::Object(c)) = (&mut v, c) {
            m.extend(c);
        }
    }
    v
}

/// A new relay credential (debug builds: `YAHUI_GATEWAY_TEST_RELAY_TOKEN`,
/// the one a local test Worker was started with).
fn first_token() -> String {
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("YAHUI_GATEWAY_TEST_RELAY_TOKEN") {
        return t;
    }
    yahui_relay::new_token()
}

/// `relay prepare`: makes the credential before the first deploy, so the
/// first `cf deploy --secrets-file …` already gives the Worker its hash
/// (the Worker declares the secret as required). Nothing changes when a
/// relay is set up already.
pub fn prepare(
    home: &Home,
    kind: Kind,
    url: Option<&str>,
    ssh: Option<&str>,
    arch: &str,
) -> ExitCode {
    match prepare_value(home, kind, url, ssh, arch) {
        Ok(v) => {
            emit(v);
            ExitCode::SUCCESS
        }
        Err((code, msg, remedy)) => fail(code, msg, remedy),
    }
}

type Failure = (&'static str, String, &'static str);

/// A relay set up in a machine hub's folder reaches no device (devices
/// use the relay of the Mac they paired with): `setup`, `join`, `prepare`
/// and a set-up prompt are refused there before anything is written.
fn refuse_machine_hub(home: &Home) -> Result<(), Failure> {
    if !crate::machinehub::is_machine_hub(&home.root) {
        return Ok(());
    }
    Err((
        "machine_hub",
        format!(
            "{} is a machine hub's folder: another Mac manages this machine through it, and a relay set up here reaches no device.",
            home.root.display()
        ),
        "Set up the relay in the Yahui app's folder (Settings › Remote Access, or relay setup without --home): devices use the relay of the Mac they paired with.",
    ))
}

fn prepare_value(
    home: &Home,
    kind: Kind,
    url: Option<&str>,
    ssh: Option<&str>,
    arch: &str,
) -> Result<Value, Failure> {
    refuse_machine_hub(home)?;
    if let Some(t) = ssh.filter(|t| !valid_ssh_target(t)) {
        return Err((
            "bad_ssh",
            format!("{t:?} is not an ssh target."),
            "Give user@host (letters, digits, . - _ @ : [ ]).",
        ));
    }
    let url =
        normalize_url_opt(url).map_err(|e| ("bad_url", e, "Give the relay's https:// URL."))?;
    let r = (|| -> Result<Value, String> {
        home.ensure_dirs()?;
        let old = load_kind(home);
        let same = old.kind == kind && old.role == Role::Operator;
        save_kind(
            home,
            Some(&KindFile {
                kind,
                role: Role::Operator,
                ssh: ssh.map(str::to_owned).or(old.ssh.filter(|_| same)),
                arch: (kind == Kind::Selfhost).then(|| arch.to_owned()),
                url: url.clone().or(old.url.filter(|_| same)),
            }),
        )?;
        let (_, s) = stored(home)?;
        // The kit's domain before the relay is set up.
        if let (Kind::Selfhost, Some(u), None) = (kind, url.as_deref(), s.as_ref()) {
            let dir = kit_dir(home);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let env = dir.join("relay.env");
            let old = std::fs::read_to_string(&env).ok();
            if let Some(domain) = url_host(u) {
                write_if_changed(&env, relay_env(old.as_deref(), &domain).as_bytes(), 0o600)?;
            }
        }
        if s.is_none() && load_next(home).is_none() {
            save_next(
                home,
                Some(&Next {
                    token: first_token(),
                }),
            )?;
        }
        Ok(describe(home, s.as_ref(), None))
    })();
    r.map_err(|e| ("failed", e, ""))
}

fn normalize_url_opt(url: Option<&str>) -> Result<Option<String>, String> {
    url.filter(|u| !u.trim().is_empty())
        .map(normalize_url)
        .transpose()
}

/// `relay join --url URL`: this Mac becomes a member of someone else's
/// self-hosted relay. Makes its credential (unless it has one) and prints
/// only its hash and the text to send to the operator; `relay check` sets
/// the relay up once the operator added it.
pub fn join(home: &Home, url: &str) -> ExitCode {
    match join_value(home, url) {
        Ok(v) => {
            emit(v);
            ExitCode::SUCCESS
        }
        Err((code, msg, remedy)) => fail(code, msg, remedy),
    }
}

fn join_value(home: &Home, url: &str) -> Result<Value, Failure> {
    refuse_machine_hub(home)?;
    let url = normalize_url(url).map_err(|e| {
        (
            "bad_url",
            e,
            "Give the relay's address (https://relay.example.com).",
        )
    })?;
    let r = (|| -> Result<Value, String> {
        home.ensure_dirs()?;
        save_kind(
            home,
            Some(&KindFile {
                kind: Kind::Selfhost,
                role: Role::Member,
                ssh: None,
                arch: None,
                url: Some(url.clone()),
            }),
        )?;
        // No Worker secrets file for a member.
        write_secrets(home, &[])?;
        let (_, s) = stored(home)?;
        if s.is_none() && load_next(home).is_none() {
            save_next(
                home,
                Some(&Next {
                    token: first_token(),
                }),
            )?;
        }
        Ok(describe(home, s.as_ref(), None))
    })();
    r.map_err(|e| ("failed", e, ""))
}

/// `relay setup --url URL`: a new relay (or a new URL for the same one: the
/// credential and the relay id are kept).
pub fn setup(home: &Home, url: &str) -> ExitCode {
    if let Err((code, msg, remedy)) = refuse_machine_hub(home) {
        return fail(code, msg, remedy);
    }
    let url = match normalize_url(url) {
        Ok(u) => u,
        Err(e) => {
            return fail(
                "bad_url",
                e,
                if load_kind(home).kind == Kind::Selfhost {
                    "Give your relay's address (https://relay.example.com)."
                } else {
                    "Paste the URL cf deploy printed (https://…workers.dev)."
                },
            )
        }
    };
    let r = (|| -> Result<Value, String> {
        home.ensure_dirs()?;
        let (_, old) = stored(home)?;
        let s = match old {
            Some(mut o) => {
                o.url = url;
                o.enabled = true;
                o
            }
            // The credential `prepare` made (already in the deployed
            // Worker), else a new one (then deploy again: secret_command).
            None => RelaySettings {
                url,
                token: load_next(home).map(|n| n.token).unwrap_or_else(first_token),
                relay_id: yahui_relay::new_relay_id(),
                enabled: true,
            },
        };
        let st = apply(home, Some(&s))?;
        if load_next(home).is_some_and(|n| n.token == s.token) {
            save_next(home, None)?;
        }
        Ok(describe(home, Some(&s), st.as_ref().map(|v| &v["relay"])))
    })();
    match r {
        Ok(v) => {
            emit(v);
            ExitCode::SUCCESS
        }
        Err(e) => fail("failed", e, ""),
    }
}

pub fn show(home: &Home) -> ExitCode {
    match stored(home) {
        Ok((_, s)) => {
            emit(describe(home, s.as_ref(), None));
            ExitCode::SUCCESS
        }
        Err(e) => fail("failed", e, ""),
    }
}

/// `relay rotate`: a new credential, accepted by the Worker beside the old
/// one (the owner runs `secret_command`). `--finish`: once the Worker takes
/// the new one, the Mac, its machines and its devices move to it; the
/// printed command then retires the old one.
pub fn rotate(home: &Home, finish: bool) -> ExitCode {
    let (_, cur) = match stored(home) {
        Ok(x) => x,
        Err(e) => return fail("failed", e, ""),
    };
    let Some(cur) = cur else {
        return fail("no_relay", "No relay is set up.", "Set up the relay first.");
    };
    if !finish {
        let next = load_next(home).unwrap_or(Next {
            token: yahui_relay::new_token(),
        });
        if let Err(e) = save_next(home, Some(&next)) {
            return fail("failed", e, "");
        }
        emit(describe(home, Some(&cur), None));
        return ExitCode::SUCCESS;
    }
    let Some(next) = load_next(home) else {
        return fail(
            "not_rotating",
            "No new credential is waiting.",
            "Run relay rotate first.",
        );
    };
    let cfg = yahui_relay::RelayConfig {
        url: cur.url.clone(),
        token: next.token.clone(),
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => return fail("failed", e.to_string(), ""),
    };
    match rt.block_on(yahui_relay::check(&cfg)) {
        Ok(r) if r.credential_accepted => {}
        Ok(r) => {
            let k = load_kind(home);
            let remedy = match (k.kind, k.role) {
                (Kind::Selfhost, Role::Member) => {
                    "Send the new hash to the relay's operator (send_to_operator of relay rotate); try again once they added it."
                }
                (Kind::Selfhost, Role::Operator) => {
                    "Run the credentials command shown by relay rotate, then try again."
                }
                _ => "Deploy with the command shown by relay rotate, then try again.",
            };
            emit(json!({"event": "error", "code": "not_accepted",
                        "message": "The relay does not accept the new credential yet.",
                        "remedy": remedy, "refusal_message": r.refusal_message}));
            return ExitCode::FAILURE;
        }
        Err(e) => return fail("unreachable", e.to_string(), "Check the relay URL."),
    }
    let s = RelaySettings {
        token: next.token.clone(),
        ..cur
    };
    let st = match apply(home, Some(&s)) {
        Ok(v) => v,
        Err(e) => return fail("failed", e, ""),
    };
    if let Err(e) = save_next(home, None) {
        return fail("failed", e, "");
    }
    // Now only the new hash: the old credential stops working.
    emit(describe(home, Some(&s), st.as_ref().map(|v| &v["relay"])));
    ExitCode::SUCCESS
}

pub fn remove(home: &Home) -> ExitCode {
    if crate::machinehub::is_machine_hub(&home.root) {
        // Forgotten in this folder only, with no Worker or server command:
        // the relay itself may be the one the Yahui app uses.
        let r = apply(home, None)
            .and_then(|_| save_next(home, None))
            .and_then(|_| write_secrets(home, &[]))
            .and_then(|_| save_kind(home, None));
        return match r {
            Ok(()) => {
                emit(describe(home, None, None));
                ExitCode::SUCCESS
            }
            Err(e) => fail("failed", e, ""),
        };
    }
    let kind = load_kind(home);
    // A member's hashes, for the reminder to the operator.
    let member_hashes: Vec<String> = {
        let s = stored(home).ok().and_then(|x| x.1);
        load_next(home)
            .map(|n| n.token)
            .into_iter()
            .chain(s.map(|s| s.token))
            .map(|t| yahui_relay::token_sha256(&t))
            .collect()
    };
    let r = apply(home, None)
        .and_then(|st| save_next(home, None).map(|_| st))
        .and_then(|st| write_secrets(home, &[]).map(|_| st));
    if kind.kind == Kind::Selfhost && kind.role == Role::Member {
        // Forgotten here; the operator removes the entry on the server.
        let r = r.and_then(|_| save_kind(home, None));
        return match r {
            Ok(()) => {
                let short: Vec<String> = member_hashes.iter().map(|h| h[..8].to_owned()).collect();
                emit(
                    json!({"event": "relay", "kind": "selfhost", "role": "member",
                            "configured": false, "url": kind.url, "label": own_label(),
                            "hashes": member_hashes,
                            "reminder": format!(
                                "Yahui no longer uses this relay. Ask its operator to remove your entry ({}, hash {}).",
                                own_label(), short.join(","))}),
                );
                ExitCode::SUCCESS
            }
            Err(e) => fail("failed", e, ""),
        };
    }
    if kind.kind == Kind::Selfhost {
        // Only forgotten on this Mac: the server keeps running until the
        // owner stops it.
        let ssh = kind.ssh.clone().unwrap_or_else(|| "USER@SERVER".into());
        let c = selfhost_commands(&kit_dir(home), &ssh, &[], &own_label());
        let r = r.and_then(|_| save_kind(home, None)).and_then(|_| {
            match std::fs::remove_dir_all(kit_dir(home)) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        });
        return match r {
            Ok(()) => {
                emit(
                    json!({"event": "relay", "kind": "selfhost", "configured": false,
                            "stop_command": c["stop_command"],
                            "stop_command_systemd": c["stop_command_systemd"],
                            "reminder": "Yahui no longer uses your relay. It still runs on your server until you stop it."}),
                );
                ExitCode::SUCCESS
            }
            Err(e) => fail("failed", e, ""),
        };
    }
    let _ = save_kind(home, None);
    match r {
        Ok(_) => {
            emit(
                json!({"event": "relay", "kind": "cloudflare", "configured": false,
                        "delete_command": cf(worker_dir(home).ok().flatten().as_deref(),
                                              &format!("workers delete {WORKER}"))}),
            );
            ExitCode::SUCCESS
        }
        Err(e) => fail("failed", e, ""),
    }
}

/// `relay check [--url URL]`: the Worker's version and whether it takes the
/// stored credential (the waiting one while rotating), without Cloudflare
/// credentials.
pub fn check(home: &Home, url: Option<&str>) -> ExitCode {
    let (_, s) = match stored(home) {
        Ok(x) => x,
        Err(e) => return fail("failed", e, ""),
    };
    let url = match url.map(normalize_url).transpose() {
        Ok(u) => u,
        Err(e) => return fail("bad_url", e, ""),
    };
    let kind = load_kind(home);
    let member = kind.kind == Kind::Selfhost && kind.role == Role::Member;
    // A member checks the relay it joined; a pending operator the URL it
    // prepared.
    let planned = if member || s.is_none() {
        kind.url.clone()
    } else {
        None
    };
    let Some(url) = url
        .or(planned)
        .or_else(|| s.as_ref().map(|s| s.url.clone()))
    else {
        return fail("no_relay", "No relay is set up.", "Give --url.");
    };
    let next = load_next(home);
    // The credential to check: the waiting one (before setup, rotating),
    // else the current one.
    let token = next
        .as_ref()
        .map(|n| n.token.clone())
        // Only to the relay set up or joined, never to another URL.
        .or_else(|| {
            s.as_ref()
                .filter(|s| s.url == url || kind.url.as_deref() == Some(url.as_str()))
                .map(|s| s.token.clone())
        })
        .unwrap_or_default();
    let cfg = yahui_relay::RelayConfig {
        url: url.clone(),
        token: token.clone(),
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => return fail("failed", e.to_string(), ""),
    };
    match rt.block_on(yahui_relay::check(&cfg)) {
        Ok(r) => {
            // The relay takes the credential now: a listener that gave up
            // on it tries again at once (the owner just put the secret).
            if r.credential_accepted && next.is_none() {
                if let Some(s) = s.as_ref().filter(|s| s.url == url && s.enabled) {
                    let _ = apply_if_running(home, s);
                }
            }
            // A member whose operator has now added it: set up at once
            // (the waiting credential, or the one kept from an earlier
            // relay; the relay id is kept).
            let joined_now = member
                && r.credential_accepted
                && kind.url.as_deref() == Some(url.as_str())
                && s.as_ref().is_none_or(|s| s.url != url);
            let mut set_up = Value::Null;
            if joined_now {
                let st = RelaySettings {
                    url: url.clone(),
                    token: token.clone(),
                    relay_id: s
                        .as_ref()
                        .map(|s| s.relay_id.clone())
                        .unwrap_or_else(yahui_relay::new_relay_id),
                    enabled: true,
                };
                match apply(home, Some(&st)).and_then(|_| {
                    if next.as_ref().is_some_and(|n| n.token == st.token) {
                        save_next(home, None)?;
                    }
                    Ok(())
                }) {
                    Ok(()) => set_up = json!(true),
                    Err(e) => return fail("failed", e, ""),
                }
            }
            let status = if r.credential_accepted {
                "accepted"
            } else if member {
                "not_accepted_yet"
            } else {
                "not_accepted"
            };
            // Protocol 0: a self-hosted relay tells its version only with
            // an accepted credential (unknown, not incompatible).
            emit(
                json!({"event": "relay_check", "url": url, "kind": kind.kind.word(),
                        "role": (kind.kind == Kind::Selfhost).then(|| kind.role.word()),
                        "version": r.version,
                        // This gateway's build (the kit's binary is of the same build): a
                        // self-hosted relay needs an upgrade when its build differs.
                        "gateway_version": crate::VERSION,
                        "protocol": r.protocol, "credential_accepted": r.credential_accepted,
                        "status": status,
                        "refusal_message": r.refusal_message,
                        "set_up": set_up,
                        "compatible": r.protocol == yahui_relay::PROTOCOL || r.protocol == 0}),
            );
            ExitCode::SUCCESS
        }
        Err(e) => fail(
            "unreachable",
            e.to_string(),
            if load_kind(home).kind == Kind::Selfhost {
                "Check the URL, and that the relay runs on your server (its logs)."
            } else {
                "Check the URL, and that the Worker is deployed."
            },
        ),
    }
}

/// What `relay prompt` is given.
pub struct PromptArgs {
    pub kind: Kind,
    pub role: Role,
    pub url: Option<String>,
    pub ssh: Option<String>,
    pub domain: Option<String>,
    pub arch: String,
    pub task: Task,
    pub text: bool,
}

/// The guide's sections (`docs/guides/relay-setup.md` headings).
/// The guide's canonical copy (repository, branch, path), named by every prompt and opened by the app's
/// Open Guide (the repository is public). The copy written next to the kit stays for the kit's sake.
pub const GUIDE_URL: &str = "https://github.com/zhengbuqian/yahui/blob/master/docs/guides/relay-setup.md";

/// GitHub's anchor for a heading: lowercase, letters, digits, spaces and hyphens kept (spaces become
/// hyphens), everything else dropped ("3. Own server (operator)" → `3-own-server-operator`).
pub fn guide_anchor(section: &str) -> String {
    section
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

pub const SECTION_CLOUDFLARE: &str = "2. Cloudflare Worker";
pub const SECTION_OPERATOR: &str = "3. Own server (operator)";
pub const SECTION_MEMBER: &str = "4. Join someone else's relay (member)";
pub const SECTION_ROTATE: &str = "5. Rotate the credential";
pub const SECTION_UPGRADE: &str = "6. Upgrade";
pub const SECTION_REMOVE: &str = "8. Remove the relay";

/// A domain the prompt can name (`relay.example.com`).
fn valid_domain(d: &str) -> bool {
    !d.is_empty()
        && d.len() <= 253
        && d.contains('.')
        && !d.starts_with(['.', '-'])
        && d.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// `relay prompt`: prepares what the owner's coding agent needs (the kit
/// or the Worker project with the hash file, the guide next to them) and
/// prints a short prompt that sends the agent to the guide with what is
/// known so far. Never the credential, never its hash (the prompt names
/// the file that holds the hash).
pub fn prompt(home: &Home, a: PromptArgs) -> ExitCode {
    match prompt_value(home, &a) {
        Ok(v) => {
            if a.text {
                println!("{}", v["prompt"].as_str().unwrap_or_default());
            } else {
                emit(v);
            }
            ExitCode::SUCCESS
        }
        Err((code, msg, remedy)) => fail(code, msg, remedy),
    }
}

fn prompt_value(home: &Home, a: &PromptArgs) -> Result<Value, Failure> {
    if a.task == Task::Setup {
        refuse_machine_hub(home)?;
    }
    if let Some(d) = a.domain.as_deref().filter(|d| !valid_domain(d)) {
        return Err((
            "bad_domain",
            format!("{d:?} is not a domain."),
            "Give a name like relay.example.com.",
        ));
    }
    let url = match (a.url.as_deref(), a.domain.as_deref()) {
        (Some(u), _) => Some(u.to_owned()),
        (None, Some(d)) => Some(format!("https://{d}")),
        _ => None,
    };
    let url = normalize_url_opt(url.as_deref())
        .map_err(|e| ("bad_url", e, "Give the relay's https:// URL."))?;
    // Set-up: what was chosen; the other tasks: the relay this Mac has.
    let (kind, role) = if a.task == Task::Setup {
        (a.kind, a.role)
    } else {
        let k = load_kind(home);
        (k.kind, k.role)
    };
    let role = if kind == Kind::Cloudflare {
        Role::Operator
    } else {
        role
    };
    let a = &PromptArgs {
        kind,
        role,
        url: a.url.clone(),
        ssh: a.ssh.clone(),
        domain: a.domain.clone(),
        arch: a.arch.clone(),
        task: a.task,
        text: a.text,
    };
    // Prepare (set-up) or read (rotate, upgrade, remove) the relay's state.
    let relay = match (a.task, a.kind, role) {
        (Task::Setup, Kind::Selfhost, Role::Member) => match url.as_deref() {
            Some(u) => join_value(home, u)?,
            None => {
                json!({"event": "relay", "kind": "selfhost", "role": "member", "configured": false})
            }
        },
        (Task::Setup, k, _) => prepare_value(home, k, url.as_deref(), a.ssh.as_deref(), &a.arch)?,
        _ => {
            let (_, s) = stored(home).map_err(|e| ("failed", e, ""))?;
            if s.is_none() && load_next(home).is_none() {
                return Err((
                    "no_relay",
                    "No relay is set up.".into(),
                    "Set one up first.",
                ));
            }
            describe(home, s.as_ref(), None)
        }
    };
    // The guide: next to the files it names, and in the relay folder.
    let relay_dir = home.root.join("relay");
    std::fs::create_dir_all(&relay_dir).map_err(|e| ("failed", e.to_string(), ""))?;
    let home_guide = write_guide(&relay_dir).map_err(|e| ("failed", e, ""))?;
    let guide = relay["guide"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or(home_guide);
    let exe = std::env::current_exe()
        .ok()
        .map(|p| sh_quote(&p))
        .unwrap_or_else(|| "yahui-gateway".into());
    let homeq = sh_quote(&home.root);
    let gw = |args: &str| format!("{exe} relay {args} --home {homeq}");
    let s = |k: &str| relay[k].as_str().map(str::to_owned);
    let url = s("url").or(url);
    let ssh = a.ssh.clone().or_else(|| s("ssh"));
    let section = match (a.task, a.kind, role) {
        (Task::Rotate, ..) => SECTION_ROTATE,
        (Task::Upgrade, ..) => SECTION_UPGRADE,
        (Task::Remove, ..) => SECTION_REMOVE,
        (_, Kind::Cloudflare, _) => SECTION_CLOUDFLARE,
        (_, Kind::Selfhost, Role::Operator) => SECTION_OPERATOR,
        (_, Kind::Selfhost, Role::Member) => SECTION_MEMBER,
    };
    let mut known: Vec<String> = Vec::new();
    let mut ask: Vec<&str> = Vec::new();
    let hash_file = match a.kind {
        Kind::Cloudflare => s("secrets_file"),
        Kind::Selfhost => s("credentials_file"),
    };
    let goal = match (a.task, a.kind, role) {
        (Task::Setup, Kind::Cloudflare, _) => {
            "Deploy the Yahui relay as a Cloudflare Worker in my own Cloudflare account and connect this Mac to it."
        }
        (Task::Setup, _, Role::Operator) => {
            "Set up a self-hosted Yahui relay on my own server (this Mac is its operator) and connect this Mac to it."
        }
        (Task::Setup, _, Role::Member) => {
            "Connect this Mac to someone else's Yahui relay (I am a member; its operator adds me)."
        }
        (Task::Rotate, ..) => "Rotate this Mac's Yahui relay credential.",
        (Task::Upgrade, ..) => "Upgrade this Mac's Yahui relay to the version of the Yahui app now installed.",
        (Task::Remove, ..) => "Remove this Mac's Yahui relay.",
    };
    known.push(format!(
        "- Kind: {}{}",
        if a.kind == Kind::Cloudflare {
            "Cloudflare Worker"
        } else {
            "self-hosted"
        },
        if a.kind == Kind::Selfhost {
            format!(", role {}", role.word())
        } else {
            String::new()
        }
    ));
    match &url {
        Some(u) => known.push(format!("- Relay URL: {u}")),
        None if a.kind == Kind::Selfhost && role == Role::Member => {
            ask.push("the relay's URL (from its operator)")
        }
        None if a.kind == Kind::Selfhost => {
            ask.push("the relay's domain (a name whose DNS I control)")
        }
        None => {}
    }
    if a.kind == Kind::Selfhost && role == Role::Operator {
        match &ssh {
            Some(t) => known.push(format!(
                "- Server: ssh {t} (architecture {})",
                s("arch").unwrap_or_else(|| a.arch.clone())
            )),
            None => ask.push("the server's ssh target (user@host)"),
        }
        if let Some(k) = s("kit_dir") {
            known.push(format!(
                "- Kit folder on this Mac (goes to ~/{SERVER_DIR} on the server): {k}"
            ));
        }
        if a.task == Task::Setup {
            ask.push("the DNS record and opening ports 80 and 443, if you cannot do them");
        }
    }
    if let Some(d) = s("project_dir") {
        known.push(format!("- Worker project folder on this Mac: {d}"));
    }
    if a.kind == Kind::Cloudflare && a.task == Task::Setup {
        ask.push("to sign in to Cloudflare (I run cf auth login in my browser when you say)");
    }
    if let Some(f) = hash_file {
        known.push(format!(
            "- File with this Mac's credential hash (never the credential): {f}"
        ));
    }
    known.push(format!("- Yahui on this Mac: {}", gw("show")));
    let done = match (a.task, role) {
        (Task::Remove, _) => format!(
            "Done when `{}` shows \"configured\": false and the guide's remove steps are finished.",
            gw("show")
        ),
        (Task::Rotate, _) => format!(
            "Done when `{}` succeeded and `{}` shows \"credential_accepted\": true.",
            gw("rotate --finish"),
            gw("check")
        ),
        (Task::Upgrade, _) => format!(
            "Done when `{}` shows \"credential_accepted\": true and the new \"version\".",
            gw("check")
        ),
        (Task::Setup, Role::Member) => format!(
            "Done when `{}` shows \"credential_accepted\": true (it sets the relay up by itself). Then tell me the relay URL.",
            gw("check")
        ),
        (Task::Setup, Role::Operator) => format!(
            "Done when `{}` (after `{}`) shows \"credential_accepted\": true. Then tell me the relay URL.",
            gw("check"),
            gw("setup --url <URL>")
        ),
    };
    let ask_line = if ask.is_empty() {
        "Ask me before anything that costs money or changes DNS or a firewall.".to_owned()
    } else {
        format!(
            "Ask me for {}, and before anything that costs money or changes DNS or a firewall.",
            ask.join("; ")
        )
    };
    let guide_url = format!("{GUIDE_URL}#{}", guide_anchor(section));
    let text = format!(
        "{goal}\n\
         Follow the guide {guide_url}, section \"{section}\" (read \"1. Before you start\" first). It is written for you.\n\
         \n\
         Known so far:\n{known}\n\
         \n\
         {ask_line}\n\
         Safety: never print, log or paste the relay credential (only the hash file is needed; the credential stays in Yahui's folder), never commit anything, use my existing ssh access and never store passwords.\n\
         Cloudflare sign-in, DNS records, firewall ports and adding users on someone else's server are done by a person: tell me exactly what to do and wait.\n\
         \n\
         {done}",
        known = known.join("\n"),
    );
    Ok(json!({
        "event": "relay_prompt",
        "kind": a.kind.word(),
        "role": role.word(),
        "task": match a.task {
            Task::Setup => "setup",
            Task::Rotate => "rotate",
            Task::Upgrade => "upgrade",
            Task::Remove => "remove",
        },
        "prompt": text,
        "guide": guide,
        "guide_url": guide_url,
        "section": section,
        "url": url,
        "ssh": ssh,
        "ask_user": ask,
        "gateway": exe,
        "home": home.root,
        "relay": relay,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            normalize_url(" https://r.example.workers.dev/ ").unwrap(),
            "https://r.example.workers.dev"
        );
        assert!(normalize_url("http://r.example.workers.dev").is_err());
        assert!(normalize_url("http://127.0.0.1:8787").is_ok());
        assert!(normalize_url("ftp://x").is_err());
        assert!(normalize_url("https://").is_err());
    }

    #[test]
    fn cf_commands_name_the_secrets_file() {
        let p = std::path::Path::new(
            "/Users/x/Library/Application Support/Yahui/hub/relay-secrets.json",
        );
        assert_eq!(
            deploy_command(None, p),
            "cf deploy --secrets-file '/Users/x/Library/Application Support/Yahui/hub/relay-secrets.json'"
        );
        assert!(dry_run_command(None, p).starts_with("cf deploy --dry-run --secrets-file '"));
        let d = std::path::Path::new("/Users/x/Library/Application Support/Yahui/relay/cloudflare");
        assert_eq!(
            deploy_command(Some(d), p),
            "cd '/Users/x/Library/Application Support/Yahui/relay/cloudflare' && ./node_modules/.bin/cf deploy \
             --secrets-file '/Users/x/Library/Application Support/Yahui/hub/relay-secrets.json'"
        );
        assert_eq!(
            install_command(Some(d)).unwrap(),
            "cd '/Users/x/Library/Application Support/Yahui/relay/cloudflare' && npm ci"
        );
        assert_eq!(login_command(None), "cf auth login");
        assert_eq!(sh_quote(std::path::Path::new("/a'b")), "'/a'\\''b'");
    }

    #[test]
    fn selfhost_names_and_commands() {
        assert_eq!(
            url_host("https://relay.example.com").as_deref(),
            Some("relay.example.com")
        );
        assert_eq!(
            url_host("https://relay.example.com:8443/x").as_deref(),
            Some("relay.example.com")
        );
        assert_eq!(url_host("http://[::1]:8787").as_deref(), Some("::1"));
        for ok in [
            "me@relay.example.com",
            "relay",
            "ubuntu@203.0.113.7",
            "me@[2001:db8::1]",
        ] {
            assert!(valid_ssh_target(ok), "{ok}");
        }
        for bad in [
            "",
            "-oProxyCommand=x",
            "me@host;rm -rf ~",
            "a b",
            "me@host'",
            "$(id)",
        ] {
            assert!(!valid_ssh_target(bad), "{bad}");
        }
        let env = relay_env(
            Some("# x\nRELAY_DOMAIN=old\nCF_API_TOKEN=keep\n"),
            "relay.example.com",
        );
        assert_eq!(
            env,
            "# x\nRELAY_DOMAIN=relay.example.com\nCF_API_TOKEN=keep\n"
        );
        assert!(relay_env(None, "relay.example.com").contains("\nRELAY_DOMAIN=relay.example.com\n"));
        let kit = Path::new("/Users/x/Library/Application Support/Yahui/relay/selfhost");
        let h = ["a".repeat(64), "b".repeat(64)];
        let c = selfhost_commands(kit, "me@relay.example.com", &h, "Mac Studio");
        assert_eq!(
            c["copy_command"],
            "scp -rp '/Users/x/Library/Application Support/Yahui/relay/selfhost' me@relay.example.com:yahui-relay"
        );
        // Only this Mac's entry, by the server's own gateway.
        assert_eq!(
            c["credentials_command"],
            format!(
                "ssh me@relay.example.com 'yahui-relay/yahui-gateway relay users --file yahui-relay/config/credentials put --label \"Mac Studio\" --hash {} --hash {}'",
                h[0], h[1]
            )
        );
        assert!(c["start_command_systemd"]
            .as_str()
            .unwrap()
            .contains("sudo systemctl enable --now yahui-relay'"));
        assert!(selfhost_commands(kit, "h", &[], "x")["credentials_command"].is_null());
        // The label goes into a command line: no quotes, `$` or backticks.
        let l = own_label();
        assert!(!l.is_empty() && l.len() <= 60);
        assert!(l
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c)));
        assert!(valid_domain("relay.example.com"));
        for bad in ["", "relay", "-x.example.com", "a b.com", "x.com/'"] {
            assert!(!valid_domain(bad), "{bad}");
        }
        // The kit carries what its README names.
        let names: Vec<&str> = KIT_FILES.iter().map(|f| f.0).collect();
        for f in [
            "Dockerfile",
            "docker-compose.yml",
            "Caddyfile",
            "start.sh",
            "yahui-relay.service",
        ] {
            assert!(names.contains(&f));
        }
        assert_eq!(KIT_FILES[3].0, "relay.env.example");
    }
}
