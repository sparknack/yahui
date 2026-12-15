//! Hub-level types: the machine list (`machines.watch`, `machines.changed`).
//!
//! The hub implements only connection-level methods (§5.5): `session.hello`,
//! `machines.watch`, devices and pairing. Everything else is forwarded to the
//! machine's source.

use crate::error::ApiError;
use crate::ids::{MachineId, Seq, WatchId};
use crate::macros::open_enum;
use crate::version::{Party, ProtocolVersions};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

open_enum! {
    /// How the hub reaches the machine.
    pub enum Transport {
        Local => "local",
        Ssh => "ssh",
    }
}

open_enum! {
    /// Link state between the hub and the machine's source.
    pub enum ConnectionState {
        Connecting => "connecting",
        Online => "online",
        Reconnecting => "reconnecting",
        Attention => "attention",
        Disabled => "disabled",
    }
}

/// A protocol this machine cannot speak with the requesting client, and who is too old.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeRequired {
    /// Protocol name, e.g. `"catalog"`.
    pub protocol: String,
    /// The component(s) whose supported range is entirely below the others'.
    pub too_old: Vec<Party>,
}

/// One machine as listed by `machines.watch` (architecture §3.2 `Machine`,
/// plus the per-machine negotiated protocol versions of §5.6).
///
/// Unknown fields are preserved in `extra` and re-encoded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub id: MachineId,
    /// Yahui's name of the link (the Mac's added machine, a provider's label).
    pub label: String,
    /// The name the Herdr on the hub's machine gives this machine: a saved
    /// machine's label there (what `herdr --machine` takes, what Herdr's
    /// sidebar shows); for the hub's own machine its host name as
    /// herdr-core names a machine. Left out when that Herdr has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub herdr_name: Option<String>,
    pub transport: Transport,
    pub enabled: bool,
    /// Order hint only; the client's own ordering preference wins.
    pub order: i64,
    pub connection: ConnectionState,
    pub last_error: Option<ApiError>,
    /// Versions negotiated for this machine: client ∩ hub ∩ source.
    #[serde(default)]
    pub protocols: ProtocolVersions,
    /// Protocols without a common version; nonempty means "needs upgrade".
    #[serde(default)]
    pub upgrade_required: Vec<UpgradeRequired>,
    /// The version line of the gateway that runs this machine's source
    /// (`0.0.8 (1a2b3c4d5e6f)`), from the source's hello; while the link is
    /// down, the last connection's. Left out when no connection of this hub
    /// process said one. Display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_version: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Machine {
    /// Whether the catalog protocol is unusable for this machine (shown as
    /// "needs upgrade", not offline and not an empty catalog).
    pub fn needs_catalog_upgrade(&self) -> bool {
        !self.protocols.contains_key(crate::version::CATALOG)
            || self
                .upgrade_required
                .iter()
                .any(|u| u.protocol == crate::version::CATALOG)
    }
}

/// A machine the hub keeps a link to that never reached its source, so it
/// has no machine id yet (architecture §6.3 `unresolved`): what the link is
/// doing until the machine joins [`MachineList::machines`].
///
/// Unknown fields are preserved in `extra` and re-encoded. The hub puts its
/// own fields there as on [`Machine`]: `hub_key` (the hub's key of the
/// link) and `activity` (what the bridge reports: `installing`, `updating`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnresolvedMachine {
    pub label: String,
    /// As [`Machine::herdr_name`]: the hub knows it before the link reaches
    /// the source. Left out when the hub's Herdr has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub herdr_name: Option<String>,
    pub connection: ConnectionState,
    pub last_error: Option<ApiError>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `machines.watch` params (none).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachinesWatchParams {}

/// Snapshot of the machine list; also the data of `machines.changed`
/// (the complete list, §6.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineList {
    pub machines: Vec<Machine>,
    /// Links that never reached their source; a change of their state is
    /// a change of the list. Absent when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<UnresolvedMachine>,
}

/// `machines.watch` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachinesWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub snapshot: MachineList,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unresolved_machines_carry_their_link_state_and_the_hubs_fields() {
        let data = json!({
            "machines": [],
            "unresolved": [{
                "label": "build box",
                "connection": "attention",
                "last_error": {"code": "runtime_offline", "message": "ssh: no route to host", "retry": "safe"},
                "hub_key": "static:m-1",
                "activity": "installing"
            }]
        });
        let l: MachineList = serde_json::from_value(data.clone()).unwrap();
        let u = &l.unresolved[0];
        assert_eq!(u.label, "build box");
        assert_eq!(u.connection, ConnectionState::Attention);
        assert_eq!(
            u.last_error.as_ref().map(|e| e.message.as_str()),
            Some("ssh: no route to host")
        );
        assert_eq!(u.extra["hub_key"], "static:m-1");
        assert_eq!(u.extra["activity"], "installing");
        assert_eq!(serde_json::to_value(&l).unwrap(), data);
    }

    #[test]
    fn herdr_names_of_machines_and_unresolved_links_read_and_write_back_unchanged() {
        let data = json!({
            "machines": [
                {"id": "m-1", "label": "This Mac", "herdr_name": "machine-a", "transport": "local",
                 "enabled": true, "order": 0, "connection": "online", "last_error": null,
                 "protocols": {"catalog": 1}, "upgrade_required": [], "hub_key": "static:this-mac"},
                {"id": "m-2", "label": "me@build", "herdr_name": "Build box", "transport": "ssh",
                 "enabled": true, "order": 1, "connection": "reconnecting", "last_error": null,
                 "protocols": {"catalog": 1}, "upgrade_required": [], "hub_key": "static:b-1"}
            ],
            "unresolved": [{
                "label": "me@gpu",
                "herdr_name": "gpu",
                "connection": "attention",
                "last_error": {"code": "runtime_offline", "message": "ssh: no route to host", "retry": "safe"},
                "hub_key": "static:b-3"
            }]
        });
        let l: MachineList = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(l.machines[0].herdr_name.as_deref(), Some("machine-a"));
        assert_eq!(l.machines[0].label, "This Mac");
        assert_eq!(l.machines[1].herdr_name.as_deref(), Some("Build box"));
        assert_eq!(l.unresolved[0].herdr_name.as_deref(), Some("gpu"));
        for m in &l.machines {
            assert!(!m.extra.contains_key("herdr_name"));
        }
        assert!(!l.unresolved[0].extra.contains_key("herdr_name"));
        assert_eq!(serde_json::to_value(&l).unwrap(), data);
    }

    #[test]
    fn a_list_without_herdr_names_writes_no_herdr_name_key() {
        let data = json!({
            "machines": [
                {"id": "m-3", "label": "me@lab", "transport": "ssh", "enabled": true, "order": 2,
                 "connection": "online", "last_error": null, "protocols": {"catalog": 1},
                 "upgrade_required": []}
            ],
            "unresolved": [{"label": "me@gpu", "connection": "connecting", "last_error": null}]
        });
        let l: MachineList = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(l.machines[0].herdr_name, None);
        assert_eq!(l.unresolved[0].herdr_name, None);
        let out = serde_json::to_value(&l).unwrap();
        assert!(out["machines"][0].get("herdr_name").is_none());
        assert!(out["unresolved"][0].get("herdr_name").is_none());
        assert_eq!(out, data);
    }

    #[test]
    fn a_list_without_unresolved_machines_reads_and_writes_as_before() {
        let data = json!({"machines": []});
        let l: MachineList = serde_json::from_value(data.clone()).unwrap();
        assert!(l.unresolved.is_empty());
        assert_eq!(serde_json::to_value(&l).unwrap(), data);
    }
}
