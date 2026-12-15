//! What only the owner may do (the hub's local socket), and the hub's
//! network side: the listener the owner turns on and off, its dialable
//! addresses, pairing windows and the device registry
//! (docs/02-gateway/02.07).
//!
//! Methods (owner connections only; a device gets `forbidden`):
//! `hub.status`, `hub.set_listening {enabled, port?}`, `hub.stop`,
//! `pairing.start {permission}`, `pairing.status {pairing_id}`,
//! `pairing.cancel {pairing_id}`, `devices.list`, `devices.revoke {device_id}`.
//! `hub.ping` answers anyone. Devices receive `hub.addresses` whenever the
//! address list changes.

use crate::client::{hello_refusal_code, ClientShared, Remote};
use crate::hub::Hub;
use crate::link::{biz_error, response};
use crate::local::Peer;
use crate::pairing::{Approval, Book, ClaimRefusal, Status};
use crate::store::{now_unix, DeviceActivity, ListenSettings, RelaySettings};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::os::unix::io::AsRawFd;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tracing::{info, warn};
use yahui_protocol::jsonrpc::{Permission, RpcError, INVALID_PARAMS};
use yahui_protocol::network::Purpose;
use yahui_protocol::pairing::*;
use yahui_protocol::{ApiErrorCode, Retry};

/// The network listener as it is now.
#[derive(Default)]
pub(crate) struct Listener {
    /// One per bound address.
    listeners: Vec<(SocketAddr, tokio::task::JoinHandle<()>)>,
    error: Option<String>,
    /// The owner's setting being followed (None: a fixed or no listener).
    wanted: Option<ListenSettings>,
}

/// Connections not authenticated yet, and recent failures by source address.
#[derive(Default)]
struct Admission {
    pending: usize,
    pending_by_ip: HashMap<IpAddr, usize>,
    failures: HashMap<IpAddr, Vec<std::time::Instant>>,
}

/// A connection admitted before authentication; dropping it frees its slot.
pub(crate) struct AdmissionTicket {
    hub: Weak<Hub>,
    ip: IpAddr,
}

impl Drop for AdmissionTicket {
    fn drop(&mut self) {
        if let Some(h) = self.hub.upgrade() {
            let mut a = h.owner.admission.lock().unwrap();
            a.pending = a.pending.saturating_sub(1);
            if let Some(n) = a.pending_by_ip.get_mut(&self.ip) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    a.pending_by_ip.remove(&self.ip);
                }
            }
        }
    }
}

/// The relay listener (step 3) while one is configured.
struct RelayRun {
    settings: RelaySettings,
    stop: tokio::sync::watch::Sender<bool>,
    state: tokio::sync::watch::Receiver<yahui_relay::ListenState>,
}

/// A pairing window's relay rendezvous (docs 02.08 "Pairing through the
/// relay") while the window lives.
struct PairingRelayRun {
    stop: tokio::sync::watch::Sender<bool>,
    state: tokio::sync::watch::Receiver<yahui_relay::PairingListenState>,
}

/// What a `pairing.claim` frame leads to.
pub enum ClaimOutcome {
    /// The answer, at once.
    Reply(Vec<u8>),
    /// A claim through the relay rendezvous: reserved, waiting for the
    /// owner's decision ([`Hub::finish_pending_claim`] answers it).
    Approval(PendingClaim),
}

/// A claim waiting for the owner's approval.
pub struct PendingClaim {
    id: Value,
    window_id: String,
    name: String,
    kind: String,
    permission: Permission,
    device_key: Vec<u8>,
    timeout_secs: u64,
    /// The owner's answer (`pairing.approve`); dropped or false: declined.
    pub decision: tokio::sync::oneshot::Receiver<bool>,
}

impl PendingClaim {
    /// The notification that tells the device it waits for the owner.
    pub fn pending_notification(&self) -> Vec<u8> {
        serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": PAIRING_PENDING,
            "params": {"timeout_secs": self.timeout_secs}}))
        .expect("serializes")
    }
}

#[derive(Default)]
pub(crate) struct OwnerState {
    /// Relay rendezvous of open pairing windows, by window id.
    pairing_relays: Mutex<HashMap<String, PairingRelayRun>>,
    /// Claims waiting for the owner's approval: where the answer goes, by
    /// window id.
    approvals: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
    /// The relay listeners by whose relay it is: `""` this hub's own, else
    /// the managing hub's gateway id (a machine with several managers
    /// listens on each one's relay under that one's id).
    relay: Mutex<BTreeMap<String, RelayRun>>,
    admission: Mutex<Admission>,
    pub(crate) book: Mutex<Book>,
    /// Orders the changes of the device listener: a change of the
    /// listening setting together with its apply ([`Hub::set_listening`]),
    /// and each rebind to the interfaces ([`Hub::follow_interfaces`]). Of
    /// two at once, the listener ends on the setting written last.
    listen_step: Mutex<()>,
    /// The same for the relay settings and their listeners
    /// ([`Hub::set_relay`]).
    relay_step: Mutex<()>,
    listener: Mutex<Listener>,
    addresses: Mutex<Vec<String>>,
    tailscale: Mutex<Option<String>>,
}

fn forbidden() -> RpcError {
    biz_error(
        ApiErrorCode::Forbidden,
        "only the hub's owner may do this",
        Retry::Never,
    )
}

fn bad_params(msg: &str) -> RpcError {
    RpcError {
        code: INVALID_PARAMS,
        message: format!("invalid params: {msg}"),
        data: None,
    }
}

fn store_err(e: impl std::fmt::Display) -> RpcError {
    biz_error(ApiErrorCode::ResourceLimit, e.to_string(), Retry::Safe)
}

/// Binds one TCP listener; an IPv6 one serves IPv6 only (the IPv4 one is
/// separate), so both can share the port on every OS.
fn bind(addr: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let s = if addr.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        let s = tokio::net::TcpSocket::new_v6()?;
        let one: libc::c_int = 1;
        // SAFETY: a valid socket and a c_int option value.
        let rc = unsafe {
            libc::setsockopt(
                s.as_raw_fd(),
                libc::IPPROTO_IPV6,
                libc::IPV6_V6ONLY,
                (&one as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        s
    };
    s.set_reuseaddr(true)?;
    s.bind(addr)?;
    s.listen(1024)
}

/// An address as the device list shows it: a relayed connection has none
/// (`serve_relayed` uses 0.0.0.0:0) and shows as `relay`.
fn shown_addr(a: SocketAddr) -> String {
    if a.ip().is_unspecified() && a.port() == 0 {
        "relay".into()
    } else {
        a.to_string()
    }
}

impl Hub {
    // ------------------------------------------------------------------
    // The relay (step 3)

    /// Follows a relay setting (`whose`: `""` this hub's own, else a
    /// managing hub's id): stops the listener of that one's previous
    /// setting and, when enabled, keeps one on this relay (reconnecting by
    /// itself). The other relays' listeners are not touched.
    pub(crate) fn apply_relay(self: &Arc<Self>, whose: &str, settings: Option<RelaySettings>) {
        let old = self.owner.relay.lock().unwrap().remove(whose);
        if let Some(old) = old {
            let _ = old.stop.send(true);
        }
        let Some(s) = settings.filter(|s| s.enabled) else {
            return;
        };
        let (st_tx, st_rx) = tokio::sync::watch::channel(yahui_relay::ListenState::Connecting);
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let weak = Arc::downgrade(self);
        tokio::spawn(yahui_relay::listen(
            yahui_relay::RelayConfig {
                url: s.url.clone(),
                token: s.token.clone(),
            },
            s.relay_id.clone(),
            if whose.is_empty() {
                "own".to_owned()
            } else {
                format!("manager {whose}")
            },
            yahui_relay::Batching::default(),
            move |stream| {
                if let Some(hub) = weak.upgrade() {
                    tokio::spawn(crate::client::serve_relayed(hub, stream));
                }
            },
            st_tx,
            stop_rx,
        ));
        self.owner.relay.lock().unwrap().insert(
            whose.to_owned(),
            RelayRun {
                settings: s,
                stop: stop_tx,
                state: st_rx,
            },
        );
    }

    /// `hub.set_relay`: writes a relay setting (`manager` `None`: this
    /// hub's own; `settings` `None`: none) and applies it to its listener
    /// as one step, so the listener follows the setting written last.
    /// Asked again for what already runs (a manager's periodic sync), the
    /// listener keeps its connection; one that gave up (credential refused)
    /// is restarted at once: the user has just fixed the relay.
    pub(crate) fn set_relay(
        self: &Arc<Self>,
        manager: Option<&str>,
        settings: Option<RelaySettings>,
    ) -> Result<(), RpcError> {
        let whose = manager.unwrap_or_default();
        let _step = self.owner.relay_step.lock().unwrap();
        let running = |s: &RelaySettings| {
            self.owner.relay.lock().unwrap().get(whose).is_some_and(|r| {
                r.settings == *s
                    && !matches!(*r.state.borrow(), yahui_relay::ListenState::Failed(_))
            })
        };
        match settings {
            None => {
                let had = self
                    .store()
                    .change_relay(manager, |r| r.take().is_some())
                    .map_err(store_err)?;
                if had || self.owner.relay.lock().unwrap().contains_key(whose) {
                    self.apply_relay(whose, None);
                    self.tell_devices_where();
                    info!(manager = %whose, "relay removed");
                }
            }
            Some(s) => {
                let changed = self
                    .store()
                    .change_relay(manager, |r| r.replace(s.clone()).as_ref() != Some(&s))
                    .map_err(store_err)?;
                if running(&s) || (!s.enabled && !changed) {
                    return Ok(());
                }
                info!(url = %s.url, enabled = s.enabled, manager = %whose, "relay set");
                self.apply_relay(whose, Some(s));
                self.tell_devices_where();
            }
        }
        Ok(())
    }

    pub(crate) fn stop_relay(&self) {
        let all = std::mem::take(&mut *self.owner.relay.lock().unwrap());
        for (_, r) in all {
            let _ = r.stop.send(true);
        }
    }

    /// The relay as a device may know it (after authentication only):
    /// where, the credential, and this hub's id there. A device admitted by
    /// a manager's registry copy (`manager`) is told that manager's relay,
    /// never another manager's; this hub's own devices its own.
    pub(crate) fn relay_for_devices(&self, manager: Option<&str>) -> Option<RelayInfo> {
        let r = self.owner.relay.lock().unwrap();
        let s = &r.get(manager.unwrap_or(""))?.settings;
        Some(RelayInfo {
            url: s.url.clone(),
            token: s.token.clone(),
            relay_id: s.relay_id.clone(),
        })
    }

    fn one_relay_status(r: Option<&RelayRun>, configured: bool) -> Value {
        match r {
            None => json!({"configured": configured, "state": "off"}),
            Some(r) => {
                let st = r.state.borrow().clone();
                let error = match &st {
                    yahui_relay::ListenState::Failed(e) => Some(e.to_string()),
                    _ => None,
                };
                json!({"configured": true, "url": r.settings.url, "relay_id": r.settings.relay_id,
                       "state": st.word(), "error": error})
            }
        }
    }

    /// This hub's own relay listener.
    fn relay_status(&self) -> Value {
        let configured = self.store().load_relay().is_some();
        Hub::one_relay_status(self.owner.relay.lock().unwrap().get(""), configured)
    }

    /// Each managing hub's relay listener, by manager.
    fn manager_relays_status(&self) -> Value {
        let runs = self.owner.relay.lock().unwrap();
        let mut out = serde_json::Map::new();
        for (m, _) in self.store().load_manager_relays() {
            out.insert(m.clone(), Hub::one_relay_status(runs.get(&m), true));
        }
        Value::Object(out)
    }

    // ------------------------------------------------------------------
    // Admission (before authentication)

    /// Whether a device key may finish the TLS handshake: a key in the
    /// registry (a revoked one too: it then hears `device_revoked`), or any
    /// key while a pairing code can be claimed.
    pub fn key_admissible(&self, key_sha256: &str) -> bool {
        let known = self
            .store()
            .load_registry()
            .map(|f| {
                f.devices
                    .iter()
                    .any(|d| d.key_sha256.eq_ignore_ascii_case(key_sha256))
            })
            .unwrap_or(false);
        known || self.owner.book.lock().unwrap().any_open()
    }

    /// Admits a new network connection before its handshake, or not: an
    /// address with too many recent failures, or too many connections not
    /// yet authenticated (in all, or from that address), is dropped unread.
    pub(crate) fn admit(self: &Arc<Self>, ip: IpAddr) -> Option<AdmissionTicket> {
        let cfg = self.config();
        let mut a = self.owner.admission.lock().unwrap();
        let now = std::time::Instant::now();
        a.failures.retain(|_, v| {
            v.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
            !v.is_empty()
        });
        let failed = a.failures.get(&ip).map_or(0, Vec::len);
        // Loopback (this computer) is not capped per address, only in total.
        let from_ip = if ip.is_loopback() || ip.is_unspecified() {
            0
        } else {
            a.pending_by_ip.get(&ip).copied().unwrap_or(0)
        };
        if failed >= cfg.failures_per_minute
            || a.pending >= cfg.max_unauthenticated
            || from_ip >= cfg.max_unauthenticated_per_ip
        {
            return None;
        }
        a.pending += 1;
        *a.pending_by_ip.entry(ip).or_default() += 1;
        Some(AdmissionTicket {
            hub: Arc::downgrade(self),
            ip,
        })
    }

    /// A failed handshake, hello or claim from `ip`.
    pub(crate) fn note_failure(&self, ip: IpAddr) {
        self.owner
            .admission
            .lock()
            .unwrap()
            .failures
            .entry(ip)
            .or_default()
            .push(std::time::Instant::now());
    }

    // ------------------------------------------------------------------
    // The listener

    /// Binds one address and serves devices on it.
    fn spawn_listener(self: &Arc<Self>, addr: SocketAddr) -> std::io::Result<SocketAddr> {
        let l = bind(addr)?;
        let bound = l.local_addr()?;
        let weak: Weak<Hub> = Arc::downgrade(self);
        let task = tokio::spawn(async move {
            loop {
                match l.accept().await {
                    Ok((tcp, peer)) => {
                        let Some(hub) = weak.upgrade() else { return };
                        tokio::spawn(crate::client::serve(hub, tcp, peer));
                    }
                    Err(e) => {
                        warn!(error = %e, "accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        });
        self.owner
            .listener
            .lock()
            .unwrap()
            .listeners
            .push((bound, task));
        info!(
            gateway_id = self.store().gateway_id(),
            cert_sha256 = %self.store().cert_sha256(),
            %bound,
            "hub listening for devices"
        );
        Ok(bound)
    }

    /// A fixed listener (`hub run --listen ADDR`): exactly these addresses.
    pub(crate) fn start_listening(self: &Arc<Self>, addrs: &[SocketAddr]) -> Result<(), String> {
        self.stop_listening();
        for a in addrs {
            if let Err(e) = self.spawn_listener(*a) {
                let msg = format!("cannot listen on {a}: {e}");
                self.owner.listener.lock().unwrap().error = Some(msg.clone());
                return Err(msg);
            }
        }
        self.owner.listener.lock().unwrap().error = None;
        self.refresh_addresses();
        Ok(())
    }

    /// Closes the listener and disconnects every device.
    pub(crate) fn stop_listening(&self) {
        let tasks = {
            let mut st = self.owner.listener.lock().unwrap();
            st.wanted = None;
            std::mem::take(&mut st.listeners)
        };
        let was = !tasks.is_empty();
        for (_, t) in tasks {
            t.abort();
        }
        if was {
            for c in self.clients_snapshot() {
                // Devices on the relay stay (they did not come in through
                // a listener; serve_relayed gives them 0.0.0.0:0).
                let relayed = c.remote.get().is_some_and(|r| r.peer.ip().is_unspecified());
                if !c.local_owner && !relayed {
                    c.kill("the hub stopped listening for devices");
                }
            }
            info!("hub no longer listening for devices");
        }
        self.refresh_addresses();
    }

    /// `hub.set_listening`: writes the setting and applies it to the
    /// listener as one step, so the listener follows the setting written
    /// last. Asked again for what already runs (a manager's periodic sync),
    /// nothing changes and no device is dropped.
    pub(crate) fn set_listening(
        self: &Arc<Self>,
        enabled: bool,
        port: Option<u16>,
    ) -> Result<(), RpcError> {
        if self.config().listen.is_some() {
            return Err(biz_error(
                ApiErrorCode::CapabilityUnavailable,
                "this hub listens on the address it was started with",
                Retry::Never,
            ));
        }
        let _step = self.owner.listen_step.lock().unwrap();
        let (s, changed) = self
            .store()
            .change_listen(|s| {
                let before = s.clone();
                s.enabled = enabled;
                if let Some(port) = port {
                    s.port = port;
                }
                (s.clone(), *s != before)
            })
            .map_err(store_err)?;
        let running = !self.bound().is_empty();
        if !changed && enabled == running {
            return Ok(());
        }
        self.apply_listen(&s)
            .map_err(|e| biz_error(ApiErrorCode::ResourceLimit, e, Retry::UserAction))
    }

    /// Brings the listener in line with the interfaces now, ordered with
    /// the changes of the setting ([`Hub::set_listening`]).
    pub(crate) fn follow_interfaces(self: &Arc<Self>) {
        let _step = self.owner.listen_step.lock().unwrap();
        let _ = self.rebind();
    }

    /// Applies the owner's setting: one listener per private or Tailscale
    /// interface address, all on one port. Never the unspecified address
    /// and never a globally routable one (by design: no setting changes
    /// that), so a public interface is never listened on;
    /// [`Hub::address_loop`] rebinds as interfaces change.
    pub(crate) fn apply_listen(self: &Arc<Self>, s: &ListenSettings) -> Result<(), String> {
        if !s.enabled {
            self.stop_listening();
            self.owner.listener.lock().unwrap().error = None;
            return Ok(());
        }
        self.owner.listener.lock().unwrap().wanted = Some(s.clone());
        self.rebind()
    }

    /// Brings the listeners in line with the interfaces now. Listeners of
    /// addresses still there are kept (their devices stay connected).
    pub(crate) fn rebind(self: &Arc<Self>) -> Result<(), String> {
        let Some(s) = self.owner.listener.lock().unwrap().wanted.clone() else {
            return Ok(());
        };
        let ips = (self.config().interface_ips)();
        let want = crate::addresses::listen_ips(&ips, self.config().offer_loopback);
        let (gone, mut port) = {
            let mut st = self.owner.listener.lock().unwrap();
            let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut st.listeners)
                .into_iter()
                .partition(|(a, _)| want.contains(&a.ip()));
            st.listeners = keep;
            let port = st.listeners.first().map(|(a, _)| a.port());
            (gone, port)
        };
        for (a, t) in gone {
            info!(addr = %a, "interface address gone; listener closed");
            t.abort();
        }
        let mut errors = Vec::new();
        for ip in want {
            if self.bound().iter().any(|b| b.ip() == ip) {
                continue;
            }
            let p = port.unwrap_or(s.port);
            match self.spawn_listener(SocketAddr::new(ip, p)) {
                Ok(b) => port = Some(b.port()),
                Err(e) => errors.push(format!("cannot listen on {}: {e}", SocketAddr::new(ip, p))),
            }
        }
        let none = self.bound().is_empty();
        let error = if !errors.is_empty() {
            Some(errors.join("; "))
        } else if none {
            Some("no private network address to listen on".to_owned())
        } else {
            None
        };
        self.owner.listener.lock().unwrap().error = error.clone();
        self.refresh_addresses();
        match error {
            Some(e) if none => Err(e),
            Some(e) => {
                warn!(error = %e, "some addresses are not listened on");
                Ok(())
            }
            None => Ok(()),
        }
    }

    pub fn bound(&self) -> Vec<SocketAddr> {
        self.owner
            .listener
            .lock()
            .unwrap()
            .listeners
            .iter()
            .map(|(a, _)| *a)
            .collect()
    }

    // ------------------------------------------------------------------
    // Addresses

    /// The addresses devices can dial now (empty while not listening).
    pub fn addresses(&self) -> Vec<String> {
        self.owner.addresses.lock().unwrap().clone()
    }

    /// Exactly the addresses listened on, then the names that lead to them,
    /// then `--advertise` ([`crate::addresses::offered`]).
    fn compute_addresses(&self) -> Vec<String> {
        let cfg = self.config();
        let bound = self.bound();
        let ips = (cfg.interface_ips)();
        let mut names = cfg.names.clone();
        if let Some(t) = self.owner.tailscale.lock().unwrap().clone() {
            names.push(t);
        }
        crate::addresses::offered(
            &bound,
            &ips,
            &names,
            cfg.offer_loopback,
            &cfg.advertise,
            cfg.advertise_only,
        )
    }

    /// Recomputes the addresses; when they changed, tells every device.
    pub(crate) fn refresh_addresses(&self) {
        let new = self.compute_addresses();
        {
            let mut cur = self.owner.addresses.lock().unwrap();
            if *cur == new {
                return;
            }
            *cur = new.clone();
        }
        info!(addresses = ?new, "dialable addresses changed");
        self.tell_devices_where();
    }

    /// `hub.addresses` to every connected client: the addresses and the
    /// relay (absent when there is none).
    pub(crate) fn tell_devices_where(&self) {
        let addresses = self.addresses();
        for c in self.clients_snapshot() {
            // Each device hears the relay of the registry that admitted it.
            let mut params = json!({"addresses": addresses});
            if let Some(r) = self.relay_for_devices(c.manager.get().map(String::as_str)) {
                params["relay"] = json!(r);
            }
            let note = json!({"jsonrpc": "2.0", "method": HUB_ADDRESSES, "params": params});
            c.push_value(&note, Purpose::Other);
        }
    }

    /// Watches the interfaces (DHCP, Wi-Fi changes, Tailscale coming up):
    /// rebinds the listeners and tells devices the new addresses.
    pub(crate) async fn address_loop(self: Arc<Self>) {
        let mut since_tailscale: Option<std::time::Instant> = None;
        loop {
            let cli = self.config().tailscale_cli.clone();
            if !cli.is_empty()
                && since_tailscale.is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
                && !self.bound().is_empty()
            {
                since_tailscale = Some(std::time::Instant::now());
                let name =
                    tokio::task::spawn_blocking(move || crate::addresses::tailscale_name(&cli))
                        .await
                        .ok()
                        .flatten();
                *self.owner.tailscale.lock().unwrap() = name;
            }
            self.follow_interfaces();
            self.refresh_addresses();
            tokio::time::sleep(self.config().address_poll).await;
        }
    }

    // ------------------------------------------------------------------
    // Devices: activity

    pub(crate) fn device_connected(
        &self,
        c: &Arc<ClientShared>,
        peer: SocketAddr,
        via: SocketAddr,
    ) {
        let _ = c.remote.set(Remote {
            peer,
            via,
            since_unix: now_unix(),
        });
        self.note_activity(&c.device_id, via);
    }

    pub(crate) fn device_disconnected(&self, c: &ClientShared) {
        if let Some(r) = c.remote.get() {
            self.note_activity(&c.device_id, r.via);
        }
    }

    fn note_activity(&self, device: &str, via: SocketAddr) {
        let seen = DeviceActivity {
            last_seen_unix: now_unix(),
            via: shown_addr(via),
        };
        if let Err(e) = self
            .store()
            .change_activity(|a| a.insert(device.to_owned(), seen))
        {
            warn!(error = %e, "could not save device activity");
        }
    }

    // ------------------------------------------------------------------
    // Pairing (the device's side)

    /// Handles a `pairing.claim` first frame; `None` when the frame is
    /// something else.
    pub fn claim_if_pairing(&self, frame: &[u8], peer: &Peer) -> Option<ClaimOutcome> {
        let v: Value = serde_json::from_slice(frame).ok()?;
        if v.get("method").and_then(Value::as_str) != Some(PAIRING_CLAIM) {
            return None;
        }
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let reply = |b: Vec<u8>| Some(ClaimOutcome::Reply(b));
        let Peer::Tcp {
            peer: from,
            device_key,
            relayed,
            pairing,
            ..
        } = peer
        else {
            // The owner has nothing to pair.
            return reply(response(&id, Err(forbidden())));
        };
        // Through the relay only at the rendezvous of an open pairing
        // window (docs 02.08 "Pairing through the relay"): an ordinary
        // relayed session, whose credential a device gets only after it
        // has paired, never pairs. The code is not even looked up.
        if *relayed && pairing.is_none() {
            warn!("pairing refused: it came through the relay, not its rendezvous");
            return reply(response(
                &id,
                Err(biz_error(
                    ApiErrorCode::Forbidden,
                    "Pair while on the same network or Tailscale as your Mac.",
                    Retry::UserAction,
                )),
            ));
        }
        let params: ClaimParams = match serde_json::from_value(v["params"].clone()) {
            Ok(p) => p,
            Err(e) => return reply(response(&id, Err(bad_params(&e.to_string())))),
        };
        let name = params.name.trim();
        let name = if name.is_empty() { "Device" } else { name };
        let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
        let kind: String = params
            .kind
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect();
        let claim = self
            .owner
            .book
            .lock()
            .unwrap()
            .claim_for(&params.code, pairing.as_deref());
        let via = if *relayed { "relay" } else { "direct" };
        let claim = match claim {
            Ok(c) => c,
            Err(r) => {
                warn!(%from, via, reason = r.reason(), "pairing refused");
                let (code, msg) = match r {
                    ClaimRefusal::Expired => (
                        ApiErrorCode::PairingExpired,
                        "This pairing code has expired. Show a new one on the Mac.",
                    ),
                    ClaimRefusal::Used => (
                        ApiErrorCode::PairingInvalid,
                        "This pairing code was already used. Show a new one on the Mac.",
                    ),
                    ClaimRefusal::Cancelled => (
                        ApiErrorCode::PairingInvalid,
                        "This pairing code was withdrawn on the Mac. Show a new one.",
                    ),
                    ClaimRefusal::Unknown => (
                        ApiErrorCode::PairingInvalid,
                        "The Mac does not know this pairing code. Show a new one.",
                    ),
                    ClaimRefusal::TooManyAttempts => (
                        ApiErrorCode::PairingInvalid,
                        "Too many wrong pairing codes. Wait a minute and try again.",
                    ),
                };
                return reply(hello_refusal_code(&id, code, msg, r.reason()));
            }
        };
        // The code is spent: its relay rendezvous closes (the relay session
        // that brought this claim, if any, stays).
        self.stop_pairing_relay(&claim.window_id);
        if *relayed {
            // Through the relay the owner approves first: the Mac's sheet
            // names the device and says it came through the relay.
            let limit = self.config().pairing_approval_timeout;
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.owner
                .approvals
                .lock()
                .unwrap()
                .insert(claim.window_id.clone(), tx);
            self.owner.book.lock().unwrap().await_approval(
                &claim.window_id,
                Approval {
                    name: name.clone(),
                    kind: kind.clone(),
                    via: "relay",
                    expires_at_unix: now_unix() + limit.as_secs(),
                },
            );
            info!(pairing = %claim.window_id, name = %name, "pairing claim through the relay waits for the owner's approval");
            return Some(ClaimOutcome::Approval(PendingClaim {
                id,
                window_id: claim.window_id,
                name,
                kind,
                permission: claim.permission,
                device_key: device_key.clone(),
                timeout_secs: limit.as_secs(),
                decision: rx,
            }));
        }
        reply(self.register_claimed(
            &id,
            &claim.window_id,
            &name,
            &kind,
            claim.permission,
            device_key,
            via,
        ))
    }

    /// Records the device of a claim that succeeded and answers it with
    /// the claim result.
    #[allow(clippy::too_many_arguments)]
    fn register_claimed(
        &self,
        id: &Value,
        window_id: &str,
        name: &str,
        kind: &str,
        permission: Permission,
        device_key: &[u8],
        via: &str,
    ) -> Vec<u8> {
        let device = match self.store().add_device(name, kind, permission, device_key) {
            Ok(d) => d,
            Err(e) => return response(id, Err(store_err(e))),
        };
        info!(via, device = %device.id, name = %device.name, permission = %device.permission.as_str(), "device paired");
        self.owner
            .book
            .lock()
            .unwrap()
            .complete(window_id, device.clone());
        let r = ClaimResult {
            gateway_id: self.store().gateway_id().into(),
            device_id: device.id,
            permission: device.permission,
            addresses: self.addresses(),
            hub_name: self.config().hub_name.clone(),
            relay: self.relay_for_devices(None),
        };
        response(id, Ok(serde_json::to_value(r).expect("serializes")))
    }

    /// Answers a claim that waited for approval: registered when the owner
    /// allowed it (`Ok`), else refused with `pairing_invalid` and the
    /// reason (`declined`, `timeout`, `device_gone`).
    pub fn finish_pending_claim(
        &self,
        p: PendingClaim,
        verdict: Result<(), &'static str>,
    ) -> Vec<u8> {
        self.owner.approvals.lock().unwrap().remove(&p.window_id);
        match verdict {
            Ok(()) => self.register_claimed(
                &p.id,
                &p.window_id,
                &p.name,
                &p.kind,
                p.permission,
                &p.device_key,
                "relay",
            ),
            Err(reason) => {
                self.owner
                    .book
                    .lock()
                    .unwrap()
                    .decline(&p.window_id, reason);
                info!(pairing = %p.window_id, reason, "pairing through the relay declined");
                let msg = match reason {
                    "timeout" => {
                        "The Mac did not approve this device in time. Show a new code on the Mac."
                    }
                    _ => "Pairing was declined on the Mac.",
                };
                hello_refusal_code(&p.id, ApiErrorCode::PairingInvalid, msg, reason)
            }
        }
    }

    // ------------------------------------------------------------------
    // Pairing through the relay (docs 02.08 "Pairing through the relay")

    /// Opens window `window_id`'s rendezvous on this hub's own relay: a
    /// one-time listener under the id derived from `code`, until `expires`.
    fn start_pairing_relay(
        self: &Arc<Self>,
        window_id: &str,
        relay: &RelayInfo,
        rendezvous: String,
        expires: u64,
    ) {
        let (st_tx, st_rx) =
            tokio::sync::watch::channel(yahui_relay::PairingListenState::Connecting);
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let weak = Arc::downgrade(self);
        let window = window_id.to_owned();
        tokio::spawn(yahui_relay::listen_pairing(
            yahui_relay::RelayConfig {
                url: relay.url.clone(),
                token: relay.token.clone(),
            },
            rendezvous,
            expires,
            yahui_relay::Batching::default(),
            move |stream| {
                if let Some(hub) = weak.upgrade() {
                    tokio::spawn(crate::client::serve_relayed_pairing(hub, stream, window));
                }
            },
            st_tx,
            stop_rx,
        ));
        let mut runs = self.owner.pairing_relays.lock().unwrap();
        // Forget rendezvous that are over (their windows ended).
        runs.retain(|_, r| {
            !matches!(
                *r.state.borrow(),
                yahui_relay::PairingListenState::Closed
                    | yahui_relay::PairingListenState::Used
                    | yahui_relay::PairingListenState::Unsupported
            )
        });
        runs.insert(
            window_id.to_owned(),
            PairingRelayRun {
                stop: stop_tx,
                state: st_rx,
            },
        );
    }

    /// Closes window `window_id`'s rendezvous (the window closed, or its
    /// code was used); its state stays readable.
    pub(crate) fn stop_pairing_relay(&self, window_id: &str) {
        if let Some(r) = self.owner.pairing_relays.lock().unwrap().get(window_id) {
            let _ = r.stop.send(true);
        }
    }

    /// The state of window `window_id`'s rendezvous, when it has one.
    fn pairing_relay_state(&self, window_id: &str) -> Option<&'static str> {
        self.owner
            .pairing_relays
            .lock()
            .unwrap()
            .get(window_id)
            .map(|r| r.state.borrow().word())
    }

    /// Declines the claim of window `window_id` that waits for approval.
    fn decline_waiting(&self, window_id: &str) {
        if let Some(tx) = self.owner.approvals.lock().unwrap().remove(window_id) {
            let _ = tx.send(false);
        }
    }

    // ------------------------------------------------------------------
    // Owner methods

    fn status(&self) -> Value {
        let clients = self.clients_snapshot();
        let mut connected: Vec<&str> = clients
            .iter()
            .filter(|c| !c.local_owner)
            .map(|c| c.device_id.as_str())
            .collect();
        connected.sort_unstable();
        connected.dedup();
        let listen = self.store().load_listen();
        let l = self.owner.listener.lock().unwrap();
        let devices = self
            .store()
            .load_devices()
            .map(|f| f.devices.iter().filter(|d| !d.is_revoked()).count())
            .unwrap_or(0);
        json!({
            "version": self.config().version,
            "gateway_id": self.store().gateway_id(),
            "cert_sha256": self.store().cert_sha256(),
            "hub_name": self.config().hub_name,
            "pid": std::process::id(),
            "listening": {
                "enabled": listen.enabled || self.config().listen.is_some(),
                "port": listen.port,
                "bound": l.listeners.iter().map(|(b, _)| b.to_string()).collect::<Vec<_>>(),
                "error": l.error,
            },
            "addresses": self.addresses(),
            "relay": self.relay_status(),
            "manager_relays": self.manager_relays_status(),
            "connected_devices": connected.len(),
            "paired_devices": devices,
        })
    }

    fn devices_list(&self) -> Result<Value, RpcError> {
        let f = self.store().load_devices().map_err(store_err)?;
        let activity = self.store().load_activity();
        let clients = self.clients_snapshot();
        let devices: Vec<Value> = f
            .devices
            .iter()
            .map(|d| {
                let conns: Vec<Value> = clients
                    .iter()
                    .filter(|c| !c.local_owner && c.device_id == d.id)
                    .filter_map(|c| c.remote.get().map(|r| (c, r)))
                    .map(|(c, r)| json!({"via": shown_addr(r.via), "from": shown_addr(r.peer),
                                    "since_unix": r.since_unix,
                                    "routes": c.routes.lock().unwrap().clone()}))
                    .collect();
                let a = activity.get(&d.id);
                json!({
                    "id": d.id, "name": d.name, "kind": d.kind,
                    "permission": d.permission,
                    "key_sha256": d.key_sha256,
                    "created_at_unix": d.created_at_unix,
                    "revoked": d.is_revoked(),
                    "revoked_at_unix": d.revoked_at_unix,
                    "last_seen_unix": if conns.is_empty() { a.map(|a| a.last_seen_unix) } else { Some(now_unix()) },
                    "last_via": a.map(|a| a.via.clone()),
                    "connections": conns,
                })
            })
            .collect();
        Ok(json!({"revision": f.revision, "devices": devices}))
    }

    /// Handles a hub-level method of the owner (and `hub.ping`); `None`
    /// when `method` is not one of them.
    pub fn owner_method(
        self: &Arc<Self>,
        c: &Arc<ClientShared>,
        method: &str,
        v: &Value,
    ) -> Option<Result<Value, RpcError>> {
        const OWNER: &[&str] = &[
            HUB_STATUS,
            HUB_SET_LISTENING,
            HUB_SET_RELAY,
            HUB_STOP,
            PAIRING_START,
            PAIRING_STATUS,
            PAIRING_CANCEL,
            PAIRING_APPROVE,
            DEVICES_LIST,
            DEVICES_REVOKE,
            DEVICES_RENAME,
        ];
        if method == HUB_PING {
            return Some(Ok(json!({})));
        }
        if method == DEVICE_RENAME {
            if c.local_owner {
                return Some(Err(bad_params("the owner is not a device")));
            }
            let name = v["params"]["name"].as_str().unwrap_or_default();
            return Some(
                self.store()
                    .rename_device(&c.device_id, name)
                    .map(|d| json!({"device_id": d.id, "name": d.name}))
                    .map_err(|e| match e {
                        // A machine's own hub holds a copy only.
                        crate::store::StoreError::NoDevice(_) => biz_error(
                            ApiErrorCode::Forbidden,
                            "rename this device on the Mac it is paired with",
                            Retry::Never,
                        ),
                        e => bad_params(&e.to_string()),
                    }),
            );
        }
        if method == DEVICE_ROUTES {
            let routes = v["params"]["routes"].clone();
            if !routes.is_array() {
                return Some(Err(bad_params("routes must be an array")));
            }
            *c.routes.lock().unwrap() = routes;
            return Some(Ok(json!({})));
        }
        if !OWNER.contains(&method) {
            return None;
        }
        if !c.local_owner {
            return Some(Err(forbidden()));
        }
        let p = &v["params"];
        Some(match method {
            HUB_STATUS => Ok(self.status()),
            HUB_SET_LISTENING => (|| {
                let enabled = p["enabled"]
                    .as_bool()
                    .ok_or_else(|| bad_params("enabled is required"))?;
                let port = p["port"]
                    .as_u64()
                    .map(u16::try_from)
                    .transpose()
                    .map_err(|_| bad_params("port"))?;
                self.set_listening(enabled, port)?;
                Ok(self.status())
            })(),
            HUB_SET_RELAY => (|| {
                // `manager`: a managing hub's relay (a machine hub keeps one
                // per manager); absent: this hub's own.
                let manager = match p["manager"].as_str() {
                    Some(m) if crate::store::valid_manager(m) => Some(m),
                    Some(_) => return Err(bad_params("manager is not a gateway id")),
                    None => None,
                };
                if p["clear"].as_bool() == Some(true) {
                    self.set_relay(manager, None)?;
                    return Ok(self.status());
                }
                let field = |k: &str| {
                    p[k].as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| bad_params(&format!("{k} is required")))
                };
                let s = RelaySettings {
                    url: field("url")?,
                    token: field("token")?,
                    relay_id: field("relay_id")?,
                    enabled: p["enabled"].as_bool().unwrap_or(true),
                };
                if !(s.url.starts_with("https://") || s.url.starts_with("http://")) {
                    return Err(bad_params("url must start with https://"));
                }
                if !yahui_relay::is_relay_id(&s.relay_id) {
                    return Err(bad_params("relay_id must be 32 hex characters"));
                }
                if s.token.len() < 16 {
                    return Err(bad_params("token is too short"));
                }
                self.set_relay(manager, Some(s))?;
                Ok(self.status())
            })(),
            HUB_STOP => {
                info!("stop requested by the owner");
                let me = self.clone();
                tokio::spawn(async move {
                    // Let the answer leave first.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    me.shutdown();
                });
                Ok(json!({"stopping": true}))
            }
            PAIRING_START => (|| {
                let permission = match p["permission"].as_str() {
                    Some("control") => Permission::Control,
                    Some("read") => Permission::Read,
                    _ => return Err(bad_params("permission must be control or read")),
                };
                let addresses = self.addresses();
                let ttl = p["ttl_secs"]
                    .as_u64()
                    .map(Duration::from_secs)
                    .unwrap_or(self.config().pairing_ttl);
                // With this hub's own relay (configured and on), the device
                // may also come through a one-time rendezvous there (docs
                // 02.08 "Pairing through the relay"); a rendezvous lives at
                // most 15 minutes.
                let relay = self
                    .relay_for_devices(None)
                    .filter(|_| ttl.as_secs() <= yahui_relay::pairing::MAX_SECS);
                if addresses.is_empty() && relay.is_none() {
                    let why = if self.bound().is_empty() {
                        "Devices can't connect: allow devices to connect first."
                    } else {
                        "This Mac has no network address another device could reach."
                    };
                    return Err(biz_error(
                        ApiErrorCode::CapabilityUnavailable,
                        why,
                        Retry::UserAction,
                    ));
                }
                let (id, code, expires) = self
                    .owner
                    .book
                    .lock()
                    .unwrap()
                    .start(permission, c.conn_no, ttl);
                let (relay_url, relay_ticket) = match &relay {
                    Some(r) => {
                        let token = yahui_relay::pairing::dial_token(&code);
                        let rendezvous = yahui_relay::pairing::rendezvous_id(&token);
                        let ticket =
                            yahui_relay::pairing::ticket_for_token(&r.token, &rendezvous, expires);
                        self.start_pairing_relay(&id, r, rendezvous, expires);
                        (r.url.clone(), ticket)
                    }
                    None => (String::new(), String::new()),
                };
                let payload = PairingPayload {
                    gateway_id: self.store().gateway_id().into(),
                    hub_name: self.config().hub_name.clone(),
                    cert_sha256: self.store().cert_sha256(),
                    addresses: addresses.clone(),
                    code,
                    expires_at_unix: expires,
                    relay_url: relay_url.clone(),
                    relay_ticket,
                };
                info!(pairing = %id, relay = relay.is_some(), "pairing window opened");
                let relay = relay
                    .map(|_| json!({"url": relay_url, "state": self.pairing_relay_state(&id)}));
                Ok(json!({"pairing_id": id, "payload": payload.encode(),
                          "expires_at_unix": expires, "addresses": addresses,
                          "hub_name": self.config().hub_name, "relay": relay}))
            })(),
            PAIRING_STATUS => (|| {
                let id = p["pairing_id"]
                    .as_str()
                    .ok_or_else(|| bad_params("pairing_id is required"))?;
                let s = self.owner.book.lock().unwrap().status(id);
                let mut v = match s {
                    Status::Pending { expires_at_unix } => {
                        json!({"state": "pending", "expires_at_unix": expires_at_unix})
                    }
                    // A claim through the relay waits for the owner: the
                    // sheet asks "iPhone 'X' wants to pair through the relay".
                    Status::Approval(a) => json!({"state": "approval", "via": a.via,
                        "device": {"name": a.name, "kind": a.kind},
                        "approval_expires_at_unix": a.expires_at_unix}),
                    Status::Paired(d) => json!({"state": "paired", "device": {
                        "id": d.id, "name": d.name, "kind": d.kind, "permission": d.permission}}),
                    Status::Expired => json!({"state": "expired"}),
                    Status::Cancelled => json!({"state": "cancelled"}),
                    Status::Declined(r) => json!({"state": "declined", "reason": r}),
                    Status::Unknown => json!({"state": "unknown"}),
                };
                // The relay rendezvous: connecting, ready, used, closed,
                // unsupported (an older relay), unauthorized, over_quota, failed.
                if let Some(st) = self.pairing_relay_state(id) {
                    v["relay"] = json!(st);
                }
                Ok(v)
            })(),
            PAIRING_CANCEL => match p["pairing_id"].as_str() {
                Some(id) => {
                    let cancelled = self.owner.book.lock().unwrap().cancel(id);
                    self.stop_pairing_relay(id);
                    // A claim that waits for approval is declined.
                    self.decline_waiting(id);
                    Ok(json!({"cancelled": cancelled}))
                }
                None => Err(bad_params("pairing_id is required")),
            },
            PAIRING_APPROVE => (|| {
                let id = p["pairing_id"]
                    .as_str()
                    .ok_or_else(|| bad_params("pairing_id is required"))?;
                let allow = p["allow"]
                    .as_bool()
                    .ok_or_else(|| bad_params("allow is required"))?;
                // Only the sheet that opened the window answers for it.
                if self.owner.book.lock().unwrap().owner_of(id) != Some(c.conn_no) {
                    return Err(biz_error(
                        ApiErrorCode::Forbidden,
                        "only the connection that opened this pairing window may answer it",
                        Retry::Never,
                    ));
                }
                let tx = self.owner.approvals.lock().unwrap().remove(id);
                match tx {
                    Some(tx) => {
                        let _ = tx.send(allow);
                        info!(pairing = %id, allow, "owner answered a pairing through the relay");
                        Ok(json!({"pairing_id": id, "allowed": allow}))
                    }
                    None => Err(bad_params("no claim waits for approval in this window")),
                }
            })(),
            DEVICES_LIST => self.devices_list(),
            DEVICES_RENAME => (|| {
                let id = p["device_id"]
                    .as_str()
                    .ok_or_else(|| bad_params("device_id is required"))?;
                let name = p["name"].as_str().unwrap_or_default();
                let d = self
                    .store()
                    .rename_device(id, name)
                    .map_err(|e| bad_params(&e.to_string()))?;
                Ok(json!({"device_id": d.id, "name": d.name}))
            })(),
            DEVICES_REVOKE => (|| {
                let id = p["device_id"]
                    .as_str()
                    .ok_or_else(|| bad_params("device_id is required"))?;
                let d = self.store().revoke_device(id).map_err(|e| match e {
                    crate::store::StoreError::NoDevice(_) => bad_params("no such device"),
                    e => store_err(e),
                })?;
                if let Ok(f) = self.store().load_registry() {
                    self.enforce_devices(&f);
                }
                info!(device = %d.id, name = %d.name, "device revoked");
                Ok(json!({"device_id": d.id, "revoked": true}))
            })(),
            _ => unreachable!("listed above"),
        })
    }

    /// The owner connection ended: its pairing windows are withdrawn.
    pub(crate) fn owner_gone(&self, c: &ClientShared) {
        if c.local_owner {
            let ids = self.owner.book.lock().unwrap().cancel_owned(c.conn_no);
            // Their rendezvous close; claims waiting for this sheet's
            // answer are declined.
            for id in ids {
                self.stop_pairing_relay(&id);
                self.decline_waiting(&id);
            }
        }
    }

    /// The hello refusal for a device key that is not (or no longer) paired.
    pub(crate) fn key_refusal(id: &Value, r: crate::store::KeyRefusal) -> Vec<u8> {
        match r {
            crate::store::KeyRefusal::Revoked => hello_refusal_code(
                id,
                ApiErrorCode::DeviceRevoked,
                "This device was removed on the Mac. Pair it again to use it.",
                "revoked",
            ),
            crate::store::KeyRefusal::Unknown => hello_refusal_code(
                id,
                ApiErrorCode::Unauthorized,
                "This device is not paired with this Mac.",
                "unknown_device",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::HubConfig;
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    /// A point where one call can be held: once armed, the next call that
    /// passes it says so and waits until released.
    #[derive(Default)]
    struct Hold(Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>);

    impl Hold {
        /// (the call has reached the point, release it)
        fn arm(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
            let (reached_tx, reached) = mpsc::channel();
            let (release, release_rx) = mpsc::channel();
            *self.0.lock().unwrap() = Some((reached_tx, release_rx));
            (reached, release)
        }

        fn pass(&self) {
            let armed = self.0.lock().unwrap().take();
            if let Some((reached, release)) = armed {
                let _ = reached.send(());
                let _ = release.recv_timeout(Duration::from_secs(10));
            }
        }
    }

    /// The log of one thread: its event `message` passes `hold` (the hub
    /// logs "relay set" between writing a relay setting and applying it).
    struct HoldAtLog {
        message: &'static str,
        hold: Arc<Hold>,
    }

    impl tracing::Subscriber for HoldAtLog {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, e: &tracing::Event<'_>) {
            struct Message(String);
            impl tracing::field::Visit for Message {
                fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                    if f.name() == "message" {
                        self.0 = format!("{v:?}");
                    }
                }
            }
            let mut m = Message(String::new());
            e.record(&mut m);
            if m.0 == self.message {
                self.hold.pass();
            }
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// A hub whose listener follows the setting, on loopback only; its
    /// interface lookup passes `interfaces`.
    fn hub(rt: &tokio::runtime::Runtime, dir: &std::path::Path, interfaces: Arc<Hold>) -> Arc<Hub> {
        let _in = rt.enter();
        let mut cfg = HubConfig::new(dir.to_owned(), "127.0.0.1:0".parse().unwrap());
        cfg.listen = None;
        cfg.listen_settings = true;
        cfg.offer_loopback = true;
        cfg.interface_ips = Arc::new(move || {
            interfaces.pass();
            vec!["127.0.0.1".parse().unwrap()]
        });
        Hub::new(cfg).unwrap()
    }

    fn on_thread<T: Send + 'static>(
        rt: &tokio::runtime::Runtime,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> JoinHandle<T> {
        let h = rt.handle().clone();
        std::thread::spawn(move || {
            let _in = h.enter();
            f()
        })
    }

    /// Gives `t` a second to end; it may be waiting for another change.
    fn settle<T>(t: &JoinHandle<T>) {
        let until = std::time::Instant::now() + Duration::from_secs(1);
        while !t.is_finished() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn two_listen_changes_at_once_leave_the_listener_on_the_one_written_last() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let interfaces = Arc::new(Hold::default());
        let hub = hub(&rt, dir.path(), interfaces.clone());
        // "On" is written and held while it binds; "off" comes meanwhile
        // and is written last.
        let (reached, release) = interfaces.arm();
        let h = hub.clone();
        let on = on_thread(&rt, move || h.set_listening(true, Some(0)));
        reached
            .recv_timeout(Duration::from_secs(10))
            .expect("turning on reached the binding");
        let h = hub.clone();
        let off = on_thread(&rt, move || h.set_listening(false, None));
        settle(&off);
        release.send(()).unwrap();
        on.join().unwrap().unwrap();
        off.join().unwrap().unwrap();
        assert!(!hub.store().load_listen().enabled);
        assert_eq!(hub.bound(), Vec::<SocketAddr>::new(), "listening although turned off");
    }

    #[test]
    fn a_rebind_while_listening_is_turned_off_leaves_it_off() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let interfaces = Arc::new(Hold::default());
        let hub = hub(&rt, dir.path(), interfaces.clone());
        on_thread(&rt, {
            let h = hub.clone();
            move || h.set_listening(true, Some(0))
        })
        .join()
        .unwrap()
        .unwrap();
        assert_eq!(hub.bound().len(), 1);
        // The address loop looks at the interfaces and is held there;
        // listening is turned off meanwhile.
        let (reached, release) = interfaces.arm();
        let h = hub.clone();
        let rebind = on_thread(&rt, move || h.follow_interfaces());
        reached
            .recv_timeout(Duration::from_secs(10))
            .expect("the rebind reached the interfaces");
        let h = hub.clone();
        let off = on_thread(&rt, move || h.set_listening(false, None));
        settle(&off);
        release.send(()).unwrap();
        rebind.join().unwrap();
        off.join().unwrap().unwrap();
        assert!(!hub.store().load_listen().enabled);
        assert_eq!(hub.bound(), Vec::<SocketAddr>::new(), "listening although turned off");
    }

    #[test]
    fn two_relay_changes_at_once_leave_the_listener_on_the_one_written_last() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let hub = hub(&rt, dir.path(), Arc::new(Hold::default()));
        // A relay nobody runs: the listener only tries to connect.
        let relay = RelaySettings {
            url: "http://127.0.0.1:9".into(),
            token: "t".repeat(43),
            relay_id: "1".repeat(32),
            enabled: true,
        };
        // Setting the relay is held between its write and its apply;
        // removing it comes meanwhile and is written last.
        let hold = Arc::new(Hold::default());
        let (reached, release) = hold.arm();
        let log = HoldAtLog {
            message: "relay set",
            hold: hold.clone(),
        };
        let h = hub.clone();
        let set = on_thread(&rt, move || {
            tracing::subscriber::with_default(log, || h.set_relay(None, Some(relay)))
        });
        reached
            .recv_timeout(Duration::from_secs(10))
            .expect("setting the relay was written");
        let h = hub.clone();
        let clear = on_thread(&rt, move || h.set_relay(None, None));
        settle(&clear);
        release.send(()).unwrap();
        set.join().unwrap().unwrap();
        clear.join().unwrap().unwrap();
        assert_eq!(hub.store().load_relay(), None);
        let listening = hub.relay_for_devices(None).is_some();
        hub.stop_relay();
        assert!(!listening, "a relay listener although the relay was removed");
    }
}
