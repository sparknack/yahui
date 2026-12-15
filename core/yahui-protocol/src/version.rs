//! Per-protocol version negotiation and `session.hello` (architecture §5.1, §5.6).

use crate::ids::{ConnectionId, DeviceId, EndpointId, GatewayId, MachineId};
use crate::macros::open_enum;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

/// Protocol name of the catalog protocol.
pub const CATALOG: &str = "catalog";
/// Protocol name of the terminal protocol.
pub const TERMINAL: &str = "terminal";
/// Protocol name of the agent session protocol.
pub const AGENT: &str = "agent";
/// Protocol name of the files protocol (read-only file browsing).
pub const FILES: &str = "files";
/// Protocol name of the Git changes protocol (read-only status and diffs).
pub const GIT: &str = "git";
/// Protocol name of the forward protocol (TCP to a machine's loopback ports).
pub const FORWARD: &str = "forward";
/// Protocol name of the attachment protocol (files and images for a prompt).
pub const ATTACHMENT: &str = "attachment";
/// Protocol name of the Workspace Groups protocol (`crate::groups`).
pub const GROUPS: &str = "groups";
/// Account usage read by tokscale (`crate::account_usage`).
pub const ACCOUNT_USAGE: &str = "account_usage";

/// Current catalog protocol version.
pub const CATALOG_VERSION: u32 = 1;
/// Current agent session protocol version.
pub const AGENT_VERSION: u32 = 1;
/// Current terminal protocol version.
pub const TERMINAL_VERSION: u32 = 1;
/// Current files protocol version.
pub const FILES_VERSION: u32 = 1;
/// Current Git changes protocol version.
pub const GIT_VERSION: u32 = 1;
/// Current forward protocol version.
pub const FORWARD_VERSION: u32 = 1;
/// Current attachment protocol version.
pub const ATTACHMENT_VERSION: u32 = 1;
/// Current Workspace Groups protocol version.
pub const GROUPS_VERSION: u32 = 1;
/// Current account usage protocol version.
pub const ACCOUNT_USAGE_VERSION: u32 = 1;

/// Inclusive version range `[min, max]`, encoded as a two-element array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VersionRange {
    pub min: u32,
    pub max: u32,
}

impl VersionRange {
    pub const fn new(min: u32, max: u32) -> Self {
        VersionRange { min, max }
    }

    /// The window a component supports for a current version: current and previous (§5.6).
    pub const fn window(current: u32) -> Self {
        let min = if current > 1 { current - 1 } else { current };
        VersionRange { min, max: current }
    }

    /// An inverted range (`min > max`) supports nothing.
    pub fn is_empty(&self) -> bool {
        self.min > self.max
    }

    pub fn contains(&self, v: u32) -> bool {
        self.min <= v && v <= self.max
    }

    /// Common sub-range, or `None` when there is none.
    pub fn intersect(&self, other: &VersionRange) -> Option<VersionRange> {
        let r = VersionRange {
            min: self.min.max(other.min),
            max: self.max.min(other.max),
        };
        (!r.is_empty()).then_some(r)
    }
}

impl Serialize for VersionRange {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [self.min, self.max].serialize(s)
    }
}

impl<'de> Deserialize<'de> for VersionRange {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Vec::<u32>::deserialize(d)?;
        match v.as_slice() {
            [min, max] => Ok(VersionRange {
                min: *min,
                max: *max,
            }),
            _ => Err(D::Error::custom("version range must be [min, max]")),
        }
    }
}

/// Supported ranges keyed by protocol name. Unknown protocol names are kept.
pub type ProtocolRanges = BTreeMap<String, VersionRange>;
/// Negotiated versions keyed by protocol name; protocols without intersection are absent.
pub type ProtocolVersions = BTreeMap<String, u32>;

/// The ranges this crate implements: catalog, terminal, agent, files, git, forward, attachment, groups and account usage, current and previous version.
pub fn supported_ranges() -> ProtocolRanges {
    let mut m = ProtocolRanges::new();
    m.insert(CATALOG.to_owned(), VersionRange::window(CATALOG_VERSION));
    m.insert(TERMINAL.to_owned(), VersionRange::window(TERMINAL_VERSION));
    m.insert(AGENT.to_owned(), VersionRange::window(AGENT_VERSION));
    m.insert(FILES.to_owned(), VersionRange::window(FILES_VERSION));
    m.insert(GIT.to_owned(), VersionRange::window(GIT_VERSION));
    m.insert(FORWARD.to_owned(), VersionRange::window(FORWARD_VERSION));
    m.insert(
        ATTACHMENT.to_owned(),
        VersionRange::window(ATTACHMENT_VERSION),
    );
    m.insert(GROUPS.to_owned(), VersionRange::window(GROUPS_VERSION));
    m.insert(
        ACCOUNT_USAGE.to_owned(),
        VersionRange::window(ACCOUNT_USAGE_VERSION),
    );
    m
}

/// For each protocol both sides list, the highest common version.
/// Protocols without intersection (or listed by only one side) are omitted.
pub fn negotiate(local: &ProtocolRanges, remote: &ProtocolRanges) -> ProtocolVersions {
    local
        .iter()
        .filter_map(|(name, l)| {
            let r = remote.get(name)?;
            l.intersect(r).map(|common| (name.clone(), common.max))
        })
        .collect()
}

/// Range-level intersection per protocol, for a hub that combines what the
/// client and a source support before negotiating (§5.6: the hub reports the
/// versions that it and the target source both support).
pub fn intersect_ranges(a: &ProtocolRanges, b: &ProtocolRanges) -> ProtocolRanges {
    a.iter()
        .filter_map(|(name, ra)| {
            let rb = b.get(name)?;
            ra.intersect(rb).map(|r| (name.clone(), r))
        })
        .collect()
}

open_enum! {
    /// Which component is too old for a protocol (§5.6 "需要升级").
    pub enum Party {
        Client => "client",
        Hub => "hub",
        Source => "source",
    }
}

/// When the parties' ranges for one protocol have no common version, the
/// parties whose highest version is below the highest minimum are too old.
/// Returns an empty list when a common version exists. A party with an
/// empty (inverted) range is reported as too old.
pub fn too_old(ranges: &[(Party, VersionRange)]) -> Vec<Party> {
    let mut out: Vec<Party> = ranges
        .iter()
        .filter(|(_, r)| r.is_empty())
        .map(|(p, _)| p.clone())
        .collect();
    let valid: Vec<&(Party, VersionRange)> = ranges.iter().filter(|(_, r)| !r.is_empty()).collect();
    let Some(max_min) = valid.iter().map(|(_, r)| r.min).max() else {
        return out;
    };
    let min_max = valid.iter().map(|(_, r)| r.max).min().unwrap_or(u32::MAX);
    if min_max >= max_min && out.is_empty() {
        return out;
    }
    out.extend(
        valid
            .iter()
            .filter(|(_, r)| r.max < max_min)
            .map(|(p, _)| p.clone()),
    );
    out
}

/// Client platform information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub platform: String,
    pub version: String,
}

/// `session.hello` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloParams {
    pub protocols: ProtocolRanges,
    pub device_id: DeviceId,
    pub client: ClientInfo,
    /// Frame codecs the client decodes, preferred first (`deflate`;
    /// `crate::frame`). Empty: nothing is compressed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compression: Vec<String>,
}

open_enum! {
    /// Access path of the connection (§5.3).
    pub enum Route {
        Loopback => "loopback",
        /// An address the client dials directly (LAN, Tailscale, any
        /// routable address: one mechanism, docs/02-gateway/02.07).
        Direct => "direct",
        Lan => "lan",
        Tailscale => "tailscale",
        Relay => "relay",
    }
}

/// This connection's info (§5.3 `ConnectionInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionInfo {
    pub id: ConnectionId,
    pub route: Route,
    pub endpoint_id: Option<EndpointId>,
    pub authenticated: bool,
}

/// Limits advertised by the hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub max_message_bytes: u64,
    pub max_page_items: u64,
    pub max_watch_queue_bytes: u64,
}

/// `session.hello` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloResult {
    pub gateway_id: GatewayId,
    /// Negotiated version per protocol (client ↔ hub).
    pub protocols: ProtocolVersions,
    pub capabilities: Vec<String>,
    pub cache_epoch: String,
    pub connection: ConnectionInfo,
    pub limits: Limits,
    /// The frame codec the hub agreed to from the client's list: from the
    /// frame after this result, both sides may send compressed payloads.
    /// Absent: nothing is compressed on this connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compression: Option<String>,
}

/// A source's `session.hello` result (hub ↔ source): the [`HelloResult`]
/// and what only a source says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceHelloResult {
    #[serde(flatten)]
    pub base: HelloResult,
    /// The machine this source owns (`base.gateway_id` carries the same value).
    pub machine_id: MachineId,
    /// `source`.
    pub role: String,
    /// Everything this source supports, so that a hub can say which party is
    /// too old when a protocol has no common version (§5.6).
    pub supported_protocols: ProtocolRanges,
    /// The version line of the gateway build this source runs in, as
    /// `yahui-gateway --version` prints it after the name:
    /// `0.0.8 (1a2b3c4d5e6f)`. Left out by a source started without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_version: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn source_hello(gateway_version: Option<&str>) -> serde_json::Value {
        let mut v = json!({
            "gateway_id": "machine-a",
            "protocols": {"catalog": 1, "terminal": 1, "agent": 1},
            "capabilities": ["catalog.read", "terminal.view"],
            "cache_epoch": "c_1",
            "connection": {"id": "conn-1", "route": "loopback", "endpoint_id": null, "authenticated": true},
            "limits": {"max_message_bytes": 4194304, "max_page_items": 200, "max_watch_queue_bytes": 4194304},
            "machine_id": "machine-a",
            "role": "source",
            "supported_protocols": {"catalog": [1, 1], "terminal": [1, 1], "agent": [1, 1]}
        });
        if let Some(g) = gateway_version {
            v["gateway_version"] = json!(g);
        }
        v
    }

    #[test]
    fn a_source_hello_names_its_gateway_version() {
        let v = source_hello(Some("0.0.8 (1a2b3c4d5e6f)"));
        let r: SourceHelloResult = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(r.gateway_version.as_deref(), Some("0.0.8 (1a2b3c4d5e6f)"));
        assert_eq!(r.machine_id.as_str(), "machine-a");
        assert_eq!(r.base.gateway_id.as_str(), "machine-a");
        assert_eq!(r.role, "source");
        assert_eq!(r.supported_protocols[CATALOG], VersionRange::new(1, 1));
        assert_eq!(r.base.protocols[TERMINAL], 1);
        assert_eq!(serde_json::to_value(&r).unwrap(), v);
    }

    #[test]
    fn a_source_hello_without_a_gateway_version_writes_none_back() {
        let v = source_hello(None);
        let r: SourceHelloResult = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(r.gateway_version, None);
        let out = serde_json::to_value(&r).unwrap();
        assert!(out.get("gateway_version").is_none());
        assert_eq!(out, v);
    }
}
