//! Plain values crossing the boundary: records and enums, converted from
//! `yahui-client` / `yahui-protocol` types. Ids are strings (SwiftUI's
//! `Identifiable` ids); revisions are the protocol's decimal strings; open
//! vocabularies are enums with an `Unknown(String)` case that keeps the word.

use yahui_protocol::catalog as pc;
use yahui_protocol::terminal as pt;

/// Declares an FFI enum mirroring a protocol open vocabulary.
macro_rules! open_vocabulary {
    ($(#[$m:meta])* $name:ident from $proto:path { $($v:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
        pub enum $name {
            $($v,)+
            /// A word this version does not know, verbatim.
            Unknown(String),
        }

        impl From<&$proto> for $name {
            fn from(x: &$proto) -> Self {
                use $proto as P;
                match x {
                    $(P::$v => $name::$v,)+
                    P::Unknown(s) => $name::Unknown(s.clone()),
                }
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Configuration and invites

/// Options of a [`crate::YahuiClient`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClientConfig {
    /// Sent as the client platform in `session.hello`.
    #[uniffi(default = "apple")]
    pub platform: String,
    /// Per hub address: TCP connect + TLS + hello.
    #[uniffi(default = 5000)]
    pub connect_timeout_ms: u32,
    /// Upper bound of the initial discovery.
    #[uniffi(default = 3000)]
    pub discovery_limit_ms: u32,
    /// Worker threads of the client's own tokio runtime.
    #[uniffi(default = 2)]
    pub worker_threads: u32,
    /// Bytes of untaken appended output a terminal view holds before it
    /// drops them and reopens the view by itself (a repaint); 0 means the
    /// library default (64 MiB).
    #[uniffi(default = 0)]
    pub view_queue_bytes: u64,
    /// The Latency debug switch at the start (`set_latency_tracing` later).
    #[uniffi(default = false)]
    pub latency_tracing: bool,
    /// With `latency_tracing`: the process started this many ms ago, and
    /// the client begins the `app.cold_start` trace from then before it
    /// dials (`cold_start_trace`); its connection sequence carries it.
    #[uniffi(default = None)]
    pub cold_start_ms_ago: Option<u64>,
    /// The Workspace Groups cache file (one JSON file of every store's last
    /// snapshot): read at the start, rewritten after each change. Display
    /// only; none: nothing is kept across starts.
    #[uniffi(default = None)]
    pub groups_cache_path: Option<String>,
    /// The account usage cache file (the newest settings and the agent
    /// names): read at the start so the assignments show before any
    /// machine answers, rewritten when they change; none: nothing kept.
    #[uniffi(default = None)]
    pub account_usage_cache_path: Option<String>,
    /// The file of what a start shows before the hubs answer (each hub's
    /// machines, their catalogs, the conversations last shown): read at the
    /// start, rewritten after changes. Display only; none: nothing kept.
    #[uniffi(default = None)]
    pub kept_path: Option<String>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        ClientConfig {
            platform: "apple".into(),
            connect_timeout_ms: 5000,
            discovery_limit_ms: 3000,
            worker_threads: 2,
            view_queue_bytes: 0,
            latency_tracing: false,
            cold_start_ms_ago: None,
            groups_cache_path: None,
            account_usage_cache_path: None,
            kept_path: None,
        }
    }
}

/// What pairing with one hub yields: how to reach it, how to recognise it,
/// and this device's key for it. A secret as a whole (the key).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct Invite {
    pub gateway_id: String,
    /// `host:port` candidates (raced; the last that worked first).
    pub addresses: Vec<String>,
    /// SHA-256 (hex) of the hub's certificate.
    pub cert_sha256: String,
    pub device_id: String,
    /// This device's private key for this hub (PKCS#8, base64): keep the
    /// record in the Keychain (this device only) and never log it.
    pub device_key: String,
    /// `read` or `control`.
    pub permission: String,
    /// The hub's display name (the Mac's name; a machine's own hub: its
    /// machine's name); may be empty.
    pub hub_name: String,
    /// The gateway id of the hub whose machine directory named this one
    /// (a machine's own hub); empty for a hub paired directly.
    pub manager: String,
    /// Step 3: the relay that reaches this hub (empty: none), the relay
    /// credential (a secret of the same kind as the record: it grants relay
    /// use only) and the hub's id on it.
    #[uniffi(default = "")]
    pub relay_url: String,
    #[uniffi(default = "")]
    pub relay_token: String,
    #[uniffi(default = "")]
    pub relay_id: String,
}

impl Invite {
    fn relay(&self) -> Option<yahui_protocol::pairing::RelayInfo> {
        (!self.relay_url.is_empty()).then(|| yahui_protocol::pairing::RelayInfo {
            url: self.relay_url.clone(),
            token: self.relay_token.clone(),
            relay_id: self.relay_id.clone(),
        })
    }
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        yahui_client::Invite::from(self.clone()).fmt(f)
    }
}

impl From<yahui_client::Invite> for Invite {
    fn from(i: yahui_client::Invite) -> Self {
        Invite {
            gateway_id: i.gateway_id,
            addresses: i.addresses,
            cert_sha256: i.cert_sha256,
            device_id: i.device_id,
            device_key: i.device_key,
            permission: i.permission.as_str().to_owned(),
            hub_name: i.hub_name,
            manager: i.manager,
            relay_url: i.relay.as_ref().map(|r| r.url.clone()).unwrap_or_default(),
            relay_token: i
                .relay
                .as_ref()
                .map(|r| r.token.clone())
                .unwrap_or_default(),
            relay_id: i.relay.map(|r| r.relay_id).unwrap_or_default(),
        }
    }
}

impl From<Invite> for yahui_client::Invite {
    fn from(i: Invite) -> Self {
        let relay = i.relay();
        yahui_client::Invite {
            relay,
            gateway_id: i.gateway_id,
            addresses: i.addresses,
            cert_sha256: i.cert_sha256,
            device_id: i.device_id,
            device_key: i.device_key,
            permission: i.permission.into(),
            hub_name: i.hub_name,
            manager: i.manager,
        }
    }
}

/// What a pairing text says, before anything is dialled (for the phone's
/// confirmation and errors).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairingPreview {
    pub gateway_id: String,
    pub hub_name: String,
    pub addresses: Vec<String>,
    /// When the code expires (Unix seconds, the hub's clock).
    pub expires_at_unix: u64,
    /// The relay the Mac also waits at for this code (docs 02.08 "Pairing
    /// through the relay"); empty: direct addresses only. A pairing through
    /// it waits until the owner approves it on the Mac.
    pub relay_url: String,
}

/// Why pairing failed (what the phone tells the user).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum PairingError {
    /// Not a Yahui pairing code, or a damaged one.
    #[error("{message}")]
    NotPairing { message: String },
    /// The code expired: show a new one on the Mac.
    #[error("the pairing code has expired")]
    Expired,
    /// Already used, withdrawn (the sheet closed) or unknown (`reason`:
    /// `used`, `cancelled`, `unknown`, `too_many_attempts`).
    #[error("the pairing code is no longer valid ({reason})")]
    Invalid { reason: String },
    /// No address answered: another network, the Mac asleep, or devices
    /// not allowed to connect.
    #[error("the Mac is not reachable: {message}")]
    Unreachable { message: String },
    /// Something answered that is not the Mac that showed the code.
    #[error("the computer that answered is not the one that showed this code")]
    WrongHub,
    #[error("{message}")]
    Other { message: String },
}

impl From<yahui_client::PairError> for PairingError {
    fn from(e: yahui_client::PairError) -> Self {
        use yahui_client::PairError as P;
        match e {
            P::NotPairing(message) => PairingError::NotPairing { message },
            P::Expired => PairingError::Expired,
            P::Invalid(reason) => PairingError::Invalid { reason },
            P::Unreachable(message) => PairingError::Unreachable { message },
            P::WrongHub => PairingError::WrongHub,
            P::Other(message) => PairingError::Other { message },
        }
    }
}

// ---------------------------------------------------------------------------
// Hubs and machines

/// One configured hub (one invite).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HubStatus {
    /// Position in the invite list; machines name hubs by it.
    pub index: u32,
    pub gateway_id: String,
    pub connected: bool,
    /// The last connection or listing error.
    pub last_error: Option<String>,
    /// The address the connection uses now (its route), when connected.
    pub address: Option<String>,
    /// How the connection reaches the hub: `tls`, `relay`, `local_socket`,
    /// or `tailnet` (through this device's own Tailscale node); empty
    /// while not connected.
    #[uniffi(default = "")]
    pub route: String,
    /// The hub's refusal of this device until it accepts it again
    /// (`device_revoked`, `unauthorized`).
    pub refusal: Option<String>,
    /// The hub's addresses as last announced (the working one first).
    pub addresses: Vec<String>,
    /// A machine's own hub named by this manager's directory (step 2);
    /// empty for a hub paired directly.
    pub manager: String,
    /// No longer offered by its manager: not dialled.
    pub retired: bool,
}

open_vocabulary! {
    /// Link state between a hub and the machine's source.
    LinkState from yahui_protocol::hub::ConnectionState {
        Connecting, Online, Reconnecting, Attention, Disabled,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProtocolVersion {
    pub name: String,
    pub version: u32,
}

/// A protocol this machine cannot speak with this client, and who is too old
/// (`client`, `hub`, `source`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpgradeNotice {
    pub protocol: String,
    pub too_old: Vec<String>,
}

/// One hub that lists the machine.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MachineRoute {
    pub hub: u32,
    pub gateway_id: String,
    /// This client is connected to that hub.
    pub hub_online: bool,
    pub link: LinkState,
    /// Versions negotiated for the machine through this hub.
    pub protocols: Vec<ProtocolVersion>,
    pub upgrade_required: Vec<UpgradeNotice>,
    /// The hub's own key of the machine (the Mac app's added machines).
    pub hub_key: Option<String>,
    /// What the hub's bridge reports it is doing (`updating`).
    pub activity: Option<String>,
    /// Why the link is not online.
    pub last_error: Option<String>,
    /// How this hub reaches the machine: `direct` (the machine's own hub),
    /// `via_hub` (the Mac), `relay_direct`, `relay_via_hub` (step 3).
    pub kind: String,
    /// The address the connection to this hub uses now.
    pub address: Option<String>,
}

/// One machine, merged across hubs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Machine {
    pub id: String,
    /// Yahui's name of the link: shown only through `name`; the starting
    /// text of Rename.
    pub label: String,
    /// The name Herdr gives it (a Herdr that saved it; a machine no hub
    /// reaches over ssh: its own hub's host name): the prefix of its Herdr
    /// addresses. Kept while no hub lists it.
    pub herdr_name: Option<String>,
    /// The name to show wherever the machine is named: `herdr_name`, else
    /// `label`; "name (2)" for the second of two machines with one name
    /// (by id). Empty when it has none.
    pub name: String,
    /// A hub currently reaches it (a route is selected).
    pub reachable: bool,
    /// The hub its requests and views go through.
    pub selected_hub: Option<u32>,
    /// Link state of the selected route (else the first listing hub).
    pub link: Option<LinkState>,
    /// Negotiated versions of that route.
    pub protocols: Vec<ProtocolVersion>,
    /// Upgrade notices of that route; nonempty: show "needs upgrade", not
    /// offline and not an empty catalog.
    pub upgrade_required: Vec<UpgradeNotice>,
    /// The catalog protocol is unusable for this machine.
    pub needs_upgrade: bool,
    /// Every hub whose last list had this machine, in hub order.
    pub routes: Vec<MachineRoute>,
    /// Of the selected route (else the first): the hub's key of the
    /// machine, what its bridge reports (`updating`), why it is not online.
    pub hub_key: Option<String>,
    pub activity: Option<String>,
    pub last_error: Option<String>,
    /// Of the same route: the version line of the gateway that runs the
    /// machine's source (`0.0.8 (1a2b3c4d5e6f)`), the last one its hub
    /// knows while the machine or the hub is offline; none when that hub
    /// lists none. Display only.
    pub gateway_version: Option<String>,
    /// The kind of the selected route (`direct`, `via_hub`, …) and the
    /// address its hub connection uses: the route the phone shows.
    pub route: Option<String>,
    pub route_address: Option<String>,
}

fn protocols(p: &yahui_protocol::version::ProtocolVersions) -> Vec<ProtocolVersion> {
    p.iter()
        .map(|(name, version)| ProtocolVersion {
            name: name.clone(),
            version: *version,
        })
        .collect()
}

fn notices(u: &[yahui_protocol::hub::UpgradeRequired]) -> Vec<UpgradeNotice> {
    u.iter()
        .map(|u| UpgradeNotice {
            protocol: u.protocol.clone(),
            too_old: u.too_old.iter().map(|p| p.as_str().to_owned()).collect(),
        })
        .collect()
}

impl From<&yahui_client::MachineView> for Machine {
    fn from(m: &yahui_client::MachineView) -> Self {
        let routes: Vec<MachineRoute> = m
            .routes
            .iter()
            .map(|r| MachineRoute {
                hub: r.hub as u32,
                gateway_id: r.gateway_id.clone(),
                hub_online: r.hub_online,
                link: (&r.connection).into(),
                protocols: protocols(&r.protocols),
                upgrade_required: notices(&r.upgrade_required),
                hub_key: r.hub_key.clone(),
                activity: r.activity.clone(),
                last_error: r.last_error.clone(),
                kind: r.kind.as_str().to_owned(),
                address: r.address.clone(),
            })
            .collect();
        let main = m
            .selected_hub
            .and_then(|h| m.routes.iter().find(|r| r.hub == h))
            .or_else(|| m.routes.first());
        let catalog = yahui_protocol::version::CATALOG;
        Machine {
            id: m.id.to_string(),
            label: m.label.clone(),
            herdr_name: m.herdr_name.clone(),
            name: m.name.clone(),
            reachable: m.reachable,
            selected_hub: m.selected_hub.map(|h| h as u32),
            link: main.map(|r| (&r.connection).into()),
            protocols: main.map(|r| protocols(&r.protocols)).unwrap_or_default(),
            upgrade_required: main
                .map(|r| notices(&r.upgrade_required))
                .unwrap_or_default(),
            needs_upgrade: main.is_some_and(|r| {
                !r.protocols.contains_key(catalog)
                    || r.upgrade_required.iter().any(|u| u.protocol == catalog)
            }),
            hub_key: main.and_then(|r| r.hub_key.clone()),
            activity: main.and_then(|r| r.activity.clone()),
            last_error: main.and_then(|r| r.last_error.clone()),
            gateway_version: main.and_then(|r| r.gateway_version.clone()),
            route: m.route.map(|k| k.as_str().to_owned()),
            route_address: m
                .selected_hub
                .and_then(|h| m.routes.iter().find(|r| r.hub == h))
                .and_then(|r| r.address.clone()),
            routes,
        }
    }
}

/// A machine a hub keeps a link to that never reached its source (no
/// machine id yet): what the link is doing until the machine is listed.
/// Re-read after `MachinesChanged`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnresolvedMachine {
    pub hub: u32,
    /// The hub's own key of the link (the Mac app's added machines).
    pub hub_key: Option<String>,
    pub label: String,
    /// The name the Herdr on the hub's machine gives it; shown before
    /// `label`.
    pub herdr_name: Option<String>,
    pub link: LinkState,
    /// Why the link is not online.
    pub last_error: Option<String>,
    /// What the hub's bridge reports (`installing`, `updating`).
    pub activity: Option<String>,
}

impl From<&yahui_client::UnresolvedView> for UnresolvedMachine {
    fn from(u: &yahui_client::UnresolvedView) -> Self {
        UnresolvedMachine {
            hub: u.hub as u32,
            hub_key: u.hub_key.clone(),
            label: u.label.clone(),
            herdr_name: u.herdr_name.clone(),
            link: (&u.connection).into(),
            last_error: u.last_error.clone(),
            activity: u.activity.clone(),
        }
    }
}

#[cfg(test)]
mod machine_name_tests {
    use super::*;

    /// The records carry the names the client library gives a machine and
    /// an unresolved link.
    #[test]
    fn machine_records_carry_the_herdr_name_and_the_name_shown() {
        let v = yahui_client::MachineView {
            id: "m-2".into(),
            label: "me@build".into(),
            herdr_name: Some("devbox".into()),
            name: "devbox (2)".into(),
            reachable: false,
            selected_hub: None,
            route: None,
            routes: Vec::new(),
        };
        let m = Machine::from(&v);
        assert_eq!(
            (m.label.as_str(), m.herdr_name.as_deref(), m.name.as_str()),
            ("me@build", Some("devbox"), "devbox (2)")
        );
        let u = yahui_client::UnresolvedView {
            hub: 0,
            hub_key: None,
            label: "me@gpu".into(),
            herdr_name: Some("gpu".into()),
            connection: yahui_protocol::hub::ConnectionState::Connecting,
            last_error: None,
            activity: None,
        };
        let r = UnresolvedMachine::from(&u);
        assert_eq!((r.label.as_str(), r.herdr_name.as_deref()), ("me@gpu", Some("gpu")));
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;
    use serde_json::json;

    fn route(hub: usize, gateway_version: Option<&str>) -> yahui_client::RouteView {
        yahui_client::RouteView {
            hub,
            gateway_id: format!("gw-{hub}"),
            hub_online: true,
            connection: yahui_protocol::hub::ConnectionState::Online,
            protocols: Default::default(),
            upgrade_required: Vec::new(),
            gateway_version: gateway_version.map(str::to_owned),
            hub_key: None,
            activity: None,
            last_error: None,
            kind: yahui_client::route::RouteKind::Direct,
            address: None,
            group_writes: false,
        }
    }

    /// A machine's gateway version is the selected route's, else the first
    /// route's, as its hub lists it; none when that hub lists none.
    #[test]
    fn a_machine_carries_the_gateway_version_of_its_main_route() {
        let machine = |selected_hub: Option<usize>| {
            let v = yahui_client::MachineView {
                id: "m-1".into(),
                label: "studio".into(),
                herdr_name: None,
                name: "studio".into(),
                reachable: selected_hub.is_some(),
                selected_hub,
                route: None,
                routes: vec![
                    route(0, Some("0.0.7 (9f8e7d6c5b4a)")),
                    route(1, Some("0.0.8 (1a2b3c4d5e6f)")),
                    route(2, None),
                ],
            };
            Machine::from(&v).gateway_version
        };
        assert_eq!(machine(Some(1)).as_deref(), Some("0.0.8 (1a2b3c4d5e6f)"));
        assert_eq!(machine(None).as_deref(), Some("0.0.7 (9f8e7d6c5b4a)"));
        assert_eq!(machine(Some(2)), None);
    }

    /// Each runtime carries the version its backend reports, none before it
    /// has reported one.
    #[test]
    fn a_runtime_carries_its_backend_version() {
        let rt = |id: &str, backend: &str, version: Option<&str>| {
            let mut v = json!({"id": id, "machine_id": "machine-a", "backend": backend,
                "session_name": "default", "epoch": "e", "revision": "1", "freshness": "live",
                "observed_at": "x", "capabilities": []});
            if let Some(s) = version {
                v["backend_version"] = json!(s);
            }
            v
        };
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [rt("rt-1", "herdr", Some("0.9.5")), rt("rt-2", "herdr-core", None)],
            "workspaces": [], "tabs": [], "panes": [], "terminals": []});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let mut got: Vec<(String, Option<String>)> = Catalog::of(&st, 0, false)
            .runtimes
            .into_iter()
            .map(|r| (r.id, r.backend_version))
            .collect();
        got.sort();
        assert_eq!(got, [("rt-1".to_owned(), Some("0.9.5".to_owned())), ("rt-2".to_owned(), None)]);
    }

    /// Each runtime carries the ratios it keeps, none when it keeps any in
    /// (0, 1).
    #[test]
    fn a_runtime_carries_its_ratio_range() {
        let rt = |id: &str, range: Option<(f64, f64)>| {
            let mut v = json!({"id": id, "machine_id": "machine-a", "backend": "herdr",
                "session_name": "default", "epoch": "e", "revision": "1", "freshness": "live",
                "observed_at": "x", "capabilities": ["layout.set_ratio"]});
            if let Some((min, max)) = range {
                v["ratio_range"] = json!({"min": min, "max": max});
            }
            v
        };
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [rt("rt-1", Some((0.1, 0.9))), rt("rt-2", None)],
            "workspaces": [], "tabs": [], "panes": [], "terminals": []});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let mut got: Vec<(String, Option<RatioRange>)> = Catalog::of(&st, 0, false)
            .runtimes
            .into_iter()
            .map(|r| (r.id, r.ratio_range))
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            [("rt-1".to_owned(), Some(RatioRange { min: 0.1, max: 0.9 })), ("rt-2".to_owned(), None)]
        );
    }
}

// ---------------------------------------------------------------------------
// Catalog

open_vocabulary! {
    /// Backend kind of a runtime. Do not branch on it; use capabilities.
    Backend from pc::Backend { Herdr, HerdrCore }
}

open_vocabulary! {
    /// Whether the source currently observes the runtime.
    Freshness from pc::Freshness { Live, Stale }
}

open_vocabulary! {
    /// `Horizontal`: left/right split; `Vertical`: top/bottom split.
    Axis from pc::Axis { Horizontal, Vertical }
}

open_vocabulary! {
    Lifecycle from pc::Lifecycle { Live, Finished }
}

open_vocabulary! {
    /// How a terminal's agent was identified.
    IdentifiedBy from pc::IdentifiedBy { Backend, SelfReported, ProcessProof }
}

open_vocabulary! {
    /// Where a terminal status came from.
    StatusSource from pc::StatusSource { BackendDetected, ProgramReported, Derived }
}

/// One backend instance on a machine.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Runtime {
    pub id: String,
    pub backend: Backend,
    pub session_name: String,
    /// Opaque; changes when the backend restarts (a precondition of commands
    /// and views, taken care of by this library).
    pub epoch: String,
    /// Liveness.
    pub freshness: Freshness,
    pub observed_at: String,
    /// Supported command kinds, optionally with an `:option` suffix.
    pub capabilities: Vec<String>,
    pub revision: String,
    /// The agents `agent.launch` can start here (installed on the machine),
    /// in the source's order; empty when none or not reported.
    pub launchers: Vec<Launcher>,
    /// The ratios the runtime keeps for `layout.set_ratio` (a divider is
    /// dragged only inside them); none: any ratio in (0, 1).
    pub ratio_range: Option<RatioRange>,
    /// The version the backend reports of itself (`0.9.5`); while the
    /// runtime is stale, the last one it reported; none until it has
    /// reported one. Display only.
    pub backend_version: Option<String>,
}

/// The ratios a runtime keeps (`Runtime.ratio_range`), both ends included.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RatioRange {
    pub min: f64,
    pub max: f64,
}

/// An agent a runtime can start (`Runtime.launchers`,
/// protocol/agent-launch.md).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Launcher {
    /// The agent kind (`Terminal.agent.kind` once it runs); `agent.launch`
    /// names it.
    pub agent: String,
    /// Display name.
    pub name: String,
    /// What `yolo: true` adds to the command line, as typed; empty: the
    /// agent has no such mode.
    pub yolo_args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorktreeInfo {
    pub repo_key: String,
    pub repo_name: String,
    pub checkout_path: String,
    pub is_linked_worktree: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Workspace {
    pub id: String,
    pub runtime_id: String,
    pub label: String,
    pub order: i64,
    /// The workspace's tabs by `order`.
    pub tab_ids: Vec<String>,
    /// Source focus; display information only.
    pub active_tab_id: Option<String>,
    pub worktree: Option<WorktreeInfo>,
    pub branch: Option<String>,
    /// The linked-worktree group this workspace leads or belongs to.
    pub worktree_group: Option<WorktreeGroup>,
    /// The origin remote of the workspace's repository without credentials (project icons).
    #[uniffi(default = None)]
    pub remote_url: Option<String>,
    pub revision: String,
    /// The workspace's Herdr ID (`w1`), the part of its Herdr address after
    /// the machine (see [`herdr_workspace_address`]). `None` on a runtime
    /// that is not Herdr or an older source.
    pub herdr_address: Option<String>,
    /// When a device last showed it (RFC 3339, the source's clock); `None`
    /// until shown, or on an older source. Recent reads it through
    /// `recent_workspaces`; a change of it alone is a catalog change.
    #[uniffi(default = None)]
    pub shown_at: Option<String>,
}

/// A workspace and when it was last shown (milliseconds since the epoch):
/// one of this device's visits, or a Recent entry with the later of its
/// machine's time and this device's (`recent_workspaces`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkspaceVisit {
    pub machine_id: String,
    pub workspace_id: String,
    pub at_ms: i64,
}

impl From<WorkspaceVisit> for yahui_client::recent::Shown {
    fn from(v: WorkspaceVisit) -> Self {
        yahui_client::recent::Shown { machine_id: v.machine_id.into(), workspace_id: v.workspace_id.into(), at_ms: v.at_ms }
    }
}

impl From<yahui_client::recent::Shown> for WorkspaceVisit {
    fn from(s: yahui_client::recent::Shown) -> Self {
        WorkspaceVisit { machine_id: s.machine_id.to_string(), workspace_id: s.workspace_id.to_string(), at_ms: s.at_ms }
    }
}

/// A linked-worktree group of one runtime (set on the parent and on every
/// member): the only open main checkout of a repository and its open linked
/// worktrees.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorktreeGroup {
    /// The main-checkout workspace.
    pub parent_workspace_id: String,
    /// The linked-worktree workspaces, catalog order (the parent not included).
    pub member_workspace_ids: Vec<String>,
    /// `workspace.close` of the parent without `group` closes the members
    /// too (Herdr); `false`: only the parent (herdr-core).
    pub close_closes_group: bool,
}

/// A tab's layout tree.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LayoutNode {
    Leaf {
        pane_id: String,
    },
    Split {
        axis: Axis,
        /// Share of `first`, in (0, 1).
        ratio: f64,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
        /// The rest of the parent split's row or column (catalog `continues`):
        /// the parent's divider moves only the two parts beside it.
        continues: bool,
    },
}

impl From<&pc::PaneLayout> for LayoutNode {
    fn from(l: &pc::PaneLayout) -> Self {
        match l {
            pc::PaneLayout::Pane { pane_id } => LayoutNode::Leaf {
                pane_id: pane_id.to_string(),
            },
            pc::PaneLayout::Split {
                axis,
                ratio,
                first,
                second,
                continues,
            } => LayoutNode::Split {
                axis: axis.into(),
                ratio: *ratio,
                first: Box::new(first.as_ref().into()),
                second: Box::new(second.as_ref().into()),
                continues: *continues,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Tab {
    pub id: String,
    pub workspace_id: String,
    pub runtime_id: String,
    pub label: String,
    pub order: i64,
    /// Layout leaves, depth-first.
    pub pane_ids: Vec<String>,
    /// `None`: an empty tab.
    pub layout: Option<LayoutNode>,
    /// The pane the runtime shows alone (Herdr's zoom, shared by every
    /// client); `None` when not zoomed or the runtime has no zoom.
    pub zoomed_pane_id: Option<String>,
    /// The user muted the tab's status alerts: every terminal its panes
    /// show is muted, also panes added later (`Terminal.alerts_muted`).
    /// The tab's muted glyph; the tab menu's Mute Tab / Unmute Tab.
    pub muted: bool,
    pub revision: String,
    /// `workspace:tab` in Herdr's own IDs (`w1:t2`), the part of the tab's
    /// Herdr address after the machine (see [`herdr_tab_address`]). `None`
    /// on a runtime that is not Herdr or an older source.
    pub herdr_address: Option<String>,
}

/// What a pane shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PaneContent {
    Terminal {
        terminal_id: String,
    },
    /// A non-terminal panel (file, diff, preview, …).
    Other {
        content_type: String,
    },
    /// A content kind this version does not know (JSON, for diagnostics).
    Unknown {
        json: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Pane {
    pub id: String,
    pub runtime_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub title: Option<String>,
    pub content: PaneContent,
    pub revision: String,
    /// The part of the pane's address after the machine. Herdr:
    /// `workspace:tab:pane` in Herdr's own IDs (`w1:t2:p3`, always three
    /// `:`-separated parts; see [`herdr_pane_address`]), put after the
    /// machine with `:`. herdr-core: the terminal's own ID (`t2w`, never a
    /// `:`; see [`herdr_core_pane_address`]), put after the machine with
    /// `/`. `None` for a pane that shows no terminal on herdr-core, or from
    /// an older source.
    pub herdr_address: Option<String>,
}

/// Herdr addresses after the machine, from the catalog's `extra.native_id`
/// of a workspace, a tab and a pane (Herdr's public IDs `w1`, `w1:t2`,
/// `w1:p3`; the source's Herdr backend sets them), with the `<workspace>:`
/// prefix dropped from the tab and pane IDs: the workspace `w1`, the tab
/// `w1:t2`, the pane `w1:t2:p3`. Each part is a Herdr CLI ID once the
/// workspace is put back (`w1`, `w1:t2`, `w1:p3`). An ID without the prefix
/// is kept whole; any missing or empty ID gives `None`.
fn herdr_address(workspace: Option<&str>, rest: &[Option<&str>]) -> Option<String> {
    let w = workspace.filter(|w| !w.is_empty())?;
    let prefix = format!("{w}:");
    let mut out = w.to_owned();
    for id in rest {
        let id = id.filter(|id| !id.is_empty())?;
        out.push(':');
        out.push_str(id.strip_prefix(prefix.as_str()).unwrap_or(id));
    }
    Some(out)
}

/// A workspace's Herdr address after the machine: its Herdr ID (`w1`).
pub fn herdr_workspace_address(workspace: Option<&str>) -> Option<String> {
    herdr_address(workspace, &[])
}

/// A tab's Herdr address after the machine: `workspace:tab` (`w1:t2`).
pub fn herdr_tab_address(workspace: Option<&str>, tab: Option<&str>) -> Option<String> {
    herdr_address(workspace, &[tab])
}

/// A pane's Herdr address after the machine: `workspace:tab:pane` (`w1:t2:p3`).
pub fn herdr_pane_address(
    workspace: Option<&str>,
    tab: Option<&str>,
    pane: Option<&str>,
) -> Option<String> {
    herdr_address(workspace, &[tab, pane])
}

/// A herdr-core pane's address after the machine: its terminal's ID as the
/// catalog's `extra.native_id` gives it (`t2w`; `machine-a/t2w` with the
/// machine). herdr-core has only flat terminals, so no workspace or tab
/// part; a pane without a terminal has none.
pub fn herdr_core_pane_address(native: Option<&str>) -> Option<String> {
    native
        .filter(|id| !id.is_empty() && !id.contains([':', '/']))
        .map(str::to_owned)
}

fn native_id(extra: &serde_json::Map<String, serde_json::Value>) -> Option<&str> {
    extra.get("native_id").and_then(|v| v.as_str())
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentInfo {
    pub kind: String,
    pub name: Option<String>,
    pub identified_by: IdentifiedBy,
}

/// Terminal status words; `Unknown` also for the word `unknown` itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum TerminalState {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
    Unknown(String),
}

/// Why a terminal is blocked.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BlockReason {
    Permission,
    Question,
    Auth,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalStatus {
    pub state: TerminalState,
    pub reason: Option<BlockReason>,
    pub source: StatusSource,
    pub observed_at: String,
}

/// A pane that shows a terminal.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalPlacement {
    pub pane_id: String,
    pub tab_id: String,
    pub workspace_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Terminal {
    pub id: String,
    pub runtime_id: String,
    /// Display label: the title, else the name the backend gives the
    /// terminal, else the agent's name or kind, else the last component of
    /// the working directory, else empty.
    pub label: String,
    /// Which of those `label` is. Control: a row cuts a title or folder
    /// label in the middle (its end tells rows apart), others at the end.
    pub label_source: TerminalLabelSource,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub lifecycle: Lifecycle,
    pub agent: Option<AgentInfo>,
    pub status: Option<TerminalStatus>,
    /// Panes that show it; empty: not placed.
    pub placement: Vec<TerminalPlacement>,
    /// Who started it (may be on another machine).
    pub parent_terminal_id: Option<String>,
    pub capabilities: Vec<String>,
    /// A process other than the terminal's own (the shell) is in the
    /// foreground; `None`: the backend cannot tell (Herdr) or not known.
    pub busy: Option<bool>,
    /// Which conversation the terminal's agent process is bound to.
    pub chat_binding: crate::agent::ChatBindingRecord,
    /// An agent being started in the terminal's shell, from the accepted
    /// `agent.launch` until its session is bound; `None` otherwise.
    pub launch: Option<TerminalLaunch>,
    /// The terminal's own mute, what a pane's Mute Pane sets (it follows
    /// the terminal from pane to pane): the pane menu's Mute Pane / Unmute
    /// Pane. Not whether its alerts are muted: see `alerts_muted`.
    pub muted: bool,
    /// Its status alerts are muted: its own `muted`, or a pane showing it
    /// is in a muted tab (`CatalogState::alerts_muted`). Left out of Needs
    /// You, counts, badges and marks summed over several panes; the pane's
    /// own surfaces draw the muted glyph.
    pub alerts_muted: bool,
    pub revision: String,
}

/// `Terminal.launch` (docs/03-agents/03.03 §2.2, protocol/agent-launch.md).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalLaunch {
    /// `launch.answer` and `launch.send` name it.
    pub id: String,
    /// The launcher's `agent` (`Runtime.launchers`).
    pub agent: String,
    /// `starting`, `asking`, `ready` or `needs_terminal`.
    pub state: String,
    /// `asking`: the request (03.03 §6) as JSON, the shape request cards read.
    pub ask_json: Option<String>,
    /// `needs_terminal`: why (`signed_out`, `first_run_setup`,
    /// `screen_unknown`, `launch_timeout`, `command_not_found`,
    /// `agent_exited`).
    pub reason: Option<String>,
    /// `needs_terminal`: the screen's most prominent line.
    pub detail: Option<String>,
    /// `needs_terminal`: a waiting message may be sent anyway (`launch.send`
    /// with `force`; `screen_unknown`, `launch_timeout`).
    pub overridable: bool,
    /// `needs_terminal`, `screen_unknown`: what the screen looked like and
    /// the agent's version.
    pub diagnosis: Option<crate::agent::ScreenDiagnosisRecord>,
    /// No agent runs any more (`command_not_found`, `agent_exited`): only a
    /// new `agent.launch` replaces it.
    pub is_final: bool,
    /// The whole launch as JSON (the protocol's shape), for the chat page.
    pub json: String,
}

impl From<&yahui_protocol::agent::TerminalLaunch> for TerminalLaunch {
    fn from(l: &yahui_protocol::agent::TerminalLaunch) -> Self {
        use yahui_protocol::agent::LaunchState as S;
        let (ask_json, reason, detail, overridable, diagnosis) = match &l.state {
            S::Asking { ask } => (serde_json::to_string(ask).ok(), None, None, false, None),
            S::NeedsTerminal { reason, detail, overridable, diagnosis } => {
                (None, Some(reason.word()), detail.clone(), *overridable, diagnosis.as_ref().map(Into::into))
            }
            S::Starting | S::Ready => (None, None, None, false, None),
        };
        TerminalLaunch {
            id: l.id.to_string(),
            agent: l.agent.clone(),
            state: l.state.word().to_owned(),
            ask_json,
            reason,
            detail,
            overridable,
            diagnosis,
            is_final: l.state.is_final(),
            json: serde_json::to_string(l).unwrap_or_default(),
        }
    }
}

/// A machine's catalog as kept by the client.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Catalog {
    pub machine_id: String,
    pub revision: String,
    /// Home directory of the user the machine's source runs as (expand `~`
    /// with it); `None` from an older source that does not report it.
    pub home: Option<String>,
    /// A resync is pending; the state may be behind.
    pub stale: bool,
    /// The hub the state came through.
    pub hub: u32,
    pub runtimes: Vec<Runtime>,
    /// By runtime, then `order`.
    pub workspaces: Vec<Workspace>,
    /// By workspace, then `order`.
    pub tabs: Vec<Tab>,
    pub panes: Vec<Pane>,
    pub terminals: Vec<Terminal>,
}

/// Where a terminal's `label` comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalLabelSource {
    Title,
    Name,
    Agent,
    Folder,
    /// No label.
    Empty,
}

fn terminal_label(t: &pc::Terminal) -> (String, TerminalLabelSource) {
    use TerminalLabelSource as S;
    let nonempty = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    nonempty(&t.title)
        .map(|l| (l, S::Title))
        .or_else(|| nonempty(&t.name).map(|l| (l, S::Name)))
        .or_else(|| {
            t.agent
                .as_ref()
                .map(|a| (nonempty(&a.name).unwrap_or_else(|| a.kind.clone()), S::Agent))
        })
        .or_else(|| {
            t.cwd.as_deref().and_then(|c| {
                c.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .map(|l| (l.to_owned(), S::Folder))
            })
        })
        .unwrap_or((String::new(), S::Empty))
}

impl From<&yahui_client::CatalogView> for Catalog {
    fn from(v: &yahui_client::CatalogView) -> Self {
        Catalog::of(&v.state, v.hub, v.stale)
    }
}

impl Catalog {
    /// The record of a kept catalog (`hub`: the hub it came through;
    /// `stale`: a resync is pending).
    pub fn of(s: &pc::CatalogState, hub: usize, stale: bool) -> Self {
        let runtime_of_ws = |w: &str| {
            s.workspace(w)
                .map(|w| w.runtime_id.to_string())
                .unwrap_or_default()
        };
        let mut workspaces: Vec<&pc::Workspace> = s.workspaces().collect();
        workspaces
            .sort_by(|a, b| (&a.runtime_id, a.order, &a.id).cmp(&(&b.runtime_id, b.order, &b.id)));
        let mut tabs: Vec<&pc::Tab> = s.tabs().collect();
        tabs.sort_by(|a, b| {
            (&a.workspace_id, a.order, &a.id).cmp(&(&b.workspace_id, b.order, &b.id))
        });
        Catalog {
            machine_id: s.machine_id().to_string(),
            revision: s.revision().to_string(),
            home: s.home().map(str::to_owned),
            stale,
            hub: hub as u32,
            runtimes: s
                .runtimes()
                .map(|r| Runtime {
                    id: r.id.to_string(),
                    backend: (&r.backend).into(),
                    session_name: r.session_name.clone(),
                    epoch: r.epoch.clone(),
                    freshness: (&r.freshness).into(),
                    observed_at: r.observed_at.clone(),
                    capabilities: r.capabilities.clone(),
                    revision: r.revision.to_string(),
                    launchers: r
                        .launchers
                        .iter()
                        .map(|l| Launcher {
                            agent: l.agent.clone(),
                            name: l.name.clone(),
                            yolo_args: l.yolo_args.clone(),
                        })
                        .collect(),
                    ratio_range: r
                        .ratio_range
                        .as_ref()
                        .map(|k| RatioRange { min: k.min, max: k.max }),
                    backend_version: r.backend_version.clone(),
                })
                .collect(),
            workspaces: workspaces
                .iter()
                .map(|w| Workspace {
                    id: w.id.to_string(),
                    runtime_id: w.runtime_id.to_string(),
                    label: w.label.clone(),
                    order: w.order,
                    tab_ids: tabs
                        .iter()
                        .filter(|t| t.workspace_id == w.id)
                        .map(|t| t.id.to_string())
                        .collect(),
                    active_tab_id: w.active_tab_id.as_ref().map(|t| t.to_string()),
                    worktree: w.worktree.as_ref().map(|x| WorktreeInfo {
                        repo_key: x.repo_key.clone(),
                        repo_name: x.repo_name.clone(),
                        checkout_path: x.checkout_path.clone(),
                        is_linked_worktree: x.is_linked_worktree,
                    }),
                    branch: w.branch.clone(),
                    worktree_group: w.worktree_group.as_ref().map(|g| WorktreeGroup {
                        parent_workspace_id: g.parent_workspace_id.to_string(),
                        member_workspace_ids: g
                            .member_workspace_ids
                            .iter()
                            .map(|m| m.to_string())
                            .collect(),
                        close_closes_group: g.close_closes_group,
                    }),
                    remote_url: w.remote_url.clone(),
                    revision: w.revision.to_string(),
                    herdr_address: herdr_workspace_address(native_id(&w.extra)),
                    shown_at: w.shown_at.clone(),
                })
                .collect(),
            tabs: tabs
                .iter()
                .map(|t| Tab {
                    id: t.id.to_string(),
                    workspace_id: t.workspace_id.to_string(),
                    runtime_id: runtime_of_ws(t.workspace_id.as_str()),
                    label: t.label.clone(),
                    order: t.order,
                    pane_ids: t.pane_ids.iter().map(|p| p.to_string()).collect(),
                    layout: t.layout.as_ref().map(LayoutNode::from),
                    zoomed_pane_id: t.zoomed_pane_id.as_ref().map(|p| p.to_string()),
                    muted: t.muted,
                    revision: t.revision.to_string(),
                    herdr_address: herdr_tab_address(
                        workspaces
                            .iter()
                            .find(|w| w.id == t.workspace_id)
                            .and_then(|w| native_id(&w.extra)),
                        native_id(&t.extra),
                    ),
                })
                .collect(),
            panes: s
                .panes()
                .map(|p| Pane {
                    id: p.id.to_string(),
                    runtime_id: p.runtime_id.to_string(),
                    workspace_id: p.workspace_id.to_string(),
                    tab_id: p.tab_id.to_string(),
                    title: p.title.clone(),
                    content: match &p.content {
                        pc::PaneContent::Terminal { terminal_id } => PaneContent::Terminal {
                            terminal_id: terminal_id.to_string(),
                        },
                        pc::PaneContent::Other { r#type } => PaneContent::Other {
                            content_type: r#type.clone(),
                        },
                        pc::PaneContent::Unknown(v) => PaneContent::Unknown {
                            json: v.to_string(),
                        },
                    },
                    revision: p.revision.to_string(),
                    herdr_address: match s.runtime(p.runtime_id.as_str()).map(|r| &r.backend) {
                        Some(pc::Backend::HerdrCore) => herdr_core_pane_address(native_id(&p.extra)),
                        _ => herdr_pane_address(
                            workspaces
                                .iter()
                                .find(|w| w.id == p.workspace_id)
                                .and_then(|w| native_id(&w.extra)),
                            tabs.iter()
                                .find(|t| t.id == p.tab_id)
                                .and_then(|t| native_id(&t.extra)),
                            native_id(&p.extra),
                        ),
                    },
                })
                .collect(),
            terminals: s
                .terminals()
                .map(|t| {
                    let (label, label_source) = terminal_label(t);
                    Terminal {
                        id: t.id.to_string(),
                        runtime_id: t.runtime_id.to_string(),
                        label,
                        label_source,
                        title: t.title.clone(),
                        cwd: t.cwd.clone(),
                        lifecycle: (&t.lifecycle).into(),
                        agent: t.agent.as_ref().map(|a| AgentInfo {
                            kind: a.kind.clone(),
                            name: a.name.clone(),
                            identified_by: (&a.identified_by).into(),
                        }),
                        status: t.status.as_ref().map(|st| TerminalStatus {
                            state: match st.state.as_str() {
                                "idle" => TerminalState::Idle,
                                "working" => TerminalState::Working,
                                "blocked" => TerminalState::Blocked,
                                "done" => TerminalState::Done,
                                "error" => TerminalState::Error,
                                other => TerminalState::Unknown(other.to_owned()),
                            },
                            reason: st.reason.as_deref().map(|r| match r {
                                "permission" => BlockReason::Permission,
                                "question" => BlockReason::Question,
                                "auth" => BlockReason::Auth,
                                other => BlockReason::Unknown(other.to_owned()),
                            }),
                            source: (&st.source).into(),
                            observed_at: st.observed_at.clone(),
                        }),
                        placement: s
                            .panes_of_terminal(t.id.as_str())
                            .into_iter()
                            .map(|p| TerminalPlacement {
                                pane_id: p.id.to_string(),
                                tab_id: p.tab_id.to_string(),
                                workspace_id: p.workspace_id.to_string(),
                            })
                            .collect(),
                        parent_terminal_id: t.parent_terminal_id.as_ref().map(|p| p.to_string()),
                        capabilities: t.capabilities.clone(),
                        busy: t.busy,
                        chat_binding: (&t.chat_binding).into(),
                        launch: t.launch.as_ref().map(TerminalLaunch::from),
                        muted: t.muted,
                        alerts_muted: s.alerts_muted(t.id.as_str()),
                        revision: t.revision.to_string(),
                    }
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Commands

/// Which runtime a submitted command goes to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RuntimeSelection {
    /// The runtime owning the entities the input names (`workspace_id`,
    /// `tab_id`, `pane_id`, `terminal_id`, …), else the only runtime that
    /// supports the kind; ambiguous → `InvalidInput`.
    Automatic,
    /// A runtime id, `<backend>/<session>`, or a session name or backend
    /// kind only one runtime has.
    Spec(String),
}

/// How a submission ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum SubmitStatus {
    /// The source carried the command out (record state `submitted`).
    Accepted,
    /// Refused before a record existed, the record `failed`, or the
    /// submission never reached the source (`not_delivered`: safe to submit
    /// again, with a new command id). See `error_code`.
    Rejected,
    /// Not known whether it was carried out (record `outcome_unknown`, or no
    /// final record in time, code `timeout`). Never resubmitted by the
    /// library; query it with `command_get`.
    OutcomeUnknown,
}

open_vocabulary! {
    /// Lifecycle state of a command record.
    CommandState from yahui_protocol::command::CommandState {
        Accepted, Dispatching, Submitted, Failed, OutcomeUnknown,
    }
}

/// A command journal record.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CommandRecord {
    pub id: String,
    pub kind: String,
    pub state: CommandState,
    pub created_at: String,
    pub updated_at: String,
    /// The command's result (JSON), e.g. ids of created entities.
    pub result_json: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    /// The refusal's word (`error.details.reason`: `terminal_busy`,
    /// `launch_ended`, …), when the error carries one.
    pub error_reason: Option<String>,
    /// A refused message that may be sent anyway (`error.details.overridable`;
    /// `launch.send` with `force`, 03.03 §9).
    pub error_overridable: bool,
    /// A refusal for a screen not recognised (`error.details.diagnosis`).
    pub error_diagnosis: Option<crate::agent::ScreenDiagnosisRecord>,
    /// Where a composed `pane.move` that stopped part-way left the pane
    /// (`error.details.placed`: `right`, `down`, `own_tab`, `new_tab`).
    pub error_placed: Option<String>,
    /// Which name a `worktree.create` `name_taken` is about
    /// (`error.details.conflict`: `branch`, `path`).
    pub error_conflict: Option<String>,
    /// The runtime the command was addressed to.
    pub runtime_id: Option<String>,
    /// The objects the command acts on (what to mark pending), from its
    /// input: the object of its kind (`tab.create`, `worktree.*`: the
    /// workspace; `pane.swap`: the first pane; `terminal.create`: the
    /// placement's workspace and tab).
    pub workspace_id: Option<String>,
    pub tab_id: Option<String>,
    pub pane_id: Option<String>,
    pub terminal_id: Option<String>,
}

impl From<&yahui_protocol::command::Command> for CommandRecord {
    fn from(c: &yahui_protocol::command::Command) -> Self {
        CommandRecord {
            id: c.id.to_string(),
            kind: c.kind.clone(),
            state: (&c.state).into(),
            created_at: c.created_at.clone(),
            updated_at: c.updated_at.clone(),
            result_json: c.result.as_ref().map(|v| v.to_string()),
            error_code: c.error.as_ref().map(|e| e.code.as_str().to_owned()),
            error_message: c.error.as_ref().map(|e| e.message.clone()),
            error_reason: c.error.as_ref().and_then(refusal_reason),
            error_overridable: c.error.as_ref().is_some_and(refusal_overridable),
            error_diagnosis: c.error.as_ref().and_then(refusal_diagnosis),
            error_placed: c.error.as_ref().and_then(error_placed),
            error_conflict: c.error.as_ref().and_then(error_conflict),
            runtime_id: c.target.runtime_id.as_ref().map(|x| x.to_string()),
            workspace_id: c.target.workspace_id.as_ref().map(|x| x.to_string()),
            tab_id: c.target.tab_id.as_ref().map(|x| x.to_string()),
            pane_id: c.target.pane_id.as_ref().map(|x| x.to_string()),
            terminal_id: c.target.terminal_id.as_ref().map(|x| x.to_string()),
        }
    }
}

/// The word of a refusal (`error.details.reason`), if the error has one.
pub(crate) fn refusal_reason(e: &yahui_protocol::error::ApiError) -> Option<String> {
    e.details
        .as_ref()?
        .get(yahui_protocol::agent::REFUSAL_REASON)?
        .as_str()
        .map(str::to_owned)
}

/// Whether a refusal may be overridden (`error.details.overridable`).
pub(crate) fn refusal_overridable(e: &yahui_protocol::error::ApiError) -> bool {
    e.details
        .as_ref()
        .and_then(|d| d.get(yahui_protocol::agent::REFUSAL_OVERRIDABLE))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// A refusal's diagnosis of a screen not recognised (`error.details.diagnosis`).
pub(crate) fn refusal_diagnosis(e: &yahui_protocol::error::ApiError) -> Option<crate::agent::ScreenDiagnosisRecord> {
    let v = e.details.as_ref()?.get(yahui_protocol::agent::REFUSAL_DIAGNOSIS)?;
    serde_json::from_value::<yahui_protocol::agent::ScreenDiagnosis>(v.clone()).ok().as_ref().map(Into::into)
}

/// Where a composed `pane.move` that stopped part-way left the pane
/// (`error.details.placed`), if the error says.
pub(crate) fn error_placed(e: &yahui_protocol::error::ApiError) -> Option<String> {
    e.details.as_ref()?.get("placed")?.as_str().map(str::to_owned)
}

/// Which name a `worktree.create` `name_taken` is about
/// (`error.details.conflict`), if the error says.
pub(crate) fn error_conflict(e: &yahui_protocol::error::ApiError) -> Option<String> {
    e.details.as_ref()?.get("conflict")?.as_str().map(str::to_owned)
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SubmitResult {
    pub command_id: String,
    pub status: SubmitStatus,
    /// The runtime the command was addressed to.
    pub runtime_id: String,
    /// The last record seen, if any.
    pub command: Option<CommandRecord>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    /// The refusal's word (`error.details.reason`), when the error carries
    /// one: what the GUI says for launch and agent refusals.
    pub error_reason: Option<String>,
    /// The refusal may be overridden (`error.details.overridable`): a
    /// `launch.send` may be sent again with `force` (03.03 §9).
    pub error_overridable: bool,
    /// The refusal's diagnosis of a screen not recognised.
    pub error_diagnosis: Option<crate::agent::ScreenDiagnosisRecord>,
    /// Where a composed `pane.move` that stopped part-way left the pane
    /// (`error.details.placed`: `right`, `down`, `own_tab`, `new_tab`).
    pub error_placed: Option<String>,
    /// Which name a `worktree.create` `name_taken` is about
    /// (`error.details.conflict`: `branch`, `path`).
    pub error_conflict: Option<String>,
    /// The submission returned before the record was final (status
    /// `OutcomeUnknown`, code `timeout`): the library keeps following the
    /// command and ends it with exactly one `ClientEvent::CommandResolved`
    /// (final record) or `ClientEvent::CommandUnconfirmed` (gave up).
    pub tracked: bool,
}

impl SubmitResult {
    /// How a submission ended: `command`, the last record seen; `err`, a
    /// code and message of the library's own (else the record's); `api`,
    /// the RPC error of a refusal, whose details go before the record's.
    pub(crate) fn new(
        command_id: String,
        runtime_id: String,
        status: SubmitStatus,
        command: Option<CommandRecord>,
        err: Option<(String, String)>,
        api: Option<yahui_protocol::error::ApiError>,
    ) -> Self {
        // Only a timeout is followed by the library
        // (`Client::submit_params` → `follow_command`),
        // which ends it with exactly one
        // `CommandResolved` or `CommandUnconfirmed`.
        let tracked = err.as_ref().is_some_and(|(c, _)| c == "timeout");
        let (error_code, error_message) = match err {
            Some((c, m)) => (Some(c), Some(m)),
            None => (
                command.as_ref().and_then(|c| c.error_code.clone()),
                command.as_ref().and_then(|c| c.error_message.clone()),
            ),
        };
        // The refusal's details: the RPC error's, else the record's.
        let (error_reason, error_overridable, error_diagnosis, error_placed, error_conflict) = match &api {
            Some(a) => (
                refusal_reason(a),
                refusal_overridable(a),
                refusal_diagnosis(a),
                error_placed(a),
                error_conflict(a),
            ),
            None => match &command {
                Some(c) => (
                    c.error_reason.clone(),
                    c.error_overridable,
                    c.error_diagnosis.clone(),
                    c.error_placed.clone(),
                    c.error_conflict.clone(),
                ),
                None => (None, false, None, None, None),
            },
        };
        SubmitResult {
            command_id,
            status,
            runtime_id,
            command,
            error_code,
            error_message,
            error_reason,
            error_overridable,
            error_diagnosis,
            error_placed,
            error_conflict,
            tracked,
        }
    }
}

/// One checkout of a workspace's repository (`worktree.list`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Worktree {
    pub path: String,
    /// `None` for a detached checkout.
    pub branch: Option<String>,
    /// The workspace already open on this checkout, if any.
    pub workspace_id: Option<String>,
    /// The repository's main checkout.
    pub is_main: bool,
    /// A linked worktree (exactly one of `is_main` / `is_linked`).
    pub is_linked: bool,
    pub detached: bool,
    /// The bare repository entry: cannot be opened.
    pub bare: bool,
    /// Git marks it prunable (its folder is gone): cannot be opened.
    pub prunable: bool,
    /// Uncommitted changes or untracked files; `None`: unknown.
    pub dirty: Option<bool>,
    /// Entries `git status --porcelain` lists; `None`: unknown.
    pub changes: Option<u32>,
    /// HEAD's committer date (RFC 3339 UTC); `None`: unknown.
    pub last_commit_at: Option<String>,
}

impl From<yahui_protocol::command::WorktreeEntry> for Worktree {
    fn from(w: yahui_protocol::command::WorktreeEntry) -> Self {
        Worktree {
            path: w.path,
            branch: w.branch,
            workspace_id: w.workspace_id.map(|w| w.to_string()),
            is_main: w.is_main,
            is_linked: w.is_linked,
            detached: w.detached,
            bare: w.bare,
            prunable: w.prunable,
            dirty: w.dirty,
            changes: w.changes,
            last_commit_at: w.last_commit_at,
        }
    }
}

// ---------------------------------------------------------------------------
// Terminal views

/// What a view shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ViewTarget {
    Tab { tab_id: String },
    Terminal { terminal_id: String },
}

open_vocabulary! {
    /// `Rendered`: replaceable full frames, semantic input (`key`, `text`,
    /// `paste`, `mouse`). `Stream`: one full frame per terminal, then ordered
    /// appended bytes; the emulator encodes input and sends `bytes` /
    /// `automatic`.
    ViewMode from pt::ViewMode { Rendered, Stream }
}

open_vocabulary! {
    /// `Full`: a complete repaint that replaces the terminal's screen.
    /// `Append`: bytes that follow the previous output of the terminal.
    OutputKind from pt::OutputKind { Full, Append }
}

/// One terminal of a view and its content size, when known.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ViewMember {
    pub terminal_id: String,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

impl From<&pt::ViewTerminal> for ViewMember {
    fn from(t: &pt::ViewTerminal) -> Self {
        ViewMember {
            terminal_id: t.terminal_id.to_string(),
            cols: t.cols,
            rows: t.rows,
        }
    }
}

/// A view's identity and current state (members as of the events taken).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ViewInfo {
    pub view_id: String,
    pub machine_id: String,
    /// The hub the view goes through now.
    pub hub: u32,
    /// How often the library reopened the view by itself (diagnostics).
    pub recoveries: u64,
    pub mode: ViewMode,
    pub tab_id: Option<String>,
    pub members: Vec<ViewMember>,
    /// Set once the `closed` event was taken.
    pub closed: Option<ViewClosed>,
    /// The view takes `enqueue_visibility`: hidden, it stays connected and
    /// keeps its output coming without acting on the terminal. False (older
    /// hub or source, or a backend without it): close views you hide.
    pub visibility: bool,
    /// The view answers `read_selection` (the text between two cells as the
    /// terminal holds it, wrapped lines joined). False: copy the drawn text.
    pub read_selection: bool,
    /// The view sizes each terminal by the size given for it
    /// (`terminals` of `enqueue_resize` and `open_view`). False: one size
    /// for the whole view; send no terminal sizes.
    pub terminal_sizes: bool,
}

/// One terminal's own size: its content area in cells as the client draws
/// it (2..=500 × 2..=300).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSize {
    pub terminal_id: String,
    pub cols: u16,
    pub rows: u16,
}

impl From<TerminalSize> for pt::TerminalSize {
    fn from(t: TerminalSize) -> Self {
        pt::TerminalSize {
            terminal_id: t.terminal_id.into(),
            cols: t.cols,
            rows: t.rows,
        }
    }
}

/// `TerminalSize`s for the protocol.
pub(crate) fn terminal_sizes(t: Vec<TerminalSize>) -> Vec<pt::TerminalSize> {
    t.into_iter().map(Into::into).collect()
}

/// One cell for `TerminalView::read_selection`: `row` counts the terminal's
/// screen buffer from its oldest kept row (row `y` of a frame is
/// `top_row + y` of that frame's `Output`); `col` from the left edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCell {
    pub row: u64,
    pub col: u16,
}

impl From<TerminalCell> for pt::CellPoint {
    fn from(c: TerminalCell) -> Self {
        pt::CellPoint {
            row: c.row,
            col: c.col,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ViewClosed {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    pub visible: bool,
}

/// Why an enqueued input failed (`ViewEvent::InputFailed`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum InputFailure {
    /// Not sent (see `NotReadyReason`).
    NotReady {
        reason: crate::error::NotReadyReason,
    },
    /// Sent; it may or may not have been applied. Never resent.
    OutcomeUnknown,
    /// Refused by the hub or source (business code, open vocabulary).
    Refused {
        code: String,
        retry: Option<String>,
    },
    /// Does not fit the view's mode, or malformed.
    InvalidInput,
    /// The view ended.
    ViewClosed {
        code: String,
    },
    Other,
}

impl From<yahui_client::ViewError> for InputFailure {
    fn from(e: yahui_client::ViewError) -> Self {
        use yahui_client::ViewError as V;
        match e {
            V::NotReady { reason, .. } => InputFailure::NotReady {
                reason: reason.into(),
            },
            V::OutcomeUnknown(_) => InputFailure::OutcomeUnknown,
            V::Refused(c) => {
                let (code, _, retry) = crate::error::call_error_parts(&c);
                InputFailure::Refused { code, retry }
            }
            V::Invalid(_) => InputFailure::InvalidInput,
            V::Closed { code, .. } => InputFailure::ViewClosed { code },
            _ => InputFailure::Other,
        }
    }
}

/// One event of a view, in order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ViewEvent {
    /// Terminal output for the emulator (`data` as received, never encoded).
    Output {
        terminal_id: String,
        kind: OutputKind,
        cols: Option<u16>,
        rows: Option<u16>,
        cursor: Option<Cursor>,
        data: Vec<u8>,
        /// Rendered views: the screen-buffer row of the frame's first row
        /// (for `TerminalView::read_selection`); `None` on other frames.
        top_row: Option<u64>,
        /// Rendered views: the terminal's content revision this frame shows
        /// (sent back with `read_selection`); `None` on other frames.
        content_revision: Option<u64>,
    },
    /// The complete membership (on every change).
    Members {
        tab_id: Option<String>,
        members: Vec<ViewMember>,
    },
    /// Mouse reporting modes of a terminal (rendered views).
    InputMode {
        terminal_id: Option<String>,
        mouse: Option<bool>,
        report_all: Option<bool>,
        sgr_pixels: Option<bool>,
    },
    /// Every terminal baseline was cleared (new source epoch, or `reopened`:
    /// the library reopened the view by itself): wait for a `Full` output
    /// before showing or sending to a terminal. Members follow.
    Reset {
        source_epoch: String,
        reopened: bool,
    },
    /// An input queued with an `enqueue_…` method (`item`, the id that call
    /// returned) was not applied, or its outcome is unknown.
    InputFailed {
        item: u64,
        failure: InputFailure,
        message: String,
    },
    /// The native connection behind the view went down or came back.
    Connection {
        connected: bool,
        code: Option<String>,
    },
    /// The program set the clipboard.
    Clipboard {
        terminal_id: Option<String>,
        text: String,
    },
    /// An optional effect (bell, notification, title, …).
    Notice {
        kind: String,
        terminal_id: Option<String>,
        title: Option<String>,
        message: Option<String>,
        body: Option<String>,
        level: Option<String>,
        count: Option<u32>,
    },
    /// The view ended; nothing follows.
    Closed { code: String, message: String },
    /// An event type this version does not know (JSON, for diagnostics).
    Unknown { json: String },
}

impl From<yahui_client::ViewEvent> for ViewEvent {
    fn from(e: yahui_client::ViewEvent) -> Self {
        use yahui_client::ViewEvent as E;
        let id = |t: Option<yahui_protocol::TerminalId>| t.map(|t| t.0);
        match e {
            E::Output(o) => ViewEvent::Output {
                terminal_id: o.terminal_id.0,
                kind: (&o.kind).into(),
                cols: o.cols,
                rows: o.rows,
                cursor: o.cursor.map(|c| Cursor {
                    x: c.x,
                    y: c.y,
                    visible: c.visible,
                }),
                data: o.data.0,
                top_row: o.top_row,
                content_revision: o.content_revision,
            },
            E::Members { tab_id, terminals } => ViewEvent::Members {
                tab_id: tab_id.map(|t| t.0),
                members: terminals.iter().map(ViewMember::from).collect(),
            },
            E::InputMode(m) => ViewEvent::InputMode {
                terminal_id: id(m.terminal_id),
                mouse: m.mouse,
                report_all: m.report_all,
                sgr_pixels: m.sgr_pixels,
            },
            E::Clipboard(c) => ViewEvent::Clipboard {
                terminal_id: id(c.terminal_id),
                text: c.text,
            },
            E::Optional(o) => ViewEvent::Notice {
                kind: o.kind,
                terminal_id: id(o.terminal_id),
                title: o.title,
                message: o.message,
                body: o.body,
                level: o.level,
                count: o.count,
            },
            E::Reset {
                source_epoch,
                reopened,
            } => ViewEvent::Reset {
                source_epoch,
                reopened,
            },
            E::InputFailed { item, error } => {
                let message = error.to_string();
                ViewEvent::InputFailed {
                    item,
                    failure: InputFailure::from(error),
                    message,
                }
            }
            E::State { connected, code } => ViewEvent::Connection { connected, code },
            E::Closed { code, message } => ViewEvent::Closed { code, message },
            E::Unknown(v) => ViewEvent::Unknown {
                json: v.to_string(),
            },
        }
    }
}

// Input

/// Key phase; a repeat is `Press` with `repeat: true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum KeyPhase {
    Press,
    Release,
}

/// A semantic key event (rendered views). Field meanings follow the
/// protocol's `key` event (Herdr key names; modifier bits as crossterm:
/// shift 1, control 2, alt 4, super 8, hyper 16, meta 32).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyInput {
    /// Named key (`Enter`, `Esc`, `F5`, …) or a single character.
    pub key: String,
    #[uniffi(default = 0)]
    pub modifiers: u8,
    #[uniffi(default)]
    pub phase: Option<KeyPhase>,
    #[uniffi(default = false)]
    pub repeat: bool,
    #[uniffi(default)]
    pub repeat_count: Option<u16>,
    #[uniffi(default)]
    pub shifted_codepoint: Option<u32>,
    #[uniffi(default)]
    pub generated_text: Option<String>,
    #[uniffi(default = false)]
    pub tracks_release: bool,
    #[uniffi(default)]
    pub physical_key_id: Option<u32>,
}

impl From<KeyInput> for pt::KeyEvent {
    fn from(k: KeyInput) -> Self {
        pt::KeyEvent {
            key: k.key,
            modifiers: k.modifiers,
            phase: k.phase.map(|p| match p {
                KeyPhase::Press => pt::KeyPhase::Press,
                KeyPhase::Release => pt::KeyPhase::Release,
            }),
            repeat: k.repeat,
            repeat_count: k.repeat_count,
            shifted_codepoint: k.shifted_codepoint,
            generated_text: k.generated_text,
            tracks_release: k.tracks_release,
            physical_key_id: k.physical_key_id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MouseAction {
    Down,
    Up,
    Drag,
    Move,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

/// A cell mouse event relative to the terminal's content (rendered views).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MouseInput {
    pub action: MouseAction,
    /// 0..=2 for down/up/drag.
    #[uniffi(default)]
    pub button: Option<u8>,
    pub column: u16,
    pub row: u16,
    #[uniffi(default = 0)]
    pub modifiers: u8,
    /// Wheel line count; `None` means 1.
    #[uniffi(default)]
    pub lines: Option<u16>,
}

impl From<MouseInput> for pt::MouseEvent {
    fn from(m: MouseInput) -> Self {
        use MouseAction as A;
        pt::MouseEvent {
            action: match m.action {
                A::Down => pt::MouseAction::Down,
                A::Up => pt::MouseAction::Up,
                A::Drag => pt::MouseAction::Drag,
                A::Move => pt::MouseAction::Move,
                A::WheelUp => pt::MouseAction::WheelUp,
                A::WheelDown => pt::MouseAction::WheelDown,
                A::WheelLeft => pt::MouseAction::WheelLeft,
                A::WheelRight => pt::MouseAction::WheelRight,
            },
            button: m.button,
            column: m.column,
            row: m.row,
            modifiers: m.modifiers,
            lines: m.lines,
        }
    }
}

/// One element of a semantic batch (rendered views).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SemanticInput {
    Key(KeyInput),
    /// Committed text (IME commits).
    Text(String),
    /// Encoded by the backend for the terminal's bracketed-paste mode.
    Paste(String),
    Mouse(MouseInput),
}

impl From<SemanticInput> for pt::InputEvent {
    fn from(e: SemanticInput) -> Self {
        match e {
            SemanticInput::Key(k) => pt::InputEvent::Key(k.into()),
            SemanticInput::Text(text) => pt::InputEvent::Text { text },
            SemanticInput::Paste(text) => pt::InputEvent::Paste { text },
            SemanticInput::Mouse(m) => pt::InputEvent::Mouse(m.into()),
        }
    }
}

/// The client's theme (applies to the whole view).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Theme {
    /// `light` or `dark`.
    pub appearance: String,
    /// Colors as `#rrggbb`.
    pub foreground: String,
    pub background: String,
    #[uniffi(default)]
    pub palette: Vec<String>,
}

impl From<Theme> for pt::Theme {
    fn from(t: Theme) -> Self {
        pt::Theme {
            appearance: t.appearance,
            foreground: t.foreground,
            background: t.background,
            palette: t.palette,
        }
    }
}

// ---------------------------------------------------------------------------
// Client-wide events

/// A client-wide change; read the new state with `machines()` / `hubs()`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ClientEvent {
    HubConnected {
        hub: u32,
    },
    /// The connection to a hub ended or could not be made (`error`).
    HubDisconnected {
        hub: u32,
        error: Option<String>,
    },
    MachinesChanged,
    /// A hub announced new addresses: save `hub_invite(hub)` so the stored
    /// credential keeps a working list (DHCP, a new network).
    HubAddresses {
        hub: u32,
        addresses: Vec<String>,
    },
    /// A machine's own hub was added from a manager's directory: save
    /// `hub_invites()` (step 2).
    HubAdded {
        hub: u32,
    },
    /// A machine's own hub is no longer offered: save `hub_invites()`.
    HubRetired {
        hub: u32,
    },
    /// A machine's selected route moved (`hub: None`: unreachable). Its
    /// open views end with `route_changed`.
    RouteChanged {
        machine_id: String,
        hub: Option<u32>,
    },
    /// Initial discovery is over; routes are selected from now on.
    DiscoverySettled,
    /// This stream fell behind and lost `missed` events: re-read the state.
    Lagged {
        missed: u64,
    },
    /// A command whose `submit` returned `tracked: true` reached a final
    /// state (`submitted`, `failed`, `outcome_unknown`). Once per command.
    CommandResolved {
        machine_id: String,
        command: CommandRecord,
    },
    /// A command whose `submit` returned `tracked: true` ended without a
    /// final record: the library could not confirm it and stopped
    /// following it (instead of `CommandResolved`, once per command). Its
    /// machine's catalog is re-read; nothing was resubmitted. `reason`:
    /// `source_lost` (the machine no longer knows the command),
    /// `limit_passed` (the follow limit passed), `machine_removed`,
    /// `client_stopped`.
    CommandUnconfirmed {
        machine_id: String,
        command_id: String,
        reason: String,
    },
    /// A provider's newest rate-limit reading changed (or a removed
    /// machine's went): read `usage()`.
    UsageChanged,
    /// The kept Workspace Groups of store `machine_id` changed (a new
    /// snapshot, the store went offline, or it is gone): update the sidebar.
    GroupsChanged {
        machine_id: String,
    },
    /// Account usage changed (a machine's state, a machine offline or
    /// gone, the newest settings): read `account_usage()` (and `usage()`:
    /// kinds with an assignment leave it).
    AccountUsageChanged,
}

// ---------------------------------------------------------------------------
// Account usage

/// One rate-limit window of a provider (`info.rate_limits[]`, 03.03 §7.2).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RateLimitWindowRecord {
    /// The source's window name ("300m", "10080m", "five_hour", "seven_day").
    pub window: String,
    /// The quota group the window meters: a key, never shown. `None`: the
    /// account's one group.
    pub group: Option<String>,
    /// The group's name as the source gives it. Shown.
    pub group_name: Option<String>,
    pub used_percent: Option<f64>,
    /// RFC 3339.
    pub resets_at: Option<String>,
    /// The window's period in seconds: it ends at `resets_at` and began
    /// `period_s` before it. `None`: not known.
    pub period_s: Option<u64>,
    /// RFC 3339: when the record that gave it was written.
    pub observed_at: Option<String>,
}

impl From<&yahui_protocol::agent::RateLimitWindow> for RateLimitWindowRecord {
    fn from(w: &yahui_protocol::agent::RateLimitWindow) -> Self {
        RateLimitWindowRecord {
            window: w.window.clone(),
            group: w.group.clone(),
            group_name: w.group_name.clone(),
            used_percent: w.used_percent,
            resets_at: w.resets_at.clone(),
            period_s: w.period_s,
            observed_at: w.observed_at.clone(),
        }
    }
}

/// The newest rate-limit reading of a provider: an agent kind on one
/// machine, from any conversation this client watches. `usage()`; changes
/// come as `ClientEvent::UsageChanged`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProviderUsageRecord {
    pub machine_id: String,
    /// The conversations' agent kind ("codex", "claude", …).
    pub agent_kind: String,
    /// The reading's `info.account`: an opaque key, the same for one
    /// account on every machine (the app shows one meter per account).
    pub account: Option<String>,
    /// In the source's order.
    pub windows: Vec<RateLimitWindowRecord>,
    /// The latest `observed_at` of its windows.
    pub observed_at: Option<String>,
}

impl From<&yahui_client::ProviderUsage> for ProviderUsageRecord {
    fn from(u: &yahui_client::ProviderUsage) -> Self {
        ProviderUsageRecord {
            machine_id: u.machine.to_string(),
            agent_kind: u.agent.clone(),
            account: u.account.clone(),
            windows: u.windows.iter().map(Into::into).collect(),
            observed_at: u.observed_at.clone(),
        }
    }
}

/// What happened to a kept catalog (the last event, when coalesced).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CatalogChangeKind {
    /// A complete snapshot was installed (first watch, resync, route move).
    Reset,
    Patched,
    /// The watch ended or could not follow; a new snapshot will follow.
    Resync {
        reason: String,
    },
}

/// Machine `machine_id`'s kept catalog changed; read it with `catalog()`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CatalogChange {
    pub machine_id: String,
    /// The catalog's revision when this change was returned (`None`: no
    /// catalog yet).
    pub revision: Option<String>,
    pub stale: bool,
    pub kind: CatalogChangeKind,
}

#[cfg(test)]
mod herdr_address_tests {
    use super::*;
    use serde_json::json;

    /// The catalog's workspaces, tabs and panes carry their Herdr addresses
    /// after the machine (Copy Herdr Address of a workspace, a tab, a pane);
    /// a runtime without native IDs (herdr-core) gives none.
    #[test]
    fn catalog_workspaces_tabs_and_panes_carry_their_herdr_addresses() {
        let ws = |id: &str, native: Option<&str>| {
            let mut v =
                json!({"id": id, "runtime_id": "rt", "label": id, "order": 0, "revision": "1"});
            if let Some(n) = native {
                v["native_id"] = json!(n);
            }
            v
        };
        let tab = |id: &str, w: &str, pane: &str, native: Option<&str>| {
            let mut v = json!({"id": id, "workspace_id": w, "label": id, "order": 0, "pane_ids": [pane],
                "layout": {"kind": "pane", "pane_id": pane}, "revision": "1"});
            if let Some(n) = native {
                v["native_id"] = json!(n);
            }
            v
        };
        let pane = |id: &str, w: &str, t: &str, native: Option<&str>| {
            let mut v = json!({"id": id, "runtime_id": "rt", "workspace_id": w, "tab_id": t, "title": null,
                "content": {"kind": "other", "type": "file"}, "revision": "1"});
            if let Some(n) = native {
                v["native_id"] = json!(n);
            }
            v
        };
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [{"id": "rt", "machine_id": "machine-a", "backend": "herdr", "session_name": "default",
                "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x", "capabilities": []}],
            "workspaces": [ws("ws-a", Some("w1K")), ws("ws-b", None)],
            "tabs": [tab("tab-a", "ws-a", "pane-a", Some("w1K:t1")), tab("tab-b", "ws-b", "pane-b", None)],
            "panes": [pane("pane-a", "ws-a", "tab-a", Some("w1K:p2")), pane("pane-b", "ws-b", "tab-b", None)],
            "terminals": []});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let c = Catalog::of(&st, 0, false);
        let of = |id: &str| {
            (
                c.workspaces
                    .iter()
                    .find(|w| w.id == id)
                    .and_then(|w| w.herdr_address.clone()),
                c.tabs
                    .iter()
                    .find(|t| t.workspace_id == id)
                    .and_then(|t| t.herdr_address.clone()),
                c.panes
                    .iter()
                    .find(|p| p.workspace_id == id)
                    .and_then(|p| p.herdr_address.clone()),
            )
        };
        assert_eq!(
            of("ws-a"),
            (
                Some("w1K".into()),
                Some("w1K:t1".into()),
                Some("w1K:t1:p2".into())
            )
        );
        assert_eq!(of("ws-b"), (None, None, None));
    }

    /// A herdr-core pane's address after the machine is its terminal's ID
    /// alone (`t2w`), whatever the workspace and tab carry; a pane without
    /// one (a panel) has none, and a Herdr runtime keeps its three parts.
    #[test]
    fn a_herdr_core_pane_address_is_its_terminal_id() {
        let rt = |id: &str, backend: &str| {
            json!({"id": id, "machine_id": "machine-a", "backend": backend, "session_name": "default",
                "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x", "capabilities": []})
        };
        let pane = |id: &str, rt: &str, w: &str, t: &str, native: Option<&str>| {
            let mut v = json!({"id": id, "runtime_id": rt, "workspace_id": w, "tab_id": t, "title": null,
                "content": {"kind": "other", "type": "file"}, "revision": "1"});
            if let Some(n) = native {
                v["native_id"] = json!(n);
            }
            v
        };
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [rt("rt-h", "herdr"), rt("rt-c", "herdr-core")],
            "workspaces": [
                {"id": "ws-h", "runtime_id": "rt-h", "label": "h", "order": 0, "revision": "1", "native_id": "w1"},
                {"id": "ws-c", "runtime_id": "rt-c", "label": "c", "order": 0, "revision": "1", "native_id": "s1"}],
            "tabs": [
                {"id": "tab-h", "workspace_id": "ws-h", "label": "h", "order": 0, "pane_ids": ["pane-h"],
                    "layout": {"kind": "pane", "pane_id": "pane-h"}, "revision": "1", "native_id": "w1:t2"},
                {"id": "tab-c", "workspace_id": "ws-c", "label": "c", "order": 0, "pane_ids": ["pane-c", "pane-m"],
                    "layout": {"kind": "split", "axis": "horizontal", "ratio": 0.5,
                        "first": {"kind": "pane", "pane_id": "pane-c"}, "second": {"kind": "pane", "pane_id": "pane-m"}},
                    "revision": "1", "native_id": "tb1"}],
            "panes": [pane("pane-h", "rt-h", "ws-h", "tab-h", Some("w1:p3")),
                pane("pane-c", "rt-c", "ws-c", "tab-c", Some("t2w")),
                pane("pane-m", "rt-c", "ws-c", "tab-c", None)],
            "terminals": []});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let c = Catalog::of(&st, 0, false);
        let of = |id: &str| c.panes.iter().find(|p| p.id == id).and_then(|p| p.herdr_address.clone());
        assert_eq!(of("pane-c").as_deref(), Some("t2w"));
        assert_eq!(of("pane-m"), None, "no terminal, no address");
        assert_eq!(of("pane-h").as_deref(), Some("w1:t2:p3"));
        assert_eq!(herdr_core_pane_address(Some("")), None);
        assert_eq!(herdr_core_pane_address(Some("mac/t2")), None, "an address, not an ID");
    }

    #[test]
    fn workspace_and_tab_addresses() {
        assert_eq!(herdr_workspace_address(Some("w1")).as_deref(), Some("w1"));
        assert_eq!(herdr_workspace_address(Some("")), None);
        assert_eq!(herdr_workspace_address(None), None);
        assert_eq!(
            herdr_tab_address(Some("w1"), Some("w1:t2")).as_deref(),
            Some("w1:t2")
        );
        assert_eq!(
            herdr_tab_address(Some("w1"), Some("t9")).as_deref(),
            Some("w1:t9")
        );
        assert_eq!(herdr_tab_address(Some("w1"), None), None);
        assert_eq!(herdr_tab_address(None, Some("w1:t2")), None);
    }

    #[test]
    fn workspace_tab_pane_with_the_workspace_prefix_dropped() {
        let a = |w: Option<&str>, t: Option<&str>, p: Option<&str>| herdr_pane_address(w, t, p);
        assert_eq!(
            a(Some("w1"), Some("w1:t2"), Some("w1:p3")).as_deref(),
            Some("w1:t2:p3")
        );
        assert_eq!(
            a(Some("wA"), Some("wA:tZ"), Some("wA:p11")).as_deref(),
            Some("wA:tZ:p11")
        );
        // An ID without the prefix is kept whole; a missing one gives none (not Herdr, older source).
        assert_eq!(
            a(Some("w1"), Some("t9"), Some("w1:p1")).as_deref(),
            Some("w1:t9:p1")
        );
        assert_eq!(a(Some("w1"), None, Some("w1:p1")), None);
        assert_eq!(a(None, Some("w1:t1"), Some("w1:p1")), None);
        assert_eq!(a(Some(""), Some("w1:t1"), Some("w1:p1")), None);
    }
}

#[cfg(test)]
mod launch_tests {
    //! `Runtime.launchers` and `Terminal.launch` as Swift reads them
    //! (protocol/agent-launch.md; the protocol's own launch fixtures).
    use super::*;
    use serde_json::{json, Value};

    fn fixture(key: &str) -> Value {
        let all: Value = serde_json::from_str(include_str!(
            "../../yahui-protocol/tests/fixtures/agent/launch.json"
        ))
        .unwrap();
        all[key].clone()
    }

    fn catalog_with(terminal: &str) -> Catalog {
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [fixture("runtime")], "workspaces": [], "tabs": [], "panes": [],
            "terminals": [fixture(terminal)]});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        Catalog::of(&st, 0, false)
    }

    #[test]
    fn launchers_cross_with_their_yolo_arguments() {
        let c = catalog_with("terminal_starting");
        assert_eq!(
            c.runtimes[0].launchers,
            vec![
                Launcher {
                    agent: "claude".into(),
                    name: "Claude Code".into(),
                    yolo_args: vec!["--dangerously-skip-permissions".into()],
                },
                Launcher { agent: "pi".into(), name: "pi".into(), yolo_args: vec![] },
            ]
        );
    }

    #[test]
    fn every_launch_state_crosses_with_its_words_and_json() {
        let launch = |key: &str| catalog_with(key).terminals[0].launch.clone().unwrap();

        let s = launch("terminal_starting");
        assert_eq!((s.id.as_str(), s.agent.as_str(), s.state.as_str()), ("ln-1", "claude", "starting"));
        assert_eq!((s.ask_json.as_deref(), s.reason.as_deref(), s.is_final), (None, None, false));
        let j: Value = serde_json::from_str(&s.json).unwrap();
        assert_eq!(j, fixture("terminal_starting")["launch"]);

        let a = launch("terminal_asking");
        assert_eq!(a.state, "asking");
        let ask: Value = serde_json::from_str(a.ask_json.as_deref().unwrap()).unwrap();
        assert_eq!(ask, fixture("terminal_asking")["launch"]["ask"]);
        let j: Value = serde_json::from_str(&a.json).unwrap();
        assert_eq!(j, fixture("terminal_asking")["launch"]);

        assert_eq!(launch("terminal_ready").state, "ready");

        let n = launch("terminal_needs_terminal");
        assert_eq!(
            (n.state.as_str(), n.reason.as_deref(), n.detail.as_deref(), n.is_final),
            ("needs_terminal", Some("signed_out"), Some("Select login method:"), false)
        );
        let f = launch("terminal_not_found");
        assert_eq!((f.reason.as_deref(), f.is_final), (Some("command_not_found"), true));
        assert_eq!((n.overridable, n.diagnosis.is_none()), (false, true));
    }

    /// A launch on a screen Yahui does not recognise: whether a waiting
    /// message may be sent anyway, and what the screen looked like, cross
    /// for the app (03.03 §2.2, §9 "Send anyway").
    #[test]
    fn a_launch_on_an_unknown_screen_crosses_with_send_anyway_and_its_diagnosis() {
        let u = catalog_with("terminal_needs_terminal_unknown").terminals[0].launch.clone().unwrap();
        assert_eq!((u.reason.as_deref(), u.overridable), (Some("screen_unknown"), true));
        let d = u.diagnosis.unwrap();
        assert_eq!(d.agent_version.as_deref(), Some("0.174.0"));
        assert!(d.screen_shape.contains("prompt(›"), "{d:?}");
    }

    /// A refused message whose refusal may be overridden: the word, the
    /// mark and the diagnosis reach the app, from the record and from the
    /// RPC error alike.
    #[test]
    fn a_refusal_that_may_be_overridden_carries_its_mark_and_diagnosis() {
        let mut c: yahui_protocol::command::Command = serde_json::from_value(fixture("refused_launch")).unwrap();
        c.error.as_mut().unwrap().details = json!({"reason": "screen_unknown", "overridable": true,
            "diagnosis": {"screen_shape": "rule(─,full) / prompt(›,bold, faint text)", "agent_version": "0.174.0"}}).as_object().cloned();
        let r = CommandRecord::from(&c);
        assert_eq!((r.error_reason.as_deref(), r.error_overridable), (Some("screen_unknown"), true));
        assert_eq!(
            r.error_diagnosis,
            Some(crate::agent::ScreenDiagnosisRecord { screen_shape: "rule(─,full) / prompt(›,bold, faint text)".into(), agent_version: Some("0.174.0".into()) })
        );
        let e = c.error.as_ref().unwrap();
        assert!(refusal_overridable(e));
        assert_eq!(refusal_diagnosis(e), r.error_diagnosis);
        // Not overridable: neither mark nor diagnosis.
        let busy: yahui_protocol::command::Command = serde_json::from_value(fixture("refused_launch")).unwrap();
        let r = CommandRecord::from(&busy);
        assert_eq!((r.error_overridable, r.error_diagnosis), (false, None));
    }

    /// A ready launch's `settings` reach Swift in its JSON, the one shape both renderers read the launch from.
    #[test]
    fn a_ready_launchs_settings_cross_in_its_json() {
        let mut t = fixture("terminal_ready");
        let settings = json!([{"category": "model", "value": "provider/example-model"}, {"category": "effort", "value": "low"}]);
        t["launch"]["settings"] = settings.clone();
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [fixture("runtime")], "workspaces": [], "tabs": [], "panes": [], "terminals": [t]});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let l = Catalog::of(&st, 0, false).terminals[0].launch.clone().unwrap();
        assert_eq!(l.state, "ready");
        let j: Value = serde_json::from_str(&l.json).unwrap();
        assert_eq!(j["settings"], settings);
    }

    #[test]
    fn a_terminal_without_a_launch_has_none() {
        let mut t = fixture("terminal_starting");
        t.as_object_mut().unwrap().remove("launch");
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [fixture("runtime")], "workspaces": [], "tabs": [], "panes": [], "terminals": [t]});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        assert_eq!(Catalog::of(&st, 0, false).terminals[0].launch, None);
    }

    #[test]
    fn a_refused_launch_carries_its_word() {
        let c: yahui_protocol::command::Command = serde_json::from_value(fixture("refused_launch")).unwrap();
        let r = CommandRecord::from(&c);
        assert_eq!(r.error_code.as_deref(), Some("capability_unavailable"));
        assert_eq!(r.error_reason.as_deref(), Some("terminal_busy"));
        let mut plain = c.clone();
        plain.error.as_mut().unwrap().details = None;
        assert_eq!(CommandRecord::from(&plain).error_reason, None);
    }
}

#[cfg(test)]
mod placed_tests {
    //! `error.details.placed` of a composed `pane.move` that stopped part-way
    //! (protocol/workspace-management.md, "Moving and swapping panes").
    use super::*;
    use serde_json::{json, Value};

    /// A failed `pane.move` record whose error has these details.
    fn failed_move(details: Option<Value>) -> yahui_protocol::command::Command {
        let mut error = json!({"code": "layout_conflict",
            "message": "the pane was moved, but it is back in its tab, where Herdr placed it: refused",
            "retry": "after_resync"});
        if let Some(d) = details {
            error["details"] = d;
        }
        serde_json::from_value(json!({"id": "cmd-1", "kind": "pane.move", "state": "failed",
            "created_at": "2026-01-01T00:00:00Z", "dispatch_deadline": "2026-01-01T00:00:05Z",
            "updated_at": "2026-01-01T00:00:01Z", "target": {"runtime_id": "rt-herdr"},
            "result": null, "error": error}))
        .unwrap()
    }

    fn submitted(command: Option<CommandRecord>, api: Option<yahui_protocol::error::ApiError>) -> SubmitResult {
        SubmitResult::new("cmd-1".into(), "rt-herdr".into(), SubmitStatus::Rejected, command, None, api)
    }

    #[test]
    fn a_record_carries_where_a_stopped_move_left_the_pane() {
        let c = failed_move(Some(json!({"placed": "own_tab", "herdr_code": "pane_not_found"})));
        let r = CommandRecord::from(&c);
        assert_eq!((r.error_code.as_deref(), r.error_placed.as_deref()), (Some("layout_conflict"), Some("own_tab")));
        assert_eq!(submitted(Some(r), None).error_placed.as_deref(), Some("own_tab"));
    }

    #[test]
    fn an_rpc_refusal_carries_where_the_pane_was_left() {
        let e = failed_move(Some(json!({"placed": "right"}))).error.unwrap();
        assert_eq!(submitted(None, Some(e)).error_placed.as_deref(), Some("right"));
    }

    #[test]
    fn an_error_without_placed_has_none() {
        for details in [None, Some(json!({"herdr_code": "pane_not_found"}))] {
            let r = CommandRecord::from(&failed_move(details));
            assert_eq!(r.error_placed, None);
            assert_eq!(submitted(Some(r), None).error_placed, None);
        }
        let plain = failed_move(None).error.unwrap();
        assert_eq!(submitted(None, Some(plain)).error_placed, None);
        assert_eq!(submitted(None, None).error_placed, None);
    }
}

#[cfg(test)]
mod conflict_tests {
    //! `error.details.conflict` of a `worktree.create` refused with
    //! `name_taken` (docs/02-gateway/02.06-management-commands.md, error codes).
    use super::*;
    use serde_json::{json, Value};

    /// A failed `worktree.create` record whose error has these details. The
    /// message names the branch, so a reader of the text would say `branch`.
    fn taken(details: Option<Value>) -> yahui_protocol::command::Command {
        let mut error = json!({"code": "name_taken",
            "message": "fatal: a branch named 'feature' already exists",
            "retry": "user_action"});
        if let Some(d) = details {
            error["details"] = d;
        }
        serde_json::from_value(json!({"id": "cmd-1", "kind": "worktree.create", "state": "failed",
            "created_at": "2026-01-01T00:00:00Z", "dispatch_deadline": "2026-01-01T00:00:05Z",
            "updated_at": "2026-01-01T00:00:01Z", "target": {"runtime_id": "rt-herdr", "workspace_id": "ws-1"},
            "result": null, "error": error}))
        .unwrap()
    }

    fn submitted(command: Option<CommandRecord>, api: Option<yahui_protocol::error::ApiError>) -> SubmitResult {
        SubmitResult::new("cmd-1".into(), "rt-herdr".into(), SubmitStatus::Rejected, command, None, api)
    }

    #[test]
    fn a_record_carries_which_name_is_taken() {
        let r = CommandRecord::from(&taken(Some(json!({"conflict": "path", "herdr_code": "worktree_create_failed"}))));
        assert_eq!((r.error_code.as_deref(), r.error_conflict.as_deref()), (Some("name_taken"), Some("path")));
        assert_eq!(submitted(Some(r), None).error_conflict.as_deref(), Some("path"));
    }

    #[test]
    fn an_rpc_refusal_carries_which_name_is_taken() {
        let e = taken(Some(json!({"conflict": "branch"}))).error.unwrap();
        assert_eq!(submitted(None, Some(e)).error_conflict.as_deref(), Some("branch"));
        let e = taken(Some(json!({"conflict": "path"}))).error.unwrap();
        assert_eq!(submitted(None, Some(e)).error_conflict.as_deref(), Some("path"));
    }

    #[test]
    fn an_error_without_conflict_has_none() {
        for details in [None, Some(json!({"herdr_code": "worktree_create_failed"}))] {
            let r = CommandRecord::from(&taken(details));
            assert_eq!(r.error_conflict, None);
            assert_eq!(submitted(Some(r), None).error_conflict, None);
        }
        let plain = taken(None).error.unwrap();
        assert_eq!(submitted(None, Some(plain)).error_conflict, None);
        assert_eq!(submitted(None, None).error_conflict, None);
    }
}

#[cfg(test)]
mod mute_tests {
    //! `Tab.muted`, a terminal's own `muted` and its effective
    //! `alerts_muted` (docs/02-gateway/02.05-catalog.md, "Tab 与 Terminal
    //! 的静音").
    use super::*;
    use serde_json::json;

    /// A terminal shown in a muted tab has muted alerts without its own
    /// mute; its own mute mutes it in an unmuted tab and unplaced; with
    /// neither it is not muted.
    #[test]
    fn terminals_carry_their_own_mute_and_the_effective_one() {
        let term = |id: &str, muted: bool| {
            json!({"id": id, "runtime_id": "rt", "lifecycle": "live", "parent_terminal_id": null,
                "cwd": null, "title": null, "status": null, "agent": null, "active_conversation_id": null,
                "chat_binding": {"state": "unavailable", "revision": "0", "reason": "x"},
                "write_gate": "free", "transcript_state": "unsupported", "capabilities": [],
                "muted": muted, "revision": "1"})
        };
        let tab = |id: &str, pane: &str, muted: bool| {
            json!({"id": id, "workspace_id": "ws", "label": id, "order": 0, "pane_ids": [pane],
                "layout": {"kind": "pane", "pane_id": pane}, "muted": muted, "revision": "1"})
        };
        let pane = |id: &str, tab: &str, t: &str| {
            json!({"id": id, "runtime_id": "rt", "workspace_id": "ws", "tab_id": tab, "title": null,
                "content": {"kind": "terminal", "terminal_id": t}, "revision": "1"})
        };
        let snap = json!({"machine_id": "machine-a", "revision": "1",
            "runtimes": [{"id": "rt", "machine_id": "machine-a", "backend": "herdr", "session_name": "default",
                "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x", "capabilities": []}],
            "workspaces": [{"id": "ws", "runtime_id": "rt", "label": "ws", "order": 0, "revision": "1"}],
            "tabs": [tab("tab-muted", "p1", true), tab("tab-plain", "p2", false)],
            "panes": [pane("p1", "tab-muted", "t-by-tab"), pane("p2", "tab-plain", "t-own")],
            "terminals": [term("t-by-tab", false), term("t-own", true), term("t-loose", false),
                term("t-loose-own", true)]});
        let st = pc::CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let c = Catalog::of(&st, 0, false);
        let tab_muted = |id: &str| c.tabs.iter().find(|t| t.id == id).unwrap().muted;
        assert!(tab_muted("tab-muted"));
        assert!(!tab_muted("tab-plain"));
        let mutes = |id: &str| {
            let t = c.terminals.iter().find(|t| t.id == id).unwrap();
            (t.muted, t.alerts_muted)
        };
        assert_eq!(mutes("t-by-tab"), (false, true), "muted by its tab only");
        assert_eq!(mutes("t-own"), (true, true), "its own mute in an unmuted tab");
        assert_eq!(mutes("t-loose"), (false, false));
        assert_eq!(mutes("t-loose-own"), (true, true), "unplaced: its own mute");
    }
}

#[cfg(test)]
mod label_tests {
    //! A terminal's label (`Terminal.label`; protocol/catalog.md, Terminal
    //! `name`): its title, else its name, else its agent's name, else its folder.
    use super::*;
    use serde_json::json;

    fn label(title: Option<&str>, name: Option<&str>, agent: bool) -> String {
        labelled(title, name, agent).0
    }

    fn labelled(title: Option<&str>, name: Option<&str>, agent: bool) -> (String, TerminalLabelSource) {
        let mut t = json!({"id": "t1", "runtime_id": "rt", "lifecycle": "live", "parent_terminal_id": null,
            "cwd": "/Users/example/src/meadow", "title": title,
            "status": null, "agent": if agent { json!({"kind": "codex", "name": null, "identified_by": "self_reported"}) } else { json!(null) },
            "active_conversation_id": null,
            "chat_binding": {"state": "unavailable", "revision": "0", "reason": "x"},
            "write_gate": "free", "transcript_state": "unsupported", "capabilities": [], "revision": "1"});
        if let Some(n) = name {
            t["name"] = json!(n);
        }
        terminal_label(&serde_json::from_value(t).unwrap())
    }

    #[test]
    fn the_terminals_name_comes_after_its_title_and_before_its_agent_and_folder() {
        assert_eq!(label(None, Some("build watcher"), false), "build watcher");
        assert_eq!(label(None, Some("build watcher"), true), "build watcher");
        assert_eq!(label(Some("vim notes.md"), Some("build watcher"), true), "vim notes.md");
        assert_eq!(label(None, Some("  "), true), "codex");
        assert_eq!(label(None, None, false), "meadow");
    }

    /// The record says which of them the label is (rows cut a title or
    /// folder in the middle, a name or agent at the end).
    #[test]
    fn the_label_says_where_it_comes_from() {
        use TerminalLabelSource as S;
        let title = "user@machine-a: /Users/example/src/meadow";
        assert_eq!(labelled(Some(title), Some("watcher"), true), (title.into(), S::Title));
        assert_eq!(labelled(None, Some("watcher"), true), ("watcher".into(), S::Name));
        assert_eq!(labelled(None, None, true), ("codex".into(), S::Agent));
        assert_eq!(labelled(None, None, false), ("meadow".into(), S::Folder));
    }
}
