//! The multi-hub client (arch §2.4 "多 hub", "路由选择", "命令不绑定 hub"; §5.4; §6).
//!
//! - One [`Connection`] per invite, each reconnecting on its own with
//!   bounded exponential backoff.
//! - Machines are merged by `machine_id` across hubs: one logical machine
//!   with the list of hubs that reach it. A machine once seen stays listed
//!   (as unreachable) while no hub reaches it.
//! - **Initial discovery.** At start the client waits until every hub has
//!   answered once (sent its first machine list, or failed to connect or to
//!   list), or [`ClientOptions::discovery_limit`] has passed; until then no
//!   route is selected, so nothing acts on a half-known world
//!   ([`Client::discovery_settled`], [`Client::wait_discovery`]).
//! - **Route selection.** A valid route is a hub that is connected, has sent
//!   its machine list on the current connection, and lists the machine as
//!   `online`. Routes are sticky (arch §2.4 "所选 hub 不可达时切换到另一条路径"):
//!   a machine keeps its route for as long as it stays valid; only when it
//!   becomes invalid is a new one picked, the earliest valid hub in the
//!   configured order. A hub that comes back does not move routes. Each move
//!   is a resync. Only the selected route carries the machine's catalog watch.
//! - **Catalog.** For machines the consumer asked for, a [`CatalogState`] is
//!   kept from `catalog.watch` over the selected route and re-watched on
//!   `watch.closed`, a seq gap, a `cache_epoch` change, a rejected patch or a
//!   route switch. The previous state stays visible (stale) until the new
//!   snapshot is installed; entity IDs are the same through every hub.
//! - **Commands.** [`Client::submit`] generates a random command id, submits
//!   once, and when the result is not known (the hub or its link dropped) it
//!   queries the same id with `command.get` through any hub that reaches the
//!   machine. It never resubmits.
//! - **Terminal views.** [`Client::open_view`] opens a view over the
//!   selected route ([`crate::terminal`]); a hub loss or a route switch ends
//!   the protocol views on the old route, and each view reopens itself on
//!   the new one.
//! - **Sidebar.** [`Client::sidebar`] projects the kept catalogs
//!   ([`crate::sidebar`]); [`Client::recent`] lists the workspaces shown in
//!   the last 24 hours on any device ([`crate::recent`]).
//! - **Workspace Groups.** With [`Client::watch_groups`] on, every machine
//!   whose selected route lists `groups` gets a `groups.watch` on that route,
//!   kept like a catalog watch (re-watched on a route switch, `watch.closed`,
//!   a seq gap or a `cache_epoch` change); a machine without such a route
//!   marks its store offline ([`crate::groups`]).

use crate::conn::{CallError, ConnectOptions, Connection};
use crate::invite::Invite;
use crate::terminal::{
    Handled, Target, View, ViewCore, ViewError, ViewOptions, ViewSink, ViewSize,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use yahui_protocol::catalog::{CatalogState, CatalogWatchResult, WatchEvent, WatchEventData};
use yahui_protocol::command::{
    Command, CommandState, CommandSubmitParams, ManagementCommand, ManagementSubmission,
    WorktreeListResult,
};
use yahui_protocol::hub::{
    ConnectionState, Machine, MachineList, MachinesWatchResult, UnresolvedMachine, UpgradeRequired,
};
use yahui_protocol::terminal::{TerminalViewEventParams, TerminalViewOpenResult, Theme};
use yahui_protocol::account_usage::{
    AccountUsageState, AccountUsageWatchResult, ACCOUNT_USAGE_CHANGED,
};
use yahui_protocol::groups::{GroupsChanged, GroupsWatchResult, GROUPS_CHANGED, GROUPS_CREATE};
use yahui_protocol::version::{ProtocolVersions, ACCOUNT_USAGE, CATALOG, GROUPS};
use yahui_protocol::{CommandId, MachineId, Revision, RuntimeId, WorkspaceId};

/// Options of a [`Client`].
#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub connect: ConnectOptions,
    pub reconnect_base: Duration,
    pub reconnect_max: Duration,
    /// `command.get` polling while a command is not final.
    pub command_poll: Duration,
    /// Delay before re-watching a catalog after a failed attempt.
    pub resync_retry: Duration,
    /// Upper bound of the initial discovery: routes are selected once every
    /// hub has answered once, or at the latest after this long.
    pub discovery_limit: Duration,
    /// Waits between the `command.get` checks of a followed command (the
    /// last one repeats; [`Client::follow_command`]).
    pub follow_steps: Vec<Duration>,
    /// How long a command is followed at most, in wall time from when the
    /// submission handed it over: then it ends as
    /// [`Unconfirmed::LimitPassed`].
    pub follow_limit: Duration,
    /// The Workspace Groups cache file the app names: read at start,
    /// rewritten after every change of the kept groups ([`crate::groups`]).
    /// `None`: nothing is kept between runs.
    pub groups_cache: Option<std::path::PathBuf>,
    /// The account usage cache file the app names: the newest settings and
    /// the agent names, read at start, rewritten after they change
    /// ([`crate::account_usage`]). `None`: nothing is kept between runs.
    pub account_usage_cache: Option<std::path::PathBuf>,
    /// The file of what a start shows before the hubs answer ([`crate::kept`]):
    /// read at start, rewritten (debounced, off the caller's thread) after
    /// the machine lists or catalogs change. `None`: nothing is kept.
    pub kept: Option<std::path::PathBuf>,
}

/// How long the kept state waits for more changes before it is written.
const KEPT_SAVE_DELAY: Duration = Duration::from_secs(1);

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            connect: ConnectOptions::default(),
            reconnect_base: Duration::from_millis(100),
            reconnect_max: Duration::from_secs(5),
            command_poll: Duration::from_millis(250),
            resync_retry: Duration::from_millis(300),
            discovery_limit: Duration::from_secs(3),
            follow_steps: FOLLOW_STEPS.to_vec(),
            follow_limit: FOLLOW_LIMIT,
            groups_cache: None,
            account_usage_cache: None,
            kept: None,
        }
    }
}

/// High-level changes, for consumers and tests. After any event the
/// current state is read with [`Client::machines`] / [`Client::catalog`].
#[derive(Debug, Clone)]
pub enum Event {
    HubConnected {
        hub: usize,
    },
    HubDisconnected {
        hub: usize,
        error: Option<String>,
    },
    /// The hub's dialable addresses or its relay changed (its hello or
    /// `hub.addresses`); the app saves [`Client::hub_invite`] so the stored
    /// record stays fresh.
    HubAddresses {
        hub: usize,
        addresses: Vec<String>,
    },
    /// A hub was added: a machine's own hub from a manager's machine
    /// directory (step 2). The app saves [`Client::hub_invite`].
    HubAdded {
        hub: usize,
    },
    /// A machine's own hub is no longer offered by its manager (direct
    /// access turned off, the machine removed): it is not dialled.
    HubRetired {
        hub: usize,
    },
    MachinesChanged,
    RouteChanged {
        machine: MachineId,
        hub: Option<usize>,
    },
    /// A snapshot was installed (first watch, resync or route switch).
    CatalogReset {
        machine: MachineId,
        hub: usize,
        revision: Revision,
    },
    CatalogPatched {
        machine: MachineId,
        revision: Revision,
    },
    /// The watch ended or could not follow; a new snapshot will be fetched.
    CatalogResync {
        machine: MachineId,
        reason: String,
    },
    CommandUpdated {
        command: Box<Command>,
    },
    /// A command this client submitted, whose submission returned without
    /// a final record ([`SubmitError::Timeout`]), reached a final state.
    /// Every followed command ends in exactly one `CommandResolved` or
    /// [`Event::CommandUnconfirmed`] (see [`Client::follow_command`]).
    CommandResolved {
        machine: MachineId,
        command: Box<Command>,
    },
    /// The client stopped following a command without a final record: its
    /// outcome is unknown ("could not confirm"). The machine's catalog is
    /// re-read (a [`Event::CatalogResync`] follows) so the consumer sees the
    /// real state; nothing is resubmitted.
    CommandUnconfirmed {
        machine: MachineId,
        id: CommandId,
        reason: Unconfirmed,
    },
    /// Initial discovery settled: every hub answered once, or the limit
    /// passed. Routes are selected from now on.
    DiscoverySettled,
    /// A provider's newest rate-limit reading changed, or a removed
    /// machine's readings were dropped: read [`Client::usage`].
    UsageChanged,
    /// The kept groups of store `machine` changed: a new snapshot, the
    /// store went offline, or it is gone. Read [`Client::groups`] (or the
    /// sidebar).
    GroupsChanged {
        machine: MachineId,
    },
    /// Account usage changed: a machine's state (its copy of the settings,
    /// its tokscale, its readings), a machine went offline or is gone, or
    /// the newest settings changed. Read [`Client::account_usage`] (and
    /// [`Client::usage`]: kinds with an assignment leave it).
    AccountUsageChanged,
}

/// Why a followed command ended without a final record
/// ([`Event::CommandUnconfirmed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unconfirmed {
    /// The machine answered `command_not_found` [`FOLLOW_MISSES`] times in
    /// a row: its source no longer knows the command (restarted without
    /// the record).
    SourceLost,
    /// [`ClientOptions::follow_limit`] passed (wall time, offline time
    /// included).
    LimitPassed,
    /// The user removed the machine ([`Client::forget_machine`]).
    MachineRemoved,
    /// The client shut down ([`Client::shutdown`]).
    ClientStopped,
}

impl Unconfirmed {
    pub fn as_str(self) -> &'static str {
        match self {
            Unconfirmed::SourceLost => "source_lost",
            Unconfirmed::LimitPassed => "limit_passed",
            Unconfirmed::MachineRemoved => "machine_removed",
            Unconfirmed::ClientStopped => "client_stopped",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteView {
    pub hub: usize,
    pub gateway_id: String,
    pub hub_online: bool,
    pub connection: ConnectionState,
    pub protocols: ProtocolVersions,
    pub upgrade_required: Vec<UpgradeRequired>,
    /// The version line of the gateway that runs the machine's source, as
    /// this hub lists it ([`Machine::gateway_version`]); kept with the hub's
    /// last list while the connection to the hub is down.
    pub gateway_version: Option<String>,
    /// The hub's own key of the machine (`machines.watch` `hub_key`): the
    /// Mac app matches it with the machines it added.
    pub hub_key: Option<String>,
    /// What the hub's bridge to it reports (`updating`).
    pub activity: Option<String>,
    /// Why the link is not online, as the hub says.
    pub last_error: Option<String>,
    /// How this hub reaches the machine (direct, via the Mac, …).
    pub kind: crate::route::RouteKind,
    /// The address the connection to this hub uses now.
    pub address: Option<String>,
    /// The hub's hello lists `groups.create` for this device (a control
    /// device): groups may be changed through it.
    pub group_writes: bool,
}

/// A machine a hub keeps a link to that never reached its source (no
/// machine id yet: `machines.watch` `unresolved`), as that hub last said.
/// [`Event::MachinesChanged`] follows every change.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnresolvedView {
    pub hub: usize,
    /// The hub's own key of the link: the Mac app matches it with the
    /// machines it added.
    pub hub_key: Option<String>,
    pub label: String,
    /// The name the Herdr on the hub's machine gives it
    /// ([`UnresolvedMachine::herdr_name`]).
    pub herdr_name: Option<String>,
    pub connection: ConnectionState,
    /// Why the link is not online, as the hub says.
    pub last_error: Option<String>,
    /// What the hub's bridge to it reports (`installing`, `updating`).
    pub activity: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MachineView {
    pub id: MachineId,
    /// Yahui's name of the link: of the hubs that list it, the first (in
    /// hub order) that reaches it over ssh (the name a Mac added it
    /// under), else the first.
    pub label: String,
    /// The name Herdr gives it ([`Machine::herdr_name`]): of the hubs that
    /// reach it over ssh, the first that has one (a Herdr that saved the
    /// machine); of a machine no hub reaches over ssh, the first entry's
    /// that has one (its own hub's host name). Kept while no hub lists it.
    pub herdr_name: Option<String>,
    /// The name to show: `herdr_name`, else `label`, trimmed. Of several
    /// machines with one name, ordered by id, the k-th (k ≥ 2) is
    /// "name (k)"; an empty name stays empty.
    pub name: String,
    /// Some hub currently reaches it (a route is selected).
    pub reachable: bool,
    pub selected_hub: Option<usize>,
    /// The kind of the selected route (direct, via the Mac, …).
    pub route: Option<crate::route::RouteKind>,
    /// Every hub whose last list had this machine, in hub order.
    pub routes: Vec<RouteView>,
}

impl MachineView {
    /// The upgrade notices of the selected route (or the first route).
    pub fn upgrade_required(&self) -> &[UpgradeRequired] {
        let r = self
            .selected_hub
            .and_then(|h| self.routes.iter().find(|r| r.hub == h))
            .or_else(|| self.routes.first());
        r.map(|r| r.upgrade_required.as_slice()).unwrap_or(&[])
    }
}

#[derive(Debug, Clone)]
pub struct CatalogView {
    pub state: CatalogState,
    /// The hub the current state came through.
    pub hub: usize,
    /// True while a resync is pending (the state may be behind).
    pub stale: bool,
    /// The state is the one kept from the last run ([`crate::kept`]) and
    /// this run has not judged the machine yet: its first connection is
    /// under way (discovery has not settled, or a route is selected and the
    /// first snapshot is on its way). Drawn as last seen; `stale` stays
    /// true (nothing may act on it).
    pub held: bool,
}

/// A kept catalog shared with the client ([`Client::catalog_shared`]).
#[derive(Debug, Clone)]
pub struct SharedCatalog {
    pub state: Arc<CatalogState>,
    /// The hub the state came through.
    pub hub: usize,
    /// True while a resync is pending (the state may be behind).
    pub stale: bool,
    /// [`CatalogView::held`].
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WatchRef {
    hub: usize,
    gen: u64,
    id: String,
}

#[derive(Default)]
struct Track {
    /// Shared with readers ([`Client::catalog_shared`]); a patch copies it
    /// only while a reader still holds it.
    state: Option<Arc<CatalogState>>,
    state_hub: usize,
    cache_epoch: String,
    watch: Option<WatchRef>,
    seq: u64,
    inflight: Option<u64>,
    retry_after: Option<Instant>,
    /// `state` is the one kept from the last run: no snapshot was installed
    /// in this run yet.
    kept: bool,
}

/// A per-machine watch beside the catalog's: `groups.watch` (its data is in
/// `State::groups`) or `account_usage.watch` (`State::account_usage`).
#[derive(Default)]
struct SideTrack {
    cache_epoch: String,
    watch: Option<WatchRef>,
    seq: u64,
    inflight: Option<u64>,
    retry_after: Option<Instant>,
}

/// Wait before watching a store's groups again after a failed `groups.watch`
/// (a store that refuses is not asked many times a second); the same for
/// `account_usage.watch`.
const GROUPS_RETRY: Duration = Duration::from_secs(3);

/// The watches a machine has beside its catalog's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Groups,
    AccountUsage,
}

impl Side {
    const ALL: [Side; 2] = [Side::Groups, Side::AccountUsage];

    fn protocol(self) -> &'static str {
        match self {
            Side::Groups => GROUPS,
            Side::AccountUsage => ACCOUNT_USAGE,
        }
    }

    fn watch_method(self) -> &'static str {
        match self {
            Side::Groups => yahui_protocol::groups::GROUPS_WATCH,
            Side::AccountUsage => yahui_protocol::account_usage::ACCOUNT_USAGE_WATCH,
        }
    }
}

struct MEntry {
    id: MachineId,
    label: String,
    /// [`MachineView::herdr_name`] ([`State::relabel`]).
    herdr_name: Option<String>,
    route: Option<(usize, u64)>,
    track: Option<Track>,
    groups: SideTrack,
    account_usage: SideTrack,
    /// Network debug capsule: when it lost its last route, the route it had
    /// last, and the last routed probe.
    lost_at: Option<Instant>,
    last_route: Option<crate::probe::NetRoute>,
    rtt: Option<crate::probe::Rtt>,
}

impl MEntry {
    fn new(id: MachineId, label: String) -> MEntry {
        MEntry {
            id,
            label,
            herdr_name: None,
            route: None,
            track: None,
            groups: SideTrack::default(),
            account_usage: SideTrack::default(),
            lost_at: None,
            last_route: None,
            rtt: None,
        }
    }

    fn side(&self, side: Side) -> &SideTrack {
        match side {
            Side::Groups => &self.groups,
            Side::AccountUsage => &self.account_usage,
        }
    }

    fn side_mut(&mut self, side: Side) -> &mut SideTrack {
        match side {
            Side::Groups => &mut self.groups,
            Side::AccountUsage => &mut self.account_usage,
        }
    }
}

struct HubSlot {
    invite: Invite,
    gen: u64,
    conn: Option<Arc<Connection>>,
    /// The list was received on the current connection.
    fresh: bool,
    machines: Vec<Machine>,
    /// The hub's links without a machine yet, from its last list on the
    /// current connection (empty while disconnected: their state is the
    /// hub's to say).
    unresolved: Vec<UnresolvedMachine>,
    last_error: Option<String>,
    /// Answered once since the client started: a machine list arrived, or a
    /// connection attempt (or its listing) failed. Never reset.
    answered: bool,
    /// Network Debug: this hub's link as the client sees it, kept across
    /// reconnects.
    meter: Arc<yahui_protocol::network::Meter>,
    /// Network debug capsule: this slot's bytes on the wire since the
    /// client started, every connection and dial attempt ([`crate::wire`]).
    wire: Arc<crate::wire::WireCount>,
    /// When the slot's last connection ended (none while connected or
    /// before the first one).
    down_since: Option<Instant>,
    /// The route and address of its last connection.
    last_link: Option<crate::probe::NetRoute>,
    /// The last probes' round trips through this slot.
    rtt: crate::probe::Rtts,
    /// The business error code of the hub's last refusal (`device_revoked`,
    /// `unauthorized`), until a connection succeeds.
    refusal: Option<String>,
    /// Wakes the reconnect wait at once ([`Client::network_changed`]).
    kick: Arc<tokio::sync::Notify>,
    /// A machine's own hub its managers no longer offer: not dialled.
    disabled: bool,
    /// The current connection's hello lists `groups.create`.
    group_writes: bool,
    /// The current connection's hello lists `account_usage.configure` (a
    /// control device).
    usage_writes: bool,
    /// A machine's own hub: the credential each manager's directory offers
    /// for it (that manager's device key, id, permission and relay; several
    /// when two Macs that this device paired with manage the machine). The
    /// slot uses the best one ([`best_offer`]) and is retired only when no
    /// manager offers it any more. Empty for a hub paired directly.
    offers: Vec<Invite>,
}

/// Hub `hub`'s unresolved link as the client shows it (the hub's own
/// fields come from `extra`, as on a listed machine).
fn unresolved_view(hub: usize, u: &UnresolvedMachine) -> UnresolvedView {
    let extra = |k: &str| {
        u.extra
            .get(k)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    UnresolvedView {
        hub,
        hub_key: extra("hub_key"),
        label: u.label.clone(),
        herdr_name: u.herdr_name.clone(),
        connection: u.connection.clone(),
        last_error: u.last_error.as_ref().map(|e| e.message.clone()),
        activity: extra("activity"),
    }
}

/// The credential a machine hub slot uses among its managers' offers:
/// control over read, else the one in use, else the first.
fn best_offer<'a>(offers: &'a [Invite], current: &Invite) -> Option<&'a Invite> {
    let control = |i: &Invite| i.permission == yahui_protocol::jsonrpc::Permission::Control;
    offers
        .iter()
        .find(|o| control(o) && o.manager == current.manager)
        .or_else(|| offers.iter().find(|o| control(o)))
        .or_else(|| offers.iter().find(|o| o.manager == current.manager))
        .or_else(|| offers.first())
}

/// What the machine directory asks of a hub slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotChange {
    /// Newly offered (or offered again): dial it.
    Start,
    /// No manager offers it any more: stop dialling it.
    Retire,
    /// Its credential changed to another manager's: dial again with it.
    Redial,
}

impl HubSlot {
    fn new(invite: Invite) -> HubSlot {
        let offers = if invite.manager.is_empty() {
            Vec::new()
        } else {
            vec![invite.clone()]
        };
        HubSlot {
            offers,
            invite,
            gen: 0,
            conn: None,
            fresh: false,
            machines: Vec::new(),
            unresolved: Vec::new(),
            last_error: None,
            answered: false,
            meter: Arc::new(yahui_protocol::network::Meter::new(
                yahui_protocol::network::LatencyKind::RoundTrip,
            )),
            wire: crate::wire::WireCount::new(),
            down_since: None,
            last_link: None,
            rtt: Default::default(),
            refusal: None,
            kick: Arc::new(tokio::sync::Notify::new()),
            disabled: false,
            group_writes: false,
            usage_writes: false,
        }
    }

    /// How this hub is dialled: its machine list asked for in the same
    /// flight as the hello.
    fn dial_options(&self, base: &ConnectOptions) -> ConnectOptions {
        ConnectOptions {
            watch_machines: true,
            ..base.clone()
        }
    }

    /// The route dialled first: that of the hub's last link (the relay, or
    /// the tailnet node: no wait for the addresses that did not answer then
    /// either); none before the first link.
    fn first_route(&self) -> Option<String> {
        self.last_link.as_ref().map(|l| l.kind.clone())
    }
}

struct State {
    hubs: Vec<HubSlot>,
    machines: Vec<MEntry>,
    next_attempt: u64,
    stopped: bool,
    /// Initial discovery is over (every hub answered, or the limit passed):
    /// routes are selected only from then on.
    settled: bool,
    /// Open protocol views (one per open terminal view handle).
    views: Vec<Arc<ViewSink>>,
    /// Every view handle not ended yet (also while it is being reopened).
    cores: Vec<Weak<ViewCore>>,
    /// Terminal events of views not registered yet (an event can be
    /// handled before the `terminal.view.open` caller registers its view), or
    /// of views already gone. Bounded; the oldest are dropped.
    orphans: VecDeque<(usize, u64, TerminalViewEventParams)>,
    /// Catalog watch events of watches not installed yet: the reader can
    /// handle a watch's first event before the task awaiting the
    /// `catalog.watch` answer installs it (the first change right after a
    /// watch was lost, and only the next one's sequence gap caused a
    /// resync). Replayed in order when the watch is installed. Bounded;
    /// the oldest are dropped.
    early_events: VecDeque<(usize, u64, Value)>,
    /// Commands being followed, with their machine ([`Client::follow_command`]).
    /// An id leaves this map exactly once, by whoever emits its outcome.
    followed: std::collections::HashMap<CommandId, MachineId>,
    /// Machines the user removed ([`Client::forget_machine`]): dropped from
    /// the list once no hub lists them (other machines stay, unreachable).
    forgotten: std::collections::HashSet<MachineId>,
    /// Network debug capsule: route changes of hub links and machines,
    /// newest last (bounded; [`crate::probe`]).
    net_events: VecDeque<crate::probe::NetEvent>,
    net_seq: u64,
    /// Workspace Groups are watched ([`Client::watch_groups`]).
    groups_on: bool,
    /// The last snapshot of every store.
    groups: crate::groups::GroupsBook,
    /// Account usage is watched ([`Client::watch_account_usage`]).
    account_usage_on: bool,
    /// Every machine's last account usage state and the newest settings.
    account_usage: crate::account_usage::AccountUsageBook,
    /// What a start shows before the hubs answer ([`crate::kept`]), as
    /// last written or read.
    kept: crate::kept::KeptBook,
    /// The reading places told in this run ([`Client::set_reading_place`]):
    /// the place (the app's form) and the item it is in.
    places: std::collections::HashMap<(MachineId, String), (String, Option<yahui_protocol::agent::ItemId>)>,
}

const MAX_ORPHANS: usize = 256;

/// Default waits between the `command.get` checks of a followed command
/// (the last one repeats).
pub const FOLLOW_STEPS: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(45),
    Duration::from_secs(60),
];

/// How long a command is followed at most by default (wall time).
pub const FOLLOW_LIMIT: Duration = Duration::from_secs(600);

/// `command_not_found` answers in a row after which a followed command
/// ends as [`Unconfirmed::SourceLost`].
pub const FOLLOW_MISSES: u32 = 3;

enum Action {
    Watch {
        machine: MachineId,
        attempt: u64,
        hub: usize,
        gen: u64,
        conn: Arc<Connection>,
    },
    WatchSide {
        side: Side,
        machine: MachineId,
        attempt: u64,
        hub: usize,
        gen: u64,
        conn: Arc<Connection>,
    },
    Close {
        conn: Arc<Connection>,
        watch_id: String,
    },
    /// `terminal.view.close` of a view that ended on the client side.
    CloseView {
        conn: Arc<Connection>,
        view_id: String,
    },
    Later(Duration),
}

pub(crate) struct Inner {
    st: Mutex<State>,
    events: broadcast::Sender<Event>,
    opts: ClientOptions,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    /// Agent watches by (connection, watch id).
    agent_routes: Mutex<crate::agent::AgentRoutes>,
    /// Every agent watch in its machine's order of asking (03.03 §8.2).
    /// Its locks and `st` are never held together: it is woken, and its
    /// watches read their routes, with `st` released.
    agent_order: crate::agent::WatchOrder,
    /// Port forwards (their listeners live as long as the client).
    forwards: crate::forward::Forwards,
    /// Media streams open now (at most `crate::media::MEDIA_STREAMS_MAX`).
    media_streams: std::sync::atomic::AtomicUsize,
    /// The newest rate-limit reading of each provider.
    usage: Mutex<crate::usage::UsageBook>,
    /// Held while the groups cache file is written (the last writer reads
    /// the newest book).
    groups_save: Mutex<()>,
    /// Held while the account usage cache file is written: the bytes last
    /// written (nothing is written again while they are the same).
    account_usage_save: Mutex<Vec<u8>>,
    /// Wakes the writer of the kept state ([`Inner::save_kept`]).
    kept_kick: Arc<tokio::sync::Notify>,
    /// The conversation watches whose state is kept ([`crate::agent::KeptWatches`]).
    kept_watches: Mutex<crate::agent::KeptWatches>,
    /// The kept state's bytes last written.
    kept_saved: Mutex<Vec<u8>>,
    /// When `workspace.shown` was last sent for each workspace ([`crate::recent`]).
    pub(crate) shown_sends: Mutex<crate::recent::ShownSends>,
    /// The paths in messages found so far ([`crate::paths`]).
    pub(crate) path_cache: Mutex<crate::paths::PathCache>,
}

/// A client that does not keep it alive (tasks of the client's own parts).
#[derive(Clone)]
pub(crate) struct WeakClient(Weak<Inner>);

impl WeakClient {
    pub(crate) fn upgrade(&self) -> Option<Client> {
        self.0.upgrade().map(|inner| Client { inner })
    }
}

/// The client. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    pub(crate) inner: Arc<Inner>,
}

/// Why a submission has no final record.
#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    /// Refused before a record existed (forbidden, protocol_unavailable,
    /// idempotency_conflict, invalid params, ...).
    #[error("refused: {0}")]
    Refused(CallError),
    /// No hub reaches the machine.
    #[error("no route to machine {0}")]
    NoRoute(MachineId),
    /// The submission was lost before the source recorded it.
    #[error("command {0} never reached the source")]
    NotDelivered(CommandId),
    #[error("no final state for command {id} in time (last: {last:?})")]
    Timeout {
        id: CommandId,
        last: Option<Box<Command>>,
    },
    #[error("{0}")]
    Other(String),
}

/// A final command record and the hubs involved.
#[derive(Debug, Clone)]
pub struct SubmitOutcome {
    pub command: Command,
    pub submitted_via: usize,
    /// The hub through which the final state was learned.
    pub resolved_via: usize,
}

fn is_final(s: &CommandState) -> bool {
    matches!(
        s,
        CommandState::Submitted | CommandState::Failed | CommandState::OutcomeUnknown
    )
}

/// 128 random bits, hex.
pub fn new_command_id() -> CommandId {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS randomness");
    CommandId::from(format!(
        "cmd_{}",
        b.iter().map(|x| format!("{x:02x}")).collect::<String>()
    ))
}

impl State {
    /// A start: each hub's kept list stands as its last list, as after a
    /// lost connection (not fresh: it gives no route), its machines listed
    /// with their names. Only hubs still paired keep theirs.
    fn restore_kept(&mut self) {
        let paired: Vec<String> = self.hubs.iter().map(|h| h.invite.gateway_id.clone()).collect();
        self.kept.retain_hubs(&paired);
        for i in 0..self.hubs.len() {
            let Some(k) = self.kept.hub(&self.hubs[i].invite.gateway_id) else {
                continue;
            };
            let list = k.machines.clone();
            for m in &list {
                if !self.machines.iter().any(|x| x.id == m.id) {
                    self.machines.push(MEntry::new(m.id.clone(), m.label.clone()));
                }
            }
            self.hubs[i].machines = list;
        }
        self.relabel();
    }

    /// The catalog track of `machine` when its watch starts: the kept
    /// snapshot, if any, until the first live one.
    fn kept_track(&self, machine: &MachineId) -> Track {
        let Some(k) = self.kept.catalog(machine) else {
            return Track::default();
        };
        let Ok(state) = CatalogState::from_snapshot(k.snapshot.clone()) else {
            return Track::default();
        };
        let hub = self
            .hubs
            .iter()
            .position(|h| h.machines.iter().any(|x| &x.id == machine))
            .unwrap_or(0);
        Track {
            state: Some(Arc::new(state)),
            state_hub: hub,
            cache_epoch: k.cache_epoch.clone(),
            kept: true,
            ..Track::default()
        }
    }

    /// Whether `track` (of machine entry `m`) is drawn as last seen
    /// ([`CatalogView::held`]).
    fn held(&self, m: &MEntry, track: &Track) -> bool {
        track.kept && (!self.settled || m.route.is_some())
    }

    /// The kept state from the live one: every fresh hub list (machines the
    /// user removed left out) and every catalog installed in this run.
    fn refresh_kept(&mut self) {
        for h in self.hubs.iter().filter(|h| h.fresh) {
            let epoch = h
                .conn
                .as_ref()
                .and_then(|c| c.hello["cache_epoch"].as_str())
                .unwrap_or_default();
            let machines: Vec<Machine> = h
                .machines
                .iter()
                .filter(|m| !self.forgotten.contains(&m.id))
                .cloned()
                .collect();
            self.kept.set_hub(&h.invite.gateway_id, epoch, machines);
        }
        for m in &self.machines {
            let Some(t) = m.track.as_ref().filter(|t| !t.kept) else {
                continue;
            };
            if let Some(s) = t.state.as_ref() {
                self.kept.set_catalog(&m.id, &t.cache_epoch, s.to_snapshot());
            }
        }
    }

    /// Drops the forgotten machines no hub lists any more (and forgets the
    /// mark: listed again later, e.g. re-added, it shows again).
    fn drop_forgotten(&mut self) {
        if self.forgotten.is_empty() {
            return;
        }
        let listed = |id: &MachineId, hubs: &[HubSlot]| {
            hubs.iter().any(|h| h.machines.iter().any(|x| &x.id == id))
        };
        let gone: Vec<MachineId> = self
            .forgotten
            .iter()
            .filter(|id| !listed(id, &self.hubs))
            .cloned()
            .collect();
        for id in gone {
            self.forgotten.remove(&id);
            self.machines.retain(|m| m.id != id);
        }
    }

    /// Connections that reach machine `m`, the selected route first.
    ///
    /// A machine with none gets one only where a hub's machine list is
    /// stored ([`Inner::hub_machines`]): a valid route needs its hub's list
    /// fresh and naming the machine online, and only a stored list is fresh
    /// (a new connection starts without one); a selected route is always a
    /// valid one when it is chosen, and it never comes back once its
    /// connection is replaced. Agent watches waiting for a route are woken
    /// there.
    fn routes(&self, m: &MachineId) -> Vec<(usize, Arc<Connection>)> {
        let mut v: Vec<(usize, u64)> = self.valid_routes(m);
        if let Some(sel) = self.machines.iter().find(|x| &x.id == m).and_then(|x| x.route) {
            v.retain(|r| *r != sel);
            v.insert(0, sel);
        }
        v.into_iter()
            .filter_map(|(h, g)| self.conn(h, g).map(|c| (h, c)))
            .collect()
    }

    fn valid_routes(&self, m: &MachineId) -> Vec<(usize, u64)> {
        self.hubs
            .iter()
            .enumerate()
            .filter(|(_, h)| h.fresh && h.conn.as_ref().is_some_and(|c| !c.is_closed()))
            .filter(|(_, h)| {
                h.machines
                    .iter()
                    .any(|x| &x.id == m && x.connection == ConnectionState::Online)
            })
            .map(|(i, h)| (i, h.gen))
            .collect()
    }

    fn catalog_ok(&self, hub: usize, m: &MachineId) -> bool {
        self.hubs[hub]
            .machines
            .iter()
            .any(|x| &x.id == m && x.protocols.contains_key(CATALOG))
    }

    /// Hub `hub` lists `side`'s protocol for machine `m`.
    fn side_ok(&self, hub: usize, m: &MachineId, side: Side) -> bool {
        self.hubs[hub]
            .machines
            .iter()
            .any(|x| &x.id == m && x.protocols.contains_key(side.protocol()))
    }

    /// Whether `side` is watched at all.
    fn side_on(&self, side: Side) -> bool {
        match side {
            Side::Groups => self.groups_on,
            Side::AccountUsage => self.account_usage_on,
        }
    }

    /// Machine `i` has no route that speaks `side`'s protocol: its data
    /// stays, offline.
    fn side_offline(&mut self, i: usize, side: Side, ev: &mut Vec<Event>) {
        let id = self.machines[i].id.clone();
        match side {
            Side::Groups => {
                if self.groups.mark_offline(&id) {
                    ev.push(Event::GroupsChanged { machine: id });
                }
            }
            Side::AccountUsage => {
                if self.account_usage.mark_offline(&id) {
                    ev.push(Event::AccountUsageChanged);
                }
            }
        }
    }

    /// The `side` watch of machine `i` after its route is settled: a watch
    /// on the route while it lists the protocol; without one the machine's
    /// data is offline.
    fn reconcile_side(
        &mut self,
        i: usize,
        side: Side,
        now: Instant,
        retry: Duration,
        ev: &mut Vec<Event>,
        actions: &mut Vec<Action>,
    ) {
        let id = self.machines[i].id.clone();
        let route = self.machines[i].route;
        let ok = route.is_some_and(|(h, _)| self.side_ok(h, &id, side));
        if !ok {
            let w = {
                let g = self.machines[i].side_mut(side);
                g.inflight = None;
                g.watch.take()
            };
            if let Some(w) = w {
                if let Some(conn) = self.conn(w.hub, w.gen) {
                    actions.push(Action::Close {
                        conn,
                        watch_id: w.id,
                    });
                }
            }
            self.side_offline(i, side, ev);
            return;
        }
        let (hub, gen) = route.expect("checked");
        let g = self.machines[i].side(side);
        if g.watch.is_some() || g.inflight.is_some() {
            return;
        }
        if let Some(at) = g.retry_after.filter(|at| *at > now) {
            actions.push(Action::Later(at - now));
            return;
        }
        let Some(conn) = self.conn(hub, gen) else {
            return;
        };
        self.next_attempt += 1;
        let attempt = self.next_attempt;
        let g = self.machines[i].side_mut(side);
        g.inflight = Some(attempt);
        g.retry_after = Some(now + retry);
        actions.push(Action::WatchSide {
            side,
            machine: id,
            attempt,
            hub,
            gen,
            conn,
        });
    }

    /// Stores whose machine left every hub's list are gone. Decided only
    /// while every hub in use has a current list (a hub that is down says
    /// nothing about its machines).
    fn drop_gone_stores(&mut self, ev: &mut Vec<Event>) {
        if !self.settled
            || self.hubs.is_empty()
            || !self.hubs.iter().all(|h| h.disabled || h.fresh)
        {
            return;
        }
        let gone: Vec<MachineId> = self
            .groups
            .stores()
            .iter()
            .map(|s| s.machine_id.clone())
            .filter(|m| {
                !self
                    .hubs
                    .iter()
                    .any(|h| !h.disabled && h.machines.iter().any(|x| &x.id == m))
            })
            .collect();
        for m in gone {
            info!(machine = %m, "groups store gone");
            self.groups.remove(&m);
            ev.push(Event::GroupsChanged { machine: m });
        }
    }

    /// Account usage of machines no hub lists: a machine that left every
    /// list is gone (its state dropped); an assigned machine no hub has
    /// ever listed is offline (not waited for). Decided like
    /// [`State::drop_gone_stores`].
    fn drop_gone_usage(&mut self, ev: &mut Vec<Event>) {
        if !self.settled
            || self.hubs.is_empty()
            || !self.hubs.iter().all(|h| h.disabled || h.fresh)
        {
            return;
        }
        let listed = |st: &State, m: &MachineId| {
            st.hubs
                .iter()
                .any(|h| !h.disabled && h.machines.iter().any(|x| &x.id == m))
        };
        let mut changed = false;
        for v in self.account_usage.machines() {
            if !listed(self, &v.machine_id) {
                info!(machine = %v.machine_id, "account usage machine gone");
                changed |= self.account_usage.remove(&v.machine_id);
            }
        }
        for a in self.account_usage.newest().agents {
            if !listed(self, &a.machine_id) {
                changed |= self.account_usage.mark_offline(&a.machine_id);
            }
        }
        if changed {
            ev.push(Event::AccountUsageChanged);
        }
    }

    fn conn(&self, hub: usize, gen: u64) -> Option<Arc<Connection>> {
        let h = &self.hubs[hub];
        if h.gen == gen {
            h.conn.clone()
        } else {
            None
        }
    }

    /// How hub `h` reaches machine `m` (its list's transport, the address
    /// the connection was dialled on).
    fn route_kind(&self, h: usize, m: &MachineId) -> crate::route::RouteKind {
        let hub = &self.hubs[h];
        let addr = hub.conn.as_ref().map(|c| c.address()).unwrap_or("");
        hub.machines
            .iter()
            .find(|x| &x.id == m)
            .map(|x| crate::route::RouteKind::for_machine(addr, x))
            .unwrap_or(crate::route::RouteKind::RelayViaHub)
    }

    /// Machine route `h` as the network debug capsule names it.
    fn net_route(&self, h: usize, m: &MachineId) -> crate::probe::NetRoute {
        crate::probe::NetRoute {
            kind: self.route_kind(h, m).as_str().to_owned(),
            address: self.hubs[h].conn.as_ref().map(|c| c.address().to_owned()),
            hub: Some(h as u32),
        }
    }

    /// Records a route change of hub link `slot` or of a machine (bounded).
    fn net_event(
        &mut self,
        kind: crate::probe::NetEventKind,
        slot: Option<usize>,
        machine: Option<&MachineId>,
        from: Option<crate::probe::NetRoute>,
        to: Option<crate::probe::NetRoute>,
        unreachable: Option<Duration>,
    ) {
        self.net_seq += 1;
        if self.net_events.len() == crate::probe::EVENTS_KEPT {
            self.net_events.pop_front();
        }
        self.net_events.push_back(crate::probe::NetEvent {
            seq: self.net_seq,
            at_unix_ms: crate::probe::unix_ms(),
            kind,
            slot: slot.map(|s| s as u32),
            machine_id: machine.map(|m| m.to_string()),
            from,
            to,
            unreachable_ms: unreachable.map(|d| d.as_millis() as u64),
        });
    }

    /// Machine `i`'s route becomes `to` (`None`: unreachable): a change of
    /// route (or a route found again after a gap) is an event.
    fn machine_route_changed(&mut self, i: usize, to: Option<crate::probe::NetRoute>) {
        let id = self.machines[i].id.clone();
        match to {
            None => {
                self.machines[i].lost_at.get_or_insert_with(Instant::now);
            }
            Some(to) => {
                let gap = self.machines[i].lost_at.take().map(|t| t.elapsed());
                let from = self.machines[i].last_route.replace(to.clone());
                if from.is_some() && (from.as_ref() != Some(&to) || gap.is_some()) {
                    self.net_event(
                        crate::probe::NetEventKind::Machine,
                        to.hub.map(|h| h as usize),
                        Some(&id),
                        from,
                        Some(to),
                        gap,
                    );
                }
            }
        }
    }

    fn reconcile(&mut self, retry: Duration, ev: &mut Vec<Event>) -> Vec<Action> {
        let mut actions = Vec::new();
        let now = Instant::now();
        for i in 0..self.machines.len() {
            let id = self.machines[i].id.clone();
            let valid = self.valid_routes(&id);
            let cur = self.machines[i].route;
            {
                // The best kind of route wins (direct to the machine, then
                // via the Mac; RouteKind's order); among routes of one kind
                // the current one is kept while valid, else the earliest hub.
                // A better route that becomes valid takes over (a resync).
                // Nothing is selected before the initial discovery settled.
                let best = valid
                    .iter()
                    .copied()
                    .min_by_key(|(h, _)| (self.route_kind(*h, &id), *h));
                let new = if !self.settled {
                    None
                } else if cur.is_some_and(|c| {
                    valid.contains(&c)
                        && best
                            .is_none_or(|b| self.route_kind(c.0, &id) <= self.route_kind(b.0, &id))
                }) {
                    cur
                } else {
                    best
                };
                if new != cur {
                    let to = new.map(|(h, _)| self.net_route(h, &id));
                    self.machine_route_changed(i, to);
                    self.machines[i].route = new;
                    info!(machine = %id, hub = ?new.map(|r| r.0), "route selected");
                    ev.push(Event::RouteChanged {
                        machine: id.clone(),
                        hub: new.map(|r| r.0),
                    });
                    // The views on the old route end there and reopen on
                    // the new one (by themselves).
                    for v in &self.views {
                        if v.machine == id && Some((v.hub, v.gen)) != new && !v.is_closed() {
                            v.end("route_changed", "the machine's route moved to another hub");
                            if let Some(conn) = self.conn(v.hub, v.gen) {
                                actions.push(Action::CloseView {
                                    conn,
                                    view_id: v.view_id.clone(),
                                });
                            }
                        }
                    }
                    if let Some(t) = self.machines[i].track.as_mut() {
                        t.inflight = None;
                        if let Some(w) = t.watch.take() {
                            if let Some(conn) = self.hubs[w.hub]
                                .conn
                                .clone()
                                .filter(|_| self.hubs[w.hub].gen == w.gen)
                            {
                                actions.push(Action::Close {
                                    conn,
                                    watch_id: w.id,
                                });
                            }
                        }
                    }
                    // The groups and account usage watches move with the route.
                    for side in Side::ALL {
                        let w = {
                            let g = self.machines[i].side_mut(side);
                            g.inflight = None;
                            g.watch.take()
                        };
                        if let Some(w) = w {
                            if let Some(conn) = self.conn(w.hub, w.gen) {
                                actions.push(Action::Close {
                                    conn,
                                    watch_id: w.id,
                                });
                            }
                        }
                    }
                }
            }
            if self.settled {
                for side in Side::ALL {
                    if self.side_on(side) {
                        self.reconcile_side(i, side, now, retry, ev, &mut actions);
                    }
                }
            }
            let route = self.machines[i].route;
            let catalog_ok = route.is_some_and(|(h, _)| self.catalog_ok(h, &id));
            let next_attempt = self.next_attempt + 1;
            let Some(t) = self.machines[i].track.as_mut() else {
                continue;
            };
            let Some((hub, gen)) = route else { continue };
            if t.watch.is_some() || t.inflight.is_some() || !catalog_ok {
                continue;
            }
            if let Some(at) = t.retry_after {
                if at > now {
                    actions.push(Action::Later(at - now));
                    continue;
                }
            }
            let Some(conn) = self.hubs[hub]
                .conn
                .clone()
                .filter(|_| self.hubs[hub].gen == gen)
            else {
                continue;
            };
            self.next_attempt = next_attempt;
            t.inflight = Some(next_attempt);
            t.retry_after = Some(now + retry);
            actions.push(Action::Watch {
                machine: id,
                attempt: next_attempt,
                hub,
                gen,
                conn,
            });
        }
        if self.groups_on {
            self.drop_gone_stores(ev);
        }
        if self.account_usage_on {
            self.drop_gone_usage(ev);
        }
        // Views that ended (closed, dropped, route moved) need no dispatch.
        self.views.retain(|v| !v.is_closed());
        self.cores
            .retain(|c| c.upgrade().is_some_and(|c| !c.is_final()));
        actions
    }

    /// Marks hub `i` as having answered; settles the initial discovery when
    /// it was the last one. Returns true when this settled it.
    fn answered(&mut self, i: usize) -> bool {
        self.hubs[i].answered = true;
        if !self.settled && self.hubs.iter().all(|h| h.answered) {
            self.settled = true;
            return true;
        }
        false
    }

    /// Each machine's label and Herdr name from the hubs' current lists
    /// ([`MachineView::label`], [`MachineView::herdr_name`]): the entries
    /// of the hubs that reach it over ssh (a Mac that added it) give both
    /// when there are any, else those of its own hub; a machine no hub
    /// lists keeps both.
    fn relabel(&mut self) {
        use yahui_protocol::hub::Transport;
        for m in &mut self.machines {
            let listed: Vec<&Machine> = self
                .hubs
                .iter()
                .flat_map(|h| h.machines.iter())
                .filter(|x| x.id == m.id)
                .collect();
            let over_ssh: Vec<&Machine> = listed
                .iter()
                .copied()
                .filter(|x| x.transport == Transport::Ssh)
                .collect();
            let naming = if over_ssh.is_empty() {
                listed
            } else {
                over_ssh
            };
            let Some(first) = naming.first() else {
                continue;
            };
            m.label = first.label.clone();
            m.herdr_name = naming
                .iter()
                .find_map(|x| x.herdr_name.clone().filter(|n| !n.trim().is_empty()));
        }
    }
}

/// The name of each machine, in the order given ([`MachineView::name`]).
fn machine_names(machines: &[MEntry]) -> Vec<String> {
    let own: Vec<&str> = machines
        .iter()
        .map(|m| m.herdr_name.as_deref().unwrap_or(&m.label).trim())
        .collect();
    let mut by_id: Vec<usize> = (0..machines.len()).collect();
    by_id.sort_by(|&a, &b| machines[a].id.cmp(&machines[b].id));
    let mut seen: std::collections::HashMap<&str, usize> = Default::default();
    let mut names: Vec<String> = own.iter().map(|n| (*n).to_owned()).collect();
    for i in by_id {
        if own[i].is_empty() {
            continue;
        }
        let k = seen.entry(own[i]).or_insert(0);
        *k += 1;
        if *k > 1 {
            names[i] = format!("{} ({k})", own[i]);
        }
    }
    names
}

impl Client {
    /// Starts one connection per invite.
    pub fn start(invites: Vec<Invite>, opts: ClientOptions) -> Client {
        // One slot per hub: a credential kept twice (a machine hub saved
        // from a directory and paired again) counts once, the first wins.
        let mut seen = std::collections::HashSet::new();
        let invites: Vec<Invite> = invites
            .into_iter()
            .filter(|i| seen.insert(i.gateway_id.clone()))
            .collect();
        let (events, _) = broadcast::channel(4096);
        let inner = Arc::new(Inner {
            st: Mutex::new(State {
                hubs: invites.into_iter().map(HubSlot::new).collect(),
                machines: Vec::new(),
                forgotten: Default::default(),
                net_events: VecDeque::new(),
                net_seq: 0,
                next_attempt: 0,
                stopped: false,
                settled: false,
                views: Vec::new(),
                cores: Vec::new(),
                orphans: VecDeque::new(),
                early_events: VecDeque::new(),
                followed: Default::default(),
                groups_on: false,
                groups: opts
                    .groups_cache
                    .as_deref()
                    .map(crate::groups::load_cache)
                    .unwrap_or_default(),
                account_usage_on: false,
                account_usage: opts
                    .account_usage_cache
                    .as_deref()
                    .map(crate::account_usage::load_cache)
                    .unwrap_or_default(),
                kept: opts
                    .kept
                    .as_deref()
                    .map(crate::kept::load)
                    .unwrap_or_default(),
                places: Default::default(),
            }),
            events,
            groups_save: Mutex::new(()),
            account_usage_save: Mutex::new(Vec::new()),
            kept_kick: Arc::new(tokio::sync::Notify::new()),
            kept_watches: Mutex::new(crate::agent::KeptWatches::default()),
            kept_saved: Mutex::new(Vec::new()),
            shown_sends: Mutex::new(Default::default()),
            path_cache: Mutex::new(Default::default()),
            opts,
            tasks: Mutex::new(Vec::new()),
            agent_routes: Mutex::new(crate::agent::AgentRoutes::default()),
            agent_order: crate::agent::WatchOrder::default(),
            forwards: crate::forward::Forwards::default(),
            media_streams: std::sync::atomic::AtomicUsize::new(0),
            usage: Mutex::new(crate::usage::UsageBook::default()),
        });
        let n = {
            let mut st = inner.st.lock().unwrap();
            st.restore_kept();
            st.hubs.len()
        };
        if inner.opts.kept.is_some() {
            // The kept state is written a moment after the changes stop
            // (notified changes during a write make one more).
            let weak = Arc::downgrade(&inner);
            let kick = inner.kept_kick.clone();
            let t = tokio::spawn(async move {
                loop {
                    kick.notified().await;
                    tokio::time::sleep(KEPT_SAVE_DELAY).await;
                    let Some(me) = weak.upgrade() else { return };
                    me.save_kept().await;
                }
            });
            inner.tasks.lock().unwrap().push(t);
        }
        for i in 0..n {
            let t = tokio::spawn(hub_session(Arc::downgrade(&inner), i));
            inner.tasks.lock().unwrap().push(t);
        }
        let limit = inner.opts.discovery_limit;
        let weak = Arc::downgrade(&inner);
        let t = tokio::spawn(async move {
            tokio::time::sleep(limit).await;
            if let Some(me) = weak.upgrade() {
                me.settle_by_limit();
            }
        });
        inner.tasks.lock().unwrap().push(t);
        let client = Client { inner };
        // Latency traces: their time limits and their records' way to the hubs.
        let t = tokio::spawn(crate::trace::submit_records(client.downgrade()));
        client.inner.tasks.lock().unwrap().push(t);
        client
    }

    /// Closes every connection and stops reconnecting. Open views end with
    /// `client_shutdown`.
    pub fn shutdown(&self) {
        self.inner.forwards.stop_all("client_shutdown");
        let (conns, followed) = {
            let mut st = self.inner.st.lock().unwrap();
            st.stopped = true;
            let followed: Vec<(CommandId, MachineId)> = st.followed.drain().collect();
            st.views.clear();
            for c in st.cores.drain(..).filter_map(|c| c.upgrade()) {
                c.finish("client_shutdown", "the client was shut down");
            }
            let conns: Vec<Arc<Connection>> =
                st.hubs.iter_mut().filter_map(|h| h.conn.take()).collect();
            (conns, followed)
        };
        for t in self.inner.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        // The followed commands end here, not silently with their tasks.
        self.inner.emit(
            followed
                .into_iter()
                .map(|(id, machine)| Event::CommandUnconfirmed {
                    machine,
                    id,
                    reason: Unconfirmed::ClientStopped,
                })
                .collect(),
        );
        for c in conns {
            c.close();
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    pub fn hub_count(&self) -> usize {
        self.inner.st.lock().unwrap().hubs.len()
    }

    /// The live connection to hub `i`, if any.
    pub fn hub_connection(&self, i: usize) -> Option<Arc<Connection>> {
        self.inner.st.lock().unwrap().hubs.get(i)?.conn.clone()
    }

    /// Whether the initial discovery is over: every hub has answered once
    /// (sent its first machine list, or failed to connect or to list), or
    /// [`ClientOptions::discovery_limit`] has passed since the start. Routes
    /// are selected only from then on.
    pub fn discovery_settled(&self) -> bool {
        self.inner.st.lock().unwrap().settled
    }

    /// Waits until [`Client::discovery_settled`] (at most the discovery
    /// limit, plus scheduling; at once after [`Client::shutdown`]).
    pub async fn wait_discovery(&self) {
        let mut rx = self.subscribe();
        loop {
            {
                let st = self.inner.st.lock().unwrap();
                if st.settled || st.stopped {
                    return;
                }
            }
            tokio::select! {
                _ = rx.recv() => {}
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
    }

    /// Hub `i`'s invite gateway id, its link's counters as this client sees
    /// them (across reconnects) and whether it is connected (Network Debug).
    pub(crate) fn hub_net(
        &self,
        i: usize,
    ) -> Option<(
        String,
        Arc<yahui_protocol::network::Meter>,
        Option<Arc<Connection>>,
        Option<String>,
    )> {
        let st = self.inner.st.lock().unwrap();
        let h = st.hubs.get(i)?;
        Some((
            h.invite.gateway_id.clone(),
            h.meter.clone(),
            h.conn.clone(),
            h.last_error.clone(),
        ))
    }

    /// The network debug capsule's view of every hub slot and machine now
    /// (counters and the last probes; no I/O). See [`crate::probe`].
    pub fn net_links(&self) -> crate::probe::NetLinks {
        let st = self.inner.st.lock().unwrap();
        let slots = st
            .hubs
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let conn = h.conn.as_ref().filter(|c| !c.is_closed());
                let (rx, tx) = conn.map(|c| c.wire()).unwrap_or((0, 0));
                let (rx_total, tx_total) = h.wire.get();
                let mut rtt = h.rtt.clone();
                rtt.relay_heartbeat = conn
                    .and_then(|c| c.relay_leg())
                    .and_then(|l| l.last())
                    .map(crate::probe::Rtt::now);
                crate::probe::NetSlot {
                    index: i as u32,
                    gateway_id: h.invite.gateway_id.clone(),
                    machine_hub: !h.offers.is_empty(),
                    connected: conn.is_some(),
                    route: conn.map(|c| c.route().to_owned()),
                    address: conn.map(|c| c.address().to_owned()),
                    connected_for_ms: conn.map(|c| c.connected_for().as_millis() as u64),
                    down_for_ms: h.down_since.map(|t| t.elapsed().as_millis() as u64),
                    wire: crate::probe::WireBytes { rx, tx },
                    wire_total: crate::probe::WireBytes {
                        rx: rx_total,
                        tx: tx_total,
                    },
                    rtt,
                }
            })
            .collect();
        let machines = st
            .machines
            .iter()
            .zip(machine_names(&st.machines))
            .map(|(m, name)| {
                let route = m
                    .route
                    .and_then(|(h, g)| st.conn(h, g).map(|_| st.net_route(h, &m.id)));
                crate::probe::NetMachine {
                    machine_id: m.id.to_string(),
                    label: name,
                    reachable: route.is_some(),
                    via_hub: route
                        .as_ref()
                        .is_some_and(|r| r.kind == "via_hub" || r.kind == "relay_via_hub"),
                    route,
                    unreachable_for_ms: m.lost_at.map(|t| t.elapsed().as_millis() as u64),
                    rtt: m.rtt.clone(),
                }
            })
            .collect();
        crate::probe::NetLinks {
            taken_at_unix_ms: crate::probe::unix_ms(),
            slots,
            machines,
            last_event: st.net_seq,
        }
    }

    /// The route changes recorded after event `after` (oldest first; the
    /// oldest are dropped past [`crate::probe::EVENTS_KEPT`]).
    pub fn net_events(&self, after: u64) -> Vec<crate::probe::NetEvent> {
        let st = self.inner.st.lock().unwrap();
        st.net_events
            .iter()
            .filter(|e| e.seq > after)
            .cloned()
            .collect()
    }

    /// Hub slot `i`'s live connection.
    pub(crate) fn slot_conn(&self, i: usize) -> Option<Arc<Connection>> {
        let st = self.inner.st.lock().unwrap();
        st.hubs.get(i)?.conn.clone().filter(|c| !c.is_closed())
    }

    /// The selected route of `machine`: its hub slot and connection.
    pub(crate) fn machine_slot(&self, machine: &MachineId) -> Option<(usize, Arc<Connection>)> {
        let st = self.inner.st.lock().unwrap();
        let (h, g) = st.machines.iter().find(|m| &m.id == machine)?.route?;
        st.conn(h, g).map(|c| (h, c))
    }

    /// Keeps a probe's round trip (`which`: hub, machine or relay).
    pub(crate) fn net_record(
        &self,
        slot: usize,
        which: crate::probe::Probe,
        machine: Option<&MachineId>,
        rtt: Duration,
    ) {
        let mut st = self.inner.st.lock().unwrap();
        let r = crate::probe::Rtt::now(rtt);
        if let Some(h) = st.hubs.get_mut(slot) {
            match which {
                crate::probe::Probe::Hub => h.rtt.hub = Some(r.clone()),
                crate::probe::Probe::Machine => h.rtt.machine = Some(r.clone()),
                crate::probe::Probe::Relay => h.rtt.relay = Some(r.clone()),
            }
        }
        if let Some(m) = machine.and_then(|id| st.machines.iter_mut().find(|m| &m.id == id)) {
            m.rtt = Some(r);
        }
    }

    /// The route an invite's first address names (`local_socket` or `tls`).
    pub(crate) fn hub_route(&self, i: usize) -> &'static str {
        let st = self.inner.st.lock().unwrap();
        match st.hubs.get(i).and_then(|h| h.invite.addresses.first()) {
            Some(a) if crate::conn::local_socket(a).is_some() => "local_socket",
            _ => "tls",
        }
    }

    /// Hub `i`'s credential as it stands now: the stored one with the
    /// address list the hub last announced (the working address first).
    pub fn hub_invite(&self, i: usize) -> Option<Invite> {
        Some(self.inner.st.lock().unwrap().hubs.get(i)?.invite.clone())
    }

    /// Every hub credential in use (retired machine hubs left out): what
    /// the app keeps, so the phone reaches machines directly even when the
    /// Mac is away.
    pub fn hub_invites(&self) -> Vec<Invite> {
        self.inner
            .st
            .lock()
            .unwrap()
            .hubs
            .iter()
            .filter(|h| !h.disabled)
            .map(|h| h.invite.clone())
            .collect()
    }

    /// Renames this device on hub `i` (the hub it paired with; its machines
    /// get the new name with the next registry copy).
    pub async fn rename_this_device(&self, i: usize, name: &str) -> Result<(), CallError> {
        let conn = self
            .hub_connection(i)
            .filter(|c| !c.is_closed())
            .ok_or(CallError::Closed)?;
        conn.request(
            yahui_protocol::pairing::DEVICE_RENAME,
            json!({ "name": name }),
        )
        .await
        .map(|_| ())
    }

    /// Hub `i` is a machine's own hub its manager no longer offers.
    pub fn hub_retired(&self, i: usize) -> bool {
        self.inner
            .st
            .lock()
            .unwrap()
            .hubs
            .get(i)
            .is_some_and(|h| h.disabled)
    }

    /// The address hub `i` is connected through now (its route), if any.
    pub fn hub_address(&self, i: usize) -> Option<String> {
        let st = self.inner.st.lock().unwrap();
        let c = st.hubs.get(i)?.conn.as_ref()?;
        (!c.is_closed()).then(|| c.address().to_owned())
    }

    /// The business code of hub `i`'s last refusal (`device_revoked`,
    /// `unauthorized`) until it accepts this device again.
    pub fn hub_refusal(&self, i: usize) -> Option<String> {
        self.inner.st.lock().unwrap().hubs.get(i)?.refusal.clone()
    }

    /// The device's network changed (Wi-Fi joined or left, VPN up or
    /// down), or the app is back in the foreground (its connections may
    /// have died while it was suspended): hubs that are not connected are
    /// dialled again at once (no backoff wait), and each connected hub is
    /// pinged; one that does not answer within `probe` is dropped and
    /// re-dialled on whatever address works now.
    pub fn network_changed(&self, probe: Duration) {
        let hubs: Vec<(Option<Arc<Connection>>, Arc<tokio::sync::Notify>)> = {
            let st = self.inner.st.lock().unwrap();
            if st.stopped {
                return;
            }
            st.hubs
                .iter()
                .map(|h| (h.conn.clone(), h.kick.clone()))
                .collect()
        };
        for (conn, kick) in hubs {
            kick.notify_one();
            if let Some(conn) = conn.filter(|c| !c.is_closed()) {
                if crate::conn::local_socket(conn.address()).is_some() {
                    continue;
                }
                tokio::spawn(async move {
                    let ping = conn.request(yahui_protocol::pairing::HUB_PING, json!({}));
                    if !matches!(tokio::time::timeout(probe, ping).await, Ok(Ok(_))) {
                        info!(
                            address = conn.address(),
                            "hub did not answer after a network change; reconnecting"
                        );
                        conn.close();
                    }
                });
            }
        }
    }

    pub fn hub_error(&self, i: usize) -> Option<String> {
        self.inner
            .st
            .lock()
            .unwrap()
            .hubs
            .get(i)?
            .last_error
            .clone()
    }

    /// The merged machine list.
    pub fn machines(&self) -> Vec<MachineView> {
        let st = self.inner.st.lock().unwrap();
        st.machines
            .iter()
            .zip(machine_names(&st.machines))
            .map(|(m, name)| {
                let routes = st
                    .hubs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, h)| {
                        let x = h.machines.iter().find(|x| x.id == m.id)?;
                        let online = h.conn.as_ref().is_some_and(|c| !c.is_closed());
                        Some(RouteView {
                            hub: i,
                            gateway_id: h.invite.gateway_id.clone(),
                            hub_online: online,
                            connection: x.connection.clone(),
                            protocols: x.protocols.clone(),
                            upgrade_required: x.upgrade_required.clone(),
                            gateway_version: x.gateway_version.clone(),
                            hub_key: x
                                .extra
                                .get("hub_key")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned),
                            activity: x
                                .extra
                                .get("activity")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned),
                            last_error: x.last_error.as_ref().map(|e| e.message.clone()),
                            kind: st.route_kind(i, &m.id),
                            address: h
                                .conn
                                .as_ref()
                                .filter(|c| !c.is_closed())
                                .map(|c| c.address().to_owned()),
                            group_writes: h.group_writes,
                        })
                    })
                    .collect();
                MachineView {
                    id: m.id.clone(),
                    label: m.label.clone(),
                    herdr_name: m.herdr_name.clone(),
                    name,
                    reachable: m.route.is_some(),
                    selected_hub: m.route.map(|r| r.0),
                    route: m.route.map(|r| st.route_kind(r.0, &m.id)),
                    routes,
                }
            })
            .collect()
    }

    pub fn machine(&self, id: &MachineId) -> Option<MachineView> {
        self.machines().into_iter().find(|m| &m.id == id)
    }

    /// The links of every connected hub that never reached their source,
    /// in hub order ([`UnresolvedView`]).
    pub fn unresolved(&self) -> Vec<UnresolvedView> {
        let st = self.inner.st.lock().unwrap();
        st.hubs
            .iter()
            .enumerate()
            .flat_map(|(i, h)| h.unresolved.iter().map(move |u| unresolved_view(i, u)))
            .collect()
    }

    /// A machine by id, else by its name, Herdr name or label, in that
    /// order: the first of these that some machine has decides, and only
    /// one machine may have it.
    pub fn resolve_machine(&self, s: &str) -> Option<MachineId> {
        let ms = self.machines();
        if let Some(m) = ms.iter().find(|m| m.id.as_str() == s) {
            return Some(m.id.clone());
        }
        // None: no machine has it; Some(None): several do.
        let only = |has: fn(&MachineView, &str) -> bool| {
            let mut hits = ms.iter().filter(|m| has(m, s));
            let first = hits.next()?;
            Some(hits.next().is_none().then(|| first.id.clone()))
        };
        only(|m, s| m.name == s)
            .or_else(|| only(|m, s| m.herdr_name.as_deref() == Some(s)))
            .or_else(|| only(|m, s| m.label == s))
            .flatten()
    }

    /// The user removed `machine` from its hub (the Mac app's Remove…): it
    /// leaves the list as soon as no hub lists it, instead of staying as
    /// unreachable, like a machine that disappears on its own.
    pub fn forget_machine(&self, machine: &MachineId) {
        self.inner.forwards.stop_machine(machine, "machine_removed");
        if self.inner.usage.lock().unwrap().forget(machine) {
            self.inner.emit(vec![Event::UsageChanged]);
        }
        {
            let mut st = self.inner.st.lock().unwrap();
            if !st.machines.iter().any(|m| &m.id == machine) {
                return;
            }
            st.forgotten.insert(machine.clone());
            st.drop_forgotten();
            // What the device kept of it goes now (01.01 §6.5).
            if st.kept.remove_machine(machine) {
                self.inner.kept_kick.notify_one();
            }
        }
        self.inner.emit(vec![Event::MachinesChanged]);
        // Its groups store goes with it once no hub lists it.
        self.inner.kick();
    }

    /// Starts keeping the catalog of `machine`.
    pub fn watch_catalog(&self, machine: &MachineId) {
        let mut st = self.inner.st.lock().unwrap();
        if !st.machines.iter().any(|m| &m.id == machine) {
            st.machines.push(MEntry::new(machine.clone(), machine.to_string()));
        }
        let seed = st.kept_track(machine);
        let m = st.machines.iter_mut().find(|m| &m.id == machine).unwrap();
        if m.track.is_none() {
            m.track = Some(seed);
        }
        drop(st);
        self.inner.kick();
    }

    /// Stops keeping the catalog of `machine` and closes its watch.
    pub fn unwatch_catalog(&self, machine: &MachineId) {
        let close = {
            let mut st = self.inner.st.lock().unwrap();
            let Some(i) = st.machines.iter().position(|m| &m.id == machine) else {
                return;
            };
            let w = st.machines[i].track.take().and_then(|t| t.watch);
            w.and_then(|w| st.conn(w.hub, w.gen).map(|c| (c, w.id)))
        };
        if let Some((conn, id)) = close {
            tokio::spawn(async move {
                let _ = conn.request("watch.close", json!({"watch_id": id})).await;
            });
        }
    }

    pub fn catalog(&self, machine: &MachineId) -> Option<CatalogView> {
        let st = self.inner.st.lock().unwrap();
        let m = st.machines.iter().find(|m| &m.id == machine)?;
        let t = m.track.as_ref()?;
        Some(CatalogView {
            state: CatalogState::clone(t.state.as_ref()?),
            hub: t.state_hub,
            stale: t.watch.is_none(),
            held: st.held(m, t),
        })
    }

    /// The kept catalog of `machine` without copying it: the state as of
    /// now (later patches make a new one), the hub, whether it is stale.
    pub fn catalog_shared(&self, machine: &MachineId) -> Option<SharedCatalog> {
        let st = self.inner.st.lock().unwrap();
        let m = st.machines.iter().find(|m| &m.id == machine)?;
        let t = m.track.as_ref()?;
        Some(SharedCatalog {
            state: t.state.clone()?,
            hub: t.state_hub,
            stale: t.watch.is_none(),
            held: st.held(m, t),
        })
    }

    /// Keeps the Workspace Groups of every machine that speaks `groups`:
    /// a `groups.watch` on each such machine's selected route, from now on
    /// (idempotent). Changes come as [`Event::GroupsChanged`].
    pub fn watch_groups(&self) {
        {
            let mut st = self.inner.st.lock().unwrap();
            if st.groups_on {
                return;
            }
            st.groups_on = true;
        }
        self.inner.kick();
    }

    /// Watches account usage on every machine whose selected route speaks
    /// `account_usage`, from now on (idempotent). Changes come as
    /// [`Event::AccountUsageChanged`].
    pub fn watch_account_usage(&self) {
        {
            let mut st = self.inner.st.lock().unwrap();
            if st.account_usage_on {
                return;
            }
            st.account_usage_on = true;
        }
        self.inner.kick();
    }

    /// Account usage as the client shows it ([`crate::account_usage`]).
    pub fn account_usage(&self) -> crate::account_usage::AccountUsageSnapshot {
        let st = self.inner.st.lock().unwrap();
        let b = &st.account_usage;
        crate::account_usage::AccountUsageSnapshot {
            settings: b.newest(),
            agents: b.agents(),
            machines: b.machines(),
            latest_tool_version: b.latest_tool_version(),
            writable: st
                .hubs
                .iter()
                .any(|h| h.usage_writes && h.conn.as_ref().is_some_and(|c| !c.is_closed())),
        }
    }

    /// Writes the newest account usage settings changed by `edit` (a new
    /// revision): taken as the client's own copy at once and written to
    /// every reachable machine whose copy is older, now and whenever one
    /// comes back with an older copy. What the sources do arrives in their
    /// watches. Refused `invalid_settings` when the result fails
    /// validation, `forbidden` when no hub this client is connected to
    /// takes writes (a read device).
    pub fn account_usage_configure(
        &self,
        edit: impl FnOnce(&mut yahui_protocol::account_usage::UsageSettings),
    ) -> Result<yahui_protocol::account_usage::UsageSettings, yahui_protocol::ApiError> {
        let settings = {
            let mut st = self.inner.st.lock().unwrap();
            let writable = st
                .hubs
                .iter()
                .any(|h| h.usage_writes && h.conn.as_ref().is_some_and(|c| !c.is_closed()));
            if !writable {
                return Err(yahui_protocol::ApiError::new(
                    yahui_protocol::error::ApiErrorCode::Forbidden,
                    "no connected hub takes account usage writes from this device",
                    yahui_protocol::error::Retry::Never,
                ));
            }
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let s = st.account_usage.next_settings(now_ms, edit);
            s.validate()?;
            st.account_usage.adopt(s.clone());
            s
        };
        self.inner.emit(vec![Event::AccountUsageChanged]);
        Ok(settings)
    }

    /// Assigns `agent`'s account usage to `machine` (`None`: read nowhere)
    /// at `interval_s` (`None`: the assignment's interval, or the default
    /// for a new one). See [`Client::account_usage_configure`].
    pub fn account_usage_assign(
        &self,
        agent: &str,
        machine: Option<&MachineId>,
        interval_s: Option<u32>,
    ) -> Result<yahui_protocol::account_usage::UsageSettings, yahui_protocol::ApiError> {
        self.account_usage_configure(|s| crate::account_usage::assign(s, agent, machine, interval_s))
    }

    /// Sets the tokscale version every source runs (the user's Update).
    /// See [`Client::account_usage_configure`].
    pub fn account_usage_set_tool_version(
        &self,
        version: &str,
    ) -> Result<yahui_protocol::account_usage::UsageSettings, yahui_protocol::ApiError> {
        self.account_usage_configure(|s| s.tool_version = Some(version.to_owned()))
    }

    /// `account_usage.check` on every machine an agent is assigned to that
    /// a control device's route reaches now (Check Now). Returns how many
    /// were asked; [`crate::groups::NO_ROUTE`] when none was; the first
    /// refusal when every machine refused.
    pub async fn account_usage_check(&self) -> Result<u32, yahui_protocol::ApiError> {
        let targets: Vec<(MachineId, Arc<Connection>)> = {
            let st = self.inner.st.lock().unwrap();
            let mut machines: Vec<MachineId> = st
                .account_usage
                .newest()
                .agents
                .into_iter()
                .map(|a| a.machine_id)
                .collect();
            machines.sort();
            machines.dedup();
            machines
                .into_iter()
                .filter_map(|m| {
                    let (h, g) = st.machines.iter().find(|x| x.id == m)?.route?;
                    if !st.hubs[h].usage_writes || !st.side_ok(h, &m, Side::AccountUsage) {
                        return None;
                    }
                    Some((m, st.conn(h, g)?))
                })
                .collect()
        };
        let Some((first, _)) = targets.first() else {
            return Err(yahui_protocol::ApiError::new(
                crate::groups::NO_ROUTE,
                "no assigned machine is reachable",
                yahui_protocol::error::Retry::Safe,
            ));
        };
        let first = first.clone();
        let calls: Vec<_> = targets
            .into_iter()
            .map(|(m, conn)| {
                tokio::spawn(async move {
                    conn.request(
                        yahui_protocol::account_usage::ACCOUNT_USAGE_CHECK,
                        json!({"machine_id": m}),
                    )
                    .await
                    .map_err(crate::groups::write_error)
                })
            })
            .collect();
        let mut results = Vec::new();
        for c in calls {
            results.push(c.await.unwrap_or_else(|e| {
                Err(yahui_protocol::ApiError::new(
                    "internal",
                    e.to_string(),
                    yahui_protocol::error::Retry::Never,
                ))
            }));
        }
        let asked = results.iter().filter(|r| r.is_ok()).count() as u32;
        if asked == 0 {
            let e = results.into_iter().find_map(Result::err);
            return Err(e.unwrap_or_else(|| crate::groups::no_route(&first)));
        }
        Ok(asked)
    }

    /// The last snapshot of every store this client heard from (or read
    /// from the cache file), with each store's state.
    pub fn groups(&self) -> Vec<crate::groups::GroupStore> {
        self.inner.st.lock().unwrap().groups.stores().to_vec()
    }

    /// A groups write to `store` over its selected route. The kept groups
    /// do not change here: the store's next snapshot changes them.
    async fn groups_write(
        &self,
        store: &MachineId,
        (method, params): crate::groups::GroupsRequest,
    ) -> Result<Revision, yahui_protocol::ApiError> {
        let conn = self
            .route_conn(store)
            .ok_or_else(|| crate::groups::no_route(store))?;
        let v = conn
            .request(method, params)
            .await
            .map_err(crate::groups::write_error)?;
        serde_json::from_value::<yahui_protocol::groups::GroupsWriteResult>(v)
            .map(|r| r.revision)
            .map_err(|e| {
                yahui_protocol::ApiError::new(
                    "internal",
                    format!("undecodable {method} result: {e}"),
                    yahui_protocol::error::Retry::Never,
                )
            })
    }

    /// Makes a group named `name` holding `members` on `store` and returns
    /// its new id (made here). Errors are the protocol's reason codes
    /// (`invalid_name` before anything is sent; `no_route` when no hub
    /// reaches the store).
    pub async fn groups_create(
        &self,
        store: &MachineId,
        name: &str,
        members: &[yahui_protocol::groups::GroupMember],
    ) -> Result<yahui_protocol::groups::GroupId, yahui_protocol::ApiError> {
        let id = yahui_protocol::groups::new_group_id();
        let req = crate::groups::create_request(store, &id, name, members)?;
        self.groups_write(store, req).await?;
        Ok(id)
    }

    /// Renames group `group_id` of `store`.
    pub async fn groups_rename(
        &self,
        store: &MachineId,
        group_id: &yahui_protocol::groups::GroupId,
        name: &str,
    ) -> Result<(), yahui_protocol::ApiError> {
        let req = crate::groups::rename_request(store, group_id, name)?;
        self.groups_write(store, req).await.map(|_| ())
    }

    /// Deletes group `group_id` of `store` (its members' workspaces are
    /// not touched).
    pub async fn groups_delete(
        &self,
        store: &MachineId,
        group_id: &yahui_protocol::groups::GroupId,
    ) -> Result<(), yahui_protocol::ApiError> {
        self.groups_write(store, crate::groups::delete_request(store, group_id))
            .await
            .map(|_| ())
    }

    /// Adds workspace `member` to group `group_id` of `store`.
    pub async fn groups_add_member(
        &self,
        store: &MachineId,
        group_id: &yahui_protocol::groups::GroupId,
        member: &yahui_protocol::groups::GroupMember,
    ) -> Result<(), yahui_protocol::ApiError> {
        self.groups_write(store, crate::groups::add_member_request(store, group_id, member))
            .await
            .map(|_| ())
    }

    /// Removes `members` from group `group_id` of `store` in one change.
    pub async fn groups_remove_members(
        &self,
        store: &MachineId,
        group_id: &yahui_protocol::groups::GroupId,
        members: &[yahui_protocol::groups::GroupMember],
    ) -> Result<(), yahui_protocol::ApiError> {
        self.groups_write(
            store,
            crate::groups::remove_members_request(store, group_id, members),
        )
        .await
        .map(|_| ())
    }

    /// Waits until `f` returns `Some`, re-checking after every event.
    pub async fn wait_for<T>(
        &self,
        timeout: Duration,
        mut f: impl FnMut(&Client) -> Option<T>,
    ) -> Option<T> {
        let mut rx = self.subscribe();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(v) = f(self) {
                return Some(v);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return None;
            }
            let tick = (deadline - now).min(Duration::from_millis(50));
            tokio::select! {
                _ = rx.recv() => {}
                _ = tokio::time::sleep(tick) => {}
            }
        }
    }

    /// Connections that reach `machine`, the selected route first.
    fn routes_of(&self, machine: &MachineId) -> Vec<(usize, Arc<Connection>)> {
        self.inner.st.lock().unwrap().routes(machine)
    }

    /// The latency tracer of this client ([`crate::trace`]): the Latency
    /// debug switch and the traces of user actions.
    pub fn tracer(&self) -> &crate::trace::Tracer {
        &self.inner.opts.connect.tracer
    }

    pub(crate) fn agent_routes(&self) -> &Mutex<crate::agent::AgentRoutes> {
        &self.inner.agent_routes
    }

    pub(crate) fn agent_order(&self) -> &crate::agent::WatchOrder {
        &self.inner.agent_order
    }

    pub(crate) fn kept_watches(&self) -> &Mutex<crate::agent::KeptWatches> {
        &self.inner.kept_watches
    }

    /// Writes the kept state soon ([`Inner::save_kept`]).
    pub(crate) fn kick_kept(&self) {
        self.inner.kept_kick.notify_one();
    }

    /// What was kept of a conversation ([`crate::kept`]), if anything.
    pub(crate) fn kept_conversation(&self, machine: &MachineId, conversation: &str) -> Option<crate::kept::KeptConversation> {
        self.inner.st.lock().unwrap().kept.conversation(machine, conversation).cloned()
    }

    /// The titles of the conversations this device kept (machine,
    /// conversation id, title).
    pub(crate) fn kept_titles(&self) -> Vec<(MachineId, String, String)> {
        let st = self.inner.st.lock().unwrap();
        st.kept
            .conversations()
            .iter()
            .filter_map(|k| Some((k.machine_id.clone(), k.conversation_id.clone(), k.snapshot.info.title.clone()?)))
            .collect()
    }

    /// The conversation's reading place (the place, its item): this run's,
    /// else the one kept.
    pub(crate) fn kept_place(&self, machine: &MachineId, conversation: &str) -> (Option<String>, Option<yahui_protocol::agent::ItemId>) {
        let st = self.inner.st.lock().unwrap();
        match st.places.get(&(machine.clone(), conversation.to_owned())) {
            Some((p, a)) => (Some(p.clone()), a.clone()),
            None => st.kept.conversation(machine, conversation).map(|c| (c.place.clone(), c.anchor.clone())).unwrap_or_default(),
        }
    }

    /// The conversation's live watch answered with `cache_epoch`: what was
    /// kept of another epoch goes.
    pub(crate) fn kept_conversation_epoch(&self, machine: &MachineId, conversation: &str, cache_epoch: &str) {
        if self.inner.st.lock().unwrap().kept.conversation_epoch(machine, conversation, cache_epoch) {
            self.kick_kept();
        }
    }

    /// Where the user reads conversation `conversation` of `machine` now:
    /// `place` in the app's own form (given back by [`Client::reading_place`],
    /// in this run and after a restart), `anchor` the item it is in (`None`:
    /// the end). The conversation's kept items are the ones around it.
    pub fn set_reading_place(&self, machine: &MachineId, conversation: &str, place: String, anchor: Option<yahui_protocol::agent::ItemId>) {
        let key = (machine.clone(), conversation.to_owned());
        let v = (place, anchor);
        {
            let mut st = self.inner.st.lock().unwrap();
            if st.places.get(&key) == Some(&v) {
                return;
            }
            st.places.insert(key, v);
        }
        self.inner.kept_watches.lock().unwrap().touch(machine, conversation);
        self.kick_kept();
    }

    /// The last reading place told for the conversation, in this run or (kept
    /// on this device) in an earlier one; `None`: none.
    pub fn reading_place(&self, machine: &MachineId, conversation: &str) -> Option<String> {
        let st = self.inner.st.lock().unwrap();
        if let Some((p, _)) = st.places.get(&(machine.clone(), conversation.to_owned())) {
            return Some(p.clone());
        }
        st.kept.conversation(machine, conversation).and_then(|c| c.place.clone())
    }

    /// The newest rate-limit reading of every provider (an agent kind on
    /// one machine) any watched conversation gave, except the agent kinds
    /// with an account usage assignment (their meters come from
    /// [`Client::account_usage`]). Changes come as [`Event::UsageChanged`]
    /// (and an assignment's as [`Event::AccountUsageChanged`]).
    pub fn usage(&self) -> Vec<crate::usage::ProviderUsage> {
        let assigned = self.inner.st.lock().unwrap().account_usage.assigned_kinds();
        crate::usage::without_kinds(self.inner.usage.lock().unwrap().list(), &assigned)
    }

    /// A watched conversation's rate limits ([`crate::usage::reading`]);
    /// [`Event::UsageChanged`] when the book changed.
    pub(crate) fn offer_usage(
        &self,
        machine: &MachineId,
        agent: &str,
        account: Option<&str>,
        windows: &[yahui_protocol::agent::RateLimitWindow],
    ) {
        let changed = self
            .inner
            .usage
            .lock()
            .unwrap()
            .offer(machine, agent, account, windows);
        if changed {
            self.inner.emit(vec![Event::UsageChanged]);
        }
    }

    pub(crate) fn forwards_state(&self) -> &crate::forward::Forwards {
        &self.inner.forwards
    }

    pub(crate) fn media_streams(&self) -> &std::sync::atomic::AtomicUsize {
        &self.inner.media_streams
    }

    pub(crate) fn downgrade(&self) -> WeakClient {
        WeakClient(Arc::downgrade(&self.inner))
    }

    /// The connection of `machine`'s selected route.
    pub fn route_conn(&self, machine: &MachineId) -> Option<Arc<Connection>> {
        self.routes_of(machine).into_iter().next().map(|(_, c)| c)
    }

    /// A request about `machine` over its selected route.
    pub async fn call(
        &self,
        machine: &MachineId,
        method: &str,
        params: Value,
    ) -> Result<Value, CallError> {
        let Some((_, conn)) = self.routes_of(machine).into_iter().next() else {
            return Err(CallError::Closed);
        };
        conn.request(method, params).await
    }

    /// Optional host resources; a source predating this RPC returns None.
    pub async fn machine_resources(
        &self, machine: &MachineId,
    ) -> Result<Option<yahui_protocol::resources::MachineResources>, CallError> {
        let conn = self.route_conn(machine).ok_or(CallError::Closed)?;
        match conn.request_within(
            yahui_protocol::resources::MACHINE_RESOURCES,
            json!({"machine_id": machine}), Duration::from_secs(3),
        ).await {
            Ok(value) => serde_json::from_value(value).map(Some).map_err(|e| CallError::Rpc(
                yahui_protocol::jsonrpc::RpcError {
                    code: -32603, message: format!("invalid resource snapshot: {e}"), data: None,
                }
            )),
            Err(CallError::Rpc(e)) if e.code == yahui_protocol::jsonrpc::METHOD_NOT_FOUND => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Opens a terminal view of `target` on `machine` over its selected
    /// route (the runtime epoch comes from the kept catalog, watched if
    /// needed) at `cols` x `rows` with the client's `theme`. See
    /// [`crate::terminal`].
    pub async fn open_view(
        &self,
        machine: &MachineId,
        target: Target,
        cols: u16,
        rows: u16,
        theme: Theme,
        timeout: Duration,
    ) -> Result<View, ViewError> {
        self.open_view_with(
            machine,
            target,
            ViewSize::new(cols, rows),
            theme,
            timeout,
            ViewOptions::default(),
        )
        .await
    }

    /// [`Client::open_view`] with [`ViewOptions`] (e.g. without screens)
    /// and each terminal's own size besides the whole view's
    /// ([`ViewSize::terminals`]: used by a view that says
    /// `terminal_sizes`, ignored by others).
    pub async fn open_view_with(
        &self,
        machine: &MachineId,
        target: Target,
        size: ViewSize,
        theme: Theme,
        timeout: Duration,
        opts: ViewOptions,
    ) -> Result<View, ViewError> {
        self.watch_catalog(machine);
        let ready = self
            .wait_for(timeout, |c| match c.inner.resolve_open(machine, &target) {
                Resolve::Ready(r) => Some(r),
                _ => None,
            })
            .await;
        let (epoch, hub, gen, conn) = match ready {
            Some(r) => r,
            None => {
                return Err(match self.inner.resolve_open(machine, &target) {
                    Resolve::NoRoute => ViewError::NoRoute(machine.clone()),
                    _ => ViewError::Other(format!(
                        "{target:?} is not in the catalog of machine {machine}"
                    )),
                })
            }
        };
        let open = open_request(&conn, machine, &target, &epoch, &size, &theme)
            .await
            .map_err(ViewError::Refused)?;
        let core = ViewCore::new(
            machine.clone(),
            target,
            opts,
            Arc::downgrade(&self.inner),
            open.mode.clone(),
            size,
            theme,
        );
        let view = View::new(core.clone(), &open);
        let view_id = open.view_id.0.clone();
        if !self.inner.install_view(&core, open, hub, gen, conn, false) {
            // The route moved while opening: the view would never see events.
            drop(view);
            return Err(ViewError::Closed {
                code: "route_changed".into(),
                message: "the machine's route moved while the view was opening".into(),
            });
        }
        info!(machine = %machine, hub, view = %view_id, mode = %view.mode(), "terminal view opened");
        Ok(view)
    }

    pub async fn worktrees(
        &self,
        machine: &MachineId,
        runtime: &RuntimeId,
        workspace: &WorkspaceId,
    ) -> Result<WorktreeListResult, CallError> {
        let v = self
            .call(
                machine,
                "worktree.list",
                json!({"machine_id": machine, "runtime_id": runtime, "workspace_id": workspace}),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| {
            CallError::Rpc(yahui_protocol::jsonrpc::RpcError {
                code: -32603,
                message: e.to_string(),
                data: None,
            })
        })
    }

    pub async fn command_get(
        &self,
        machine: &MachineId,
        id: &CommandId,
    ) -> Result<Command, CallError> {
        let v = self
            .call(
                machine,
                "command.get",
                json!({"machine_id": machine, "command_id": id}),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| {
            CallError::Rpc(yahui_protocol::jsonrpc::RpcError {
                code: -32603,
                message: e.to_string(),
                data: None,
            })
        })
    }

    /// `command.resolve`: the user let go of a command whose outcome is
    /// unknown (a `launch.send` of a launch, for one); the terminal it held
    /// takes input again. Nothing is resent. The result is the record.
    pub async fn command_resolve(
        &self,
        machine: &MachineId,
        id: &CommandId,
    ) -> Result<Command, CallError> {
        let v = self
            .call(
                machine,
                yahui_protocol::methods::COMMAND_RESOLVE,
                json!({"machine_id": machine, "command_id": id}),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| {
            CallError::Rpc(yahui_protocol::jsonrpc::RpcError {
                code: -32603,
                message: e.to_string(),
                data: None,
            })
        })
    }

    /// Submits a management command to a runtime of `machine`, with the
    /// runtime epoch from the kept catalog (watched if needed).
    pub async fn submit(
        &self,
        machine: &MachineId,
        runtime: &RuntimeId,
        command: ManagementCommand,
        timeout: Duration,
    ) -> Result<SubmitOutcome, SubmitError> {
        self.watch_catalog(machine);
        let epoch = self
            .wait_for(timeout, |c| {
                c.catalog(machine)?
                    .state
                    .runtime(runtime.as_str())
                    .map(|r| r.epoch.clone())
            })
            .await
            .ok_or_else(|| SubmitError::Other(format!("runtime {runtime} not in the catalog")))?;
        let params = ManagementSubmission {
            machine_id: machine.clone(),
            command_id: new_command_id(),
            runtime_id: runtime.clone(),
            runtime_epoch: epoch,
            command,
        }
        .to_params();
        self.submit_params(params, timeout).await
    }

    /// Follows a command of `machine` until it has an outcome, then emits
    /// exactly one of [`Event::CommandResolved`] (a final record: submitted,
    /// failed, or the source's own `outcome_unknown`) or
    /// [`Event::CommandUnconfirmed`] (the client could not confirm it).
    /// Driven by the protocol's `command.updated` push (the source sends it
    /// to the connection that submitted the command, the hub relays it);
    /// since a push is lost when that link or route goes away or the source
    /// restarts, `command.get` is asked as well: at once when the machine's
    /// route changes or this receiver lagged, and otherwise after
    /// [`ClientOptions::follow_steps`] (5 s, 15 s, 45 s, then every 60 s).
    /// It ends unconfirmed after [`FOLLOW_MISSES`] `command_not_found`
    /// answers in a row, when [`ClientOptions::follow_limit`] passes (wall
    /// time), when the machine is removed or the client shuts down; an
    /// unconfirmed end also re-reads the machine's catalog. Called by
    /// [`Client::submit_params`] when it returns [`SubmitError::Timeout`]; a
    /// second call for the same id is a no-op (the first one's outcome
    /// covers it).
    pub fn follow_command(&self, machine: &MachineId, id: &CommandId) {
        {
            let mut st = self.inner.st.lock().unwrap();
            if st.followed.contains_key(id) {
                return;
            }
            if st.stopped {
                drop(st);
                self.inner.emit(vec![Event::CommandUnconfirmed {
                    machine: machine.clone(),
                    id: id.clone(),
                    reason: Unconfirmed::ClientStopped,
                }]);
                return;
            }
            st.followed.insert(id.clone(), machine.clone());
        }
        let weak = Arc::downgrade(&self.inner);
        let mut events = self.subscribe();
        let steps = if self.inner.opts.follow_steps.is_empty() {
            FOLLOW_STEPS.to_vec()
        } else {
            self.inner.opts.follow_steps.clone()
        };
        let deadline = tokio::time::Instant::now() + self.inner.opts.follow_limit;
        let (machine, id) = (machine.clone(), id.clone());
        let task = tokio::spawn(async move {
            // Removed by the user: marked forgotten, or already dropped.
            let removed = |inner: &Inner| {
                let st = inner.st.lock().unwrap();
                st.forgotten.contains(&machine) || !st.machines.iter().any(|m| m.id == machine)
            };
            let mut step = 0usize;
            let mut next = tokio::time::Instant::now() + steps[0];
            let mut not_found = 0;
            let outcome: Result<Command, Unconfirmed> = loop {
                let mut ask = false;
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => break Err(Unconfirmed::LimitPassed),
                    _ = tokio::time::sleep_until(next) => {
                        ask = true;
                        step += 1;
                        next = tokio::time::Instant::now() + steps[step.min(steps.len() - 1)];
                    }
                    e = events.recv() => match e {
                        Ok(Event::CommandUpdated { command })
                            if command.id == id && is_final(&command.state) => break Ok(*command),
                        Ok(Event::RouteChanged { machine: m, hub: Some(_) }) if m == machine => ask = true,
                        Ok(Event::MachinesChanged) => {
                            let Some(inner) = weak.upgrade() else { return };
                            if removed(&inner) {
                                break Err(Unconfirmed::MachineRemoved);
                            }
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(_)) => ask = true,
                        // The client is gone: nobody to tell.
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
                if !ask {
                    continue;
                }
                let Some(inner) = weak.upgrade() else { return };
                if removed(&inner) {
                    break Err(Unconfirmed::MachineRemoved);
                }
                let client = Client { inner };
                match tokio::time::timeout_at(deadline, client.command_get(&machine, &id)).await {
                    Err(_) => break Err(Unconfirmed::LimitPassed),
                    Ok(Ok(rec)) if is_final(&rec.state) => break Ok(rec),
                    Ok(Ok(_)) => not_found = 0,
                    Ok(Err(e)) if e.code().as_deref() == Some("command_not_found") => {
                        not_found += 1;
                        if not_found >= FOLLOW_MISSES {
                            break Err(Unconfirmed::SourceLost);
                        }
                    }
                    Ok(Err(e)) => debug!(command = %id, error = %e, "follow: command.get failed"),
                }
            };
            let Some(inner) = weak.upgrade() else { return };
            inner.end_followed(machine, id, outcome);
        });
        self.inner.tasks.lock().unwrap().push(task);
    }

    /// Commands [`Client::follow_command`] is following now.
    pub fn followed_commands(&self) -> Vec<CommandId> {
        self.inner
            .st
            .lock()
            .unwrap()
            .followed
            .keys()
            .cloned()
            .collect()
    }

    /// Submits once and waits for the final record; on an unknown outcome,
    /// queries the same command id through any hub that reaches the machine.
    pub async fn submit_params(
        &self,
        params: CommandSubmitParams,
        timeout: Duration,
    ) -> Result<SubmitOutcome, SubmitError> {
        let machine = params.machine_id.clone();
        let id = params.command_id.clone();
        let deadline = tokio::time::Instant::now() + timeout;
        let mut events = self.subscribe();
        let (hub, conn) = match self
            .wait_for(timeout, |c| c.routes_of(&machine).into_iter().next())
            .await
        {
            Some(r) => r,
            None => return Err(SubmitError::NoRoute(machine)),
        };
        info!(command = %id, kind = %params.kind, hub, "submitting");
        let mut last: Option<Command> = None;
        let mut acknowledged = false;
        // Route discovery, submission and polling share the caller's budget.
        // The connection's default RPC limit is much longer than a GUI send.
        match conn
            .request_within(
                "command.submit",
                serde_json::to_value(&params).unwrap(),
                deadline.saturating_duration_since(tokio::time::Instant::now()),
            )
            .await
        {
            Ok(v) => {
                let rec: Command = serde_json::from_value(v)
                    .map_err(|e| SubmitError::Other(format!("bad command record: {e}")))?;
                acknowledged = true;
                if is_final(&rec.state) {
                    return Ok(SubmitOutcome {
                        command: rec,
                        submitted_via: hub,
                        resolved_via: hub,
                    });
                }
                last = Some(rec);
            }
            Err(e) => {
                let code = e.code();
                let unknown = matches!(e, CallError::Closed | CallError::Timeout(_))
                    || matches!(code.as_deref(), Some("outcome_unknown" | "runtime_offline"));
                if !unknown {
                    return Err(SubmitError::Refused(e));
                }
                warn!(command = %id, error = %e, "submission outcome unknown; querying");
            }
        }
        // The outcome is not final or not known: wait for command.updated or
        // query the same id through any route. Never resubmit.
        let lost_at = tokio::time::Instant::now();
        loop {
            for (h, c) in self.routes_of(&machine) {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match c
                    .request_within(
                        "command.get",
                        json!({"machine_id": machine, "command_id": id}),
                        remaining,
                    )
                    .await
                {
                    Ok(v) => {
                        if let Ok(rec) = serde_json::from_value::<Command>(v) {
                            acknowledged = true;
                            if is_final(&rec.state) {
                                return Ok(SubmitOutcome {
                                    command: rec,
                                    submitted_via: hub,
                                    resolved_via: h,
                                });
                            }
                            last = Some(rec);
                        }
                        break;
                    }
                    Err(e) if e.code().as_deref() == Some("command_not_found") => {
                        // Give a submission still in flight elsewhere a moment.
                        if !acknowledged && lost_at.elapsed() > Duration::from_secs(3) {
                            return Err(SubmitError::NotDelivered(id));
                        }
                        break;
                    }
                    Err(e) => debug!(command = %id, hub = h, error = %e, "command.get failed"),
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                // Keep following it: the caller learns the outcome from
                // `Event::CommandResolved`.
                self.follow_command(&machine, &id);
                return Err(SubmitError::Timeout {
                    id,
                    last: last.map(Box::new),
                });
            }
            let wait = (deadline - now).min(self.inner.opts.command_poll);
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    _ = &mut sleep => break,
                    e = events.recv() => match e {
                        Ok(Event::CommandUpdated { command }) if command.id == id && is_final(&command.state) => {
                            let via = self.routes_of(&machine).first().map(|r| r.0).unwrap_or(hub);
                            return Ok(SubmitOutcome { command: *command, submitted_via: hub, resolved_via: via });
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for t in self.tasks.get_mut().unwrap().drain(..) {
            t.abort();
        }
        for h in &self.st.get_mut().unwrap().hubs {
            if let Some(c) = &h.conn {
                c.close();
            }
        }
    }
}

impl Inner {
    /// Emits the one outcome of a followed command, unless another path
    /// (shutdown) already ended it. An unconfirmed end re-reads the
    /// machine's catalog.
    fn end_followed(
        self: &Arc<Self>,
        machine: MachineId,
        id: CommandId,
        outcome: Result<Command, Unconfirmed>,
    ) {
        if self.st.lock().unwrap().followed.remove(&id).is_none() {
            return;
        }
        match outcome {
            Ok(command) => {
                info!(command = %id, state = %command.state, "followed command resolved");
                self.emit(vec![Event::CommandResolved {
                    machine,
                    command: Box::new(command),
                }]);
            }
            Err(reason) => {
                warn!(command = %id, reason = reason.as_str(), "followed command unconfirmed");
                self.emit(vec![Event::CommandUnconfirmed {
                    machine: machine.clone(),
                    id,
                    reason,
                }]);
                if reason != Unconfirmed::MachineRemoved {
                    self.resync_catalog(&machine, "a command could not be confirmed");
                }
            }
        }
    }

    /// Re-reads a kept catalog: drops its watch and watches again (the
    /// state stays visible, stale, until the new snapshot).
    fn resync_catalog(self: &Arc<Self>, machine: &MachineId, reason: &str) {
        let mut ev = Vec::new();
        let actions = {
            let mut st = self.st.lock().unwrap();
            if st.stopped {
                return;
            }
            let Some(i) = st.machines.iter().position(|m| &m.id == machine) else {
                return;
            };
            let Some(t) = st.machines[i].track.as_mut() else {
                return;
            };
            let watch = t.watch.take();
            t.retry_after = None;
            let mut actions = Vec::new();
            if let Some(w) = watch {
                if let Some(conn) = st.conn(w.hub, w.gen) {
                    actions.push(Action::Close {
                        conn,
                        watch_id: w.id,
                    });
                }
            }
            ev.push(Event::CatalogResync {
                machine: machine.clone(),
                reason: reason.to_owned(),
            });
            actions.extend(st.reconcile(self.opts.resync_retry, &mut ev));
            actions
        };
        self.emit(ev);
        self.run(actions);
    }

    fn emit(&self, ev: Vec<Event>) {
        let routes_moved = ev
            .iter()
            .any(|e| matches!(e, Event::RouteChanged { .. } | Event::HubConnected { .. }));
        let groups_moved = ev.iter().any(|e| matches!(e, Event::GroupsChanged { .. }));
        if groups_moved {
            self.save_groups();
        }
        let usage_moved = ev.iter().any(|e| matches!(e, Event::AccountUsageChanged));
        if usage_moved {
            self.save_account_usage();
        }
        if ev.iter().any(|e| {
            matches!(
                e,
                Event::MachinesChanged | Event::CatalogReset { .. } | Event::CatalogPatched { .. }
            )
        }) {
            self.kept_kick.notify_one();
        }
        for e in ev {
            let _ = self.events.send(e);
        }
        if routes_moved {
            self.report_routes();
        }
        if usage_moved || routes_moved {
            self.push_usage_settings();
        }
    }

    /// Rewrites the account usage cache file (if the app named one) when
    /// what it keeps changed.
    fn save_account_usage(&self) {
        let Some(path) = self.opts.account_usage_cache.as_deref() else {
            return;
        };
        let mut last = self.account_usage_save.lock().unwrap();
        let bytes = self.st.lock().unwrap().account_usage.to_cache();
        if *last == bytes {
            return;
        }
        match crate::account_usage::write_cache(path, &bytes) {
            Ok(()) => *last = bytes,
            Err(e) => warn!(error = %e, "account usage cache not written"),
        }
    }

    /// Writes the newest account usage settings to every reachable machine
    /// whose copy is older (once per revision while its watch lasts), over
    /// its selected route when that is a control device's.
    fn push_usage_settings(&self) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let writes: Vec<(MachineId, Arc<Connection>, yahui_protocol::account_usage::UsageSettings)> = {
            let mut st = self.st.lock().unwrap();
            if !st.account_usage_on {
                return;
            }
            let mut out = Vec::new();
            for (m, settings) in st.account_usage.stale() {
                let Some((h, g)) = st.machines.iter().find(|x| x.id == m).and_then(|x| x.route) else {
                    continue;
                };
                if !st.hubs[h].usage_writes {
                    continue;
                }
                let Some(conn) = st.conn(h, g) else { continue };
                st.account_usage.mark_sent(&m, &settings);
                out.push((m, conn, settings));
            }
            out
        };
        for (m, conn, settings) in writes {
            info!(machine = %m, revision = %settings.revision, "account usage settings brought up to date");
            rt.spawn(async move {
                let params = json!({"machine_id": m, "settings": settings});
                if let Err(e) = conn
                    .request(yahui_protocol::account_usage::ACCOUNT_USAGE_CONFIGURE, params)
                    .await
                {
                    warn!(machine = %m, error = %e, "account usage settings not written");
                }
            });
        }
    }

    /// Rewrites the kept state's file from the live state, when what it
    /// keeps changed (the file is written on a blocking thread).
    async fn save_kept(&self) {
        let Some(path) = self.opts.kept.clone() else {
            return;
        };
        let bytes = self.update_kept();
        if *self.kept_saved.lock().unwrap() == bytes {
            return;
        }
        let b = bytes.clone();
        match tokio::task::spawn_blocking(move || crate::kept::write(&path, &b)).await {
            Ok(Ok(())) => *self.kept_saved.lock().unwrap() = bytes,
            Ok(Err(e)) => warn!(error = %e, "kept state not written"),
            Err(e) => warn!(error = %e, "kept state not written"),
        }
    }

    /// The kept state from the live one (lists, catalogs, the changed
    /// conversations), as the file's bytes.
    fn update_kept(&self) -> Vec<u8> {
        // The watches' states are cut without the state's lock held (lock
        // order: a watch's state never waits for it), each around its
        // reading place: this run's, else the one kept.
        let places: std::collections::HashMap<_, _> = {
            let st = self.st.lock().unwrap();
            let kept = st
                .kept
                .conversations()
                .iter()
                .map(|c| ((c.machine_id.clone(), c.conversation_id.clone()), (c.place.clone(), c.anchor.clone())));
            let told = st.places.iter().map(|(k, (p, a))| (k.clone(), (Some(p.clone()), a.clone())));
            kept.chain(told).collect()
        };
        let cuts = self
            .kept_watches
            .lock()
            .unwrap()
            .cuts(|m, c| places.get(&(m.clone(), c.to_owned())).cloned().unwrap_or_default());
        let bytes = {
            let mut st = self.st.lock().unwrap();
            st.refresh_kept();
            for c in cuts {
                st.kept.put_conversation(c);
            }
            st.kept.to_bytes()
        };
        bytes
    }

    /// Rewrites the groups cache file (if the app named one) from the book
    /// as it is now.
    fn save_groups(&self) {
        let Some(path) = self.opts.groups_cache.as_deref() else {
            return;
        };
        let _g = self.groups_save.lock().unwrap();
        let book = self.st.lock().unwrap().groups.clone();
        if let Err(e) = crate::groups::save_cache(path, &book) {
            warn!(error = %e, "groups cache not written");
        }
    }

    /// Tells each hub paired directly (a manager) how this device reaches
    /// every machine now (`device.routes`), so the Mac's device list shows
    /// routes that do not pass through it. A hub keeps the last report it
    /// reads, so each report is written here, while the state it tells is
    /// held: reports reach a hub in the order they are made. Only the wait
    /// for the answer runs apart.
    fn report_routes(&self) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let answers: Vec<_> = {
            let st = self.st.lock().unwrap();
            let routes: Vec<Value> = st
                .machines
                .iter()
                .filter_map(|m| {
                    let (h, _) = m.route?;
                    let hub = &st.hubs[h];
                    Some(
                        json!({"machine_id": m.id, "route": st.route_kind(h, &m.id).as_str(),
                                "gateway_id": hub.invite.gateway_id,
                                "address": hub.conn.as_ref().map(|c| c.address().to_owned())}),
                    )
                })
                .collect();
            // Each Mac hears only about the machines it lists itself (a
            // device paired with two Macs does not tell one about the
            // other's machines).
            st.hubs
                .iter()
                .filter(|h| h.invite.manager.is_empty() && !h.invite.device_key.is_empty())
                .filter_map(|h| {
                    let c = h.conn.as_ref().filter(|c| !c.is_closed())?;
                    let mine: Vec<Value> = routes
                        .iter()
                        .filter(|r| h.machines.iter().any(|m| r["machine_id"] == json!(m.id)))
                        .cloned()
                        .collect();
                    Some(c.start_request_within(
                        yahui_protocol::pairing::DEVICE_ROUTES,
                        json!({"routes": mine}),
                        crate::conn::REQUEST_TIMEOUT,
                    ))
                })
                .collect()
        };
        for answer in answers {
            rt.spawn(async move {
                let _ = answer.await;
            });
        }
    }

    /// Re-evaluates routes and catalog watches.
    fn kick(self: &Arc<Self>) {
        let mut ev = Vec::new();
        let actions = {
            let mut st = self.st.lock().unwrap();
            if st.stopped {
                return;
            }
            st.reconcile(self.opts.resync_retry, &mut ev)
        };
        self.emit(ev);
        self.run(actions);
    }

    fn run(self: &Arc<Self>, actions: Vec<Action>) {
        for a in actions {
            match a {
                Action::Watch {
                    machine,
                    attempt,
                    hub,
                    gen,
                    conn,
                } => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        let r = conn
                            .request("catalog.watch", json!({"machine_id": machine}))
                            .await;
                        me.on_watch_result(&machine, attempt, hub, gen, &conn, r);
                    });
                }
                Action::WatchSide {
                    side,
                    machine,
                    attempt,
                    hub,
                    gen,
                    conn,
                } => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        let r = conn
                            .request(side.watch_method(), json!({"machine_id": machine}))
                            .await;
                        me.on_side_watch_result(side, &machine, attempt, hub, gen, &conn, r);
                    });
                }
                Action::Close { conn, watch_id } => {
                    tokio::spawn(async move {
                        let _ = conn
                            .request("watch.close", json!({"watch_id": watch_id}))
                            .await;
                    });
                }
                Action::CloseView { conn, view_id } => {
                    tokio::spawn(async move {
                        let _ = conn
                            .request("terminal.view.close", json!({"view_id": view_id}))
                            .await;
                    });
                }
                Action::Later(d) => {
                    let me = Arc::downgrade(self);
                    tokio::spawn(async move {
                        tokio::time::sleep(d).await;
                        if let Some(me) = me.upgrade() {
                            me.kick();
                        }
                    });
                }
            }
        }
    }

    fn on_watch_result(
        self: &Arc<Self>,
        machine: &MachineId,
        attempt: u64,
        hub: usize,
        gen: u64,
        conn: &Arc<Connection>,
        r: Result<Value, CallError>,
    ) {
        let mut ev = Vec::new();
        let mut actions = Vec::new();
        {
            let mut st = self.st.lock().unwrap();
            let Some(m) = st.machines.iter_mut().find(|m| &m.id == machine) else {
                return;
            };
            let current = m.route == Some((hub, gen));
            let Some(t) = m.track.as_mut() else {
                if let Ok(v) = &r {
                    if let Some(w) = v["watch_id"].as_str() {
                        actions.push(Action::Close {
                            conn: conn.clone(),
                            watch_id: w.to_owned(),
                        });
                    }
                }
                drop(st);
                self.run(actions);
                return;
            };
            if t.inflight != Some(attempt) || !current {
                if let Ok(v) = &r {
                    if let Some(w) = v["watch_id"].as_str() {
                        actions.push(Action::Close {
                            conn: conn.clone(),
                            watch_id: w.to_owned(),
                        });
                    }
                }
                if t.inflight == Some(attempt) {
                    t.inflight = None;
                }
            } else {
                t.inflight = None;
                let mut installed: Option<String> = None;
                match r.map(serde_json::from_value::<CatalogWatchResult>) {
                    Ok(Ok(res)) => match CatalogState::from_snapshot(res.snapshot) {
                        Ok(state) => {
                            info!(machine = %machine, hub, revision = %state.revision(), "catalog snapshot installed");
                            ev.push(Event::CatalogReset {
                                machine: machine.clone(),
                                hub,
                                revision: state.revision().clone(),
                            });
                            t.state = Some(Arc::new(state));
                            t.kept = false;
                            t.state_hub = hub;
                            t.cache_epoch = res.cache_epoch;
                            t.seq = 0;
                            t.retry_after = None;
                            t.watch = Some(WatchRef {
                                hub,
                                gen,
                                id: res.watch_id.to_string(),
                            });
                            installed = Some(res.watch_id.to_string());
                        }
                        Err(e) => {
                            warn!(machine = %machine, error = %e, "invalid catalog snapshot");
                            actions.push(Action::Close {
                                conn: conn.clone(),
                                watch_id: res.watch_id.to_string(),
                            });
                            ev.push(Event::CatalogResync {
                                machine: machine.clone(),
                                reason: format!("invalid snapshot: {e}"),
                            });
                        }
                    },
                    Ok(Err(e)) => warn!(machine = %machine, error = %e, "bad catalog.watch result"),
                    Err(e) => {
                        debug!(machine = %machine, error = %e, "catalog.watch failed");
                        ev.push(Event::CatalogResync {
                            machine: machine.clone(),
                            reason: e.to_string(),
                        });
                    }
                }
                // Its events that arrived before this answer was handled,
                // in order, before any later one (the lock is held).
                if let Some(id) = installed {
                    let (mine, rest): (VecDeque<_>, VecDeque<_>) =
                        std::mem::take(&mut st.early_events)
                            .into_iter()
                            .partition(|(h, g, e)| {
                                *h == hub && *g == gen && e["watch_id"] == id.as_str()
                            });
                    st.early_events = rest;
                    for (_, _, e) in mine {
                        Self::watch_event_locked(
                            &mut st,
                            self.opts.resync_retry,
                            hub,
                            gen,
                            e,
                            &mut ev,
                            &mut actions,
                        );
                    }
                }
            }
            actions.extend(st.reconcile(self.opts.resync_retry, &mut ev));
        }
        self.emit(ev);
        self.run(actions);
    }

    /// The answer of a `groups.watch` or `account_usage.watch`: installs
    /// the machine's snapshot when it is the attempt still wanted on the
    /// machine's current route.
    #[allow(clippy::too_many_arguments)]
    fn on_side_watch_result(
        self: &Arc<Self>,
        side: Side,
        machine: &MachineId,
        attempt: u64,
        hub: usize,
        gen: u64,
        conn: &Arc<Connection>,
        r: Result<Value, CallError>,
    ) {
        let mut ev = Vec::new();
        let mut actions = Vec::new();
        {
            let mut guard = self.st.lock().unwrap();
            let st = &mut *guard;
            let on = st.side_on(side);
            let Some(i) = st.machines.iter().position(|m| &m.id == machine) else {
                return;
            };
            let wanted = st.machines[i].route == Some((hub, gen)) && on;
            let g = st.machines[i].side_mut(side);
            if g.inflight != Some(attempt) || !wanted {
                if let Ok(v) = &r {
                    if let Some(w) = v["watch_id"].as_str() {
                        actions.push(Action::Close {
                            conn: conn.clone(),
                            watch_id: w.to_owned(),
                        });
                    }
                }
                if g.inflight == Some(attempt) {
                    g.inflight = None;
                }
            } else {
                g.inflight = None;
                // The snapshot's watch id, cache epoch and seq; it is
                // installed in the side's book.
                let installed: Result<(String, String, u64), String> = match (side, r) {
                    (_, Err(e)) => Err(e.to_string()),
                    (Side::Groups, Ok(v)) => match serde_json::from_value::<GroupsWatchResult>(v) {
                        Ok(res) => {
                            info!(machine = %machine, hub, revision = %res.revision, groups = res.groups.len(), "groups snapshot installed");
                            if st.groups.install(machine, &res.cache_epoch, res.revision, res.groups) {
                                ev.push(Event::GroupsChanged {
                                    machine: machine.clone(),
                                });
                            }
                            Ok((res.watch_id.to_string(), res.cache_epoch, res.seq.to_u64().unwrap_or(0)))
                        }
                        Err(e) => Err(format!("bad groups.watch result: {e}")),
                    },
                    (Side::AccountUsage, Ok(v)) => {
                        match serde_json::from_value::<AccountUsageWatchResult>(v) {
                            Ok(res) => {
                                info!(machine = %machine, hub, revision = %res.state.settings.revision, "account usage state installed");
                                if st.account_usage.install(machine, res.state, true) {
                                    ev.push(Event::AccountUsageChanged);
                                }
                                Ok((res.watch_id.to_string(), res.cache_epoch, res.seq.to_u64().unwrap_or(0)))
                            }
                            Err(e) => Err(format!("bad account_usage.watch result: {e}")),
                        }
                    }
                };
                let g = st.machines[i].side_mut(side);
                match installed {
                    Ok((id, cache_epoch, seq)) => {
                        g.cache_epoch = cache_epoch;
                        g.seq = seq;
                        g.retry_after = None;
                        g.watch = Some(WatchRef {
                            hub,
                            gen,
                            id: id.clone(),
                        });
                        // Its events that arrived before this answer, in order.
                        let (mine, rest): (VecDeque<_>, VecDeque<_>) =
                            std::mem::take(&mut st.early_events)
                                .into_iter()
                                .partition(|(h, g, e)| {
                                    *h == hub && *g == gen && e["watch_id"] == id.as_str()
                                });
                        st.early_events = rest;
                        for (_, _, e) in mine {
                            Self::watch_event_locked(
                                st,
                                self.opts.resync_retry,
                                hub,
                                gen,
                                e,
                                &mut ev,
                                &mut actions,
                            );
                        }
                    }
                    Err(e) => {
                        debug!(machine = %machine, ?side, error = %e, "side watch failed");
                        g.retry_after = Some(Instant::now() + GROUPS_RETRY);
                    }
                }
            }
            actions.extend(st.reconcile(self.opts.resync_retry, &mut ev));
        }
        self.emit(ev);
        self.run(actions);
        if side == Side::AccountUsage {
            // A new watch answer forgets what was written to the machine.
            self.push_usage_settings();
        }
    }

    /// One event of machine `i`'s `side` watch, with the state locked.
    #[allow(clippy::too_many_arguments)]
    fn side_event_locked(
        st: &mut State,
        side: Side,
        resync_retry: Duration,
        i: usize,
        conn: Option<Arc<Connection>>,
        we: WatchEvent,
        ev: &mut Vec<Event>,
        actions: &mut Vec<Action>,
    ) {
        let id = st.machines[i].id.clone();
        let g = st.machines[i].side_mut(side);
        let seq = we.seq.to_u64().unwrap_or(0);
        let mut resync: Option<(String, bool)> = None; // (reason, still open on the hub)
        if we.cache_epoch != g.cache_epoch {
            resync = Some(("cache_epoch changed".into(), true));
        } else if seq != g.seq + 1 {
            resync = Some((format!("seq gap: expected {}, got {seq}", g.seq + 1), true));
        } else {
            g.seq = seq;
            match (side, we.typed()) {
                (_, Ok(WatchEventData::WatchClosed(c))) => {
                    resync = Some((format!("watch closed: {}", c.reason), false))
                }
                (Side::Groups, Ok(WatchEventData::Unknown { r#type, data }))
                    if r#type == GROUPS_CHANGED =>
                {
                    match serde_json::from_value::<GroupsChanged>(data) {
                        Ok(c) => {
                            let epoch = st.machines[i].groups.cache_epoch.clone();
                            if st.groups.install(&id, &epoch, c.revision, c.groups) {
                                ev.push(Event::GroupsChanged { machine: id.clone() });
                            }
                        }
                        Err(e) => resync = Some((format!("undecodable event: {e}"), true)),
                    }
                }
                (Side::AccountUsage, Ok(WatchEventData::Unknown { r#type, data }))
                    if r#type == ACCOUNT_USAGE_CHANGED =>
                {
                    match serde_json::from_value::<AccountUsageState>(data) {
                        Ok(state) => {
                            if st.account_usage.install(&id, state, false) {
                                ev.push(Event::AccountUsageChanged);
                            }
                        }
                        Err(e) => resync = Some((format!("undecodable event: {e}"), true)),
                    }
                }
                (_, Ok(_)) => {}
                (_, Err(e)) => resync = Some((format!("undecodable event: {e}"), true)),
            }
        }
        if let Some((reason, open)) = resync {
            info!(machine = %id, ?side, %reason, "side watch resync");
            let g = st.machines[i].side_mut(side);
            if let (Some(w), true) = (g.watch.take(), open) {
                if let Some(conn) = conn {
                    actions.push(Action::Close {
                        conn,
                        watch_id: w.id,
                    });
                }
            }
            g.retry_after = None;
            actions.extend(st.reconcile(resync_retry, ev));
        }
    }

    fn on_watch_event(self: &Arc<Self>, hub: usize, gen: u64, ev_raw: Value) {
        let mut ev = Vec::new();
        let mut actions = Vec::new();
        {
            let mut st = self.st.lock().unwrap();
            Self::watch_event_locked(
                &mut st,
                self.opts.resync_retry,
                hub,
                gen,
                ev_raw,
                &mut ev,
                &mut actions,
            );
        }
        self.emit(ev);
        self.run(actions);
    }

    /// One catalog watch event, with the state locked. An event of no
    /// installed watch is kept while a `catalog.watch` is in flight on that
    /// connection (see `State::early_events`).
    fn watch_event_locked(
        st: &mut State,
        resync_retry: Duration,
        hub: usize,
        gen: u64,
        ev_raw: Value,
        ev: &mut Vec<Event>,
        actions: &mut Vec<Action>,
    ) {
        let Ok(we) = serde_json::from_value::<WatchEvent>(ev_raw.clone()) else {
            return;
        };
        {
            let wref = WatchRef {
                hub,
                gen,
                id: we.watch_id.to_string(),
            };
            let conn = st.conn(hub, gen);
            for side in Side::ALL {
                if let Some(i) = st
                    .machines
                    .iter()
                    .position(|m| m.side(side).watch.as_ref() == Some(&wref))
                {
                    Self::side_event_locked(st, side, resync_retry, i, conn, we, ev, actions);
                    return;
                }
            }
            let Some(m) = st
                .machines
                .iter_mut()
                .find(|m| m.track.as_ref().and_then(|t| t.watch.as_ref()) == Some(&wref))
            else {
                let waiting = st.machines.iter().any(|m| {
                    m.route == Some((hub, gen))
                        && (m.track.as_ref().is_some_and(|t| t.inflight.is_some())
                            || Side::ALL.iter().any(|s| m.side(*s).inflight.is_some()))
                });
                if waiting {
                    if st.early_events.len() >= MAX_ORPHANS {
                        st.early_events.pop_front();
                    }
                    st.early_events.push_back((hub, gen, ev_raw));
                }
                return;
            };
            let id = m.id.clone();
            let t = m.track.as_mut().unwrap();
            let seq = we.seq.to_u64().unwrap_or(0);
            let mut resync: Option<(String, bool)> = None; // (reason, still open on the hub)
            if we.cache_epoch != t.cache_epoch {
                resync = Some(("cache_epoch changed".into(), true));
            } else if seq != t.seq + 1 {
                resync = Some((format!("seq gap: expected {}, got {seq}", t.seq + 1), true));
            } else {
                t.seq = seq;
                match we.typed() {
                    Ok(WatchEventData::CatalogPatch(p)) => {
                        let st_ref = Arc::make_mut(t.state.as_mut().expect("watching implies a state"));
                        match st_ref.apply_patch(&p) {
                            Ok(()) => ev.push(Event::CatalogPatched {
                                machine: id.clone(),
                                revision: p.revision.clone(),
                            }),
                            Err(e) => resync = Some((format!("patch rejected: {e}"), true)),
                        }
                    }
                    Ok(WatchEventData::WatchClosed(c)) => {
                        resync = Some((format!("watch closed: {}", c.reason), false))
                    }
                    Ok(_) => {}
                    Err(e) => resync = Some((format!("undecodable event: {e}"), true)),
                }
            }
            if let Some((reason, open)) = resync {
                info!(machine = %id, %reason, "catalog resync");
                if let (Some(w), true) = (t.watch.take(), open) {
                    if let Some(conn) = conn {
                        actions.push(Action::Close {
                            conn,
                            watch_id: w.id,
                        });
                    }
                }
                t.retry_after = None;
                ev.push(Event::CatalogResync {
                    machine: id,
                    reason,
                });
                actions.extend(st.reconcile(resync_retry, ev));
            }
        }
    }

    fn hub_up(self: &Arc<Self>, i: usize, conn: Arc<Connection>) -> Option<u64> {
        let gen = {
            let mut st = self.st.lock().unwrap();
            if st.stopped {
                return None;
            }
            let link = crate::probe::NetRoute {
                kind: conn.route().to_owned(),
                address: Some(conn.address().to_owned()),
                hub: Some(i as u32),
            };
            let (from, gap) = {
                let h = &mut st.hubs[i];
                (
                    h.last_link.replace(link.clone()),
                    h.down_since.take().map(|t| t.elapsed()),
                )
            };
            st.net_event(
                crate::probe::NetEventKind::Link,
                Some(i),
                None,
                from,
                Some(link),
                gap,
            );
            let h = &mut st.hubs[i];
            h.gen += 1;
            h.conn = Some(conn.clone());
            h.group_writes = conn.hello_capabilities().iter().any(|c| c == GROUPS_CREATE);
            h.usage_writes = conn
                .hello_capabilities()
                .iter()
                .any(|c| c == yahui_protocol::account_usage::ACCOUNT_USAGE_CONFIGURE);
            h.fresh = false;
            h.last_error = None;
            h.refusal = None;
            h.gen
        };
        info!(hub = i, address = conn.address(), "hub connected");
        let mut ev = vec![Event::HubConnected { hub: i }];
        ev.extend(self.set_addresses(i, &conn, conn.hello_addresses(), conn.hello_relay()));
        self.emit(ev);
        Some(gen)
    }

    /// Keeps the hub's address list: the address that works first, then
    /// what the hub says it has now (`announced`, empty: keep the list).
    /// `relay`: the hub's relay as it says now (step 3; from its hello or
    /// `hub.addresses`, `None`: it has none). A changed relay is saved like
    /// changed addresses (the same event).
    fn set_addresses(
        &self,
        i: usize,
        conn: &Connection,
        announced: Vec<String>,
        relay: Option<yahui_protocol::pairing::RelayInfo>,
    ) -> Option<Event> {
        if crate::conn::local_socket(conn.address()).is_some() {
            return None;
        }
        let mut st = self.st.lock().unwrap();
        let h = &mut st.hubs[i];
        let relay_changed = h.invite.relay != relay;
        if relay_changed {
            info!(hub = i, relay = relay.is_some(), "hub relay changed");
            h.invite.relay = relay;
        }
        // The relay's address is never kept in the list (it is derived
        // from `relay`); the address that worked goes first.
        let mut list = Vec::new();
        if !conn.is_relayed() {
            list.push(conn.address().to_owned());
        }
        let rest = if announced.is_empty() {
            h.invite.addresses.clone()
        } else {
            announced
        };
        for a in rest {
            if !list.contains(&a) {
                list.push(a);
            }
        }
        if list == h.invite.addresses && !relay_changed {
            return None;
        }
        h.invite.addresses = list.clone();
        Some(Event::HubAddresses {
            hub: i,
            addresses: list,
        })
    }

    /// Step 2: the machine directory in hub `i`'s list. A machine that
    /// lists its own hub (`direct`, enabled) gets a hub slot of its own,
    /// reached with hub `i`'s device key (the manager copied the device's
    /// public key to it). One slot per machine hub (its gateway id) however
    /// many managers offer it (two Macs this device paired with that both
    /// manage the machine): each manager's credential is kept as an offer,
    /// the slot uses the best ([`best_offer`]), and it is retired only when
    /// no manager offers it any more. A hub this device paired with directly
    /// is never touched. The slot's hub name is its machine's name as the
    /// manager lists it (the name the machine was added under, or the one
    /// the manager's Herdr saved it under), never its id.
    fn directory_changes(
        st: &mut State,
        i: usize,
        list: &[Machine],
        ev: &mut Vec<Event>,
    ) -> Vec<(usize, SlotChange)> {
        let parent = st.hubs[i].invite.clone();
        // A local-socket parent (the Mac app itself) has no device key.
        if parent.device_key.is_empty() || !parent.manager.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let offered: Vec<(crate::route::DirectEntry, String)> = list
            .iter()
            .filter_map(|m| {
                let name = m
                    .herdr_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .unwrap_or(m.label.trim());
                Some((crate::route::DirectEntry::of(m)?, name.to_owned()))
            })
            .filter(|(d, _)| {
                d.reachable(parent.relay.is_some()) && d.gateway_id != parent.gateway_id
            })
            .collect();
        let offer_of = |d: &crate::route::DirectEntry, name: &str| Invite {
            gateway_id: d.gateway_id.clone(),
            addresses: d.addresses.clone(),
            cert_sha256: d.cert_sha256.to_ascii_lowercase(),
            device_id: parent.device_id.clone(),
            device_key: parent.device_key.clone(),
            permission: parent.permission.clone(),
            hub_name: name.to_owned(),
            manager: parent.gateway_id.clone(),
            relay: d.relay(parent.relay.as_ref()),
        };
        for (d, name) in &offered {
            let offer = offer_of(d, name);
            match st
                .hubs
                .iter()
                .position(|h| h.invite.gateway_id == d.gateway_id)
            {
                Some(j) => {
                    let h = &mut st.hubs[j];
                    if h.invite.manager.is_empty() {
                        continue; // paired on its own: not a directory's to manage
                    }
                    h.offers.retain(|o| o.manager != offer.manager);
                    h.offers.push(offer);
                    let best = best_offer(&h.offers, &h.invite).cloned().expect("offered");
                    let mut addresses = h.invite.addresses.clone();
                    for a in &d.addresses {
                        if !addresses.contains(a) {
                            addresses.push(a.clone());
                        }
                    }
                    let switched =
                        best.manager != h.invite.manager || best.device_key != h.invite.device_key;
                    let relay_changed = best.relay != h.invite.relay;
                    let cert_changed = best.cert_sha256 != h.invite.cert_sha256;
                    let renamed = best.hub_name != h.invite.hub_name;
                    h.invite = Invite { addresses, ..best };
                    if switched || cert_changed {
                        info!(hub = j, manager = %h.invite.manager, "machine hub credential changed");
                        ev.push(Event::HubAddresses {
                            hub: j,
                            addresses: h.invite.addresses.clone(),
                        });
                        if !h.disabled {
                            out.push((j, SlotChange::Redial));
                        }
                    } else if relay_changed {
                        ev.push(Event::HubAddresses {
                            hub: j,
                            addresses: h.invite.addresses.clone(),
                        });
                        h.kick.notify_one();
                    } else if renamed {
                        // The app keeps the name with the credential.
                        ev.push(Event::HubAddresses {
                            hub: j,
                            addresses: h.invite.addresses.clone(),
                        });
                    }
                    if h.disabled {
                        h.disabled = false;
                        out.push((j, SlotChange::Start));
                        ev.push(Event::HubAdded { hub: j });
                    }
                }
                None => {
                    let mut slot = HubSlot::new(offer);
                    // Discovery does not wait for hubs found later.
                    slot.answered = true;
                    st.hubs.push(slot);
                    let j = st.hubs.len() - 1;
                    info!(hub = j, gateway = %d.gateway_id, "machine hub added from the directory");
                    out.push((j, SlotChange::Start));
                    ev.push(Event::HubAdded { hub: j });
                }
            }
        }
        for j in 0..st.hubs.len() {
            let h = &mut st.hubs[j];
            if h.invite.manager.is_empty()
                || !h.offers.iter().any(|o| o.manager == parent.gateway_id)
                || offered
                    .iter()
                    .any(|(d, _)| d.gateway_id == h.invite.gateway_id)
            {
                continue;
            }
            // This manager no longer offers it.
            h.offers.retain(|o| o.manager != parent.gateway_id);
            if h.disabled {
                continue;
            }
            match best_offer(&h.offers, &h.invite).cloned() {
                None => {
                    info!(hub = j, "machine hub no longer offered; retired");
                    h.disabled = true;
                    out.push((j, SlotChange::Retire));
                    ev.push(Event::HubRetired { hub: j });
                }
                Some(best) if best.manager != h.invite.manager => {
                    info!(hub = j, manager = %best.manager, "machine hub kept through another manager");
                    let addresses = h.invite.addresses.clone();
                    h.invite = Invite { addresses, ..best };
                    ev.push(Event::HubAddresses {
                        hub: j,
                        addresses: h.invite.addresses.clone(),
                    });
                    out.push((j, SlotChange::Redial));
                }
                Some(_) => {}
            }
        }
        out
    }

    fn hub_machines(self: &Arc<Self>, i: usize, gen: u64, list: MachineList) {
        let mut ev = vec![Event::MachinesChanged];
        let MachineList {
            machines: list,
            unresolved,
        } = list;
        let (actions, route_appeared) = {
            let mut st = self.st.lock().unwrap();
            if st.hubs[i].gen != gen || st.stopped {
                return;
            }
            // Storing a list is the only way a machine gets a route
            // ([`State::routes`]): only one this list names can.
            let unrouted: Vec<MachineId> = list
                .iter()
                .map(|m| m.id.clone())
                .filter(|id| st.routes(id).is_empty())
                .collect();
            st.hubs[i].unresolved = unresolved;
            for m in &list {
                if !st.machines.iter().any(|x| x.id == m.id) {
                    st.machines.push(MEntry::new(m.id.clone(), m.label.clone()));
                }
            }
            let directory = Inner::directory_changes(&mut st, i, &list, &mut ev);
            st.hubs[i].machines = list;
            st.hubs[i].fresh = true;
            for (j, change) in directory {
                match change {
                    SlotChange::Retire => {
                        if let Some(c) = st.hubs[j].conn.take() {
                            c.close();
                        }
                        st.hubs[j].machines.clear();
                        st.hubs[j].unresolved.clear();
                        st.hubs[j].fresh = false;
                    }
                    SlotChange::Start => {
                        let t = tokio::spawn(hub_session(Arc::downgrade(self), j));
                        self.tasks.lock().unwrap().push(t);
                    }
                    // The connection ends; its session dials again with
                    // the new credential at once.
                    SlotChange::Redial => {
                        if let Some(c) = st.hubs[j].conn.as_ref() {
                            c.close();
                        }
                        st.hubs[j].kick.notify_one();
                    }
                }
            }
            st.drop_forgotten();
            if st.answered(i) {
                info!("initial discovery settled (every hub answered)");
                ev.push(Event::DiscoverySettled);
            }
            st.relabel();
            let actions = st.reconcile(self.opts.resync_retry, &mut ev);
            let appeared = unrouted.iter().any(|id| !st.routes(id).is_empty());
            (actions, appeared)
        };
        if route_appeared {
            // Agent watches waiting for a route look again.
            self.agent_order.route_appeared();
        }
        self.emit(ev);
        self.run(actions);
    }

    fn hub_down(self: &Arc<Self>, i: usize, gen: u64, error: Option<String>) {
        let mut ev = vec![Event::HubDisconnected {
            hub: i,
            error: error.clone(),
        }];
        let actions = {
            let mut st = self.st.lock().unwrap();
            if st.hubs[i].gen != gen {
                return;
            }
            st.hubs[i].conn = None;
            st.hubs[i].fresh = false;
            st.hubs[i].unresolved.clear();
            st.hubs[i].last_error = error;
            st.hubs[i].down_since.get_or_insert_with(Instant::now);
            if st.answered(i) {
                info!("initial discovery settled (every hub answered)");
                ev.push(Event::DiscoverySettled);
            }
            for v in &st.views {
                if v.hub == i && v.gen == gen {
                    v.end("hub_disconnected", "the connection to the hub was lost");
                }
            }
            st.views.retain(|v| !v.is_closed());
            st.orphans.retain(|(h, _, _)| *h != i);
            for m in &mut st.machines {
                for side in Side::ALL {
                    let g = m.side_mut(side);
                    if g.watch.as_ref().is_some_and(|w| w.hub == i) {
                        g.watch = None;
                    }
                }
                if let Some(t) = m.track.as_mut() {
                    if t.watch.as_ref().is_some_and(|w| w.hub == i) {
                        t.watch = None;
                        ev.push(Event::CatalogResync {
                            machine: m.id.clone(),
                            reason: format!("hub {i} disconnected"),
                        });
                    }
                }
            }
            ev.push(Event::MachinesChanged);
            st.reconcile(self.opts.resync_retry, &mut ev)
        };
        warn!(hub = i, "hub disconnected");
        self.emit(ev);
        self.run(actions);
    }

    fn on_view_event(&self, hub: usize, gen: u64, p: TerminalViewEventParams) {
        let mut st = self.st.lock().unwrap();
        let sink = st
            .views
            .iter()
            .find(|v| v.view_id == p.view_id.0 && v.hub == hub && v.gen == gen)
            .cloned();
        match sink {
            Some(v) => {
                if let Handled::Ended { close_on_hub } = v.on_event(p) {
                    st.views.retain(|x| !Arc::ptr_eq(x, &v));
                    if close_on_hub {
                        if let Some(conn) = st.conn(hub, gen) {
                            let view_id = v.view_id.clone();
                            tokio::spawn(async move {
                                let _ = conn
                                    .request("terminal.view.close", json!({"view_id": view_id}))
                                    .await;
                            });
                        }
                    }
                }
            }
            None => {
                if st.orphans.len() >= MAX_ORPHANS {
                    st.orphans.pop_front();
                }
                st.orphans.push_back((hub, gen, p));
            }
        }
    }

    fn hub_failed(self: &Arc<Self>, i: usize, error: String, refusal: Option<String>) {
        let (settled, revoked) = {
            let mut st = self.st.lock().unwrap();
            st.hubs[i].last_error = Some(error);
            // A revoked device keeps nothing of the hub: its kept list (not
            // a live one) leaves the machine list now, with every machine
            // only it listed.
            let revoked = refusal.as_deref() == Some("device_revoked") && {
                let gw = st.hubs[i].invite.gateway_id.clone();
                let rest: Vec<String> = st
                    .hubs
                    .iter()
                    .map(|h| h.invite.gateway_id.clone())
                    .filter(|g| *g != gw)
                    .collect();
                let mut changed = st.kept.retain_hubs(&rest);
                if !st.hubs[i].fresh && !st.hubs[i].machines.is_empty() {
                    st.hubs[i].machines.clear();
                    let hubs = &st.hubs;
                    let listed = |id: &MachineId| hubs.iter().any(|h| h.machines.iter().any(|x| &x.id == id));
                    let keep: Vec<bool> = st
                        .machines
                        .iter()
                        .map(|m| listed(&m.id) || m.track.as_ref().is_some_and(|t| !t.kept && t.state.is_some()))
                        .collect();
                    let mut k = keep.into_iter();
                    st.machines.retain(|_| k.next().unwrap_or(true));
                    changed = true;
                }
                changed
            };
            st.hubs[i].refusal = refusal;
            (st.answered(i), revoked)
        };
        if revoked {
            self.kept_kick.notify_one();
            self.emit(vec![Event::MachinesChanged]);
        }
        if settled {
            info!("initial discovery settled (every hub answered)");
            self.emit(vec![Event::DiscoverySettled]);
            self.kick();
        }
    }

    pub(crate) fn settle_by_limit(self: &Arc<Self>) {
        {
            let mut st = self.st.lock().unwrap();
            if st.settled || st.stopped {
                return;
            }
            st.settled = true;
            let waiting: Vec<usize> = (0..st.hubs.len())
                .filter(|&i| !st.hubs[i].answered)
                .collect();
            info!(?waiting, "initial discovery settled (limit passed)");
        }
        self.emit(vec![Event::DiscoverySettled]);
        self.kick();
    }
}

/// Whether a view can be opened now.
pub(crate) enum Resolve {
    /// Runtime epoch and the selected route.
    Ready((String, usize, u64, Arc<Connection>)),
    /// The catalog is fresh and does not name the target.
    Gone,
    /// The catalog is not there or stale yet.
    NotYet,
    /// No route is selected.
    NoRoute,
}

async fn open_request(
    conn: &Connection,
    machine: &MachineId,
    target: &Target,
    epoch: &str,
    size: &ViewSize,
    theme: &Theme,
) -> Result<TerminalViewOpenResult, CallError> {
    let mut params = json!({"machine_id": machine, "runtime_epoch": epoch,
                            "cols": size.cols, "rows": size.rows, "theme": theme});
    match target {
        Target::Tab(t) => params["tab_id"] = json!(t),
        Target::Terminal(t) => params["terminal_id"] = json!(t),
    }
    if !size.terminals.is_empty() {
        params["terminals"] = json!(size.terminals);
    }
    let r = conn.request("terminal.view.open", params).await?;
    serde_json::from_value(r).map_err(|e| {
        CallError::Rpc(yahui_protocol::jsonrpc::RpcError {
            code: -32603,
            message: format!("bad terminal.view.open result: {e}"),
            data: None,
        })
    })
}

fn close_view_later(conn: Arc<Connection>, view_id: String) {
    tokio::spawn(async move {
        let _ = conn
            .request("terminal.view.close", json!({"view_id": view_id}))
            .await;
    });
}

impl Inner {
    /// The runtime epoch of `target` from the kept catalog and the selected
    /// route, when both are there.
    pub(crate) fn resolve_open(&self, machine: &MachineId, target: &Target) -> Resolve {
        let st = self.st.lock().unwrap();
        let Some(m) = st.machines.iter().find(|m| &m.id == machine) else {
            return Resolve::NoRoute;
        };
        let Some((hub, gen)) = m.route else {
            return Resolve::NoRoute;
        };
        let Some(conn) = st.conn(hub, gen) else {
            return Resolve::NoRoute;
        };
        let Some(t) = m.track.as_ref() else {
            return Resolve::NotYet;
        };
        let (Some(s), true) = (t.state.as_ref(), t.watch.is_some()) else {
            return Resolve::NotYet;
        };
        let rt = match target {
            Target::Tab(tab) => s
                .tab(tab.as_str())
                .and_then(|tab| s.workspace(tab.workspace_id.as_str()))
                .map(|w| w.runtime_id.clone()),
            Target::Terminal(x) => s.terminal(x.as_str()).map(|x| x.runtime_id.clone()),
        };
        match rt.and_then(|rt| s.runtime(rt.as_str()).map(|r| r.epoch.clone())) {
            Some(epoch) => Resolve::Ready((epoch, hub, gen, conn)),
            None => Resolve::Gone,
        }
    }

    /// Registers a freshly opened protocol view for `core` if the route is
    /// still the one it was opened on (else closes it there and returns
    /// false). Events that raced ahead of the registration are applied first.
    fn install_view(
        &self,
        core: &Arc<ViewCore>,
        open: TerminalViewOpenResult,
        hub: usize,
        gen: u64,
        conn: Arc<Connection>,
        reopened: bool,
    ) -> bool {
        let view_id = open.view_id.clone();
        let mut st = self.st.lock().unwrap();
        let routed = !st.stopped
            && st.hubs[hub].gen == gen
            && st
                .machines
                .iter()
                .any(|m| m.id == core.machine && m.route == Some((hub, gen)));
        if !routed {
            drop(st);
            close_view_later(conn, view_id.0);
            return false;
        }
        let Some(sink) = core.install(open, hub, gen, conn.clone(), reopened) else {
            // Closed by the caller meanwhile.
            drop(st);
            close_view_later(conn, view_id.0);
            return true;
        };
        if !st.cores.iter().any(|c| c.as_ptr() == Arc::as_ptr(core)) {
            st.cores.push(Arc::downgrade(core));
        }
        let mut ended = false;
        let mut keep = VecDeque::new();
        for (h, g, p) in std::mem::take(&mut st.orphans) {
            if h == hub && g == gen && p.view_id == view_id {
                if !ended {
                    if let Handled::Ended { close_on_hub } = sink.on_event(p) {
                        ended = true;
                        if close_on_hub {
                            close_view_later(conn.clone(), view_id.0.clone());
                        }
                    }
                }
            } else {
                keep.push_back((h, g, p));
            }
        }
        st.orphans = keep;
        if !ended {
            st.views.push(sink);
        }
        true
    }
}

/// Reopens a view whose protocol view ended for a recoverable reason (see
/// [`crate::terminal`]).
pub(crate) async fn recover_view(core: Arc<ViewCore>, reason: String, message: String) {
    let pol = core.opts.recovery.clone();
    let started = tokio::time::Instant::now();
    let pace = core.pacing_delay();
    if !pace.is_zero() {
        debug!(machine = %core.machine, ?pace, "pacing a repeated view recovery");
        tokio::time::sleep(pace).await;
    }
    if reason == crate::terminal::OVERFLOW {
        // The consumer fell behind: reopen once it has taken what is left,
        // so that a consumer that does not take never causes traffic.
        while !core.q.is_empty() && core.is_recovering() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let mut attempts = 0u32;
    let mut last: (String, String) = (reason.clone(), message);
    loop {
        if !core.is_recovering() {
            return;
        }
        let Some(inner) = core.client.upgrade() else {
            core.finish("client_shutdown", "the client was shut down");
            return;
        };
        if inner.st.lock().unwrap().stopped {
            core.finish("client_shutdown", "the client was shut down");
            return;
        }
        match inner.resolve_open(&core.machine, &core.target) {
            Resolve::Ready((epoch, hub, gen, conn)) => {
                let size = core.view_size();
                let theme = core.view_theme();
                match open_request(&conn, &core.machine, &core.target, &epoch, &size, &theme).await {
                    Ok(open) => {
                        let vid = open.view_id.0.clone();
                        if inner.install_view(&core, open, hub, gen, conn, true) {
                            info!(machine = %core.machine, hub, view = %vid, %reason, attempts,
                                "terminal view reopened");
                            return;
                        }
                        // The route moved meanwhile: try the new one.
                        continue;
                    }
                    Err(e) => {
                        let code = e.code().unwrap_or_else(|| match e {
                            CallError::Closed => "hub_disconnected".to_owned(),
                            _ => "rpc_error".to_owned(),
                        });
                        let retry = code == "hub_disconnected"
                            || crate::terminal::retryable_open_code(&code);
                        if !retry {
                            info!(machine = %core.machine, %code, "terminal view reopen refused");
                            core.finish(&code, &e.to_string());
                            return;
                        }
                        attempts += 1;
                        last = (code, e.to_string());
                        if attempts >= pol.max_attempts {
                            core.finish(
                                &last.0,
                                &format!(
                                    "the view could not be reopened after {reason} ({attempts} attempts): {}",
                                    last.1
                                ),
                            );
                            return;
                        }
                        let d = pol
                            .retry_base
                            .saturating_mul(1u32 << (attempts - 1).min(16))
                            .min(pol.retry_max);
                        drop(inner);
                        tokio::time::sleep(d).await;
                    }
                }
            }
            Resolve::Gone => {
                core.finish(
                    "target_gone",
                    "the viewed tab or terminal is not in the catalog any more",
                );
                return;
            }
            Resolve::NotYet | Resolve::NoRoute => {
                if started.elapsed() > pol.route_wait {
                    core.finish(
                        &last.0,
                        &format!(
                            "{} (no route to the machine within {:?})",
                            last.1, pol.route_wait
                        ),
                    );
                    return;
                }
                drop(inner);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

fn backoff(opts: &ClientOptions, failures: u32) -> Duration {
    let d = opts
        .reconnect_base
        .saturating_mul(1u32 << failures.min(16))
        .min(opts.reconnect_max);
    let mut b = [0u8; 2];
    getrandom::fill(&mut b).expect("OS randomness");
    d.mul_f64(0.75 + 0.5 * (u16::from_le_bytes(b) as f64 / u16::MAX as f64))
}

async fn hub_session(inner: Weak<Inner>, i: usize) {
    let mut failures = 0u32;
    // A direct connection the relay probe found (step 3): used next
    // instead of dialling.
    let mut handoff: Option<HubConn> = None;
    loop {
        if let Some(c) = handoff.take() {
            let Some(next) = serve_hub(&inner, i, c).await else {
                return;
            };
            handoff = next;
            failures = 0;
            continue;
        }
        let Some(me) = inner.upgrade() else { return };
        let (invite, opts, connect, first, meter, kick, wire) = {
            let st = me.st.lock().unwrap();
            if st.stopped || st.hubs[i].disabled {
                return;
            }
            (
                st.hubs[i].invite.clone(),
                me.opts.clone(),
                st.hubs[i].dial_options(&me.opts.connect),
                st.hubs[i].first_route(),
                st.hubs[i].meter.clone(),
                st.hubs[i].kick.clone(),
                st.hubs[i].wire.clone(),
            )
        };
        let mut refused = false;
        drop(me);
        match Connection::connect_wired(&invite, &connect, first.as_deref(), meter, wire).await {
            Ok(c) => {
                failures = 0;
                let Some(next) = serve_hub(&inner, i, c).await else {
                    return;
                };
                if next.is_some() {
                    handoff = next;
                    continue;
                }
            }
            Err(e) => {
                failures = failures.saturating_add(1);
                debug!(hub = i, error = %e, "connect failed");
                let Some(me) = inner.upgrade() else { return };
                let refusal = match &e {
                    crate::conn::ConnectError::NotAccepted(_) => Some("not_accepted".to_owned()),
                    // Step 3: the relay was the last hope and said no
                    // (shown as such; retried slowly, as a refusal).
                    crate::conn::ConnectError::Relay(yahui_relay::RelayError::OverQuota(_)) => {
                        Some("relay_over_quota".to_owned())
                    }
                    crate::conn::ConnectError::Relay(yahui_relay::RelayError::Unauthorized) => {
                        Some("relay_unauthorized".to_owned())
                    }
                    _ => e.api().map(|a| a.code.as_str().to_owned()),
                };
                refused = refusal.is_some();
                me.hub_failed(i, e.to_string(), refusal);
            }
        }
        // A refusal (revoked, unknown device) does not change by retrying
        // quickly; a network change wakes the wait early either way.
        let wait = if refused {
            backoff(&opts, failures).max(Duration::from_secs(30))
        } else {
            backoff(&opts, failures)
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = kick.notified() => { failures = 0; }
        }
    }
}

type HubConn = (
    Arc<Connection>,
    tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>,
);

/// Serves one connection to hub `i` until it ends. `None`: the client is
/// gone. `Some(Some(c))`: while relayed, the direct addresses answered
/// again (step 3) and `c` takes over; `Some(None)`: it just ended.
async fn serve_hub(inner: &Weak<Inner>, i: usize, c: HubConn) -> Option<Option<HubConn>> {
    let (conn, mut notes) = c;
    let me = inner.upgrade()?;
    let gen = me.hub_up(i, conn.clone())?;
    let (probe_every, opts, kick) = {
        let st = me.st.lock().unwrap();
        (
            me.opts.connect.direct_probe,
            st.hubs[i].dial_options(&me.opts.connect),
            st.hubs[i].kick.clone(),
        )
    };
    drop(me);
    let mut handoff: Option<HubConn> = None;
    {
        // Asked for with the hello (`dial_options`); asked now otherwise.
        let mw = match conn.take_machines_watch() {
            Some(r) => tokio::time::timeout(crate::conn::REQUEST_TIMEOUT, r)
                .await
                .unwrap_or(Err(CallError::Timeout(crate::conn::REQUEST_TIMEOUT))),
            None => conn.request("machines.watch", json!({})).await,
        };
        let mw = match mw {
            Ok(v) => serde_json::from_value::<MachinesWatchResult>(v).ok(),
            Err(_) => None,
        };
        let mut error = Some("connection closed".to_owned());
        if let Some(mw) = mw {
            if let Some(me) = inner.upgrade() {
                me.hub_machines(i, gen, mw.snapshot);
            }
            // While relayed, the direct addresses are tried again now
            // and then (and when the network changes).
            let relayed = conn.is_relayed();
            let mut probe = tokio::time::interval(probe_every);
            probe.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            probe.reset();
            // One try of the direct addresses at a time, beside the
            // notifications: an address that does not answer holds a try
            // for the whole connect timeout, and the hub's notifications
            // (catalog patches, command updates, terminal output) never
            // wait for it.
            let mut trying: Option<
                std::pin::Pin<Box<dyn std::future::Future<Output = Option<HubConn>> + Send + '_>>,
            > = None;
            loop {
                let mut n = tokio::select! {
                    n = notes.recv() => match n {
                        Some(n) => n,
                        None => break,
                    },
                    _ = probe.tick(), if relayed && trying.is_none() => {
                        trying = Some(Box::pin(probe_direct(inner, i, &opts)));
                        continue;
                    }
                    c = async {
                        match trying.as_mut() {
                            Some(t) => t.await,
                            None => std::future::pending().await,
                        }
                    }, if trying.is_some() => {
                        trying = None;
                        if let Some(c) = c {
                            info!(hub = i, address = c.0.address(), "direct address answers again; leaving the relay");
                            handoff = Some(c);
                            error = None;
                            break;
                        }
                        continue;
                    }
                    _ = kick.notified(), if relayed => {
                        probe.reset_immediately();
                        continue;
                    }
                };
                let Some(me) = inner.upgrade() else {
                    return None;
                };
                // Moved, not copied: terminal output and conversation
                // patches are the bulk of what arrives.
                let mut params = n.get_mut("params").map(Value::take).unwrap_or(Value::Null);
                match n["method"].as_str() {
                    Some("watch.event") => {
                        let p = params;
                        if p["watch_id"] == json!(mw.watch_id) {
                            if p["type"] == "machines.changed" {
                                if let Ok(l) = serde_json::from_value::<MachineList>(p["data"].clone()) {
                                    me.hub_machines(i, gen, l);
                                }
                            }
                        } else if let Some(p) = me
                            .agent_routes
                            .lock()
                            .unwrap()
                            .offer(crate::agent::conn_key(&conn), p)
                        {
                            me.on_watch_event(i, gen, p);
                        }
                    }
                    Some("terminal.view.event") => {
                        if let Ok(p) = serde_json::from_value::<TerminalViewEventParams>(params) {
                            me.on_view_event(i, gen, p);
                        }
                    }
                    Some(yahui_protocol::pairing::HUB_ADDRESSES) => {
                        let list: Vec<String> = params["addresses"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let relay = serde_json::from_value(params.get_mut("relay").map(Value::take).unwrap_or(Value::Null)).ok();
                        if let Some(ev) = me.set_addresses(i, &conn, list, relay) {
                            me.emit(vec![ev]);
                        }
                    }
                    Some("command.updated") => {
                        if let Ok(c) = serde_json::from_value::<Command>(params) {
                            me.emit(vec![Event::CommandUpdated {
                                command: Box::new(c),
                            }]);
                        }
                    }
                    _ => {}
                }
            }
        } else {
            error = Some("machines.watch failed".into());
        }
        conn.close();
        let me = inner.upgrade()?;
        me.hub_down(i, gen, error);
    }
    Some(handoff)
}

/// One try of hub `i`'s direct addresses (no relay).
async fn probe_direct(
    inner: &Weak<Inner>,
    i: usize,
    opts: &crate::conn::ConnectOptions,
) -> Option<HubConn> {
    let (invite, meter, wire) = {
        let me = inner.upgrade()?;
        let st = me.st.lock().unwrap();
        (
            st.hubs[i].invite.clone(),
            st.hubs[i].meter.clone(),
            st.hubs[i].wire.clone(),
        )
    };
    if invite.addresses.is_empty() {
        return None;
    }
    Connection::connect_direct_wired(&invite, opts, meter, wire)
        .await
        .ok()
}

#[cfg(test)]
impl Client {
    /// Tests: changes what this device keeps ([`crate::kept`]).
    pub(crate) fn keep(&self, f: impl FnOnce(&mut crate::kept::KeptBook)) {
        f(&mut self.inner.st.lock().unwrap().kept);
    }

    /// Tests: reads what this device keeps, as it is.
    pub(crate) fn keep_peek<R>(&self, f: impl FnOnce(&crate::kept::KeptBook) -> R) -> R {
        f(&self.inner.st.lock().unwrap().kept)
    }

    /// Tests: what this device keeps now, brought up to date as a write
    /// would ([`Inner::save_kept`]).
    pub(crate) fn kept_now(&self) -> crate::kept::KeptBook {
        self.inner.update_kept();
        self.inner.st.lock().unwrap().kept.clone()
    }

    /// Tests: a client with one hub that is never dialled: the tests play
    /// it on in-memory connections, each served by [`Client::serve_played`]
    /// as a dialled one is.
    pub(crate) fn played(opts: ClientOptions) -> Client {
        let c = Client::start(Vec::new(), opts);
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        c.inner.st.lock().unwrap().hubs.push(HubSlot::new(invite));
        c
    }

    /// Tests: serves a connection of the played hub as a dialled one is
    /// served (its machine list, its notifications; the hub is down once
    /// the connection ends).
    pub(crate) fn serve_played(&self, c: HubConn) {
        let inner = Arc::downgrade(&self.inner);
        let t = tokio::spawn(async move {
            let _ = serve_hub(&inner, 0, c).await;
        });
        self.inner.tasks.lock().unwrap().push(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A live route whose hub stops answering one command RPC. No real
    // source or agent is involved; the same id becomes queryable later.
    async fn stalled_command_rpc(stall_submit: bool) {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (client_end, mut hub_end) = tokio::io::duplex(64 * 1024);
        let released = Arc::new(AtomicBool::new(false));
        let submits = Arc::new(AtomicUsize::new(0));
        let ready = released.clone();
        let count = submits.clone();
        tokio::spawn(async move {
            let mut len = [0u8; 4];
            while hub_end.read_exact(&mut len).await.is_ok() {
                let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
                hub_end.read_exact(&mut b).await.unwrap();
                let req: Value = serde_json::from_slice(&b).unwrap();
                let result = match req["method"].as_str().unwrap() {
                    "session.hello" => json!({"gateway_id": "gw"}),
                    method @ ("command.submit" | "command.get") => {
                        if method == "command.submit" {
                            count.fetch_add(1, Ordering::SeqCst);
                            if stall_submit { continue; }
                            // Most of the budget is spent submitting: a poll
                            // must use the remainder, not a fresh full budget.
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        } else if !ready.load(Ordering::SeqCst) {
                            continue;
                        }
                        json!({"id": "cmd-test", "kind": "prompt.submit",
                            "state": if ready.load(Ordering::SeqCst) { "submitted" } else { "accepted" },
                            "created_at": "2026-01-01T00:00:00Z",
                            "updated_at": "2026-01-01T00:00:00Z",
                            "dispatch_deadline": "2026-01-01T00:01:00Z",
                            "target": {"terminal_id": "term-test"}, "result": null, "error": null})
                    }
                    _ => json!({}),
                };
                let b = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": req["id"], "result": result})).unwrap();
                hub_end.write_all(&(b.len() as u32).to_be_bytes()).await.unwrap();
                hub_end.write_all(&b).await.unwrap();
            }
        });
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(yahui_protocol::network::Meter::new(
            yahui_protocol::network::LatencyKind::RoundTrip,
        ));
        let (conn, _notes) = Connection::handshake(
            &invite, client_end, &ConnectOptions::default(), meter,
            "tls", "192.0.2.4:7443", crate::wire::WireCount::new(), None,
        ).await.unwrap();
        let c = Client::start(Vec::new(), ClientOptions::default());
        c.inner.st.lock().unwrap().hubs.push(HubSlot::new(invite));
        let gen = c.inner.hub_up(0, conn).unwrap();
        c.inner.hub_machines(0, gen, serde_json::from_value(json!({"machines": [{
            "id": "m-test", "label": "machine-a", "transport": "ssh", "enabled": true,
            "order": 0, "connection": "online", "last_error": null,
            "protocols": {"catalog": 1}, "upgrade_required": []
        }]})).unwrap());
        let mut events = c.subscribe();
        let started = tokio::time::Instant::now();
        let result = tokio::time::timeout(Duration::from_secs(4), c.submit_params(
            CommandSubmitParams {
                machine_id: "m-test".into(), command_id: "cmd-test".into(),
                kind: "prompt.submit".into(),
                target: yahui_protocol::command::CommandTarget { terminal_id: Some("term-test".into()), ..Default::default() },
                preconditions: Default::default(), input: json!({"text": "synthetic prompt"}),
            }, Duration::from_secs(3),
        )).await.expect("submit must honor its shared deadline, even when an RPC stalls");
        let Err(SubmitError::Timeout { id, last }) = result else {
            panic!("an unanswered RPC has an unknown outcome: {result:?}");
        };
        assert!(started.elapsed() < Duration::from_millis(3100));
        assert_eq!(last.is_some(), !stall_submit);
        assert_eq!(c.followed_commands(), vec![id.clone()]);
        released.store(true, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Ok(Event::CommandResolved { command, .. }) = events.recv().await {
                    assert_eq!(command.id, id);
                    assert_eq!(command.state.as_str(), "submitted");
                    break;
                }
            }
        }).await.expect("background queries eventually resolve the same command");
        assert_eq!(submits.load(Ordering::SeqCst), 1, "never resend an unknown submission");
        c.shutdown();
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_submit_respects_deadline_and_follows_without_resending() {
        stalled_command_rpc(true).await;
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_poll_uses_remaining_submission_deadline() {
        stalled_command_rpc(false).await;
    }

    fn window(used: f64, at: &str) -> yahui_protocol::agent::RateLimitWindow {
        yahui_protocol::agent::RateLimitWindow {
            window: "300m".into(),
            used_percent: Some(used),
            resets_at: None,
            observed_at: Some(at.into()),
            ..Default::default()
        }
    }

    /// The usage book behind the client: a changed reading is one
    /// `UsageChanged`, an unchanged or older one none; a removed machine's
    /// readings go.
    #[tokio::test]
    async fn readings_reach_the_client_with_one_event_per_change() {
        let c = Client::start(Vec::new(), ClientOptions::default());
        let mut rx = c.subscribe();
        let m = MachineId::from("m_1");
        c.offer_usage(&m, "codex", None, &[window(42.0, "2030-01-01T10:00:00Z")]);
        c.offer_usage(&m, "codex", None, &[window(42.0, "2030-01-01T10:00:00Z")]);
        c.offer_usage(&m, "codex", None, &[window(90.0, "2030-01-01T09:00:00Z")]);
        let usage = c.usage();
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].windows[0].used_percent, Some(42.0));
        c.forget_machine(&m);
        assert!(c.usage().is_empty());
        let mut got = Vec::new();
        while let Ok(e) = rx.try_recv() {
            got.push(e);
        }
        assert_eq!(
            got.iter()
                .filter(|e| matches!(e, Event::UsageChanged))
                .count(),
            2,
            "{got:?}"
        );
        c.shutdown();
    }

    #[test]
    fn an_unresolved_link_reads_the_hubs_key_and_activity() {
        let u: UnresolvedMachine = serde_json::from_value(json!({
            "label": "me@build", "herdr_name": "build box", "connection": "attention",
            "last_error": {"code": "runtime_offline", "message": "ssh: no route to host", "retry": "safe"},
            "hub_key": "static:m-1", "activity": "installing"
        }))
        .unwrap();
        assert_eq!(
            unresolved_view(0, &u),
            UnresolvedView {
                hub: 0,
                hub_key: Some("static:m-1".into()),
                label: "me@build".into(),
                herdr_name: Some("build box".into()),
                connection: ConnectionState::Attention,
                last_error: Some("ssh: no route to host".into()),
                activity: Some("installing".into()),
            }
        );
    }

    /// A client with `n` hubs that are never dialled: each list is given to
    /// it as a hub's `machines.watch` gives it ([`list`]).
    fn hubs(n: usize) -> Client {
        let c = Client::start(Vec::new(), ClientOptions::default());
        for i in 0..n {
            let invite = Invite::local(&format!("gw-{i}"), std::path::Path::new("/nonexistent/hub.sock"));
            c.inner.st.lock().unwrap().hubs.push(HubSlot::new(invite));
        }
        c
    }

    /// Hub `hub`'s machine list is now `machines`.
    fn list(c: &Client, hub: usize, machines: Vec<Value>) {
        let l: MachineList = serde_json::from_value(json!({"machines": machines})).unwrap();
        c.inner.hub_machines(hub, 0, l);
    }

    /// A machine as a hub lists it.
    fn listed(id: &str, label: &str, transport: &str, herdr_name: Option<&str>) -> Value {
        let mut m = json!({"id": id, "label": label, "transport": transport, "enabled": true,
            "order": 0, "connection": "online", "last_error": null,
            "protocols": {"catalog": 1}, "upgrade_required": []});
        if let Some(n) = herdr_name {
            m["herdr_name"] = json!(n);
        }
        m
    }

    /// A start with a kept file and a hub that has not answered: the kept
    /// machine is listed by its name, its kept catalog is held (drawn as
    /// last seen, rows reachable and not stale, still `stale` for actions)
    /// until the run judges it; judged without a route it is dimmed as
    /// before. Kept state of a hub no longer paired is not read.
    #[tokio::test]
    async fn a_start_shows_what_was_kept_until_the_machine_is_judged() {
        let dir = std::env::temp_dir().join(format!("yahui-kept-client-{}", std::process::id()));
        let path = dir.join("start-cache.json");
        let m1: Machine = serde_json::from_value(listed("m1", "box", "ssh", Some("Box"))).unwrap();
        let m9: Machine = serde_json::from_value(listed("m9", "old", "ssh", None)).unwrap();
        let mut book = crate::kept::KeptBook::default();
        book.set_hub("gw-0", "h1", vec![m1]);
        book.set_hub("gw-9", "h1", vec![m9]);
        let snap: yahui_protocol::catalog::CatalogSnapshot =
            serde_json::from_value(json!({"machine_id": "m1", "revision": "4"})).unwrap();
        book.set_catalog(&MachineId::from("m1"), "c1", snap);
        crate::kept::write(&path, &book.to_bytes()).unwrap();
        let opts = ClientOptions {
            kept: Some(path.clone()),
            discovery_limit: Duration::from_secs(600),
            ..ClientOptions::default()
        };
        let invite = Invite::local("gw-0", std::path::Path::new("/nonexistent/hub.sock"));
        let c = Client::start(vec![invite], opts);
        // No task ran yet: nothing answered.
        let ms = c.machines();
        assert_eq!(ms.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Box"]);
        assert!(!ms[0].reachable);
        assert!(c.inner.st.lock().unwrap().kept.hub("gw-9").is_none());
        let id = MachineId::from("m1");
        c.watch_catalog(&id);
        let v = c.catalog(&id).expect("the kept catalog");
        assert!(v.held && v.stale);
        let prefs = crate::sidebar::SidebarPrefs::default();
        let node = &c.sidebar(&prefs).machines[0];
        assert!(node.reachable && !node.stale, "drawn as last seen");
        // Discovery settles without a route: judged unreachable.
        c.inner.settle_by_limit();
        assert!(!c.catalog(&id).unwrap().held);
        let node = &c.sidebar(&prefs).machines[0];
        assert!(!node.reachable && node.stale, "dimmed as before");
        c.shutdown();
    }

    /// The kept state is the live lists' (a removed machine left out), and
    /// a revoked hub's kept list leaves at once.
    #[tokio::test]
    async fn the_kept_state_follows_the_lists_and_leaves_with_the_machine_or_the_hub() {
        let c = hubs(2);
        list(&c, 0, vec![listed("m1", "a", "ssh", None), listed("m2", "b", "ssh", None)]);
        list(&c, 1, vec![listed("m2", "b", "ssh", None)]);
        let kept = |c: &Client| {
            let mut st = c.inner.st.lock().unwrap();
            st.refresh_kept();
            st.kept.clone()
        };
        assert_eq!(kept(&c).hub("gw-0").map(|h| h.machines.len()), Some(2));
        assert_eq!(kept(&c).hub("gw-1").map(|h| h.machines.len()), Some(1));
        c.forget_machine(&MachineId::from("m1"));
        let k = kept(&c);
        assert!(k.hub("gw-0").unwrap().machines.iter().all(|m| m.id.as_str() != "m1"));
        // Hub 1 lost its connection, then refuses this device.
        c.inner.st.lock().unwrap().hubs[1].fresh = false;
        c.inner.hub_failed(1, "refused".into(), Some("device_revoked".into()));
        assert!(kept(&c).hub("gw-1").is_none());
        assert!(c.inner.st.lock().unwrap().hubs[1].machines.is_empty());
        // m2 is still listed by hub 0.
        assert!(c.machines().iter().any(|m| m.id.as_str() == "m2"));
    }

    /// The machine's own hub names it by its host name (`local`), the Mac's
    /// hub by the label the Mac's Herdr saved it under (`ssh`): the saved
    /// label is its name whichever hub comes first, and its label is the
    /// Mac's.
    #[tokio::test]
    async fn a_saved_machines_herdr_name_wins_over_its_own_hubs_name_in_any_hub_order() {
        let own = listed("m-1", "machine-b", "local", Some("machine-b"));
        let mac = listed("m-1", "me@build", "ssh", Some("Build box"));
        for (first, second) in [(&own, &mac), (&mac, &own)] {
            let c = hubs(2);
            list(&c, 0, vec![first.clone()]);
            list(&c, 1, vec![second.clone()]);
            let m = c.machine(&MachineId::from("m-1")).unwrap();
            assert_eq!(
                (m.name.as_str(), m.herdr_name.as_deref(), m.label.as_str()),
                ("Build box", Some("Build box"), "me@build")
            );
            c.shutdown();
        }
    }

    /// A machine a Mac added over ssh that the Mac's Herdr has not saved is
    /// named by the name it was added under on every device: a device that
    /// also reaches the machine's own hub, which names it by its host name,
    /// shows what the Mac shows, which reaches only its own hub. The Mac's
    /// own machine keeps its host name, also when the added machine's own
    /// hub gives the same one (here one computer is both).
    #[tokio::test]
    async fn the_name_a_machine_was_added_under_wins_over_its_own_hubs_host_name() {
        let mac = vec![
            listed("m-1", "This Mac", "local", Some("machine-a")),
            listed("m-2", "Fake box", "ssh", None),
        ];
        let own = vec![listed("m-2", "machine-a", "local", Some("machine-a"))];
        for (first, second) in [(&mac, &own), (&own, &mac)] {
            let c = hubs(2);
            list(&c, 0, first.clone());
            list(&c, 1, second.clone());
            let mut got: Vec<(String, String, Option<String>, String)> = c
                .machines()
                .into_iter()
                .map(|m| (m.id.to_string(), m.name, m.herdr_name, m.label))
                .collect();
            got.sort();
            let want = [
                ("m-1", "machine-a", Some("machine-a"), "This Mac"),
                ("m-2", "Fake box", None, "Fake box"),
            ]
            .map(|(id, name, herdr, label)| {
                (id.to_owned(), name.to_owned(), herdr.map(str::to_owned), label.to_owned())
            });
            assert_eq!(got, want);
            c.shutdown();
        }
    }

    #[tokio::test]
    async fn without_a_herdr_name_the_hubs_label_is_the_name() {
        let c = hubs(1);
        list(
            &c,
            0,
            vec![listed("m-1", " me@lab ", "ssh", None), listed("m-2", "This Mac", "local", None)],
        );
        let got: Vec<(String, Option<String>)> =
            c.machines().into_iter().map(|m| (m.name, m.herdr_name)).collect();
        assert_eq!(got, [("me@lab".to_owned(), None), ("This Mac".to_owned(), None)]);
        c.shutdown();
    }

    /// A machine's own hub that a Mac's directory offers is named by its
    /// machine as that Mac lists it (the name it was added under, or the
    /// one the Mac's Herdr saved it under), never by its id; a new name on
    /// the Mac follows, and the app is told to keep it.
    #[tokio::test]
    async fn a_machine_hub_from_a_directory_is_named_by_its_machine() {
        let c = hubs(1);
        {
            let mut st = c.inner.st.lock().unwrap();
            // A hub paired with a device key: its directory gives machine hubs.
            st.hubs[0].invite.device_key = "key".into();
            let listing = |label: &str, herdr_name: Option<&str>| -> Vec<Machine> {
                let mut m = listed("m-2", label, "ssh", herdr_name);
                m["direct"] = json!({"gateway_id": "gw-box", "cert_sha256": "ab".repeat(32),
                    "addresses": ["192.0.2.7:7444"], "enabled": true, "machine_id": "m-2"});
                vec![serde_json::from_value(m).unwrap()]
            };
            let mut ev = Vec::new();
            Inner::directory_changes(&mut st, 0, &listing(" Fake box ", None), &mut ev);
            assert_eq!(st.hubs.len(), 2, "the machine hub's slot");
            assert_eq!(st.hubs[1].invite.hub_name, "Fake box");
            ev.clear();
            Inner::directory_changes(&mut st, 0, &listing("Fake box", Some("Build box")), &mut ev);
            assert_eq!(st.hubs[1].invite.hub_name, "Build box");
            assert!(
                ev.iter()
                    .any(|e| matches!(e, Event::HubAddresses { hub: 1, .. })),
                "the app saves the renamed credential: {ev:?}"
            );
        }
        c.shutdown();
    }

    /// A machine no hub lists any more keeps its last name; listed again
    /// without a Herdr name (the profile is gone), it is named by its label.
    #[tokio::test]
    async fn a_machine_no_hub_lists_keeps_its_last_name() {
        let c = hubs(1);
        let id = MachineId::from("m-1");
        list(&c, 0, vec![listed("m-1", "me@build", "ssh", Some("Build box"))]);
        list(&c, 0, vec![]);
        let m = c.machine(&id).expect("a machine once seen stays");
        assert_eq!(
            (m.name.as_str(), m.herdr_name.as_deref(), m.label.as_str()),
            ("Build box", Some("Build box"), "me@build")
        );
        list(&c, 0, vec![listed("m-1", "me@build", "ssh", None)]);
        let m = c.machine(&id).unwrap();
        assert_eq!((m.name.as_str(), m.herdr_name), ("me@build", None));
        c.shutdown();
    }

    /// Machines with one name: by machine id the first keeps it, the k-th
    /// is "name (k)", whatever order the hubs list them in; the network
    /// capsule names them alike. Empty names stay empty.
    #[tokio::test]
    async fn machines_with_one_name_are_told_apart_by_id_order() {
        let ms = vec![
            listed("m-2", "me@b", "ssh", Some("devbox")),
            listed("m-3", "me@c", "ssh", Some("devbox")),
            listed("m-1", "devbox ", "ssh", None),
            listed("m-4", "me@d", "local", Some("machine-a")),
            listed("m-5", "", "ssh", None),
            listed("m-6", " ", "ssh", None),
        ];
        let want: Vec<(String, String)> = [
            ("m-1", "devbox"),
            ("m-2", "devbox (2)"),
            ("m-3", "devbox (3)"),
            ("m-4", "machine-a"),
            ("m-5", ""),
            ("m-6", ""),
        ]
        .map(|(id, name)| (id.to_owned(), name.to_owned()))
        .into();
        let mut reversed = ms.clone();
        reversed.reverse();
        for l in [ms, reversed] {
            let c = hubs(1);
            list(&c, 0, l);
            let mut got: Vec<(String, String)> =
                c.machines().into_iter().map(|m| (m.id.to_string(), m.name)).collect();
            got.sort();
            assert_eq!(got, want);
            let mut net: Vec<(String, String)> =
                c.net_links().machines.into_iter().map(|m| (m.machine_id, m.label)).collect();
            net.sort();
            assert_eq!(net, want);
            c.shutdown();
        }
    }

    /// `<machine>` of the reference client: an id, else the name shown, a
    /// Herdr name or a label that only one machine has, in that order.
    #[tokio::test]
    async fn resolve_machine_takes_a_name_a_herdr_name_or_a_label() {
        let c = hubs(1);
        list(
            &c,
            0,
            vec![
                listed("m-1", "me@a", "ssh", Some("devbox")),
                listed("m-2", "me@b", "ssh", Some("devbox")),
                listed("m-3", "me@shared", "ssh", Some(" gpu ")),
                listed("m-4", "me@shared", "ssh", Some("tpu")),
            ],
        );
        let r = |s: &str| c.resolve_machine(s).map(|m| m.to_string());
        assert_eq!(r("m-2").as_deref(), Some("m-2"), "an id");
        assert_eq!(r("devbox").as_deref(), Some("m-1"), "the name shown wins over another's Herdr name");
        assert_eq!(r("devbox (2)").as_deref(), Some("m-2"));
        assert_eq!(r(" gpu ").as_deref(), Some("m-3"), "a Herdr name");
        assert_eq!(r("me@a").as_deref(), Some("m-1"), "a label");
        assert_eq!(r("me@shared"), None, "a label two machines have");
        assert_eq!(r("nothing"), None);
        c.shutdown();
    }

    /// Each route carries the gateway version its hub lists for the machine
    /// (none when that hub lists none), and keeps it with the hub's last
    /// list once the connection to that hub is down.
    #[tokio::test]
    async fn a_route_keeps_its_hubs_gateway_version_after_the_hub_connection_closes() {
        let c = hubs(2);
        let mut own = listed("m-1", "machine-b", "local", None);
        own["gateway_version"] = json!("0.0.8 (1a2b3c4d5e6f)");
        list(&c, 0, vec![own]);
        list(&c, 1, vec![listed("m-1", "me@build", "ssh", None)]);
        let versions = |c: &Client| -> Vec<(usize, Option<String>)> {
            let m = c.machine(&MachineId::from("m-1")).unwrap();
            m.routes.iter().map(|r| (r.hub, r.gateway_version.clone())).collect()
        };
        let want = [(0, Some("0.0.8 (1a2b3c4d5e6f)".to_owned())), (1, None)];
        assert_eq!(versions(&c), want);
        c.inner.hub_down(0, 0, Some("connection closed".into()));
        assert!(c.inner.st.lock().unwrap().hubs[0].down_since.is_some());
        assert_eq!(versions(&c), want);
        c.shutdown();
    }

    /// A hub is dialled with its machine list asked for in the hello's
    /// flight, and the route of its last connection first: the relay
    /// exactly when it was relayed, the tailnet node's forms when it went
    /// through the node.
    #[test]
    fn a_hub_is_dialled_on_the_route_of_its_last_link_first() {
        let mut slot = HubSlot::new(Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock")));
        assert!(slot.dial_options(&ConnectOptions::default()).watch_machines);
        assert_eq!(slot.first_route(), None);
        let link = |kind: &str| crate::probe::NetRoute {
            kind: kind.into(),
            address: Some("relay.example.com".into()),
            hub: Some(0),
        };
        for kind in ["relay", "tailnet", "tls"] {
            slot.last_link = Some(link(kind));
            assert_eq!(slot.first_route().as_deref(), Some(kind));
        }
    }

    /// The routes reported to a hub this device paired with reach it in the
    /// order they are made: the hub keeps the last report it reads. A hub
    /// that connects gets two back to back (when it connects, then when its
    /// list gives the machine a route). This runtime's one worker runs the
    /// task spawned last first, as a busy runtime may.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn route_reports_reach_the_hub_in_the_order_they_are_made() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (client_end, hub_end) = tokio::io::duplex(64 * 1024);
        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel::<Value>();
        // The hub (played): answers the hello and every request, and passes
        // on the routes of each report as it reads them.
        tokio::spawn(async move {
            let (mut rd, mut wr) = tokio::io::split(hub_end);
            let mut len = [0u8; 4];
            while rd.read_exact(&mut len).await.is_ok() {
                let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
                rd.read_exact(&mut b).await.unwrap();
                let req: Value = serde_json::from_slice(&b).unwrap();
                let result = match req["method"].as_str() {
                    Some("session.hello") => json!({"gateway_id": "gw"}),
                    _ => json!({}),
                };
                if req["method"] == yahui_protocol::pairing::DEVICE_ROUTES {
                    let _ = seen_tx.send(req["params"]["routes"].clone());
                }
                let a = serde_json::to_vec(
                    &json!({"jsonrpc": "2.0", "id": req["id"], "result": result}),
                )
                .unwrap();
                wr.write_all(&(a.len() as u32).to_be_bytes()).await.unwrap();
                wr.write_all(&a).await.unwrap();
            }
        });
        let invite = Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(yahui_protocol::network::Meter::new(
            yahui_protocol::network::LatencyKind::RoundTrip,
        ));
        let (conn, _notes) = Connection::handshake(
            &invite,
            client_end,
            &ConnectOptions::default(),
            meter,
            "tls",
            "192.0.2.4:7443",
            crate::wire::WireCount::new(),
            None,
        )
        .await
        .unwrap();
        // Paired with a device key: a hub that hears this device's routes.
        let c = Client::start(Vec::new(), ClientOptions::default());
        let paired = Invite {
            device_key: "device-key".into(),
            ..invite
        };
        c.inner.st.lock().unwrap().hubs.push(HubSlot::new(paired));
        let list: MachineList = serde_json::from_value(json!({"machines": [{
            "id": "m-1", "label": "machine-a", "transport": "ssh", "enabled": true, "order": 0,
            "connection": "online", "last_error": null, "protocols": {"catalog": 1},
            "upgrade_required": []}]}))
        .unwrap();
        let inner = c.inner.clone();
        tokio::spawn(async move {
            let gen = inner.hub_up(0, conn).expect("the client runs");
            inner.hub_machines(0, gen, list);
        })
        .await
        .unwrap();
        let mut got = Vec::new();
        for _ in 0..2 {
            let r = tokio::time::timeout(Duration::from_secs(5), seen.recv()).await;
            got.push(r.expect("a report reaches the hub").unwrap());
        }
        let kinds: Vec<Vec<&str>> = got
            .iter()
            .map(|r| {
                r.as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["route"].as_str().unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(kinds, [vec![], vec!["via_hub"]], "{got:?}");
        c.shutdown();
    }
}

#[cfg(test)]
#[path = "resources_tests.rs"]
mod resources_tests;
