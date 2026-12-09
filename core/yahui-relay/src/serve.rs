//! The self-hosted relay (`yahui-gateway relay serve`, feature `server`):
//! protocol 1 of docs/02-gateway/02.08-relay.md, behaviour-compatible with
//! the Cloudflare Worker (`relay/cloudflare/src/index.js`) so every client
//! works unchanged with another URL.
//!
//! - The credential (`Authorization: Bearer`, never the URL, as the Worker)
//!   is checked before anything else: its SHA-256 is compared in constant
//!   time with **every** accepted hash (a list while rotating).
//! - Users ([`UsersFile`]): a listener id belongs to the user whose
//!   credential registered it; another user's dial, accept or takeover gets
//!   the answer of an unknown id. Sockets of a credential no longer
//!   accepted are closed at once ([`CLOSE_REVOKED`]).
//! - `GET /v1/version` (with the credential; the Worker answers it to
//!   anyone), `GET /v1/check` 204/401, WebSocket `/v1/listen?id=R`,
//!   `/v1/connect?to=R`, `/v1/accept?id=R&s=S`; text `ping` → `pong`;
//!   binary messages are forwarded unchanged to the session's peer.
//! - Pairing rendezvous ([`crate::pairing`]): `/v1/listen?id=P&pair=E`
//!   (with the credential) registers a one-time listener, confirmed with
//!   `{"t":"pairing","until":E}` and closed at `E`; `/v1/connect?to=P`
//!   with `Authorization: Pairing T.K.E` (no credential) reaches it once,
//!   when the ticket is an accepted user's for `P` and `E` and `P` is the
//!   token's id. Anything else without a credential is refused as before.
//!   Pairing dials are rate limited per address; a user has at most
//!   [`crate::pairing::MAX_LISTENERS_PER_USER`] pairing listeners.
//! - Without an accepted credential: `/v1/…` is `401 unauthorized` (what
//!   clients map to "credential refused"); every other path is a bare
//!   `404` (no product name, no `Server` header); `/healthz` answers `200`
//!   only to a request from this host that came through no proxy.
//! - Limits ([`Limits`]): connections, connections in handshake per
//!   address, listeners, sessions (total and per listener), a byte budget
//!   per socket with back-pressure, message size, idle, handshake and
//!   accept timeouts, failed credentials per address.
//!
//! Logs never carry a credential, a URL or a query; ids and hashes are
//! shortened to 8 hex characters.

use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

/// The relay protocol served (the Worker's `PROTOCOL`).
pub const PROTOCOL: u64 = crate::client::PROTOCOL;
/// Where `relay serve` listens by default: loopback, plain HTTP, meant to
/// sit behind a TLS reverse proxy.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8787";

/// Defaults of [`Limits`] (one owner's machines and devices; a leaked
/// credential cannot take the server's memory).
pub const MAX_CONNECTIONS: usize = 1024;
pub const MAX_HANDSHAKES_PER_IP: usize = 128;
pub const MAX_LISTENERS: usize = 64;
pub const MAX_SESSIONS: usize = 256;
pub const MAX_SESSIONS_PER_LISTENER: usize = 64;
/// Bytes queued towards one socket before its peer is no longer read.
pub const BUFFER_BYTES: usize = 1 << 20;
/// Largest WebSocket message or frame (clients send at most 64 KiB).
pub const MAX_MESSAGE: usize = 1 << 20;
/// A socket that neither receives nor sends for this long is closed
/// (clients send `ping` every 30 s).
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// TLS handshake plus the request head must arrive within this.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// A device session the hub has not accepted within this is closed.
pub const ACCEPT_TIMEOUT: Duration = Duration::from_secs(20);
/// Refused credentials per client address and minute before `429`.
pub const AUTH_FAILURES_PER_MINUTE: u32 = 20;
/// Largest request head.
const MAX_HEAD: usize = 8 * 1024;

/// What the relay allows (flags of `relay serve`).
#[derive(Debug, Clone)]
pub struct Limits {
    pub max_connections: usize,
    pub max_handshakes_per_ip: usize,
    pub max_listeners: usize,
    pub max_sessions: usize,
    pub max_sessions_per_listener: usize,
    pub buffer_bytes: usize,
    pub max_message: usize,
    pub idle_timeout: Duration,
    pub handshake_timeout: Duration,
    pub accept_timeout: Duration,
    pub auth_failures_per_minute: u32,
    /// Pairing dials (no credential) per client address and minute.
    pub pairing_dials_per_minute: u32,
    /// Pairing listeners one user may have at once.
    pub max_pairing_listeners_per_user: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_connections: MAX_CONNECTIONS,
            max_handshakes_per_ip: MAX_HANDSHAKES_PER_IP,
            max_listeners: MAX_LISTENERS,
            max_sessions: MAX_SESSIONS,
            max_sessions_per_listener: MAX_SESSIONS_PER_LISTENER,
            buffer_bytes: BUFFER_BYTES,
            max_message: MAX_MESSAGE,
            idle_timeout: IDLE_TIMEOUT,
            handshake_timeout: HANDSHAKE_TIMEOUT,
            accept_timeout: ACCEPT_TIMEOUT,
            auth_failures_per_minute: AUTH_FAILURES_PER_MINUTE,
            pairing_dials_per_minute: crate::pairing::DIALS_PER_MINUTE,
            max_pairing_listeners_per_user: crate::pairing::MAX_LISTENERS_PER_USER,
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_message < 64 * 1024 + 1024 {
            return Err("the message limit must be at least 65 KiB (clients send 64 KiB)".into());
        }
        if self.buffer_bytes < self.max_message {
            return Err("the buffer must hold at least one message".into());
        }
        if self.max_connections == 0 || self.max_listeners == 0 || self.max_sessions == 0 {
            return Err("limits must be positive".into());
        }
        Ok(())
    }
}

/// One relay user: one entry of the users file (the credentials file).
/// Its hashes are the credential it uses now and, while it rotates, the
/// next one. A listener registered by a user can only be dialled, accepted
/// or replaced with a credential of the same user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Free text for the operator; never sent to clients.
    pub label: String,
    pub enabled: bool,
    /// `YYYY-MM-DD`, or empty when unknown (a plain list of hashes).
    pub added: String,
    pub hashes: Vec<[u8; 32]>,
}

impl User {
    /// A user holding `hashes` (a plain list of hashes; tests).
    pub fn anonymous(hashes: Vec<[u8; 32]>) -> User {
        User {
            label: String::new(),
            enabled: true,
            added: String::new(),
            hashes,
        }
    }
}

/// The accepted credentials: users, each with its hashes (SHA-256 of the
/// credential). After every change the server closes each socket whose
/// credential is no longer accepted ([`Credentials::changed`]).
pub struct Credentials {
    users: RwLock<Vec<User>>,
    changed: watch::Sender<u64>,
}

impl Credentials {
    /// One user with these hashes (a plain list, e.g. "new,old").
    pub fn new(hashes: Vec<[u8; 32]>) -> Arc<Credentials> {
        Self::with_users(vec![User::anonymous(hashes)])
    }
    pub fn with_users(users: Vec<User>) -> Arc<Credentials> {
        Arc::new(Credentials {
            users: RwLock::new(users),
            changed: watch::channel(0).0,
        })
    }
    /// Replaces the set by one user with these hashes.
    pub fn set(&self, hashes: Vec<[u8; 32]>) {
        self.set_users(vec![User::anonymous(hashes)]);
    }
    pub fn set_users(&self, users: Vec<User>) {
        *self.users.write().unwrap() = users;
        self.changed.send_modify(|n| *n += 1);
    }
    /// Changes after every [`set_users`](Self::set_users).
    pub fn changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
    /// Accepted hashes (of enabled users).
    pub fn len(&self) -> usize {
        self.users
            .read()
            .unwrap()
            .iter()
            .filter(|u| u.enabled)
            .map(|u| u.hashes.len())
            .sum()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Whether `token`'s SHA-256 is an accepted hash.
    pub fn accepts(&self, token: &str) -> bool {
        self.identify(token).is_some()
    }
    /// The accepted hash `token` matches: compared in constant time with
    /// every hash of every user (no early exit), as the Worker.
    pub fn identify(&self, token: &str) -> Option<[u8; 32]> {
        // The Worker's bounds: no hashing of arbitrary input.
        if token.len() < 32 || token.len() > 128 {
            return None;
        }
        use sha2::Digest;
        let got: [u8; 32] = sha2::Sha256::digest(token.as_bytes()).into();
        let mut ok = 0u8;
        for u in self.users.read().unwrap().iter() {
            let on = u8::from(u.enabled);
            for h in &u.hashes {
                ok |= ct_eq(h, &got) & on;
            }
        }
        (ok == 1).then_some(got)
    }
    /// Whether `h` is still accepted (an enabled user holds it).
    pub fn live(&self, h: &[u8; 32]) -> bool {
        self.users
            .read()
            .unwrap()
            .iter()
            .any(|u| u.enabled && u.hashes.contains(h))
    }
    /// The accepted hash whose pairing ticket for rendezvous `id` until
    /// `expires` is `ticket` (docs 02.08 "Pairing through the relay"):
    /// computed for every hash of every user and compared in constant
    /// time, no early exit; only an enabled user's hash counts.
    pub fn pairing_ticket_owner(&self, id: &str, expires: u64, ticket: &str) -> Option<[u8; 32]> {
        let mut hit = None;
        for u in self.users.read().unwrap().iter() {
            for h in &u.hashes {
                let ok = crate::pairing::ct_eq_str(&crate::pairing::ticket(h, id, expires), ticket);
                if ok && u.enabled {
                    hit = Some(*h);
                }
            }
        }
        hit
    }
    /// Whether `a` and `b` belong to the same enabled user (a rotating
    /// user's old and new credential do).
    pub fn same_user(&self, a: &[u8; 32], b: &[u8; 32]) -> bool {
        self.users
            .read()
            .unwrap()
            .iter()
            .any(|u| u.enabled && u.hashes.contains(a) && u.hashes.contains(b))
    }
}

/// Longest label in the users file.
pub const MAX_LABEL: usize = 100;
/// Hashes per user (the credential and, while rotating, the next one; a
/// few more are tolerated for hand edits).
pub const MAX_USER_HASHES: usize = 4;
/// Longest operator refusal message (`--refusal-message`).
pub const MAX_REFUSAL_MESSAGE: usize = 300;
/// Close code of a socket whose credential is no longer accepted (its user
/// was disabled or removed, or the hash left the file).
pub const CLOSE_REVOKED: u16 = crate::client::CLOSE_REVOKED;

/// The users file (`--credentials-file`), one user per line:
///
/// ```text
/// # on|off  added  hash[,next hash]  label
/// on  2026-12-02  3f1a…(64 hex)  Alice's Mac
/// on  2026-12-02  9b2c…,77d0…  Office Mac
/// off 2026-11-20  ab12…  Old laptop
/// ```
///
/// `#` starts a comment only at the start of a line (labels may hold it).
/// A file that holds only bare hashes (one per line or comma-separated,
/// `#` comments: the earlier credentials file, the Worker's list) is read
/// as **one** user holding all of them (`legacy`); the first `relay users`
/// edit rewrites it in this format. Anything else refuses the whole file.
/// The first line [`UsersFile::render`] writes.
pub const USERS_HEADER: &str = "# Yahui relay users";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsersFile {
    pub users: Vec<User>,
    /// Read from a plain list of hashes.
    pub legacy: bool,
}

impl UsersFile {
    pub fn parse(text: &str) -> Result<UsersFile, String> {
        let first = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'));
        // Our own header marks the format even with no user left.
        let users_format = text.starts_with(USERS_HEADER)
            || first.is_some_and(|l| {
                let w = l.split_whitespace().next().unwrap_or("");
                w == "on" || w == "off"
            });
        if !users_format {
            let h = parse_credentials(text)?;
            return Ok(UsersFile {
                users: vec![User::anonymous(h)],
                legacy: true,
            });
        }
        let mut users: Vec<User> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let mut rest = line.trim();
            if rest.is_empty() || rest.starts_with('#') {
                continue;
            }
            let bad = |what: &str| format!("line {}: {what}", n + 1);
            let mut word = || {
                rest = rest.trim_start();
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let (w, r) = rest.split_at(end);
                rest = r;
                w
            };
            let enabled = match word() {
                "on" => true,
                "off" => false,
                _ => return Err(bad("starts with on or off")),
            };
            let added = word().to_owned();
            if !valid_date(&added) {
                return Err(bad("the date added is YYYY-MM-DD"));
            }
            let mut hashes = Vec::new();
            for h in word().split(',').filter(|h| !h.is_empty()) {
                let h = parse_hash(h).ok_or_else(|| bad("not a SHA-256 hex hash"))?;
                if !hashes.contains(&h) {
                    hashes.push(h);
                }
            }
            if hashes.is_empty() || hashes.len() > MAX_USER_HASHES {
                return Err(bad("one to four hashes, comma-separated"));
            }
            let label = rest.trim().to_owned();
            if label.chars().count() > MAX_LABEL || label.chars().any(char::is_control) {
                return Err(bad("the label is too long"));
            }
            if users
                .iter()
                .any(|u| u.hashes.iter().any(|x| hashes.contains(x)))
            {
                return Err(bad("a hash of another user"));
            }
            users.push(User {
                label,
                enabled,
                added,
                hashes,
            });
        }
        Ok(UsersFile {
            users,
            legacy: false,
        })
    }

    /// The file's text (always the users format).
    pub fn render(&self) -> String {
        let mut out = String::from(USERS_HEADER);
        out.push_str(
            " (yahui-gateway relay users --help); one per line:\n\
             # on|off  added (YYYY-MM-DD)  SHA-256 hash[,next hash while rotating]  label\n\
             # Only hashes, never a credential. The relay re-reads this file on change.\n",
        );
        for u in &self.users {
            let hs: Vec<String> = u.hashes.iter().map(hex).collect();
            let added = if u.added.is_empty() {
                "0000-00-00"
            } else {
                &u.added
            };
            let line = format!(
                "{:<3} {added}  {}  {}",
                if u.enabled { "on" } else { "off" },
                hs.join(","),
                u.label
            );
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    /// Whether anyone is accepted (else the relay does not start, and a
    /// reload to such a file is not applied).
    pub fn accepts_anyone(&self) -> bool {
        self.users.iter().any(|u| u.enabled && !u.hashes.is_empty())
    }
}

fn valid_date(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Lower-case hex of a hash.
pub fn hex(h: &[u8; 32]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// A SHA-256 hex hash (64 characters, any case).
pub fn parse_hex_hash(s: &str) -> Option<[u8; 32]> {
    parse_hash(s.trim())
}

/// Checks an operator's refusal message: one line of text, at most
/// [`MAX_REFUSAL_MESSAGE`] characters.
pub fn valid_refusal_message(m: &str) -> Result<String, String> {
    let m = m.trim();
    if m.chars().count() > MAX_REFUSAL_MESSAGE {
        return Err(format!(
            "the refusal message is longer than {MAX_REFUSAL_MESSAGE} characters"
        ));
    }
    if m.chars().any(char::is_control) {
        return Err("the refusal message must be one line of text".into());
    }
    Ok(m.to_owned())
}

/// 1 when equal, else 0, in time independent of the contents.
fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> u8 {
    let mut d = 0u8;
    for i in 0..32 {
        d |= a[i] ^ b[i];
    }
    let d = std::hint::black_box(d);
    // 1 iff d == 0, without a branch.
    (((d as u16).wrapping_sub(1) >> 8) & 1) as u8
}

/// Parses a credentials file: SHA-256 hex hashes, one per line or
/// comma-separated (the Worker's `RELAY_TOKEN_SHA256` list); `#` starts a
/// comment. Any other content refuses the whole file.
pub fn parse_credentials(text: &str) -> Result<Vec<[u8; 32]>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        for item in line.split([',', ' ', '\t']) {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let h = parse_hash(item).ok_or_else(|| {
                format!("line {}: not a SHA-256 hex hash (64 hex characters)", n + 1)
            })?;
            if !out.contains(&h) {
                out.push(h);
            }
        }
    }
    if out.is_empty() {
        return Err("no credential hash".into());
    }
    Ok(out)
}

fn parse_hash(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut h = [0u8; 32];
    for (i, c) in s.as_bytes().chunks(2).enumerate() {
        let hex = std::str::from_utf8(c).ok()?;
        h[i] = u8::from_str_radix(hex, 16).ok()?;
    }
    Some(h)
}

/// The first 8 hex characters of a hash or an id (logs).
pub fn short_hash(h: &[u8; 32]) -> String {
    h[..4].iter().map(|b| format!("{b:02x}")).collect()
}

fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// Test hooks (the in-process test relay records what it forwards).
pub trait Observer: Send + Sync {
    fn frame(&self, _bytes: &[u8]) {}
    fn refused(&self) {}
    fn connection(&self) {}
    /// A credentials file was (re)applied with `n` hashes.
    fn credentials(&self, _n: usize) {}
}

/// Tests (`relay serve --test-record FILE`, debug builds): what the server
/// forwards, for the test relay that runs it as a process. Records: a tag
/// byte (`F` frame, `R` refused, `C` connection, `H` credentials applied),
/// for `F` then a big-endian u32 length and the frame.
pub struct FileRecorder(Mutex<(std::fs::File, usize)>);

impl FileRecorder {
    pub fn create(path: &std::path::Path) -> std::io::Result<FileRecorder> {
        Ok(FileRecorder(Mutex::new((std::fs::File::create(path)?, 0))))
    }
    fn put(&self, tag: u8, data: &[u8]) {
        use std::io::Write;
        let mut g = self.0.lock().unwrap();
        let (f, written) = &mut *g;
        let mut rec = vec![tag];
        if tag == b'F' {
            // Bounded like the in-process record (64 MiB).
            if *written >= 64 << 20 {
                return;
            }
            *written += data.len();
            rec.extend_from_slice(&(data.len() as u32).to_be_bytes());
            rec.extend_from_slice(data);
        }
        let _ = f.write_all(&rec);
    }
}

impl Observer for FileRecorder {
    fn frame(&self, b: &[u8]) {
        self.put(b'F', b);
    }
    fn refused(&self) {
        self.put(b'R', &[]);
    }
    fn connection(&self) {
        self.put(b'C', &[]);
    }
    fn credentials(&self, _n: usize) {
        self.put(b'H', &[]);
    }
}

/// How one server runs.
pub struct Config {
    pub listen: SocketAddr,
    /// HTTPS by the relay itself (`--tls-cert/--tls-key`).
    pub tls: Option<Arc<rustls::ServerConfig>>,
    /// Take the client address from `X-Forwarded-For` (its last entry,
    /// the one the proxy added). Only behind a proxy that sets it.
    pub trust_proxy: bool,
    pub limits: Limits,
    /// Reported by `/v1/version`.
    pub version: String,
    pub observer: Option<Arc<dyn Observer>>,
    /// The operator's words to a client whose credential is not accepted
    /// (`--refusal-message`; checked with [`valid_refusal_message`]): the
    /// `401` body is `unauthorized`, then this on a second line.
    pub refusal_message: Option<String>,
}

type Outbound = (Message, Option<OwnedSemaphorePermit>);

/// The sending side of one socket: a queue with a byte budget.
#[derive(Clone)]
struct Outbox {
    tx: mpsc::UnboundedSender<Outbound>,
    budget: Arc<Semaphore>,
    conn: u64,
    /// The accepted hash the socket was admitted with (its user).
    cred: [u8; 32],
}

impl Outbox {
    /// Control messages (`open`, `ready`, close): small and bounded in
    /// number by the session limits.
    fn control(&self, m: Message) {
        let _ = self.tx.send((m, None));
    }
    fn close(&self, code: u16, reason: &str) {
        self.control(Message::Close(Some(CloseFrame {
            code: CloseCode::from(code),
            reason: reason.to_owned().into(),
        })));
    }
}

struct Session {
    listener: String,
    device: Outbox,
    machine: Option<Outbox>,
}

/// A pairing listener's rendezvous (docs 02.08 "Pairing through the
/// relay"): valid until `expires` (Unix seconds), for one device session.
struct PairListener {
    expires: u64,
    used: bool,
}

#[derive(Default)]
struct Registry {
    listeners: HashMap<String, Outbox>,
    sessions: HashMap<String, Session>,
    /// The listeners that are pairing rendezvous, by id. A used one stays
    /// until it expires: its id cannot be listened on again.
    pairing: HashMap<String, PairListener>,
}

struct Shared {
    cfg: Config,
    creds: Arc<Credentials>,
    reg: Mutex<Registry>,
    connections: AtomicUsize,
    handshakes: Mutex<HashMap<IpAddr, usize>>,
    failures: Mutex<HashMap<IpAddr, (Instant, u32)>>,
    /// Pairing dials per client address (every one, right or wrong).
    pair_dials: Mutex<HashMap<IpAddr, (Instant, u32)>>,
    next_conn: AtomicU64,
    shutdown: watch::Receiver<bool>,
}

/// A running relay.
pub struct Server {
    pub addr: SocketAddr,
    shutdown: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
    shared: Arc<Shared>,
}

impl Server {
    /// Binds `cfg.listen` (port 0: any) and serves until shut down.
    pub async fn start(cfg: Config, creds: Arc<Credentials>) -> io::Result<Server> {
        cfg.limits
            .validate()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let sock = if cfg.listen.is_ipv4() {
            tokio::net::TcpSocket::new_v4()?
        } else {
            tokio::net::TcpSocket::new_v6()?
        };
        sock.set_reuseaddr(true)?;
        sock.bind(cfg.listen)?;
        let l = sock.listen(1024)?;
        let addr = l.local_addr()?;
        let (tx, rx) = watch::channel(false);
        let shared = Arc::new(Shared {
            cfg,
            creds,
            reg: Mutex::default(),
            connections: AtomicUsize::new(0),
            handshakes: Mutex::default(),
            failures: Mutex::default(),
            pair_dials: Mutex::default(),
            next_conn: AtomicU64::new(1),
            shutdown: rx,
        });
        let task = tokio::spawn(accept_loop(l, shared.clone()));
        // Revocation: after every change of the credentials, sockets whose
        // credential is no longer accepted are closed at once.
        {
            let shared = shared.clone();
            let mut changed = shared.creds.changed();
            let mut stop = shared.shutdown.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        r = changed.changed() => {
                            if r.is_err() {
                                return;
                            }
                            revoke(&shared);
                        }
                        _ = stop.changed() => return,
                    }
                }
            });
        }
        Ok(Server {
            addr,
            shutdown: tx,
            task,
            shared,
        })
    }

    /// Graceful: stop accepting, close every socket with 1001 ("going
    /// away"), wait up to `grace` for them to finish.
    pub async fn shutdown(self, grace: Duration) {
        let _ = self.shutdown.send(true);
        let deadline = Instant::now() + grace;
        while self.shared.connections.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.task.abort();
    }

    /// Hard stop: every connection is dropped at once (a crash, tests).
    pub fn abort(&self) {
        self.task.abort();
    }

    /// Listeners and sessions now (tests, logs).
    pub fn counts(&self) -> (usize, usize) {
        let r = self.shared.reg.lock().unwrap();
        (r.listeners.len(), r.sessions.len())
    }

    pub fn connections(&self) -> usize {
        self.shared.connections.load(Ordering::Acquire)
    }

    /// Listeners and sessions per accepted hash they were admitted with
    /// (a session counts for its device's credential).
    pub fn usage(&self) -> HashMap<[u8; 32], (usize, usize)> {
        usage(&self.shared)
    }
}

fn usage(shared: &Shared) -> HashMap<[u8; 32], (usize, usize)> {
    let r = shared.reg.lock().unwrap();
    let mut m: HashMap<[u8; 32], (usize, usize)> = HashMap::new();
    for l in r.listeners.values() {
        m.entry(l.cred).or_default().0 += 1;
    }
    for s in r.sessions.values() {
        m.entry(s.device.cred).or_default().1 += 1;
    }
    m
}

/// Closes every socket whose credential is no longer accepted, and every
/// session whose two sides no longer belong to one user, with
/// [`CLOSE_REVOKED`] ("credential not accepted"); their sockets then
/// unregister as on any close.
fn revoke(shared: &Shared) {
    let creds = &shared.creds;
    let r = shared.reg.lock().unwrap();
    let mut n = 0usize;
    for (id, l) in &r.listeners {
        if !creds.live(&l.cred) {
            l.close(CLOSE_REVOKED, "credential not accepted");
            info!(listener = short(id), hash = %short_hash(&l.cred), "listener closed: credential no longer accepted");
            n += 1;
        }
    }
    for (sid, s) in &r.sessions {
        let ok = creds.live(&s.device.cred)
            && s.machine
                .as_ref()
                .is_none_or(|m| creds.same_user(&m.cred, &s.device.cred));
        if !ok {
            for o in std::iter::once(&s.device).chain(s.machine.as_ref()) {
                o.close(CLOSE_REVOKED, "credential not accepted");
            }
            debug!(
                session = short(sid),
                "session closed: credential no longer accepted"
            );
            n += 1;
        }
    }
    if n > 0 {
        info!(
            closed = n,
            "credentials changed; sockets of revoked credentials closed"
        );
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Counts a connection while it lives.
struct ConnGuard(Arc<Shared>);
impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Counts a connection in handshake per address.
struct HandshakeGuard(Arc<Shared>, Option<IpAddr>);
impl HandshakeGuard {
    fn done(&mut self) {
        if let Some(ip) = self.1.take() {
            let mut h = self.0.handshakes.lock().unwrap();
            if let Some(n) = h.get_mut(&ip) {
                *n -= 1;
                if *n == 0 {
                    h.remove(&ip);
                }
            }
        }
    }
}
impl Drop for HandshakeGuard {
    fn drop(&mut self) {
        self.done();
    }
}

async fn accept_loop(l: tokio::net::TcpListener, shared: Arc<Shared>) {
    // Owning the connections here: aborting this task drops them all.
    let mut conns = tokio::task::JoinSet::new();
    let mut shutdown = shared.shutdown.clone();
    loop {
        tokio::select! {
            r = l.accept() => {
                let Ok((tcp, peer)) = r else {
                    // EMFILE and the like: back off a moment.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let lim = &shared.cfg.limits;
                if shared.connections.load(Ordering::Acquire) >= lim.max_connections {
                    debug!(peer = %peer.ip(), "connection limit reached; dropped");
                    continue;
                }
                // Behind a proxy every connection comes from the proxy:
                // the per-address bound is the proxy's job then.
                let mut hs = HandshakeGuard(shared.clone(), None);
                if !shared.cfg.trust_proxy {
                    let mut h = shared.handshakes.lock().unwrap();
                    let n = h.entry(peer.ip()).or_insert(0);
                    if *n >= lim.max_handshakes_per_ip {
                        debug!(peer = %peer.ip(), "too many handshakes from one address; dropped");
                        continue;
                    }
                    *n += 1;
                    hs.1 = Some(peer.ip());
                }
                shared.connections.fetch_add(1, Ordering::AcqRel);
                let guard = ConnGuard(shared.clone());
                let s = shared.clone();
                let _ = tcp.set_nodelay(true);
                conns.spawn(async move {
                    let _guard = guard;
                    connection(tcp, peer, s, hs).await;
                });
            }
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    }
    // Shutting down: let the connections close their sockets.
    while conns.join_next().await.is_some() {}
}

async fn connection(
    tcp: tokio::net::TcpStream,
    peer: SocketAddr,
    shared: Arc<Shared>,
    mut hs: HandshakeGuard,
) {
    let limit = shared.cfg.limits.handshake_timeout;
    let stream: Box<dyn IoDyn> = match &shared.cfg.tls {
        None => Box::new(tcp),
        Some(cfg) => {
            let acc = tokio_rustls::TlsAcceptor::from(cfg.clone());
            match tokio::time::timeout(limit, acc.accept(tcp)).await {
                Ok(Ok(s)) => Box::new(s),
                Ok(Err(e)) => {
                    debug!(peer = %peer.ip(), error = %e, "TLS handshake failed");
                    return;
                }
                Err(_) => {
                    debug!(peer = %peer.ip(), "TLS handshake timed out");
                    return;
                }
            }
        }
    };
    handle(stream, peer, shared, &mut hs).await;
}

trait IoDyn: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> IoDyn for T {}

/// The parsed request head.
struct Head {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

enum HeadError {
    Closed,
    TooLarge,
    Bad,
}

/// Reads the request head (and whatever followed it).
async fn read_head<S: AsyncRead + Unpin>(s: &mut S) -> Result<(Head, Vec<u8>), HeadError> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let n = s.read(&mut chunk).await.map_err(|_| HeadError::Closed)?;
        if n == 0 {
            return Err(HeadError::Closed);
        }
        buf.extend_from_slice(&chunk[..n]);
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(len)) => {
                let target = req.path.unwrap_or("");
                let (path, q) = target.split_once('?').unwrap_or((target, ""));
                let query = q
                    .split('&')
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect();
                let head = Head {
                    method: req.method.unwrap_or("").to_owned(),
                    path: path.to_owned(),
                    query,
                    headers: req
                        .headers
                        .iter()
                        .map(|h| {
                            (
                                h.name.to_owned(),
                                String::from_utf8_lossy(h.value).trim().to_owned(),
                            )
                        })
                        .collect(),
                };
                return Ok((head, buf[len..].to_vec()));
            }
            Ok(httparse::Status::Partial) => {
                if buf.len() > MAX_HEAD {
                    return Err(HeadError::TooLarge);
                }
            }
            Err(httparse::Error::TooManyHeaders) => return Err(HeadError::TooLarge),
            Err(_) => return Err(HeadError::Bad),
        }
    }
}

async fn respond<S: AsyncWrite + Unpin>(s: &mut S, status: u16, body: &str, json: bool) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "",
    };
    let mut r = format!("HTTP/1.1 {status} {reason}\r\n");
    if !body.is_empty() {
        r.push_str(if json {
            "content-type: application/json\r\n"
        } else {
            "content-type: text/plain;charset=UTF-8\r\n"
        });
    }
    if status == 429 {
        r.push_str("retry-after: 60\r\n");
    }
    r.push_str(&format!(
        "content-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n{body}",
        body.len()
    ));
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        let _ = s.write_all(r.as_bytes()).await;
        let _ = s.shutdown().await;
    })
    .await;
}

/// The client's address: the TCP peer, or behind a trusted proxy the last
/// `X-Forwarded-For` entry (the one the proxy itself added).
fn client_ip(head: &Head, peer: SocketAddr, trust_proxy: bool) -> IpAddr {
    if trust_proxy {
        if let Some(ip) = head
            .header("x-forwarded-for")
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse::<IpAddr>().ok())
        {
            return ip;
        }
    }
    peer.ip()
}

enum Kind {
    /// A listener; a pairing rendezvous carries its expiry (`pair=E`).
    Listen(String, Option<u64>),
    /// A device's dial; a pairing dial carries the expiry its ticket names.
    Connect(String, Option<u64>),
    Accept(String, String),
}

async fn handle(
    mut s: Box<dyn IoDyn>,
    peer: SocketAddr,
    shared: Arc<Shared>,
    hs: &mut HandshakeGuard,
) {
    let lim = shared.cfg.limits.clone();
    let (head, rest) = match tokio::time::timeout(lim.handshake_timeout, read_head(&mut s)).await {
        Err(_) => {
            debug!(peer = %peer.ip(), "request head timed out");
            return;
        }
        Ok(Err(HeadError::Closed)) => return,
        Ok(Err(HeadError::TooLarge)) => return respond(&mut s, 431, "", false).await,
        Ok(Err(HeadError::Bad)) => return respond(&mut s, 400, "", false).await,
        Ok(Ok(h)) => h,
    };
    hs.done();
    let ip = client_ip(&head, peer, shared.cfg.trust_proxy);
    let obs = shared.cfg.observer.clone();
    let refuse = |code| {
        if let Some(o) = &obs {
            o.refused();
        }
        code
    };

    // Health: only from this host, not through a proxy (no fingerprint
    // from outside: a bare 404 there like any unknown path).
    let local = peer.ip().is_loopback() && head.header("x-forwarded-for").is_none();
    if head.path == "/healthz" {
        return respond(&mut s, if local { 200 } else { refuse(404) }, "", false).await;
    }
    // The operator's live counts per hash (`relay users list --server`):
    // the same rule as `/healthz`, a bare 404 from anywhere else. Hashes
    // only; labels stay in the file.
    if head.path == "/healthz/users" {
        if !local || head.method != "GET" {
            return respond(&mut s, refuse(404), "", false).await;
        }
        let m: serde_json::Map<String, serde_json::Value> = usage(&shared)
            .into_iter()
            .map(|(h, (l, n))| (hex(&h), serde_json::json!({"listeners": l, "sessions": n})))
            .collect();
        let v = serde_json::json!({"hashes": m});
        return respond(&mut s, 200, &v.to_string(), true).await;
    }
    if !head.path.starts_with("/v1/") {
        return respond(&mut s, refuse(404), "", false).await;
    }
    // The credential before anything else (the Worker refuses there too,
    // before its Durable Object is touched). A pairing dial carries no
    // credential but the dial token of a pairing code and a ticket; it is
    // refused exactly like a wrong credential unless the ticket is one of
    // an accepted user's for the rendezvous the token leads to (docs 02.08
    // "Pairing through the relay"). Every pairing dial counts against its
    // address's own rate.
    let auth = head.header("authorization").unwrap_or("");
    let pairing_dial = head.path == "/v1/connect" && auth.starts_with(crate::pairing::SCHEME);
    if pairing_dial && note_pair_dial(&shared, ip) {
        debug!(client = %ip, "pairing dial refused (rate limited)");
        return respond(&mut s, refuse(429), "too many attempts", false).await;
    }
    let ident = if pairing_dial {
        pairing_dial_owner(&shared, &head, auth).map(|(c, e)| (c, Some(e)))
    } else {
        let token = auth.strip_prefix("Bearer ").map(str::trim).unwrap_or("");
        shared.creds.identify(token).map(|c| (c, None))
    };
    let Some((cred, pair_expires)) = ident else {
        let limited = note_failure(&shared, ip);
        if limited {
            debug!(client = %ip, "credential refused (rate limited)");
            return respond(&mut s, refuse(429), "too many attempts", false).await;
        }
        info!(client = %ip, path = %head.path, "credential refused");
        let body = match shared.cfg.refusal_message.as_deref() {
            Some(m) if !m.is_empty() => format!("unauthorized\n{m}"),
            _ => "unauthorized".to_owned(),
        };
        return respond(&mut s, refuse(401), &body, false).await;
    };
    if head.method != "GET" {
        return respond(&mut s, refuse(405), "", false).await;
    }
    let kind = match head.path.as_str() {
        "/v1/version" => {
            let v = serde_json::json!({"relay": "yahui", "protocol": PROTOCOL,
                                       "version": shared.cfg.version, "kind": "selfhost"});
            return respond(&mut s, 200, &v.to_string(), true).await;
        }
        "/v1/check" => return respond(&mut s, 204, "", false).await,
        "/v1/listen" | "/v1/connect" | "/v1/accept" => head.path.clone(),
        _ => return respond(&mut s, refuse(404), "not found", false).await,
    };
    let is_ws = head
        .header("upgrade")
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let key = head.header("sec-websocket-key").map(str::to_owned);
    let (true, Some(key)) = (is_ws, key) else {
        return respond(&mut s, refuse(426), "expected a WebSocket", false).await;
    };
    let id = |k: &str| {
        head.query
            .get(k)
            .filter(|v| crate::client::is_relay_id(v))
            .cloned()
    };
    let kind = match kind.as_str() {
        "/v1/listen" => match head.query.get("pair") {
            None => id("id").map(|i| Kind::Listen(i, None)),
            Some(e) => match e.parse::<u64>() {
                Ok(e) if crate::pairing::expiry_ok(e, crate::pairing::now_unix()) => {
                    id("id").map(|i| Kind::Listen(i, Some(e)))
                }
                _ => return respond(&mut s, refuse(400), "bad pairing", false).await,
            },
        },
        "/v1/connect" => id("to").map(|i| Kind::Connect(i, pair_expires)),
        _ => match (id("id"), head.query.get("s")) {
            (Some(r), Some(sid)) if crate::client::is_relay_id(sid) => {
                Some(Kind::Accept(r, sid.clone()))
            }
            (Some(_), _) => return respond(&mut s, refuse(400), "bad session", false).await,
            _ => None,
        },
    };
    let Some(kind) = kind else {
        return respond(&mut s, refuse(400), "bad relay id", false).await;
    };

    let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::unbounded_channel::<Outbound>();
    let me = Outbox {
        tx,
        budget: Arc::new(Semaphore::new(lim.buffer_bytes)),
        conn,
        cred,
    };
    let creds = &shared.creds;
    // A listener id belongs to the user that registered it: another user's
    // credential is told it is not there, exactly as for an unknown id (no
    // hint that it exists), and changes nothing.
    let mine = |l: &Outbox| creds.same_user(&l.cred, &cred);
    // Registration decides (under the lock) whether the upgrade happens.
    let now = crate::pairing::now_unix();
    let reg = {
        let mut r = shared.reg.lock().unwrap();
        r.pairing.retain(|_, p| p.expires > now || !p.used);
        match &kind {
            Kind::Listen(id, pair) => match r.listeners.get(id) {
                // A live listener of another user stays untouched (one whose
                // credential was revoked may be replaced).
                Some(l) if !mine(l) && creds.live(&l.cred) => Err((404, "machine not listening")),
                // A rendezvous that has had its one session is not opened again.
                _ if pair.is_some() && r.pairing.get(id).is_some_and(|p| p.used) => {
                    Err((404, "machine not listening"))
                }
                _ if pair.is_some()
                    && r.pairing
                        .iter()
                        .filter(|(pid, p)| {
                            *pid != id
                                && !p.used
                                && p.expires > now
                                && r.listeners.get(*pid).is_some_and(mine)
                        })
                        .count()
                        >= lim.max_pairing_listeners_per_user =>
                {
                    Err((429, "too many pairing listeners"))
                }
                None if r.listeners.len() >= lim.max_listeners => Err((503, "relay full")),
                _ => Ok(Reg::Listener(id.clone(), *pair)),
            },
            Kind::Connect(to, pair) => {
                // A credential reaches ordinary listeners only; a pairing
                // dial only the live, unused rendezvous of its ticket.
                let target = r.listeners.get(to).is_some_and(mine)
                    && match pair {
                        None => !r.pairing.contains_key(to),
                        Some(e) => r
                            .pairing
                            .get(to)
                            .is_some_and(|p| !p.used && p.expires == *e && p.expires > now),
                    };
                if !target {
                    Err((404, "machine not listening"))
                } else if r.sessions.len() >= lim.max_sessions
                    || r.sessions.values().filter(|x| &x.listener == to).count()
                        >= lim.max_sessions_per_listener
                {
                    Err((503, "relay full"))
                } else {
                    // A rendezvous takes exactly one device session.
                    if pair.is_some() {
                        if let Some(p) = r.pairing.get_mut(to) {
                            p.used = true;
                        }
                        info!(client = %ip, listener = short(to), "pairing dial admitted");
                    }
                    let sid = crate::client::new_relay_id();
                    r.sessions.insert(
                        sid.clone(),
                        Session {
                            listener: to.clone(),
                            device: me.clone(),
                            machine: None,
                        },
                    );
                    Ok(Reg::Device(sid))
                }
            }
            Kind::Accept(rid, sid) => match r.sessions.get_mut(sid) {
                // Only the listener the device asked for, and only once.
                Some(sess)
                    if &sess.listener == rid
                        && sess.machine.is_none()
                        && creds.same_user(&sess.device.cred, &cred) =>
                {
                    sess.machine = Some(me.clone());
                    Ok(Reg::Machine(sid.clone()))
                }
                _ => Err((404, "no such session")),
            },
        }
    };
    let reg = match reg {
        Ok(r) => r,
        Err((code, body)) => {
            if code == 503 {
                warn!(client = %ip, "listener or session limit reached");
            }
            return respond(&mut s, refuse(code), body, false).await;
        }
    };
    // The upgrade.
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept}\r\n\r\n"
    );
    let wrote = tokio::time::timeout(lim.handshake_timeout, async {
        s.write_all(resp.as_bytes()).await?;
        s.flush().await
    })
    .await;
    if !matches!(wrote, Ok(Ok(()))) {
        unregister(&shared, &reg_key(&reg), &me);
        return;
    }
    let wscfg = WebSocketConfig::default()
        .max_message_size(Some(lim.max_message))
        .max_frame_size(Some(lim.max_message))
        .max_write_buffer_size(lim.buffer_bytes + lim.max_message + 4096);
    let ws =
        tokio_tungstenite::WebSocketStream::from_partially_read(s, rest, Role::Server, Some(wscfg))
            .await;
    if let Some(o) = &obs {
        o.connection();
    }
    // Announce: a listener replaces an older one; a device's session opens
    // at its listener; an accepted session is ready on both sides.
    let session = match &reg {
        Reg::Listener(id, pair) => {
            let old = {
                let mut r = shared.reg.lock().unwrap();
                // Another user took the id during the upgrade: theirs stays
                // (and a rendezvous used meanwhile stays used).
                if r.listeners
                    .get(id)
                    .is_some_and(|l| !creds.same_user(&l.cred, &cred) && creds.live(&l.cred))
                    || (pair.is_some() && r.pairing.get(id).is_some_and(|p| p.used))
                {
                    Err(())
                } else {
                    match pair {
                        Some(e) => {
                            r.pairing.insert(
                                id.clone(),
                                PairListener {
                                    expires: *e,
                                    used: false,
                                },
                            );
                        }
                        None => {
                            r.pairing.remove(id);
                        }
                    }
                    Ok(r.listeners.insert(id.clone(), me.clone()))
                }
            };
            let Ok(old) = old else {
                me.close(1008, "not listening");
                pump(ws, rx, me.clone(), None, &shared).await;
                return;
            };
            if let Some(old) = old {
                old.close(4000, "replaced");
            }
            if let Some(e) = *pair {
                // Confirmed (an older relay says nothing: the hub then
                // knows it cannot pair through it), and closed at expiry.
                me.control(Message::text(format!(r#"{{"t":"pairing","until":{e}}}"#)));
                let (sh, id2, me2) = (shared.clone(), id.clone(), me.clone());
                tokio::spawn(async move {
                    let left = e.saturating_sub(crate::pairing::now_unix());
                    tokio::time::sleep(Duration::from_secs(left)).await;
                    let mine = sh
                        .reg
                        .lock()
                        .unwrap()
                        .listeners
                        .get(&id2)
                        .is_some_and(|l| l.conn == me2.conn);
                    if mine {
                        debug!(listener = short(&id2), "pairing listener expired");
                        me2.close(1000, "pairing expired");
                    }
                });
                info!(client = %ip, listener = short(id), "pairing listener connected");
            } else {
                info!(client = %ip, listener = short(id), "listener connected");
            }
            None
        }
        Reg::Device(sid) => {
            let r = shared.reg.lock().unwrap();
            let to = r
                .sessions
                .get(sid)
                .map(|x| x.listener.clone())
                .unwrap_or_default();
            if let Some(l) = r.listeners.get(&to) {
                l.control(Message::text(format!(r#"{{"t":"open","s":"{sid}"}}"#)));
            }
            drop(r);
            info!(client = %ip, listener = short(&to), session = short(sid), "session opened");
            // Not accepted in time: closed (the client waits 10 s).
            let (sh, sid2, me2) = (shared.clone(), sid.clone(), me.clone());
            let wait = lim.accept_timeout;
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                let pending = sh
                    .reg
                    .lock()
                    .unwrap()
                    .sessions
                    .get(&sid2)
                    .is_some_and(|x| x.machine.is_none() && x.device.conn == me2.conn);
                if pending {
                    debug!(session = short(&sid2), "session not accepted in time");
                    me2.close(1011, "not accepted");
                }
            });
            Some((sid.clone(), true))
        }
        Reg::Machine(sid) => {
            let r = shared.reg.lock().unwrap();
            let ready = Message::text(r#"{"t":"ready"}"#);
            me.control(ready.clone());
            if let Some(x) = r.sessions.get(sid) {
                x.device.control(ready);
            }
            debug!(session = short(sid), "session ready");
            Some((sid.clone(), false))
        }
    };
    pump(ws, rx, me.clone(), session, &shared).await;
    unregister(&shared, &reg_key(&reg), &me);
}

/// What an upgraded socket is.
enum Reg {
    /// With a pairing rendezvous's expiry.
    Listener(String, Option<u64>),
    Device(String),
    Machine(String),
}

enum RegKey {
    Listener(String),
    Session(String),
}

fn reg_key(r: &Reg) -> RegKey {
    match r {
        Reg::Listener(id, _) => RegKey::Listener(id.clone()),
        Reg::Device(s) | Reg::Machine(s) => RegKey::Session(s.clone()),
    }
}

/// Removes a socket's registration; closing one side of a session closes
/// the other.
fn unregister(shared: &Shared, key: &RegKey, me: &Outbox) {
    let mut r = shared.reg.lock().unwrap();
    match key {
        RegKey::Listener(id) => {
            if r.listeners.get(id).is_some_and(|o| o.conn == me.conn) {
                r.listeners.remove(id);
                // An unused rendezvous may be listened on again (the hub
                // reconnecting); a used one is remembered until it expires.
                if r.pairing.get(id).is_some_and(|p| !p.used) {
                    r.pairing.remove(id);
                }
                info!(listener = short(id), "listener disconnected");
            }
        }
        RegKey::Session(sid) => {
            let mine = r.sessions.get(sid).is_some_and(|x| {
                x.device.conn == me.conn || x.machine.as_ref().is_some_and(|m| m.conn == me.conn)
            });
            if mine {
                if let Some(x) = r.sessions.remove(sid) {
                    for o in std::iter::once(x.device).chain(x.machine) {
                        if o.conn != me.conn {
                            o.close(1000, "peer closed");
                        }
                    }
                    debug!(session = short(sid), "session closed");
                }
            }
        }
    }
}

/// Moves messages: what arrives is forwarded (binary, to the session's
/// peer, within the peer's byte budget: a slow reader holds back the fast
/// writer) or answered (`ping`); what is queued for this socket is sent.
/// Ends on close, error, idle, a stuck peer or shutdown.
async fn pump<S>(
    ws: tokio_tungstenite::WebSocketStream<S>,
    mut rx: mpsc::UnboundedReceiver<Outbound>,
    me: Outbox,
    session: Option<(String, bool)>,
    shared: &Arc<Shared>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let lim = &shared.cfg.limits;
    let idle = lim.idle_timeout;
    let (mut sink, mut source) = ws.split();
    let last = Arc::new(Mutex::new(Instant::now()));
    let (bytes_in, bytes_out) = (AtomicU64::new(0), AtomicU64::new(0));
    let since = Instant::now();
    let mut shutdown = shared.shutdown.clone();
    let reader = async {
        loop {
            let left = idle.saturating_sub(last.lock().unwrap().elapsed());
            let m = tokio::select! {
                m = source.next() => m,
                _ = tokio::time::sleep(left) => {
                    if last.lock().unwrap().elapsed() >= idle {
                        debug!("socket idle; closed");
                        break;
                    }
                    continue;
                }
                _ = shutdown.changed() => {
                    me.close(1001, "going away");
                    break;
                }
            };
            let Some(Ok(m)) = m else { break };
            *last.lock().unwrap() = Instant::now();
            match m {
                Message::Text(t) if t.as_str() == "ping" => {
                    // Within this socket's budget: a client that only
                    // sends pings and never reads cannot grow the queue.
                    if let Ok(p) = me.budget.clone().try_acquire_many_owned(4) {
                        let _ = me.tx.send((Message::text("pong"), Some(p)));
                    }
                }
                Message::Binary(b) => {
                    let Some((sid, is_device)) = &session else {
                        continue;
                    };
                    let peer = {
                        let r = shared.reg.lock().unwrap();
                        r.sessions.get(sid).and_then(|x| {
                            if *is_device {
                                x.machine.clone()
                            } else {
                                Some(x.device.clone())
                            }
                        })
                    };
                    // Before `ready` there is no peer: dropped (the Worker too).
                    let Some(peer) = peer else { continue };
                    let n = b.len().max(1) as u32;
                    let permit =
                        match tokio::time::timeout(idle, peer.budget.clone().acquire_many_owned(n))
                            .await
                        {
                            Ok(Ok(p)) => p,
                            _ => {
                                debug!(session = short(sid), "peer does not read; closed");
                                break;
                            }
                        };
                    bytes_in.fetch_add(b.len() as u64, Ordering::Relaxed);
                    if let Some(o) = &shared.cfg.observer {
                        o.frame(&b);
                    }
                    if peer.tx.send((Message::Binary(b), Some(permit))).is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {} // text control from clients: none in protocol 1
            }
        }
    };
    let writer = async {
        while let Some((m, permit)) = rx.recv().await {
            let close = matches!(m, Message::Close(_));
            let n = match &m {
                Message::Binary(b) => b.len() as u64,
                _ => 0,
            };
            match tokio::time::timeout(idle, sink.send(m)).await {
                Ok(Ok(())) => {}
                _ => break,
            }
            drop(permit);
            bytes_out.fetch_add(n, Ordering::Relaxed);
            *last.lock().unwrap() = Instant::now();
            if close {
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
    };
    tokio::pin!(reader, writer);
    let writer_done = tokio::select! {
        _ = &mut reader => false,
        _ = &mut writer => true,
    };
    if !writer_done {
        // Flush what is queued (a close frame at least), briefly.
        me.close(1000, "closed");
        let _ = tokio::time::timeout(Duration::from_secs(2), &mut writer).await;
    }
    if let Some((sid, is_device)) = &session {
        debug!(
            session = short(sid),
            side = if *is_device { "device" } else { "hub" },
            secs = since.elapsed().as_secs(),
            bytes_in = bytes_in.load(Ordering::Relaxed),
            bytes_out = bytes_out.load(Ordering::Relaxed),
            "session socket ended"
        );
    }
}

/// Records a pairing dial; true when this address is over its rate.
fn note_pair_dial(shared: &Shared, ip: IpAddr) -> bool {
    count_per_minute(
        &shared.pair_dials,
        ip,
        shared.cfg.limits.pairing_dials_per_minute,
    )
}

/// The accepted hash a pairing dial's ticket names and the expiry it was
/// made for, when everything holds: the header parses, the expiry is near
/// and ahead, the dialled id is the one the dial token leads to, and the
/// ticket is an accepted user's for that id and expiry.
fn pairing_dial_owner(shared: &Shared, head: &Head, auth: &str) -> Option<([u8; 32], u64)> {
    let p = crate::pairing::parse_authorization(auth)?;
    let id = crate::pairing::rendezvous_id(&p.token);
    let to_ok = head
        .query
        .get("to")
        .is_some_and(|to| crate::pairing::ct_eq_str(to, &id));
    let when_ok = crate::pairing::expiry_ok(p.expires, crate::pairing::now_unix());
    let owner = shared.creds.pairing_ticket_owner(&id, p.expires, &p.ticket);
    match (to_ok && when_ok, owner) {
        (true, Some(h)) => Some((h, p.expires)),
        _ => None,
    }
}

/// Records a refused credential; true when this address is over its rate.
fn note_failure(shared: &Shared, ip: IpAddr) -> bool {
    count_per_minute(
        &shared.failures,
        ip,
        shared.cfg.limits.auth_failures_per_minute,
    )
}

/// Counts one event of `ip` in a one-minute window; true when over `per_min`.
fn count_per_minute(
    map: &Mutex<HashMap<IpAddr, (Instant, u32)>>,
    ip: IpAddr,
    per_min: u32,
) -> bool {
    let mut f = map.lock().unwrap();
    if f.len() > 10_000 {
        // Bounded memory: forget old entries.
        f.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(60));
        if f.len() > 10_000 {
            f.clear();
        }
    }
    let e = f.entry(ip).or_insert((Instant::now(), 0));
    if e.0.elapsed() >= Duration::from_secs(60) {
        *e = (Instant::now(), 0);
    }
    e.1 = e.1.saturating_add(1);
    e.1 > per_min
}

// ---------------------------------------------------------------------
// TLS with certificates reloaded from files.

/// A certificate resolver whose certificate can be replaced while running.
#[derive(Debug)]
pub struct ReloadableCert {
    current: RwLock<Arc<rustls::sign::CertifiedKey>>,
}

impl rustls::server::ResolvesServerCert for ReloadableCert {
    fn resolve(
        &self,
        _hello: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(self.current.read().unwrap().clone())
    }
}

impl ReloadableCert {
    pub fn load(
        cert: &std::path::Path,
        key: &std::path::Path,
    ) -> Result<Arc<ReloadableCert>, String> {
        Ok(Arc::new(ReloadableCert {
            current: RwLock::new(load_certified_key(cert, key)?),
        }))
    }
    pub fn reload(&self, cert: &std::path::Path, key: &std::path::Path) -> Result<(), String> {
        let k = load_certified_key(cert, key)?;
        *self.current.write().unwrap() = k;
        Ok(())
    }
}

fn load_certified_key(
    cert: &std::path::Path,
    key: &std::path::Path,
) -> Result<Arc<rustls::sign::CertifiedKey>, String> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let cb = std::fs::read(cert).map_err(|e| format!("{}: {e}", cert.display()))?;
    let kb = std::fs::read(key).map_err(|e| format!("{}: {e}", key.display()))?;
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&cb)
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{}: {e}", cert.display()))?;
    if chain.is_empty() {
        return Err(format!("{}: no certificate", cert.display()));
    }
    let pk = PrivateKeyDer::from_pem_slice(&kb).map_err(|e| format!("{}: {e}", key.display()))?;
    let signer = rustls::crypto::ring::sign::any_supported_type(&pk)
        .map_err(|e| format!("{}: {e}", key.display()))?;
    Ok(Arc::new(rustls::sign::CertifiedKey::new(chain, signer)))
}

/// A TLS server configuration (TLS 1.2 and 1.3, HTTP/1.1) using `certs`.
pub fn tls_config(certs: Arc<ReloadableCert>) -> Result<Arc<rustls::ServerConfig>, String> {
    let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_no_client_auth()
    .with_cert_resolver(certs);
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(c))
}

// ---------------------------------------------------------------------
// `relay serve`: files, signals, reloads.

/// What `yahui-gateway relay serve` runs.
pub struct RunOptions {
    pub listen: SocketAddr,
    pub credentials_file: std::path::PathBuf,
    pub tls_cert: Option<std::path::PathBuf>,
    pub tls_key: Option<std::path::PathBuf>,
    pub trust_proxy: bool,
    pub limits: Limits,
    pub version: String,
    /// How often the credentials file and certificates are looked at
    /// (SIGHUP reloads at once).
    pub reload_interval: Duration,
    pub observer: Option<Arc<dyn Observer>>,
    /// `--refusal-message` (checked here).
    pub refusal_message: Option<String>,
}

/// A users file that admits someone (else the relay does not start).
pub fn parse_users(text: &str) -> Result<UsersFile, String> {
    let f = UsersFile::parse(text)?;
    if !f.accepts_anyone() {
        return Err("no enabled user with a credential hash".into());
    }
    Ok(f)
}

fn read_credentials(path: &std::path::Path) -> Result<(String, UsersFile), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let f = parse_users(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((text, f))
}

fn describe_users(f: &UsersFile) -> String {
    f.users
        .iter()
        .map(|u| {
            let hs: Vec<String> = u.hashes.iter().map(short_hash).collect();
            format!("{}{}", hs.join("+"), if u.enabled { "" } else { "(off)" })
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(unix)]
fn warn_mode(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = std::fs::metadata(path) {
        if m.permissions().mode() & 0o077 != 0 {
            warn!(
                file = %path.display(),
                "the credentials file is readable by others; chmod 600 it"
            );
        }
    }
}
#[cfg(not(unix))]
fn warn_mode(_path: &std::path::Path) {}

fn stamp(p: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Runs the relay until SIGTERM or SIGINT; prints one JSON line on stdout
/// once listening (`{"event":"listening","addr":…,"tls":…}`).
pub async fn run(o: RunOptions) -> Result<(), String> {
    o.limits.validate()?;
    let refusal_message = o
        .refusal_message
        .as_deref()
        .map(valid_refusal_message)
        .transpose()?
        .filter(|m| !m.is_empty());
    let (mut text, users) = read_credentials(&o.credentials_file)
        .map_err(|e| format!("no accepted credential, not starting: {e}"))?;
    warn_mode(&o.credentials_file);
    info!(users = users.users.len(), hashes = %describe_users(&users), "credentials loaded");
    let creds = Credentials::with_users(users.users.clone());
    if let Some(ob) = &o.observer {
        ob.credentials(creds.len());
    }
    let certs = match (&o.tls_cert, &o.tls_key) {
        (Some(c), Some(k)) => Some((ReloadableCert::load(c, k)?, c.clone(), k.clone())),
        (None, None) => None,
        _ => return Err("--tls-cert and --tls-key go together".into()),
    };
    let tls = match &certs {
        Some((c, _, _)) => Some(tls_config(c.clone())?),
        None => None,
    };
    let server = Server::start(
        Config {
            listen: o.listen,
            tls: tls.clone(),
            trust_proxy: o.trust_proxy,
            limits: o.limits.clone(),
            version: o.version.clone(),
            observer: o.observer.clone(),
            refusal_message,
        },
        creds.clone(),
    )
    .await
    .map_err(|e| format!("{}: {e}", o.listen))?;
    {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(
            out,
            "{}",
            serde_json::json!({"event": "listening", "addr": server.addr.to_string(),
                               "tls": tls.is_some()})
        );
        let _ = out.flush();
    }
    info!(
        addr = %server.addr,
        tls = tls.is_some(),
        trust_proxy = o.trust_proxy,
        protocol = PROTOCOL,
        version = %o.version,
        "relay listening"
    );
    if !o.listen.ip().is_loopback() && tls.is_none() && !o.trust_proxy {
        warn!("plain HTTP on a public address: put a TLS proxy in front or use --tls-cert");
    }
    let mut cert_stamp = certs.as_ref().map(|(_, c, k)| (stamp(c), stamp(k)));
    #[cfg(unix)]
    let (mut hup, mut term, mut int) = {
        use tokio::signal::unix::{signal, SignalKind};
        (
            signal(SignalKind::hangup()).map_err(|e| e.to_string())?,
            signal(SignalKind::terminate()).map_err(|e| e.to_string())?,
            signal(SignalKind::interrupt()).map_err(|e| e.to_string())?,
        )
    };
    let mut tick = tokio::time::interval(o.reload_interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        #[cfg(unix)]
        let forced = tokio::select! {
            _ = tick.tick() => false,
            _ = hup.recv() => true,
            _ = term.recv() => break,
            _ = int.recv() => break,
        };
        #[cfg(not(unix))]
        let forced = {
            tick.tick().await;
            false
        };
        // Credentials: a changed file is applied (sockets of credentials
        // no longer accepted are closed); a file that is empty or not valid
        // (e.g. read while being rewritten in place) keeps the previous set.
        // A valid users file with nobody enabled is applied: nobody is
        // accepted then.
        match std::fs::read_to_string(&o.credentials_file) {
            Ok(t) if forced || t != text => match UsersFile::parse(&t) {
                Ok(f) => {
                    text = t;
                    if forced {
                        warn_mode(&o.credentials_file);
                    }
                    info!(users = f.users.len(), hashes = %describe_users(&f), "credentials reloaded");
                    if !f.accepts_anyone() {
                        warn!("no enabled user in the credentials file: every client is refused");
                    }
                    creds.set_users(f.users);
                    if let Some(ob) = &o.observer {
                        ob.credentials(creds.len());
                    }
                }
                Err(e) => {
                    if forced || !t.trim().is_empty() {
                        warn!(error = %e, kept = creds.len(), "credentials file not applied; keeping the previous set");
                    }
                }
            },
            Ok(_) => {}
            Err(e) => {
                if forced {
                    warn!(error = %e, "credentials file unreadable; keeping the previous set");
                }
            }
        }
        if let Some((c, cp, kp)) = &certs {
            let now = (stamp(cp), stamp(kp));
            if forced || Some(now) != cert_stamp {
                cert_stamp = Some(now);
                match c.reload(cp, kp) {
                    Ok(()) => info!("certificate reloaded"),
                    Err(e) => {
                        warn!(error = %e, "certificate not reloaded; keeping the previous one")
                    }
                }
            }
        }
    }
    info!("shutting down");
    server.shutdown(Duration::from_secs(5)).await;
    Ok(())
}

/// `relay users list --server ADDR`: the live listeners and sessions per
/// hash (hex) of the relay on this host (`/healthz/users`, loopback only).
pub async fn live_usage(addr: &str) -> Result<HashMap<String, (u64, u64)>, String> {
    let req = "GET /healthz/users HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let fut = async {
        let mut s = tokio::net::TcpStream::connect(addr)
            .await
            .map_err(|e| format!("{addr}: {e}"))?;
        s.write_all(req.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut b = Vec::new();
        s.read_to_end(&mut b).await.map_err(|e| e.to_string())?;
        Ok::<_, String>(b)
    };
    let b = tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .map_err(|_| format!("{addr}: timed out"))??;
    let t = String::from_utf8_lossy(&b);
    if !t.starts_with("HTTP/1.1 200") {
        return Err(format!(
            "{addr} did not answer (a relay of an older version, or not on this host)"
        ));
    }
    let body = t.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    Ok(v["hashes"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, x)| {
                    (
                        k.clone(),
                        (
                            x["listeners"].as_u64().unwrap_or(0),
                            x["sessions"].as_u64().unwrap_or(0),
                        ),
                    )
                })
                .collect()
        })
        .unwrap_or_default())
}

/// `relay health`: whether a relay answers `/healthz` on this host.
pub async fn health(addr: &str) -> bool {
    let req = "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let fut = async {
        let mut s = tokio::net::TcpStream::connect(addr).await.ok()?;
        s.write_all(req.as_bytes()).await.ok()?;
        let mut b = [0u8; 32];
        let n = s.read(&mut b).await.ok()?;
        Some(b[..n].starts_with(b"HTTP/1.1 200"))
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(5), fut).await,
        Ok(Some(true))
    )
}
