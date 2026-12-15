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
use std::time::Duration;
use yahui_protocol::hub::Transport;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One machine as a provider describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineSpec {
    /// Unique within the hub: `<provider>:<provider's own id>`.
    pub key: String,
    /// Presentation only; the global identity comes from the source.
    pub label: String,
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
    pub bridge: Vec<String>,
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
/// (`local` | `ssh`, default `ssh`) is reported in the machine list. Other
/// fields are ignored (the Mac app keeps its own there).
pub struct StaticFileProvider {
    pub path: PathBuf,
}

pub fn parse_static(bytes: &[u8]) -> Result<Vec<MachineSpec>, String> {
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
            parse_static(&bytes).map_err(|e| format!("{}: {e}", self.path.display()))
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

pub fn parse_herdr_endpoints(
    bytes: &[u8],
    template: &BridgeTemplate,
) -> Result<Vec<MachineSpec>, String> {
    let c: HerdrCatalog = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if c.version != 1 {
        return Err(format!(
            "unsupported endpoint catalog version {}",
            c.version
        ));
    }
    Ok(c.ssh
        .into_iter()
        .filter(|e| e.enabled)
        .map(|e| MachineSpec {
            key: format!("herdr:{}", e.id),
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
