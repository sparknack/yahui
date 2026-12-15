//! A link from the hub to one machine's source (arch §5.5, §9.1; 02.01).
//!
//! The hub spawns the machine's bridge command and speaks `yahui-protocol`
//! framing on its stdio. It says `session.hello` as a hub, learns the
//! source's `machine_id` (the global identity), the negotiated versions and
//! the source's gateway version, and then multiplexes every client over this
//! one connection:
//!
//! - **Request ids.** A forwarded request gets a link-local id `h<n>`; the
//!   pending table maps it back to the client connection and the client's
//!   own id. Responses are relayed with the client's id restored.
//! - **Watches.** Source watch ids are only unique on this link, and a client
//!   connection sees watches of many machines, so the hub gives every watch a
//!   client-connection-scoped id and rewrites `watch_id` in the
//!   `catalog.watch` result, in `watch.event` and in `watch.close` (the only
//!   field it touches). The route table maps source watch id → owning client.
//! - **Commands.** `command.updated` goes to every client connection that
//!   submitted that command id through this link and has not yet seen a
//!   terminal state (the source sends it only to the link that submitted).
//! - **Terminal views.** A successful `terminal.view.open` records the
//!   `view_id` (not rewritten) with its client connection; the view's
//!   `terminal.view.event` notifications go, byte for byte, through that view's
//!   queue ([`crate::terminal`]). A `closed: true` event ends the record.
//! - **Forwarded connections.** `forward.connect` names a stream id of the
//!   client connection; the hub records it with a link-local id of its own
//!   (written into the request) before forwarding, so the stream's binary
//!   frames route both ways from the start, each with its id replaced. The
//!   hub checks every stream's window in both directions: no hop buffers
//!   more than [`yahui_protocol::forward::WINDOW`] per stream and
//!   direction, and a peer that sends more is reset (`flow_control`).
//! - **Link loss.** Every pending request fails with a retryable business
//!   error (`terminal.view.send`: `outcome_unknown`, never retried), every
//!   routed watch gets `watch.closed {resync_required}` with the next seq and
//!   every routed view a final `error {code: runtime_offline}` with
//!   `closed: true`, every forwarded connection a `RESET runtime_offline`.
//!   Nothing is replayed.

use crate::budget::{Budget, Held};
use crate::client::{ClientShared, ClientStream, ClientWatch};
use crate::io::{read_frame, write_frame};
use crate::terminal::{ClientView, Pushed, TermLimits, ViewQueue};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::io::AsyncBufReadExt;
use tokio::sync::{mpsc, oneshot, watch, Notify};
use tracing::{debug, info, warn};
use yahui_protocol::forward::{reset_frame, set_stream_id, FrameKind, WINDOW};
use yahui_protocol::frame::HEADER_LEN;
use yahui_protocol::jsonrpc::RpcError;
use yahui_protocol::methods::{
    COMMAND_UPDATED, SESSION_HELLO, TERMINAL_VIEW_CLOSE, TERMINAL_VIEW_EVENT, WATCH_CLOSE,
    WATCH_EVENT,
};
use yahui_protocol::network::{Direction, Meter, Purpose};
use yahui_protocol::version::{ProtocolRanges, ProtocolVersions, SourceHelloResult};
use yahui_protocol::{ApiError, ApiErrorCode, MachineId, Retry};

/// What the hub must do with the response to a forwarded request.
#[derive(Debug, Clone)]
pub enum PendingKind {
    /// Relay as is.
    Plain,
    /// Register the new watch and rewrite its id.
    CatalogWatch,
    /// A command submission; remembers the id for `command.updated`.
    CommandSubmit { command_id: String },
    /// The hub's own request (cleanup `watch.close`); the response is dropped.
    Internal,
    /// A `terminal.view.open` holding one of the client's view slots.
    ViewOpen { limits: TermLimits },
    /// A `terminal.view.send`: lost on link loss means `outcome_unknown`.
    ViewSend,
    /// The hub's own request whose answer it awaits (Network Debug polls).
    Hub(Arc<Mutex<Option<oneshot::Sender<Result<Value, String>>>>>),
    /// A `forward.connect` whose stream is routed as `link_stream` already.
    ForwardConnect { link_stream: u64 },
}

struct Pending {
    client: Weak<ClientShared>,
    client_req_id: Value,
    kind: PendingKind,
    /// Network Debug: what the request is for and when it was written.
    purpose: Purpose,
    sent: Instant,
}

struct WatchRoute {
    client: Weak<ClientShared>,
    client_watch_id: String,
    cache_epoch: String,
    last_seq: u64,
    purpose: Purpose,
}

struct ViewRoute {
    client: Weak<ClientShared>,
    queue: Arc<ViewQueue>,
}

/// A forward stream frame on its way to the source, with the bytes charged
/// for it ([`crate::budget`]).
type StreamOut = (Vec<u8>, Option<Held>);

/// A forwarded connection routed through this link (by the link's id).
struct StreamRoute {
    client: Weak<ClientShared>,
    client_stream: u64,
    /// `DATA` client → source not yet acknowledged by the source.
    up: u64,
    /// `DATA` source → client not yet acknowledged by the client.
    down: u64,
    eof_up: bool,
    eof_down: bool,
}

#[derive(Default)]
struct Inner {
    closed: bool,
    pending: HashMap<String, Pending>,
    watches: HashMap<String, WatchRoute>,
    commands: HashMap<String, Vec<Weak<ClientShared>>>,
    views: HashMap<String, ViewRoute>,
    streams: HashMap<u64, StreamRoute>,
}

/// One live connection to a source.
pub struct LinkConn {
    pub key: String,
    pub machine_id: MachineId,
    /// Hub ↔ source negotiated versions (what this link speaks).
    pub versions: ProtocolVersions,
    /// What the source supports, when it says so (for "who is too old").
    pub source_ranges: Option<ProtocolRanges>,
    /// The source's id of this connection (its hello's `connection.id`).
    pub source_conn_id: Option<String>,
    /// The version line of the gateway the source runs in, when its hello
    /// says one (listed as `Machine.gateway_version`).
    pub gateway_version: Option<String>,
    /// Network Debug: the hub's side of the link (shared across reconnects).
    pub meter: Arc<Meter>,
    tx: mpsc::Sender<(Vec<u8>, Purpose)>,
    /// Forward stream frames to the source (bounded by the windows the hub
    /// checks), written after the JSON queue.
    stream_tx: mpsc::UnboundedSender<StreamOut>,
    next_id: AtomicU64,
    next_stream: AtomicU64,
    inner: Mutex<Inner>,
}

fn terminal_state(state: Option<&str>) -> bool {
    matches!(state, Some("submitted" | "failed" | "outcome_unknown"))
}

pub fn biz_error(code: ApiErrorCode, msg: impl Into<String>, retry: Retry) -> RpcError {
    RpcError::business(&ApiError::new(code, msg, retry))
}

fn response_bytes(id: &Value, outcome: Result<Value, RpcError>) -> Vec<u8> {
    serde_json::to_vec(&response_value(id, outcome)).expect("serializes")
}

/// A response for `id` (the client's own id) as JSON.
pub fn response_value(id: &Value, outcome: Result<Value, RpcError>) -> Value {
    match outcome {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    }
}

/// Encodes a response for `id` (the client's own id).
pub fn response(id: &Value, outcome: Result<Value, RpcError>) -> Vec<u8> {
    response_bytes(id, outcome)
}

pub fn watch_closed_event(watch_id: &str, cache_epoch: &str, seq: u64, reason: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "method": WATCH_EVENT,
        "params": {
            "watch_id": watch_id,
            "cache_epoch": cache_epoch,
            "seq": seq.to_string(),
            "type": "watch.closed",
            "data": {"reason": reason},
        }
    }))
    .expect("serializes")
}

impl LinkConn {
    pub(crate) fn new(
        key: String,
        machine_id: MachineId,
        versions: ProtocolVersions,
        source_ranges: Option<ProtocolRanges>,
        tx: mpsc::Sender<(Vec<u8>, Purpose)>,
        stream_tx: mpsc::UnboundedSender<StreamOut>,
        meter: Arc<Meter>,
    ) -> LinkConn {
        LinkConn {
            key,
            machine_id,
            versions,
            source_ranges,
            source_conn_id: None,
            gateway_version: None,
            meter,
            tx,
            stream_tx,
            next_id: AtomicU64::new(1),
            next_stream: AtomicU64::new(1),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Forwards a client's request that opens a stream (`forward.connect`,
    /// `attachment.write`, `files.stream`) for its stream `client_stream`
    /// (not in use on that client: checked by the caller). The stream is
    /// routed before the request leaves, under a link id of the hub's. The
    /// request is metered by its own method; the stream's frames always
    /// count as `forward`.
    pub fn forward_connect(
        &self,
        client: &Arc<ClientShared>,
        client_stream: u64,
        mut req: Value,
        weak_self: Weak<LinkConn>,
    ) -> Result<(), RpcError> {
        let link_stream = self.next_stream.fetch_add(1, Ordering::Relaxed);
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.closed {
                return Err(biz_error(
                    ApiErrorCode::RuntimeOffline,
                    format!("the link to machine {} is down", self.machine_id),
                    Retry::Safe,
                ));
            }
            inner.streams.insert(
                link_stream,
                StreamRoute {
                    client: Arc::downgrade(client),
                    client_stream,
                    up: 0,
                    down: 0,
                    eof_up: false,
                    eof_down: false,
                },
            );
        }
        client.streams.lock().unwrap().insert(
            client_stream,
            ClientStream {
                link: weak_self,
                link_stream,
            },
        );
        req["params"]["stream_id"] = json!(link_stream);
        let purpose = Purpose::of_method(req["method"].as_str().unwrap_or(""), &req["params"]);
        let r = self.forward(
            client,
            req,
            PendingKind::ForwardConnect { link_stream },
            purpose,
        );
        if r.is_err() {
            self.inner.lock().unwrap().streams.remove(&link_stream);
            client.streams.lock().unwrap().remove(&client_stream);
        }
        r
    }

    /// A stream frame from the client for the link's stream `link_stream`;
    /// its `DATA` is charged to `budget` (the client's) until written.
    pub fn stream_from_client(&self, link_stream: u64, mut frame: Vec<u8>, budget: &Arc<Budget>) {
        let Some(f) = yahui_protocol::forward::decode(&frame) else {
            return;
        };
        let (kind, len, ack) = (f.kind, f.body.len() as u64, f.ack());
        let mut inner = self.inner.lock().unwrap();
        let Some(r) = inner.streams.get_mut(&link_stream) else {
            return;
        };
        let mut gone = false;
        match kind {
            FrameKind::Data => {
                if r.eof_up {
                    return;
                }
                r.up += len;
                if r.up > u64::from(WINDOW) {
                    let r = inner.streams.remove(&link_stream).expect("present");
                    drop(inner);
                    self.reset_both(link_stream, r, "flow_control");
                    return;
                }
            }
            FrameKind::Ack => r.down = r.down.saturating_sub(u64::from(ack.unwrap_or(0))),
            FrameKind::Eof => {
                r.eof_up = true;
                gone = r.eof_down;
            }
            FrameKind::Reset => gone = true,
        }
        let r = if gone {
            inner.streams.remove(&link_stream)
        } else {
            None
        };
        drop(inner);
        if let Some(r) = r {
            if let Some(c) = r.client.upgrade() {
                c.streams.lock().unwrap().remove(&r.client_stream);
            }
        }
        set_stream_id(&mut frame, link_stream);
        let held = (kind == FrameKind::Data).then(|| budget.charge(frame.len()));
        let _ = self.stream_tx.send((frame, held));
    }

    /// The client of the link's stream `link_stream` is gone: the source
    /// is told (`RESET client_gone`).
    pub fn stream_client_gone(&self, link_stream: u64) {
        if self
            .inner
            .lock()
            .unwrap()
            .streams
            .remove(&link_stream)
            .is_some()
        {
            let _ = self
                .stream_tx
                .send((reset_frame(link_stream, "client_gone"), None));
        }
    }

    /// A stream frame from the source. Returns the client when a `DATA`
    /// frame filled its budget (or the hub's): the caller then waits for
    /// room before it reads the source again.
    fn stream_from_source(&self, mut frame: Vec<u8>) -> Option<Arc<ClientShared>> {
        let Some(f) = yahui_protocol::forward::decode(&frame) else {
            return None;
        };
        let (kind, link_stream, len, ack) = (f.kind, f.stream_id, f.body.len() as u64, f.ack());
        let mut inner = self.inner.lock().unwrap();
        let Some(r) = inner.streams.get_mut(&link_stream) else {
            return None;
        };
        let Some(client) = r.client.upgrade() else {
            inner.streams.remove(&link_stream);
            drop(inner);
            let _ = self
                .stream_tx
                .send((reset_frame(link_stream, "client_gone"), None));
            return None;
        };
        let mut gone = false;
        match kind {
            FrameKind::Data => {
                if r.eof_down {
                    return None;
                }
                r.down += len;
                if r.down > u64::from(WINDOW) {
                    let r = inner.streams.remove(&link_stream).expect("present");
                    drop(inner);
                    self.reset_both(link_stream, r, "flow_control");
                    return None;
                }
            }
            FrameKind::Ack => r.up = r.up.saturating_sub(u64::from(ack.unwrap_or(0))),
            FrameKind::Eof => {
                r.eof_down = true;
                gone = r.eof_up;
            }
            FrameKind::Reset => gone = true,
        }
        let client_stream = r.client_stream;
        if gone {
            inner.streams.remove(&link_stream);
        }
        drop(inner);
        if gone {
            client.streams.lock().unwrap().remove(&client_stream);
        }
        set_stream_id(&mut frame, client_stream);
        if kind != FrameKind::Data {
            client.push_stream(frame, None);
            return None;
        }
        let held = client.forward_budget.charge(frame.len());
        client.push_stream(frame, Some(held));
        client.forward_budget.full().then_some(client)
    }

    /// Resets a stream on both sides (a window was exceeded).
    fn reset_both(&self, link_stream: u64, r: StreamRoute, reason: &str) {
        warn!(link = %self.key, stream = link_stream, reason, "resetting a forwarded connection");
        let _ = self
            .stream_tx
            .send((reset_frame(link_stream, reason), None));
        if let Some(c) = r.client.upgrade() {
            c.streams.lock().unwrap().remove(&r.client_stream);
            c.push_stream(reset_frame(r.client_stream, reason), None);
        }
    }

    /// Number of routed forwarded connections (diagnostics, tests).
    pub fn stream_count(&self) -> usize {
        self.inner.lock().unwrap().streams.len()
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().unwrap().closed
    }

    /// Forwards a client's request (already carrying `caller`). `req` is the
    /// client's request object; only its `id` is replaced.
    pub fn forward(
        &self,
        client: &Arc<ClientShared>,
        mut req: Value,
        kind: PendingKind,
        purpose: Purpose,
    ) -> Result<(), RpcError> {
        let client_req_id = req.get("id").cloned().unwrap_or(Value::Null);
        let mut inner = self.inner.lock().unwrap();
        if inner.closed {
            return Err(biz_error(
                ApiErrorCode::RuntimeOffline,
                format!("the link to machine {} is down", self.machine_id),
                Retry::Safe,
            ));
        }
        let id = format!("h{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        req["id"] = Value::String(id.clone());
        let bytes = serde_json::to_vec(&req).expect("serializes");
        if let PendingKind::CommandSubmit { command_id } = &kind {
            inner
                .commands
                .entry(command_id.clone())
                .or_default()
                .push(Arc::downgrade(client));
        }
        inner.pending.insert(
            id.clone(),
            Pending {
                client: Arc::downgrade(client),
                client_req_id,
                kind,
                purpose,
                sent: Instant::now(),
            },
        );
        if self.tx.try_send((bytes, purpose)).is_err() {
            inner.pending.remove(&id);
            return Err(biz_error(
                ApiErrorCode::ResourceLimit,
                format!("too many requests queued for machine {}", self.machine_id),
                Retry::Safe,
            ));
        }
        Ok(())
    }

    /// A request of the hub itself; its response is dropped.
    pub fn internal(&self, method: &str, params: Value) {
        self.own_request(method, params, PendingKind::Internal);
    }

    fn own_request(&self, method: &str, params: Value, kind: PendingKind) -> bool {
        let purpose = Purpose::of_method(method, &params);
        let mut inner = self.inner.lock().unwrap();
        if inner.closed {
            return false;
        }
        let id = format!("h{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        inner.pending.insert(
            id.clone(),
            Pending {
                client: Weak::new(),
                client_req_id: Value::Null,
                kind,
                purpose,
                sent: Instant::now(),
            },
        );
        if self
            .tx
            .try_send((serde_json::to_vec(&req).expect("serializes"), purpose))
            .is_err()
        {
            inner.pending.remove(&id);
            return false;
        }
        true
    }

    /// A request of the hub itself whose result it awaits (Network Debug:
    /// `network.*`, counted as `debug` on this link). Gives up after
    /// `timeout`; a late answer is then dropped.
    pub async fn hub_request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (tx, rx) = oneshot::channel();
        let slot = Arc::new(Mutex::new(Some(tx)));
        if !self.own_request(method, params, PendingKind::Hub(slot.clone())) {
            return Err("the link is down or busy".into());
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("the link was lost".into()),
            Err(_) => {
                slot.lock().unwrap().take();
                Err("no answer in time".into())
            }
        }
    }

    /// Stops routing a watch (client closed it or went away). Returns whether
    /// it was routed.
    pub fn unroute_watch(&self, source_watch_id: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .watches
            .remove(source_watch_id)
            .is_some()
    }

    /// Closes a watch on the source on behalf of a client that is gone.
    pub fn close_source_watch(&self, source_watch_id: &str) {
        if self.unroute_watch(source_watch_id) {
            self.internal(WATCH_CLOSE, json!({"watch_id": source_watch_id}));
        }
    }

    /// Forwards a client's `watch.close` with the source's watch id.
    pub fn forward_watch_close(
        &self,
        client: &Arc<ClientShared>,
        client_req_id: Value,
        source_watch_id: &str,
    ) -> Result<(), RpcError> {
        self.unroute_watch(source_watch_id);
        let req = json!({"jsonrpc": "2.0", "id": client_req_id, "method": WATCH_CLOSE,
                         "params": {"watch_id": source_watch_id}});
        self.forward(client, req, PendingKind::Plain, Purpose::Other)
    }

    /// Stops routing a view (the client closed it or went away). Returns
    /// whether it was routed.
    pub fn unroute_view(&self, view_id: &str) -> bool {
        self.inner.lock().unwrap().views.remove(view_id).is_some()
    }

    /// Closes a view on the source on behalf of a client that is gone.
    pub fn close_source_view(&self, view_id: &str) {
        if self.unroute_view(view_id) {
            self.internal(TERMINAL_VIEW_CLOSE, json!({"view_id": view_id}));
        }
    }

    /// Number of routed views (diagnostics).
    pub fn view_count(&self) -> usize {
        self.inner.lock().unwrap().views.len()
    }

    /// Handles one frame from the source: a stream frame, or JSON. Returns
    /// the client whose forwarded bytes are at a cap ([`crate::budget`]):
    /// the source is not read until they make room.
    pub fn on_frame(self: &Arc<Self>, frame: Vec<u8>) -> Option<Arc<ClientShared>> {
        if yahui_protocol::forward::is_stream_frame(&frame) {
            self.meter
                .record(Direction::In, Purpose::Forward, HEADER_LEN + frame.len());
            return self.stream_from_source(frame);
        }
        match serde_json::from_slice::<Value>(&frame) {
            Ok(v) => self.on_message(v, frame),
            Err(e) => warn!(link = %self.key, error = %e, "unparsable frame from source"),
        }
        None
    }

    /// Handles one message from the source (`raw` is its frame payload).
    pub fn on_message(self: &Arc<Self>, v: Value, raw: Vec<u8>) {
        let len = HEADER_LEN + raw.len();
        let is_request = v.get("method").is_some() && v.get("id").is_some();
        if is_request {
            self.meter.record(Direction::In, Purpose::Other, len);
            debug!(link = %self.key, "ignoring a request from the source");
        } else if let Some(method) = v.get("method").and_then(Value::as_str) {
            let purpose = Purpose::of_method(method, v.get("params").unwrap_or(&Value::Null));
            self.meter.record(Direction::In, purpose, len);
            match method {
                TERMINAL_VIEW_EVENT => self.on_view_event(v, raw),
                WATCH_EVENT => self.on_watch_event(v),
                COMMAND_UPDATED => self.on_command_updated(v),
                other => debug!(link = %self.key, method = other, "dropping notification"),
            }
        } else {
            self.on_response(v, len);
        }
    }

    fn on_response(self: &Arc<Self>, mut v: Value, len: usize) {
        let Some(id) = v.get("id").and_then(Value::as_str).map(str::to_owned) else {
            self.meter.record(Direction::In, Purpose::Other, len);
            debug!(link = %self.key, "response without a usable id: {v}");
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        let Some(p) = inner.pending.remove(&id) else {
            self.meter.record(Direction::In, Purpose::Other, len);
            return;
        };
        self.meter.record(Direction::In, p.purpose, len);
        self.meter
            .request(p.purpose, p.sent.elapsed(), v.get("error").is_some());
        if matches!(p.kind, PendingKind::Internal) {
            return;
        }
        if let PendingKind::Hub(slot) = &p.kind {
            let r = match (v.get("result"), v.get("error")) {
                (Some(r), None) => Ok(r.clone()),
                (_, Some(e)) => Err(e
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_owned()),
                _ => Err("malformed response".into()),
            };
            if let Some(tx) = slot.lock().unwrap().take() {
                let _ = tx.send(r);
            }
            return;
        }
        let client = p.client.upgrade();
        v["id"] = p.client_req_id.clone();
        match &p.kind {
            PendingKind::Internal | PendingKind::Hub(_) => {}
            PendingKind::Plain | PendingKind::ViewSend => {}
            PendingKind::ForwardConnect { link_stream } => {
                let ok = v.get("result").is_some() && v.get("error").is_none();
                let alive = client.as_ref().is_some_and(|c| !c.is_killed());
                if !ok || !alive {
                    let r = inner.streams.remove(link_stream);
                    if let (Some(r), Some(c)) = (r, &client) {
                        c.streams.lock().unwrap().remove(&r.client_stream);
                    }
                    if ok {
                        // Opened for a client that is gone.
                        let _ = self
                            .stream_tx
                            .send((reset_frame(*link_stream, "client_gone"), None));
                    }
                }
                if ok {
                    // The client knows its stream by its own id.
                    if let Some(cs) = inner.streams.get(link_stream).map(|r| r.client_stream) {
                        v["result"]["stream_id"] = json!(cs);
                    }
                }
            }
            PendingKind::ViewOpen { limits } => {
                let result = v.get("result");
                let view_id = result
                    .and_then(|r| r.get("view_id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                match (&client, view_id) {
                    (Some(c), Some(view_id)) => {
                        let epoch = result
                            .and_then(|r| r.get("source_epoch"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let queue = Arc::new(ViewQueue::new(
                            view_id.clone(),
                            epoch,
                            limits.clone(),
                            c.out.clone(),
                        ));
                        let added = !c.is_killed()
                            && c.views.add(
                                view_id.clone(),
                                ClientView {
                                    link: Arc::downgrade(self),
                                    queue: queue.clone(),
                                },
                            );
                        if added {
                            inner.views.insert(
                                view_id,
                                ViewRoute {
                                    client: Arc::downgrade(c),
                                    queue,
                                },
                            );
                        } else {
                            drop(inner);
                            self.internal(TERMINAL_VIEW_CLOSE, json!({"view_id": view_id}));
                            return;
                        }
                    }
                    (Some(c), None) => c.views.unreserve(),
                    (None, Some(view_id)) => {
                        // The client went away before the view existed.
                        drop(inner);
                        self.internal(TERMINAL_VIEW_CLOSE, json!({"view_id": view_id}));
                        return;
                    }
                    (None, None) => {}
                }
            }
            PendingKind::CommandSubmit { command_id } => {
                let state = v
                    .get("result")
                    .and_then(|r| r.get("state"))
                    .and_then(Value::as_str);
                if v.get("error").is_some() || terminal_state(state) {
                    // Nothing more will come for this submitter.
                    if let Some(list) = inner.commands.get_mut(command_id) {
                        list.retain(|w| {
                            w.upgrade().is_some_and(|c| {
                                client.as_ref().is_none_or(|me| !Arc::ptr_eq(&c, me))
                            })
                        });
                        if list.is_empty() {
                            inner.commands.remove(command_id);
                        }
                    }
                }
            }
            PendingKind::CatalogWatch => {
                let swid = v
                    .get("result")
                    .and_then(|r| r.get("watch_id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let Some(swid) = swid {
                    match &client {
                        Some(c) if !c.is_killed() => {
                            let cwid = c.new_watch_id();
                            let epoch = v["result"]
                                .get("cache_epoch")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            c.watches.lock().unwrap().insert(
                                cwid.clone(),
                                ClientWatch {
                                    link: Arc::downgrade(self),
                                    source_watch_id: swid.clone(),
                                },
                            );
                            inner.watches.insert(
                                swid,
                                WatchRoute {
                                    client: Arc::downgrade(c),
                                    client_watch_id: cwid.clone(),
                                    cache_epoch: epoch,
                                    last_seq: 0,
                                    purpose: p.purpose,
                                },
                            );
                            v["result"]["watch_id"] = Value::String(cwid);
                        }
                        _ => {
                            // The client went away before the watch existed.
                            drop(inner);
                            self.internal(WATCH_CLOSE, json!({"watch_id": swid}));
                            return;
                        }
                    }
                }
            }
        }
        if let Some(c) = client {
            c.traces.time_response(&mut v, Some(p.sent));
            c.push_value(&v, p.purpose);
        }
    }

    fn on_watch_event(self: &Arc<Self>, mut v: Value) {
        let params = &v["params"];
        let Some(swid) = params.get("watch_id").and_then(Value::as_str) else {
            return;
        };
        let swid = swid.to_owned();
        let seq = params
            .get("seq")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<u64>().ok());
        let ty = params
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let closed = ty == "watch.closed";
        let mut inner = self.inner.lock().unwrap();
        let Some(route) = inner.watches.get_mut(&swid) else {
            return;
        };
        let Some(client) = route.client.upgrade() else {
            inner.watches.remove(&swid);
            drop(inner);
            self.internal(WATCH_CLOSE, json!({"watch_id": swid}));
            return;
        };
        if let Some(s) = seq {
            route.last_seq = s;
        }
        let cwid = route.client_watch_id.clone();
        v["params"]["watch_id"] = Value::String(cwid.clone());
        // A watch's own end counts with the watch (catalog or agent).
        let purpose = if closed {
            route.purpose
        } else {
            Purpose::of_event_type(&ty)
        };
        if closed {
            inner.watches.remove(&swid);
            client.watches.lock().unwrap().remove(&cwid);
        }
        client.traces.mark(&mut v);
        client.push_value(&v, purpose);
    }

    fn on_view_event(self: &Arc<Self>, mut v: Value, mut raw: Vec<u8>) {
        let Some(view_id) = v["params"].get("view_id").and_then(Value::as_str) else {
            return;
        };
        let view_id = view_id.to_owned();
        let mut inner = self.inner.lock().unwrap();
        let Some(route) = inner.views.get(&view_id) else {
            return;
        };
        let Some(client) = route.client.upgrade() else {
            inner.views.remove(&view_id);
            drop(inner);
            self.internal(TERMINAL_VIEW_CLOSE, json!({"view_id": view_id}));
            return;
        };
        if client.traces.mark(&mut v) {
            raw = serde_json::to_vec(&v).expect("serializes");
        }
        let queue = route.queue.clone();
        match queue.push(&v["params"], raw) {
            Pushed::Queued | Pushed::Dropped => {}
            Pushed::Final => {
                inner.views.remove(&view_id);
            }
            Pushed::ClosedByHub(code) => {
                inner.views.remove(&view_id);
                drop(inner);
                warn!(link = %self.key, view = %view_id, %code, "closing a terminal view whose client does not keep up");
                self.internal(TERMINAL_VIEW_CLOSE, json!({"view_id": view_id}));
            }
        }
    }

    fn on_command_updated(&self, v: Value) {
        let Some(id) = v["params"].get("id").and_then(Value::as_str) else {
            return;
        };
        let terminal = terminal_state(v["params"].get("state").and_then(Value::as_str));
        let purpose = Purpose::of_method(COMMAND_UPDATED, &v["params"]);
        let mut inner = self.inner.lock().unwrap();
        let clients: Vec<Arc<ClientShared>> = match inner.commands.get(id) {
            Some(list) => list.iter().filter_map(Weak::upgrade).collect(),
            None => return,
        };
        if terminal {
            inner.commands.remove(id);
        }
        drop(inner);
        if v.get("traces").is_some() {
            // Each submitter keeps the marks of its own traces.
            for c in clients {
                let mut mine = v.clone();
                c.traces.mark(&mut mine);
                c.push_value(&mine, purpose);
            }
            return;
        }
        let bytes = serde_json::to_vec(&v).expect("serializes");
        for c in clients {
            c.push_bytes(bytes.clone(), purpose);
        }
    }

    /// The link is gone: fail what is pending, close every routed watch.
    pub fn close(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.closed {
            return;
        }
        inner.closed = true;
        let pending: Vec<Pending> = inner.pending.drain().map(|(_, p)| p).collect();
        let watches: Vec<WatchRoute> = inner.watches.drain().map(|(_, w)| w).collect();
        let views: Vec<(String, ViewRoute)> = inner.views.drain().collect();
        let streams: Vec<StreamRoute> = inner.streams.drain().map(|(_, s)| s).collect();
        inner.commands.clear();
        drop(inner);
        for s in streams {
            if let Some(c) = s.client.upgrade() {
                c.streams.lock().unwrap().remove(&s.client_stream);
                c.push_stream(reset_frame(s.client_stream, "runtime_offline"), None);
            }
        }
        let lost = format!(
            "the link to machine {} was lost; the view is closed (reopen it)",
            self.machine_id
        );
        for (view_id, v) in views {
            let Some(c) = v.client.upgrade() else {
                continue;
            };
            // The end goes ahead of the machine list change that follows.
            c.views.forget(&view_id);
            for bytes in v.queue.take_final("runtime_offline", &lost) {
                c.push_bytes(bytes, Purpose::TerminalOutput);
            }
        }
        for p in pending {
            // A request the link lost is a failed one.
            self.meter.request(p.purpose, p.sent.elapsed(), true);
            let Some(c) = p.client.upgrade() else {
                continue;
            };
            let err = match p.kind {
                PendingKind::Internal | PendingKind::Hub(_) => continue,
                PendingKind::ViewSend => biz_error(
                    ApiErrorCode::OutcomeUnknown,
                    format!(
                        "the link to machine {} was lost before the input was confirmed; it may have been applied",
                        self.machine_id
                    ),
                    Retry::Never,
                ),
                PendingKind::ForwardConnect { .. } => biz_error(
                    ApiErrorCode::RuntimeOffline,
                    format!("the link to machine {} was lost", self.machine_id),
                    Retry::Safe,
                ),
                PendingKind::ViewOpen { .. } => {
                    c.views.unreserve();
                    biz_error(
                        ApiErrorCode::RuntimeOffline,
                        format!("the link to machine {} was lost", self.machine_id),
                        Retry::Safe,
                    )
                }
                PendingKind::CommandSubmit { .. } => biz_error(
                    ApiErrorCode::OutcomeUnknown,
                    format!(
                        "the link to machine {} was lost before the result; query the command id",
                        self.machine_id
                    ),
                    Retry::Safe,
                ),
                _ => biz_error(
                    ApiErrorCode::RuntimeOffline,
                    format!("the link to machine {} was lost", self.machine_id),
                    Retry::Safe,
                ),
            };
            c.respond(&p.client_req_id, Err(err), p.purpose);
        }
        for w in watches {
            let Some(c) = w.client.upgrade() else {
                continue;
            };
            c.watches.lock().unwrap().remove(&w.client_watch_id);
            c.push_bytes(
                watch_closed_event(
                    &w.client_watch_id,
                    &w.cache_epoch,
                    w.last_seq + 1,
                    "resync_required",
                ),
                w.purpose,
            );
        }
    }
}

/// What the link task reports to the hub.
pub trait LinkSink: Send + Sync + 'static {
    fn link_connecting(&self, key: &str, incarnation: u64, failures: u32, error: Option<String>);
    fn link_online(&self, key: &str, incarnation: u64, conn: Arc<LinkConn>);
    fn link_down(&self, key: &str, incarnation: u64, error: Option<String>);
    /// The bridge reported what it is doing (a `yahui-status: …` line on
    /// its stderr, e.g. `updating` while it replaces the remote gateway);
    /// `None` when it is done.
    fn link_activity(&self, _key: &str, _incarnation: u64, _activity: Option<String>) {}
    fn hello_params(&self) -> Value;
}

/// The prefix of a bridge's status lines on stderr (`yahui-status: updating`;
/// an empty text clears it).
pub const STATUS_PREFIX: &str = "yahui-status:";

/// The activity a stderr line reports, if it is a status line.
pub fn status_line(line: &str) -> Option<Option<String>> {
    let rest = line.trim().strip_prefix(STATUS_PREFIX)?.trim();
    Some((!rest.is_empty()).then(|| rest.to_owned()))
}

/// Runs `fut` with a time limit that only counts while `busy` is false: a
/// bridge that reports an activity (`updating`: it uploads a new gateway,
/// which over a slow link takes longer than the limit) is not cut off; the
/// bridge bounds that work itself. Every change of the activity starts the
/// limit again; once the bridge stops reporting (its stderr closed), the
/// limit runs.
async fn timeout_while_idle<F: std::future::Future>(
    limit: Duration,
    mut busy: watch::Receiver<bool>,
    fut: F,
) -> Result<F::Output, ()> {
    tokio::pin!(fut);
    let mut watching = true;
    loop {
        let is_busy = watching && *busy.borrow_and_update();
        tokio::select! {
            r = &mut fut => return Ok(r),
            _ = tokio::time::sleep(limit), if !is_busy => return Err(()),
            c = busy.changed(), if watching => watching = c.is_ok(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LinkConfig {
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// How long the bridge has to answer `session.hello`, not counting
    /// time while it reports an activity ([`STATUS_PREFIX`]).
    pub hello_timeout: Duration,
    /// Consecutive failed attempts after which the link is `attention`.
    pub attention_after: u32,
    /// How long the link waits, unread, for a client whose forwarded bytes
    /// are at a cap and make no room ([`crate::budget`]); then that client
    /// is disconnected ([`yahui_protocol::forward::HUB_BUFFER_STALL_TIMEOUT`]).
    pub forward_stall: Duration,
}

impl Default for LinkConfig {
    fn default() -> Self {
        LinkConfig {
            backoff_base: Duration::from_millis(200),
            backoff_max: Duration::from_secs(30),
            hello_timeout: Duration::from_secs(15),
            attention_after: 3,
            forward_stall: yahui_protocol::forward::HUB_BUFFER_STALL_TIMEOUT,
        }
    }
}

/// Bounded exponential backoff with ±25% jitter.
pub fn backoff_delay(cfg: &LinkConfig, failures: u32) -> Duration {
    let exp = cfg
        .backoff_base
        .saturating_mul(1u32 << failures.min(16))
        .min(cfg.backoff_max);
    let mut b = [0u8; 2];
    getrandom::fill(&mut b).expect("OS randomness");
    let r = u16::from_le_bytes(b) as f64 / u16::MAX as f64; // 0..1
    exp.mul_f64(0.75 + 0.5 * r)
}

/// Runs a link until `stop` is notified: connect, serve, reconnect.
pub async fn run_link(
    sink: Arc<dyn LinkSink>,
    key: String,
    label: String,
    incarnation: u64,
    bridge: Vec<String>,
    cfg: LinkConfig,
    stop: Arc<Notify>,
    meter: Arc<Meter>,
) {
    let mut failures: u32 = 0;
    let mut last_error: Option<String> = None;
    loop {
        sink.link_connecting(&key, incarnation, failures, last_error.clone());
        let attempt = connect_and_serve(
            &sink,
            &key,
            &label,
            incarnation,
            &bridge,
            &cfg,
            stop.clone(),
            meter.clone(),
        );
        let outcome = attempt.await;
        match outcome {
            Served::Stopped => return,
            Served::WasOnline(err) => {
                failures = 0;
                last_error = err.clone();
                sink.link_down(&key, incarnation, err);
            }
            Served::Failed(err) => {
                failures = failures.saturating_add(1);
                warn!(machine = %label, error = %err, "link attempt failed");
                last_error = Some(err);
            }
        }
        let delay = backoff_delay(&cfg, failures);
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = stop.notified() => return,
        }
    }
}

enum Served {
    Stopped,
    /// Was online; the connection ended (with the bridge's last words).
    WasOnline(Option<String>),
    /// Never got online.
    Failed(String),
}

async fn connect_and_serve(
    sink: &Arc<dyn LinkSink>,
    key: &str,
    label: &str,
    incarnation: u64,
    bridge: &[String],
    cfg: &LinkConfig,
    stop: Arc<Notify>,
    meter: Arc<Meter>,
) -> Served {
    let Some((prog, args)) = bridge.split_first() else {
        return Served::Failed("empty bridge command".into());
    };
    let mut child = match tokio::process::Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return Served::Failed(format!("could not start {prog}: {e}")),
    };
    let mut stdin = child.stdin.take().expect("piped");
    let mut stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let last_words = Arc::new(Mutex::new(None::<String>));
    // Whether the bridge reports an activity (its status lines), for the hello timeout.
    let (busy_tx, busy) = watch::channel(false);
    {
        let last_words = last_words.clone();
        let label = label.to_owned();
        let sink = sink.clone();
        let key = key.to_owned();
        tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                debug!(machine = %label, "bridge: {line}");
                if let Some(activity) = status_line(&line) {
                    busy_tx.send_replace(activity.is_some());
                    sink.link_activity(&key, incarnation, activity);
                } else if !line.trim().is_empty() {
                    *last_words.lock().unwrap() = Some(line);
                }
            }
        });
    }
    let stderr_text = |fallback: &str| -> String {
        last_words
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| fallback.to_owned())
    };

    // session.hello as a hub.
    let hello = json!({"jsonrpc": "2.0", "id": "hello", "method": SESSION_HELLO,
                       "params": sink.hello_params()});
    let handshake = async {
        let hello_bytes = serde_json::to_vec(&hello).unwrap();
        write_frame(&mut stdin, &hello_bytes)
            .await
            .map_err(|e| format!("write: {e}"))?;
        meter.record(
            Direction::Out,
            Purpose::Other,
            HEADER_LEN + hello_bytes.len(),
        );
        loop {
            let frame = read_frame(&mut stdout)
                .await
                .map_err(|e| format!("read: {e}"))?
                .ok_or_else(|| "the bridge closed before session.hello".to_owned())?;
            meter.record(Direction::In, Purpose::Other, HEADER_LEN + frame.len());
            let v: Value = serde_json::from_slice(&frame).map_err(|e| e.to_string())?;
            if v.get("id").and_then(Value::as_str) == Some("hello") && v.get("method").is_none() {
                return Ok::<Value, String>(v);
            }
        }
    };
    let reply = tokio::select! {
        r = timeout_while_idle(cfg.hello_timeout, busy, handshake) => match r {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                let _ = child.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                // Give the stderr reader a moment to record the bridge's last line.
                tokio::time::sleep(Duration::from_millis(20)).await;
                return Served::Failed(stderr_text(&e));
            }
            Err(()) => {
                let _ = child.start_kill();
                return Served::Failed("session.hello timed out".into());
            }
        },
        _ = stop.notified() => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Served::Stopped;
        }
    };
    let hello: Result<SourceHelloResult, String> = match (reply.get("result"), reply.get("error")) {
        (Some(r), None) => serde_json::from_value(r.clone())
            .map_err(|e| format!("malformed session.hello reply: {e}")),
        (_, Some(e)) => Err(format!("source refused session.hello: {e}")),
        _ => Err("malformed session.hello reply".into()),
    };
    let hello = match hello {
        Ok(h) => h,
        Err(e) => {
            let _ = child.start_kill();
            return Served::Failed(e);
        }
    };
    let SourceHelloResult {
        base,
        machine_id,
        supported_protocols,
        gateway_version,
        ..
    } = hello;
    info!(machine = %label, %machine_id, versions = ?base.protocols, ?gateway_version, "link online");

    let (tx, mut rx) = mpsc::channel::<(Vec<u8>, Purpose)>(1024);
    let (stream_tx, mut stream_rx) = mpsc::unbounded_channel::<StreamOut>();
    let mut link = LinkConn::new(
        key.to_owned(),
        machine_id,
        base.protocols,
        Some(supported_protocols),
        tx,
        stream_tx,
        meter.clone(),
    );
    link.source_conn_id = Some(base.connection.id.as_str().to_owned());
    link.gateway_version = gateway_version;
    let conn = Arc::new(link);
    let writer = tokio::spawn(async move {
        // JSON first; forward stream frames when no JSON waits.
        loop {
            let (bytes, purpose, held) = tokio::select! {
                biased;
                m = rx.recv() => match m {
                    Some((m, p)) => (m, p, None),
                    None => break,
                },
                f = stream_rx.recv() => match f {
                    // The charge is released once the frame is written.
                    Some((f, held)) => (f, Purpose::Forward, held),
                    None => break,
                },
            };
            if write_frame(&mut stdin, &bytes).await.is_err() {
                break;
            }
            drop(held);
            meter.record(Direction::Out, purpose, HEADER_LEN + bytes.len());
        }
    });
    sink.link_online(key, incarnation, conn.clone());

    let end = loop {
        tokio::select! {
            f = read_frame(&mut stdout) => match f {
                Ok(Some(frame)) => {
                    // A client's (or the hub's) forwarded bytes at their cap:
                    // the source is not read until they are written out.
                    if let Some(c) = conn.on_frame(frame) {
                        tokio::select! {
                            r = tokio::time::timeout(cfg.forward_stall, c.forward_budget.room()) => {
                                if r.is_err() {
                                    // Nothing was written out for that long: the
                                    // client is not reading. It goes rather than
                                    // holding the link (and everyone on it).
                                    warn!(machine = %label, client = %c.client_id,
                                          held = c.forward_budget.held(),
                                          "forwarded data is not being read");
                                    c.kill("forwarded data not read");
                                }
                            }
                            _ = stop.notified() => break None,
                        }
                    }
                }
                Ok(None) => break Some(stderr_text("the bridge closed the connection")),
                Err(e) => break Some(stderr_text(&format!("read: {e}"))),
            },
            _ = stop.notified() => break None,
        }
    };
    conn.close();
    writer.abort();
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    match end {
        None => {
            sink.link_down(key, incarnation, None);
            Served::Stopped
        }
        Some(err) => {
            info!(machine = %label, error = %err, "link lost");
            Served::WasOnline(Some(err))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::new_shared;
    use crate::io::OutQueue;
    use crate::terminal::{ClientViews, Reserve};
    use yahui_protocol::jsonrpc::Permission;

    fn client() -> Arc<ClientShared> {
        Arc::new(new_shared(
            false,
            1,
            "c_test".into(),
            "dev".into(),
            Permission::Control,
            ProtocolRanges::new(),
            ProtocolVersions::new(),
            Arc::new(OutQueue::new(1 << 20)),
            Arc::new(ClientViews::default()),
            Arc::new(Meter::new(yahui_protocol::network::LatencyKind::None)),
            "local_socket",
            Budget::new(1 << 20, None),
        ))
    }

    fn link() -> (Arc<LinkConn>, mpsc::Receiver<(Vec<u8>, Purpose)>) {
        let (tx, rx) = mpsc::channel(16);
        let (stx, _) = mpsc::unbounded_channel();
        let l = LinkConn::new(
            "k".into(),
            MachineId::from("m_x"),
            ProtocolVersions::new(),
            None,
            tx,
            stx,
            Arc::new(Meter::new(yahui_protocol::network::LatencyKind::RoundTrip)),
        );
        (Arc::new(l), rx)
    }

    fn sent(rx: &mut mpsc::Receiver<(Vec<u8>, Purpose)>) -> Value {
        serde_json::from_slice(&rx.try_recv().unwrap().0).unwrap()
    }

    fn written(c: &ClientShared) -> Vec<Value> {
        std::iter::from_fn(|| c.out.try_pop())
            .map(|(b, _)| serde_json::from_slice(&b).unwrap())
            .collect()
    }

    fn deliver(l: &Arc<LinkConn>, v: Value) {
        let raw = serde_json::to_vec(&v).unwrap();
        l.on_message(v, raw);
    }

    /// A traced request through a link: forwarded with its `trace`; its
    /// response gets the hub's timing next to the source's; the pushes
    /// keep only the marks of traces this client connection carried.
    #[test]
    fn a_traced_request_is_forwarded_as_is_and_timed_and_pushes_keep_their_clients_marks() {
        const T1: &str = "5f0c2a9e41d87b36";
        const T2: &str = "0123456789abcdef";
        let (l, mut rx) = link();
        let c = client();
        let req = json!({"jsonrpc": "2.0", "id": 7, "method": "catalog.watch", "trace": T1,
                         "params": {"machine_id": "m_x"}, "caller": {"client_id": "c_test", "permission": "control"}});
        c.traces.arrive(&req);
        l.forward(&c, req, PendingKind::CatalogWatch, Purpose::Catalog).unwrap();
        let out = sent(&mut rx);
        assert_eq!(out["trace"], T1, "kept: {out}");
        deliver(&l, json!({"jsonrpc": "2.0", "id": out["id"],
                           "result": {"watch_id": "w1", "cache_epoch": "e", "seq": "0", "snapshot": {}},
                           "timing": {"source": {"at_ms": 0, "ms": 2, "steps": [{"op": "journal", "at_ms": 0, "ms": 1}]}}}));
        let resp = written(&c).remove(0);
        assert_eq!(resp["id"], 7);
        assert_eq!(resp["timing"]["source"]["steps"][0]["op"], "journal", "{resp}");
        assert_eq!(resp["timing"]["hub"]["steps"][0]["op"], "forward", "{resp}");
        let cwid = resp["result"]["watch_id"].clone();

        deliver(&l, json!({"jsonrpc": "2.0", "method": "watch.event",
                           "params": {"watch_id": "w1", "cache_epoch": "e", "seq": "1", "type": "catalog.patch", "data": {}},
                           "traces": [{"id": T1, "source_ms": 9}, {"id": T2, "source_ms": 9}]}));
        deliver(&l, json!({"jsonrpc": "2.0", "method": "watch.event",
                           "params": {"watch_id": "w1", "cache_epoch": "e", "seq": "2", "type": "catalog.patch", "data": {}}}));
        let evs = written(&c);
        assert_eq!(evs[0]["params"]["watch_id"], cwid);
        let marks = evs[0]["traces"].as_array().unwrap();
        assert_eq!(marks.len(), 1, "{marks:?}");
        assert_eq!((marks[0]["id"].as_str(), marks[0]["source_ms"].as_u64()), (Some(T1), Some(9)));
        assert!(marks[0]["hub_ms"].is_u64());
        assert!(evs[1].get("traces").is_none());

        // An untraced request and its answer pass unchanged.
        let plain = json!({"jsonrpc": "2.0", "id": 8, "method": "command.get", "params": {"machine_id": "m_x"}});
        c.traces.arrive(&plain);
        l.forward(&c, plain, PendingKind::Plain, Purpose::Management).unwrap();
        let out = sent(&mut rx);
        assert!(out.get("trace").is_none());
        let answer = json!({"jsonrpc": "2.0", "id": out["id"], "result": {"x": 1}});
        deliver(&l, answer);
        assert_eq!(written(&c), vec![json!({"jsonrpc": "2.0", "id": 8, "result": {"x": 1}})]);
    }

    /// A request that opens a stream is metered by its own method: only
    /// `forward.connect` counts as `forward`.
    #[test]
    fn a_stream_opening_request_is_metered_by_its_method() {
        let (l, mut rx) = link();
        let c = client();
        let cases = [
            ("forward.connect", Purpose::Forward),
            ("files.stream", Purpose::Other),
            ("attachment.write", Purpose::Other),
        ];
        for (i, (method, want)) in cases.into_iter().enumerate() {
            let req = json!({"jsonrpc": "2.0", "id": i, "method": method,
                             "params": {"machine_id": "m_x", "stream_id": i}});
            c.traces.arrive(&req);
            l.forward_connect(&c, i as u64, req, Arc::downgrade(&l)).unwrap();
            let (_, purpose) = rx.try_recv().unwrap();
            assert_eq!(purpose, want, "{method}");
        }
    }

    #[test]
    fn link_loss_fails_terminal_requests_and_ends_views_without_replay() {
        let (l, mut rx) = link();
        let c = client();
        let open_kind = || PendingKind::ViewOpen {
            limits: TermLimits::default(),
        };
        // A view opened through the link, with one event queued.
        assert!(matches!(c.views.reserve(8), Reserve::Ok));
        l.forward(
            &c,
            json!({"jsonrpc": "2.0", "id": 1, "method": "terminal.view.open", "params": {}}),
            open_kind(),
            Purpose::TerminalOutput,
        )
        .unwrap();
        let open = sent(&mut rx);
        deliver(
            &l,
            json!({"jsonrpc": "2.0", "id": open["id"],
                   "result": {"view_id": "tv_a", "source_epoch": "e1", "input_seq": "0",
                              "mode": "stream", "terminals": []}}),
        );
        deliver(
            &l,
            json!({"jsonrpc": "2.0", "method": "terminal.view.event", "params": {
                "view_id": "tv_a", "sequence": "1", "source_epoch": "e1", "reset": true,
                "events": [{"type": "view", "terminals": []}]}}),
        );
        assert_eq!(l.view_count(), 1);
        assert_eq!(c.views.len(), 1);
        // An input and a second open in flight.
        l.forward(
            &c,
            json!({"jsonrpc": "2.0", "id": 2, "method": "terminal.view.send", "params": {}}),
            PendingKind::ViewSend,
            Purpose::TerminalInput,
        )
        .unwrap();
        assert!(matches!(c.views.reserve(8), Reserve::Ok));
        l.forward(
            &c,
            json!({"jsonrpc": "2.0", "id": 3, "method": "terminal.view.open", "params": {}}),
            open_kind(),
            Purpose::TerminalOutput,
        )
        .unwrap();
        let before = written(&c);
        assert_eq!(before.len(), 1, "the open response: {before:?}");
        while rx.try_recv().is_ok() {}

        l.close();
        let out = written(&c);
        // The view's queued ordered event and its final one, on the
        // connection's own queue.
        let events: Vec<&Value> = out
            .iter()
            .filter(|v| v["method"] == "terminal.view.event")
            .collect();
        assert_eq!(events.len(), 2, "{out:?}");
        assert_eq!(events[1]["params"]["closed"], true);
        assert_eq!(events[1]["params"]["sequence"], "2");
        assert_eq!(events[1]["params"]["events"][0]["code"], "runtime_offline");
        let err = |id: i64| {
            out.iter()
                .find(|v| v["id"] == id)
                .map(|v| v["error"]["data"].clone())
                .unwrap_or_else(|| panic!("no response {id}: {out:?}"))
        };
        assert_eq!(err(2)["code"], "outcome_unknown");
        assert_eq!(err(2)["retry"], "never");
        assert_eq!(err(3)["code"], "runtime_offline");
        assert_eq!(err(3)["retry"], "safe");
        // Nothing is sent to the source again; the view and the slots are free.
        assert!(rx.try_recv().is_err());
        assert_eq!(c.views.len(), 0);
        assert_eq!(l.view_count(), 0);
        for _ in 0..8 {
            assert!(matches!(c.views.reserve(8), Reserve::Ok));
        }
    }

    /// Records what a link reports.
    #[derive(Default)]
    struct Seen {
        online: Mutex<u32>,
        activity: Mutex<Vec<Option<String>>>,
        /// The gateway version of every link that came online.
        gateway_versions: Mutex<Vec<Option<String>>>,
    }

    impl LinkSink for Seen {
        fn link_connecting(&self, _: &str, _: u64, _: u32, _: Option<String>) {}
        fn link_online(&self, _: &str, _: u64, conn: Arc<LinkConn>) {
            *self.online.lock().unwrap() += 1;
            self.gateway_versions
                .lock()
                .unwrap()
                .push(conn.gateway_version.clone());
        }
        fn link_down(&self, _: &str, _: u64, _: Option<String>) {}
        fn link_activity(&self, _: &str, _: u64, a: Option<String>) {
            self.activity.lock().unwrap().push(a);
        }
        fn hello_params(&self) -> Value {
            json!({})
        }
    }

    /// One attempt with `script` as the bridge (`sh -c`).
    async fn attempt(script: &str, hello_timeout: Duration) -> (Served, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let sink: Arc<dyn LinkSink> = seen.clone();
        let cfg = LinkConfig {
            hello_timeout,
            ..LinkConfig::default()
        };
        let bridge = ["/bin/sh", "-c", script].map(String::from);
        let served = connect_and_serve(
            &sink,
            "k",
            "test",
            1,
            &bridge,
            &cfg,
            Arc::new(Notify::new()),
            Arc::new(Meter::new(yahui_protocol::network::LatencyKind::RoundTrip)),
        )
        .await;
        (served, seen)
    }

    /// A source's `session.hello` reply, as a source writes it.
    fn source_hello(machine: &str, gateway_version: Option<&str>) -> Value {
        let mut result = json!({
            "gateway_id": machine, "protocols": {"catalog": 1}, "capabilities": [],
            "cache_epoch": "c_1",
            "connection": {"id": "conn-1", "route": "loopback", "endpoint_id": null, "authenticated": true},
            "limits": {"max_message_bytes": 4194304, "max_page_items": 200, "max_watch_queue_bytes": 4194304},
            "machine_id": machine, "role": "source",
            "supported_protocols": {"catalog": [1, 1]}});
        if let Some(g) = gateway_version {
            result["gateway_version"] = json!(g);
        }
        json!({"jsonrpc": "2.0", "id": "hello", "result": result})
    }

    /// Writes `hello` as one frame into a file in `dir`; a bridge `cat`s it.
    fn reply_file(dir: &std::path::Path, name: &str, hello: &Value) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, yahui_protocol::frame::encode_message(hello).unwrap()).unwrap();
        path
    }

    fn failure(served: &Served) -> String {
        match served {
            Served::Failed(e) => e.clone(),
            Served::WasOnline(_) => "was online".into(),
            Served::Stopped => "stopped".into(),
        }
    }

    /// The reply is read as a source's hello: the link carries the gateway
    /// version it names (none when it names none), and a reply that is not
    /// a source's hello fails the link before it is online.
    #[tokio::test]
    async fn the_hello_reply_is_read_as_a_source_hello() {
        let t = tempfile::tempdir().unwrap();
        let limit = Duration::from_secs(10);
        for (name, version) in [("named", Some("9.9.9 (test)")), ("none", None)] {
            let reply = reply_file(t.path(), name, &source_hello("m_a", version));
            let (served, seen) = attempt(&format!("cat '{}'", reply.display()), limit).await;
            assert!(matches!(served, Served::WasOnline(_)), "{name}: {}", failure(&served));
            assert_eq!(
                *seen.gateway_versions.lock().unwrap(),
                [version.map(str::to_owned)],
                "{name}"
            );
        }

        let mut partial = source_hello("m_a", Some("9.9.9 (test)"));
        partial["result"]
            .as_object_mut()
            .unwrap()
            .remove("supported_protocols");
        let reply = reply_file(t.path(), "partial", &partial);
        let (served, seen) = attempt(&format!("cat '{}'", reply.display()), limit).await;
        let e = failure(&served);
        assert!(
            e.starts_with("malformed session.hello reply: ") && e.contains("supported_protocols"),
            "{e}"
        );
        assert_eq!(*seen.online.lock().unwrap(), 0);
    }

    /// A bridge that replaces the remote gateway first (`yahui-status:
    /// updating`) over a link too slow to do it within the hello timeout
    /// still gets online: the timeout runs only while no activity is
    /// reported. Once the activity ends, the timeout applies again.
    #[tokio::test]
    async fn the_hello_timeout_waits_while_the_bridge_reports_an_update() {
        let t = tempfile::tempdir().unwrap();
        let reply = reply_file(t.path(), "reply", &source_hello("m_slow", None));
        let limit = Duration::from_millis(500);

        let (served, seen) = attempt(
            &format!(
                "echo 'yahui-status: updating' >&2; sleep 1.5; echo 'yahui-status:' >&2; cat '{}'",
                reply.display()
            ),
            limit,
        )
        .await;
        assert!(
            matches!(served, Served::WasOnline(_)),
            "{}",
            match served {
                Served::Failed(e) => e,
                _ => "stopped".into(),
            }
        );
        assert_eq!(*seen.online.lock().unwrap(), 1);
        assert_eq!(
            seen.activity.lock().unwrap().first(),
            Some(&Some("updating".to_owned()))
        );

        // Done updating, then silent: timed out, counted from the end of the update.
        let started = Instant::now();
        let (served, seen) = attempt(
            "echo 'yahui-status: updating' >&2; sleep 1; echo 'yahui-status:' >&2; exec sleep 30",
            limit,
        )
        .await;
        let took = started.elapsed();
        assert!(
            matches!(&served, Served::Failed(e) if e == "session.hello timed out"),
            "should time out"
        );
        assert!(
            took >= Duration::from_millis(1400) && took < Duration::from_secs(10),
            "{took:?}"
        );
        assert_eq!(*seen.online.lock().unwrap(), 0);
    }
}
