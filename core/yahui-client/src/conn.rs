//! One authenticated connection to one hub: mutual TLS (the hub pinned by
//! its certificate fingerprint, this device by its key; [`crate::device`]),
//! `session.hello`, concurrent requests and a stream of notifications
//! (arch §5.1). A hub with several addresses is dialled on all of them,
//! staggered, and the first that completes wins ([`Connection::connect`]).

use crate::device::{hub_server_name, DeviceKey};
use crate::invite::Invite;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpSocket;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use yahui_protocol::forward::pump::{FrameSink, Pump};
use yahui_protocol::frame::{
    compress_payload, decompress_payload, encode_frame, is_compressed, DEFLATE, HEADER_LEN,
    MAX_FRAME_LEN,
};
use yahui_protocol::jsonrpc::RpcError;
use yahui_protocol::network::{Direction, LatencyKind, Meter, Purpose, NETWORK_UPDATE};
use yahui_protocol::version::{supported_ranges, ProtocolRanges};
use yahui_protocol::ApiError;

use crate::trace::{ReqSlot, Tracer};
use crate::wire::{Counted, WireCount};

/// Lowercase hex SHA-256.
pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A TCP connection to `addr` (`host:port`; every address a name resolves
/// to is tried in turn).
pub(crate) async fn dial_tcp(
    addr: &str,
    recv_buffer: Option<u32>,
) -> Result<tokio::net::TcpStream, ConnectError> {
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host(addr)
        .await
        .map_err(|e| ConnectError::Io(format!("{addr}: {e}")))?
        .collect();
    let mut last = ConnectError::Io(format!("{addr}: no address"));
    for sa in addrs {
        let sock = if sa.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|e| ConnectError::Io(e.to_string()))?;
        if let Some(n) = recv_buffer {
            let _ = sock.set_recv_buffer_size(n);
        }
        match sock.connect(sa).await {
            Ok(tcp) => {
                let _ = tcp.set_nodelay(true);
                return Ok(tcp);
            }
            Err(e) => last = ConnectError::Io(format!("{addr}: {e}")),
        }
    }
    Err(last)
}

/// A raw TLS stream to a hub address with the pinned certificate and this
/// device's key, without `session.hello` (pairing, protocol-level tests).
pub async fn connect_tls(
    addr: &str,
    cert_sha256: &str,
    key: &DeviceKey,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, ConnectError> {
    let tcp = dial_tcp(addr, None).await?;
    tls_over(tcp, cert_sha256, key).await
}

/// The same TLS over any byte stream (a relayed one, step 3).
pub async fn tls_over<S>(
    io: S,
    cert_sha256: &str,
    key: &DeviceKey,
) -> Result<tokio_rustls::client::TlsStream<S>, ConnectError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let connector =
        crate::device::connector(cert_sha256, key).map_err(|e| ConnectError::Key(e.0))?;
    connector
        .connect(hub_server_name(), io)
        .await
        .map_err(|e| ConnectError::Tls(e.to_string()))
}

/// A relayed byte stream to the hub at relay address `addr` with the
/// invite's relay credential (step 3).
pub(crate) async fn dial_relay(
    relay: Option<&yahui_protocol::pairing::RelayInfo>,
    addr: &str,
    batching: yahui_relay::Batching,
) -> Result<yahui_relay::WsStream, ConnectError> {
    let (url, id) = yahui_relay::parse_address(addr)
        .ok_or_else(|| ConnectError::Io(format!("not a relay address: {addr}")))?;
    let token = relay
        .filter(|r| r.url == url)
        .map(|r| r.token.clone())
        .ok_or_else(|| ConnectError::Relay(yahui_relay::RelayError::Unauthorized))?;
    let cfg = yahui_relay::RelayConfig {
        url: url.to_owned(),
        token,
    };
    yahui_relay::dial(&cfg, id, batching)
        .await
        .map_err(ConnectError::Relay)
}

/// The path of a local-socket address (`unix:/path/to/hub.sock`): the
/// owner's hub on this computer, reached without TLS or a key.
pub fn local_socket(addr: &str) -> Option<&str> {
    addr.strip_prefix("unix:").filter(|p| !p.is_empty())
}
/// Options of one connection.
#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// Protocol ranges offered in `session.hello`.
    pub ranges: ProtocolRanges,
    /// Per address: TCP connect + TLS + hello.
    pub timeout: Duration,
    /// Socket receive buffer (tests use a small one to play a slow reader).
    pub recv_buffer: Option<u32>,
    pub platform: String,
    /// Delay between starting two address candidates of one hub (the
    /// preferred one starts first; whichever completes first wins).
    pub stagger: Duration,
    /// Step 3: a relay candidate starts only after this long, or as soon
    /// as every direct candidate has failed (direct routes always win).
    pub relay_delay: Duration,
    /// Step 3: the hub's last connection went through the relay, so the
    /// relay candidate starts first and at once (the route that worked
    /// last goes first, as the address that worked last does); the direct
    /// addresses follow it, staggered, and whichever completes first wins.
    pub relay_first: bool,
    /// Writes `machines.watch` right after `session.hello`, without
    /// waiting for the hello's answer (the hub reads a connection's frames
    /// in order): the machine list comes one round trip sooner. Its answer
    /// is [`Connection::take_machines_watch`].
    pub watch_machines: bool,
    /// While connected through the relay, how often the direct addresses
    /// are tried again (a success moves the connection back).
    pub direct_probe: Duration,
    /// Coalescing of relayed writes (fewer relay messages).
    pub relay_batching: yahui_relay::Batching,
    /// Offers compressed frames in `session.hello` (`deflate`); the hub
    /// decides (none on its local socket). Off: every frame goes as it is.
    pub compression: bool,
    /// Latency traces ([`crate::trace`]): a client's connections share its
    /// tracer. Off by default.
    pub tracer: crate::trace::Tracer,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        ConnectOptions {
            ranges: supported_ranges(),
            timeout: Duration::from_secs(5),
            recv_buffer: None,
            platform: "yahui-client".into(),
            stagger: Duration::from_millis(250),
            relay_delay: Duration::from_millis(1500),
            relay_first: false,
            watch_machines: false,
            direct_probe: Duration::from_secs(20),
            relay_batching: yahui_relay::Batching::default(),
            compression: true,
            tracer: crate::trace::Tracer::default(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("{0}")]
    Io(String),
    #[error("TLS: {0}")]
    Tls(String),
    /// The hub refused the hello (unknown or revoked device, ...).
    #[error("hub refused session.hello: {0}")]
    Refused(RpcError),
    #[error("connected to gateway {got}, but the invite is for {expected}")]
    WrongGateway { expected: String, got: String },
    #[error("no address in the invite")]
    NoAddress,
    /// The stored device key cannot be used.
    #[error("device key: {0}")]
    Key(String),
    /// The hub refused this device's key during the TLS handshake: it is
    /// not paired there (and no pairing code is open).
    #[error("this device is not accepted: {0}")]
    NotAccepted(String),
    /// The relay did not carry the connection (step 3): its credential
    /// was refused, the hub is not on it, or it is over its quota.
    #[error("relay: {0}")]
    Relay(yahui_relay::RelayError),
}

impl ConnectError {
    /// Whether every other address of the same hub would fail the same
    /// way (the hub itself answered).
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            ConnectError::Refused(_)
                | ConnectError::WrongGateway { .. }
                | ConnectError::Key(_)
                | ConnectError::NotAccepted(_)
        )
    }

    /// Whether the TLS handshake failed in a way that suggests a different
    /// server answered on that address (its certificate is not the pinned one).
    pub fn is_identity_mismatch(&self) -> bool {
        matches!(self, ConnectError::Tls(m) if m.contains("invalid peer certificate"))
    }

    /// A read error of the first answer: a TLS alert there means the hub
    /// refused this device's key in the handshake.
    pub(crate) fn from_read(e: std::io::Error) -> ConnectError {
        let m = e.to_string();
        if m.contains("alert") {
            ConnectError::NotAccepted(m)
        } else {
            ConnectError::Io(m)
        }
    }
}

impl ConnectError {
    pub fn api(&self) -> Option<ApiError> {
        match self {
            ConnectError::Refused(e) => e.api_error(),
            _ => None,
        }
    }
}

/// A request failed.
#[derive(Debug, Clone, thiserror::Error)]
pub enum CallError {
    #[error("{0}")]
    Rpc(RpcError),
    /// The connection ended before the response.
    #[error("connection closed")]
    Closed,
    /// No answer within the request's limit ([`REQUEST_TIMEOUT`] by
    /// default): reported as a retryable `runtime_offline`, never left
    /// pending. Whether to repeat it is the caller's (only idempotent
    /// requests are repeated by the library).
    #[error("no answer within {0:?}")]
    Timeout(Duration),
}

/// The default limit of a request ([`Connection::request`]): a backstop for
/// every protocol against an answer that never comes (a request lost
/// between a hub and a machine while its link was replaced). Generous: a
/// slow `files.read` range or a git operation stays well under it.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

impl CallError {
    pub fn api(&self) -> Option<ApiError> {
        match self {
            CallError::Rpc(e) => e.api_error(),
            CallError::Closed => None,
            CallError::Timeout(d) => Some(ApiError::new(
                yahui_protocol::error::ApiErrorCode::RuntimeOffline,
                format!("no answer from the machine within {} s", d.as_secs()),
                yahui_protocol::error::Retry::Safe,
            )),
        }
    }

    /// Business error code, if any.
    pub fn code(&self) -> Option<String> {
        self.api().map(|a| a.code.as_str().to_owned())
    }
}

/// The response of a request already written ([`Connection::start_request`]).
pub type PendingResponse =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, CallError>> + Send>>;

/// The response the reader delivers to `rx`.
fn answer(rx: oneshot::Receiver<Result<Value, RpcError>>) -> PendingResponse {
    Box::pin(async move {
        match rx.await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(CallError::Rpc(e)),
            Err(_) => Err(CallError::Closed),
        }
    })
}

/// A request awaiting its response: where the response goes, what the
/// request is for, when it was queued (its round trip, Network Debug) and
/// the latency trace it belongs to.
type PendingEntry = (
    oneshot::Sender<Result<Value, RpcError>>,
    Purpose,
    Instant,
    Option<ReqSlot>,
);
type Pending = Arc<Mutex<Option<HashMap<String, PendingEntry>>>>;
/// Forwarded connections carried by this connection, by stream id; `None`
/// once the connection ended.
type Streams = Arc<Mutex<Option<HashMap<u64, Pump>>>>;

/// Ends every stream of a connection that is gone.
fn end_streams(streams: &Streams) {
    let gone: Vec<Pump> = streams
        .lock()
        .unwrap()
        .take()
        .map(|m| m.into_values().collect())
        .unwrap_or_default();
    for p in gone {
        p.peer_gone("connection_lost");
    }
}

/// Where a stream's frames go: this connection's stream queue.
struct StreamSink(mpsc::UnboundedSender<Vec<u8>>);

impl FrameSink for StreamSink {
    fn send_frame(&self, frame: Vec<u8>) -> bool {
        self.0.send(frame).is_ok()
    }
}

/// One live connection. Dropping it closes the socket.
pub struct Connection {
    /// Frames to write, with the latency trace of the request they carry.
    out: mpsc::UnboundedSender<(Vec<u8>, Purpose, Option<ReqSlot>)>,
    pending: Pending,
    /// The client's latency tracer ([`crate::trace`]).
    tracer: Tracer,
    /// The hub's gateway id (where a trace's record goes).
    gateway: String,
    /// Network Debug: this link as the client sees it (round trips).
    meter: Arc<Meter>,
    /// `local_socket` or `tls`.
    route: &'static str,
    /// The address this connection was dialled on (`192.0.2.4:7443`, a
    /// name, or `unix:/path`).
    address: String,
    /// Its bytes on the wire since it was dialled ([`crate::wire`]).
    wire: Arc<WireCount>,
    /// A relay route: the device ↔ relay leg (heartbeat round trip).
    leg: Option<Arc<yahui_relay::Leg>>,
    connected_at: Instant,
    /// The latest `network.update` the hub pushed (Network Debug).
    net_updates: watch::Receiver<Option<Value>>,
    next: AtomicU64,
    /// The answer of the `machines.watch` written with the hello
    /// ([`ConnectOptions::watch_machines`]), until taken.
    machines_watch: Mutex<Option<PendingResponse>>,
    /// The hub's `session.hello` result.
    pub hello: Value,
    pause: watch::Sender<bool>,
    closed: watch::Receiver<bool>,
    closed_tx: Arc<watch::Sender<bool>>,
    tasks: Vec<JoinHandle<()>>,
    /// Forward stream frames to write (after the JSON queue).
    stream_tx: mpsc::UnboundedSender<Vec<u8>>,
    streams: Streams,
    next_stream: AtomicU64,
}

impl Drop for Connection {
    fn drop(&mut self) {
        end_streams(&self.streams);
        for t in &self.tasks {
            t.abort();
        }
    }
}

async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut h = [0u8; HEADER_LEN];
    match r.read_exact(&mut h).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(h) as usize;
    if len > MAX_FRAME_LEN {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "oversize frame",
        ));
    }
    let mut p = vec![0u8; len];
    r.read_exact(&mut p).await?;
    Ok(Some(p))
}

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, p: &[u8]) -> std::io::Result<()> {
    let f = encode_frame(p)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    w.write_all(&f).await?;
    w.flush().await
}

/// One attempt on one address.
pub type Attempt<T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, ConnectError>> + Send>>;

/// Tries `addresses` concurrently: the first at once and each next one
/// `stagger` later, or as soon as every running attempt has failed. Each
/// attempt gets `timeout`. The first success wins and the others are
/// dropped; an error that every address would give ([`ConnectError::is_final`])
/// ends the race. Otherwise the most telling error is returned: a hub
/// certificate that is not the pinned one before plain unreachability.
pub async fn race<T: Send + 'static>(
    addresses: &[String],
    stagger: Duration,
    timeout: Duration,
    attempt: impl Fn(String) -> Attempt<T>,
) -> Result<T, ConnectError> {
    race_with_relay(addresses, stagger, Duration::ZERO, false, timeout, attempt).await
}

/// [`race`] where relay candidates (`relay:` addresses, step 3) are held
/// back: one starts once `relay_delay` has passed since the race began,
/// or at once when nothing else is running. With `relay_first` (the last
/// connection went through the relay) the relay candidates go first and
/// the first starts at once; the direct ones follow, staggered. A relay
/// attempt gets twice the timeout (WebSocket + relay + TLS).
pub async fn race_with_relay<T: Send + 'static>(
    addresses: &[String],
    stagger: Duration,
    relay_delay: Duration,
    relay_first: bool,
    timeout: Duration,
    attempt: impl Fn(String) -> Attempt<T>,
) -> Result<T, ConnectError> {
    let began = tokio::time::Instant::now();
    let is_relay = |a: &String| crate::route::RouteKind::is_relay_address(a);
    // Direct candidates first, relays last; or the other way round.
    let mut pending: std::collections::VecDeque<String> = addresses
        .iter()
        .filter(|a| is_relay(a) == relay_first)
        .chain(addresses.iter().filter(|a| is_relay(a) != relay_first))
        .cloned()
        .collect();
    let relay_delay = if relay_first { Duration::ZERO } else { relay_delay };
    let mut set: tokio::task::JoinSet<Result<T, ConnectError>> = tokio::task::JoinSet::new();
    let mut last: Option<ConnectError> = None;
    let start = |set: &mut tokio::task::JoinSet<_>, addr: String| {
        let fut = attempt(addr.clone());
        let limit = if is_relay(&addr) {
            timeout * 2
        } else {
            timeout
        };
        set.spawn(async move {
            tokio::time::timeout(limit, fut)
                .await
                .unwrap_or_else(|_| Err(ConnectError::Io(format!("{addr}: timed out"))))
        });
    };
    match pending.pop_front() {
        Some(a) => start(&mut set, a),
        None => return Err(ConnectError::NoAddress),
    }
    loop {
        // The next candidate starts after the stagger; a relay one not
        // before `relay_delay`.
        let wait = match pending.front() {
            Some(a) if is_relay(a) => (began + relay_delay)
                .saturating_duration_since(tokio::time::Instant::now())
                .max(stagger),
            _ => stagger,
        };
        let next = tokio::time::sleep(wait);
        tokio::pin!(next);
        tokio::select! {
            j = set.join_next() => {
                match j {
                    Some(Ok(Ok(v))) => {
                        set.abort_all();
                        return Ok(v);
                    }
                    Some(Ok(Err(e))) if e.is_final() => {
                        set.abort_all();
                        return Err(e);
                    }
                    Some(Ok(Err(e))) => {
                        // The most telling error: a wrong certificate, then a
                        // relay's answer (over quota, credential refused),
                        // then plain unreachability.
                        let keep = last.as_ref().is_some_and(|l| {
                            l.is_identity_mismatch()
                                || (matches!(l, ConnectError::Relay(_))
                                    && !e.is_identity_mismatch())
                        });
                        if !keep {
                            last = Some(e);
                        }
                    }
                    Some(Err(_)) | None => {}
                }
                if set.is_empty() {
                    match pending.pop_front() {
                        Some(a) => start(&mut set, a),
                        None => return Err(last.unwrap_or(ConnectError::NoAddress)),
                    }
                }
            }
            _ = &mut next, if !pending.is_empty() => {
                if let Some(a) = pending.pop_front() {
                    start(&mut set, a);
                }
            }
        }
    }
}

impl Connection {
    /// Connects to the hub on whichever of its addresses completes first
    /// (see [`Connection::connect_metered`]).
    pub async fn connect(
        invite: &Invite,
        opts: &ConnectOptions,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        Self::connect_metered(invite, opts, Arc::new(Meter::new(LatencyKind::RoundTrip))).await
    }

    /// Dials the invite's addresses with [`race`]; the first connection to
    /// complete its hello wins. LAN, Tailscale and names are all just
    /// addresses here. Every frame is counted on `meter` (a client keeps one
    /// per hub across reconnects).
    pub async fn connect_metered(
        invite: &Invite,
        opts: &ConnectOptions,
        meter: Arc<Meter>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        Self::connect_wired(invite, opts, meter, WireCount::new()).await
    }

    /// [`Connection::connect_metered`] whose bytes on the wire are also
    /// counted on `wire` (a client keeps one per hub slot; [`crate::wire`]).
    pub async fn connect_wired(
        invite: &Invite,
        opts: &ConnectOptions,
        meter: Arc<Meter>,
        wire: Arc<WireCount>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        Self::connect_on(invite, &invite.candidates(), opts, meter, wire).await
    }

    /// Only the direct addresses (no relay): the probe that moves a
    /// relayed connection back to a direct one.
    pub async fn connect_direct(
        invite: &Invite,
        opts: &ConnectOptions,
        meter: Arc<Meter>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        Self::connect_direct_wired(invite, opts, meter, WireCount::new()).await
    }

    /// [`Connection::connect_direct`] counting its wire bytes on `wire`.
    pub async fn connect_direct_wired(
        invite: &Invite,
        opts: &ConnectOptions,
        meter: Arc<Meter>,
        wire: Arc<WireCount>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        Self::connect_on(invite, &invite.addresses, opts, meter, wire).await
    }

    async fn connect_on(
        invite: &Invite,
        candidates: &[String],
        opts: &ConnectOptions,
        meter: Arc<Meter>,
        wire: Arc<WireCount>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        let invite2 = invite.clone();
        let opts2 = opts.clone();
        race_with_relay(
            candidates,
            opts.stagger,
            opts.relay_delay,
            opts.relay_first,
            opts.timeout,
            move |addr| {
                let invite = invite2.clone();
                let opts = opts2.clone();
                let meter = meter.clone();
                let wire = wire.clone();
                Box::pin(
                    async move { Self::connect_addr(&invite, &addr, &opts, meter, wire).await },
                )
            },
        )
        .await
    }

    async fn connect_addr(
        invite: &Invite,
        addr: &str,
        opts: &ConnectOptions,
        meter: Arc<Meter>,
        slot_wire: Arc<WireCount>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError> {
        // This connection's bytes on the wire (since it was dialled), also
        // added to the slot's (since the client started).
        let wire = WireCount::new();
        let counts = vec![wire.clone(), slot_wire];
        if let Some(path) = local_socket(addr) {
            // The owner's local socket: no TLS, no key (the hub checks the
            // peer's OS user; yahui-hub `local`).
            let unix = tokio::net::UnixStream::connect(path)
                .await
                .map_err(|e| ConnectError::Io(format!("{path}: {e}")))?;
            let unix = Counted::new(unix, counts);
            return Self::handshake(invite, unix, opts, meter, "local_socket", addr, wire, None)
                .await;
        }
        let key = DeviceKey::from_base64(&invite.device_key).map_err(|e| ConnectError::Key(e.0))?;
        let connector = crate::device::connector(&invite.cert_sha256, &key)
            .map_err(|e| ConnectError::Key(e.0))?;
        if crate::route::RouteKind::is_relay_address(addr) {
            // Step 3: the same TLS (pinned hub, this device's key) inside a
            // relayed WebSocket; the relay sees only TLS records.
            let ws = dial_relay(invite.relay.as_ref(), addr, opts.relay_batching).await?;
            let leg = ws.leg();
            let tls = connector
                .connect(hub_server_name(), Counted::new(ws, counts))
                .await
                .map_err(|e| ConnectError::Tls(e.to_string()))?;
            return Self::handshake(invite, tls, opts, meter, "relay", addr, wire, Some(leg)).await;
        }
        let tcp = dial_tcp(addr, opts.recv_buffer).await?;
        let tls = connector
            .connect(hub_server_name(), Counted::new(tcp, counts))
            .await
            .map_err(|e| ConnectError::Tls(e.to_string()))?;
        Self::handshake(invite, tls, opts, meter, "tls", addr, wire, None).await
    }

    /// `session.hello` on an established stream, then the reader and writer tasks.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn handshake<S>(
        invite: &Invite,
        stream: S,
        opts: &ConnectOptions,
        meter: Arc<Meter>,
        route: &'static str,
        address: &str,
        wire: Arc<WireCount>,
        leg: Option<Arc<yahui_relay::Leg>>,
    ) -> Result<(Arc<Connection>, mpsc::UnboundedReceiver<Value>), ConnectError>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (mut rd, mut wr) = tokio::io::split(stream);

        let mut hello = json!({"jsonrpc": "2.0", "id": "hello", "method": "session.hello", "params": {
            "protocols": opts.ranges,
            "device_id": invite.device_id,
            "client": {"platform": opts.platform, "version": env!("CARGO_PKG_VERSION")},
        }});
        if opts.compression {
            hello["params"]["compression"] = json!([DEFLATE]);
        }
        let tracer = opts.tracer.clone();
        let hello_trace = tracer.request(&invite.gateway_id, route, "session.hello", &hello["params"]);
        if let Some(s) = &hello_trace {
            hello["trace"] = json!(s.id());
        }
        let hello_bytes = serde_json::to_vec(&hello).unwrap();
        let hello_at = Instant::now();
        write_frame(&mut wr, &hello_bytes)
            .await
            .map_err(|e| ConnectError::Io(e.to_string()))?;
        if let Some(s) = &hello_trace {
            tracer.written(s, HEADER_LEN + hello_bytes.len());
        }
        meter.record(
            Direction::Out,
            Purpose::Other,
            HEADER_LEN + hello_bytes.len(),
        );
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        let next = AtomicU64::new(1);
        // `machines.watch` in the same flight as the hello: the hub handles a
        // connection's frames in order, so it answers the hello first and then
        // this, one round trip sooner than asking after the hello's answer
        // (dropped with the connection when the hello is refused).
        let machines_watch = if opts.watch_machines {
            let id = format!("r{}", next.fetch_add(1, Ordering::Relaxed));
            let params = json!({});
            let purpose = Purpose::of_method("machines.watch", &params);
            let (tx, rx) = oneshot::channel();
            let slot = tracer.request(&invite.gateway_id, route, "machines.watch", &params);
            if let Some(map) = pending.lock().unwrap().as_mut() {
                map.insert(id.clone(), (tx, purpose, Instant::now(), slot.clone()));
            }
            let mut req = json!({"jsonrpc": "2.0", "id": id, "method": "machines.watch", "params": params});
            if let Some(s) = &slot {
                req["trace"] = json!(s.id());
            }
            let b = serde_json::to_vec(&req).unwrap();
            write_frame(&mut wr, &b)
                .await
                .map_err(|e| ConnectError::Io(e.to_string()))?;
            meter.record(Direction::Out, purpose, HEADER_LEN + b.len());
            if let Some(s) = &slot {
                tracer.written(s, HEADER_LEN + b.len());
            }
            Some(answer(rx))
        } else {
            None
        };
        let reply = loop {
            let f = read_frame(&mut rd)
                .await
                .map_err(ConnectError::from_read)?
                .ok_or_else(|| ConnectError::Io("closed during session.hello".into()))?;
            meter.record(Direction::In, Purpose::Other, HEADER_LEN + f.len());
            let v: Value =
                serde_json::from_slice(&f).map_err(|e| ConnectError::Io(e.to_string()))?;
            if v.get("method").is_none() {
                if let Some(s) = &hello_trace {
                    tracer.answered(s, &v, HEADER_LEN + f.len());
                }
                break v;
            }
        };
        meter.request(
            Purpose::Other,
            hello_at.elapsed(),
            reply.get("error").is_some(),
        );
        if let Some(e) = reply.get("error") {
            let e: RpcError = serde_json::from_value(e.clone())
                .map_err(|e| ConnectError::Io(format!("bad error object: {e}")))?;
            return Err(ConnectError::Refused(e));
        }
        let hello = reply.get("result").cloned().unwrap_or(Value::Null);
        let got = hello["gateway_id"].as_str().unwrap_or_default().to_owned();
        if got != invite.gateway_id {
            return Err(ConnectError::WrongGateway {
                expected: invite.gateway_id.clone(),
                got,
            });
        }
        // The hub agreed compressed frames: from here on both sides may
        // send them (a hub that does not know them says nothing).
        let compress = opts.compression && hello["compression"].as_str() == Some(DEFLATE);

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<(Vec<u8>, Purpose, Option<ReqSlot>)>();
        let (stream_tx, mut stream_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let streams: Streams = Arc::new(Mutex::new(Some(HashMap::new())));
        let (net_tx, net_rx) = watch::channel::<Option<Value>>(None);
        let (note_tx, note_rx) = mpsc::unbounded_channel::<Value>();
        let (pause_tx, mut pause_rx) = watch::channel(false);
        let (closed_tx, closed_rx) = watch::channel(false);
        let closed_tx = Arc::new(closed_tx);
        let closed_tx2 = closed_tx.clone();

        let writer = {
            let closed_tx = closed_tx.clone();
            let meter = meter.clone();
            let tracer = tracer.clone();
            tokio::spawn(async move {
                // Requests first; forward stream frames when none waits.
                // Requests go compressed when agreed and that makes them
                // smaller; stream frames never do.
                loop {
                    let (b, purpose, slot) = tokio::select! {
                        biased;
                        m = out_rx.recv() => match m {
                            Some((b, purpose, slot)) => {
                                match compress.then(|| compress_payload(&b)).flatten() {
                                    Some(c) => (c, purpose, slot),
                                    None => (b, purpose, slot),
                                }
                            }
                            None => break,
                        },
                        f = stream_rx.recv() => match f {
                            Some(f) => (f, Purpose::Forward, None),
                            None => break,
                        },
                    };
                    if write_frame(&mut wr, &b).await.is_err() {
                        break;
                    }
                    meter.record(Direction::Out, purpose, HEADER_LEN + b.len());
                    if let Some(s) = slot {
                        tracer.written(&s, HEADER_LEN + b.len());
                    }
                }
                let _ = wr.shutdown().await;
                let _ = closed_tx.send(true);
            })
        };
        let reader = {
            let pending = pending.clone();
            let meter = meter.clone();
            let streams = streams.clone();
            let tracer = tracer.clone();
            tokio::spawn(async move {
                loop {
                    while *pause_rx.borrow() {
                        if pause_rx.changed().await.is_err() {
                            break;
                        }
                    }
                    let f = match read_frame(&mut rd).await {
                        Ok(Some(f)) => f,
                        _ => break,
                    };
                    // Counted as it came; handled as the payload it carries.
                    let len = HEADER_LEN + f.len();
                    let f = if compress && is_compressed(&f) {
                        match decompress_payload(f) {
                            Ok(p) => p,
                            Err(e) => {
                                tracing::debug!(error = %e, "bad compressed frame from the hub");
                                break;
                            }
                        }
                    } else {
                        f
                    };
                    if yahui_protocol::forward::is_stream_frame(&f) {
                        meter.record(Direction::In, Purpose::Forward, len);
                        if let Some(sf) = yahui_protocol::forward::decode(&f) {
                            let p = streams
                                .lock()
                                .unwrap()
                                .as_ref()
                                .and_then(|m| m.get(&sf.stream_id).cloned());
                            if let Some(p) = p {
                                p.on_frame(&sf);
                            }
                        }
                        continue;
                    }
                    let Ok(v) = serde_json::from_slice::<Value>(&f) else {
                        meter.record(Direction::In, Purpose::Other, len);
                        continue;
                    };
                    if let Some(purpose) = Purpose::of_message(&v) {
                        meter.record(Direction::In, purpose, len);
                        if v.get("id").is_none() {
                            if tracer.enabled() && v.get("traces").is_some() {
                                tracer.pushed(&v, len);
                            }
                            if v["method"] == NETWORK_UPDATE {
                                let _ = net_tx.send(Some(v["params"].clone()));
                            } else {
                                let _ = note_tx.send(v);
                            }
                        }
                        continue;
                    }
                    let Some(id) = v.get("id").and_then(Value::as_str) else {
                        meter.record(Direction::In, Purpose::Other, len);
                        continue;
                    };
                    let entry = pending.lock().unwrap().as_mut().and_then(|m| m.remove(id));
                    let Some((tx, purpose, sent, slot)) = entry else {
                        meter.record(Direction::In, Purpose::Other, len);
                        continue;
                    };
                    meter.record(Direction::In, purpose, len);
                    meter.request(purpose, sent.elapsed(), v.get("error").is_some());
                    if let Some(s) = &slot {
                        tracer.answered(s, &v, len);
                    }
                    {
                        let outcome = match (v.get("result"), v.get("error")) {
                            (_, Some(e)) => {
                                Err(serde_json::from_value(e.clone()).unwrap_or(RpcError {
                                    code: -32603,
                                    message: e.to_string(),
                                    data: None,
                                }))
                            }
                            (Some(r), None) => Ok(r.clone()),
                            (None, None) => Ok(Value::Null),
                        };
                        let _ = tx.send(outcome);
                    }
                }
                // Fail everything still waiting; later calls fail at once.
                pending.lock().unwrap().take();
                end_streams(&streams);
                let _ = closed_tx2.send(true);
            })
        };
        Ok((
            Arc::new(Connection {
                out: out_tx,
                pending,
                tracer,
                gateway: invite.gateway_id.clone(),
                meter,
                route,
                address: address.to_owned(),
                wire,
                leg,
                connected_at: Instant::now(),
                net_updates: net_rx,
                next,
                machines_watch: Mutex::new(machines_watch),
                hello,
                pause: pause_tx,
                closed: closed_rx,
                closed_tx,
                tasks: vec![reader, writer],
                stream_tx,
                streams,
                next_stream: AtomicU64::new(1),
            }),
            note_rx,
        ))
    }

    /// Sends a request and waits for its response.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, CallError> {
        self.request_within(method, params, REQUEST_TIMEOUT).await
    }

    /// [`Connection::request`] with its own limit: past it the request is
    /// forgotten here (a late answer is dropped) and `Timeout` returned.
    pub async fn request_within(&self, method: &str, params: Value, limit: Duration) -> Result<Value, CallError> {
        let (id, rx) = self.start_request_id(method, params);
        match tokio::time::timeout(limit, rx).await {
            Ok(r) => r,
            Err(_) => {
                if let Some(id) = id {
                    if let Some(map) = self.pending.lock().unwrap().as_mut() {
                        map.remove(&id);
                    }
                }
                Err(CallError::Timeout(limit))
            }
        }
    }

    /// Writes a request now (requests started one after the other are
    /// written in that order) and returns a future of its response, so that
    /// several requests can be in flight in a fixed order.
    pub fn start_request(&self, method: &str, params: Value) -> PendingResponse {
        self.start_request_id(method, params).1
    }

    /// [`Connection::start_request`] with the request's id (`None`: not written).
    fn start_request_id(&self, method: &str, params: Value) -> (Option<String>, PendingResponse) {
        let id = format!("r{}", self.next.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        let purpose = Purpose::of_method(method, &params);
        // Part of a latency trace: the request carries its id ([`crate::trace`]).
        let slot = self.tracer.request(&self.gateway, self.route, method, &params);
        {
            let mut p = self.pending.lock().unwrap();
            let Some(map) = p.as_mut() else {
                return (None, Box::pin(async { Err(CallError::Closed) }));
            };
            map.insert(id.clone(), (tx, purpose, Instant::now(), slot.clone()));
        }
        let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Some(s) = &slot {
            req["trace"] = json!(s.id());
        }
        if self
            .out
            .send((serde_json::to_vec(&req).unwrap(), purpose, slot))
            .is_err()
        {
            return (None, Box::pin(async { Err(CallError::Closed) }));
        }
        (Some(id), answer(rx))
    }

    /// The answer of the `machines.watch` written with the hello
    /// ([`ConnectOptions::watch_machines`]); `None` when it was not asked
    /// for, or already taken.
    pub fn take_machines_watch(&self) -> Option<PendingResponse> {
        self.machines_watch.lock().unwrap().take()
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// This connection's counters as the client sees them (Network Debug).
    pub fn meter(&self) -> &Arc<Meter> {
        &self.meter
    }

    /// `local_socket` or `tls`.
    pub fn route(&self) -> &'static str {
        self.route
    }

    /// The address this connection was dialled on.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Its bytes on the wire since it was dialled: `(rx, tx)`
    /// ([`crate::wire`]: TLS records, or the relayed stream's bytes).
    pub fn wire(&self) -> (u64, u64) {
        self.wire.get()
    }

    /// How long it has been connected.
    pub fn connected_for(&self) -> Duration {
        self.connected_at.elapsed()
    }

    /// A relay route's device ↔ relay leg.
    pub fn relay_leg(&self) -> Option<Arc<yahui_relay::Leg>> {
        self.leg.clone()
    }

    /// The hub's dialable addresses from its hello (empty for a hub that
    /// does not listen on the network).
    pub fn hello_addresses(&self) -> Vec<String> {
        self.hello["addresses"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The methods the hub's hello lists for this connection (`capabilities`).
    pub fn hello_capabilities(&self) -> Vec<String> {
        self.hello["capabilities"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The relay from the hub's hello (step 3; `None`: it has none).
    pub fn hello_relay(&self) -> Option<yahui_protocol::pairing::RelayInfo> {
        serde_json::from_value(self.hello.get("relay")?.clone()).ok()
    }

    /// Whether this connection goes through a relay.
    pub fn is_relayed(&self) -> bool {
        self.route == "relay"
    }

    /// The latest `network.update` params the hub pushed on this
    /// connection (Network Debug; `None` until the first).
    pub fn network_updates(&self) -> watch::Receiver<Option<Value>> {
        self.net_updates.clone()
    }

    /// Resolves once the connection has ended.
    pub async fn closed(&self) {
        let mut rx = self.closed.clone();
        while !*rx.borrow() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// Stops (or resumes) reading from the socket: a deliberately slow
    /// consumer, for tests of the hub's bounded queues.
    pub fn pause_reading(&self, paused: bool) {
        let _ = self.pause.send(paused);
    }

    /// A stream id not used on this connection yet (`forward.connect`).
    pub fn new_stream_id(&self) -> u64 {
        self.next_stream.fetch_add(1, Ordering::Relaxed)
    }

    /// Where a stream of this connection sends its frames.
    pub fn stream_sink(&self) -> Arc<dyn FrameSink> {
        Arc::new(StreamSink(self.stream_tx.clone()))
    }

    /// Routes the frames of stream `pump.id()` to `pump`. `false` when the
    /// connection has ended (the pump is then ended too).
    pub fn add_stream(&self, pump: Pump) -> bool {
        let mut s = self.streams.lock().unwrap();
        match s.as_mut() {
            Some(m) => {
                m.insert(pump.id(), pump);
                true
            }
            None => {
                drop(s);
                pump.peer_gone("connection_lost");
                false
            }
        }
    }

    /// Stops routing stream `id`.
    pub fn remove_stream(&self, id: u64) {
        if let Some(m) = self.streams.lock().unwrap().as_mut() {
            m.remove(&id);
        }
    }

    /// Streams this connection carries now.
    pub fn stream_count(&self) -> usize {
        self.streams.lock().unwrap().as_ref().map_or(0, |m| m.len())
    }

    /// Closes the connection.
    pub fn close(&self) {
        for t in &self.tasks {
            t.abort();
        }
        self.pending.lock().unwrap().take();
        end_streams(&self.streams);
        let _ = self.closed_tx.send(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIRECT: &str = "192.0.2.4:7443";
    const RELAY: &str = "relay:wss://relay.example.com#0123456789abcdef0123456789abcdef";

    /// The direct address never answers (as on a mobile network that does
    /// not reach the Mac's LAN); the relay answers after 50 ms.
    fn only_the_relay_answers(addr: String) -> Attempt<String> {
        Box::pin(async move {
            if crate::route::RouteKind::is_relay_address(&addr) {
                tokio::time::sleep(Duration::from_millis(50)).await;
                Ok(addr)
            } else {
                std::future::pending().await
            }
        })
    }

    /// A hub last reached through the relay is dialled relay first, at
    /// once: reconnecting does not wait `relay_delay` for direct addresses
    /// that did not answer last time either. Otherwise the relay is held
    /// back as before (a direct route that answers in time wins).
    #[tokio::test]
    async fn the_relay_goes_first_when_it_was_the_last_route() {
        let addrs = vec![DIRECT.to_owned(), RELAY.to_owned()];
        let (stagger, delay, timeout) = (
            Duration::from_millis(250),
            Duration::from_millis(400),
            Duration::from_secs(5),
        );
        let t0 = Instant::now();
        let won = race_with_relay(&addrs, stagger, delay, true, timeout, only_the_relay_answers)
            .await
            .unwrap();
        assert_eq!(won, RELAY);
        assert!(t0.elapsed() < Duration::from_millis(300), "{:?}", t0.elapsed());

        let t0 = Instant::now();
        let won = race_with_relay(&addrs, stagger, delay, false, timeout, only_the_relay_answers)
            .await
            .unwrap();
        assert_eq!(won, RELAY);
        assert!(t0.elapsed() >= delay, "{:?}", t0.elapsed());
    }

    /// With `watch_machines`, `machines.watch` is written right after
    /// `session.hello`, before the hello's answer: a hub that answers only
    /// once it has both still connects, and the machine list is there one
    /// round trip after the hello's answer instead of two.
    #[tokio::test]
    async fn machines_watch_goes_out_with_the_hello() {
        let (client, hub) = tokio::io::duplex(64 * 1024);
        let hub_side = tokio::spawn(async move {
            let (mut rd, mut wr) = tokio::io::split(hub);
            let frame = |b: Option<Vec<u8>>| serde_json::from_slice::<Value>(&b.unwrap()).unwrap();
            let hello = frame(read_frame(&mut rd).await.unwrap());
            let watch = frame(read_frame(&mut rd).await.unwrap());
            assert_eq!(hello["method"], "session.hello");
            assert_eq!(watch["method"], "machines.watch");
            let answers = [
                json!({"jsonrpc": "2.0", "id": "hello", "result": {"gateway_id": "gw"}}),
                json!({"jsonrpc": "2.0", "id": watch["id"], "result": {"watch_id": "w1"}}),
            ];
            for a in answers {
                write_frame(&mut wr, &serde_json::to_vec(&a).unwrap()).await.unwrap();
            }
            // The next request gets an id of its own.
            let next = frame(read_frame(&mut rd).await.unwrap());
            assert_eq!(next["method"], "hub.ping");
            assert_ne!(next["id"], watch["id"]);
            let pong = json!({"jsonrpc": "2.0", "id": next["id"], "result": {}});
            write_frame(&mut wr, &serde_json::to_vec(&pong).unwrap()).await.unwrap();
            (rd, wr)
        });
        let opts = ConnectOptions {
            watch_machines: true,
            ..ConnectOptions::default()
        };
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
        let connect = Connection::handshake(&invite, client, &opts, meter, "tls", DIRECT, WireCount::new(), None);
        let (conn, _notes) = tokio::time::timeout(Duration::from_secs(5), connect)
            .await
            .expect("machines.watch was not sent before the hello's answer")
            .unwrap();
        let watch = conn.take_machines_watch().expect("asked for with the hello");
        assert_eq!(watch.await.unwrap()["watch_id"], "w1");
        assert!(conn.take_machines_watch().is_none());
        conn.request_within("hub.ping", json!({}), Duration::from_secs(5))
            .await
            .unwrap();
        let _ = hub_side.await.unwrap();
    }
    /// A hub (played here) for latency traces: answers `n` frames (the
    /// hello, the `machines.watch` written with it, requests). A request
    /// that carried `trace` gets `timing`, followed by a `catalog.patch`
    /// marked with that trace. Returns every frame it read, as it came.
    async fn hub_that_times(hub: tokio::io::DuplexStream, n: usize) -> Vec<Vec<u8>> {
        let (mut rd, mut wr) = tokio::io::split(hub);
        let mut seen = Vec::new();
        while seen.len() < n {
            let f = read_frame(&mut rd).await.unwrap().unwrap();
            let v: Value = serde_json::from_slice(&f).unwrap();
            seen.push(f);
            let result = match v["method"].as_str() {
                Some("session.hello") => json!({"gateway_id": "gw"}),
                Some("machines.watch") => json!({"watch_id": "w1"}),
                _ => json!({"id": "cmd_1", "state": "submitted"}),
            };
            let mut reply = json!({"jsonrpc": "2.0", "id": v["id"], "result": result});
            let Some(t) = v.get("trace") else {
                write_frame(&mut wr, &serde_json::to_vec(&reply).unwrap()).await.unwrap();
                continue;
            };
            reply["timing"] = json!({"hub": {"at_ms": 0, "ms": 3},
                                     "source": {"at_ms": 0, "ms": 2, "steps": [{"op": "journal", "at_ms": 0, "ms": 1}]}});
            write_frame(&mut wr, &serde_json::to_vec(&reply).unwrap()).await.unwrap();
            let note = json!({"jsonrpc": "2.0", "method": "watch.event",
                              "params": {"watch_id": "w1", "seq": "1", "type": "catalog.patch"},
                              "traces": [{"id": t, "source_ms": 2, "hub_ms": 3}]});
            write_frame(&mut wr, &serde_json::to_vec(&note).unwrap()).await.unwrap();
        }
        seen
    }

    fn get_params(n: u32) -> Value {
        json!({"machine_id": "m_1", "command_id": format!("cmd_{n}")})
    }

    /// Latency tracing off, or on but outside a trace: every frame is
    /// written as before, without `trace` (a scope naming a trace changes
    /// nothing while tracing is off), and nothing is recorded.
    #[tokio::test]
    async fn untraced_requests_are_written_as_before() {
        for on in [false, true] {
            let (client, hub) = tokio::io::duplex(1 << 16);
            let hub_side = tokio::spawn(hub_that_times(hub, 3));
            let opts = ConnectOptions::default();
            opts.tracer.set_enabled(on);
            let open = opts.tracer.begin(yahui_protocol::trace::TraceAction::PaneOpen, Duration::ZERO);
            assert_eq!(open.is_some(), on);
            let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
            let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
            let (conn, _notes) =
                Connection::handshake(&invite, client, &opts, meter, "tls", DIRECT, WireCount::new(), None)
                    .await
                    .unwrap();
            conn.request_within("command.get", get_params(1), Duration::from_secs(5))
                .await
                .unwrap();
            let scoped = if on { None } else { Some(crate::trace::new_trace_id()) };
            crate::trace::scope(scoped, conn.request_within("command.get", get_params(2), Duration::from_secs(5)))
                .await
                .unwrap();
            let seen = hub_side.await.unwrap();
            let hello: Value = serde_json::from_slice(&seen[0]).unwrap();
            assert!(hello.get("trace").is_none());
            for (i, f) in seen[1..].iter().enumerate() {
                let n = i as u32 + 1;
                let before = json!({"jsonrpc": "2.0", "id": format!("r{n}"), "method": "command.get", "params": get_params(n)});
                assert_eq!(f, &serde_json::to_vec(&before).unwrap(), "on {on}");
            }
            if let Some(id) = open {
                opts.tracer.end(&id, yahui_protocol::trace::TraceOutcome::Cancelled, None);
                let r = opts.tracer.take_finished().remove(0).record;
                assert!(r.requests.is_empty() && r.pushes.is_empty());
            }
        }
    }

    /// Inside a trace a request carries its id, and the trace records it:
    /// written and answered, what came back, the servers' timing, the
    /// frames' sizes on the wire, and the push marked with it. A request
    /// outside the trace still goes as before.
    #[tokio::test]
    async fn a_traced_request_carries_the_trace_and_is_recorded() {
        use yahui_protocol::trace::{TraceAction, TraceOutcome};
        let (client, hub) = tokio::io::duplex(1 << 16);
        let hub_side = tokio::spawn(hub_that_times(hub, 3));
        let opts = ConnectOptions::default();
        opts.tracer.set_enabled(true);
        opts.tracer.set_device("mac", "1.4.0-212", Some("wired"));
        let id = opts.tracer.begin(TraceAction::TabCreate, Duration::ZERO).unwrap();
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
        let (conn, mut notes) =
            Connection::handshake(&invite, client, &opts, meter, "tls", DIRECT, WireCount::new(), None)
                .await
                .unwrap();
        let submit = json!({"machine_id": "m_1", "command_id": "cmd_1", "kind": "tab.create", "input": {}});
        crate::trace::scope(Some(id.clone()), conn.request_within("command.submit", submit, Duration::from_secs(5)))
            .await
            .unwrap();
        let note = tokio::time::timeout(Duration::from_secs(5), notes.recv()).await.unwrap().unwrap();
        assert_eq!(note["params"]["type"], "catalog.patch");
        conn.request_within("command.get", get_params(2), Duration::from_secs(5))
            .await
            .unwrap();
        let seen = hub_side.await.unwrap();
        let frame = |i: usize| serde_json::from_slice::<Value>(&seen[i]).unwrap();
        assert!(frame(0).get("trace").is_none(), "the hello is not part of it");
        assert_eq!(frame(1)["trace"], json!(id));
        assert!(frame(2).get("trace").is_none());

        opts.tracer.end(&id, TraceOutcome::Done, Some("painted"));
        let f = opts.tracer.take_finished().remove(0);
        assert_eq!(f.hub.as_deref(), Some("gw"));
        let r = f.record;
        assert_eq!(r.check(), Ok(()));
        assert_eq!(r.client.route, "tls");
        assert_eq!(r.requests.len(), 1);
        let q = &r.requests[0];
        assert_eq!((q.method.as_str(), q.kind.as_deref(), q.result.as_deref()), ("command.submit", Some("tab.create"), Some("submitted")));
        assert_eq!(q.bytes_out, Some((HEADER_LEN + seen[1].len()) as u64));
        assert!(q.bytes_in.is_some() && q.received_ms.is_some());
        let source = q.timing.as_ref().and_then(|t| t.source.as_ref()).unwrap();
        assert_eq!(source.steps[0].op, "journal");
        assert_eq!(r.pushes.len(), 1);
        let p = &r.pushes[0];
        assert_eq!((p.what.as_str(), p.source_ms, p.hub_ms), ("catalog.patch", Some(2), Some(3)));
        assert!(r.clock.as_ref().is_some_and(|c| c.hub.is_some() && c.source.is_some()));
    }

    /// A connect trace (`app.cold_start`): the hello and the machine list
    /// written with it carry it and are recorded.
    #[tokio::test]
    async fn the_hello_and_the_machine_list_carry_a_connect_trace() {
        use yahui_protocol::trace::{TraceAction, TraceOutcome};
        let (client, hub) = tokio::io::duplex(1 << 16);
        let hub_side = tokio::spawn(hub_that_times(hub, 2));
        let opts = ConnectOptions {
            watch_machines: true,
            ..ConnectOptions::default()
        };
        opts.tracer.set_enabled(true);
        let id = opts.tracer.begin(TraceAction::AppColdStart, Duration::from_millis(30)).unwrap();
        assert!(opts.tracer.connect(&id));
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
        let (conn, _notes) =
            Connection::handshake(&invite, client, &opts, meter, "local_socket", "unix:/nonexistent/hub.sock", WireCount::new(), None)
                .await
                .unwrap();
        conn.take_machines_watch().unwrap().await.unwrap();
        let seen = hub_side.await.unwrap();
        for f in &seen {
            assert_eq!(serde_json::from_slice::<Value>(f).unwrap()["trace"], json!(id));
        }
        opts.tracer.end(&id, TraceOutcome::Done, Some("painted"));
        let r = opts.tracer.take_finished().remove(0).record;
        assert_eq!(r.check(), Ok(()));
        assert_eq!(r.client.route, "local_socket");
        let methods: Vec<&str> = r.requests.iter().map(|q| q.method.as_str()).collect();
        assert_eq!(methods, ["session.hello", "machines.watch"]);
        assert!(r.requests.iter().all(|q| q.sent_ms >= 30 && q.received_ms.is_some() && q.result.as_deref() == Some("ok")));
    }

    /// A fixture of the protocol crate, compact as a sender writes it.
    fn fixture(rel: &str) -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../yahui-protocol/tests/fixtures")
            .join(rel);
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    /// A long prompt (compressible, as prose is).
    fn prompt() -> Value {
        let text = "Add a cache to the reader and keep the pages it returns bounded. ".repeat(40);
        json!({"machine_id": "m_1", "command_id": "c_1", "text": text})
    }

    /// A hub (played here) that agrees `deflate` when the hello offers it:
    /// it sends a conversation snapshot (the fixture) as one notification,
    /// compressed when agreed, then reads the client's next request and
    /// answers it. Returns what it saw: the hello's offer and that request
    /// as it came.
    async fn hub_that_compresses(
        hub: tokio::io::DuplexStream,
        agree: bool,
        snapshot: Vec<u8>,
    ) -> (Value, Vec<u8>) {
        let (mut rd, mut wr) = tokio::io::split(hub);
        let hello: Value =
            serde_json::from_slice(&read_frame(&mut rd).await.unwrap().unwrap()).unwrap();
        let offered = hello["params"]["compression"].clone();
        let agreed = agree && offered == json!(["deflate"]);
        let mut result = json!({"gateway_id": "gw"});
        if agreed {
            result["compression"] = json!("deflate");
        }
        let answer = json!({"jsonrpc": "2.0", "id": "hello", "result": result});
        write_frame(&mut wr, &serde_json::to_vec(&answer).unwrap())
            .await
            .unwrap();
        let note = if agreed {
            compress_payload(&snapshot).unwrap()
        } else {
            snapshot
        };
        write_frame(&mut wr, &note).await.unwrap();
        let req = read_frame(&mut rd).await.unwrap().unwrap();
        let v: Value = serde_json::from_slice(&decompress_payload(req.clone()).unwrap()).unwrap();
        let reply = json!({"jsonrpc": "2.0", "id": v["id"], "result": {"accepted": true}});
        write_frame(&mut wr, &serde_json::to_vec(&reply).unwrap())
            .await
            .unwrap();
        (offered, req)
    }

    fn snapshot_note() -> Vec<u8> {
        serde_json::to_vec(
            &json!({"jsonrpc": "2.0", "method": "watch.event", "params": {
            "watch_id": "w1", "seq": "1", "type": "agent.patch",
            "data": fixture("agent/conversation_snapshot.json")}}),
        )
        .unwrap()
    }

    /// Compression agreed: the conversation snapshot crosses the wire in
    /// well under half its JSON and arrives as the JSON; a long prompt goes
    /// to the hub compressed.
    #[tokio::test]
    async fn frames_are_compressed_both_ways_once_the_hub_agrees() {
        let note = snapshot_note();
        let (client, hub) = tokio::io::duplex(1 << 20);
        let hub_side = tokio::spawn(hub_that_compresses(hub, true, note.clone()));
        let wire = WireCount::new();
        let client = crate::wire::Counted::new(client, vec![wire.clone()]);
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
        let (conn, mut notes) = Connection::handshake(
            &invite,
            client,
            &ConnectOptions::default(),
            meter.clone(),
            "tls",
            DIRECT,
            wire.clone(),
            None,
        )
        .await
        .unwrap();
        let got = tokio::time::timeout(Duration::from_secs(5), notes.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(serde_json::to_vec(&got).unwrap(), note);
        conn.request_within("command.submit", prompt(), Duration::from_secs(5))
            .await
            .unwrap();
        let (offered, req) = hub_side.await.unwrap();
        assert_eq!(offered, json!(["deflate"]));
        // The hub's side: hello answer, snapshot, reply. Under 40% of the
        // snapshot's JSON in all.
        let (rx, _) = wire.get();
        assert!(
            rx as usize * 10 <= note.len() * 4,
            "{} bytes of snapshot took {rx} bytes on the wire",
            note.len()
        );
        // Network Debug counts what came, not what it inflated to.
        let counted: u64 = meter.snapshot().purposes.iter().map(|p| p.r#in.bytes).sum();
        assert_eq!(counted, rx);
        assert!(is_compressed(&req), "the prompt went as it is");
        let raw = serde_json::to_vec(&prompt()).unwrap();
        assert!(req.len() * 2 < raw.len());
    }

    /// A hub that does not agree (an older one), or a client that does not
    /// offer: every frame goes as it is, both ways.
    #[tokio::test]
    async fn without_agreement_frames_go_as_they_are() {
        for (offer, hub_agrees) in [(true, false), (false, true)] {
            let note = snapshot_note();
            let (client, hub) = tokio::io::duplex(1 << 20);
            let hub_side = tokio::spawn(hub_that_compresses(hub, hub_agrees, note.clone()));
            let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
            let opts = ConnectOptions {
                compression: offer,
                ..ConnectOptions::default()
            };
            let meter = Arc::new(Meter::new(LatencyKind::RoundTrip));
            let (conn, mut notes) = Connection::handshake(
                &invite,
                client,
                &opts,
                meter,
                "tls",
                DIRECT,
                WireCount::new(),
                None,
            )
            .await
            .unwrap();
            let got = tokio::time::timeout(Duration::from_secs(5), notes.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(serde_json::to_vec(&got).unwrap(), note);
            conn.request_within("command.submit", prompt(), Duration::from_secs(5))
                .await
                .unwrap();
            let (offered, req) = hub_side.await.unwrap();
            assert_eq!(offered.is_null(), !offer);
            assert_eq!(
                req.first(),
                Some(&b'{'),
                "offer {offer}, hub agrees {hub_agrees}"
            );
        }
    }
}
