//! The hub: authenticated client connections, the machine list with link
//! state, and routing by `machine_id` without translation (arch §2.4, §5.5,
//! §5.6; 02.01).

use crate::client::{hello_refusal, new_shared, ClientShared, MachinesWatch};
use crate::discovery::{MachineSpec, Provider};
use crate::io::OutQueue;
use crate::link::{biz_error, run_link, LinkConfig, LinkConn, LinkSink, PendingKind};
use crate::local::Peer;
use crate::store::{hex, random_bytes, DeviceFile, HubStore, StoreError};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::Notify;
use tracing::{info, warn};
use yahui_protocol::hub::{
    ConnectionState, Machine, MachineList, Transport, UnresolvedMachine, UpgradeRequired,
};
use yahui_protocol::jsonrpc::{Permission, RpcError, INVALID_PARAMS, METHOD_NOT_FOUND};
use yahui_protocol::methods::*;
use yahui_protocol::network::{LatencyKind, Meter, Purpose};
use yahui_protocol::version::{
    negotiate, supported_ranges, too_old, ConnectionInfo, HelloParams, HelloResult, Limits, Party,
    ProtocolRanges, ProtocolVersions, Route, AGENT, CATALOG, TERMINAL,
};
use yahui_protocol::{ApiError, ApiErrorCode, MachineId, Retry};

#[derive(Clone)]
pub struct HubConfig {
    pub state_dir: PathBuf,
    /// A fixed TLS listen address for devices (`hub run --listen`). `None`:
    /// devices may connect only when [`HubConfig::listen_settings`] and the
    /// owner allowed it.
    pub listen: Option<SocketAddr>,
    /// The network listener follows the owner's setting (`listen.json`,
    /// `hub.set_listening`): off until turned on, then every interface.
    pub listen_settings: bool,
    /// The owner's local socket (no TLS, no pairing): a connection from a
    /// process of the hub's own OS user is the owner with control
    /// permission ([`crate::local`]).
    pub listen_unix: Option<PathBuf>,
    /// Further addresses offered to devices, as given.
    pub advertise: Vec<String>,
    /// Offer only [`HubConfig::advertise`]: devices cannot dial the listen
    /// addresses themselves (a port forward, a proxy, a container), so
    /// neither those nor any name ([`HubConfig::names`], MagicDNS) is offered.
    pub advertise_only: bool,
    /// Host names that reach this computer (`name.local`), offered with
    /// the listener's port.
    pub names: Vec<String>,
    /// Tailscale command lines tried for this computer's MagicDNS name;
    /// empty: not looked up.
    pub tailscale_cli: Vec<String>,
    /// This computer's interface addresses (injectable for tests).
    pub interface_ips: Arc<dyn Fn() -> Vec<std::net::IpAddr> + Send + Sync>,
    /// How often the interfaces are checked for address changes.
    pub address_poll: Duration,
    /// Offer loopback addresses too (tests on one computer only).
    pub offer_loopback: bool,
    /// Time for a network connection to finish TLS and its first frame.
    pub handshake_timeout: Duration,
    /// Connections not yet authenticated, at most (others are dropped).
    pub max_unauthenticated: usize,
    /// … and at most this many from one source address.
    pub max_unauthenticated_per_ip: usize,
    /// Failed handshakes, hellos or claims from one address per minute
    /// before its connections are dropped unread for the rest of it.
    pub failures_per_minute: usize,
    /// How long a pairing code works.
    pub pairing_ttl: Duration,
    /// How long a claim through the relay waits for the owner's approval
    /// before it is declined.
    pub pairing_approval_timeout: Duration,
    /// The product version (`hub.status`; the app replaces a hub of another version).
    pub version: String,
    /// The name devices show for this hub (the computer's name).
    pub hub_name: String,
    /// In listing order; the local provider first.
    pub providers: Vec<Arc<dyn Provider>>,
    pub poll_interval: Duration,
    pub link: LinkConfig,
    /// Bound of each client connection's outbound queue.
    pub client_queue_bytes: usize,
    /// How often `devices.json` is checked for revocations.
    pub device_poll: Duration,
    /// Terminal view bounds on the hub → client hop.
    pub terminal: crate::terminal::TermLimits,
    /// Forwarded `DATA` held per client connection, at most
    /// ([`yahui_protocol::forward::HUB_BUFFER_PER_CLIENT_MAX`]; see [`crate::budget`]).
    pub forward_client_bytes: usize,
    /// … and for all clients together ([`yahui_protocol::forward::HUB_BUFFER_MAX`]).
    pub forward_hub_bytes: usize,
}

impl HubConfig {
    pub fn new(state_dir: PathBuf, listen: SocketAddr) -> HubConfig {
        HubConfig {
            state_dir,
            listen: Some(listen),
            listen_settings: false,
            listen_unix: None,
            advertise: Vec::new(),
            advertise_only: false,
            names: Vec::new(),
            tailscale_cli: Vec::new(),
            interface_ips: Arc::new(crate::addresses::interface_ips),
            address_poll: Duration::from_secs(5),
            offer_loopback: false,
            handshake_timeout: Duration::from_secs(5),
            max_unauthenticated: 64,
            max_unauthenticated_per_ip: 8,
            failures_per_minute: 20,
            pairing_ttl: crate::pairing::DEFAULT_TTL,
            pairing_approval_timeout: crate::pairing::APPROVAL_TIMEOUT,
            version: env!("CARGO_PKG_VERSION").into(),
            hub_name: "Yahui hub".into(),
            providers: Vec::new(),
            poll_interval: Duration::from_secs(2),
            link: LinkConfig::default(),
            client_queue_bytes: 16 * 1024 * 1024,
            device_poll: Duration::from_millis(200),
            terminal: crate::terminal::TermLimits::default(),
            forward_client_bytes: yahui_protocol::forward::HUB_BUFFER_PER_CLIENT_MAX,
            forward_hub_bytes: yahui_protocol::forward::HUB_BUFFER_MAX,
        }
    }
}

struct LinkEntry {
    spec: MachineSpec,
    incarnation: u64,
    state: ConnectionState,
    last_error: Option<String>,
    machine_id: Option<MachineId>,
    conn: Option<Arc<LinkConn>>,
    /// Versions and source ranges of the last connection (shown while offline).
    last_versions: Option<(ProtocolVersions, Option<ProtocolRanges>)>,
    /// The gateway version the last connection's source named (shown while
    /// offline; memory only).
    last_gateway_version: Option<String>,
    /// What the bridge reports it is doing (`updating`), while connecting.
    activity: Option<String>,
    stop: Arc<Notify>,
    /// Network Debug: the hub's side of this machine's link, across reconnects.
    meter: Arc<Meter>,
}

/// One machine link as Network Debug reports it ([`crate::netdebug`]).
pub(crate) struct NetLink {
    pub key: String,
    pub label: String,
    pub machine_id: Option<MachineId>,
    pub transport: String,
    pub state: ConnectionState,
    pub last_error: Option<String>,
    pub meter: Arc<Meter>,
    pub conn: Option<Arc<LinkConn>>,
}

#[derive(Default)]
struct State {
    links: Vec<LinkEntry>,
    clients: HashMap<u64, Arc<ClientShared>>,
    machine_cache: BTreeMap<String, String>,
    stopping: bool,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

pub struct Hub {
    cfg: HubConfig,
    store: HubStore,
    acceptor: tokio_rustls::TlsAcceptor,
    cache_epoch: String,
    hub_ranges: ProtocolRanges,
    state: Mutex<State>,
    next_conn: AtomicU64,
    next_incarnation: AtomicU64,
    shutdown: Notify,
    /// Network Debug: this process's identity and start.
    pub(crate) net: crate::netdebug::HubNet,
    /// Listener, addresses, pairing windows, device activity.
    pub(crate) owner: crate::owner::OwnerState,
    /// Forwarded bytes held for all clients ([`crate::budget`]).
    forward_budget: Arc<crate::budget::Budget>,
}

async fn accept_unix(
    l: &Option<tokio::net::UnixListener>,
) -> std::io::Result<tokio::net::UnixStream> {
    match l {
        Some(l) => l.accept().await.map(|(s, _)| s),
        None => std::future::pending().await,
    }
}

/// `hub.links`: every link of the hub with its state (hub-level, no machine).
pub const HUB_LINKS: &str = "hub.links";

/// Fields of a listed link beyond the protocol's, resolved or not: the
/// hub's own key of the machine (the app matches it with the machines it
/// added) and what its bridge reports it is doing (`activity`: `updating`
/// while a remote gateway is replaced).
fn link_extra(l: &LinkEntry) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("hub_key".into(), json!(l.spec.key));
    if let Some(a) = &l.activity {
        m.insert("activity".into(), json!(a));
    }
    m
}

/// Why a link is not online, as the machine list says it.
fn link_error(l: &LinkEntry) -> Option<ApiError> {
    l.last_error
        .as_ref()
        .map(|e| ApiError::new(ApiErrorCode::RuntimeOffline, e.clone(), Retry::Safe))
}

/// [`link_extra`] of a listed machine, and how a device reaches it.
fn machine_extra(l: &LinkEntry) -> serde_json::Map<String, Value> {
    let mut m = link_extra(l);
    // Step 2: the machine directory (how a paired device reaches it directly).
    if let Some(d) = l
        .spec
        .direct
        .as_deref()
        .and_then(|d| serde_json::from_str::<Value>(d).ok())
    {
        m.insert("direct".into(), d);
    }
    m
}

/// Which protocol a method belongs to (for per-machine version gating).
fn protocol_of(method: &str) -> Option<&'static str> {
    match method {
        CATALOG_GET | CATALOG_WATCH | WATCH_CLOSE | COMMAND_SUBMIT | COMMAND_GET
        | COMMAND_RESOLVE | WORKTREE_LIST | WORKSPACE_SHOWN => Some(CATALOG),
        m if m.starts_with("terminal.view.") => Some(TERMINAL),
        m if m.starts_with("agent.") => Some(AGENT),
        m if m.starts_with("files.") => Some(yahui_protocol::files::FILES),
        m if m.starts_with("git.") => Some(yahui_protocol::git::GIT),
        m if m.starts_with("forward.") => Some(yahui_protocol::forward::FORWARD),
        m if m.starts_with("attachment.") => Some(yahui_protocol::attachment::ATTACHMENT),
        m if m.starts_with("groups.") => Some(yahui_protocol::groups::GROUPS),
        m if m.starts_with("account_usage.") => Some(yahui_protocol::version::ACCOUNT_USAGE),
        _ => None,
    }
}

/// Methods only a `control` device may call (forwarding reaches what a
/// terminal reaches; attachments are part of sending; changing Workspace
/// Groups; changing account usage settings and asking for a reading).
fn is_write(method: &str) -> bool {
    matches!(
        method,
        COMMAND_SUBMIT
            | COMMAND_RESOLVE
            | TERMINAL_VIEW_OPEN
            | TERMINAL_VIEW_SEND
            | yahui_protocol::forward::FORWARD_PROBE
            | yahui_protocol::forward::FORWARD_CONNECT
    ) || yahui_protocol::attachment::ATTACHMENT_METHODS.contains(&method)
        || yahui_protocol::groups::GROUPS_WRITE_METHODS.contains(&method)
        || yahui_protocol::account_usage::ACCOUNT_USAGE_WRITE_METHODS.contains(&method)
}

/// Methods that open a stream of the client's connection (`stream_id`):
/// the hub routes its frames both ways.
fn opens_stream(method: &str) -> bool {
    method == yahui_protocol::forward::FORWARD_CONNECT
        || method == yahui_protocol::attachment::ATTACHMENT_WRITE
        || method == yahui_protocol::files::FILES_STREAM
}

/// Per-machine versions for one client (arch §5.6): the link speaks one
/// version per protocol (hub ∩ source); the client can use it when its own
/// range contains it. Otherwise the protocol is listed in `upgrade_required`
/// with the parties that are too old. A protocol the source does not offer
/// at all is simply absent (not an upgrade matter).
pub fn machine_versions(
    client: &ProtocolRanges,
    hub: &ProtocolRanges,
    link: &ProtocolVersions,
    source: Option<&ProtocolRanges>,
) -> (ProtocolVersions, Vec<UpgradeRequired>) {
    let mut versions = ProtocolVersions::new();
    let mut upgrades = Vec::new();
    for (p, cr) in client {
        let Some(hr) = hub.get(p) else { continue };
        let sr = source.and_then(|s| s.get(p).copied()).or_else(|| {
            link.get(p)
                .map(|v| yahui_protocol::version::VersionRange::new(*v, *v))
        });
        let Some(sr) = sr else { continue };
        match link.get(p) {
            Some(v) if cr.contains(*v) => {
                versions.insert(p.clone(), *v);
            }
            _ => {
                let mut who =
                    too_old(&[(Party::Client, *cr), (Party::Hub, *hr), (Party::Source, sr)]);
                if who.is_empty() {
                    // A common version exists but the link speaks a newer one
                    // than this client: the client is the one behind.
                    who.push(Party::Client);
                }
                upgrades.push(UpgradeRequired {
                    protocol: p.clone(),
                    too_old: who,
                });
            }
        }
    }
    (versions, upgrades)
}

impl Hub {
    pub fn new(cfg: HubConfig) -> Result<Arc<Hub>, StoreError> {
        let store = HubStore::open(&cfg.state_dir)?;
        let gate = Arc::new(crate::tls::KeyGate::default());
        let acceptor = crate::tls::acceptor(&store, gate.clone())?;
        let machine_cache = store.load_machine_cache();
        let owner = crate::owner::OwnerState::default();
        let forward_budget = crate::budget::Budget::new(cfg.forward_hub_bytes, None);
        let hub = Arc::new(Hub {
            owner,
            forward_budget,
            cfg,
            store,
            acceptor,
            cache_epoch: format!("hub-{}", hex(&random_bytes(8))),
            hub_ranges: supported_ranges(),
            state: Mutex::new(State {
                machine_cache,
                ..State::default()
            }),
            next_conn: AtomicU64::new(1),
            next_incarnation: AtomicU64::new(1),
            shutdown: Notify::new(),
            net: crate::netdebug::HubNet::new(),
        });
        let weak = Arc::downgrade(&hub);
        gate.set(move |key| weak.upgrade().is_some_and(|h| h.key_admissible(key)));
        Ok(hub)
    }

    pub fn config(&self) -> &HubConfig {
        &self.cfg
    }

    pub fn store(&self) -> &HubStore {
        &self.store
    }

    pub fn acceptor(&self) -> &tokio_rustls::TlsAcceptor {
        &self.acceptor
    }

    /// Runs until [`Hub::shutdown`] (or the returned error). Binds first.
    pub async fn run(self: &Arc<Self>) -> Result<(), String> {
        if self.cfg.listen.is_none() && self.cfg.listen_unix.is_none() && !self.cfg.listen_settings
        {
            return Err("nothing to listen on: give a TCP address or a local socket".into());
        }
        let unix = match &self.cfg.listen_unix {
            Some(p) => Some(crate::local::bind(p)?),
            None => None,
        };
        if let Some(addr) = self.cfg.listen {
            self.start_listening(&[addr])?;
        } else if self.cfg.listen_settings {
            // A port in use is reported in `hub.status`; the hub still serves its owner.
            if let Err(e) = self.apply_listen(&self.store.load_listen()) {
                warn!(error = %e, "devices cannot connect");
            }
        }
        if let Some(p) = &self.cfg.listen_unix {
            info!(gateway_id = self.store.gateway_id(), socket = %p.display(), "hub listening on its local socket");
        }
        // The relay listeners (step 3): its own, when one is configured and
        // enabled, and one per managing hub's relay (a machine hub).
        self.apply_relay("", self.store.load_relay());
        for (m, r) in self.store.load_manager_relays() {
            self.apply_relay(&m, Some(r));
        }
        let discovery = tokio::spawn(self.clone().discovery_loop());
        let devices = tokio::spawn(self.clone().device_loop());
        let addresses = tokio::spawn(self.clone().address_loop());
        loop {
            tokio::select! {
                a = accept_unix(&unix) => match a {
                    Ok(stream) => {
                        let hub = self.clone();
                        tokio::spawn(crate::client::serve_local(hub, stream));
                    }
                    Err(e) => {
                        warn!(error = %e, "accept on the local socket failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                },
                _ = self.shutdown.notified() => break,
            }
        }
        self.stop_listening();
        self.stop_relay();
        if let (Some(l), Some(p)) = (unix, &self.cfg.listen_unix) {
            drop(l);
            let _ = std::fs::remove_file(p);
        }
        discovery.abort();
        devices.abort();
        addresses.abort();
        self.stop_everything().await;
        info!("hub stopped");
        Ok(())
    }

    /// Asks [`Hub::run`] to stop: no new connections, clients disconnected,
    /// links closed and their bridges terminated.
    pub fn shutdown(&self) {
        self.shutdown.notify_one();
    }

    async fn stop_everything(&self) {
        let (clients, tasks) = {
            let mut st = self.state.lock().unwrap();
            st.stopping = true;
            for l in &st.links {
                l.stop.notify_one();
            }
            let clients: Vec<_> = st.clients.values().cloned().collect();
            (clients, std::mem::take(&mut st.tasks))
        };
        for c in clients {
            c.kill("hub shutting down");
        }
        for t in tasks {
            let _ = tokio::time::timeout(Duration::from_secs(5), t).await;
        }
    }

    // ------------------------------------------------------------------
    // Discovery

    async fn discovery_loop(self: Arc<Self>) {
        let mut last_good: Vec<Option<Vec<MachineSpec>>> = vec![None; self.cfg.providers.len()];
        loop {
            for (i, p) in self.cfg.providers.iter().enumerate() {
                match tokio::time::timeout(Duration::from_secs(10), p.load()).await {
                    Ok(Ok(specs)) => last_good[i] = Some(specs),
                    Ok(Err(e)) => {
                        warn!(provider = p.name(), error = %e, "machine discovery failed")
                    }
                    Err(_) => warn!(provider = p.name(), "machine discovery timed out"),
                }
            }
            let mut all: Vec<MachineSpec> = Vec::new();
            for specs in last_good.iter().flatten() {
                for s in specs {
                    if !all.iter().any(|x| x.key == s.key) {
                        all.push(s.clone());
                    }
                }
            }
            self.reconcile(all);
            tokio::time::sleep(self.cfg.poll_interval).await;
        }
    }

    /// Applies a new list of machine specs: starts, restarts and stops links.
    pub fn reconcile(self: &Arc<Self>, specs: Vec<MachineSpec>) {
        let mut st = self.state.lock().unwrap();
        if st.stopping {
            return;
        }
        let mut old: HashMap<String, LinkEntry> = st
            .links
            .drain(..)
            .map(|l| (l.spec.key.clone(), l))
            .collect();
        let mut changed = false;
        let mut new_links = Vec::with_capacity(specs.len());
        for spec in specs {
            match old.remove(&spec.key) {
                Some(mut e) if e.spec.bridge == spec.bridge => {
                    if e.spec != spec {
                        changed = true;
                    }
                    e.spec = spec;
                    new_links.push(e);
                }
                prev => {
                    let mut prev_meter = prev.as_ref().map(|p| p.meter.clone());
                    if let Some(p) = prev {
                        info!(key = %p.spec.key, "bridge command changed; restarting link");
                        p.stop.notify_one();
                    } else {
                        info!(key = %spec.key, label = %spec.label, "machine discovered");
                    }
                    changed = true;
                    let incarnation = self.next_incarnation.fetch_add(1, Ordering::Relaxed);
                    let stop = Arc::new(Notify::new());
                    // A changed bridge keeps the machine's counters.
                    let meter = prev_meter
                        .take()
                        .unwrap_or_else(|| Arc::new(Meter::new(LatencyKind::RoundTrip)));
                    let cached = st
                        .machine_cache
                        .get(&spec.key)
                        .map(|m| MachineId::from(m.as_str()));
                    let task = tokio::spawn(run_link(
                        self.clone() as Arc<dyn LinkSink>,
                        spec.key.clone(),
                        spec.label.clone(),
                        incarnation,
                        spec.bridge.clone(),
                        self.cfg.link.clone(),
                        stop.clone(),
                        meter.clone(),
                    ));
                    st.tasks.retain(|t| !t.is_finished());
                    st.tasks.push(task);
                    new_links.push(LinkEntry {
                        spec,
                        incarnation,
                        state: ConnectionState::Connecting,
                        last_error: None,
                        machine_id: cached,
                        conn: None,
                        last_versions: None,
                        last_gateway_version: None,
                        activity: None,
                        stop,
                        meter,
                    });
                }
            }
        }
        for (_, gone) in old {
            info!(key = %gone.spec.key, "machine no longer listed; closing its link");
            gone.stop.notify_one();
            if let Some(c) = gone.conn {
                c.close();
            }
            changed = true;
        }
        st.links = new_links;
        if changed {
            self.publish_machines(&st);
        }
    }

    // ------------------------------------------------------------------
    // Devices

    async fn device_loop(self: Arc<Self>) {
        // Its own registry and the replicas of the hubs that manage it.
        let mut last: Option<Vec<(std::path::PathBuf, u64, SystemTime)>> = None;
        loop {
            tokio::time::sleep(self.cfg.device_poll).await;
            let sig = Some(self.store.registry_signature());
            if sig == last {
                continue;
            }
            last = sig;
            match self.store.load_registry() {
                Ok(f) => self.enforce_devices(&f),
                Err(e) => warn!(error = %e, "could not read devices"),
            }
        }
    }

    /// Disconnects every connection whose device is revoked or gone.
    pub fn enforce_devices(&self, f: &DeviceFile) {
        let st = self.state.lock().unwrap();
        for c in st.clients.values() {
            if !c.local_owner && !f.is_active(&c.device_id) {
                c.kill("device revoked");
            }
        }
    }

    // ------------------------------------------------------------------
    // Clients

    /// Checks the first frame: it must be `session.hello` with a valid
    /// device id and token. Returns the connection and the hello reply, or
    /// the refusal to send before closing.
    pub fn authenticate(
        &self,
        frame: &[u8],
        peer: &Peer,
        out: Arc<OutQueue>,
        views: Arc<crate::terminal::ClientViews>,
        meter: Arc<Meter>,
    ) -> Result<(Arc<ClientShared>, Vec<u8>), Vec<u8>> {
        let v: Value = serde_json::from_slice(frame)
            .map_err(|_| hello_refusal(&Value::Null, "session.hello is required first"))?;
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        if v.get("method").and_then(Value::as_str) != Some(SESSION_HELLO) {
            return Err(hello_refusal(&id, "session.hello is required first"));
        }
        let params = v.get("params").cloned().unwrap_or(json!({}));
        let hello: HelloParams = serde_json::from_value(params.clone())
            .map_err(|e| hello_refusal(&id, &format!("invalid session.hello: {e}")))?;
        let (device, manager) = match peer {
            // The owner's local socket: the file permissions and the peer's
            // uid are the proof; no device, no token (crate::local).
            Peer::LocalOwner { .. } => (crate::local::owner_device(), None),
            // A device: the key it proved in the TLS handshake must be in
            // the registry (its own or a manager's copy) and not revoked.
            // Its claimed device id is ignored.
            Peer::Tcp { device_key, .. } => {
                match self
                    .store
                    .authenticate(&crate::store::sha256_hex(device_key))
                {
                    Ok(d) => d,
                    Err(r) => {
                        warn!(%peer, refusal = ?r, "device authentication failed");
                        return Err(Hub::key_refusal(&id, r));
                    }
                }
            }
        };
        let negotiated = negotiate(&self.hub_ranges, &hello.protocols);
        // Compressed frames on device connections only: the owner's local
        // socket gains nothing from them.
        let compression = match peer {
            Peer::LocalOwner { .. } => None,
            Peer::Tcp { .. } => yahui_protocol::frame::pick_codec(&hello.compression),
        };
        let conn_no = self.next_conn.fetch_add(1, Ordering::Relaxed);
        let client_id = format!("c_{}", hex(&random_bytes(12)));
        let mut shared = new_shared(
            peer.is_local_owner(),
            conn_no,
            client_id.clone(),
            device.id.clone(),
            device.permission.clone(),
            hello.protocols.clone(),
            negotiated.clone(),
            out,
            views,
            meter,
            match peer {
                Peer::LocalOwner { .. } => "local_socket",
                Peer::Tcp { .. } => "tls",
            },
            crate::budget::Budget::new(
                self.cfg.forward_client_bytes,
                Some(self.forward_budget.clone()),
            ),
        );
        shared.compression = compression;
        let shared = Arc::new(shared);
        if let Some(m) = &manager {
            let _ = shared.manager.set(m.clone());
        }
        // The device as sources know it (attachments are bound to it): its
        // key, the same on every hub and route; the owner of this hub.
        let _ = shared.caller_device.set(match peer {
            Peer::LocalOwner { .. } => format!("owner:{}", self.store.gateway_id()),
            Peer::Tcp { .. } if !device.key_sha256.is_empty() => {
                format!("key:{}", device.key_sha256.to_ascii_lowercase())
            }
            Peer::Tcp { .. } => format!("device:{}", device.id),
        });
        let mut capabilities = vec!["machines.watch".to_owned()];
        if negotiated.contains_key(CATALOG) {
            capabilities
                .extend(["catalog.read", "catalog.watch", "worktree.list", WORKSPACE_SHOWN].map(String::from));
            if device.permission == Permission::Control {
                capabilities.push("command.submit".into());
                capabilities.push("command.resolve".into());
            }
        }
        if negotiated.contains_key(TERMINAL) && device.permission == Permission::Control {
            capabilities.push("terminal.view".into());
        }
        // Reading files is open to read devices too (the source limits
        // them to workspace roots).
        if negotiated.contains_key(yahui_protocol::files::FILES) {
            capabilities.extend(yahui_protocol::files::FILES_METHODS.map(String::from));
        }
        // Git status and diffs too (workspace roots only).
        if negotiated.contains_key(yahui_protocol::git::GIT) {
            capabilities.extend(yahui_protocol::git::GIT_METHODS.map(String::from));
        }
        // Forwarding is terminal-equivalent reach: control devices only.
        if negotiated.contains_key(yahui_protocol::forward::FORWARD)
            && device.permission == Permission::Control
        {
            capabilities.extend(yahui_protocol::forward::FORWARD_METHODS.map(String::from));
        }
        // Attachments are part of sending: control devices only.
        if negotiated.contains_key(yahui_protocol::attachment::ATTACHMENT)
            && device.permission == Permission::Control
        {
            capabilities.extend(yahui_protocol::attachment::ATTACHMENT_METHODS.map(String::from));
        }
        // Workspace Groups: every device watches them; control devices change them.
        if negotiated.contains_key(yahui_protocol::groups::GROUPS) {
            capabilities.push(yahui_protocol::groups::GROUPS_WATCH.into());
            if device.permission == Permission::Control {
                capabilities
                    .extend(yahui_protocol::groups::GROUPS_WRITE_METHODS.map(String::from));
            }
        }
        // Account usage: every device watches it; control devices change
        // the settings and ask for a reading.
        if negotiated.contains_key(yahui_protocol::version::ACCOUNT_USAGE) {
            capabilities.push(yahui_protocol::account_usage::ACCOUNT_USAGE_WATCH.into());
            if device.permission == Permission::Control {
                capabilities.extend(
                    yahui_protocol::account_usage::ACCOUNT_USAGE_WRITE_METHODS.map(String::from),
                );
            }
        }
        // Reading conversations is open to read devices too.
        if negotiated.contains_key(AGENT) {
            capabilities.extend(
                [
                    yahui_protocol::agent::AGENT_WATCH,
                    yahui_protocol::agent::AGENT_HISTORY,
                    yahui_protocol::agent::AGENT_ITEMS,
                    yahui_protocol::agent::AGENT_CONTENT_READ,
                    yahui_protocol::agent::AGENT_REREAD,
                    yahui_protocol::agent::AGENT_COMMANDS,
                ]
                .map(String::from),
            );
        }
        let result = HelloResult {
            gateway_id: self.store.gateway_id().into(),
            protocols: negotiated,
            capabilities,
            cache_epoch: self.cache_epoch.clone(),
            connection: ConnectionInfo {
                id: format!("conn-{conn_no}").into(),
                route: match peer {
                    Peer::LocalOwner { .. } => Route::Loopback,
                    Peer::Tcp { peer, .. } if peer.ip().is_loopback() => Route::Loopback,
                    Peer::Tcp { relayed: true, .. } => Route::Relay,
                    Peer::Tcp { .. } => Route::Direct,
                },
                endpoint_id: None,
                authenticated: true,
            },
            limits: Limits {
                max_message_bytes: yahui_protocol::frame::MAX_FRAME_LEN as u64,
                max_page_items: 200,
                max_watch_queue_bytes: self.cfg.client_queue_bytes as u64,
            },
            compression: compression.map(String::from),
        };
        let mut r = serde_json::to_value(result).expect("serializes");
        r["device_id"] = json!(device.id);
        r["permission"] = json!(device.permission);
        // Where devices can reach this hub now (they keep the list fresh).
        r["addresses"] = json!(self.addresses());
        r["hub_name"] = json!(self.cfg.hub_name);
        // The relay (step 3): devices learn it (and a rotated credential)
        // only once authenticated.
        if let Some(relay) = self.relay_for_devices(manager.as_deref()) {
            r["relay"] = json!(relay);
        }
        if let Peer::Tcp { peer, local, .. } = peer {
            self.device_connected(&shared, *peer, *local);
        }
        info!(%peer, device = %device.id, name = %device.name, client = %client_id, "client connected");
        Ok((shared, crate::link::response(&id, Ok(r))))
    }

    /// Every connected client (owner and devices).
    pub(crate) fn clients_snapshot(&self) -> Vec<Arc<ClientShared>> {
        self.state
            .lock()
            .unwrap()
            .clients
            .values()
            .cloned()
            .collect()
    }

    pub fn register_client(&self, c: &Arc<ClientShared>) {
        self.state
            .lock()
            .unwrap()
            .clients
            .insert(c.conn_no, c.clone());
        // A revocation that raced with the hello.
        if let Ok(f) = self.store.load_registry() {
            if !c.local_owner && !f.is_active(&c.device_id) {
                c.kill("device revoked");
            }
        }
    }

    /// Forgets a connection and closes its watches and terminal views on
    /// the sources.
    pub fn unregister_client(&self, c: &Arc<ClientShared>) {
        self.state.lock().unwrap().clients.remove(&c.conn_no);
        self.owner_gone(c);
        self.device_disconnected(c);
        for (_, w) in c.net_watches.lock().unwrap().drain() {
            w.abort();
        }
        let watches: Vec<_> = c.watches.lock().unwrap().drain().collect();
        for (_, w) in watches {
            if let Some(link) = w.link.upgrade() {
                link.close_source_watch(&w.source_watch_id);
            }
        }
        for (view_id, v) in c.views.close_all() {
            if let Some(link) = v.link.upgrade() {
                link.close_source_view(&view_id);
            }
        }
        let streams: Vec<_> = c.streams.lock().unwrap().drain().collect();
        for (_, s) in streams {
            if let Some(link) = s.link.upgrade() {
                link.stream_client_gone(s.link_stream);
            }
        }
    }

    /// Forwarded `DATA` bytes the hub holds in its queues now, for all
    /// clients (diagnostics, tests).
    pub fn forward_buffered(&self) -> usize {
        self.forward_budget.held()
    }

    /// A forward stream frame from a client: routed by the client's
    /// stream id to its link (frames of unknown streams are dropped: the
    /// stream ended while they were on their way).
    pub fn stream_from_client(&self, c: &Arc<ClientShared>, frame: Vec<u8>) {
        let Some(f) = yahui_protocol::forward::decode(&frame) else {
            return;
        };
        let route = c
            .streams
            .lock()
            .unwrap()
            .get(&f.stream_id)
            .map(|s| (s.link.clone(), s.link_stream));
        if let Some((link, link_stream)) = route {
            if let Some(link) = link.upgrade() {
                link.stream_from_client(link_stream, frame, &c.forward_budget);
            }
        }
    }

    /// Handles a request after hello. `Err` is answered by the caller.
    pub fn dispatch(
        &self,
        c: &Arc<ClientShared>,
        method: &str,
        req: Value,
        purpose: Purpose,
    ) -> Result<(), RpcError> {
        let id = req["id"].clone();
        match method {
            MACHINES_WATCH => {
                let wid = c.new_watch_id();
                let st = self.state.lock().unwrap();
                let list = self.machine_list(&st, &c.ranges);
                c.machine_watches.lock().unwrap().insert(
                    wid.clone(),
                    MachinesWatch {
                        seq: 0,
                        last: list.clone(),
                    },
                );
                c.respond(
                    &id,
                    Ok(
                        json!({"watch_id": wid, "cache_epoch": self.cache_epoch, "seq": "0",
                              "snapshot": list}),
                    ),
                    purpose,
                );
                Ok(())
            }
            WATCH_CLOSE => {
                let Some(wid) = req["params"].get("watch_id").and_then(Value::as_str) else {
                    return Err(RpcError {
                        code: INVALID_PARAMS,
                        message: "invalid params: missing watch_id".into(),
                        data: None,
                    });
                };
                if c.machine_watches.lock().unwrap().remove(wid).is_some() {
                    c.respond(&id, Ok(json!({"closed": true})), purpose);
                    return Ok(());
                }
                let routed = c.watches.lock().unwrap().remove(wid);
                match routed.and_then(|w| w.link.upgrade().map(|l| (l, w.source_watch_id))) {
                    Some((link, swid)) => {
                        if link.forward_watch_close(c, id.clone(), &swid).is_err() {
                            c.respond(&id, Ok(json!({"closed": true})), purpose);
                        }
                    }
                    None => c.respond(&id, Ok(json!({"closed": false})), purpose),
                }
                Ok(())
            }
            HUB_LINKS => {
                c.respond(&id, Ok(self.link_list()), purpose);
                Ok(())
            }
            TERMINAL_VIEW_SEND | TERMINAL_VIEW_CLOSE | TERMINAL_VIEW_READ_SELECTION => {
                self.view_follow_up(c, method, req, purpose)
            }
            _ => self.forward(c, method, req, purpose),
        }
    }

    /// `terminal.view.send` / `close` / `read_selection`: routed by the view the hub recorded
    /// for this client connection (arch §5.5). A view of another
    /// connection, or one this hub does not know, is answered as the source
    /// answers an unknown view.
    fn view_follow_up(
        &self,
        c: &Arc<ClientShared>,
        method: &str,
        mut req: Value,
        purpose: Purpose,
    ) -> Result<(), RpcError> {
        let id = req["id"].clone();
        if !c.negotiated.contains_key(TERMINAL) {
            return Err(biz_error(
                ApiErrorCode::ProtocolUnavailable,
                "the terminal protocol was not negotiated on this connection",
                Retry::Never,
            ));
        }
        let Some(view_id) = req["params"]
            .get("view_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Err(RpcError {
                code: INVALID_PARAMS,
                message: "invalid params: view_id must be a string".into(),
                data: None,
            });
        };
        if method == TERMINAL_VIEW_SEND && c.permission != Permission::Control {
            return Err(biz_error(
                ApiErrorCode::Forbidden,
                "this device has read permission only",
                Retry::Never,
            ));
        }
        req["caller"] = json!({"client_id": c.client_id, "permission": c.permission});
        if method == TERMINAL_VIEW_CLOSE {
            // Closing is allowed for every device (it only gives up a view).
            let Some(view) = c.views.remove(&view_id) else {
                c.respond(&id, Ok(json!({"closed": false})), purpose);
                return Ok(());
            };
            match view.link.upgrade() {
                Some(link) => {
                    link.unroute_view(&view_id);
                    if link.forward(c, req, PendingKind::Plain, purpose).is_err() {
                        // The link is gone, and with it the view.
                        c.respond(&id, Ok(json!({"closed": true})), purpose);
                    }
                }
                None => c.respond(&id, Ok(json!({"closed": true})), purpose),
            }
            return Ok(());
        }
        let Some((queue, link)) = c.views.get(&view_id) else {
            return Err(biz_error(
                ApiErrorCode::Unknown("view_not_found".into()),
                "no such terminal view on this connection",
                Retry::Never,
            ));
        };
        if queue.is_closed() {
            return Err(biz_error(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            ));
        }
        let Some(link) = link.upgrade() else {
            return Err(biz_error(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            ));
        };
        // A selection read is not an input: lost with the link, it simply
        // failed.
        let kind = if method == TERMINAL_VIEW_SEND {
            PendingKind::ViewSend
        } else {
            PendingKind::Plain
        };
        link.forward(c, req, kind, purpose)
    }

    fn forward(
        &self,
        c: &Arc<ClientShared>,
        method: &str,
        mut req: Value,
        purpose: Purpose,
    ) -> Result<(), RpcError> {
        let Some(machine) = req
            .get("params")
            .and_then(|p| p.get("machine_id"))
            .and_then(Value::as_str)
            .map(MachineId::from)
        else {
            return Err(RpcError {
                code: METHOD_NOT_FOUND,
                message: format!("method not found: {method}"),
                data: None,
            });
        };
        if is_write(method) && c.permission != Permission::Control {
            return Err(biz_error(
                ApiErrorCode::Forbidden,
                "this device has read permission only",
                Retry::Never,
            ));
        }
        let (link, local_link) = {
            let st = self.state.lock().unwrap();
            let l = st
                .links
                .iter()
                .find(|l| l.machine_id.as_ref() == Some(&machine) && l.conn.is_some());
            (
                l.and_then(|l| l.conn.clone()),
                l.is_some_and(|l| l.spec.transport == Transport::Local),
            )
        };
        let Some(link) = link else {
            let mut details = serde_json::Map::new();
            details.insert("machine_id".into(), json!(machine));
            return Err(RpcError::business(
                &ApiError::new(
                    ApiErrorCode::RuntimeOffline,
                    format!("machine {machine} is not reachable through this hub"),
                    Retry::Safe,
                )
                .with_details(details),
            ));
        };
        if let Some(p) = protocol_of(method) {
            let (versions, _) = machine_versions(
                &c.ranges,
                &self.hub_ranges,
                &link.versions,
                link.source_ranges.as_ref(),
            );
            if !versions.contains_key(p) {
                return Err(biz_error(
                    ApiErrorCode::ProtocolUnavailable,
                    format!("the {p} protocol has no common version for machine {machine}"),
                    Retry::Never,
                ));
            }
        }
        // `local`: the client is on the source's machine (this hub's owner
        // socket, and a local link to the source): it may refer to files
        // there instead of uploading them.
        req["caller"] = json!({
            "client_id": c.client_id,
            "permission": c.permission,
            "device": c.caller_device.get(),
            "local": c.local_owner && local_link,
        });
        if method == TERMINAL_VIEW_OPEN {
            let limits = self.cfg.terminal.clone();
            match c.views.reserve(limits.max_views) {
                crate::terminal::Reserve::Ok => {}
                crate::terminal::Reserve::Limit => {
                    let mut d = serde_json::Map::new();
                    d.insert("max_views".into(), json!(limits.max_views));
                    return Err(RpcError::business(
                        &ApiError::new(
                            ApiErrorCode::ResourceLimit,
                            format!(
                                "a client connection may hold at most {} terminal views",
                                limits.max_views
                            ),
                            Retry::UserAction,
                        )
                        .with_details(d),
                    ));
                }
                crate::terminal::Reserve::Closed => {
                    return Err(biz_error(
                        ApiErrorCode::TargetStale,
                        "the connection is closing",
                        Retry::Never,
                    ))
                }
            }
            let r = link.forward(c, req, PendingKind::ViewOpen { limits }, purpose);
            if r.is_err() {
                c.views.unreserve();
            }
            return r;
        }
        if opens_stream(method) {
            let Some(sid) = req["params"].get("stream_id").and_then(Value::as_u64) else {
                return Err(RpcError {
                    code: INVALID_PARAMS,
                    message: "invalid params: stream_id must be a number".into(),
                    data: None,
                });
            };
            {
                let streams = c.streams.lock().unwrap();
                if streams.contains_key(&sid) {
                    return Err(RpcError {
                        code: INVALID_PARAMS,
                        message: format!("invalid params: stream {sid} is in use"),
                        data: None,
                    });
                }
                let max = yahui_protocol::forward::STREAMS_PER_CLIENT_MAX;
                if streams.len() >= max {
                    let mut d = serde_json::Map::new();
                    d.insert("max_streams".into(), json!(max));
                    return Err(RpcError::business(
                        &ApiError::new(
                            ApiErrorCode::ResourceLimit,
                            format!(
                                "a client connection may hold at most {max} forwarded connections"
                            ),
                            Retry::Safe,
                        )
                        .with_details(d),
                    ));
                }
            }
            let weak = Arc::downgrade(&link);
            return link.forward_connect(c, sid, req, weak);
        }
        let kind = match method {
            // Agent, file, git, groups and account usage watches route
            // their events like catalog watches.
            CATALOG_WATCH
            | yahui_protocol::agent::AGENT_WATCH
            | yahui_protocol::files::FILES_WATCH
            | yahui_protocol::git::GIT_WATCH
            | yahui_protocol::groups::GROUPS_WATCH
            | yahui_protocol::account_usage::ACCOUNT_USAGE_WATCH => PendingKind::CatalogWatch,
            COMMAND_SUBMIT => PendingKind::CommandSubmit {
                command_id: req["params"]
                    .get("command_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
            _ => PendingKind::Plain,
        };
        link.forward(c, req, kind, purpose)
    }

    // ------------------------------------------------------------------
    // Network Debug

    /// Every client connection (Network Debug).
    pub(crate) fn net_clients(&self) -> Vec<Arc<ClientShared>> {
        let st = self.state.lock().unwrap();
        let mut v: Vec<_> = st.clients.values().cloned().collect();
        v.sort_by_key(|c| c.conn_no);
        v
    }

    /// Every machine link with its meter (Network Debug).
    pub(crate) fn net_links(&self) -> Vec<NetLink> {
        let st = self.state.lock().unwrap();
        st.links
            .iter()
            .map(|l| NetLink {
                key: l.spec.key.clone(),
                label: l.spec.label.clone(),
                machine_id: l.machine_id.clone(),
                transport: l.spec.transport.as_str().to_owned(),
                state: l.state.clone(),
                last_error: l.last_error.clone(),
                meter: l.meter.clone(),
                conn: l.conn.clone(),
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // Machine list

    /// The machine list for one client (`machines.watch` snapshot and
    /// `machines.changed` data): every machine with an id, and the links
    /// that never reached their source as `unresolved`, so their state
    /// changes are pushed too.
    fn machine_list(&self, st: &State, client: &ProtocolRanges) -> Value {
        let mut out: Vec<Machine> = Vec::new();
        let mut unresolved: Vec<UnresolvedMachine> = Vec::new();
        for (order, l) in st.links.iter().enumerate() {
            let Some(mid) = &l.machine_id else {
                unresolved.push(UnresolvedMachine {
                    label: l.spec.label.clone(),
                    herdr_name: l.spec.herdr_name.clone(),
                    connection: l.state.clone(),
                    last_error: link_error(l),
                    extra: link_extra(l),
                });
                continue;
            };
            let (versions, source) = match (&l.conn, &l.last_versions) {
                (Some(c), _) => (c.versions.clone(), c.source_ranges.clone()),
                (None, Some((v, s))) => (v.clone(), s.clone()),
                (None, None) => (ProtocolVersions::new(), None),
            };
            let (protocols, upgrade_required) = if l.conn.is_some() || l.last_versions.is_some() {
                machine_versions(client, &self.hub_ranges, &versions, source.as_ref())
            } else {
                (ProtocolVersions::new(), Vec::new())
            };
            // The live connection's, else the last one's.
            let gateway_version = match &l.conn {
                Some(c) => c.gateway_version.clone(),
                None => l.last_gateway_version.clone(),
            };
            if let Some(m) = out.iter_mut().find(|m| &m.id == mid) {
                // Two entries that are one machine: the first with a Herdr
                // name gives it.
                if m.herdr_name.is_none() {
                    m.herdr_name = l.spec.herdr_name.clone();
                }
                // Online wins.
                if l.conn.is_some() && m.connection != ConnectionState::Online {
                    m.connection = ConnectionState::Online;
                    m.last_error = None;
                    m.protocols = protocols;
                    m.upgrade_required = upgrade_required;
                    m.gateway_version = gateway_version;
                }
                continue;
            }
            out.push(Machine {
                id: mid.clone(),
                label: l.spec.label.clone(),
                herdr_name: l.spec.herdr_name.clone(),
                transport: l.spec.transport.clone(),
                enabled: true,
                order: order as i64,
                connection: l.state.clone(),
                last_error: link_error(l),
                protocols,
                upgrade_required,
                gateway_version,
                extra: machine_extra(l),
            });
        }
        serde_json::to_value(MachineList {
            machines: out,
            unresolved,
        })
        .expect("serializes")
    }

    /// Every link the hub keeps, also those that never reached their
    /// source (no machine id yet), on request: the gateway's `machines
    /// list` and its waits. Clients follow the same states in
    /// `machines.watch` (`unresolved`).
    fn link_list(&self) -> Value {
        let st = self.state.lock().unwrap();
        let links: Vec<Value> = st
            .links
            .iter()
            .map(|l| {
                json!({
                    "key": l.spec.key,
                    "label": l.spec.label,
                    "machine_id": l.machine_id,
                    "connection": l.state,
                    "last_error": l.last_error,
                    "activity": l.activity,
                })
            })
            .collect();
        json!({ "links": links })
    }

    /// The keys of the links that are online now: for code in the hub's own
    /// process, which reads them here instead of connecting to its socket.
    pub fn online_links(&self) -> Vec<String> {
        let st = self.state.lock().unwrap();
        st.links
            .iter()
            .filter(|l| l.state == ConnectionState::Online)
            .map(|l| l.spec.key.clone())
            .collect()
    }

    /// Sends `machines.changed` to every machines watch whose list changed.
    fn publish_machines(&self, st: &State) {
        for c in st.clients.values() {
            let mut mw = c.machine_watches.lock().unwrap();
            if mw.is_empty() {
                continue;
            }
            let list = self.machine_list(st, &c.ranges);
            for (wid, w) in mw.iter_mut() {
                if w.last == list {
                    continue;
                }
                w.seq += 1;
                w.last = list.clone();
                c.push_value(
                    &json!({
                    "jsonrpc": "2.0",
                    "method": WATCH_EVENT,
                    "params": {
                        "watch_id": wid,
                        "cache_epoch": self.cache_epoch,
                        "seq": w.seq.to_string(),
                        "type": "machines.changed",
                        "data": list,
                    }
                    }),
                    Purpose::Catalog,
                );
            }
        }
    }

    fn with_link(
        &self,
        key: &str,
        incarnation: u64,
        f: impl FnOnce(&mut LinkEntry, &mut BTreeMap<String, String>),
    ) {
        let mut st = self.state.lock().unwrap();
        let st = &mut *st;
        let Some(l) = st
            .links
            .iter_mut()
            .find(|l| l.spec.key == key && l.incarnation == incarnation)
        else {
            return;
        };
        f(l, &mut st.machine_cache);
        self.publish_machines(st);
    }
}

impl LinkSink for Hub {
    fn link_connecting(&self, key: &str, incarnation: u64, failures: u32, error: Option<String>) {
        let attention = failures >= self.cfg.link.attention_after;
        self.with_link(key, incarnation, |l, _| {
            l.state = if attention {
                ConnectionState::Attention
            } else if l.machine_id.is_some() && (failures > 0 || l.last_versions.is_some()) {
                ConnectionState::Reconnecting
            } else {
                ConnectionState::Connecting
            };
            l.last_error = error;
        });
    }

    fn link_online(&self, key: &str, incarnation: u64, conn: Arc<LinkConn>) {
        let mut persist = None;
        let mut stale = None;
        self.with_link(key, incarnation, |l, cache| {
            if cache.get(key).map(String::as_str) != Some(conn.machine_id.as_str()) {
                cache.insert(key.to_owned(), conn.machine_id.as_str().to_owned());
                persist = Some(conn.machine_id.as_str().to_owned());
            }
            l.machine_id = Some(conn.machine_id.clone());
            l.state = ConnectionState::Online;
            l.last_error = None;
            l.activity = None;
            l.last_versions = Some((conn.versions.clone(), conn.source_ranges.clone()));
            l.last_gateway_version = conn.gateway_version.clone();
            stale = l.conn.replace(conn.clone());
        });
        if let Some(old) = stale {
            old.close();
        }
        if let Some(m) = persist {
            if let Err(e) = self
                .store
                .change_machine_cache(|c| c.insert(key.to_owned(), m))
            {
                warn!(error = %e, "could not save the machine cache");
            }
        }
    }

    fn link_down(&self, key: &str, incarnation: u64, error: Option<String>) {
        let mut old = None;
        self.with_link(key, incarnation, |l, _| {
            old = l.conn.take();
            l.state = ConnectionState::Reconnecting;
            l.last_error = error;
        });
        if let Some(c) = old {
            c.close();
        }
    }

    fn link_activity(&self, key: &str, incarnation: u64, activity: Option<String>) {
        self.with_link(key, incarnation, |l, _| l.activity = activity);
    }

    fn hello_params(&self) -> Value {
        json!({
            "protocols": self.hub_ranges,
            "device_id": format!("hub:{}", self.store.gateway_id()),
            "client": {"platform": "yahui-hub", "version": env!("CARGO_PKG_VERSION")},
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::version::VersionRange;

    fn r(p: &str, a: u32, b: u32) -> ProtocolRanges {
        let mut m = ProtocolRanges::new();
        m.insert(p.into(), VersionRange::new(a, b));
        m
    }

    fn v(p: &str, x: u32) -> ProtocolVersions {
        let mut m = ProtocolVersions::new();
        m.insert(p.into(), x);
        m
    }

    #[test]
    fn versions_name_the_party_that_is_too_old() {
        // All agree.
        let (ok, up) = machine_versions(
            &r("catalog", 1, 1),
            &r("catalog", 1, 1),
            &v("catalog", 1),
            Some(&r("catalog", 1, 1)),
        );
        assert_eq!(ok.get("catalog"), Some(&1));
        assert!(up.is_empty());
        // Source newer than both client and hub.
        let (ok, up) = machine_versions(
            &r("catalog", 1, 1),
            &r("catalog", 1, 1),
            &ProtocolVersions::new(),
            Some(&r("catalog", 2, 2)),
        );
        assert!(ok.is_empty());
        assert_eq!(up[0].too_old, vec![Party::Client, Party::Hub]);
        // Source too old.
        let (_, up) = machine_versions(
            &r("catalog", 2, 3),
            &r("catalog", 2, 3),
            &ProtocolVersions::new(),
            Some(&r("catalog", 1, 1)),
        );
        assert_eq!(up[0].too_old, vec![Party::Source]);
        // Client too old for what hub and source speak.
        let (_, up) = machine_versions(
            &r("catalog", 1, 1),
            &r("catalog", 2, 3),
            &v("catalog", 3),
            Some(&r("catalog", 2, 3)),
        );
        assert_eq!(up[0].too_old, vec![Party::Client]);
        // Link speaks a version newer than the client although a common one exists.
        let (_, up) = machine_versions(
            &r("catalog", 1, 1),
            &r("catalog", 1, 2),
            &v("catalog", 2),
            Some(&r("catalog", 1, 2)),
        );
        assert_eq!(up[0].too_old, vec![Party::Client]);
        // A protocol the source does not offer at all is just absent.
        let (ok, up) = machine_versions(
            &r("terminal", 1, 1),
            &r("terminal", 1, 1),
            &ProtocolVersions::new(),
            Some(&r("catalog", 1, 1)),
        );
        assert!(ok.is_empty() && up.is_empty());
    }

    /// A link that has not reached its source yet, as `reconcile` adds it.
    fn pending_link(key: &str, label: &str) -> LinkEntry {
        LinkEntry {
            spec: MachineSpec {
                key: key.into(),
                label: label.into(),
                herdr_name: None,
                bridge: Vec::new(),
                transport: Transport::Ssh,
                direct: None,
            },
            incarnation: 1,
            state: ConnectionState::Connecting,
            last_error: None,
            machine_id: None,
            conn: None,
            last_versions: None,
            last_gateway_version: None,
            activity: None,
            stop: Arc::new(Notify::new()),
            meter: Arc::new(Meter::new(LatencyKind::RoundTrip)),
        }
    }

    fn next(c: &ClientShared) -> Value {
        let (b, _) = c.out.try_pop().expect("a message for the client");
        serde_json::from_slice(&b).unwrap()
    }

    #[test]
    fn a_link_that_never_reached_its_source_is_watched_as_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        hub.state
            .lock()
            .unwrap()
            .links
            .push(pending_link("static:m-1", "build box"));
        let c = Arc::new(new_shared(
            true,
            1,
            "c_test".into(),
            crate::local::OWNER_DEVICE_ID.into(),
            Permission::Control,
            ProtocolRanges::new(),
            ProtocolVersions::new(),
            Arc::new(OutQueue::new(1 << 20)),
            Arc::new(crate::terminal::ClientViews::default()),
            Arc::new(Meter::new(LatencyKind::None)),
            "local_socket",
            crate::budget::Budget::new(1 << 20, None),
        ));
        hub.register_client(&c);
        hub.dispatch(
            &c,
            MACHINES_WATCH,
            json!({"jsonrpc": "2.0", "id": 1, "method": MACHINES_WATCH, "params": {}}),
            Purpose::Catalog,
        )
        .unwrap();
        let snapshot = next(&c)["result"]["snapshot"].clone();
        assert_eq!(snapshot["machines"], json!([]));
        assert_eq!(
            snapshot["unresolved"],
            json!([{"label": "build box", "connection": "connecting", "last_error": null,
                    "hub_key": "static:m-1"}])
        );

        // What the bridge reports, and the link failing, are pushed.
        hub.link_activity("static:m-1", 1, Some("installing".into()));
        let n = next(&c);
        assert_eq!(n["params"]["type"], "machines.changed");
        assert_eq!(n["params"]["seq"], "1");
        assert_eq!(
            n["params"]["data"]["unresolved"][0]["activity"],
            "installing"
        );
        hub.link_connecting("static:m-1", 1, 3, Some("ssh: no route to host".into()));
        let u = next(&c)["params"]["data"]["unresolved"][0].clone();
        assert_eq!(u["connection"], "attention");
        assert_eq!(u["last_error"]["message"], "ssh: no route to host");
        // The same state again is not a change.
        hub.link_connecting("static:m-1", 1, 3, Some("ssh: no route to host".into()));
        assert!(c.out.try_pop().is_none());

        // Once the machine has an id it is listed as a machine.
        hub.with_link("static:m-1", 1, |l, _| {
            l.machine_id = Some(MachineId::from("m_box"))
        });
        let data = next(&c)["params"]["data"].clone();
        assert_eq!(data["machines"][0]["id"], "m_box");
        assert_eq!(data["machines"][0]["hub_key"], "static:m-1");
        assert!(data.get("unresolved").is_none(), "absent when empty");
    }

    /// A link with the machine id its source gave (`None`: not reached yet)
    /// and the name the hub's Herdr gives the machine.
    fn link_of(
        key: &str,
        label: &str,
        machine: Option<&str>,
        herdr_name: Option<&str>,
    ) -> LinkEntry {
        let mut l = pending_link(key, label);
        l.machine_id = machine.map(MachineId::from);
        l.spec.herdr_name = herdr_name.map(str::to_owned);
        l
    }

    #[test]
    fn the_machine_list_carries_herdr_names_resolved_and_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        let mut st = hub.state.lock().unwrap();
        st.links = vec![
            link_of("static:m-1", "me@build", Some("m_build"), Some("Build box")),
            link_of("static:m-2", "me@lab", Some("m_lab"), None),
            link_of("static:m-3", "me@gpu", None, Some("gpu")),
            // Three links that are one machine: the first link with a name gives it.
            link_of("static:x", "me@x", Some("m_x"), None),
            link_of("herdr:x", "X box", Some("m_x"), Some("X box")),
            link_of("hc:x", "x", Some("m_x"), Some("x")),
        ];
        let list = hub.machine_list(&st, &ProtocolRanges::new());
        let names: Vec<(&str, Option<&str>)> = list["machines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let name = m.get("herdr_name").map(|n| n.as_str().unwrap());
                (m["id"].as_str().unwrap(), name)
            })
            .collect();
        assert_eq!(
            names,
            [
                ("m_build", Some("Build box")),
                ("m_lab", None),
                ("m_x", Some("X box"))
            ]
        );
        assert_eq!(
            list["machines"][2]["label"], "me@x",
            "the first link's label"
        );
        assert_eq!(list["unresolved"][0]["label"], "me@gpu");
        assert_eq!(list["unresolved"][0]["herdr_name"], "gpu");
    }

    #[test]
    fn a_new_herdr_name_changes_the_list_without_restarting_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        hub.state.lock().unwrap().links.push(link_of(
            "static:m-1",
            "me@build",
            Some("m_build"),
            None,
        ));
        let c = Arc::new(new_shared(
            true,
            1,
            "c_test".into(),
            crate::local::OWNER_DEVICE_ID.into(),
            Permission::Control,
            ProtocolRanges::new(),
            ProtocolVersions::new(),
            Arc::new(OutQueue::new(1 << 20)),
            Arc::new(crate::terminal::ClientViews::default()),
            Arc::new(Meter::new(LatencyKind::None)),
            "local_socket",
            crate::budget::Budget::new(1 << 20, None),
        ));
        hub.register_client(&c);
        hub.dispatch(
            &c,
            MACHINES_WATCH,
            json!({"jsonrpc": "2.0", "id": 1, "method": MACHINES_WATCH, "params": {}}),
            Purpose::Catalog,
        )
        .unwrap();
        let snapshot = next(&c)["result"]["snapshot"].clone();
        assert!(snapshot["machines"][0].get("herdr_name").is_none());

        // The provider lists the same link (same bridge) with a Herdr name.
        let spec = |herdr_name: &str| MachineSpec {
            key: "static:m-1".into(),
            label: "me@build".into(),
            herdr_name: Some(herdr_name.into()),
            bridge: Vec::new(),
            transport: Transport::Ssh,
            direct: None,
        };
        hub.reconcile(vec![spec("Build box")]);
        let n = next(&c);
        assert_eq!(n["params"]["type"], "machines.changed");
        assert_eq!(n["params"]["data"]["machines"][0]["herdr_name"], "Build box");
        {
            let st = hub.state.lock().unwrap();
            assert_eq!(st.links[0].incarnation, 1, "the same link");
            assert!(st.tasks.is_empty(), "no new link started");
        }
        // The same name again is no change; a rename in Herdr is.
        hub.reconcile(vec![spec("Build box")]);
        assert!(c.out.try_pop().is_none());
        hub.reconcile(vec![spec("Builder")]);
        assert_eq!(
            next(&c)["params"]["data"]["machines"][0]["herdr_name"],
            "Builder"
        );
    }

    /// A live connection of the link `key` to `machine`, whose source's
    /// hello named `gateway_version`.
    fn conn_of(key: &str, machine: &str, gateway_version: Option<&str>) -> Arc<LinkConn> {
        let (tx, _) = tokio::sync::mpsc::channel(1);
        let (stream_tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut c = LinkConn::new(
            key.into(),
            MachineId::from(machine),
            v("catalog", 1),
            Some(r("catalog", 1, 1)),
            tx,
            stream_tx,
            Arc::new(Meter::new(LatencyKind::RoundTrip)),
        );
        c.gateway_version = gateway_version.map(str::to_owned);
        Arc::new(c)
    }

    /// A machine's entry in the hub's machine list.
    fn listed(hub: &Hub, id: &str) -> Value {
        let st = hub.state.lock().unwrap();
        let list = hub.machine_list(&st, &r("catalog", 1, 1));
        list["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} is not listed: {list}"))
    }

    /// A machine lists the gateway version its source's hello named: kept
    /// while the link is down, replaced by the next connection's (also by
    /// none), absent when the source named none.
    #[test]
    fn the_machine_list_carries_the_gateway_version_of_the_last_connection() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        hub.state.lock().unwrap().links = vec![
            pending_link("static:m-1", "build box"),
            pending_link("static:m-2", "lab"),
        ];

        hub.link_online("static:m-1", 1, conn_of("static:m-1", "m_box", Some("9.9.9 (test)")));
        let m = listed(&hub, "m_box");
        assert_eq!(m["connection"], "online");
        assert_eq!(m["gateway_version"], "9.9.9 (test)", "{m}");

        hub.link_down("static:m-1", 1, Some("the bridge closed".into()));
        let m = listed(&hub, "m_box");
        assert_eq!(m["connection"], "reconnecting");
        assert_eq!(m["gateway_version"], "9.9.9 (test)", "kept while down: {m}");

        hub.link_online("static:m-1", 1, conn_of("static:m-1", "m_box", Some("9.9.10 (test)")));
        assert_eq!(listed(&hub, "m_box")["gateway_version"], "9.9.10 (test)");
        hub.link_online("static:m-1", 1, conn_of("static:m-1", "m_box", None));
        let m = listed(&hub, "m_box");
        assert!(m.get("gateway_version").is_none(), "{m}");

        // A source that names none.
        hub.link_online("static:m-2", 1, conn_of("static:m-2", "m_lab", None));
        let m = listed(&hub, "m_lab");
        assert_eq!(m["connection"], "online");
        assert!(m.get("gateway_version").is_none(), "{m}");
        hub.link_down("static:m-2", 1, None);
        assert!(listed(&hub, "m_lab").get("gateway_version").is_none());
    }

    /// Two links that are one machine: the online one's gateway version is
    /// listed, whichever link comes first.
    #[test]
    fn the_online_link_gives_the_gateway_version_of_a_machine_with_two_links() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        hub.state.lock().unwrap().links = vec![
            pending_link("static:x", "me@x"),
            pending_link("herdr:x", "X box"),
        ];
        hub.link_online("static:x", 1, conn_of("static:x", "m_x", Some("0.0.7 (old)")));
        hub.link_down("static:x", 1, None);
        hub.link_online("herdr:x", 1, conn_of("herdr:x", "m_x", Some("0.0.8 (new)")));
        let m = listed(&hub, "m_x");
        assert_eq!((m["connection"].as_str(), m["label"].as_str()), (Some("online"), Some("me@x")));
        assert_eq!(m["gateway_version"], "0.0.8 (new)", "{m}");

        // The first link online again, the second down: the first's.
        hub.link_online("static:x", 1, conn_of("static:x", "m_x", Some("0.0.9 (newer)")));
        hub.link_down("herdr:x", 1, None);
        assert_eq!(listed(&hub, "m_x")["gateway_version"], "0.0.9 (newer)");
    }

    #[test]
    fn groups_methods_are_gated_by_their_protocol_and_writes_need_control() {
        use yahui_protocol::groups::{GROUPS, GROUPS_METHODS, GROUPS_WATCH, GROUPS_WRITE_METHODS};
        for m in GROUPS_METHODS {
            assert_eq!(protocol_of(m), Some(GROUPS), "{m}");
        }
        for m in GROUPS_WRITE_METHODS {
            assert!(is_write(m), "{m}");
        }
        assert!(!is_write(GROUPS_WATCH));
    }

    /// The hello lists `groups.watch` for every device and the five writes
    /// for control devices only; the hub refuses a read device's write
    /// before routing it, and routes its watch.
    #[test]
    fn groups_capabilities_and_refusals_follow_the_device_s_permission() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        let caps = |permission: Permission, key: &[u8]| {
            hub.store
                .add_device("dev", "phone", permission, key)
                .unwrap();
            let peer = Peer::Tcp {
                peer: "192.0.2.9:50000".parse().unwrap(),
                local: "192.0.2.4:7443".parse().unwrap(),
                device_key: key.to_vec(),
                relayed: false,
                pairing: None,
            };
            let (_, reply) = hub
                .authenticate(
                    &hello_frame(None),
                    &peer,
                    Arc::new(OutQueue::new(1 << 20)),
                    Arc::new(crate::terminal::ClientViews::default()),
                    Arc::new(Meter::new(LatencyKind::None)),
                )
                .unwrap_or_else(|r| panic!("refused: {}", String::from_utf8_lossy(&r)));
            let v: Value = serde_json::from_slice(&reply).unwrap();
            assert_eq!(v["result"]["protocols"]["groups"], 1, "{v}");
            let caps: Vec<String> =
                serde_json::from_value(v["result"]["capabilities"].clone()).unwrap();
            caps.into_iter()
                .filter(|c| c.starts_with("groups."))
                .collect::<Vec<_>>()
        };
        assert_eq!(caps(Permission::Read, b"read key"), ["groups.watch"]);
        assert_eq!(
            caps(Permission::Control, b"control key"),
            [
                "groups.watch",
                "groups.create",
                "groups.rename",
                "groups.delete",
                "groups.add_member",
                "groups.remove_member"
            ]
        );

        let reader = Arc::new(new_shared(
            false,
            1,
            "c_read".into(),
            "dev_read".into(),
            Permission::Read,
            supported_ranges(),
            negotiate(&supported_ranges(), &supported_ranges()),
            Arc::new(OutQueue::new(1 << 20)),
            Arc::new(crate::terminal::ClientViews::default()),
            Arc::new(Meter::new(LatencyKind::None)),
            "tls",
            crate::budget::Budget::new(1 << 20, None),
        ));
        let call = |method: &str, params: Value| {
            hub.dispatch(
                &reader,
                method,
                json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
                Purpose::Other,
            )
        };
        let code = |e: RpcError| e.data.unwrap()["code"].as_str().unwrap().to_owned();
        let g = "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e";
        let writes = [
            ("groups.create", json!({"machine_id": "m_a", "group_id": g, "name": "A"})),
            ("groups.rename", json!({"machine_id": "m_a", "group_id": g, "name": "A"})),
            ("groups.delete", json!({"machine_id": "m_a", "group_id": g})),
            ("groups.add_member", json!({"machine_id": "m_a", "group_id": g,
                "member": {"machine_id": "m_a", "workspace_id": "ws_1"}})),
            ("groups.remove_member", json!({"machine_id": "m_a", "group_id": g, "members": []})),
        ];
        for (m, p) in writes {
            assert_eq!(code(call(m, p).unwrap_err()), "forbidden", "{m}");
        }
        // The watch is routed by machine (none reachable here), not refused.
        assert_eq!(
            code(call("groups.watch", json!({"machine_id": "m_a"})).unwrap_err()),
            "runtime_offline"
        );
    }

    /// `account_usage.*`: gated by its protocol, routed by `machine_id`;
    /// the hello lists the watch for every device and the two writes for
    /// control devices; a read device's write is refused before routing.
    #[test]
    fn account_usage_capabilities_and_refusals_follow_the_device_s_permission() {
        use yahui_protocol::account_usage::{
            ACCOUNT_USAGE_METHODS, ACCOUNT_USAGE_WATCH, ACCOUNT_USAGE_WRITE_METHODS,
        };
        use yahui_protocol::version::ACCOUNT_USAGE;
        for m in ACCOUNT_USAGE_METHODS {
            assert_eq!(protocol_of(m), Some(ACCOUNT_USAGE), "{m}");
        }
        for m in ACCOUNT_USAGE_WRITE_METHODS {
            assert!(is_write(m), "{m}");
        }
        assert!(!is_write(ACCOUNT_USAGE_WATCH));

        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        let caps = |permission: Permission, key: &[u8]| {
            hub.store
                .add_device("dev", "phone", permission, key)
                .unwrap();
            let peer = Peer::Tcp {
                peer: "192.0.2.9:50000".parse().unwrap(),
                local: "192.0.2.4:7443".parse().unwrap(),
                device_key: key.to_vec(),
                relayed: false,
                pairing: None,
            };
            let (_, reply) = hub
                .authenticate(
                    &hello_frame(None),
                    &peer,
                    Arc::new(OutQueue::new(1 << 20)),
                    Arc::new(crate::terminal::ClientViews::default()),
                    Arc::new(Meter::new(LatencyKind::None)),
                )
                .unwrap_or_else(|r| panic!("refused: {}", String::from_utf8_lossy(&r)));
            let v: Value = serde_json::from_slice(&reply).unwrap();
            assert_eq!(v["result"]["protocols"]["account_usage"], 1, "{v}");
            let caps: Vec<String> =
                serde_json::from_value(v["result"]["capabilities"].clone()).unwrap();
            caps.into_iter()
                .filter(|c| c.starts_with("account_usage."))
                .collect::<Vec<_>>()
        };
        assert_eq!(caps(Permission::Read, b"read key"), ["account_usage.watch"]);
        assert_eq!(
            caps(Permission::Control, b"control key"),
            [
                "account_usage.watch",
                "account_usage.configure",
                "account_usage.check"
            ]
        );

        let reader = Arc::new(new_shared(
            false,
            1,
            "c_read".into(),
            "dev_read".into(),
            Permission::Read,
            supported_ranges(),
            negotiate(&supported_ranges(), &supported_ranges()),
            Arc::new(OutQueue::new(1 << 20)),
            Arc::new(crate::terminal::ClientViews::default()),
            Arc::new(Meter::new(LatencyKind::None)),
            "tls",
            crate::budget::Budget::new(1 << 20, None),
        ));
        let call = |method: &str, params: Value| {
            hub.dispatch(
                &reader,
                method,
                json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
                Purpose::Other,
            )
        };
        let code = |e: RpcError| e.data.unwrap()["code"].as_str().unwrap().to_owned();
        let settings = json!({"revision": "1796811000000", "agents": []});
        assert_eq!(
            code(call("account_usage.configure", json!({"machine_id": "m_a", "settings": settings})).unwrap_err()),
            "forbidden"
        );
        assert_eq!(
            code(call("account_usage.check", json!({"machine_id": "m_a"})).unwrap_err()),
            "forbidden"
        );
        // The watch is routed by machine (none reachable here), not refused.
        assert_eq!(
            code(call("account_usage.watch", json!({"machine_id": "m_a"})).unwrap_err()),
            "runtime_offline"
        );
    }

    fn hello_frame(compression: Option<&[&str]>) -> Vec<u8> {
        let mut p = json!({"protocols": supported_ranges(), "device_id": "dev_x",
                           "client": {"platform": "test", "version": "0"}});
        if let Some(c) = compression {
            p["compression"] = json!(c);
        }
        serde_json::to_vec(
            &json!({"jsonrpc": "2.0", "id": "hello", "method": SESSION_HELLO, "params": p}),
        )
        .unwrap()
    }

    /// `session.hello` `compression`: a device that offers `deflate` gets
    /// it; an older client (no offer), an offer of codecs the hub does not
    /// implement and the owner's local socket get none, and the answer then
    /// has no `compression`.
    #[test]
    fn devices_that_offer_deflate_get_it_and_the_owner_socket_never_does() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::new(HubConfig::new(
            dir.path().to_owned(),
            "127.0.0.1:0".parse().unwrap(),
        ))
        .unwrap();
        let key = b"a device public key".to_vec();
        hub.store
            .add_device("phone", "phone", Permission::Control, &key)
            .unwrap();
        let tcp = Peer::Tcp {
            peer: "192.0.2.9:50000".parse().unwrap(),
            local: "192.0.2.4:7443".parse().unwrap(),
            device_key: key,
            relayed: false,
            pairing: None,
        };
        let auth = |frame: Vec<u8>, peer: &Peer| {
            let (c, reply) = hub
                .authenticate(
                    &frame,
                    peer,
                    Arc::new(OutQueue::new(1 << 20)),
                    Arc::new(crate::terminal::ClientViews::default()),
                    Arc::new(Meter::new(LatencyKind::None)),
                )
                .unwrap_or_else(|r| panic!("refused: {}", String::from_utf8_lossy(&r)));
            let v: Value = serde_json::from_slice(&reply).unwrap();
            (c.compression, v["result"].get("compression").cloned())
        };
        assert_eq!(
            auth(hello_frame(Some(&["deflate"])), &tcp),
            (Some("deflate"), Some(json!("deflate")))
        );
        assert_eq!(auth(hello_frame(None), &tcp), (None, None));
        assert_eq!(auth(hello_frame(Some(&["zstd"])), &tcp), (None, None));
        assert_eq!(
            auth(
                hello_frame(Some(&["deflate"])),
                &Peer::LocalOwner { uid: 501 }
            ),
            (None, None)
        );
    }
}
