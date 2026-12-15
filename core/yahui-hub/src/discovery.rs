//! Machine discovery (arch §2.4 "可见范围", §9.1): the machines a hub lists
//! come from its providers. The Mac app's hub has one, the machines the user
//! added in the app (`machines.json`, a [`StaticFileProvider`]); a standalone
//! hub lists its own machine and those Herdr's client and herdr-core list.
//!
//! A [`Provider`] lists machines as [`MachineSpec`]s: a hub-local key, a
//! presentation label and the argv of a bridge command whose stdio speaks the
//! Yahui framing to that machine's source. The hub learns each machine's
//! global identity only from its source (`session.hello`), never from here.
//!
//! Providers, in the order the hub lists them:
//! - [`LocalProvider`]: the hub's own machine (always first);
//! - [`StaticFileProvider`]: a JSON file of `{label, bridge_command}` (the Mac
//!   app's `machines.json`; a standalone hub's `--machines-config`);
//! - [`HerdrEndpointsProvider`]: Herdr's saved SSH endpoints
//!   (`<herdr state dir>/client/endpoints.json`);
//! - [`HcProvider`]: herdr-core's machines (`machine.list` on the local core socket).
//!
//! The hub polls every provider at a fixed, bounded interval and keeps a
//! provider's last good list when a read fails.

use serde::Deserialize;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tracing::warn;
use yahui_protocol::hub::Transport;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One machine as a provider describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineSpec {
    /// Unique within the hub: `<provider>:<provider's own id>`.
    pub key: String,
    /// Presentation only; the global identity comes from the source.
    pub label: String,
    /// The name the Herdr on the hub's machine gives this machine (the
    /// listed machine's `herdr_name`); `None` when it has none.
    pub herdr_name: Option<String>,
    /// argv of the bridge command.
    pub bridge: Vec<String>,
    pub transport: Transport,
    /// How a device reaches this machine directly (step 2), as the manager
    /// wrote it: compact JSON `{gateway_id, cert_sha256, addresses, enabled}`,
    /// published as the listed machine's `direct` field.
    pub direct: Option<String>,
}

pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    /// The provider's current list, in its own order.
    fn load(&self) -> BoxFuture<'_, Result<Vec<MachineSpec>, String>>;
}

/// The hub's own machine, reached through a local bridge.
pub struct LocalProvider {
    pub label: String,
    /// [`local_herdr_name`] where the machine is Herdr's; `None` for a
    /// machine that is not (a test's fake source).
    pub herdr_name: Option<String>,
    pub bridge: Vec<String>,
}

/// A machine's name as herdr-core gives one from a host name (herdr-core
/// `clean_name` of the part before the first dot): lowercase, every
/// character outside a-z 0-9 `-` `_` `.` becomes `-`, leading
/// non-alphanumerics dropped, at most 32 characters; `local` when that is
/// no valid name (empty, or shaped like a terminal id such as `t7`).
pub fn herdr_machine_name(host: &str) -> String {
    let short = host.split('.').next().unwrap_or_default();
    let mapped: String = short
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name: String = mapped
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .chars()
        .take(32)
        .collect();
    // herdr-core's `check_name`: 1-32 of a-z 0-9 - _ . from a letter or digit
    // (all but the first hold by now), not shaped like a terminal id
    // (`t`, a digit 1-9, then only the id symbols).
    const ID_SYMBOLS: &[u8] = b"0123456789bcdfghjkmnpqrstvwxyz";
    let id_shaped = name.strip_prefix('t').is_some_and(|rest| {
        rest.starts_with(|c: char| matches!(c, '1'..='9'))
            && rest.bytes().all(|b| ID_SYMBOLS.contains(&b))
    });
    if name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && !id_shaped {
        name
    } else {
        "local".into()
    }
}

/// This machine's name as herdr-core would give it: [`herdr_machine_name`]
/// of the system's host name (`gethostname`).
pub fn local_herdr_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: buf is writable for its length.
    let host = if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    } else {
        String::new()
    };
    herdr_machine_name(&host)
}

impl Provider for LocalProvider {
    fn name(&self) -> &str {
        "local"
    }
    fn load(&self) -> BoxFuture<'_, Result<Vec<MachineSpec>, String>> {
        Box::pin(async move {
            Ok(vec![MachineSpec {
                key: "local".into(),
                label: self.label.clone(),
                herdr_name: self.herdr_name.clone(),
                bridge: self.bridge.clone(),
                transport: Transport::Local,
                direct: None,
            }])
        })
    }
}

#[derive(Debug, Deserialize)]
struct StaticEntry {
    #[serde(default)]
    id: Option<String>,
    label: String,
    bridge_command: Vec<String>,
    /// `local` or `ssh` (default `ssh`).
    #[serde(default)]
    transport: Option<String>,
    /// The ssh destination as the user gave it (names the machine through
    /// Herdr's saved machines).
    #[serde(default)]
    target: Option<String>,
    /// Direct access to the machine (step 2; written by the Mac's replicator).
    #[serde(default)]
    direct: Option<serde_json::Value>,
}

/// The bridge argument that stands for the hub's own executable (the Mac
/// app's machine list survives the app being moved).
pub const SELF_PLACEHOLDER: &str = "{self}";

fn own_executable() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "yahui-gateway".into())
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StaticFile {
    Wrapped { machines: Vec<StaticEntry> },
    Bare(Vec<StaticEntry>),
}

/// `{"machines": [{"label": "B", "bridge_command": ["ssh", "b", "yahui-gateway", "bridge"]}]}`
/// (or the bare array). An optional `id` is the stable key; otherwise the label.
/// `{self}` in a bridge command is the hub's own executable; `transport`
/// (`local` | `ssh`, default `ssh`) is reported in the machine list; an ssh
/// entry's `target` finds its Herdr name. Other fields are ignored (the Mac
/// app keeps its own there).
pub struct StaticFileProvider {
    pub path: PathBuf,
    /// Herdr's saved machines on the hub's machine
    /// ([`default_herdr_endpoints`]), read only to give the file's machines
    /// their Herdr names. `None`: they have none (a Test Run's fake machine).
    pub herdr_endpoints: Option<PathBuf>,
    /// This machine's Herdr name, for the file's `local` entries.
    local_name: String,
    herdr: Mutex<HerdrRead>,
}

/// The last read of Herdr's saved machines: the file's modification time
/// and size then, and the machines.
#[derive(Default)]
struct HerdrRead {
    stamp: Option<(Option<SystemTime>, u64)>,
    saved: Arc<Vec<HerdrEndpoint>>,
}

/// How the Herdr on the hub's machine names the entries of a machines file:
/// a `local` entry is this machine, named by its host name; an ssh entry is
/// named by the label of the first saved machine whose `target` is exactly
/// the entry's and whose remote session is `default` (the session Yahui
/// shows), enabled or not.
struct HerdrNames<'a> {
    local: &'a str,
    saved: &'a [HerdrEndpoint],
}

impl HerdrNames<'_> {
    fn of(&self, transport: &Transport, target: Option<&str>) -> Option<String> {
        if *transport == Transport::Local {
            return Some(self.local.to_owned());
        }
        let target = target?;
        self.saved
            .iter()
            .find(|p| p.target == target && p.session == "default")
            .map(|p| p.label.clone())
    }
}

impl StaticFileProvider {
    pub fn new(path: PathBuf, herdr_endpoints: Option<PathBuf>) -> StaticFileProvider {
        StaticFileProvider {
            path,
            herdr_endpoints,
            local_name: local_herdr_name(),
            herdr: Mutex::default(),
        }
    }

    /// Herdr's saved machines, read again only when the file's modification
    /// time or size changed; never written, moved or locked. A missing or
    /// unreadable file: none. A file that does not parse (a read in the
    /// middle of Herdr's write): those of the last good read, none before one.
    async fn herdr_saved(&self, path: &Path) -> Arc<Vec<HerdrEndpoint>> {
        let stamp = match tokio::fs::metadata(path).await {
            Ok(m) => (m.modified().ok(), m.len()),
            Err(_) => {
                *self.herdr.lock().unwrap() = HerdrRead::default();
                return Arc::default();
            }
        };
        {
            let last = self.herdr.lock().unwrap();
            if last.stamp == Some(stamp) {
                return last.saved.clone();
            }
        }
        let read = tokio::fs::read(path).await;
        let mut last = self.herdr.lock().unwrap();
        match read {
            Err(_) => *last = HerdrRead::default(),
            Ok(bytes) => match parse_herdr_catalog(&bytes) {
                Ok(saved) => {
                    *last = HerdrRead {
                        stamp: Some(stamp),
                        saved: Arc::new(saved),
                    }
                }
                Err(e) => {
                    warn!(path = %path.display(), error = %e,
                          "Herdr's saved machines do not parse; keeping the names read last");
                    last.stamp = Some(stamp);
                }
            },
        }
        last.saved.clone()
    }
}

pub fn parse_static(bytes: &[u8]) -> Result<Vec<MachineSpec>, String> {
    parse_static_named(bytes, None)
}

fn parse_static_named(
    bytes: &[u8],
    names: Option<&HerdrNames<'_>>,
) -> Result<Vec<MachineSpec>, String> {
    let f: StaticFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let entries = match f {
        StaticFile::Wrapped { machines } => machines,
        StaticFile::Bare(v) => v,
    };
    let mut out: Vec<MachineSpec> = Vec::new();
    for e in entries {
        if e.bridge_command.is_empty() {
            return Err(format!("machine {:?} has an empty bridge_command", e.label));
        }
        let key = format!("static:{}", e.id.as_deref().unwrap_or(&e.label));
        if out.iter().any(|s| s.key == key) {
            return Err(format!("duplicate machine key {key}"));
        }
        let bridge = e
            .bridge_command
            .into_iter()
            .map(|a| {
                if a == SELF_PLACEHOLDER {
                    own_executable()
                } else {
                    a
                }
            })
            .collect();
        let transport = match e.transport.as_deref() {
            Some("local") => Transport::Local,
            _ => Transport::Ssh,
        };
        out.push(MachineSpec {
            key,
            label: e.label,
            herdr_name: names.and_then(|n| n.of(&transport, e.target.as_deref())),
            bridge,
            transport,
            direct: e
                .direct
                .filter(|d| d.is_object())
                .map(|d| d.to_string()),
        });
    }
    Ok(out)
}

impl Provider for StaticFileProvider {
    fn name(&self) -> &str {
        "static"
    }
    fn load(&self) -> BoxFuture<'_, Result<Vec<MachineSpec>, String>> {
        Box::pin(async move {
            let bytes = tokio::fs::read(&self.path)
                .await
                .map_err(|e| format!("{}: {e}", self.path.display()))?;
            let saved = match &self.herdr_endpoints {
                Some(p) => Some(self.herdr_saved(p).await),
                None => None,
            };
            let names = saved.as_ref().map(|s| HerdrNames {
                local: &self.local_name,
                saved: s,
            });
            parse_static_named(&bytes, names.as_ref())
                .map_err(|e| format!("{}: {e}", self.path.display()))
        })
    }
}

/// How remote machines are reached: `ssh_template` is an argv with
/// `{target}` (and optionally `{session}`) placeholders; `remote_line` is the
/// shell line a herdr-core `via` command runs on the other side.
#[derive(Debug, Clone)]
pub struct BridgeTemplate {
    pub ssh_template: Vec<String>,
    pub remote_line: String,
}

impl Default for BridgeTemplate {
    fn default() -> Self {
        BridgeTemplate {
            // BatchMode: never prompt from a background process (arch §9.1).
            ssh_template: [
                "ssh",
                "-o",
                "BatchMode=yes",
                "{target}",
                "yahui-gateway",
                "bridge",
            ]
            .map(String::from)
            .to_vec(),
            remote_line: "yahui-gateway bridge".into(),
        }
    }
}

impl BridgeTemplate {
    pub fn ssh(&self, target: &str, session: &str) -> Vec<String> {
        self.ssh_template
            .iter()
            .map(|a| a.replace("{target}", target).replace("{session}", session))
            .collect()
    }

    /// A herdr-core `via` command: a local command that runs the shell line
    /// given as its last argument on the destination (herdr-core docs/machines.md).
    pub fn via(&self, command: &str) -> Vec<String> {
        vec![
            "sh".into(),
            "-c".into(),
            format!("{command} {}", sh_quote(&self.remote_line)),
        ]
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Herdr's default client state directory (`config::state_dir()` of a
/// release build): `$XDG_STATE_HOME/herdr`, else `~/.local/state/herdr`.
pub fn default_herdr_endpoints() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d).join("herdr"),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".local/state/herdr"),
    };
    Some(base.join("client").join("endpoints.json"))
}

#[derive(Debug, Deserialize)]
struct HerdrEndpoint {
    id: String,
    label: String,
    target: String,
    session: String,
    enabled: bool,
}

#[derive(Debug, Deserialize)]
struct HerdrCatalog {
    version: u32,
    #[serde(default)]
    ssh: Vec<HerdrEndpoint>,
}

/// Herdr's saved SSH endpoints (herdr `src/client/endpoint/catalog.rs`:
/// `{version: 1, selected_profile?, ssh: [{id, label, target, session, enabled}]}`).
/// Disabled profiles are skipped; a missing file is an empty list.
pub struct HerdrEndpointsProvider {
    pub path: PathBuf,
    pub template: BridgeTemplate,
}

/// Herdr's saved machines file, every profile (the one parser of it).
fn parse_herdr_catalog(bytes: &[u8]) -> Result<Vec<HerdrEndpoint>, String> {
    let c: HerdrCatalog = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if c.version != 1 {
        return Err(format!(
            "unsupported endpoint catalog version {}",
            c.version
        ));
    }
    Ok(c.ssh)
}

pub fn parse_herdr_endpoints(
    bytes: &[u8],
    template: &BridgeTemplate,
) -> Result<Vec<MachineSpec>, String> {
    Ok(parse_herdr_catalog(bytes)?
        .into_iter()
        .filter(|e| e.enabled)
        .map(|e| MachineSpec {
            key: format!("herdr:{}", e.id),
            herdr_name: Some(e.label.clone()),
            label: e.label,
            bridge: template.ssh(&e.target, &e.session),
            transport: Transport::Ssh,
            direct: None,
        })
        .collect())
}

impl Provider for HerdrEndpointsProvider {
    fn name(&self) -> &str {
        "herdr"
    }
    fn load(&self) -> BoxFuture<'_, Result<Vec<MachineSpec>, String>> {
        Box::pin(async move {
            match tokio::fs::read(&self.path).await {
                Ok(b) => parse_herdr_endpoints(&b, &self.template)
                    .map_err(|e| format!("{}: {e}", self.path.display())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(e) => Err(format!("{}: {e}", self.path.display())),
            }
        })
    }
}

/// herdr-core's default socket, found exactly as herdr-core finds it
/// (`hc_client::paths`: `HC_SOCKET`, else `socket` in its config.toml, else
/// `$XDG_RUNTIME_DIR/herdr-core/<session>.sock`, else
/// `/run/user/<uid>/herdr-core/...` when that exists, else beside the state
/// in `$XDG_STATE_HOME/herdr-core/<session>/`). The last rule is the one a
/// macOS login uses: it has no `XDG_RUNTIME_DIR` and no `/run/user`.
pub fn default_hc_socket() -> Option<PathBuf> {
    hc_client::paths::socket_path(&hc_client::paths::ProcessEnv).ok()
}

/// herdr-core's saved machines through `machine.list` on the local core.
/// A core that is not running is an empty list.
pub struct HcProvider {
    pub socket: PathBuf,
    pub template: BridgeTemplate,
    pub timeout: Duration,
}

/// Normalizes an hc ssh target: `user@host:2222` → `ssh://user@host:2222`
/// (herdr-core docs/machines.md: "hc passes it to ssh as ssh://user@host:2222").
pub fn hc_ssh_target(target: &str) -> String {
    if target.starts_with("ssh://") {
        return target.to_owned();
    }
    let host = target.rsplit_once('@').map_or(target, |(_, h)| h);
    if host.contains(':') && !host.contains('[') {
        format!("ssh://{target}")
    } else {
        target.to_owned()
    }
}

pub fn hc_specs(machines: &serde_json::Value, template: &BridgeTemplate) -> Vec<MachineSpec> {
    let list = machines
        .get("machines")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    list.iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?;
            let name = m.get("name")?.as_str()?;
            let target = m.get("target")?.as_str()?;
            let via = m.get("via").and_then(|v| v.as_bool()).unwrap_or(false);
            let session = m.get("session").and_then(|v| v.as_str()).unwrap_or("");
            let bridge = if via {
                template.via(target)
            } else {
                template.ssh(&hc_ssh_target(target), session)
            };
            Some(MachineSpec {
                key: format!("hc:{id}"),
                label: name.to_owned(),
                herdr_name: Some(name.to_owned()),
                bridge,
                transport: Transport::Ssh,
                direct: None,
            })
        })
        .collect()
}

impl Provider for HcProvider {
    fn name(&self) -> &str {
        "hc"
    }
    fn load(&self) -> BoxFuture<'_, Result<Vec<MachineSpec>, String>> {
        Box::pin(async move {
            if !Path::new(&self.socket).exists() {
                return Ok(Vec::new());
            }
            let call = async {
                let c = hc_client::client::connect_unix(&self.socket)
                    .await
                    .map_err(|e| e.to_string())?;
                c.call_raw("machine.list", serde_json::json!({}))
                    .await
                    .map_err(|e| e.to_string())
            };
            let v = tokio::time::timeout(self.timeout, call)
                .await
                .map_err(|_| format!("{}: machine.list timed out", self.socket.display()))?
                .map_err(|e| format!("{}: {e}", self.socket.display()))?;
            Ok(hc_specs(&v, &self.template))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn static_file_both_shapes() {
        let a =
            parse_static(br#"{"machines":[{"label":"B","bridge_command":["x","y"]}]}"#).unwrap();
        let b = parse_static(br#"[{"id":"b1","label":"B","bridge_command":["x"]}]"#).unwrap();
        assert_eq!(a[0].key, "static:B");
        assert_eq!(a[0].bridge, vec!["x", "y"]);
        assert_eq!(b[0].key, "static:b1");
        assert!(parse_static(br#"[{"label":"B","bridge_command":[]}]"#).is_err());
        assert!(parse_static(
            br#"[{"label":"B","bridge_command":["x"]},{"label":"B","bridge_command":["y"]}]"#
        )
        .is_err());
    }

    #[test]
    fn herdr_endpoints_follow_herdr_catalog_format() {
        // The exact shape herdr writes (catalog.rs: version, selected_profile, ssh[]).
        let cat = json!({
            "version": 1,
            "selected_profile": "p2",
            "ssh": [
                {"id": "p1", "label": "Box", "target": "me@box", "session": "default", "enabled": true},
                {"id": "p2", "label": "Off", "target": "off", "session": "s", "enabled": false},
                {"id": "p3", "label": "Lab", "target": "ssh://u@lab:2222", "session": "work", "enabled": true}
            ]
        });
        let t = BridgeTemplate::default();
        let specs = parse_herdr_endpoints(cat.to_string().as_bytes(), &t).unwrap();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].key, "herdr:p1");
        assert_eq!(specs[0].label, "Box");
        assert_eq!(
            specs[0].bridge,
            vec![
                "ssh",
                "-o",
                "BatchMode=yes",
                "me@box",
                "yahui-gateway",
                "bridge"
            ]
        );
        assert_eq!(specs[1].key, "herdr:p3");
        let custom = BridgeTemplate {
            ssh_template: vec!["my-ssh".into(), "{target}".into(), "--s={session}".into()],
            remote_line: "x".into(),
        };
        let specs = parse_herdr_endpoints(cat.to_string().as_bytes(), &custom).unwrap();
        assert_eq!(
            specs[1].bridge,
            vec!["my-ssh", "ssh://u@lab:2222", "--s=work"]
        );
        assert!(parse_herdr_endpoints(br#"{"version":2,"ssh":[]}"#, &t).is_err());
    }

    #[test]
    fn the_hubs_own_machine_is_named_as_herdr_core_names_a_host() {
        let (long, cut) = ("a".repeat(40), "a".repeat(32));
        let cases = [
            ("Machine-A.local", "machine-a"),
            ("machine-a", "machine-a"),
            ("Example's MacBook Pro", "example-s-macbook-pro"),
            ("w_2.b.example.com", "w_2"),
            ("caf\u{e9}", "caf-"),
            ("__x", "x"),
            ("-.x", "local"),
            ("", "local"),
            ("t7", "local"),
            ("t0", "t0"),
            ("t7a", "t7a"),
            (long.as_str(), cut.as_str()),
        ];
        for (host, name) in cases {
            assert_eq!(herdr_machine_name(host), name, "{host:?}");
        }
        let here = local_herdr_name();
        assert_eq!(herdr_machine_name(&here), here, "already a clean name");
    }

    /// Herdr's saved machines file as Herdr writes it.
    fn herdr_file(ssh: serde_json::Value) -> String {
        json!({"version": 1, "selected_profile": "p1", "ssh": ssh}).to_string()
    }

    fn profile(
        id: &str,
        label: &str,
        target: &str,
        session: &str,
        enabled: bool,
    ) -> serde_json::Value {
        json!({"id": id, "label": label, "target": target, "session": session, "enabled": enabled})
    }

    async fn names(p: &StaticFileProvider) -> Vec<(String, Option<String>)> {
        p.load()
            .await
            .unwrap()
            .into_iter()
            .map(|s| (s.key, s.herdr_name))
            .collect()
    }

    fn named(v: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        v.iter()
            .map(|(k, n)| (k.to_string(), n.map(str::to_owned)))
            .collect()
    }

    #[tokio::test]
    async fn static_machines_take_the_label_herdr_saved_for_their_target() {
        let dir = tempfile::tempdir().unwrap();
        let machines = dir.path().join("machines.json");
        let entry = |id: &str, target: &str| {
            json!({"id": id, "label": target, "target": target, "transport": "ssh",
                   "bridge_command": ["x", target]})
        };
        std::fs::write(
            &machines,
            json!({"machines": [
                {"id": "this-mac", "label": "This Mac", "transport": "local", "bridge_command": ["x"]},
                entry("m-1", "me@build"),
                entry("m-2", "me@lab"),
                entry("m-3", "me@off"),
                entry("m-4", "me@two"),
                entry("m-5", "me@box"),
            ]})
            .to_string(),
        )
        .unwrap();
        let endpoints = dir.path().join("herdr/client/endpoints.json");
        let p = StaticFileProvider::new(machines.clone(), Some(endpoints.clone()));
        let here = local_herdr_name();

        // No saved machines file: only the hub's own machine has a name.
        let none = named(&[
            ("static:this-mac", Some(here.as_str())),
            ("static:m-1", None),
            ("static:m-2", None),
            ("static:m-3", None),
            ("static:m-4", None),
            ("static:m-5", None),
        ]);
        assert_eq!(names(&p).await, none);

        // The exact target in the default session names a machine, enabled
        // or not; another session's profile does not; the first of two wins;
        // `ssh://me@box` is not the target `me@box`.
        std::fs::create_dir_all(endpoints.parent().unwrap()).unwrap();
        let saved = |build: &str| {
            herdr_file(json!([
                profile("p1", build, "me@build", "default", true),
                profile("p2", "lab/agents", "me@lab", "agents", true),
                profile("p3", "Off box", "me@off", "default", false),
                profile("p4", "First", "me@two", "default", true),
                profile("p5", "Second", "me@two", "default", true),
                profile("p6", "Box", "ssh://me@box", "default", true),
            ]))
        };
        std::fs::write(&endpoints, saved("Build box")).unwrap();
        let good = named(&[
            ("static:this-mac", Some(here.as_str())),
            ("static:m-1", Some("Build box")),
            ("static:m-2", None),
            ("static:m-3", Some("Off box")),
            ("static:m-4", Some("First")),
            ("static:m-5", None),
        ]);
        assert_eq!(names(&p).await, good);

        // Read again only when the modification time or size changed: the
        // same size and time is not read; a new time is.
        let read_at = std::fs::metadata(&endpoints).unwrap().modified().unwrap();
        std::fs::write(&endpoints, saved("Build bot")).unwrap();
        let f = std::fs::File::options()
            .write(true)
            .open(&endpoints)
            .unwrap();
        f.set_modified(read_at).unwrap();
        assert_eq!(names(&p).await, good);
        f.set_modified(read_at + Duration::from_secs(5)).unwrap();
        drop(f);
        let renamed = names(&p).await;
        assert_eq!(renamed[1], ("static:m-1".into(), Some("Build bot".into())));

        // A file that does not parse (half written) keeps the names read last.
        std::fs::write(&endpoints, &saved("Build box")[..40]).unwrap();
        assert_eq!(names(&p).await, renamed);
        // A missing file means no names.
        std::fs::remove_file(&endpoints).unwrap();
        assert_eq!(names(&p).await, none);
        // With no good read yet, a file that does not parse means no names;
        // the machines file is read all the same.
        std::fs::write(&endpoints, "{\"version\": 1, \"ssh\": [").unwrap();
        let fresh = StaticFileProvider::new(machines.clone(), Some(endpoints.clone()));
        assert_eq!(names(&fresh).await, none);

        // Without Herdr's file (a Test Run) nothing is named, not even the
        // hub's own machine.
        let off = StaticFileProvider::new(machines, None);
        assert!(names(&off).await.iter().all(|(_, n)| n.is_none()));
    }

    #[test]
    fn herdr_and_hc_machines_are_named_by_their_label() {
        let t = BridgeTemplate::default();
        let p1 = profile("p1", "Build box", "me@build", "default", true);
        let saved = herdr_file(json!([p1]));
        let s = parse_herdr_endpoints(saved.as_bytes(), &t).unwrap();
        assert_eq!(s[0].label, "Build box");
        assert_eq!(s[0].herdr_name.as_deref(), Some("Build box"));
        let list = json!({"machines": [{"name": "box", "target": "box", "id": "c1"}]});
        let s = hc_specs(&list, &t);
        assert_eq!(s[0].label, "box");
        assert_eq!(s[0].herdr_name.as_deref(), Some("box"));
    }

    #[test]
    fn hc_machines_become_bridges() {
        let list = json!({"machines": [
            {"name": "box", "target": "user@10.0.0.7:2222", "id": "c1", "host": "h", "version": "1", "state": "connected"},
            {"name": "vps", "target": "vps", "id": "c2", "host": "h", "version": "1", "state": "unreachable"},
            {"name": "wsl", "target": "wsl.exe -d Ubuntu -e sh -c", "via": true, "id": "c3", "host": "h", "version": "1", "state": "connected"}
        ]});
        let t = BridgeTemplate::default();
        let s = hc_specs(&list, &t);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].key, "hc:c1");
        assert_eq!(s[0].bridge[3], "ssh://user@10.0.0.7:2222");
        assert_eq!(s[1].bridge[3], "vps");
        assert_eq!(
            s[2].bridge,
            vec![
                "sh",
                "-c",
                "wsl.exe -d Ubuntu -e sh -c 'yahui-gateway bridge'"
            ]
        );
    }
}
