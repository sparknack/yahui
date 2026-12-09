//! Network Debug on the hub (docs/02-gateway/02.04, protocol/network-debug.md).
//!
//! The hub answers `network.snapshot`, `network.watch`, `network.unwatch`
//! and `network.reset` itself. A snapshot holds the hub's own meters (one
//! per client connection, one per machine link, the latter kept across
//! reconnects) and each online source's own counters, which the hub asks
//! for with `network.snapshot` on the link. Every frame of these methods,
//! on every link, is `debug` traffic, so a viewer can leave Network Debug's
//! own cost out of every figure.
//!
//! A watch pushes `network.update` every `interval_ms` until it is
//! unwatched or its connection ends; nothing is polled while no window is
//! open. Reading is open to every authenticated device; `network.reset`
//! needs control permission (it zeroes what every viewer sees).

use crate::client::ClientShared;
use crate::hub::Hub;
use crate::link::biz_error;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use yahui_protocol::jsonrpc::{Permission, RpcError, INVALID_PARAMS};
use yahui_protocol::network::{
    coverage, watch_interval, HubClient, HubNetwork, HubSource, NetworkUpdate, NetworkWatchParams,
    NetworkWatchResult, ProcessInfo, Purpose, SourceNetwork, NETWORK_RESET, NETWORK_SNAPSHOT,
    NETWORK_UNWATCH, NETWORK_UPDATE, NETWORK_WATCH,
};
use yahui_protocol::{ApiErrorCode, Retry};

/// How long the hub waits for a source's own snapshot.
const SOURCE_TIMEOUT: Duration = Duration::from_secs(2);

/// The hub process's identity for Network Debug.
pub struct HubNet {
    process_id: String,
    started: Instant,
}

impl HubNet {
    pub fn new() -> HubNet {
        HubNet {
            process_id: format!("p{}", crate::store::hex(&crate::store::random_bytes(8))),
            started: Instant::now(),
        }
    }
}

impl Default for HubNet {
    fn default() -> Self {
        HubNet::new()
    }
}

/// Handles one `network.*` request of a client connection.
pub fn handle(hub: &Arc<Hub>, c: &Arc<ClientShared>, method: &str, v: Value) {
    let id = v["id"].clone();
    let params = v.get("params").cloned().unwrap_or(json!({}));
    let (hub, c) = (hub.clone(), c.clone());
    match method {
        NETWORK_SNAPSHOT => {
            tokio::spawn(async move {
                let s = snapshot(&hub, &c).await;
                c.respond(&id, Ok(to_value(&s)), Purpose::Debug);
            });
        }
        NETWORK_WATCH => {
            let p: NetworkWatchParams = match serde_json::from_value(params) {
                Ok(p) => p,
                Err(e) => return c.respond(&id, Err(invalid(e)), Purpose::Debug),
            };
            let every = watch_interval(&p);
            let wid = format!("n{}", c.new_watch_id());
            let task = {
                let (hub, c, wid) = (hub.clone(), Arc::downgrade(&c), wid.clone());
                tokio::spawn(async move {
                    let Some(conn) = c.upgrade() else { return };
                    let first = snapshot(&hub, &conn).await;
                    let r = NetworkWatchResult {
                        watch_id: wid.clone(),
                        snapshot: first,
                    };
                    conn.respond(&id, Ok(to_value(&r)), Purpose::Debug);
                    drop(conn);
                    let mut tick =
                        tokio::time::interval_at(tokio::time::Instant::now() + every, every);
                    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    loop {
                        tick.tick().await;
                        let Some(conn) = c.upgrade() else { return };
                        if conn.is_killed() || !conn.net_watches.lock().unwrap().contains_key(&wid)
                        {
                            return;
                        }
                        let s = snapshot(&hub, &conn).await;
                        let n = json!({"jsonrpc": "2.0", "method": NETWORK_UPDATE,
                                       "params": NetworkUpdate { watch_id: wid.clone(), snapshot: s }});
                        conn.push_value(&n, Purpose::Debug);
                    }
                })
            };
            c.net_watches
                .lock()
                .unwrap()
                .insert(wid, task.abort_handle());
        }
        NETWORK_UNWATCH => {
            let wid = params.get("watch_id").and_then(Value::as_str).unwrap_or("");
            let closed = match c.net_watches.lock().unwrap().remove(wid) {
                Some(t) => {
                    t.abort();
                    true
                }
                None => false,
            };
            c.respond(&id, Ok(json!({"closed": closed})), Purpose::Debug);
        }
        NETWORK_RESET => {
            if c.permission != Permission::Control {
                let e = biz_error(
                    ApiErrorCode::Forbidden,
                    "this device has read permission only",
                    Retry::Never,
                );
                return c.respond(&id, Err(e), Purpose::Debug);
            }
            tokio::spawn(async move {
                reset(&hub).await;
                c.respond(&id, Ok(json!({"reset": true})), Purpose::Debug);
            });
        }
        m => c.respond(&id, Err(RpcError::method_not_found(m)), Purpose::Debug),
    }
}

fn invalid(e: impl std::fmt::Display) -> RpcError {
    RpcError {
        code: INVALID_PARAMS,
        message: format!("invalid params: {e}"),
        data: None,
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("serializes")
}

/// Zeroes the hub's meters and asks every online source to zero its own.
pub async fn reset(hub: &Arc<Hub>) {
    for c in hub.net_clients() {
        c.meter.reset();
    }
    let mut set = JoinSet::new();
    for l in hub.net_links() {
        l.meter.reset();
        if let Some(conn) = l.conn {
            set.spawn(async move {
                conn.hub_request(NETWORK_RESET, json!({}), SOURCE_TIMEOUT)
                    .await
            });
        }
    }
    while set.join_next().await.is_some() {}
}

/// The hub's aggregate as `requester` sees it.
pub async fn snapshot(hub: &Arc<Hub>, requester: &Arc<ClientShared>) -> HubNetwork {
    let clients = hub
        .net_clients()
        .iter()
        .map(|c| HubClient {
            id: format!("conn-{}", c.conn_no),
            device_id: c.device_id.clone(),
            route: c.route.to_owned(),
            requester: Arc::ptr_eq(c, requester),
            connected_ms: c.opened.elapsed().as_millis() as u64,
            traffic: c.meter.snapshot(),
        })
        .collect();
    let links = hub.net_links();
    // The sources answer in parallel; one that does not answer in time is
    // reported with its error.
    let mut set = JoinSet::new();
    for (i, l) in links.iter().enumerate() {
        if let Some(conn) = l.conn.clone().filter(|c| !c.is_closed()) {
            set.spawn(async move {
                let r = conn
                    .hub_request(NETWORK_SNAPSHOT, json!({}), SOURCE_TIMEOUT)
                    .await;
                (i, r, conn.source_conn_id.clone())
            });
        }
    }
    let mut answers: Vec<Option<(Result<Value, String>, Option<String>)>> = vec![None; links.len()];
    while let Some(Ok((i, r, own))) = set.join_next().await {
        answers[i] = Some((r, own));
    }
    let sources = links
        .into_iter()
        .zip(answers)
        .map(|(l, a)| {
            let (source, source_error) = match a {
                None => (None, None),
                Some((Err(e), _)) => (None, Some(e)),
                Some((Ok(v), own)) => match serde_json::from_value::<SourceNetwork>(v) {
                    Ok(mut s) => {
                        for c in &mut s.connections {
                            c.this_link = own.as_deref() == Some(c.id.as_str());
                        }
                        (Some(s), None)
                    }
                    Err(e) => (None, Some(format!("unreadable source snapshot: {e}"))),
                },
            };
            HubSource {
                key: l.key,
                label: l.label,
                machine_id: l.machine_id.map(|m| m.as_str().to_owned()),
                transport: l.transport,
                connection: l.state.as_str().to_owned(),
                last_error: l.last_error,
                traffic: l.meter.snapshot(),
                source,
                source_error,
            }
        })
        .collect();
    HubNetwork {
        process: ProcessInfo {
            role: "hub".into(),
            process_id: hub.net.process_id.clone(),
            uptime_ms: hub.net.started.elapsed().as_millis() as u64,
        },
        coverage: coverage(),
        clients,
        sources,
    }
}
