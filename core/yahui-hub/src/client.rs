//! One client connection: TLS, `session.hello` with the device token, then
//! hub-level methods (`machines.watch`, `watch.close`) and forwarding of
//! everything that names a `machine_id` (arch §5.5), plus terminal views
//! routed by view.
//!
//! The writer serves the connection's response/notification queue first,
//! then at most one terminal notification (round robin over the views), then
//! looks again, so terminal traffic delays everything else by at most one
//! notification ([`crate::terminal`]).

use crate::budget::{Budget, Held};
use crate::hub::Hub;
use crate::io::{read_frame, write_frame, OutQueue};
use crate::link::{biz_error, response, LinkConn};
use crate::local::Peer;
use crate::owner::ClaimOutcome;
use crate::terminal::ClientViews;
use serde_json::Value;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tracing::{debug, info, warn};
use yahui_protocol::frame::{compress_payload, decompress_payload, is_compressed, HEADER_LEN};
use yahui_protocol::jsonrpc::{Permission, RpcError, INVALID_REQUEST, PARSE_ERROR};
use yahui_protocol::methods::SESSION_HELLO;
use yahui_protocol::network::{Direction, LatencyKind, Meter, Purpose, NETWORK_PREFIX};
use yahui_protocol::version::{ProtocolRanges, ProtocolVersions};
use yahui_protocol::{ApiErrorCode, Retry};

/// A watch a client holds on some machine, routed through one link.
pub struct ClientWatch {
    pub link: Weak<LinkConn>,
    pub source_watch_id: String,
}

/// A forwarded connection a client holds on some machine: the client's
/// stream id maps to the link's.
pub struct ClientStream {
    pub link: Weak<LinkConn>,
    pub link_stream: u64,
}

/// State of one `machines.watch` on a connection.
pub struct MachinesWatch {
    pub seq: u64,
    pub last: Value,
}

/// An authenticated client connection.
pub struct ClientShared {
    /// The owner on the local socket (no device: never revoked).
    pub local_owner: bool,
    pub conn_no: u64,
    /// Opaque, unique per connection; sent to sources in the caller envelope.
    pub client_id: String,
    pub device_id: String,
    pub permission: Permission,
    pub ranges: ProtocolRanges,
    pub negotiated: ProtocolVersions,
    /// The frame codec agreed in `session.hello` (`deflate`), on device
    /// connections whose client offered it; `None` on the owner's local
    /// socket. Frames after the hello's answer may then be compressed
    /// either way (`yahui_protocol::frame`).
    pub compression: Option<&'static str>,
    pub out: Arc<OutQueue>,
    kill: Notify,
    killed: AtomicBool,
    pub watches: Mutex<HashMap<String, ClientWatch>>,
    next_watch: AtomicU64,
    pub machine_watches: Mutex<HashMap<String, MachinesWatch>>,
    /// Open terminal views (shared with the writer).
    pub views: Arc<ClientViews>,
    /// Network Debug: this connection as the hub sees it.
    pub meter: Arc<Meter>,
    /// `local_socket` or `tls`.
    pub route: &'static str,
    pub opened: Instant,
    /// Network Debug watches of this connection (their update tasks).
    pub net_watches: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    /// A device on the network: where it connects from and to.
    pub remote: std::sync::OnceLock<Remote>,
    /// What the device last reported of its routes (`device.routes`).
    pub routes: Mutex<Value>,
    /// The managing hub whose registry copy admitted this device (a
    /// machine's own hub with several managers); unset for this hub's own
    /// devices and the owner. It decides which relay the device is told.
    pub manager: std::sync::OnceLock<String>,
    /// Forwarded connections by the client's stream id (`forward.connect`).
    pub streams: Mutex<HashMap<u64, ClientStream>>,
    /// The device as sources know it (`caller.device`).
    pub caller_device: std::sync::OnceLock<String>,
    /// Forwarded `DATA` the hub holds for this connection, either way
    /// (under the hub's budget; [`crate::budget`]).
    pub forward_budget: Arc<Budget>,
    /// Latency traces of this connection ([`crate::trace`]).
    pub traces: crate::trace::ClientTraces,
}

/// A device connection's addresses, for the owner's device list.
#[derive(Debug, Clone)]
pub struct Remote {
    pub peer: SocketAddr,
    /// The hub address the device dialled (its route: a LAN or Tailscale
    /// address, or a name that resolved to one).
    pub via: SocketAddr,
    pub since_unix: u64,
}

impl ClientShared {
    pub fn is_killed(&self) -> bool {
        self.killed.load(Ordering::SeqCst)
    }

    /// Disconnects at once (revocation, overflow, shutdown). Never blocks
    /// and takes no lock besides the queue's.
    pub fn kill(&self, why: &str) {
        if !self.killed.swap(true, Ordering::SeqCst) {
            info!(client = %self.client_id, device = %self.device_id, "disconnecting client: {why}");
        }
        self.out.abort();
        self.kill.notify_one();
    }

    pub fn new_watch_id(&self) -> String {
        format!("w{}", self.next_watch.fetch_add(1, Ordering::Relaxed))
    }

    pub fn push_bytes(&self, bytes: Vec<u8>, purpose: Purpose) {
        let len = bytes.len();
        if !self.out.push(bytes, purpose) && self.out.overflowed() && !self.is_killed() {
            warn!(client = %self.client_id, len, "client is not reading; its queue is full");
            self.kill("outbound queue overflow");
        }
    }

    pub fn push_value(&self, v: &Value, purpose: Purpose) {
        self.push_bytes(serde_json::to_vec(v).expect("serializes"), purpose);
    }

    /// A response the hub makes (also for a forwarded request whose link
    /// failed it): with `timing.hub` when the request was traced.
    pub fn respond(&self, id: &Value, outcome: Result<Value, RpcError>, purpose: Purpose) {
        let mut v = crate::link::response_value(id, outcome);
        self.traces.time_response(&mut v, None);
        self.push_value(&v, purpose);
    }

    /// Queues a forward stream frame for this client (`held`: the bytes
    /// charged for it, released once written).
    pub fn push_stream(&self, frame: Vec<u8>, held: Option<Held>) -> bool {
        self.out.push_stream(frame, held)
    }
}

fn unauthorized(msg: &str) -> RpcError {
    biz_error(ApiErrorCode::Unauthorized, msg, Retry::UserAction)
}

/// Serves one accepted TCP connection until it ends: mutual TLS (the
/// device proves it holds its key), then either a pairing claim or a paired
/// device's hello.
pub async fn serve(hub: Arc<Hub>, tcp: TcpStream, peer: SocketAddr) {
    let _ = tcp.set_nodelay(true);
    let Ok(local) = tcp.local_addr() else { return };
    serve_secure(hub, tcp, peer, local, false, None).await
}

/// Serves one session the relay spliced to this hub (step 3): the same
/// channel and rules as on TCP; the relay only carried the TLS records.
pub async fn serve_relayed(hub: Arc<Hub>, stream: yahui_relay::WsStream) {
    let none: SocketAddr = (std::net::Ipv4Addr::UNSPECIFIED, 0).into();
    serve_secure(hub, stream, none, none, true, None).await
}

/// Serves the one session of pairing window `window`'s relay rendezvous:
/// the same TLS, then only a claim of that window, which waits for the
/// owner's approval (docs 02.08 "Pairing through the relay").
pub async fn serve_relayed_pairing(hub: Arc<Hub>, stream: yahui_relay::WsStream, window: String) {
    let none: SocketAddr = (std::net::Ipv4Addr::UNSPECIFIED, 0).into();
    serve_secure(hub, stream, none, none, true, Some(window)).await
}

async fn serve_secure<S>(
    hub: Arc<Hub>,
    io: S,
    peer: SocketAddr,
    local: SocketAddr,
    relayed: bool,
    pairing: Option<String>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // Admission before reading a byte: too many failures from this address
    // lately, or too many connections not authenticated yet: dropped.
    // (Relayed sessions all count as one address, 0.0.0.0.)
    let Some(ticket) = hub.admit(peer.ip()) else {
        debug!(%peer, "connection refused before the handshake (limits)");
        return;
    };
    let limit = hub.config().handshake_timeout;
    // A key the hub does not admit fails inside the handshake (the
    // verifier's `KeyGate`): no application data is ever exchanged.
    let tls = match tokio::time::timeout(limit, hub.acceptor().accept(io)).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            debug!(%peer, error = %e, "TLS handshake failed");
            hub.note_failure(peer.ip());
            return;
        }
        Err(_) => {
            debug!(%peer, "TLS handshake timed out");
            hub.note_failure(peer.ip());
            return;
        }
    };
    let device_key = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .and_then(|c| crate::tls::spki_of(c.as_ref()));
    let Some(device_key) = device_key else {
        debug!(%peer, "no device certificate");
        return;
    };
    serve_stream(
        hub,
        tls,
        Peer::Tcp {
            peer,
            local,
            device_key,
            relayed,
            pairing,
        },
        Some(ticket),
    )
    .await
}

/// Serves one connection to the owner's local socket: no TLS; only a
/// process of the hub's own OS user is served (crate::local).
pub async fn serve_local(hub: Arc<Hub>, stream: tokio::net::UnixStream) {
    let peer = match crate::local::peer_of(&stream) {
        Ok(p) => p,
        Err(why) => {
            warn!("local socket: connection refused: {why}");
            return;
        }
    };
    serve_stream(hub, stream, peer, None).await
}

async fn serve_stream<S>(
    hub: Arc<Hub>,
    stream: S,
    peer: Peer,
    ticket: Option<crate::owner::AdmissionTicket>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let (mut rd, mut wr) = tokio::io::split(stream);
    let out = Arc::new(OutQueue::new(hub.config().client_queue_bytes));
    let views = Arc::new(ClientViews::default());
    // Request latency of this link is the client's to measure (round trips).
    let meter = Arc::new(Meter::new(LatencyKind::None));
    let writer = {
        let out = out.clone();
        let views = views.clone();
        let meter = meter.clone();
        tokio::spawn(async move {
            write_loop(&out, &views, &mut wr, &meter).await;
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut wr).await;
        })
    };

    // Before a successful hello, everything is refused.
    let first_frame = if ticket.is_some() {
        hub.config().handshake_timeout
    } else {
        Duration::from_secs(10)
    };
    let fail = |hub: &Hub| {
        if let Peer::Tcp { peer, .. } = &peer {
            hub.note_failure(peer.ip());
        }
    };
    let hello = tokio::time::timeout(first_frame, read_frame(&mut rd)).await;
    let frame = match hello {
        Ok(Ok(Some(f))) => f,
        _ => {
            fail(&hub);
            out.close();
            let _ = writer.await;
            return;
        }
    };
    meter.record(Direction::In, Purpose::Other, HEADER_LEN + frame.len());
    // A device pairing: one claim, one answer, then the connection ends
    // (the device connects again with its hello).
    match hub.claim_if_pairing(&frame, &peer) {
        Some(ClaimOutcome::Reply(reply)) => {
            if serde_json::from_slice::<Value>(&reply).is_ok_and(|v| v.get("error").is_some()) {
                fail(&hub);
            }
            out.push(reply, Purpose::Other);
            out.close();
            let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
            return;
        }
        Some(ClaimOutcome::Approval(mut wait)) => {
            // A claim through the relay: the device hears that it waits
            // for the owner (the phone: "Waiting for approval on your
            // Mac"), the owner's sheet shows who asks; the answer follows
            // the owner's decision, or a decline after the timeout or once
            // the device left.
            out.push(wait.pending_notification(), Purpose::Other);
            let limit = hub.config().pairing_approval_timeout;
            let verdict = tokio::select! {
                d = &mut wait.decision => match d {
                    Ok(true) => Ok(()),
                    _ => Err("declined"),
                },
                _ = tokio::time::sleep(limit) => Err("timeout"),
                _ = read_frame(&mut rd) => Err("device_gone"),
            };
            let reply = hub.finish_pending_claim(wait, verdict);
            out.push(reply, Purpose::Other);
            out.close();
            let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
            return;
        }
        None => {}
    }
    // The relay rendezvous of a pairing window carries its claim, nothing
    // else (a paired device uses the hub's ordinary relay id).
    if matches!(
        &peer,
        Peer::Tcp {
            pairing: Some(_),
            ..
        }
    ) {
        fail(&hub);
        let id = serde_json::from_slice::<Value>(&frame)
            .ok()
            .and_then(|v| v.get("id").cloned())
            .unwrap_or(Value::Null);
        out.push(
            hello_refusal(&id, "This connection is for pairing only."),
            Purpose::Other,
        );
        out.close();
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
        return;
    }
    let shared = match hub.authenticate(&frame, &peer, out.clone(), views, meter.clone()) {
        Ok((shared, reply)) => {
            shared.push_bytes(reply, Purpose::Other);
            // Compressed frames from the one after the hello's answer.
            if shared.compression.is_some() {
                shared.out.compress_from_now();
            }
            shared
        }
        Err(reply) => {
            fail(&hub);
            out.push(reply, Purpose::Other);
            out.close();
            let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
            return;
        }
    };
    // Authenticated: no longer counted against the unauthenticated limits.
    drop(ticket);
    hub.register_client(&shared);

    loop {
        let frame = tokio::select! {
            f = read_frame(&mut rd) => f,
            _ = shared.kill.notified() => break,
        };
        let f = match frame {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                debug!(client = %shared.client_id, error = %e, "read failed");
                break;
            }
        };
        // A compressed frame is counted as it came and handled as the
        // payload it carries.
        let wire = HEADER_LEN + f.len();
        let f = if shared.compression.is_some() && is_compressed(&f) {
            match decompress_payload(f) {
                Ok(p) => p,
                Err(e) => {
                    debug!(client = %shared.client_id, error = %e, "bad compressed frame");
                    break;
                }
            }
        } else {
            f
        };
        if yahui_protocol::forward::is_stream_frame(&f) {
            shared.meter.record(Direction::In, Purpose::Forward, wire);
            hub.stream_from_client(&shared, f);
            // At the cap: this side is not read until the queued bytes
            // (towards its machines, or towards it) are written out.
            if shared.forward_budget.full() {
                tokio::select! {
                    _ = shared.forward_budget.room() => {}
                    _ = shared.kill.notified() => break,
                }
            }
        } else {
            match serde_json::from_slice::<Value>(&f) {
                Ok(v) => {
                    let purpose = Purpose::of_message(&v).unwrap_or(Purpose::Other);
                    shared.meter.record(Direction::In, purpose, wire);
                    handle(&hub, &shared, v, purpose)
                }
                Err(e) => {
                    shared.meter.record(Direction::In, Purpose::Other, wire);
                    shared.respond(
                        &Value::Null,
                        Err(RpcError {
                            code: PARSE_ERROR,
                            message: format!("parse error: {e}"),
                            data: None,
                        }),
                        Purpose::Other,
                    )
                }
            }
        }
        if shared.is_killed() {
            break;
        }
    }
    hub.unregister_client(&shared);
    if shared.is_killed() {
        writer.abort();
    } else {
        shared.out.close();
        let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
    }
    debug!(client = %shared.client_id, "connection closed");
}

/// Forward stream frames written per writer round at most (bytes).
const STREAM_BATCH_BYTES: usize = 256 * 1024;

/// Writes the connection's queue first, then one terminal notification,
/// then a batch of forward stream frames, and repeats until the queue is
/// closed and drained. Queued payloads come out of the queue as they go on
/// the wire; terminal notifications are compressed here when the queue
/// compresses; stream frames never are. Every frame is counted as written.
async fn write_loop<W: tokio::io::AsyncWrite + Unpin>(
    out: &OutQueue,
    views: &ClientViews,
    wr: &mut W,
    meter: &Meter,
) {
    loop {
        let mut wrote = false;
        while let Some((p, purpose)) = out.try_pop() {
            if write_frame(wr, &p).await.is_err() {
                return;
            }
            meter.record(Direction::Out, purpose, HEADER_LEN + p.len());
            wrote = true;
        }
        if let Some(t) = views.pop_one() {
            // Anything queued before this notification (e.g. the
            // `terminal.view.open` response of its view) goes first.
            while let Some((p, purpose)) = out.try_pop() {
                if write_frame(wr, &p).await.is_err() {
                    return;
                }
                meter.record(Direction::Out, purpose, HEADER_LEN + p.len());
            }
            let t = match out.compressing().then(|| compress_payload(&t)).flatten() {
                Some(c) => c,
                None => t,
            };
            if write_frame(wr, &t).await.is_err() {
                return;
            }
            meter.record(
                Direction::Out,
                Purpose::TerminalOutput,
                HEADER_LEN + t.len(),
            );
            wrote = true;
        }
        // Forwarded bytes last, a bounded batch per round.
        let mut batch = 0;
        while batch < STREAM_BATCH_BYTES {
            let Some((f, held)) = out.try_pop_stream() else {
                break;
            };
            if write_frame(wr, &f).await.is_err() {
                return;
            }
            drop(held);
            meter.record(Direction::Out, Purpose::Forward, HEADER_LEN + f.len());
            batch += f.len();
            wrote = true;
        }
        if !wrote {
            if out.is_done() {
                return;
            }
            out.wait().await;
        }
    }
}

fn handle(hub: &Arc<Hub>, c: &Arc<ClientShared>, v: Value, purpose: Purpose) {
    let has_id = v.get("id").is_some();
    let Some(method) = v.get("method").and_then(Value::as_str).map(str::to_owned) else {
        return; // a response from the client: nothing to do
    };
    if !has_id {
        return; // client notifications carry nothing the hub acts on
    }
    let id = v["id"].clone();
    c.traces.arrive(&v);
    if method == SESSION_HELLO {
        c.respond(
            &id,
            Err(RpcError {
                code: INVALID_REQUEST,
                message: "session.hello was already sent on this connection".into(),
                data: None,
            }),
            purpose,
        );
        return;
    }
    if method.starts_with(NETWORK_PREFIX) {
        crate::netdebug::handle(hub, c, &method, v);
        return;
    }
    if method.starts_with(crate::trace::TRACE_PREFIX) {
        crate::trace::handle(hub, c, &method, v);
        return;
    }
    if let Some(outcome) = hub.owner_method(c, &method, &v) {
        c.respond(&id, outcome, purpose);
        return;
    }
    if let Err(e) = hub.dispatch(c, &method, v, purpose) {
        c.respond(&id, Err(e), purpose);
    }
}

pub(crate) fn hello_refusal(id: &Value, msg: &str) -> Vec<u8> {
    response(id, Err(unauthorized(msg)))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn new_shared(
    local_owner: bool,
    conn_no: u64,
    client_id: String,
    device_id: String,
    permission: Permission,
    ranges: ProtocolRanges,
    negotiated: ProtocolVersions,
    out: Arc<OutQueue>,
    views: Arc<ClientViews>,
    meter: Arc<Meter>,
    route: &'static str,
    forward_budget: Arc<Budget>,
) -> ClientShared {
    ClientShared {
        local_owner,
        conn_no,
        client_id,
        device_id,
        permission,
        ranges,
        negotiated,
        compression: None,
        out,
        kill: Notify::new(),
        killed: AtomicBool::new(false),
        watches: Mutex::new(HashMap::new()),
        next_watch: AtomicU64::new(1),
        machine_watches: Mutex::new(HashMap::new()),
        views,
        meter,
        route,
        opened: Instant::now(),
        net_watches: Mutex::new(HashMap::new()),
        remote: std::sync::OnceLock::new(),
        routes: Mutex::new(Value::Array(Vec::new())),
        manager: std::sync::OnceLock::new(),
        caller_device: std::sync::OnceLock::new(),
        streams: Mutex::new(HashMap::new()),
        forward_budget,
        traces: Default::default(),
    }
}

pub(crate) fn hello_refusal_code(
    id: &Value,
    code: ApiErrorCode,
    msg: &str,
    reason: &str,
) -> Vec<u8> {
    let mut e = yahui_protocol::ApiError::new(code, msg, Retry::UserAction);
    let mut d = serde_json::Map::new();
    d.insert("reason".into(), Value::from(reason));
    e.details = Some(d);
    response(id, Err(RpcError::business(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{ClientView, TermLimits, ViewQueue};
    use base64::Engine;
    use serde_json::json;
    use yahui_protocol::frame::{decompress_payload, is_compressed, FrameDecoder};
    use yahui_protocol::network::LatencyKind;

    /// A fixture of the protocol crate, compact as a sender writes it.
    fn fixture(rel: &str) -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../yahui-protocol/tests/fixtures")
            .join(rel);
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    /// A device connection that agreed compression: the hello's answer goes
    /// out as it is, a conversation snapshot (the fixture) and a terminal
    /// screen go out compressed, a forwarded stream frame as it is, and
    /// Network Debug counts the bytes as written.
    #[tokio::test]
    async fn a_compressing_connection_writes_snapshots_compressed_and_counts_wire_bytes() {
        let out = Arc::new(OutQueue::new(4 << 20));
        let views = Arc::new(ClientViews::default());
        let meter = Meter::new(LatencyKind::None);
        let hello = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": "hello", "result": {
            "gateway_id": "gw_aaaaaaaaaaaaaaaa", "compression": "deflate",
            "capabilities": ["machines.watch", "catalog.read", "catalog.watch", "terminal.view",
                             "agent.watch", "agent.history", "agent.content.read"],
            "addresses": ["192.0.2.4:7443", "machine-a.local:7443"]}}))
        .unwrap();
        assert!(hello.len() >= yahui_protocol::frame::COMPRESS_MIN);
        out.push(hello.clone(), Purpose::Other);
        out.compress_from_now();

        let snapshot = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": "r2", "result": {
            "watch_id": "w1", "snapshot": fixture("agent/conversation_snapshot.json")}}))
        .unwrap();
        out.push(snapshot.clone(), Purpose::Agent);

        let screen: String = (0..40)
            .map(|i| format!("\x1b[1;32m   Compiling\x1b[0m crate-{i} v0.1.{i} (/home/dev/src/crate-{i})\r\n"))
            .collect();
        let params = json!({"view_id": "tv_x", "sequence": "1", "source_epoch": "e1", "reset": false,
            "events": [{"type": "output", "terminal_id": "t1", "kind": "full", "cols": 80, "rows": 40,
                        "data": base64::engine::general_purpose::STANDARD.encode(screen)}]});
        let note = serde_json::to_vec(
            &json!({"jsonrpc": "2.0", "method": "terminal.view.event", "params": params}),
        )
        .unwrap();
        let queue = Arc::new(ViewQueue::new(
            "tv_x".into(),
            "e1".into(),
            TermLimits::default(),
            out.clone(),
        ));
        assert!(views.add(
            "tv_x".into(),
            ClientView {
                link: Weak::new(),
                queue: queue.clone()
            }
        ));
        queue.push(&params, note.clone());

        let mut stream = vec![0u8, 1, 0, 0, 0, 0, 0, 0, 0, 7];
        stream.extend(std::iter::repeat_n(b'a', 2048));
        assert!(out.push_stream(stream.clone(), None));
        out.close();

        let (mut wr, mut rd) = tokio::io::duplex(8 << 20);
        write_loop(&out, &views, &mut wr, &meter).await;
        drop(wr);
        let mut bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut rd, &mut bytes)
            .await
            .unwrap();
        let mut d = FrameDecoder::new();
        d.push(&bytes);
        let frames: Vec<Vec<u8>> = std::iter::from_fn(|| d.next_frame().unwrap()).collect();
        assert_eq!(frames.len(), 4);

        assert_eq!(frames[0], hello, "the hello's answer is never compressed");
        assert!(is_compressed(&frames[1]));
        assert!(
            frames[1].len() * 10 <= snapshot.len() * 4,
            "conversation snapshot: {} -> {} bytes",
            snapshot.len(),
            frames[1].len()
        );
        assert_eq!(decompress_payload(frames[1].clone()).unwrap(), snapshot);
        assert!(is_compressed(&frames[2]));
        assert!(frames[2].len() < note.len());
        assert_eq!(decompress_payload(frames[2].clone()).unwrap(), note);
        assert_eq!(frames[3], stream, "stream frames are never compressed");

        let counted: u64 = meter.snapshot().purposes.iter().map(|p| p.out.bytes).sum();
        assert_eq!(counted as usize, bytes.len());
    }

    /// No compression agreed (an older client, the owner's socket):
    /// everything goes out as it was queued.
    #[tokio::test]
    async fn a_connection_without_compression_writes_frames_as_queued() {
        let out = Arc::new(OutQueue::new(4 << 20));
        let views = Arc::new(ClientViews::default());
        let meter = Meter::new(LatencyKind::None);
        let snapshot = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": "r2", "result": {
            "watch_id": "w1", "snapshot": fixture("agent/conversation_snapshot.json")}}))
        .unwrap();
        out.push(snapshot.clone(), Purpose::Agent);
        out.close();
        let (mut wr, mut rd) = tokio::io::duplex(8 << 20);
        write_loop(&out, &views, &mut wr, &meter).await;
        drop(wr);
        let mut bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut rd, &mut bytes)
            .await
            .unwrap();
        assert_eq!(&bytes[HEADER_LEN..], &snapshot[..]);
    }
}
