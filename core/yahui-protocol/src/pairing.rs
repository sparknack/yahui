//! Pairing a device with a hub, and the owner's device-registry methods
//! (docs/02-gateway/02.07-pairing-and-devices.md).
//!
//! The hub's Mac shows a [`PairingPayload`] as a QR code (and as text to
//! paste). It carries only what is needed to reach the hub and to check
//! that it is the right one, plus a one-time code: the hub's addresses, the
//! SHA-256 of its certificate and a code that expires within minutes, works
//! once and is withdrawn when the Mac's sheet closes. No long-term secret is
//! in it. The device generates its own key pair, connects over TLS pinned
//! to that fingerprint while presenting a certificate of its key, and sends
//! [`PAIRING_CLAIM`] with the code as its first frame; the hub then records
//! the device's public key (never a secret) with the permission the owner
//! chose.
//!
//! With a relay, the payload also names the relay's URL and a short-lived
//! ticket: the hub waits at a one-time rendezvous there whose id and dial
//! token are derived from the code (`yahui_relay::pairing`), so a device
//! that cannot reach any address can still pair; such a claim waits for
//! the owner's approval on the Mac ([`PAIRING_PENDING`], [`PAIRING_APPROVE`]).

use base64::Engine;
use serde::{Deserialize, Serialize};

/// First frame of a device that pairs (instead of `session.hello`).
pub const PAIRING_CLAIM: &str = "pairing.claim";

/// Owner-only (the hub's local socket): open a pairing window.
pub const PAIRING_START: &str = "pairing.start";
/// Owner-only: where a pairing window stands.
pub const PAIRING_STATUS: &str = "pairing.status";
/// Owner-only: withdraw a pairing code (the sheet closed).
pub const PAIRING_CANCEL: &str = "pairing.cancel";
/// Owner-only, the connection that opened the window: answer a claim that
/// waits for approval (`{pairing_id, allow}`; docs 02.08 "Pairing through
/// the relay"). `pairing.status` reports such a claim as state `approval`.
pub const PAIRING_APPROVE: &str = "pairing.approve";
/// Notification from the hub to a device whose claim waits for the
/// owner's approval on the Mac (a claim through the relay): `{timeout_secs}`.
/// The claim's answer follows once the owner has chosen, or is declined after
/// `timeout_secs`.
pub const PAIRING_PENDING: &str = "pairing.pending";
/// Owner-only: the device registry with each device's live connections.
pub const DEVICES_LIST: &str = "devices.list";
/// Owner-only: revoke a device; its live connections are dropped at once.
pub const DEVICES_REVOKE: &str = "devices.revoke";
/// Owner-only: rename a device (`{device_id, name}`).
pub const DEVICES_RENAME: &str = "devices.rename";
/// A device renames itself (`{name}`) on the hub it paired with.
pub const DEVICE_RENAME: &str = "device.rename";
/// Owner-only: the hub's state (version, listening, addresses, devices).
pub const HUB_STATUS: &str = "hub.status";
/// Owner-only: turn the network listener on or off (persisted).
pub const HUB_SET_LISTENING: &str = "hub.set_listening";
/// Owner-only: stop the hub process.
pub const HUB_STOP: &str = "hub.stop";
/// Anyone connected: a round trip that proves the connection is alive.
pub const HUB_PING: &str = "hub.ping";
/// Notification from the hub to devices: its current dialable addresses.
pub const HUB_ADDRESSES: &str = "hub.addresses";
/// A device tells its manager hub how it reaches each machine now
/// (`{routes: [{machine_id, route, gateway_id, address}]}`), so the Mac's
/// device list shows routes that do not pass through it (step 2).
pub const DEVICE_ROUTES: &str = "device.routes";

/// Owner-only: set or clear the relay this hub listens on (step 3,
/// docs/02-gateway/02.08-relay.md): `{url, token, relay_id, enabled}` or
/// `{clear: true}`. Persisted; the listener follows at once.
pub const HUB_SET_RELAY: &str = "hub.set_relay";

/// A relay as a device needs it (step 3): where it is, the credential
/// that lets one use it (it grants relay use only, never data access: the
/// hub still demands the device's paired key inside the relayed TLS), and
/// the hub's random id on it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayInfo {
    #[serde(rename = "u")]
    pub url: String,
    #[serde(rename = "t")]
    pub token: String,
    #[serde(rename = "i")]
    pub relay_id: String,
}

impl std::fmt::Debug for RelayInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayInfo")
            .field("url", &self.url)
            .field("token", &"<hidden>")
            .field("relay_id", &self.relay_id)
            .finish()
    }
}

/// The text form starts with this.
pub const PAYLOAD_PREFIX: &str = "yahui-pair:1:";

/// What the QR code (or the pasted text) carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingPayload {
    /// The hub's gateway id.
    #[serde(rename = "g")]
    pub gateway_id: String,
    /// The hub's display name (the Mac's name), for the phone's list.
    #[serde(rename = "n", default)]
    pub hub_name: String,
    /// SHA-256 (hex) of the hub's certificate; the only certificate the
    /// device accepts from this hub.
    #[serde(rename = "f")]
    pub cert_sha256: String,
    /// Dialable `host:port` addresses (LAN, Tailscale, names), any order.
    #[serde(rename = "a")]
    pub addresses: Vec<String>,
    /// The one-time code.
    #[serde(rename = "c")]
    pub code: String,
    /// When the code expires (Unix seconds, the hub's clock).
    #[serde(rename = "e")]
    pub expires_at_unix: u64,
    /// The relay's URL when the hub also waits for this device at a
    /// one-time pairing rendezvous there (docs 02.08 "Pairing through the
    /// relay"); empty: direct addresses only. A URL is not a secret.
    #[serde(rename = "r", default, skip_serializing_if = "String::is_empty")]
    pub relay_url: String,
    /// The relay's ticket for that rendezvous (22 characters): lets the
    /// relay admit this one pairing dial without a relay credential; bound
    /// to the rendezvous (derived from the code) and the expiry, so it is
    /// worth nothing after the code. Never the relay credential, its hash
    /// or a relay id: the rendezvous id is derived from the code.
    #[serde(rename = "k", default, skip_serializing_if = "String::is_empty")]
    pub relay_ticket: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PayloadError {
    #[error("this is not a Yahui pairing code")]
    NotPairing,
    #[error("this pairing code is damaged: {0}")]
    Damaged(String),
}

impl PairingPayload {
    /// The text form (also what the QR code encodes):
    /// `yahui-pair:1:` + base64url (no padding) of the compact JSON.
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("serializes");
        format!(
            "{PAYLOAD_PREFIX}{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json)
        )
    }

    /// Parses the text form; whitespace around it (and inside it, from a
    /// line-wrapped paste) is ignored.
    pub fn decode(text: &str) -> Result<PairingPayload, PayloadError> {
        let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let Some(rest) = t.strip_prefix(PAYLOAD_PREFIX) else {
            return Err(PayloadError::NotPairing);
        };
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(rest)
            .map_err(|e| PayloadError::Damaged(e.to_string()))?;
        let p: PairingPayload =
            serde_json::from_slice(&bytes).map_err(|e| PayloadError::Damaged(e.to_string()))?;
        // A code is usable with a direct address or a relay rendezvous.
        let relay = !p.relay_url.is_empty();
        if relay
            && (p.relay_ticket.len() != 22
                || !(p.relay_url.starts_with("https://") || p.relay_url.starts_with("http://")))
        {
            return Err(PayloadError::Damaged("the relay part is not valid".into()));
        }
        if p.gateway_id.is_empty()
            || p.code.is_empty()
            || (p.addresses.is_empty() && !relay)
            || p.cert_sha256.len() != 64
            || !p.cert_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(PayloadError::Damaged("a required field is missing".into()));
        }
        Ok(p)
    }
}

/// `pairing.claim` params (the device's first frame).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimParams {
    pub code: String,
    /// The device's name as the owner will see it ("Anna's iPhone").
    pub name: String,
    /// What the device is (`iPhone`, `iPad`, `cli`), for the list's icon.
    #[serde(default)]
    pub kind: String,
}

/// `pairing.claim` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimResult {
    pub gateway_id: String,
    pub device_id: String,
    pub permission: crate::jsonrpc::Permission,
    /// The hub's current dialable addresses (fresher than the QR code's).
    pub addresses: Vec<String>,
    #[serde(default)]
    pub hub_name: String,
    /// The relay (step 3), when the hub has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<RelayInfo>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PairingPayload {
        PairingPayload {
            gateway_id: "gw_1".into(),
            hub_name: "Mac".into(),
            cert_sha256: "ab".repeat(32),
            addresses: vec!["192.0.2.1:7443".into(), "host.example.invalid:7443".into()],
            code: "CODE".into(),
            expires_at_unix: 1,
            relay_url: String::new(),
            relay_ticket: String::new(),
        }
    }

    #[test]
    fn text_form_round_trips_and_tolerates_wrapping() {
        let p = sample();
        let t = p.encode();
        assert!(t.starts_with(PAYLOAD_PREFIX));
        assert_eq!(PairingPayload::decode(&t).unwrap(), p);
        let wrapped = format!("  {}\n{}  \n", &t[..20], &t[20..]);
        assert_eq!(PairingPayload::decode(&wrapped).unwrap(), p);
    }

    /// The fixture the Swift tests decode (PhoneStateTests
    /// `PairingPayloadTests`): both sides must agree byte for byte.
    pub const SWIFT_FIXTURE: &str = "yahui-pair:1:eyJnIjoiZ3dfMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYiLCJuIjoiVGVzdCBNYWMiLCJmIjoiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYiIsImEiOlsiMTkyLjAuMi4xMDo3NDQzIiwiMTAwLjY0LjAuNzo3NDQzIiwidGVzdC1tYWMubG9jYWw6NzQ0MyJdLCJjIjoiVEVTVENPREUwMDAwMDAwMDAwMDAwMDAwQUIiLCJlIjoxOTAwMDAwMDAwfQ";

    #[test]
    fn the_swift_fixture_is_what_the_hub_writes() {
        let p = PairingPayload {
            gateway_id: "gw_0123456789abcdef0123456789abcdef".into(),
            hub_name: "Test Mac".into(),
            cert_sha256: "ab".repeat(32),
            addresses: vec![
                "192.0.2.10:7443".into(),
                "100.64.0.7:7443".into(),
                "test-mac.local:7443".into(),
            ],
            code: "TESTCODE0000000000000000AB".into(),
            expires_at_unix: 1_900_000_000,
            relay_url: String::new(),
            relay_ticket: String::new(),
        };
        assert_eq!(p.encode(), SWIFT_FIXTURE);
        assert_eq!(PairingPayload::decode(SWIFT_FIXTURE).unwrap(), p);
        // With a relay rendezvous (`r`, `k`) and no direct address: what a
        // Mac shows when nothing listens on its network (the Swift preview
        // must decode it too).
        let r = PairingPayload {
            addresses: vec![],
            relay_url: "https://relay.example.com".into(),
            relay_ticket: "64rpE9LUF_h-tQObisfDvw".into(),
            ..p
        };
        assert_eq!(r.encode(), SWIFT_FIXTURE_RELAY);
        assert_eq!(PairingPayload::decode(SWIFT_FIXTURE_RELAY).unwrap(), r);
    }

    /// [`SWIFT_FIXTURE`] with a relay and no direct address.
    pub const SWIFT_FIXTURE_RELAY: &str = "yahui-pair:1:eyJnIjoiZ3dfMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYiLCJuIjoiVGVzdCBNYWMiLCJmIjoiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYmFiYWJhYiIsImEiOltdLCJjIjoiVEVTVENPREUwMDAwMDAwMDAwMDAwMDAwQUIiLCJlIjoxOTAwMDAwMDAwLCJyIjoiaHR0cHM6Ly9yZWxheS5leGFtcGxlLmNvbSIsImsiOiI2NHJwRTlMVUZfaC10UU9iaXNmRHZ3In0";

    #[test]
    fn the_code_carries_nothing_that_outlives_the_pairing() {
        // Only g, n, f, a, c, e, and with a relay its URL and the
        // rendezvous's ticket: no relay credential or id of any kind.
        let keys_of = |p: &PairingPayload| -> Vec<String> {
            let t = p.encode();
            let b = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(t.strip_prefix(PAYLOAD_PREFIX).unwrap())
                .unwrap();
            let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort_unstable();
            k
        };
        let mut with_relay = sample();
        with_relay.relay_url = "https://relay.example.invalid".into();
        with_relay.relay_ticket = "k".repeat(22);
        assert_eq!(
            keys_of(&with_relay),
            ["a", "c", "e", "f", "g", "k", "n", "r"]
        );
        // A code with only the relay is usable; a damaged relay part is not.
        with_relay.addresses.clear();
        assert!(PairingPayload::decode(&with_relay.encode()).is_ok());
        with_relay.relay_ticket = "short".into();
        assert!(PairingPayload::decode(&with_relay.encode()).is_err());
        with_relay.relay_ticket = "k".repeat(22);
        with_relay.relay_url = "ftp://relay.example.invalid".into();
        assert!(PairingPayload::decode(&with_relay.encode()).is_err());
        let json: serde_json::Value = {
            let t = sample().encode();
            let b = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(t.strip_prefix(PAYLOAD_PREFIX).unwrap())
                .unwrap();
            serde_json::from_slice(&b).unwrap()
        };
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["a", "c", "e", "f", "g", "n"]);
        // A code with neither an address nor a relay cannot be used.
        let mut p = sample();
        p.addresses.clear();
        assert!(PairingPayload::decode(&p.encode()).is_err());
        // The relay comes with the claim result, after authentication.
        let r = ClaimResult {
            gateway_id: "g".into(),
            device_id: "d".into(),
            permission: crate::jsonrpc::Permission::Read,
            addresses: vec![],
            hub_name: String::new(),
            relay: Some(RelayInfo {
                url: "https://relay.example.invalid".into(),
                token: "t".repeat(43),
                relay_id: "0".repeat(32),
            }),
        };
        assert!(!format!("{:?}", r.relay).contains("ttt"));
    }

    #[test]
    fn foreign_or_damaged_text_is_refused() {
        assert_eq!(
            PairingPayload::decode("https://example.invalid"),
            Err(PayloadError::NotPairing)
        );
        assert!(matches!(
            PairingPayload::decode("yahui-pair:1:!!!"),
            Err(PayloadError::Damaged(_))
        ));
        let mut p = sample();
        p.cert_sha256 = "short".into();
        assert!(matches!(
            PairingPayload::decode(&p.encode()),
            Err(PayloadError::Damaged(_))
        ));
    }
}
