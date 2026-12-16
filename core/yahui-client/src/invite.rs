//! What a client keeps for one paired hub (the result of pairing,
//! docs/02-gateway/02.07): how to reach it, how to recognise it and the
//! device's own key for it. The key makes this a secret: apps keep the
//! whole record in the Keychain (this device only) and never log it.

use serde::{Deserialize, Serialize};
use std::path::Path;
use yahui_protocol::jsonrpc::Permission;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub gateway_id: String,
    /// Dialable `host:port` candidates, raced with a short stagger (the
    /// last address that worked goes first); `unix:/path` is the owner's
    /// own hub on this computer (no TLS and no key, see [`Invite::local`]).
    /// The hub sends its current list on every connection and when it
    /// changes, and the client keeps it here.
    pub addresses: Vec<String>,
    /// SHA-256 (hex) of the hub's certificate; the connection is refused otherwise.
    pub cert_sha256: String,
    pub device_id: String,
    /// This device's private key (PKCS#8 DER, standard base64). Empty for
    /// the owner's local socket.
    #[serde(default)]
    pub device_key: String,
    pub permission: Permission,
    /// The hub's display name: the Mac's name; a machine's own hub from a
    /// directory: its machine's name as the manager lists it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hub_name: String,
    /// Step 2: the gateway id of the hub whose machine directory named
    /// this one (a machine's own hub, reached with the manager's device
    /// key). Empty for a hub paired directly.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manager: String,
    /// Step 3: the relay that reaches this hub when none of the addresses
    /// does (its URL, the relay credential and the hub's id there). The
    /// hub sends it on every connection; it changes when the owner rotates
    /// the credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<yahui_protocol::pairing::RelayInfo>,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("gateway_id", &self.gateway_id)
            .field("addresses", &self.addresses)
            .field("cert_sha256", &self.cert_sha256)
            .field("device_id", &self.device_id)
            .field("device_key", &"<secret>")
            .field("permission", &self.permission)
            .field("hub_name", &self.hub_name)
            .field("manager", &self.manager)
            .field("relay", &self.relay)
            .finish()
    }
}

impl Invite {
    /// The owner's local hub at `socket` (the Mac app's own hub): the
    /// connection is trusted by the hub for the OS user it comes from, so
    /// there is no certificate to pin and no key.
    pub fn local(gateway_id: &str, socket: &Path) -> Invite {
        Invite {
            gateway_id: gateway_id.to_owned(),
            addresses: vec![format!("unix:{}", socket.display())],
            cert_sha256: String::new(),
            device_id: "local-owner".into(),
            device_key: String::new(),
            permission: Permission::Control,
            hub_name: String::new(),
            manager: String::new(),
            relay: None,
        }
    }

    /// The relay address of this hub (`relay:<url>#<id>`), when it has one.
    pub fn relay_address(&self) -> Option<String> {
        self.relay
            .as_ref()
            .map(|r| yahui_relay::address(&r.url, &r.relay_id))
    }

    /// Every candidate address: the direct ones, then the relay's.
    pub fn candidates(&self) -> Vec<String> {
        let mut v = self.addresses.clone();
        v.extend(self.relay_address());
        v
    }
}

/// Parses a file of credentials: a JSON array, or one JSON object per line.
pub fn parse_invites(text: &str) -> Result<Vec<Invite>, String> {
    let t = text.trim();
    if t.starts_with('[') {
        return serde_json::from_str(t).map_err(|e| e.to_string());
    }
    t.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
        .collect()
}

pub fn load_invites(path: &Path) -> Result<Vec<Invite>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_invites(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_file_shapes() {
        let one = r#"{"gateway_id":"g","addresses":["a:1"],"cert_sha256":"00","device_id":"d","device_key":"k","permission":"read"}"#;
        assert_eq!(parse_invites(one).unwrap().len(), 1);
        assert_eq!(
            parse_invites(&format!("{one}\n\n{one}\n")).unwrap().len(),
            2
        );
        assert_eq!(parse_invites(&format!("[{one},{one}]")).unwrap().len(), 2);
        assert!(parse_invites("{").is_err());
        let i = &parse_invites(one).unwrap()[0];
        assert!(!format!("{i:?}").contains("\"k\""));
    }
}
