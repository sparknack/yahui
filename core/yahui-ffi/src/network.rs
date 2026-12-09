//! Network Debug for Swift (docs/02-gateway/02.04): a pull feed of
//! reports, crossing as JSON like conversation items (the report is a deep,
//! read-only tree the app decodes with `Codable`; its shape is
//! `yahui_client::network::ClientNetwork`, documented in
//! protocol/network-debug.md).

use crate::client::{Stop, YahuiClient};
use crate::error::FfiError;
use crate::rt::Rt;
use std::sync::Arc;
use std::time::Duration;
use yahui_client::network::NetworkDebug;
use yahui_client::probe::{NetPing, ProbeError};
use yahui_protocol::MachineId;

/// An open Network Debug feed. Every hub keeps a `network.watch` while it
/// exists; `close()` (or releasing it) unwatches.
#[derive(uniffi::Object)]
pub struct NetworkDebugFeed {
    rt: Arc<Rt>,
    feed: Arc<NetworkDebug>,
    client_stop: Arc<Stop>,
}

impl Drop for NetworkDebugFeed {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.feed.close();
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Opens Network Debug with a report every `interval_ms` (250..=10000).
    pub fn network_debug(&self, interval_ms: u32) -> Arc<NetworkDebugFeed> {
        let every = Duration::from_millis(u64::from(interval_ms.clamp(250, 10_000)));
        Arc::new(NetworkDebugFeed {
            rt: self.rt().clone(),
            feed: Arc::new(self.inner_client().network_debug(every)),
            client_stop: self.stop_latch(),
        })
    }
}

#[uniffi::export]
impl NetworkDebugFeed {
    /// The next report as JSON (at once the first time, then once per
    /// interval); `None` once closed or the client shut down.
    pub async fn next(&self) -> Option<String> {
        let (feed, stop) = (self.feed.clone(), self.client_stop.clone());
        self.rt
            .run(async move {
                tokio::select! {
                    r = feed.next() => r.map(|r| serde_json::to_string(&r).expect("serializes")),
                    _ = stop.wait() => None,
                }
            })
            .await
            .ok()
            .flatten()
    }

    /// Zeroes every counter (this client's, each hub's and its sources');
    /// the next report comes at once. A hub that refuses (read-only device)
    /// is named in the error.
    pub async fn reset(&self) -> Result<(), FfiError> {
        let feed = self.feed.clone();
        self.rt
            .run(async move { feed.reset().await })
            .await?
            .map_err(|message| FfiError::Internal { message })
    }

    /// Stops the feed; a pending `next` returns `None`.
    pub fn close(&self) {
        let _g = self.rt.handle().enter();
        self.feed.close();
    }
}

// ---------------------------------------------------------------------
// The iPhone's network debug capsule (docs/02-gateway/02.04, "Wire bytes
// and probes"): counters and route changes to poll, probes on request.
// Nothing runs unless these are called.

/// A probe's round trip.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetPingResult {
    pub ms: f64,
    /// The hub slot it went through.
    pub slot: u32,
    /// The slot's link route: `tls`, `relay` or `local_socket`.
    pub route: String,
    pub address: String,
}

impl From<NetPing> for NetPingResult {
    fn from(p: NetPing) -> Self {
        NetPingResult {
            ms: p.ms,
            slot: p.slot,
            route: p.route,
            address: p.address,
        }
    }
}

fn probe_error(e: ProbeError) -> FfiError {
    match e {
        ProbeError::Timeout(d) => FfiError::Timeout {
            message: format!("no answer within {d:?}"),
        },
        ProbeError::NotConnected => FfiError::Disconnected {
            message: e.to_string(),
        },
        other => FfiError::Internal {
            message: other.to_string(),
        },
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Every hub slot (paired hubs and machines' own hubs) and machine now,
    /// as JSON (`yahui_client::probe::NetLinks`): route kind and address,
    /// bytes on the wire (this connection since dialled, the slot since the
    /// client started), the last probes' round trips, the machines' routes,
    /// and `last_event`. Reads counters only: no I/O, no task.
    pub fn net_links(&self) -> String {
        serde_json::to_string(&self.inner_client().net_links()).expect("serializes")
    }

    /// The route changes after event `after` (0: every one kept), oldest
    /// first, as a JSON array of `yahui_client::probe::NetEvent`.
    pub fn net_events(&self, after: u64) -> String {
        serde_json::to_string(&self.inner_client().net_events(after)).expect("serializes")
    }

    /// `hub.ping` on hub slot `slot` (app ↔ hub).
    pub async fn ping_hub(&self, slot: u32) -> Result<NetPingResult, FfiError> {
        let c = self.inner_client().clone();
        self.rt()
            .run(async move { c.ping_hub(slot as usize).await })
            .await?
            .map(Into::into)
            .map_err(probe_error)
    }

    /// `source.ping` to a machine over its selected route (app ↔ machine;
    /// replaces the `command.get` probe). Counted as `debug` traffic.
    pub async fn ping_machine(&self, machine_id: String) -> Result<NetPingResult, FfiError> {
        let c = self.inner_client().clone();
        let m = MachineId::from(machine_id.as_str());
        self.rt()
            .run(async move { c.ping_machine(&m).await })
            .await?
            .map(Into::into)
            .map_err(|e| match e {
                ProbeError::NotConnected => FfiError::NoRoute { machine_id },
                other => probe_error(other),
            })
    }

    /// On a relay route: the device ↔ relay leg (one WebSocket ping the
    /// relay answers). An error on a route that is not relayed.
    pub async fn ping_relay(&self, slot: u32) -> Result<NetPingResult, FfiError> {
        let c = self.inner_client().clone();
        self.rt()
            .run(async move { c.ping_relay(slot as usize).await })
            .await?
            .map(Into::into)
            .map_err(probe_error)
    }
}
