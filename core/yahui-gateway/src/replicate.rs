//! The Mac as manager of its machines' direct access (docs/02-gateway/02.07,
//! step 2): copies the device registry to every machine added over ssh and
//! keeps each machine's hub listening as the owner decided.
//!
//! A thread of `app-hub`. Every couple of seconds it compares, per ssh
//! machine whose link is online, what the machine was last given (registry
//! revision, listening on/off, this gateway's version) with what it should
//! have, and runs `machine-hub sync` there over the user's ssh when they
//! differ, when the link has just come back (the machine may have rebooted:
//! the sync starts its hub again), or 30 s after a failed sync. A machine
//! that is offline catches up the next time its link is online; until then
//! a device the Mac revoked can still reach it directly, which Settings ›
//! Devices shows as "not synced". The result goes into `machines.json`
//! (`direct`: the machine directory the hub publishes to devices) and
//! `hub/replication.json` (per-machine sync state for Settings).
//!
//! Which links are online it asks the hub in its own process
//! ([`yahui_hub::Hub::online_links`]), never over the owner socket: every
//! connection there is a `client connected` line in the hub's log.

use crate::machines::{self, Direct, Home, Kind, MachinesFile};
use crate::remote::{InstallDir, Ssh, DEFAULT_INSTALL_DIR};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Weak;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// One machine's replication state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replica {
    pub label: String,
    /// The registry revision the machine holds (as it said).
    #[serde(default)]
    pub revision: Option<u64>,
    /// Listening asked for at the last successful sync.
    #[serde(default)]
    pub listen: Option<bool>,
    /// The gateway version the machine runs (as it said at the last sync):
    /// this Mac's, or a newer one another Mac put there.
    #[serde(default)]
    pub version: Option<String>,
    /// This Mac's gateway version at the last successful sync: a new app
    /// syncs again once (whatever version the machine runs; comparing
    /// with `version` would sync every round while it runs a newer one).
    #[serde(default)]
    pub synced_by: Option<String>,
    #[serde(default)]
    pub synced_at_unix: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub failed_at_unix: Option<u64>,
    /// The link was online at the last look.
    #[serde(default)]
    pub online: bool,
    /// The owner's per-machine "Allow devices to connect directly".
    #[serde(default)]
    pub direct_enabled: bool,
    /// The machine listened for devices at the last sync, and where.
    #[serde(default)]
    pub listening: Option<bool>,
    #[serde(default)]
    pub addresses: Vec<String>,
    /// Step 3: what the machine was given of the relay at the last
    /// successful sync: a fingerprint (SHA-256 of URL, credential and id;
    /// never the credential), or "off".
    #[serde(default)]
    pub relay: Option<String>,
    /// The owner's per-machine "Reachable through relay".
    #[serde(default)]
    pub relay_enabled: bool,
    /// The machine's relay listener as it said at the last sync
    /// (`connected`, `connecting`, `failed`, `off`).
    #[serde(default)]
    pub relay_state: Option<String>,
}

/// The relay a machine should have (step 3): the Mac's relay and
/// credential with the machine's own id, while the Mac has a relay and the
/// owner leaves "Reachable through relay" on.
fn relay_for(
    home: &Home,
    mac: Option<&yahui_hub::store::RelaySettings>,
    m: &machines::Entry,
) -> Option<yahui_hub::store::RelaySettings> {
    let mac = mac.filter(|r| r.enabled)?;
    if !m.relay_enabled.unwrap_or(true) {
        return None;
    }
    let id = machines::ensure_relay_id(home, &m.id).ok()?;
    Some(yahui_hub::store::RelaySettings {
        url: mac.url.clone(),
        token: mac.token.clone(),
        relay_id: id,
        enabled: true,
    })
}

fn relay_fingerprint(r: Option<&yahui_hub::store::RelaySettings>) -> String {
    match r {
        None => "off".into(),
        Some(r) => yahui_relay::token_sha256(&format!("{}\n{}\n{}", r.url, r.token, r.relay_id)),
    }
}

pub fn state_path(home: &Home) -> std::path::PathBuf {
    home.hub_state().join("replication.json")
}

pub fn load_state(home: &Home) -> BTreeMap<String, Replica> {
    std::fs::read(state_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_state(home: &Home, s: &BTreeMap<String, Replica>) {
    let _ = yahui_hub::store::write_private(
        &state_path(home),
        &serde_json::to_vec_pretty(s).expect("serializes"),
    );
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The port machines listen on (debug builds: `YAHUI_GATEWAY_TEST_DIRECT_PORT`).
fn direct_port() -> Option<u16> {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var("YAHUI_GATEWAY_TEST_DIRECT_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Some(p);
    }
    None
}

fn interval() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("YAHUI_GATEWAY_TEST_SYNC_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(2)
}

/// Starts the replicator thread of an `app-hub`; it ends with the hub.
pub fn spawn(home: Home, hub: Weak<yahui_hub::Hub>) {
    std::thread::spawn(move || loop {
        let started = Instant::now();
        let Some(online) = hub.upgrade().map(|h| h.online_links()) else {
            return;
        };
        round(&home, &online);
        let wait = interval();
        let spent = started.elapsed();
        if spent < wait {
            std::thread::sleep(wait - spent);
        }
    });
}

/// One look at every machine; syncs those that need it. `online`: the
/// keys of the hub's links that are online.
pub fn round(home: &Home, online: &[String]) {
    let Ok(store) = yahui_hub::store::HubStore::open(&home.hub_state()) else {
        return;
    };
    let registry = std::fs::read(store.devices_path()).unwrap_or_else(|_| b"{}".to_vec());
    let revision = serde_json::from_slice::<Value>(&registry)
        .ok()
        .and_then(|v| v["revision"].as_u64())
        .unwrap_or(0);
    let mac_listen = store.load_listen().enabled;
    let mac_relay = store.load_relay();
    let manager = store.gateway_id().to_owned();
    let Ok(file) = MachinesFile::load(home) else {
        return;
    };
    let mut state = load_state(home);
    let before = state.clone();
    state.retain(|id, _| file.machines.iter().any(|m| &m.id == id));
    let ours = crate::version();
    for m in file.machines.iter().filter(|m| m.kind == Kind::Ssh) {
        let rec = state.entry(m.id.clone()).or_default();
        rec.label = m.label.clone();
        rec.direct_enabled = m.direct_enabled.unwrap_or(true);
        rec.relay_enabled = m.relay_enabled.unwrap_or(true);
        let up = online.contains(&m.hub_key());
        let came_back = up && !rec.online;
        rec.online = up;
        if !up {
            continue;
        }
        let want_listen = mac_listen && m.direct_enabled.unwrap_or(true);
        let want_relay = relay_for(home, mac_relay.as_ref(), m);
        let relay_fp = relay_fingerprint(want_relay.as_ref());
        let retry_due = rec
            .failed_at_unix
            .is_some_and(|t| now().saturating_sub(t) >= 30);
        let behind = rec.revision != Some(revision)
            || rec.listen != Some(want_listen)
            || rec.relay.as_deref() != Some(relay_fp.as_str())
            || rec.synced_by.as_deref() != Some(ours.as_str());
        let failed_before = rec.error.is_some();
        // A machine whose relay listener gave up (credential refused, the
        // relay over its quota) is asked again every 30 s: the sync
        // restarts it, so it follows the owner fixing the relay quickly.
        let relay_retry = want_relay.is_some()
            && matches!(
                rec.relay_state.as_deref(),
                Some("failed" | "unauthorized" | "over_quota")
            )
            && rec
                .synced_at_unix
                .is_some_and(|t| now().saturating_sub(t) >= 30);
        if !(came_back
            || relay_retry
            || (behind && (!failed_before || retry_due))
            || (failed_before && retry_due))
        {
            continue;
        }
        match sync_one(
            home,
            m,
            &manager,
            &registry,
            want_listen,
            want_relay.as_ref(),
        ) {
            Ok((v, direct)) => {
                rec.revision = v["revision"].as_u64();
                rec.listen = Some(want_listen);
                rec.relay = Some(relay_fp);
                rec.relay_state = v["relay"]["state"].as_str().map(str::to_owned);
                rec.version = v["version"].as_str().map(str::to_owned);
                rec.synced_by = Some(ours.clone());
                rec.synced_at_unix = Some(now());
                rec.error = None;
                rec.failed_at_unix = None;
                rec.listening = Some(direct.enabled);
                rec.addresses = direct.addresses.clone();
                let _ = machines::set_direct(home, &m.id, Some(direct));
            }
            Err(e) => {
                tracing::warn!(machine = %m.id, error = %e, "sync failed");
                rec.error = Some(e);
                rec.failed_at_unix = Some(now());
            }
        }
    }
    if state != before {
        save_state(home, &state);
    }
}

/// `machine-hub sync` on one machine; its answer and the directory entry.
fn sync_one(
    home: &Home,
    m: &machines::Entry,
    manager: &str,
    registry: &[u8],
    listen: bool,
    relay: Option<&yahui_hub::store::RelaySettings>,
) -> Result<(Value, Direct), String> {
    // Stdin: the registry and the relay (with its credential, which is
    // why it goes over stdin and never on a command line).
    let registry: Value = serde_json::from_slice(registry).unwrap_or(Value::Null);
    let envelope = serde_json::json!({
        "registry": registry,
        "relay": relay.map(|r| serde_json::json!({
            "url": r.url, "token": r.token, "relay_id": r.relay_id, "enabled": r.enabled})),
    });
    let registry = serde_json::to_vec(&envelope).expect("serializes");
    let registry = registry.as_slice();
    let target = m.target.clone().ok_or("no ssh target")?;
    let dir = InstallDir::parse(m.install_dir.as_deref().unwrap_or(DEFAULT_INSTALL_DIR))
        .map_err(|p| p.message)?;
    // The registry goes over stdin, from a private temporary file.
    let tmp = home
        .run_dir()
        .join(format!(".registry-{}-{}.json", std::process::id(), m.id));
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(registry).map_err(|e| e.to_string())?;
    }
    let mut script = format!(
        "D={}; exec \"$D/yahui-gateway\" machine-hub sync --home \"$D\" --backend herdr --manager {manager} --listen {}",
        dir.sh(),
        if listen { "on" } else { "off" }
    );
    if let Some(p) = direct_port() {
        script.push_str(&format!(" --port {p}"));
    }
    let out = Ssh::new(&target).run_ok(
        &script,
        Some(&tmp),
        Duration::from_secs(60),
        "Updating direct access",
    );
    let _ = std::fs::remove_file(&tmp);
    let out = out.map_err(|p| p.message)?;
    let v: Value = out
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok())
        .ok_or("no answer from the machine's hub")?;
    if v["event"] != "synced" {
        return Err(v["message"].as_str().unwrap_or("sync failed").to_owned());
    }
    let bound = v["listening"]["bound"]
        .as_array()
        .is_some_and(|b| !b.is_empty());
    let direct = Direct {
        gateway_id: v["gateway_id"].as_str().unwrap_or_default().to_owned(),
        cert_sha256: v["cert_sha256"].as_str().unwrap_or_default().to_owned(),
        addresses: v["addresses"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        enabled: listen && bound,
        machine_id: v["machine_id"].as_str().map(str::to_owned),
        error: v["listening"]["error"]
            .as_str()
            .or_else(|| v["listen_error"].as_str())
            .map(str::to_owned),
        relay_id: relay
            .filter(|_| v["relay"]["configured"] == true)
            .map(|r| r.relay_id.clone()),
    };
    Ok((v, direct))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A round never dials the hub's owner socket: every connection there
    /// is a `client connected` line in the hub's log, one per round.
    #[test]
    fn a_round_opens_no_connection_to_the_hub() {
        let t = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(t.path())).unwrap();
        let mut f = MachinesFile::default();
        f.machines.push(machines::ssh_entry(
            "m-1",
            "box",
            "me@box",
            &InstallDir::parse(DEFAULT_INSTALL_DIR).unwrap(),
        ));
        f.save(&home).unwrap();
        let hub_socket = std::os::unix::net::UnixListener::bind(home.socket()).unwrap();
        hub_socket.set_nonblocking(true).unwrap();
        round(&home, &[]);
        let dialled = hub_socket.accept();
        assert!(
            matches!(&dialled, Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
            "the round connected to the hub's owner socket"
        );
        // No link online: the machine is offline and nothing was synced.
        let s = load_state(&home);
        assert!(!s["m-1"].online);
        assert_eq!(s["m-1"].synced_at_unix, None);
    }
}
