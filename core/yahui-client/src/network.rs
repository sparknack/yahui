//! Network Debug in the client library (docs/02-gateway/02.04).
//!
//! Every hub connection counts its frames on a meter the client keeps per
//! hub across reconnects (the client's viewpoint of the app ↔ hub link,
//! with request round trips). [`NetworkDebug`] adds each hub's own view:
//! while it is open it holds a `network.watch` on every connected hub
//! (watching again after a reconnect) and keeps the latest `network.update`.
//! [`NetworkDebug::next`] paces itself to the interval and returns one
//! [`ClientNetwork`] report. Closing (or dropping) it unwatches; with no
//! `NetworkDebug` open nothing is polled anywhere.

use crate::client::Client;
use crate::conn::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Notify};
use yahui_protocol::network::{
    coverage, Coverage, HubNetwork, LinkTraffic, NetworkUpdate, NetworkWatchResult, NETWORK_RESET,
    NETWORK_SNAPSHOT, NETWORK_UNWATCH, NETWORK_WATCH,
};

/// How long a `network.watch` or `network.reset` may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// One report: every hub of the client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientNetwork {
    pub taken_at_unix_ms: u64,
    pub coverage: Coverage,
    pub hubs: Vec<ClientHub>,
}

/// One hub: the client's own counters of its link, and the hub's report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientHub {
    pub index: u32,
    pub gateway_id: String,
    /// The link's route word: `local_socket`, `tls`, `relay` or `tailnet`
    /// (while disconnected, what its first address names).
    pub route: String,
    pub connected: bool,
    #[serde(default)]
    pub last_error: Option<String>,
    /// The app ↔ hub link as this client sees it (round trips), since the
    /// client started or the last reset, across reconnects.
    pub traffic: LinkTraffic,
    /// The hub's latest report (kept while the hub is away; see `hub_age_ms`).
    #[serde(default)]
    pub hub: Option<HubNetwork>,
    /// How old `hub` is.
    #[serde(default)]
    pub hub_age_ms: Option<u64>,
    #[serde(default)]
    pub hub_error: Option<String>,
}

#[derive(Default)]
struct HubWatch {
    conn: Option<Weak<Connection>>,
    /// The connection's `network.update` channel (only unseen values count).
    updates: Option<watch::Receiver<Option<Value>>>,
    watch_id: Option<String>,
    latest: Option<HubNetwork>,
    latest_at: Option<Instant>,
    error: Option<String>,
}

/// An open Network Debug session of a client. See the module docs.
pub struct NetworkDebug {
    client: Client,
    every: Duration,
    hubs: Mutex<Vec<HubWatch>>,
    first: AtomicBool,
    closed: AtomicBool,
    wake: Notify,
}

impl Client {
    /// Opens Network Debug with updates every `every` (the hubs clamp it to
    /// 250 ms ..= 10 s).
    pub fn network_debug(&self, every: Duration) -> NetworkDebug {
        NetworkDebug {
            client: self.clone(),
            every,
            hubs: Mutex::new(Vec::new()),
            first: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            wake: Notify::new(),
        }
    }
}

fn same(a: &Option<Weak<Connection>>, b: &Arc<Connection>) -> bool {
    a.as_ref()
        .and_then(Weak::upgrade)
        .is_some_and(|a| Arc::ptr_eq(&a, b))
}

impl NetworkDebug {
    /// The next report: at once the first time, then once per interval.
    /// `None` once closed.
    pub async fn next(&self) -> Option<ClientNetwork> {
        if self.closed.load(Ordering::SeqCst) {
            return None;
        }
        if !self.first.swap(false, Ordering::SeqCst) {
            tokio::select! {
                _ = tokio::time::sleep(self.every) => {}
                _ = self.wake.notified() => {}
            }
            if self.closed.load(Ordering::SeqCst) {
                return None;
            }
        }
        self.sync().await;
        Some(self.report())
    }

    /// Watches every connected hub (again after a reconnect) and takes the
    /// latest update of each.
    async fn sync(&self) {
        let n = self.client.hub_count();
        {
            let mut hs = self.hubs.lock().unwrap();
            hs.resize_with(n, HubWatch::default);
        }
        for i in 0..n {
            let Some((_, _, conn, _)) = self.client.hub_net(i) else {
                continue;
            };
            let Some(conn) = conn.filter(|c| !c.is_closed()) else {
                let mut hs = self.hubs.lock().unwrap();
                hs[i].conn = None;
                hs[i].watch_id = None;
                continue;
            };
            let watching = {
                let hs = self.hubs.lock().unwrap();
                same(&hs[i].conn, &conn) && hs[i].watch_id.is_some()
            };
            if watching {
                let mut hs = self.hubs.lock().unwrap();
                let update = match hs[i].updates.as_mut() {
                    Some(rx) if rx.has_changed().unwrap_or(false) => rx.borrow_and_update().clone(),
                    _ => None,
                };
                let Some(u) = update.and_then(|v| serde_json::from_value::<NetworkUpdate>(v).ok())
                else {
                    continue;
                };
                if hs[i].watch_id.as_deref() == Some(u.watch_id.as_str()) {
                    hs[i].latest = Some(u.snapshot);
                    hs[i].latest_at = Some(Instant::now());
                    hs[i].error = None;
                }
                continue;
            }
            let params = json!({"interval_ms": self.every.as_millis() as u64});
            let mut rx = conn.network_updates();
            rx.borrow_and_update();
            let r = tokio::time::timeout(CALL_TIMEOUT, conn.request(NETWORK_WATCH, params)).await;
            let mut hs = self.hubs.lock().unwrap();
            hs[i].conn = Some(Arc::downgrade(&conn));
            hs[i].updates = Some(rx);
            match r {
                Ok(Ok(v)) => match serde_json::from_value::<NetworkWatchResult>(v) {
                    Ok(w) => {
                        hs[i].watch_id = Some(w.watch_id);
                        hs[i].latest = Some(w.snapshot);
                        hs[i].latest_at = Some(Instant::now());
                        hs[i].error = None;
                    }
                    Err(e) => hs[i].error = Some(format!("unreadable network.watch result: {e}")),
                },
                Ok(Err(e)) => hs[i].error = Some(e.to_string()),
                Err(_) => hs[i].error = Some("network.watch timed out".into()),
            }
        }
    }

    fn report(&self) -> ClientNetwork {
        let hs = self.hubs.lock().unwrap();
        let hubs = (0..self.client.hub_count())
            .filter_map(|i| {
                let (gateway_id, meter, conn, last_error) = self.client.hub_net(i)?;
                let w = hs.get(i);
                let connected = conn.as_ref().is_some_and(|c| !c.is_closed());
                Some(ClientHub {
                    index: i as u32,
                    gateway_id,
                    route: conn
                        .as_ref()
                        .map(|c| c.route())
                        .unwrap_or_else(|| self.client.hub_route(i))
                        .to_owned(),
                    connected,
                    last_error,
                    traffic: meter.snapshot(),
                    hub: w.and_then(|w| w.latest.clone()),
                    hub_age_ms: w
                        .and_then(|w| w.latest_at)
                        .map(|t| t.elapsed().as_millis() as u64),
                    hub_error: w.and_then(|w| w.error.clone()),
                })
            })
            .collect();
        ClientNetwork {
            taken_at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            coverage: coverage(),
            hubs,
        }
    }

    /// Zeroes every counter: this client's, and on each connected hub the
    /// hub's and its sources' (needs control permission there). The hub's
    /// part of the next report is read after the reset (an update taken
    /// before it is not shown).
    pub async fn reset(&self) -> Result<(), String> {
        let mut errors = Vec::new();
        for i in 0..self.client.hub_count() {
            let Some((gw, meter, conn, _)) = self.client.hub_net(i) else {
                continue;
            };
            meter.reset();
            let Some(c) = conn.filter(|c| !c.is_closed()) else {
                continue;
            };
            match tokio::time::timeout(CALL_TIMEOUT, c.request(NETWORK_RESET, json!({}))).await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    errors.push(format!("{gw}: {e}"));
                    continue;
                }
                Err(_) => {
                    errors.push(format!("{gw}: network.reset timed out"));
                    continue;
                }
            }
            let fresh =
                tokio::time::timeout(CALL_TIMEOUT, c.request(NETWORK_SNAPSHOT, json!({}))).await;
            let mut hs = self.hubs.lock().unwrap();
            if let Some(w) = hs.get_mut(i) {
                if let Some(rx) = w.updates.as_mut() {
                    rx.borrow_and_update();
                }
                w.latest = None;
                if let Ok(Ok(v)) = fresh {
                    w.latest = serde_json::from_value(v).ok();
                    w.latest_at = Some(Instant::now());
                }
            }
        }
        // The next report comes at once.
        self.wake.notify_one();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// Stops: unwatches every hub; a pending [`NetworkDebug::next`] returns `None`.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.wake.notify_one();
        let watches: Vec<(Arc<Connection>, String)> = self
            .hubs
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(|w| Some((w.conn.take()?.upgrade()?, w.watch_id.take()?)))
            .collect();
        if watches.is_empty() {
            return;
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                for (c, wid) in watches {
                    let _ = tokio::time::timeout(
                        CALL_TIMEOUT,
                        c.request(NETWORK_UNWATCH, json!({"watch_id": wid})),
                    )
                    .await;
                }
            });
        }
    }
}

impl Drop for NetworkDebug {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The synthetic report of protocol/network-debug.md (also the app's
    /// test fixture) is exactly what this crate produces: same fields, same
    /// encoding, the current coverage text.
    #[test]
    fn the_documented_example_is_a_client_report() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../protocol/network-debug-example.json"
        );
        let text = std::fs::read_to_string(path).unwrap();
        let r: ClientNetwork = serde_json::from_str(&text).unwrap();
        assert_eq!(r.coverage, coverage());
        let again = serde_json::to_value(&r).unwrap();
        let orig: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(again, orig);
    }
}
