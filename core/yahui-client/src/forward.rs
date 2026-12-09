//! Port forwarding for `localhost` links (`forward.*`,
//! docs/01-overview/01.06-forwarding.md).
//!
//! A forward is one local listener for one (machine, remote port): every
//! connection accepted on it becomes a stream over the machine's selected
//! route, which the machine's source connects to its own loopback port.
//! The listener lives in this library (inside the Mac app, inside the
//! phone app): forwards last as long as the [`Client`], never longer, and
//! are not saved (a click makes one again).
//!
//! - [`Client::forward_open`]: the forward of (machine, port), made on
//!   first use (probe first: `connection_refused` when nothing listens
//!   there), reused afterwards.
//! - [`Client::forwards`], [`Client::forward_stop`],
//!   [`Client::subscribe_forwards`] (state changes at once, counts at most
//!   every [`COUNTS_INTERVAL`]).
//! - [`plan_link`] / [`Client::open_link`]: what to open for a link in a
//!   message.
//!
//! Routes: a stream uses the route selected when its local connection is
//! accepted. A route that goes away breaks the streams on it; the listener
//! stays (`reconnecting`), and connections accepted while no route exists
//! wait up to [`ROUTE_WAIT`] for one.

use crate::client::{Client, WeakClient};
use crate::conn::{CallError, Connection};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{broadcast, watch};
use tracing::debug;
use yahui_protocol::forward::pump::{Pump, PumpEnd, PumpOptions, PumpStats};
use yahui_protocol::forward::{
    FORWARDS_MAX, FORWARD_CONNECT, FORWARD_PROBE, STREAMS_PER_FORWARD_MAX,
};
use yahui_protocol::MachineId;

/// How long a connection accepted while no route reaches the machine
/// waits for one before it is closed.
pub const ROUTE_WAIT: Duration = Duration::from_secs(10);
/// Count changes (connections, bytes) are reported at most this often.
pub const COUNTS_INTERVAL: Duration = Duration::from_millis(500);
/// Ports after the preferred one tried before the OS picks one.
pub const LOCAL_PORT_SEARCH: u16 = 32;
/// A remote port below 1024 is offered locally at this plus the port
/// (80 → 10080, 443 → 10443): no privileged port is ever bound.
pub const LOW_PORT_OFFSET: u16 = 10000;
/// A machine missing from the machine list this many checks in a row
/// (a check per [`COUNTS_INTERVAL`] or event) has been removed.
const REMOVED_AFTER_MISSES: u32 = 3;

/// Where a forward is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ForwardState {
    /// Being made: listener bound, the machine's port being probed.
    Starting,
    /// Listening; a route reaches the machine.
    Active,
    /// Listening; no route reaches the machine now (new connections wait
    /// for one; open ones broke).
    Reconnecting,
    /// Could not be made (no listener). `reason`: `connection_refused`,
    /// `forbidden`, `no_route`, `local_port_unavailable`, `resource_limit`,
    /// `protocol_unavailable`, `connect_failed`, … Opening it again retries.
    Failed { reason: String },
    /// Ended (stopped, machine removed, client gone); no longer listed.
    Stopped,
}

/// The last thing that went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForwardFailure {
    pub code: String,
    pub message: String,
}

/// A forward as the manager shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForwardInfo {
    pub id: String,
    pub machine: MachineId,
    pub remote_port: u16,
    /// 0 while starting or failed before a listener existed.
    pub local_port: u16,
    /// `http://localhost:<local_port>/` (0: none).
    pub local_url: String,
    pub state: ForwardState,
    pub open_connections: u32,
    pub total_connections: u64,
    /// Bytes from the machine to this device.
    pub bytes_in: u64,
    /// Bytes from this device to the machine.
    pub bytes_out: u64,
    pub last_error: Option<ForwardFailure>,
    pub created_ms: i64,
    pub last_used_ms: i64,
}

/// A forward changed (its state at once; counts throttled). A `Stopped`
/// one is gone from [`Client::forwards`].
#[derive(Debug, Clone)]
pub enum ForwardEvent {
    Changed(ForwardInfo),
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum ForwardError {
    #[error("no hub reaches machine {0}")]
    NoRoute(MachineId),
    /// `code`: as in [`ForwardState::Failed`].
    #[error("{code}: {message}")]
    Refused { code: String, message: String },
}

impl ForwardError {
    pub fn code(&self) -> String {
        match self {
            ForwardError::NoRoute(_) => "no_route".into(),
            ForwardError::Refused { code, .. } => code.clone(),
        }
    }

    fn refused(code: &str, message: impl Into<String>) -> ForwardError {
        ForwardError::Refused {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<CallError> for ForwardError {
    fn from(e: CallError) -> Self {
        let message = e.api().map(|a| a.message).unwrap_or_else(|| e.to_string());
        ForwardError::Refused {
            code: e.code().unwrap_or_else(|| "disconnected".into()),
            message,
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct FwMut {
    state: ForwardState,
    local_port: u16,
    last_error: Option<ForwardFailure>,
    /// Consecutive checks the machine was not listed.
    misses: u32,
}

/// An open connection's counters and, once made, its stream end.
type LiveStream = (Arc<PumpStats>, Option<Pump>);

/// One forward.
struct Fw {
    id: String,
    machine: MachineId,
    remote_port: u16,
    created_ms: i64,
    m: Mutex<FwMut>,
    /// Set once the forward ends: listeners stop, streams are reset.
    stop: watch::Sender<bool>,
    /// Set once starting is over (either way).
    settled: watch::Sender<bool>,
    open: AtomicU32,
    total: AtomicU64,
    done_in: AtomicU64,
    done_out: AtomicU64,
    /// Open connections: their counters, and their stream end once made
    /// (an entry is removed when its stream ends).
    live: Mutex<HashMap<u64, LiveStream>>,
    next_local: AtomicU64,
    last_used_ms: AtomicI64,
    dirty: AtomicBool,
}

impl Fw {
    fn info(&self) -> ForwardInfo {
        let m = self.m.lock().unwrap();
        let (mut bin, mut bout) = (
            self.done_in.load(Ordering::Relaxed),
            self.done_out.load(Ordering::Relaxed),
        );
        for (s, _) in self.live.lock().unwrap().values() {
            bin += s.received.load(Ordering::Relaxed);
            bout += s.sent.load(Ordering::Relaxed);
        }
        ForwardInfo {
            id: self.id.clone(),
            machine: self.machine.clone(),
            remote_port: self.remote_port,
            local_port: m.local_port,
            local_url: if m.local_port == 0 {
                String::new()
            } else {
                format!("http://localhost:{}/", m.local_port)
            },
            state: m.state.clone(),
            open_connections: self.open.load(Ordering::Relaxed),
            total_connections: self.total.load(Ordering::Relaxed),
            bytes_in: bin,
            bytes_out: bout,
            last_error: m.last_error.clone(),
            created_ms: self.created_ms,
            last_used_ms: self.last_used_ms.load(Ordering::Relaxed),
        }
    }

    fn state(&self) -> ForwardState {
        self.m.lock().unwrap().state.clone()
    }

    fn stopped(&self) -> bool {
        *self.stop.borrow()
    }

    fn touch(&self) {
        self.last_used_ms.store(now_ms(), Ordering::Relaxed);
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn set_error(&self, code: &str, message: impl Into<String>) {
        self.m.lock().unwrap().last_error = Some(ForwardFailure {
            code: code.into(),
            message: message.into(),
        });
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn stream_ended(&self, seq: u64, end: &PumpEnd) {
        if let Some((s, _)) = self.live.lock().unwrap().remove(&seq) {
            self.done_in
                .fetch_add(s.received.load(Ordering::Relaxed), Ordering::Relaxed);
            self.done_out
                .fetch_add(s.sent.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        self.open.fetch_sub(1, Ordering::Relaxed);
        if let PumpEnd::Reset { reason, .. } = end {
            if !matches!(
                reason.as_str(),
                "closed" | "client_gone" | "client_shutdown"
            ) {
                self.set_error(reason, format!("a connection ended: {reason}"));
            }
        }
        self.dirty.store(true, Ordering::Relaxed);
    }
}

/// Every forward of one client.
pub(crate) struct Forwards {
    st: Mutex<FwList>,
    events: broadcast::Sender<ForwardEvent>,
}

#[derive(Default)]
struct FwList {
    list: Vec<Arc<Fw>>,
    next: u64,
    watcher: bool,
}

impl Default for Forwards {
    fn default() -> Self {
        Forwards {
            st: Mutex::new(FwList::default()),
            events: broadcast::channel(256).0,
        }
    }
}

impl Drop for Forwards {
    fn drop(&mut self) {
        self.stop_all("client_shutdown");
    }
}

enum Claim {
    Existing(Arc<Fw>),
    New(Arc<Fw>),
}

impl Forwards {
    fn emit(&self, fw: &Fw) {
        fw.dirty.store(false, Ordering::Relaxed);
        let _ = self.events.send(ForwardEvent::Changed(fw.info()));
    }

    fn set_state(&self, fw: &Fw, state: ForwardState) {
        {
            let mut m = fw.m.lock().unwrap();
            if m.state == state || m.state == ForwardState::Stopped {
                return;
            }
            m.state = state;
        }
        self.emit(fw);
    }

    /// The live forward of (machine, port), or a new one in `starting`
    /// (a failed one is replaced), atomically.
    fn claim(&self, machine: &MachineId, port: u16) -> Result<Claim, ForwardError> {
        let mut st = self.st.lock().unwrap();
        if let Some(i) = st
            .list
            .iter()
            .position(|f| &f.machine == machine && f.remote_port == port)
        {
            if !matches!(st.list[i].state(), ForwardState::Failed { .. }) {
                return Ok(Claim::Existing(st.list[i].clone()));
            }
            st.list.remove(i);
        }
        let live = st
            .list
            .iter()
            .filter(|f| !matches!(f.state(), ForwardState::Failed { .. }))
            .count();
        if live >= FORWARDS_MAX {
            return Err(ForwardError::refused(
                "resource_limit",
                format!("at most {FORWARDS_MAX} forwards at once; stop one first"),
            ));
        }
        st.next += 1;
        let now = now_ms();
        let fw = Arc::new(Fw {
            id: format!("fw{}", st.next),
            machine: machine.clone(),
            remote_port: port,
            created_ms: now,
            m: Mutex::new(FwMut {
                state: ForwardState::Starting,
                local_port: 0,
                last_error: None,
                misses: 0,
            }),
            stop: watch::channel(false).0,
            settled: watch::channel(false).0,
            open: AtomicU32::new(0),
            total: AtomicU64::new(0),
            done_in: AtomicU64::new(0),
            done_out: AtomicU64::new(0),
            live: Mutex::new(HashMap::new()),
            next_local: AtomicU64::new(1),
            last_used_ms: AtomicI64::new(now),
            dirty: AtomicBool::new(false),
        });
        st.list.push(fw.clone());
        Ok(Claim::New(fw))
    }

    fn get(&self, id: &str) -> Option<Arc<Fw>> {
        self.st
            .lock()
            .unwrap()
            .list
            .iter()
            .find(|f| f.id == id)
            .cloned()
    }

    fn all(&self) -> Vec<Arc<Fw>> {
        self.st.lock().unwrap().list.clone()
    }

    /// Ends a forward: listeners closed, open connections reset, unlisted.
    fn stop(&self, fw: &Arc<Fw>, reason: Option<&str>) {
        self.st.lock().unwrap().list.retain(|f| !Arc::ptr_eq(f, fw));
        if fw.stop.send_replace(true) {
            return;
        }
        fw.settled.send_replace(true);
        {
            let mut m = fw.m.lock().unwrap();
            m.state = ForwardState::Stopped;
            if let Some(r) = reason {
                m.last_error = Some(ForwardFailure {
                    code: r.into(),
                    message: format!("stopped: {r}"),
                });
            }
        }
        let live: Vec<Pump> = fw
            .live
            .lock()
            .unwrap()
            .values()
            .filter_map(|(_, p)| p.clone())
            .collect();
        for p in live {
            p.reset("closed");
        }
        self.emit(fw);
    }

    /// Stops every forward (the client is shutting down).
    pub(crate) fn stop_all(&self, reason: &str) {
        for fw in self.all() {
            self.stop(&fw, Some(reason));
        }
    }

    /// Stops the forwards of a machine the user removed.
    pub(crate) fn stop_machine(&self, machine: &MachineId, reason: &str) {
        for fw in self.all().into_iter().filter(|f| &f.machine == machine) {
            self.stop(&fw, Some(reason));
        }
    }

    /// Follows routes (active ↔ reconnecting), removed machines and
    /// throttled count changes.
    fn refresh(&self, c: &Client) {
        let machines = c.machines();
        for fw in self.all() {
            let state = fw.state();
            if matches!(state, ForwardState::Active | ForwardState::Reconnecting) {
                let listed = machines.iter().any(|m| m.id == fw.machine);
                let removed = {
                    let mut m = fw.m.lock().unwrap();
                    m.misses = if listed { 0 } else { m.misses + 1 };
                    m.misses >= REMOVED_AFTER_MISSES
                };
                if removed {
                    self.stop(&fw, Some("machine_removed"));
                    continue;
                }
                let next = if c.route_conn(&fw.machine).is_some() {
                    ForwardState::Active
                } else {
                    ForwardState::Reconnecting
                };
                if next != state {
                    self.set_state(&fw, next);
                    continue;
                }
            }
            if fw.dirty.load(Ordering::Relaxed) {
                self.emit(&fw);
            }
        }
    }
}

async fn watch_routes(client: WeakClient) {
    let mut rx = match client.upgrade() {
        Some(c) => c.subscribe(),
        None => return,
    };
    let mut tick = tokio::time::interval(COUNTS_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            r = rx.recv() => if matches!(r, Err(broadcast::error::RecvError::Closed)) { return },
            _ = tick.tick() => {}
        }
        let Some(c) = client.upgrade() else { return };
        c.forwards_state().refresh(&c);
    }
}

impl Client {
    /// Forward changes (see [`ForwardEvent`]).
    pub fn subscribe_forwards(&self) -> broadcast::Receiver<ForwardEvent> {
        self.forwards_state().events.subscribe()
    }

    /// Every forward (failed ones included; stopped ones are gone).
    pub fn forwards(&self) -> Vec<ForwardInfo> {
        self.forwards_state()
            .all()
            .iter()
            .map(|f| f.info())
            .collect()
    }

    pub fn forward_info(&self, id: &str) -> Option<ForwardInfo> {
        self.forwards_state().get(id).map(|f| f.info())
    }

    /// Stops a forward: its listener closes, its open connections are
    /// reset. `false`: no such forward.
    pub fn forward_stop(&self, id: &str) -> bool {
        let f = self.forwards_state();
        match f.get(id) {
            Some(fw) => {
                f.stop(&fw, None);
                true
            }
            None => false,
        }
    }

    /// The forward of `remote_port` on `machine`: the existing one (any
    /// `local_port` asked for is then ignored), or a new one: a local
    /// listener (`local_port`, else the remote port when it is free and
    /// nothing on this device serves it, else the next free one; ports
    /// below 1024 map to [`LOW_PORT_OFFSET`] + port), then a probe of the
    /// machine's port. A failure leaves the forward `failed` in the list
    /// (opening it again retries) and is returned.
    pub async fn forward_open(
        &self,
        machine: &MachineId,
        remote_port: u16,
        local_port: Option<u16>,
    ) -> Result<ForwardInfo, ForwardError> {
        if remote_port == 0 || local_port == Some(0) {
            return Err(ForwardError::refused("invalid_port", "ports are 1..=65535"));
        }
        let fws = self.forwards_state();
        let fw = loop {
            match fws.claim(machine, remote_port)? {
                Claim::New(fw) => break fw,
                Claim::Existing(fw) => {
                    if fw.state() == ForwardState::Starting {
                        let mut s = fw.settled.subscribe();
                        let _ = s.wait_for(|s| *s).await;
                        continue;
                    }
                    fw.touch();
                    return Ok(fw.info());
                }
            }
        };
        {
            let mut st = fws.st.lock().unwrap();
            if !st.watcher {
                st.watcher = true;
                tokio::spawn(watch_routes(self.downgrade()));
            }
        }
        fws.emit(&fw);
        let r = self.start_forward(&fw, local_port).await;
        fw.settled.send_replace(true);
        match r {
            Ok(()) => Ok(fw.info()),
            Err(e) => {
                if !fw.stopped() {
                    {
                        let mut m = fw.m.lock().unwrap();
                        m.state = ForwardState::Failed { reason: e.code() };
                        m.last_error = Some(ForwardFailure {
                            code: e.code(),
                            message: e.to_string(),
                        });
                    }
                    fws.emit(&fw);
                }
                Err(e)
            }
        }
    }

    async fn start_forward(
        &self,
        fw: &Arc<Fw>,
        local_port: Option<u16>,
    ) -> Result<(), ForwardError> {
        let conn = self
            .route_conn(&fw.machine)
            .ok_or_else(|| ForwardError::NoRoute(fw.machine.clone()))?;
        // The probe comes before the local listener: on a machine that is this computer (a
        // machine added over ssh to itself) the listener would take the free remote port and
        // the probe would reach it, so a dead port would look alive and every connection
        // would loop back into the forward.
        conn.request(
            FORWARD_PROBE,
            json!({"machine_id": fw.machine, "port": fw.remote_port}),
        )
        .await?;
        let bound = bind_local(fw.remote_port, local_port).await?;
        fw.m.lock().unwrap().local_port = bound.port;
        if fw.stopped() {
            return Err(ForwardError::refused("stopped", "the forward was stopped"));
        }
        for l in bound.listeners {
            tokio::spawn(accept_loop(fw.clone(), l, self.downgrade()));
        }
        self.forwards_state().set_state(fw, ForwardState::Active);
        debug!(machine = %fw.machine, remote = fw.remote_port, local = bound.port, "forward active");
        Ok(())
    }

    /// What to open for `url`, a link in a message of a conversation on
    /// `machine` ([`plan_link`]): as is, or through the machine's forward
    /// of the link's port (made if needed) with the URL rewritten.
    pub async fn open_link(
        &self,
        machine: &MachineId,
        url: &str,
        machine_is_local: bool,
    ) -> Result<LinkOpen, ForwardError> {
        match plan_link(url, machine_is_local) {
            LinkPlan::AsIs => Ok(LinkOpen::AsIs {
                url: url.to_owned(),
            }),
            LinkPlan::Forward(l) => {
                let f = self.forward_open(machine, l.remote_port, None).await?;
                Ok(LinkOpen::Forwarded {
                    url: l.url(f.local_port),
                    forward: f,
                })
            }
        }
    }
}

/// What [`Client::open_link`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOpen {
    AsIs { url: String },
    Forwarded { url: String, forward: ForwardInfo },
}

async fn accept_loop(fw: Arc<Fw>, l: TcpListener, client: WeakClient) {
    let mut stop = fw.stop.subscribe();
    loop {
        let r = tokio::select! {
            r = l.accept() => r,
            _ = stop.wait_for(|s| *s) => return,
        };
        let tcp = match r {
            Ok((tcp, _)) => tcp,
            Err(_) => {
                // Out of descriptors or the like: try again shortly.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        tokio::spawn(serve_local(fw.clone(), client.clone(), tcp));
    }
}

/// The connection of a route to the forward's machine, waiting up to
/// [`ROUTE_WAIT`] for one.
async fn wait_route(fw: &Fw, client: &WeakClient) -> Option<Arc<Connection>> {
    let deadline = tokio::time::Instant::now() + ROUTE_WAIT;
    let mut stop = fw.stop.subscribe();
    loop {
        let c = client.upgrade()?;
        if fw.stopped() {
            return None;
        }
        if let Some(conn) = c.route_conn(&fw.machine) {
            return Some(conn);
        }
        let mut rx = c.subscribe();
        drop(c);
        tokio::select! {
            _ = rx.recv() => {}
            _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            _ = tokio::time::sleep_until(deadline) => return None,
            _ = stop.wait_for(|s| *s) => return None,
        }
    }
}

/// One accepted local connection: a stream over the machine's route.
async fn serve_local(fw: Arc<Fw>, client: WeakClient, tcp: TcpStream) {
    if fw.open.load(Ordering::Relaxed) as usize >= STREAMS_PER_FORWARD_MAX {
        fw.set_error(
            "resource_limit",
            format!("at most {STREAMS_PER_FORWARD_MAX} open connections per forward"),
        );
        return;
    }
    fw.open.fetch_add(1, Ordering::Relaxed);
    fw.total.fetch_add(1, Ordering::Relaxed);
    fw.touch();
    let Some(conn) = wait_route(&fw, &client).await else {
        fw.open.fetch_sub(1, Ordering::Relaxed);
        if !fw.stopped() {
            fw.set_error("no_route", format!("no hub reaches machine {}", fw.machine));
        }
        return;
    };
    let id = conn.new_stream_id();
    let seq = fw.next_local.fetch_add(1, Ordering::Relaxed);
    let weak_conn = Arc::downgrade(&conn);
    let fw2 = fw.clone();
    let stats = Arc::new(PumpStats::default());
    fw.live.lock().unwrap().insert(seq, (stats.clone(), None));
    let pump = Pump::new(
        id,
        tcp,
        conn.stream_sink(),
        PumpOptions::default(),
        stats,
        move |end| {
            if let Some(c) = weak_conn.upgrade() {
                c.remove_stream(id);
            }
            fw2.stream_ended(seq, &end);
        },
    );
    // (Unless it already ended: its entry is then gone.)
    if let Some(e) = fw.live.lock().unwrap().get_mut(&seq) {
        e.1 = Some(pump.clone());
    }
    if fw.stopped() {
        pump.reset("closed");
        return;
    }
    if !conn.add_stream(pump.clone()) {
        return;
    }
    let r = conn
        .request(
            FORWARD_CONNECT,
            json!({"machine_id": fw.machine, "port": fw.remote_port, "stream_id": id}),
        )
        .await;
    match r {
        Ok(_) if fw.stopped() => pump.reset("closed"),
        Ok(_) => {
            pump.start();
            // A connection got through: an earlier problem is over.
            if fw.m.lock().unwrap().last_error.take().is_some() {
                fw.dirty.store(true, Ordering::Relaxed);
            }
        }
        Err(e) => {
            conn.remove_stream(id);
            let e = ForwardError::from(e);
            debug!(machine = %fw.machine, port = fw.remote_port, error = %e, "forwarded connection refused");
            fw.set_error(&e.code(), e.to_string());
            pump.peer_gone(&e.code());
        }
    }
}

// ----------------------------------------------------------------------
// Local listener

struct Bound {
    listeners: Vec<TcpListener>,
    port: u16,
}

/// Whether something on this device already accepts on `port` (either
/// loopback family; a server on a wildcard address answers there too).
async fn served_locally(port: u16) -> bool {
    for ip in [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ] {
        let c = tokio::time::timeout(
            Duration::from_millis(300),
            TcpStream::connect(SocketAddr::new(ip, port)),
        )
        .await;
        if matches!(c, Ok(Ok(_))) {
            return true;
        }
    }
    false
}

fn bind_one(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let s = if addr.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    // Lets a port held only by closed connections (TIME_WAIT) be reused;
    // a live server on the port is found by `served_locally` first.
    s.set_reuseaddr(true)?;
    s.bind(addr)?;
    s.listen(256)
}

fn no_ipv6(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::AddrNotAvailable | std::io::ErrorKind::Unsupported
    ) || e.raw_os_error() == Some(97) // EAFNOSUPPORT (Linux)
        || e.raw_os_error() == Some(47) // EAFNOSUPPORT (macOS)
}

/// Listeners on `127.0.0.1:port` and `[::1]:port` (when this device has
/// IPv6), never a wildcard address; `None` when the port is taken.
async fn try_bind(port: u16) -> Option<Bound> {
    if port == 0 || served_locally(port).await {
        return None;
    }
    let v4 = bind_one(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)).ok()?;
    let mut listeners = vec![v4];
    match bind_one(SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port)) {
        Ok(l) => listeners.push(l),
        Err(e) if no_ipv6(&e) => {}
        Err(_) => return None,
    }
    Some(Bound { listeners, port })
}

async fn bind_local(remote: u16, wanted: Option<u16>) -> Result<Bound, ForwardError> {
    let unavailable = |p: u16| {
        ForwardError::refused(
            "local_port_unavailable",
            format!("local port {p} is in use on this device"),
        )
    };
    if let Some(p) = wanted {
        return try_bind(p).await.ok_or_else(|| unavailable(p));
    }
    let base = if remote < 1024 {
        LOW_PORT_OFFSET + remote
    } else {
        remote
    };
    for p in base..=base.saturating_add(LOCAL_PORT_SEARCH) {
        if let Some(b) = try_bind(p).await {
            return Ok(b);
        }
    }
    // Any port the OS gives, the same number on both families.
    for _ in 0..8 {
        let Ok(l) = bind_one(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0)) else {
            break;
        };
        let Ok(a) = l.local_addr() else { break };
        let mut listeners = vec![l];
        match bind_one(SocketAddr::new(Ipv6Addr::LOCALHOST.into(), a.port())) {
            Ok(l6) => listeners.push(l6),
            Err(e) if no_ipv6(&e) => {}
            Err(_) => continue,
        }
        return Ok(Bound {
            listeners,
            port: a.port(),
        });
    }
    Err(unavailable(base))
}

// ----------------------------------------------------------------------
// Links

/// What to do with a link from a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkPlan {
    /// Open it as written: the machine is this device, the host is not a
    /// loopback name, or it is not a web URL.
    AsIs,
    /// Open it through a forward of `remote_port` ([`LocalLink::url`]).
    Forward(LocalLink),
}

/// A loopback web URL of a remote machine, taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalLink {
    /// `http`, `https`, `ws`, `wss` as written (`http` for a bare
    /// `localhost:3000/path`).
    pub scheme: String,
    pub userinfo: Option<String>,
    /// `127.0.0.1` when written so, else `localhost`.
    pub host: String,
    pub remote_port: u16,
    /// Path, query and fragment exactly as written.
    pub rest: String,
}

impl LocalLink {
    /// The URL to open on this device: everything as written but the host
    /// (`localhost`, or `127.0.0.1`) and the port.
    pub fn url(&self, local_port: u16) -> String {
        let user = self
            .userinfo
            .as_deref()
            .map(|u| format!("{u}@"))
            .unwrap_or_default();
        format!(
            "{}://{user}{}:{local_port}{}",
            self.scheme, self.host, self.rest
        )
    }
}

/// Whether `host` (as written in a URL, brackets removed) names the
/// machine's loopback: `localhost`, `*.localhost`, `127.0.0.1`, `0.0.0.0`,
/// `::1`, `::`.
fn loopback_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let h = h.strip_suffix('.').unwrap_or(&h);
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a == Ipv4Addr::LOCALHOST || a.is_unspecified(),
        Ok(IpAddr::V6(a)) => a.is_loopback() || a.is_unspecified(),
        Err(_) => false,
    }
}

/// What to open for `url`, a link in a message of a conversation on a
/// machine (`machine_is_local`: that machine is this device). Loopback
/// links of a remote machine go through a forward: scheme, userinfo,
/// path, query and fragment are kept, the host becomes `localhost` (or
/// stays `127.0.0.1`), the port becomes the local one. HTTPS is forwarded
/// as bytes (the certificate is the remote server's own; a browser may
/// warn about it as it would on the machine).
pub fn plan_link(url: &str, machine_is_local: bool) -> LinkPlan {
    if machine_is_local {
        return LinkPlan::AsIs;
    }
    parse_local_link(url.trim()).map_or(LinkPlan::AsIs, LinkPlan::Forward)
}

fn parse_local_link(url: &str) -> Option<LocalLink> {
    let (scheme, rest, bare) = match url.find("://") {
        Some(i) => {
            let s = &url[..i];
            let ok = s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
            if !ok {
                return None;
            }
            (s.to_owned(), &url[i + 3..], false)
        }
        None => ("http".to_owned(), url, true),
    };
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        _ => return None,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(i) => (Some(authority[..i].to_owned()), &authority[i + 1..]),
        None => (None, authority),
    };
    let (host, port) = if let Some(r) = hostport.strip_prefix('[') {
        let close = r.find(']')?;
        let after = &r[close + 1..];
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':')?),
        };
        (&r[..close], port)
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    if host.is_empty() || !loopback_host(host) {
        return None;
    }
    let remote_port = match port {
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            p.parse::<u16>().ok()?
        }
        Some(_) => return None,
        // A bare `localhost/path` is likely not a web link at all.
        None if bare => return None,
        None => default_port,
    };
    if remote_port == 0 {
        return None;
    }
    if bare && userinfo.is_some() {
        return None;
    }
    let keep_ip = host == "127.0.0.1";
    Some(LocalLink {
        scheme,
        userinfo,
        host: if keep_ip { "127.0.0.1" } else { "localhost" }.to_owned(),
        remote_port,
        rest: tail.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fwd(url: &str) -> LocalLink {
        match plan_link(url, false) {
            LinkPlan::Forward(l) => l,
            LinkPlan::AsIs => panic!("{url} should be forwarded"),
        }
    }

    #[test]
    fn loopback_links_are_rewritten_and_keep_everything_else() {
        let l = fwd("http://localhost:3000/app?x=1#top");
        assert_eq!(l.remote_port, 3000);
        assert_eq!(l.url(3001), "http://localhost:3001/app?x=1#top");
        assert_eq!(
            fwd("http://127.0.0.1:8080").url(8080),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            fwd("https://0.0.0.0:8443/x").url(8444),
            "https://localhost:8444/x"
        );
        assert_eq!(
            fwd("ws://[::1]:5173/hmr").url(5173),
            "ws://localhost:5173/hmr"
        );
        assert_eq!(
            fwd("wss://app.localhost:9000/s?q#f").url(9001),
            "wss://localhost:9001/s?q#f"
        );
        assert_eq!(fwd("http://[::]:8000/").url(8000), "http://localhost:8000/");
        assert_eq!(
            fwd("HTTP://LOCALHOST:3000/A").url(3000),
            "HTTP://localhost:3000/A"
        );
        assert_eq!(
            fwd("http://user:pw@localhost:3000/p").url(3005),
            "http://user:pw@localhost:3005/p"
        );
        assert_eq!(
            fwd("localhost:3000/path?a=b").url(3000),
            "http://localhost:3000/path?a=b"
        );
        assert_eq!(fwd("127.0.0.1:9229").url(9230), "http://127.0.0.1:9230");
        assert_eq!(fwd("[::1]:4000#x").url(4000), "http://localhost:4000#x");
        // Default ports.
        assert_eq!(fwd("http://localhost/").remote_port, 80);
        assert_eq!(
            fwd("https://localhost?x").url(10443),
            "https://localhost:10443?x"
        );
        assert_eq!(fwd("http://[0:0:0:0:0:0:0:1]:81").remote_port, 81);
    }

    #[test]
    fn other_links_open_as_they_are() {
        for url in [
            "http://example.com:3000/",
            "http://10.0.0.5:3000/",
            "http://127.0.0.2:3000/",
            "http://192.168.1.2/",
            "http://localhost.example.com:3000/",
            "http://[fe80::1]:3000/",
            "ftp://localhost:21/",
            "file:///tmp/x",
            "localhost/path",
            "src/main.rs:12",
            "http://localhost:0/",
            "http://localhost:99999/",
            "http://localhost:abc/",
            "mailto:me@localhost",
        ] {
            assert_eq!(plan_link(url, false), LinkPlan::AsIs, "{url}");
        }
        // The machine is this device: a loopback link is its own.
        assert_eq!(plan_link("http://localhost:3000/", true), LinkPlan::AsIs);
    }
}
