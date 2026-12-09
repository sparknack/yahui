//! Routes to a machine and the machine directory (docs/02-gateway/02.07,
//! step 2).
//!
//! A device can reach a machine through more than one hub: the machine's
//! own hub (direct), or the Mac's hub, which reaches the machine over ssh
//! (via the Mac). Either connection to a hub is itself direct (a LAN or
//! Tailscale address) or, from step 3 on, through a relay. The client
//! prefers, in this order: direct to the machine, via the Mac directly,
//! direct to the machine over the relay, via the Mac over the relay
//! ([`RouteKind`]). Every route carries the same
//! machine id and the same catalog, so switching is a resync, never a
//! second machine.

use serde::{Deserialize, Serialize};
use yahui_protocol::hub::{Machine, Transport};

/// How a machine is reached, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    /// The machine's own hub, dialled directly.
    Direct,
    /// A hub (the Mac's) that reaches the machine, dialled directly.
    ViaHub,
    /// The machine's own hub through the relay (step 3).
    RelayDirect,
    /// The Mac's hub through the relay (step 3).
    RelayViaHub,
}

impl RouteKind {
    /// `relayed`: the connection to the hub goes through the relay;
    /// `local`: the hub lists the machine as its own (`transport: local`).
    pub fn of(relayed: bool, local: bool) -> RouteKind {
        match (relayed, local) {
            (false, true) => RouteKind::Direct,
            (false, false) => RouteKind::ViaHub,
            (true, true) => RouteKind::RelayDirect,
            (true, false) => RouteKind::RelayViaHub,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RouteKind::Direct => "direct",
            RouteKind::ViaHub => "via_hub",
            RouteKind::RelayDirect => "relay_direct",
            RouteKind::RelayViaHub => "relay_via_hub",
        }
    }

    /// Whether a connection address is a relay's (step 3: `relay:` addresses).
    pub fn is_relay_address(addr: &str) -> bool {
        addr.starts_with("relay:")
    }

    /// The kind of `m` as listed by a hub dialled at `address`.
    pub fn for_machine(address: &str, m: &Machine) -> RouteKind {
        RouteKind::of(
            RouteKind::is_relay_address(address),
            m.transport == Transport::Local,
        )
    }
}

/// A machine's own hub, as its manager (the Mac) lists it: the machine
/// directory entry (`direct` in the machine list).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectEntry {
    pub gateway_id: String,
    pub cert_sha256: String,
    #[serde(default)]
    pub addresses: Vec<String>,
    /// The machine listens for devices now.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub machine_id: Option<String>,
    /// Step 3: the machine hub's id on the manager's relay, when the
    /// machine is reachable through the relay ("Reachable through relay").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_id: Option<String>,
}

impl DirectEntry {
    /// Whether a device can reach the machine's own hub at all: it listens
    /// for devices, or it is on the manager's relay (`relay_of_manager`).
    pub fn reachable(&self, manager_has_relay: bool) -> bool {
        self.enabled || (manager_has_relay && self.relay_id.is_some())
    }

    /// The machine hub's relay: the manager's relay and credential with the
    /// machine hub's id.
    pub fn relay(
        &self,
        manager: Option<&yahui_protocol::pairing::RelayInfo>,
    ) -> Option<yahui_protocol::pairing::RelayInfo> {
        let id = self.relay_id.as_ref()?;
        let m = manager?;
        Some(yahui_protocol::pairing::RelayInfo {
            url: m.url.clone(),
            token: m.token.clone(),
            relay_id: id.clone(),
        })
    }
}

impl DirectEntry {
    pub fn of(m: &Machine) -> Option<DirectEntry> {
        let d = m.extra.get("direct")?;
        let e: DirectEntry = serde_json::from_value(d.clone()).ok()?;
        (!e.gateway_id.is_empty() && e.cert_sha256.len() == 64).then_some(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_order() {
        let mut v = vec![
            RouteKind::of(true, false),
            RouteKind::of(false, false),
            RouteKind::of(true, true),
            RouteKind::of(false, true),
        ];
        v.sort();
        assert_eq!(
            v,
            [
                RouteKind::Direct,
                RouteKind::ViaHub,
                RouteKind::RelayDirect,
                RouteKind::RelayViaHub
            ]
        );
        assert!(RouteKind::is_relay_address(
            "relay:wss://relay.example.invalid/x"
        ));
        assert!(!RouteKind::is_relay_address("192.0.2.1:7443"));
    }
}
