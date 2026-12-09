//! The two sides of a relay (protocol 1, docs/02-gateway/02.08-relay.md):
//! a machine keeps one listener socket and accepts sessions on demand
//! ([`listen`]); a device dials a session to a machine's relay id ([`dial`]).

use crate::stream::{Batching, WsStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

/// A relay: where it is and the credential that admits us. The credential
/// grants relay use only; the TLS channel inside authenticates everything.
#[derive(Clone, PartialEq, Eq)]
pub struct RelayConfig {
    /// `https://yahui-relay.<account>.workers.dev` (or `http://` in tests).
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for RelayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayConfig")
            .field("url", &self.url)
            .field("token", &"<secret>")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RelayError {
    /// The credential was refused (wrong, rotated away, or none).
    #[error("the relay refused the credential")]
    Unauthorized,
    /// The machine has no listener on the relay now.
    #[error("the machine is not on the relay")]
    NotListening,
    /// Cloudflare's free quota (or a rate limit) is used up for now.
    #[error("the relay is over its quota (HTTP {0})")]
    OverQuota(u16),
    #[error("relay: {0}")]
    Other(String),
}

/// What a listener's relay connection is doing (`hub.status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListenState {
    Off,
    Connecting,
    Connected,
    Failed(RelayError),
}

impl ListenState {
    pub fn word(&self) -> &'static str {
        match self {
            ListenState::Off => "off",
            ListenState::Connecting => "connecting",
            ListenState::Connected => "connected",
            ListenState::Failed(RelayError::Unauthorized) => "unauthorized",
            ListenState::Failed(RelayError::OverQuota(_)) => "over_quota",
            ListenState::Failed(_) => "failed",
        }
    }
}

/// The relay address a client keeps: `relay:<url>#<relay id>`.
pub fn address(url: &str, relay_id: &str) -> String {
    format!("relay:{url}#{relay_id}")
}

/// `(url, relay id)` of a relay address.
pub fn parse_address(addr: &str) -> Option<(&str, &str)> {
    let rest = addr.strip_prefix("relay:")?;
    let (url, id) = rest.rsplit_once('#')?;
    (!url.is_empty() && is_relay_id(id)).then_some((url, id))
}

/// Relay ids are 128 random bits in hex: never a name.
pub fn is_relay_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn new_relay_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS randomness");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A new relay credential: 256 random bits, base64url (43 characters).
pub fn new_token() -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut b = [0u8; 43];
    getrandom::fill(&mut b).expect("OS randomness");
    b.iter().map(|x| A[(*x & 63) as usize] as char).collect()
}

/// SHA-256 (hex) of a credential: what the relay stores.
pub fn token_sha256(token: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(token.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn ws_url(base: &str, path_query: &str) -> String {
    let b = base.trim_end_matches('/');
    let b = if let Some(r) = b.strip_prefix("https://") {
        format!("wss://{r}")
    } else if let Some(r) = b.strip_prefix("http://") {
        format!("ws://{r}")
    } else {
        b.to_owned()
    };
    format!("{b}{path_query}")
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn status_error(s: StatusCode) -> RelayError {
    match s.as_u16() {
        401 | 403 => RelayError::Unauthorized,
        404 => RelayError::NotListening,
        // 429: rate limited; Cloudflare also answers free-plan limits with
        // 429/503 pages (error 1027 "exceeded daily limit").
        429 | 503 => RelayError::OverQuota(s.as_u16()),
        n => RelayError::Other(format!("HTTP {n}")),
    }
}

/// The TLS client configuration for `https://`/`wss://` relays: the
/// public web PKI (a relay's certificate must be publicly trusted). Debug
/// builds only: `YAHUI_RELAY_TEST_CA` (a PEM file) adds a trust root, for
/// tests against a relay with a private test certificate; release builds
/// never read it.
pub fn client_tls() -> std::sync::Arc<rustls::ClientConfig> {
    static TLS: std::sync::OnceLock<std::sync::Arc<rustls::ClientConfig>> =
        std::sync::OnceLock::new();
    TLS.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[cfg(debug_assertions)]
        if let Some(p) = std::env::var_os("YAHUI_RELAY_TEST_CA").filter(|v| !v.is_empty()) {
            use rustls::pki_types::pem::PemObject;
            let pem = std::fs::read(&p).unwrap_or_default();
            for c in rustls::pki_types::CertificateDer::pem_slice_iter(&pem).flatten() {
                let _ = roots.add(c);
            }
        }
        std::sync::Arc::new(
            rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .expect("ring supports the default versions")
            .with_root_certificates(roots)
            .with_no_client_auth(),
        )
    })
    .clone()
}

async fn connect(cfg: &RelayConfig, path_query: &str) -> Result<Ws, RelayError> {
    connect_as(&cfg.url, path_query, &format!("Bearer {}", cfg.token)).await
}

/// A WebSocket to the relay at `url` with this `Authorization` value.
async fn connect_as(url: &str, path_query: &str, authorization: &str) -> Result<Ws, RelayError> {
    let mut req = ws_url(url, path_query)
        .into_client_request()
        .map_err(|e| RelayError::Other(e.to_string()))?;
    req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(authorization).map_err(|_| RelayError::Unauthorized)?,
    );
    let tls = tokio_tungstenite::Connector::Rustls(client_tls());
    match tokio::time::timeout(
        Duration::from_secs(10),
        tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(tls)),
    )
    .await
    {
        Err(_) => Err(RelayError::Other("timed out".into())),
        Ok(Ok((ws, _))) => Ok(ws),
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(r))) => Err(status_error(r.status())),
        Ok(Err(e)) => Err(RelayError::Other(e.to_string())),
    }
}

/// Waits for the relay's `{"t":"ready"}` (text frames only; heartbeats skipped).
async fn ready(ws: &mut Ws) -> Result<(), RelayError> {
    let wait = async {
        while let Some(m) = ws.next().await {
            match m {
                Ok(Message::Text(t)) => {
                    if serde_json::from_str::<Value>(&t).is_ok_and(|v| v["t"] == "ready") {
                        return Ok(());
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => {}
            }
        }
        Err(RelayError::NotListening)
    };
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .unwrap_or(Err(RelayError::Other("the machine did not answer".into())))
}

/// A session to the machine with `relay_id` (the device's side).
pub async fn dial(
    cfg: &RelayConfig,
    relay_id: &str,
    batching: Batching,
) -> Result<WsStream, RelayError> {
    let mut ws = connect(cfg, &format!("/v1/connect?to={relay_id}")).await?;
    ready(&mut ws).await?;
    Ok(WsStream::new(ws, batching))
}

async fn accept(
    cfg: &RelayConfig,
    relay_id: &str,
    session: &str,
    batching: Batching,
) -> Result<WsStream, RelayError> {
    let mut ws = connect(cfg, &format!("/v1/accept?id={relay_id}&s={session}")).await?;
    ready(&mut ws).await?;
    Ok(WsStream::new(ws, batching))
}

/// The host (and port) of a relay URL, for log lines: no scheme, user
/// part, path or query, so never a credential.
fn log_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit_once('@').map_or(authority, |(_, h)| h)
}

/// How a listener's connection attempts are logged. A relay that cannot be
/// reached is tried again every minute for as long as it is set, so only
/// changes are warnings: the first failure, and a failure different from
/// the previous one. The same failure again is debug. Connecting after
/// failures is one info line with how many attempts failed.
struct AttemptLog<'a> {
    relay: &'a str,
    whose: &'a str,
    failures: u64,
    last: Option<RelayError>,
}

impl<'a> AttemptLog<'a> {
    fn new(url: &'a str, whose: &'a str) -> Self {
        AttemptLog {
            relay: log_host(url),
            whose,
            failures: 0,
            last: None,
        }
    }

    fn failed(&mut self, e: &RelayError) {
        self.failures += 1;
        let (relay, whose, failures) = (self.relay, self.whose, self.failures);
        if self.last.as_ref() == Some(e) {
            debug!(relay = %relay, whose, failures, error = %e, "relay listener still cannot connect");
        } else {
            warn!(relay = %relay, whose, failures, error = %e, "relay listener could not connect");
        }
        self.last = Some(e.clone());
    }

    fn connected(&mut self) {
        let (relay, whose) = (self.relay, self.whose);
        if self.failures > 0 {
            info!(relay = %relay, whose, failed_attempts = self.failures, "relay listener connected again");
        } else {
            info!(relay = %relay, whose, "listening on the relay");
        }
        self.failures = 0;
        self.last = None;
    }
}

/// Keeps a machine's listener on the relay until `stop` changes to true:
/// reconnects with backoff (1 s doubling to 60 s), answers sessions with
/// `on_session`, reports its state on `state`. `whose` names the setting
/// in log lines (the hub's own or a managing hub's).
pub async fn listen(
    cfg: RelayConfig,
    relay_id: String,
    whose: String,
    batching: Batching,
    on_session: impl Fn(WsStream) + Send + Sync + 'static,
    state: watch::Sender<ListenState>,
    mut stop: watch::Receiver<bool>,
) {
    let on_session = std::sync::Arc::new(on_session);
    let mut backoff = Duration::from_secs(1);
    let mut slow = Duration::from_secs(5);
    // Closed by the relay because it no longer accepts the credential.
    let mut revoked = false;
    let mut log = AttemptLog::new(&cfg.url, &whose);
    loop {
        if *stop.borrow() {
            let _ = state.send(ListenState::Off);
            return;
        }
        let _ = state.send(ListenState::Connecting);
        let attempt = if std::mem::take(&mut revoked) {
            Err(RelayError::Unauthorized)
        } else {
            connect(&cfg, &format!("/v1/listen?id={relay_id}")).await
        };
        match attempt {
            Ok(ws) => {
                log.connected();
                let _ = state.send(ListenState::Connected);
                backoff = Duration::from_secs(1);
                slow = Duration::from_secs(5);
                let (mut sink, mut source) = ws.split();
                let mut beat = tokio::time::interval(batching.heartbeat);
                beat.tick().await;
                let mut last_in = std::time::Instant::now();
                // What this connection carried (logged when it ends): every
                // message the hub sends is one on the owner's quota.
                let since = std::time::Instant::now();
                let (mut pings, mut opens) = (0u64, 0u64);
                let ended = |why: &str, pings: u64, opens: u64| {
                    info!(
                        relay = %log.relay,
                        whose = log.whose,
                        secs = since.elapsed().as_secs(),
                        pings,
                        sessions = opens,
                        why,
                        "relay listener connection ended"
                    );
                };
                loop {
                    tokio::select! {
                        m = source.next() => match m {
                            Some(Ok(Message::Text(t))) => {
                                last_in = std::time::Instant::now();
                                let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                                if v["t"] == "open" {
                                    opens += 1;
                                    if let Some(s) = v["s"].as_str().filter(|s| is_relay_id(s)) {
                                        let (cfg, id, s, cb) =
                                            (cfg.clone(), relay_id.clone(), s.to_owned(), on_session.clone());
                                        tokio::spawn(async move {
                                            match accept(&cfg, &id, &s, batching).await {
                                                Ok(stream) => cb(stream),
                                                Err(e) => debug!(error = %e, "relay session not accepted"),
                                            }
                                        });
                                    }
                                }
                            }
                            Some(Ok(Message::Close(c))) if c.as_ref().is_some_and(|c| u16::from(c.code) == CLOSE_REVOKED) => {
                                ended("credential no longer accepted", pings, opens);
                                revoked = true;
                                break;
                            }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                                ended("closed by the relay", pings, opens);
                                break;
                            }
                            Some(Ok(_)) => last_in = std::time::Instant::now(),
                        },
                        _ = beat.tick() => {
                            if last_in.elapsed() > batching.dead_after {
                                warn!(relay = %log.relay, whose = log.whose, "relay listener silent; reconnecting");
                                ended("silent", pings, opens);
                                break;
                            }
                            pings += 1;
                            if sink.send(Message::text("ping")).await.is_err() {
                                ended("send failed", pings, opens);
                                break;
                            }
                        }
                        _ = stop.changed() => {
                            if *stop.borrow() {
                                ended("stopped", pings, opens);
                                let _ = sink.send(Message::Close(None)).await;
                                let _ = state.send(ListenState::Off);
                                return;
                            }
                        }
                    }
                }
                let _ = state.send(ListenState::Connecting);
            }
            Err(e) => {
                log.failed(&e);
                let _ = state.send(ListenState::Failed(e.clone()));
                // A refused credential or a relay over its quota does not
                // change in seconds: wait longer (every try is a request
                // on the owner's quota), up to 10 minutes.
                if matches!(e, RelayError::Unauthorized | RelayError::OverQuota(_)) {
                    slow = (slow * 2).clamp(Duration::from_secs(10), Duration::from_secs(600));
                    backoff = slow;
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = stop.changed() => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

/// What a pairing listener is doing (the Mac's Add Device sheet shows it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingListenState {
    Connecting,
    /// Registered: a device that scanned the code can reach the hub.
    Ready,
    /// Its one device session was taken; the listener is closed.
    Used,
    /// Stopped (the pairing window closed) or expired.
    Closed,
    /// The relay does not know pairing listeners (an older relay): it has
    /// to be updated before devices can pair through it.
    Unsupported,
    Failed(RelayError),
}

impl PairingListenState {
    pub fn word(&self) -> &'static str {
        match self {
            PairingListenState::Connecting => "connecting",
            PairingListenState::Ready => "ready",
            PairingListenState::Used => "used",
            PairingListenState::Closed => "closed",
            PairingListenState::Unsupported => "unsupported",
            PairingListenState::Failed(RelayError::Unauthorized) => "unauthorized",
            PairingListenState::Failed(RelayError::OverQuota(_)) => "over_quota",
            PairingListenState::Failed(_) => "failed",
        }
    }
}

/// A device's session to the pairing rendezvous of `code` (docs 02.08
/// "Pairing through the relay"): no relay credential, only what the QR
/// code carries. The relay finds the listener from the dial token derived
/// from the code, checks `ticket` against its users' credential hashes and
/// lets exactly one such session through.
pub async fn dial_pairing(
    url: &str,
    code: &str,
    ticket: &str,
    expires_unix: u64,
    batching: Batching,
) -> Result<WsStream, RelayError> {
    let token = crate::pairing::dial_token(code);
    let id = crate::pairing::rendezvous_id(&token);
    let auth = crate::pairing::authorization(&token, ticket, expires_unix);
    let mut ws = connect_as(url, &format!("/v1/connect?to={id}"), &auth).await?;
    ready(&mut ws).await?;
    Ok(WsStream::new(ws, batching))
}

/// Keeps a hub's pairing listener under rendezvous `id` until it has handed
/// one device session to `on_session`, `stop` turns true or `expires_unix`
/// passes; then closes it. Reconnects after a drop (the relay keeps the
/// one-session rule across reconnects of the same user).
pub async fn listen_pairing(
    cfg: RelayConfig,
    id: String,
    expires_unix: u64,
    batching: Batching,
    on_session: impl FnOnce(WsStream) + Send + 'static,
    state: watch::Sender<PairingListenState>,
    mut stop: watch::Receiver<bool>,
) {
    let mut on_session = Some(on_session);
    let mut backoff = Duration::from_secs(1);
    let left = || Duration::from_secs(expires_unix.saturating_sub(crate::pairing::now_unix()));
    loop {
        if *stop.borrow() || left().is_zero() {
            let _ = state.send(PairingListenState::Closed);
            return;
        }
        let _ = state.send(PairingListenState::Connecting);
        let path = format!("/v1/listen?id={id}&pair={expires_unix}");
        let attempt = tokio::select! {
            r = connect(&cfg, &path) => r,
            _ = stop.changed() => continue,
        };
        match attempt {
            Ok(ws) => {
                let (mut sink, mut source) = ws.split();
                // The relay confirms a pairing listener; an older relay
                // registers an ordinary one and says nothing.
                let confirmed = tokio::time::timeout(Duration::from_secs(10), async {
                    while let Some(m) = source.next().await {
                        match m {
                            Ok(Message::Text(t)) => {
                                if serde_json::from_str::<Value>(&t)
                                    .is_ok_and(|v| v["t"] == "pairing")
                                {
                                    return true;
                                }
                            }
                            Ok(Message::Close(_)) | Err(_) => return false,
                            Ok(_) => {}
                        }
                    }
                    false
                })
                .await;
                match confirmed {
                    Ok(true) => {}
                    Ok(false) => {
                        // Closed at once: try again.
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(Duration::from_secs(10));
                        continue;
                    }
                    Err(_) => {
                        warn!("the relay does not support pairing listeners; update it");
                        let _ = sink.send(Message::Close(None)).await;
                        let _ = state.send(PairingListenState::Unsupported);
                        return;
                    }
                }
                info!(relay = %log_host(&cfg.url), "pairing listener on the relay");
                let _ = state.send(PairingListenState::Ready);
                backoff = Duration::from_secs(1);
                let mut beat = tokio::time::interval(batching.heartbeat);
                beat.tick().await;
                let mut last_in = std::time::Instant::now();
                let expiry = tokio::time::sleep(left());
                tokio::pin!(expiry);
                loop {
                    tokio::select! {
                        m = source.next() => match m {
                            Some(Ok(Message::Text(t))) => {
                                last_in = std::time::Instant::now();
                                let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                                let Some(s) = v["s"].as_str().filter(|s| v["t"] == "open" && is_relay_id(s)) else {
                                    continue;
                                };
                                // Exactly one session: the listener closes
                                // whatever becomes of it.
                                let _ = sink.send(Message::Close(None)).await;
                                let _ = state.send(PairingListenState::Used);
                                match accept(&cfg, &id, s, batching).await {
                                    Ok(stream) => {
                                        if let Some(cb) = on_session.take() {
                                            cb(stream);
                                        }
                                    }
                                    Err(e) => debug!(error = %e, "pairing session not accepted"),
                                }
                                return;
                            }
                            Some(Ok(Message::Close(c))) if c.as_ref().is_some_and(|c| u16::from(c.code) == CLOSE_REVOKED) => {
                                let _ = state.send(PairingListenState::Failed(RelayError::Unauthorized));
                                tokio::select! {
                                    _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                                    _ = stop.changed() => {}
                                }
                                break;
                            }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            Some(Ok(_)) => last_in = std::time::Instant::now(),
                        },
                        _ = beat.tick() => {
                            if last_in.elapsed() > batching.dead_after
                                || sink.send(Message::text("ping")).await.is_err()
                            {
                                break;
                            }
                        }
                        _ = &mut expiry => {
                            let _ = sink.send(Message::Close(None)).await;
                            let _ = state.send(PairingListenState::Closed);
                            return;
                        }
                        _ = stop.changed() => {
                            if *stop.borrow() {
                                let _ = sink.send(Message::Close(None)).await;
                                let _ = state.send(PairingListenState::Closed);
                                return;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                debug!(error = %e, "pairing listener could not connect");
                let _ = state.send(PairingListenState::Failed(e.clone()));
                if matches!(e, RelayError::Unauthorized | RelayError::OverQuota(_)) {
                    backoff = backoff.max(Duration::from_secs(10));
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff.min(left())) => {}
            _ = stop.changed() => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(10));
    }
}

/// The relay protocol this crate speaks (`/v1/…`; the Worker's `PROTOCOL`).
pub const PROTOCOL: u64 = 1;

/// Close code with which a relay closes a socket whose credential it no
/// longer accepts (the user was disabled or removed, or the hash retired):
/// read like a refused credential (slow retries).
pub const CLOSE_REVOKED: u16 = 4001;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    pub version: String,
    pub protocol: u64,
    pub credential_accepted: bool,
    /// A self-hosted relay's operator's words when the credential is not
    /// accepted (`relay serve --refusal-message`: where to ask for access).
    pub refusal_message: Option<String>,
}

/// The operator's message in a `401` body (`unauthorized`, then the
/// message on the next line), bounded and stripped of control characters.
fn refusal_message(body: &str) -> Option<String> {
    let (first, rest) = body.split_once('\n')?;
    if first.trim() != "unauthorized" {
        return None;
    }
    let m: String = rest.chars().filter(|c| !c.is_control()).take(300).collect();
    let m = m.trim().to_owned();
    (!m.is_empty()).then_some(m)
}

/// Checks a deployed relay: its version and whether the credential is
/// accepted (`/v1/check`), with plain HTTP/1.1 over TLS. The credential
/// goes with `/v1/version` too: the Worker answers it to anyone, a
/// self-hosted relay only with the credential (else 401: then the report
/// has no version, protocol 0, and the credential is not accepted).
pub async fn check(cfg: &RelayConfig) -> Result<CheckReport, RelayError> {
    let (status, body) = http_get(&cfg.url, "/v1/version", Some(&cfg.token)).await?;
    if status == 401 {
        return Ok(CheckReport {
            version: String::new(),
            protocol: 0,
            credential_accepted: false,
            refusal_message: refusal_message(&body),
        });
    }
    if status != 200 {
        return Err(status_error(
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
        ));
    }
    let v: Value =
        serde_json::from_str(&body).map_err(|_| RelayError::Other("not a Yahui relay".into()))?;
    if v["relay"] != "yahui" {
        return Err(RelayError::Other("not a Yahui relay".into()));
    }
    let (s, b) = http_get(&cfg.url, "/v1/check", Some(&cfg.token)).await?;
    Ok(CheckReport {
        version: v["version"].as_str().unwrap_or_default().to_owned(),
        protocol: v["protocol"].as_u64().unwrap_or(0),
        credential_accepted: s == 204,
        refusal_message: if s == 401 { refusal_message(&b) } else { None },
    })
}

async fn http_get(
    base: &str,
    path: &str,
    token: Option<&str>,
) -> Result<(u16, String), RelayError> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (tls, rest) = if let Some(r) = base.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = base.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(RelayError::Other(
            "the relay URL must start with https://".into(),
        ));
    };
    let host = rest.split('/').next().unwrap_or(rest).to_owned();
    let addr = if host.contains(':') {
        host.clone()
    } else {
        format!("{host}:{}", if tls { 443 } else { 80 })
    };
    let auth = token
        .filter(|t| !t.is_empty())
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: yahui-relay-check\r\n{auth}Connection: close\r\n\r\n");
    let tcp = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::TcpStream::connect(&addr),
    )
    .await
    .map_err(|_| RelayError::Other("timed out".into()))?
    .map_err(|e| RelayError::Other(e.to_string()))?;
    let mut out = Vec::new();
    if tls {
        let cfg = client_tls();
        let name = rustls::pki_types::ServerName::try_from(
            host.split(':').next().unwrap_or("").to_owned(),
        )
        .map_err(|e| RelayError::Other(e.to_string()))?;
        let mut s = tokio_rustls::TlsConnector::from(cfg)
            .connect(name, tcp)
            .await
            .map_err(|e| RelayError::Other(e.to_string()))?;
        s.write_all(req.as_bytes())
            .await
            .map_err(|e| RelayError::Other(e.to_string()))?;
        let _ = s.read_to_end(&mut out).await;
    } else {
        let mut s = tcp;
        s.write_all(req.as_bytes())
            .await
            .map_err(|e| RelayError::Other(e.to_string()))?;
        let _ = s.read_to_end(&mut out).await;
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| RelayError::Other("no HTTP answer".into()))?;
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_owned())
        .unwrap_or_default();
    // A chunked body (Cloudflare) keeps its JSON between the chunk sizes.
    let body = match (body.find('{'), body.rfind('}')) {
        (Some(a), Some(b)) if b > a && status != 401 => body[a..=b].to_owned(),
        _ => body,
    };
    Ok((status, body))
}

#[cfg(test)]
mod listen_log_tests {
    use super::*;

    #[test]
    fn a_log_host_is_host_and_port_only() {
        assert_eq!(
            log_host("https://relay.example.com/v1?x=1"),
            "relay.example.com"
        );
        assert_eq!(log_host("http://127.0.0.1:8777"), "127.0.0.1:8777");
        assert_eq!(
            log_host("https://user:secret@relay.example.com:443/"),
            "relay.example.com:443"
        );
    }
}
