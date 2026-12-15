//! The iPhone's network debug capsule (docs/02-gateway/02.04, "Wire bytes
//! and probes"): what each hub slot carries on the wire, its route, and
//! round trips measured with proper requests when the app asks.
//!
//! - [`Client::net_links`]: every hub slot (a paired hub, or a machine's own
//!   hub its manager offers) with its route kind and address, its bytes on
//!   the wire (`wire`: this connection since it was dialled; `wire_total`:
//!   since the client started, every connection and dial attempt), and the
//!   last probes; every machine with its selected route. Reading it costs
//!   nothing (counters kept anyway; no I/O).
//! - [`Client::net_events`]: route changes of hub links (connected again,
//!   another address or route) and machines (another route, found again),
//!   with how long they were unreachable in between.
//! - Probes, only when called: [`Client::ping_hub`] (`hub.ping`, answered by
//!   the hub), [`Client::ping_machine`] (`source.ping` routed by
//!   `machine_id`, answered by the machine's source; an older source answers
//!   "method not found", which is its answer all the same), and
//!   [`Client::ping_relay`] (on a relay route: the WebSocket `ping` the
//!   relay answers `pong`, the device ↔ relay leg). A relay route's
//!   heartbeat round trip (every 30 s anyway) is kept without a probe.
//!
//! Nothing here runs a timer or a task.

use crate::client::Client;
use crate::conn::CallError;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use yahui_protocol::MachineId;

/// How long a probe waits for its answer.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Route changes kept (the oldest are dropped).
pub const EVENTS_KEPT: usize = 64;

pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Bytes read (`rx`) and written (`tx`) on the wire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireBytes {
    pub rx: u64,
    pub tx: u64,
}

/// One round trip and when it was measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rtt {
    pub ms: f64,
    pub at_unix_ms: u64,
}

impl Rtt {
    pub fn now(d: Duration) -> Rtt {
        Rtt {
            ms: d.as_secs_f64() * 1000.0,
            at_unix_ms: unix_ms(),
        }
    }
}

/// The last round trips through one hub slot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rtts {
    /// `hub.ping` (app ↔ hub).
    #[serde(default)]
    pub hub: Option<Rtt>,
    /// `source.ping` of a machine routed through this hub (app ↔ machine).
    #[serde(default)]
    pub machine: Option<Rtt>,
    /// A relay route's probe (app ↔ relay).
    #[serde(default)]
    pub relay: Option<Rtt>,
    /// A relay route's last heartbeat round trip (app ↔ relay, no probe).
    #[serde(default)]
    pub relay_heartbeat: Option<Rtt>,
}

/// A route: of a hub link (`kind` `tls`, `relay`, `tailnet` or
/// `local_socket`) or of a machine (`direct`, `via_hub`, `relay_direct`, `relay_via_hub`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetRoute {
    pub kind: String,
    #[serde(default)]
    pub address: Option<String>,
    /// The hub slot it goes through.
    #[serde(default)]
    pub hub: Option<u32>,
}

/// One hub slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetSlot {
    pub index: u32,
    pub gateway_id: String,
    /// A machine's own hub its manager (the Mac) offers, not a hub paired
    /// directly.
    pub machine_hub: bool,
    pub connected: bool,
    /// `tls`, `relay`, `tailnet` or `local_socket` (while connected).
    #[serde(default)]
    pub route: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub connected_for_ms: Option<u64>,
    /// How long it has been away (none while connected).
    #[serde(default)]
    pub down_for_ms: Option<u64>,
    /// The current connection's bytes on the wire since it was dialled:
    /// TLS records (or the local socket's bytes); on a relay route the
    /// relayed stream's bytes (the inner TLS records, without the
    /// WebSocket framing).
    pub wire: WireBytes,
    /// The slot's bytes on the wire since the client started (every
    /// connection and dial attempt).
    pub wire_total: WireBytes,
    pub rtt: Rtts,
}

/// One machine and its selected route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetMachine {
    pub machine_id: String,
    /// The machine's name ([`crate::client::MachineView::name`]).
    pub label: String,
    pub reachable: bool,
    #[serde(default)]
    pub route: Option<NetRoute>,
    /// Reached through another hub (the Mac's).
    pub via_hub: bool,
    #[serde(default)]
    pub unreachable_for_ms: Option<u64>,
    /// The last `source.ping`.
    #[serde(default)]
    pub rtt: Option<Rtt>,
}

/// Everything at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetLinks {
    pub taken_at_unix_ms: u64,
    pub slots: Vec<NetSlot>,
    pub machines: Vec<NetMachine>,
    /// The newest event's `seq` (0: none yet): pass it to
    /// [`Client::net_events`] to get only what comes after.
    pub last_event: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetEventKind {
    /// A hub slot connected (again): `from` is its previous connection.
    Link,
    /// A machine's selected route changed, or it was found again.
    Machine,
}

/// A route change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetEvent {
    pub seq: u64,
    pub at_unix_ms: u64,
    pub kind: NetEventKind,
    #[serde(default)]
    pub slot: Option<u32>,
    #[serde(default)]
    pub machine_id: Option<String>,
    #[serde(default)]
    pub from: Option<NetRoute>,
    #[serde(default)]
    pub to: Option<NetRoute>,
    /// How long there was no connection (route) before this one.
    #[serde(default)]
    pub unreachable_ms: Option<u64>,
}

/// Which round trip a probe measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    Hub,
    Machine,
    Relay,
}

/// A probe's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetPing {
    pub ms: f64,
    /// The hub slot it went through.
    pub slot: u32,
    /// The slot's link route (`tls`, `relay`, `local_socket`).
    pub route: String,
    pub address: String,
}

/// Why a probe has no round trip.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError {
    #[error("not connected")]
    NotConnected,
    #[error("not a relay route")]
    NotRelayed,
    #[error("no answer within {0:?}")]
    Timeout(Duration),
    #[error("{0}")]
    Failed(String),
}

impl Client {
    /// `hub.ping` on hub slot `slot` (app ↔ hub).
    pub async fn ping_hub(&self, slot: usize) -> Result<NetPing, ProbeError> {
        let conn = self.slot_conn(slot).ok_or(ProbeError::NotConnected)?;
        let t = std::time::Instant::now();
        match conn
            .request_within(yahui_protocol::pairing::HUB_PING, json!({}), PROBE_TIMEOUT)
            .await
        {
            Ok(_) => {}
            Err(CallError::Timeout(d)) => return Err(ProbeError::Timeout(d)),
            Err(e) => return Err(ProbeError::Failed(e.to_string())),
        }
        let rtt = t.elapsed();
        self.net_record(slot, Probe::Hub, None, rtt);
        Ok(ping(rtt, slot, &conn))
    }

    /// `source.ping` to `machine` over its selected route (app ↔ machine:
    /// the hub routes it by `machine_id`, on a machine's own hub too).
    pub async fn ping_machine(&self, machine: &MachineId) -> Result<NetPing, ProbeError> {
        let (slot, conn) = self.machine_slot(machine).ok_or(ProbeError::NotConnected)?;
        let t = std::time::Instant::now();
        let r = conn
            .request_within(
                yahui_protocol::methods::SOURCE_PING,
                json!({"machine_id": machine}),
                PROBE_TIMEOUT,
            )
            .await;
        let rtt = t.elapsed();
        match r {
            Ok(_) => {}
            // A source before `source.ping`: its refusal is its answer.
            Err(CallError::Rpc(e)) if e.code == yahui_protocol::jsonrpc::METHOD_NOT_FOUND => {}
            Err(CallError::Timeout(d)) => return Err(ProbeError::Timeout(d)),
            Err(e) => return Err(ProbeError::Failed(e.to_string())),
        }
        self.net_record(slot, Probe::Machine, Some(machine), rtt);
        Ok(ping(rtt, slot, &conn))
    }

    /// On a relay route: one WebSocket `ping` to the relay (app ↔ relay).
    pub async fn ping_relay(&self, slot: usize) -> Result<NetPing, ProbeError> {
        let conn = self.slot_conn(slot).ok_or(ProbeError::NotConnected)?;
        let leg = conn.relay_leg().ok_or(ProbeError::NotRelayed)?;
        let rtt = leg
            .ping(PROBE_TIMEOUT)
            .await
            .ok_or(ProbeError::Timeout(PROBE_TIMEOUT))?;
        self.net_record(slot, Probe::Relay, None, rtt);
        Ok(ping(rtt, slot, &conn))
    }
}

fn ping(rtt: Duration, slot: usize, conn: &crate::conn::Connection) -> NetPing {
    NetPing {
        ms: rtt.as_secs_f64() * 1000.0,
        slot: slot as u32,
        route: conn.route().to_owned(),
        address: conn.address().to_owned(),
    }
}
