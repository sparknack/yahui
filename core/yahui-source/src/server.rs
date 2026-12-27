//! One framed JSON-RPC connection to the source (architecture §5.1, §5.5,
//! §5.6, §6, §8.1).
//!
//! Frames are 4-byte big-endian length + JSON. The first request must be
//! `session.hello`; afterwards requests run concurrently (except
//! `terminal.view.send`, checked in read order, see [`crate::terminal_view`]).
//! Responses are written before watch events; a watch's events start only
//! after its `catalog.watch` response has been written, a view's after its
//! `terminal.view.open` response.
//!
//! Writer priority: all queued responses and notifications, then one event
//! per catalog watch, then at most one terminal notification (round robin
//! over the views), then again from the top. So terminal traffic delays
//! catalog and command traffic by at most one terminal notification, whose
//! size the view channel bounds ([`crate::view::ViewLimits`]), and catalog
//! traffic cannot starve the terminal.

use crate::backend::TERMINAL_VIEW_CAPABILITY;
use crate::engine::{Engine, RuntimeView, WatchQueue};
use crate::idmap::{command_to_native, result_to_public, worktrees_to_public, Unresolved};
use crate::ids::IdKind;
use crate::journal::{digest, Begin, Journal};
use crate::terminal_view::{forwarded, refused_error, InputJob, TerminalView};
use crate::trace::{Concern, TraceCtx, Traces};
use crate::view::{
    view_channel, SelectionRead, SizedTerminal, ViewLimits, ViewRequest, ViewTarget,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, Notify};
use tracing::{debug, info, warn};
use yahui_protocol::catalog::{
    CatalogGetResult, CatalogParams, CatalogWatchResult, WatchCloseParams, WatchCloseResult,
};
use crate::agent::Delivered;
use yahui_protocol::command::{
    CommandGetParams, CommandResolveParams, CommandState, CommandSubmitParams, ManagementCommand,
    ManagementSubmission, WorktreeListParams, WorktreeListResult,
};
use yahui_protocol::frame::{encode_frame, HEADER_LEN, MAX_FRAME_LEN};
use yahui_protocol::jsonrpc::{
    Caller, Notification, Request, RequestId, Response, RpcError, INVALID_PARAMS, INVALID_REQUEST,
    PARSE_ERROR,
};
use yahui_protocol::methods::*;
use yahui_protocol::terminal::{
    TerminalViewCloseParams, TerminalViewCloseResult, TerminalViewOpenParams,
    TerminalViewOpenResult, TerminalViewReadSelectionParams, TerminalViewReadSelectionResult,
    TerminalViewSendParams, TerminalViewTarget, MAX_VIEWS_PER_CONNECTION,
};
use yahui_protocol::version::{
    negotiate, ConnectionInfo, HelloParams, HelloResult, Limits, ProtocolRanges, ProtocolVersions,
    Route, SourceHelloResult, VersionRange, AGENT, AGENT_VERSION, CATALOG, CATALOG_VERSION,
    TERMINAL, TERMINAL_VERSION,
};
use yahui_protocol::agent::{
    is_intent_kind, AgentHistoryParams, AgentIntent, AgentItemsParams, AgentRereadParams, AgentWatchParams, ContentReadParams, PAGE_MAX_ITEMS,
    AGENT_COMMANDS, AGENT_CONTENT_READ, AGENT_HISTORY, AGENT_ITEMS, AGENT_REREAD, AGENT_SCREEN, AGENT_WATCH, REFUSAL_REASON, AgentCommandsParams, AgentScreenParams,
};
use yahui_protocol::files::{
    FilesCheckParams, FilesListParams, FilesReadParams, FilesResolveParams, FilesStatParams,
    FilesStreamParams,
    FilesWatchParams, FILES, FILES_CHECK, FILES_LIST, FILES_METHODS, FILES_READ, FILES_RESOLVE, FILES_STAT,
    FILES_STREAM, FILES_VERSION, FILES_WATCH, FILE_STREAMS_MAX, WATCHES_MAX,
};
use yahui_protocol::git::{
    GitDiffParams, GitStatusParams, GitWatchParams, GIT, GIT_DIFF, GIT_METHODS, GIT_STATUS,
    GIT_VERSION, GIT_WATCH, GIT_WATCHES_MAX,
};
use yahui_protocol::forward::pump::{FrameSink, Pump, PumpOptions};
use yahui_protocol::forward::{
    ForwardConnectParams, ForwardConnectResult, ForwardProbeParams, ForwardProbeResult, FORWARD,
    FORWARD_CONNECT, FORWARD_METHODS, FORWARD_PROBE, FORWARD_VERSION, STREAMS_PER_CONNECTION_MAX,
};
use yahui_protocol::attachment::{
    AttachmentAbortResult, AttachmentBeginParams, AttachmentIdParams, AttachmentReferenceParams,
    AttachmentWriteParams, AttachmentWriteResult, ATTACHMENT, ATTACHMENT_ABORT, ATTACHMENT_BEGIN,
    ATTACHMENT_FINISH, ATTACHMENT_METHODS, ATTACHMENT_REFERENCE, ATTACHMENT_VERSION,
    ATTACHMENT_WRITE,
};
use yahui_protocol::groups::{
    GroupsAddMemberParams, GroupsCreateParams, GroupsDeleteParams, GroupsRemoveMemberParams,
    GroupsRenameParams, GroupsWatchParams, GroupsWriteResult, GROUPS, GROUPS_ADD_MEMBER,
    GROUPS_CREATE, GROUPS_DELETE, GROUPS_METHODS, GROUPS_REMOVE_MEMBER, GROUPS_RENAME,
    GROUPS_VERSION, GROUPS_WATCH,
};
use yahui_protocol::account_usage::{
    AccountUsageCheckParams, AccountUsageConfigureParams, AccountUsageConfigureResult,
    AccountUsageWatchParams, ACCOUNT_USAGE_CHECK, ACCOUNT_USAGE_CONFIGURE, ACCOUNT_USAGE_METHODS,
    ACCOUNT_USAGE_WATCH,
};
use yahui_protocol::version::{ACCOUNT_USAGE, ACCOUNT_USAGE_VERSION};
use yahui_protocol::network::{
    Direction, LatencyKind, Meter, ProcessInfo, Purpose, SourceConnection, SourceNetwork,
    NETWORK_RESET, NETWORK_SNAPSHOT,
};
use yahui_protocol::trace::Timing;
use yahui_protocol::{ApiError, ApiErrorCode, MachineId, Retry, ViewId, WatchId};

/// Test/diagnostic methods served next to the protocol (e.g. `fake.*`).
pub trait ControlMethods: Send + Sync {
    fn handles(&self, method: &str) -> bool;
    fn call(&self, method: &str, params: &Value) -> Result<Value, ApiError>;
    /// What the connection awaits: [`ControlMethods::call`], unless the
    /// method waits (a long poll).
    fn call_async<'a>(
        &'a self,
        method: &'a str,
        params: &'a Value,
    ) -> crate::backend::BoxFuture<'a, Result<Value, ApiError>> {
        Box::pin(async move { self.call(method, params) })
    }
    /// The daemon exits: stop what the methods started (child processes).
    fn shutdown(&self) {}
}

impl ControlMethods for crate::fake::FakeBackend {
    fn handles(&self, method: &str) -> bool {
        crate::fake::FakeBackend::is_control_method(method)
    }
    fn call(&self, method: &str, params: &Value) -> Result<Value, ApiError> {
        self.control(method, params).unwrap_or_else(|| {
            Err(ApiError::new(
                ApiErrorCode::Unknown("method_not_found".into()),
                method,
                Retry::Never,
            ))
        })
    }
    fn call_async<'a>(
        &'a self,
        method: &'a str,
        params: &'a Value,
    ) -> crate::backend::BoxFuture<'a, Result<Value, ApiError>> {
        match self.testrun() {
            Some(t) if method == "fake.testrun.wait" => Box::pin(t.wait(params)),
            _ => Box::pin(async move { self.call(method, params) }),
        }
    }
    fn shutdown(&self) {
        if let Some(t) = self.testrun() {
            t.shutdown();
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourceConfig {
    /// How long `command.submit` waits for the dispatch outcome before
    /// answering with the current (non-final) record; `command.updated`
    /// follows on that connection.
    pub submit_wait: Duration,
    /// §8.1: time from receipt to entering `dispatching`.
    pub dispatch_deadline: Duration,
    /// Bounds of each terminal view's channel (slow-consumer policy).
    pub views: ViewLimits,
    /// Views one connection may hold (§11.3: eight).
    pub max_views: usize,
    /// Bounds and paths of the agent session service.
    pub agent: crate::agent::AgentConfig,
    /// The Workspace Groups store file (`<state-dir>/groups.json`); `None`
    /// keeps the groups in memory only (tests).
    pub groups_file: Option<std::path::PathBuf>,
    /// The mutes store file (`<state-dir>/mutes.json`); `None` keeps the
    /// mutes in memory only (tests).
    pub mutes_file: Option<std::path::PathBuf>,
    /// The seen marks file (`<state-dir>/seen.json`); `None` keeps them in
    /// memory only (tests).
    pub seen_file: Option<std::path::PathBuf>,
    /// The shown times file (`<state-dir>/shown.json`); `None` keeps them in
    /// memory only (tests).
    pub shown_file: Option<std::path::PathBuf>,
    /// The workspace hues file (`<state-dir>/hues.json`); `None` keeps them
    /// in memory only (tests).
    pub hues_file: Option<std::path::PathBuf>,
    /// The account usage settings file (`<state-dir>/account-usage.json`);
    /// `None` keeps them in memory only (tests).
    pub account_usage_file: Option<std::path::PathBuf>,
    /// Where tokscale is installed (`<state-dir>/tools`); `None`: no
    /// tokscale (tests).
    pub tools_dir: Option<std::path::PathBuf>,
    /// The version line of the gateway build this source runs in
    /// (`0.0.8 (1a2b3c4d5e6f)`), said in the hello reply; `None` leaves it
    /// out (tests).
    pub gateway_version: Option<String>,
}

impl Default for SourceConfig {
    fn default() -> Self {
        SourceConfig {
            submit_wait: Duration::from_secs(2),
            dispatch_deadline: Duration::from_secs(5),
            views: ViewLimits::default(),
            max_views: MAX_VIEWS_PER_CONNECTION,
            agent: crate::agent::AgentConfig::default(),
            groups_file: None,
            mutes_file: None,
            seen_file: None,
            shown_file: None,
            hues_file: None,
            account_usage_file: None,
            tools_dir: None,
            gateway_version: None,
        }
    }
}

/// Counts dispatches in flight, for graceful shutdown.
#[derive(Debug, Default)]
pub struct InFlight {
    n: AtomicUsize,
    idle: Notify,
}

struct InFlightGuard(Arc<InFlight>);

impl InFlight {
    fn enter(self: &Arc<Self>) -> InFlightGuard {
        self.n.fetch_add(1, Ordering::SeqCst);
        InFlightGuard(self.clone())
    }
    pub fn count(&self) -> usize {
        self.n.load(Ordering::SeqCst)
    }
    /// Waits until nothing is in flight or `timeout` passes; returns whether idle.
    pub async fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.idle.notified();
            if self.count() == 0 {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.count() == 0;
            }
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.0.n.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.idle.notify_waiters();
        }
    }
}

/// Everything a connection needs; shared by all connections.
pub struct Source {
    pub engine: Arc<Engine>,
    pub journal: Arc<Journal>,
    pub control: Option<Arc<dyn ControlMethods>>,
    pub cfg: SourceConfig,
    pub inflight: Arc<InFlight>,
    /// Chat bindings and conversation watches.
    pub agent: Arc<crate::agent::AgentService>,
    /// Read-only file browsing (`files.*`).
    pub files: Arc<crate::files::FileService>,
    /// Network Debug: this process's counters (docs/02-gateway/02.04).
    pub net: SourceNet,
    /// Latency traces of every connection ([`crate::trace`]).
    pub traces: Arc<Traces>,
    /// The machine's Workspace Groups (`groups.*`).
    pub groups: Arc<crate::groups::GroupStore>,
    /// The machine's tab and terminal mutes (`tab.mute`, `terminal.mute`),
    /// published with the catalog.
    pub mutes: Arc<crate::mutes::MuteStore>,
    /// The machine's seen marks (`terminal.seen` on runtimes that keep no
    /// "seen" of their own), published with the catalog.
    pub seen: Arc<crate::seen::SeenStore>,
    /// When each workspace of the machine was last shown (`workspace.shown`),
    /// published with the catalog.
    pub shown: Arc<crate::shown::ShownStore>,
    /// Each workspace's hue, chosen by the engine and published with the
    /// catalog.
    pub hues: Arc<crate::hues::HuesStore>,
    /// Account usage on this machine (`account_usage.*`).
    pub account_usage: Arc<crate::account_usage::AccountUsage>,
    next_conn: AtomicU64,
}

/// The source's Network Debug state: its connections' meters and the
/// meter at the backend boundary (Herdr: local, not network).
pub struct SourceNet {
    process_id: String,
    started: Instant,
    /// Calls into the backend ([`crate::backend::MeteredBackend`]).
    pub herdr: Arc<Meter>,
    conns: Mutex<Vec<Weak<Conn>>>,
}

impl SourceNet {
    pub fn new(herdr: Arc<Meter>) -> SourceNet {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).expect("OS randomness");
        SourceNet {
            process_id: format!("p{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
            started: Instant::now(),
            herdr,
            conns: Mutex::new(Vec::new()),
        }
    }

    fn live(&self) -> Vec<Arc<Conn>> {
        let mut cs = self.conns.lock().unwrap();
        cs.retain(|c| c.strong_count() > 0);
        cs.iter().filter_map(Weak::upgrade).collect()
    }

    /// `network.snapshot` of this source.
    pub fn snapshot(&self, machine_id: &MachineId) -> SourceNetwork {
        SourceNetwork {
            process: ProcessInfo {
                role: "source".into(),
                process_id: self.process_id.clone(),
                uptime_ms: self.started.elapsed().as_millis() as u64,
            },
            machine_id: machine_id.as_str().to_owned(),
            connections: self
                .live()
                .iter()
                .map(|c| SourceConnection {
                    id: format!("conn-{}", c.id),
                    this_link: false,
                    connected_ms: c.opened.elapsed().as_millis() as u64,
                    traffic: c.meter.snapshot(),
                })
                .collect(),
            herdr: self.herdr.snapshot(),
        }
    }

    /// `network.reset`: every connection's counters and the backend's.
    pub fn reset(&self) {
        for c in self.live() {
            c.meter.reset();
        }
        self.herdr.reset();
    }
}

/// The protocol versions this source offers: catalog, terminal, agent,
/// files, git, forward, attachment, groups and account usage.
///
/// Test-only override: [`OFFER_PROTOCOLS_ENV`] holding a JSON object of
/// ranges (e.g. `{"catalog":[2,2]}`) replaces the offer, so tests can play a
/// source of another version. An unparsable value is ignored.
pub fn offered_protocols() -> ProtocolRanges {
    if let Some(m) = std::env::var(OFFER_PROTOCOLS_ENV)
        .ok()
        .and_then(|v| parse_offer_override(&v))
    {
        return m;
    }
    let mut m = ProtocolRanges::new();
    m.insert(CATALOG.to_owned(), VersionRange::window(CATALOG_VERSION));
    m.insert(TERMINAL.to_owned(), VersionRange::window(TERMINAL_VERSION));
    m.insert(AGENT.to_owned(), VersionRange::window(AGENT_VERSION));
    m.insert(FILES.to_owned(), VersionRange::window(FILES_VERSION));
    m.insert(GIT.to_owned(), VersionRange::window(GIT_VERSION));
    m.insert(FORWARD.to_owned(), VersionRange::window(FORWARD_VERSION));
    m.insert(ATTACHMENT.to_owned(), VersionRange::window(ATTACHMENT_VERSION));
    m.insert(GROUPS.to_owned(), VersionRange::window(GROUPS_VERSION));
    m.insert(ACCOUNT_USAGE.to_owned(), VersionRange::window(ACCOUNT_USAGE_VERSION));
    m
}

/// Methods of the agent session protocol.
fn agent_method(m: &str) -> bool {
    matches!(m, AGENT_WATCH | AGENT_HISTORY | AGENT_ITEMS | AGENT_CONTENT_READ | AGENT_REREAD | AGENT_SCREEN | AGENT_COMMANDS)
}

/// Test only: milliseconds the source waits between making an agent
/// intent's `dispatching` durable and typing it, so a test can cut the
/// source there (the record then ends `outcome_unknown`). The value is a
/// number, or an absolute path of a file holding one (read at each intent;
/// no file: no wait).
pub const AGENT_INPUT_DELAY_ENV: &str = "YAHUI_TEST_AGENT_INPUT_DELAY_MS";

fn test_input_delay() -> Option<u64> {
    let v = std::env::var(AGENT_INPUT_DELAY_ENV).ok()?;
    let v = if v.starts_with('/') { std::fs::read_to_string(&v).ok()? } else { v };
    v.trim().parse().ok()
}

/// Environment variable of the test-only protocol offer override.
pub const OFFER_PROTOCOLS_ENV: &str = "YAHUI_TEST_SOURCE_PROTOCOLS";

fn parse_offer_override(v: &str) -> Option<ProtocolRanges> {
    serde_json::from_str(v).ok()
}

/// Methods of the terminal protocol.
fn terminal_method(m: &str) -> bool {
    matches!(
        m,
        TERMINAL_VIEW_OPEN | TERMINAL_VIEW_SEND | TERMINAL_VIEW_CLOSE | TERMINAL_VIEW_READ_SELECTION
    )
}

/// Methods that belong to the catalog protocol (management commands are
/// catalog-protocol commands, 02.06).
fn catalog_method(m: &str) -> bool {
    matches!(
        m,
        CATALOG_GET
            | CATALOG_WATCH
            | WATCH_CLOSE
            | COMMAND_SUBMIT
            | COMMAND_GET
            | COMMAND_RESOLVE
            | WORKTREE_LIST
            | WORKSPACE_SHOWN
    )
}

fn biz(code: ApiErrorCode, msg: impl Into<String>, retry: Retry) -> RpcError {
    RpcError::business(&ApiError::new(code, msg, retry))
}

fn invalid_params(e: impl std::fmt::Display) -> RpcError {
    RpcError {
        code: INVALID_PARAMS,
        message: format!("invalid params: {e}"),
        data: None,
    }
}

fn to_value<T: Serialize>(v: T) -> Value {
    serde_json::to_value(v).expect("protocol types serialize")
}

/// What to start once a response has been written.
enum Activate {
    Watch(Arc<WatchQueue>),
    View(Arc<TerminalView>),
    /// A forwarded connection: its socket is read only once the
    /// `forward.connect` answer is written (no `DATA` overtakes it).
    Stream(Pump),
}

struct Reply {
    result: Result<Value, RpcError>,
    activate: Option<Activate>,
}

impl From<Result<Value, RpcError>> for Reply {
    fn from(result: Result<Value, RpcError>) -> Self {
        Reply {
            result,
            activate: None,
        }
    }
}

struct Outgoing {
    bytes: Vec<u8>,
    activate: Option<Activate>,
    purpose: Purpose,
}

#[derive(Default)]
struct Views {
    list: Vec<Arc<TerminalView>>,
    /// Views being opened plus open views, per client (the bound of
    /// §11.3 is per client connection: the caller's `client_id` behind a
    /// hub, the connection itself for a local caller).
    reserved: std::collections::HashMap<String, usize>,
    /// The client key each listed view was reserved under.
    owner: std::collections::HashMap<ViewId, String>,
    /// The connection ended: no new views.
    closed: bool,
}

struct Conn {
    id: u64,
    notify: Arc<Notify>,
    out: Mutex<VecDeque<Outgoing>>,
    watches: Mutex<Vec<Arc<WatchQueue>>>,
    views: Mutex<Views>,
    /// Round-robin position over the views.
    next_view: AtomicUsize,
    negotiated: Mutex<Option<ProtocolVersions>>,
    next_watch: AtomicU64,
    /// Requests being handled (responses still to come).
    pending: AtomicUsize,
    reader_done: AtomicBool,
    /// Network Debug: this connection as the source sees it.
    meter: Arc<Meter>,
    opened: Instant,
    /// Forwarded connections by stream id (`forward.connect`).
    streams: Mutex<std::collections::HashMap<u64, Pump>>,
    /// `files.stream` streams open on this connection ([`FileStreamSlot`]).
    file_streams: Arc<AtomicUsize>,
    /// Stream frames to write (bounded by the streams' windows).
    stream_out: Mutex<VecDeque<Vec<u8>>>,
    /// Latency traces: what each catalog or agent watch and each view
    /// concerns, and for which client connection, by watch or view id
    /// (which marks its pushes get).
    concerns: Mutex<std::collections::HashMap<String, (String, Concern)>>,
    traces: Arc<Traces>,
}

/// Where a stream's frames go: this connection's stream queue.
struct ConnSink(Weak<Conn>);

impl FrameSink for ConnSink {
    fn send_frame(&self, frame: Vec<u8>) -> bool {
        let Some(c) = self.0.upgrade() else {
            return false;
        };
        if c.reader_done.load(Ordering::SeqCst) {
            return false;
        }
        c.stream_out.lock().unwrap().push_back(frame);
        c.notify.notify_one();
        true
    }
}

/// One of a connection's [`FILE_STREAMS_MAX`] `files.stream` places, taken
/// before the file is opened and given back when dropped (the stream ended,
/// or the request failed).
struct FileStreamSlot(Arc<AtomicUsize>);

impl FileStreamSlot {
    fn take(open: &Arc<AtomicUsize>) -> Option<FileStreamSlot> {
        open.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < FILE_STREAMS_MAX).then_some(n + 1)
        })
        .ok()?;
        Some(FileStreamSlot(open.clone()))
    }
}

impl Drop for FileStreamSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Stream frames written per writer round at most (bytes), so JSON
/// traffic waits for at most this much forwarded data.
const STREAM_BATCH_BYTES: usize = 256 * 1024;

/// How long a command naming an ID its runtime's catalog does not hold
/// waits for the catalog (re-reading it) before it is refused: an ID a
/// create has just returned is in the backend before it is in the catalog.
const CATCH_UP: Duration = Duration::from_secs(1);
/// The pause between those re-reads after the first.
const CATCH_UP_PAUSE: Duration = Duration::from_millis(100);

impl Conn {
    fn send(&self, bytes: Vec<u8>, activate: Option<Activate>, purpose: Purpose) {
        self.out.lock().unwrap().push_back(Outgoing {
            bytes,
            activate,
            purpose,
        });
        self.notify.notify_one();
    }

    fn respond(&self, id: Option<RequestId>, reply: Reply, purpose: Purpose) {
        self.respond_timed(id, reply, purpose, None)
    }

    /// A response; `timing`: the source's part of a traced request's.
    fn respond_timed(&self, id: Option<RequestId>, reply: Reply, purpose: Purpose, timing: Option<Timing>) {
        let resp: Response<Value> = Response {
            id,
            outcome: reply.result,
            timing,
        };
        let bytes = serde_json::to_vec(&resp).expect("response serializes");
        self.send(bytes, reply.activate, purpose);
    }

    /// `command.updated` for the client connection `client` that
    /// submitted it, marked for that connection's traces naming it.
    fn notify_command_updated(&self, client: &str, cmd: yahui_protocol::command::Command) {
        let id = cmd.id.to_string();
        let params = serde_json::to_value(cmd).expect("serializes");
        let purpose = Purpose::of_method(COMMAND_UPDATED, &params);
        let bytes = serde_json::to_vec(&Notification::new(COMMAND_UPDATED, params)).expect("serializes");
        let bytes = crate::trace::with_marks(bytes, &self.traces.marks(client, &Concern::Command(id)));
        self.send(bytes, None, purpose);
    }

    /// The marks a push for watch or view `id` gets.
    fn marks_for(&self, id: &str) -> Vec<yahui_protocol::trace::TraceMark> {
        if !self.traces.any() {
            return Vec::new();
        }
        let c = self.concerns.lock().unwrap().get(id).cloned();
        match c {
            Some((client, concern)) => self.traces.marks(&client, &concern),
            None => Vec::new(),
        }
    }

    fn has_catalog(&self) -> bool {
        self.has(CATALOG)
    }

    fn has(&self, protocol: &str) -> bool {
        self.negotiated
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|n| n.contains_key(protocol))
    }

    fn find_view(&self, id: &ViewId) -> Option<Arc<TerminalView>> {
        self.views
            .lock()
            .unwrap()
            .list
            .iter()
            .find(|v| &v.view_id == id)
            .cloned()
    }

    /// Removes a view; returns it when it was still listed.
    fn remove_view(&self, id: &ViewId) -> Option<Arc<TerminalView>> {
        let mut vs = self.views.lock().unwrap();
        let i = vs.list.iter().position(|v| &v.view_id == id)?;
        if let Some(key) = vs.owner.remove(id) {
            vs.unreserve(&key);
        }
        self.concerns.lock().unwrap().remove(id.as_str());
        Some(vs.list.remove(i))
    }
}

impl Views {
    fn unreserve(&mut self, key: &str) {
        if let Some(n) = self.reserved.get_mut(key) {
            *n -= 1;
            if *n == 0 {
                self.reserved.remove(key);
            }
        }
    }
}

/// The client a view is opened for: the caller's `client_id` behind a hub
/// (one per client connection), else this connection.
fn client_key(conn: &Conn, req: &Request<Value>) -> String {
    client_key_of(conn, req.caller.as_ref())
}

fn client_key_of(conn: &Conn, caller: Option<&Caller>) -> String {
    caller
        .map(|c| c.client_id.clone())
        .unwrap_or_else(|| format!("local-{}", conn.id))
}

/// Stops a view and releases its backend view in the background.
fn release_view(v: &Arc<TerminalView>) {
    if v.stop() {
        let v = v.clone();
        tokio::spawn(async move { v.control.close().await });
    }
}

impl Source {
    pub fn new(
        engine: Arc<Engine>,
        journal: Arc<Journal>,
        control: Option<Arc<dyn ControlMethods>>,
        cfg: SourceConfig,
    ) -> Arc<Source> {
        let net = SourceNet::new(Arc::new(Meter::new(LatencyKind::Call)));
        Source::with_net(engine, journal, control, cfg, net)
    }

    /// [`Source::new`] with the Network Debug state whose Herdr meter wraps
    /// the engine's backend ([`crate::backend::MeteredBackend`]).
    pub fn with_net(
        engine: Arc<Engine>,
        journal: Arc<Journal>,
        control: Option<Arc<dyn ControlMethods>>,
        cfg: SourceConfig,
        net: SourceNet,
    ) -> Arc<Source> {
        let agent = crate::agent::AgentService::new(engine.clone(), cfg.agent.clone());
        let files = crate::files::FileService::new(engine.clone(), &agent);
        let groups = Arc::new(crate::groups::GroupStore::open(
            cfg.groups_file.clone(),
            engine.config().watch_queue_bytes,
        ));
        let mutes = Arc::new(crate::mutes::MuteStore::open(cfg.mutes_file.clone()));
        engine.set_mutes(mutes.clone());
        let seen = Arc::new(crate::seen::SeenStore::open(cfg.seen_file.clone()));
        engine.set_seen(seen.clone());
        let shown = Arc::new(crate::shown::ShownStore::open(cfg.shown_file.clone()));
        engine.set_shown(shown.clone());
        let hues = Arc::new(crate::hues::HuesStore::open(cfg.hues_file.clone()));
        engine.set_hues(hues.clone());
        let tool: Arc<dyn crate::account_usage::Tool> = match &cfg.tools_dir {
            Some(d) => Arc::new(crate::tokscale::Tokscale::new(d.clone())),
            None => Arc::new(crate::account_usage::NoTool),
        };
        let account_usage = Arc::new(crate::account_usage::AccountUsage::open(
            engine.machine_id().clone(),
            cfg.account_usage_file.clone(),
            engine.cache_epoch().to_owned(),
            engine.config().watch_queue_bytes,
            tool,
        ));
        Arc::new(Source {
            files,
            groups,
            mutes,
            seen,
            shown,
            hues,
            account_usage,
            engine,
            journal,
            control,
            cfg,
            inflight: Arc::new(InFlight::default()),
            agent,
            net,
            traces: Traces::new(),
            next_conn: AtomicU64::new(1),
        })
    }

    fn machine_id(&self) -> &MachineId {
        self.engine.machine_id()
    }

    /// Serves one connection until the peer closes it.
    pub async fn serve<S>(self: Arc<Self>, stream: S)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (mut rd, wr) = tokio::io::split(stream);
        let conn = Arc::new(Conn {
            id: self.next_conn.fetch_add(1, Ordering::SeqCst),
            notify: Arc::new(Notify::new()),
            out: Mutex::new(VecDeque::new()),
            watches: Mutex::new(Vec::new()),
            views: Mutex::new(Views::default()),
            next_view: AtomicUsize::new(0),
            negotiated: Mutex::new(None),
            next_watch: AtomicU64::new(1),
            pending: AtomicUsize::new(0),
            reader_done: AtomicBool::new(false),
            meter: Arc::new(Meter::new(LatencyKind::Handling)),
            opened: Instant::now(),
            streams: Mutex::new(std::collections::HashMap::new()),
            file_streams: Arc::default(),
            stream_out: Mutex::new(VecDeque::new()),
            concerns: Mutex::new(std::collections::HashMap::new()),
            traces: self.traces.clone(),
        });
        self.net.conns.lock().unwrap().push(Arc::downgrade(&conn));
        debug!(conn = conn.id, "connection opened");
        let writer = tokio::spawn(write_loop(conn.clone(), wr));
        if let Err(e) = self.read_loop(&conn, &mut rd).await {
            debug!(conn = conn.id, error = %e, "connection read ended");
        }
        conn.reader_done.store(true, Ordering::SeqCst);
        for q in conn.watches.lock().unwrap().drain(..) {
            q.cancel();
        }
        // Forwarded connections end with the connection that carried them.
        let streams: Vec<Pump> = conn
            .streams
            .lock()
            .unwrap()
            .drain()
            .map(|(_, p)| p)
            .collect();
        for p in streams {
            p.peer_gone("connection_lost");
        }
        conn.stream_out.lock().unwrap().clear();
        // Closing the connection closes its views and their native connections.
        let views = {
            let mut vs = conn.views.lock().unwrap();
            vs.closed = true;
            vs.reserved.clear();
            vs.owner.clear();
            std::mem::take(&mut vs.list)
        };
        for v in views {
            if v.stop() {
                v.control.close().await;
            }
        }
        conn.notify.notify_one();
        let _ = writer.await;
        debug!(conn = conn.id, "connection closed");
    }

    async fn read_loop<R: AsyncRead + Unpin>(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        rd: &mut R,
    ) -> std::io::Result<()> {
        loop {
            let mut header = [0u8; HEADER_LEN];
            match rd.read_exact(&mut header).await {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(e) => return Err(e),
            }
            let len = u32::from_be_bytes(header) as usize;
            if len > MAX_FRAME_LEN {
                warn!(conn = conn.id, len, "oversize frame; closing connection");
                return Ok(());
            }
            let mut payload = vec![0u8; len];
            rd.read_exact(&mut payload).await?;
            self.on_frame(conn, &payload).await;
        }
    }

    async fn on_frame(self: &Arc<Self>, conn: &Arc<Conn>, payload: &[u8]) {
        let read_at = Instant::now();
        let frame_len = HEADER_LEN + payload.len();
        if yahui_protocol::forward::is_stream_frame(payload) {
            conn.meter
                .record(Direction::In, Purpose::Forward, frame_len);
            if let Some(f) = yahui_protocol::forward::decode(payload) {
                let p = conn.streams.lock().unwrap().get(&f.stream_id).cloned();
                // Frames of a stream that already ended are dropped.
                if let Some(p) = p {
                    p.on_frame(&f);
                }
            }
            return;
        }
        let v: Value = match serde_json::from_slice(payload) {
            Ok(v) => v,
            Err(e) => {
                conn.meter.record(Direction::In, Purpose::Other, frame_len);
                conn.respond(
                    None,
                    Err(RpcError {
                        code: PARSE_ERROR,
                        message: format!("parse error: {e}"),
                        data: None,
                    })
                    .into(),
                    Purpose::Other,
                );
                return;
            }
        };
        let purpose = Purpose::of_message(&v).unwrap_or(Purpose::Other);
        conn.meter.record(Direction::In, purpose, frame_len);
        let is_request = v.get("method").is_some() && v.get("id").is_some();
        if !is_request {
            // Notifications and responses from the peer carry nothing we act on.
            return;
        }
        let req: Request<Value> = match serde_json::from_value(v.clone()) {
            Ok(r) => r,
            Err(e) => {
                let id = v
                    .get("id")
                    .and_then(Value::as_str)
                    .map(|s| RequestId(s.to_owned()));
                conn.respond(
                    id,
                    Err(RpcError {
                        code: INVALID_REQUEST,
                        message: format!("invalid request: {e}"),
                        data: None,
                    })
                    .into(),
                    purpose,
                );
                return;
            }
        };
        let hello_done = conn.negotiated.lock().unwrap().is_some();
        if req.method == SESSION_HELLO {
            // Handled inline so that later requests see the negotiation.
            let reply = self.hello(conn, &req, hello_done);
            conn.respond(Some(req.id), reply.into(), purpose);
            return;
        }
        if !hello_done {
            conn.respond(
                Some(req.id),
                Err(RpcError {
                    code: INVALID_REQUEST,
                    message: "session.hello must be the first request".into(),
                    data: None,
                })
                .into(),
                purpose,
            );
            return;
        }
        // A traced request (one `Option` check otherwise).
        let trace = req
            .trace
            .as_ref()
            .and_then(|t| self.traces.arrive(&client_key(conn, &req), t, &req.params));
        if req.method == TERMINAL_VIEW_SEND {
            // Checked in read order; dispatched in order by the view's task.
            if let Err(e) = self.view_send(conn, &req, trace.clone()).await {
                let timing = trace.map(|t| source_timing(&t, None));
                conn.respond_timed(Some(req.id), Err(e).into(), purpose, timing);
            }
            return;
        }
        conn.pending.fetch_add(1, Ordering::SeqCst);
        let this = self.clone();
        let conn = conn.clone();
        tokio::spawn(async move {
            let id = req.id.clone();
            let reply = crate::trace::scope(trace.clone(), this.handle(&conn, req)).await;
            conn.meter.request(purpose, read_at.elapsed(), reply.result.is_err());
            let timing = trace.map(|t| source_timing(&t, reply.result.as_ref().ok()));
            conn.respond_timed(Some(id), reply, purpose, timing);
            conn.pending.fetch_sub(1, Ordering::SeqCst);
            conn.notify.notify_one();
        });
    }

    fn hello(&self, conn: &Conn, req: &Request<Value>, again: bool) -> Result<Value, RpcError> {
        if again {
            return Err(RpcError {
                code: INVALID_REQUEST,
                message: "session.hello was already sent on this connection".into(),
                data: None,
            });
        }
        let p: HelloParams = req.parse_params().map_err(invalid_params)?;
        let offered = offered_protocols();
        let versions = negotiate(&offered, &p.protocols);
        info!(conn = conn.id, protocols = ?versions, "hello");
        *conn.negotiated.lock().unwrap() = Some(versions.clone());
        let mut capabilities = vec![];
        if versions.contains_key(CATALOG) {
            capabilities.extend(
                [
                    "catalog.read",
                    "catalog.watch",
                    "command.submit",
                    "command.resolve",
                    "worktree.list",
                ]
                .map(String::from),
            );
        }
        if versions.contains_key(TERMINAL) {
            capabilities.push("terminal.view".to_owned());
        }
        if versions.contains_key(FILES) {
            capabilities.extend(FILES_METHODS.map(String::from));
        }
        if versions.contains_key(GIT) {
            capabilities.extend(GIT_METHODS.map(String::from));
        }
        if versions.contains_key(FORWARD) {
            capabilities.extend(FORWARD_METHODS.map(String::from));
        }
        if versions.contains_key(ATTACHMENT) {
            capabilities.extend(ATTACHMENT_METHODS.map(String::from));
        }
        if versions.contains_key(GROUPS) {
            capabilities.extend(GROUPS_METHODS.map(String::from));
        }
        if versions.contains_key(ACCOUNT_USAGE) {
            capabilities.extend(ACCOUNT_USAGE_METHODS.map(String::from));
        }
        if versions.contains_key(AGENT) {
            capabilities.extend(
                [AGENT_WATCH, AGENT_HISTORY, AGENT_ITEMS, AGENT_CONTENT_READ, AGENT_REREAD, AGENT_SCREEN, AGENT_COMMANDS].map(String::from),
            );
        }
        Ok(to_value(SourceHelloResult {
            base: HelloResult {
                gateway_id: self.machine_id().as_str().into(),
                protocols: versions,
                capabilities,
                cache_epoch: self.engine.cache_epoch().to_owned(),
                connection: ConnectionInfo {
                    id: format!("conn-{}", conn.id).into(),
                    route: Route::Loopback,
                    endpoint_id: None,
                    authenticated: true,
                },
                limits: Limits {
                    max_message_bytes: MAX_FRAME_LEN as u64,
                    max_page_items: 200,
                    max_watch_queue_bytes: self.engine.config().watch_queue_bytes as u64,
                },
                // Hub ↔ source links are not compressed (a local socket,
                // or ssh with its own `Compression` option).
                compression: None,
            },
            machine_id: self.machine_id().clone(),
            role: "source".to_owned(),
            supported_protocols: offered,
            gateway_version: self.cfg.gateway_version.clone(),
        }))
    }

    fn check_machine(&self, m: &MachineId) -> Result<(), RpcError> {
        if m == self.machine_id() {
            return Ok(());
        }
        let mut details = serde_json::Map::new();
        details.insert("machine_id".into(), json!(self.machine_id()));
        Err(RpcError::business(
            &ApiError::new(
                ApiErrorCode::TargetStale,
                format!("this source is machine {}, not {m}", self.machine_id()),
                Retry::AfterResync,
            )
            .with_details(details),
        ))
    }

    async fn handle(self: &Arc<Self>, conn: &Arc<Conn>, req: Request<Value>) -> Reply {
        let method = req.method.as_str();
        match method {
            // Network Debug (read-only; counted as `debug` traffic).
            NETWORK_SNAPSHOT => return Ok(to_value(self.net.snapshot(self.machine_id()))).into(),
            NETWORK_RESET => {
                self.net.reset();
                return Ok(json!({"reset": true})).into();
            }
            _ => {}
        }
        if catalog_method(method) && !conn.has_catalog() {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the catalog protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if terminal_method(method) && !conn.has(TERMINAL) {
            return Err(terminal_unavailable()).into();
        }
        let git_read = method == FILES_READ
            && req
                .params
                .get("version")
                .and_then(|v| v.get("kind"))
                .and_then(Value::as_str)
                .is_some_and(|k| k != "worktree");
        if (GIT_METHODS.contains(&method) || git_read) && !conn.has(GIT) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the git protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if FORWARD_METHODS.contains(&method) && !conn.has(FORWARD) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the forward protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if ATTACHMENT_METHODS.contains(&method) && !conn.has(ATTACHMENT) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the attachment protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if FILES_METHODS.contains(&method) && !conn.has(FILES) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the files protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if GROUPS_METHODS.contains(&method) && !conn.has(GROUPS) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the groups protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if ACCOUNT_USAGE_METHODS.contains(&method) && !conn.has(ACCOUNT_USAGE) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the account_usage protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        if agent_method(method) && !conn.has(AGENT) {
            return Err(biz(
                ApiErrorCode::ProtocolUnavailable,
                "the agent protocol was not negotiated on this connection",
                Retry::Never,
            ))
            .into();
        }
        match method {
            CATALOG_GET => (|| {
                let p: CatalogParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                Ok(to_value(CatalogGetResult {
                    cache_epoch: self.engine.cache_epoch().to_owned(),
                    snapshot: self.engine.snapshot(),
                }))
            })()
            .into(),
            CATALOG_WATCH => self.catalog_watch(conn, &req),
            WATCH_CLOSE => (|| {
                let p: WatchCloseParams = req.parse_params().map_err(invalid_params)?;
                let mut ws = conn.watches.lock().unwrap();
                let closed = match ws.iter().position(|q| q.watch_id == p.watch_id) {
                    Some(i) => {
                        ws.remove(i).cancel();
                        conn.concerns.lock().unwrap().remove(p.watch_id.as_str());
                        true
                    }
                    None => false,
                };
                Ok(to_value(WatchCloseResult { closed }))
            })()
            .into(),
            COMMAND_SUBMIT => self.command_submit(conn, &req).await.into(),
            COMMAND_GET => self.command_get(&req).await.into(),
            // Optional host telemetry, independent of agent and catalog versions.
            yahui_protocol::resources::MACHINE_RESOURCES => {
                let result = async {
                    let p: CatalogParams = req.parse_params().map_err(invalid_params)?;
                    self.check_machine(&p.machine_id)?;
                    crate::resources::read().await.map(to_value).map_err(|_| RpcError {
                        code: -32603, message: "resource sampling unavailable".into(), data: None,
                    })
                }.await;
                result.into()
            }
            // The network debug capsule's round trip to this machine.
            SOURCE_PING => (|| {
                let p: CatalogParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                Ok(serde_json::json!({}))
            })()
            .into(),
            COMMAND_RESOLVE => self.command_resolve(&req).await.into(),
            WORKTREE_LIST => self.worktree_list(&req).await.into(),
            WORKSPACE_SHOWN => self.workspace_shown(&req).await.into(),
            TERMINAL_VIEW_OPEN => self.view_open(conn, &req).await,
            TERMINAL_VIEW_CLOSE => self.view_close(conn, &req).await.into(),
            TERMINAL_VIEW_READ_SELECTION => self.view_read_selection(conn, &req).await.into(),
            AGENT_WATCH => self.agent_watch(conn, &req).await,
            AGENT_HISTORY => async {
                let p: AgentHistoryParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self.agent.history(p).await.map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            AGENT_ITEMS => async {
                let p: AgentItemsParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                if p.ids.is_empty() == p.runs.is_empty() {
                    return Err(invalid_params("give exactly one of ids and runs"));
                }
                if p.ids.len().max(p.runs.len()) > PAGE_MAX_ITEMS as usize {
                    return Err(invalid_params(format!("at most {PAGE_MAX_ITEMS} ids or runs")));
                }
                let r = self.agent.items(p).await.map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            AGENT_REREAD => async {
                let p: AgentRereadParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self.agent.reread_record(p).await.map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            AGENT_COMMANDS => async {
                let p: AgentCommandsParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self.agent.commands(p).await.map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            AGENT_SCREEN => async {
                let p: AgentScreenParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self.agent.screen(p).await.map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            FILES_LIST => async {
                let p: FilesListParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .list(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            FILES_STAT => async {
                let p: FilesStatParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .stat(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            FILES_READ => async {
                let p: FilesReadParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .read(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            FILES_RESOLVE => async {
                let p: FilesResolveParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .resolve(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            FILES_CHECK => async {
                let p: FilesCheckParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .check(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            FILES_WATCH => self.files_watch(conn, &req).await,
            FILES_STREAM => self.files_stream(conn, &req).await,
            FORWARD_PROBE => async {
                let p: ForwardProbeParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                check_forward(&req, p.port)?;
                let (_, addr) = crate::forward::connect_loopback(
                    p.port,
                    yahui_protocol::forward::CONNECT_TIMEOUT,
                )
                .await
                .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(ForwardProbeResult {
                    port: p.port,
                    address: addr.to_string(),
                }))
            }
            .await
            .into(),
            FORWARD_CONNECT => self.forward_connect(conn, &req).await,
            ATTACHMENT_BEGIN => async {
                let p: AttachmentBeginParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let store = self.attachment_store(&req)?;
                let mime = p.mime.clone().or_else(|| yahui_protocol::attachment::mime_from_name(&p.name).map(str::to_owned));
                self.agent
                    .attachment_target(&p.target, mime.as_deref())
                    .map_err(|e| RpcError::business(&e))?;
                let device = crate::attachment::device_of(req.caller.as_ref());
                let r = tokio::task::spawn_blocking(move || {
                    store.begin(&device, &p.target, &p.name, p.size, &p.sha256, mime.as_deref())
                })
                .await
                .map_err(|e| invalid_params(e.to_string()))?
                .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            ATTACHMENT_WRITE => self.attachment_write(conn, &req).await,
            ATTACHMENT_FINISH => async {
                let p: AttachmentIdParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let store = self.attachment_store(&req)?;
                let device = crate::attachment::device_of(req.caller.as_ref());
                let r = store
                    .finish(&device, p.attachment_id.as_str())
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            ATTACHMENT_ABORT => async {
                let p: AttachmentIdParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let store = self.attachment_store(&req)?;
                let device = crate::attachment::device_of(req.caller.as_ref());
                let aborted = tokio::task::spawn_blocking(move || store.abort(&device, p.attachment_id.as_str()))
                    .await
                    .unwrap_or(false);
                Ok(to_value(AttachmentAbortResult { aborted }))
            }
            .await
            .into(),
            ATTACHMENT_REFERENCE => async {
                let p: AttachmentReferenceParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let store = self.attachment_store(&req)?;
                if !crate::attachment::is_local(req.caller.as_ref()) {
                    return Err(biz(
                        ApiErrorCode::Forbidden,
                        "only a client on this machine may refer to its files; upload the file",
                        Retry::Never,
                    ));
                }
                let mime = yahui_protocol::attachment::mime_from_name(&p.path);
                self.agent
                    .attachment_target(&p.target, mime)
                    .map_err(|e| RpcError::business(&e))?;
                let device = crate::attachment::device_of(req.caller.as_ref());
                let r = tokio::task::spawn_blocking(move || store.reference(&device, &p.target, &p.path))
                    .await
                    .map_err(|e| invalid_params(e.to_string()))?
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            GIT_STATUS => async {
                let p: GitStatusParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .git_status(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            GIT_DIFF => async {
                let p: GitDiffParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self
                    .files
                    .git_diff(p, view_only(&req))
                    .await
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            GIT_WATCH => self.git_watch(conn, &req).await,
            GROUPS_WATCH => self.groups_watch(conn, &req),
            ACCOUNT_USAGE_WATCH => self.account_usage_watch(conn, &req),
            ACCOUNT_USAGE_CONFIGURE | ACCOUNT_USAGE_CHECK => self.account_usage_write(&req).await.into(),
            GROUPS_CREATE | GROUPS_RENAME | GROUPS_DELETE | GROUPS_ADD_MEMBER
            | GROUPS_REMOVE_MEMBER => self.groups_write(&req).await.into(),
            AGENT_CONTENT_READ => async {
                let p: ContentReadParams = req.parse_params().map_err(invalid_params)?;
                self.check_machine(&p.machine_id)?;
                let r = self.agent.read_content(p).await.map_err(|e| RpcError::business(&e))?;
                Ok(to_value(r))
            }
            .await
            .into(),
            m => match &self.control {
                Some(c) if c.handles(m) => c
                    .call_async(m, &req.params)
                    .await
                    .map_err(|e| RpcError::business(&e))
                    .into(),
                _ => Err(RpcError::method_not_found(m)).into(),
            },
        }
    }

    fn catalog_watch(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let p: CatalogParams = match req.parse_params() {
            Ok(p) => p,
            Err(e) => return Err(invalid_params(e)).into(),
        };
        if let Err(e) = self.check_machine(&p.machine_id) {
            return Err(e).into();
        }
        let watch_id = WatchId::from(format!(
            "w{}",
            conn.next_watch.fetch_add(1, Ordering::SeqCst)
        ));
        let (snapshot, q) = self.engine.watch(watch_id.clone(), conn.notify.clone());
        conn.concerns
            .lock()
            .unwrap()
            .insert(watch_id.to_string(), (client_key(conn, req), Concern::Catalog));
        conn.watches.lock().unwrap().push(q.clone());
        Reply {
            result: Ok(to_value(CatalogWatchResult {
                watch_id,
                cache_epoch: self.engine.cache_epoch().to_owned(),
                seq: 0.into(),
                snapshot,
            })),
            activate: Some(Activate::Watch(q)),
        }
    }

    /// `groups.watch`: the store's list now, `groups.changed` through the
    /// watch queue once the response is written. Open to read callers.
    fn groups_watch(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let p: GroupsWatchParams = match req.parse_params() {
            Ok(p) => p,
            Err(e) => return Err(invalid_params(e)).into(),
        };
        if let Err(e) = self.check_machine(&p.machine_id) {
            return Err(e).into();
        }
        let watch_id = WatchId::from(format!(
            "gp{}",
            conn.next_watch.fetch_add(1, Ordering::SeqCst)
        ));
        let (result, q) = self.groups.watch(watch_id, conn.notify.clone());
        conn.watches.lock().unwrap().push(q.clone());
        Reply {
            result: Ok(to_value(result)),
            activate: Some(Activate::Watch(q)),
        }
    }

    /// The five `groups.*` writes: control callers only (the hub checks
    /// first; this is the second check). The change is answered with its
    /// revision; every watcher gets the new list.
    async fn groups_write(&self, req: &Request<Value>) -> Result<Value, RpcError> {
        use crate::groups::GroupOp;
        let (machine, op) = match req.method.as_str() {
            GROUPS_CREATE => {
                let p: GroupsCreateParams = req.parse_params().map_err(invalid_params)?;
                (p.machine_id, GroupOp::Create { group_id: p.group_id, name: p.name, members: p.members })
            }
            GROUPS_RENAME => {
                let p: GroupsRenameParams = req.parse_params().map_err(invalid_params)?;
                (p.machine_id, GroupOp::Rename { group_id: p.group_id, name: p.name })
            }
            GROUPS_DELETE => {
                let p: GroupsDeleteParams = req.parse_params().map_err(invalid_params)?;
                (p.machine_id, GroupOp::Delete { group_id: p.group_id })
            }
            GROUPS_ADD_MEMBER => {
                let p: GroupsAddMemberParams = req.parse_params().map_err(invalid_params)?;
                (p.machine_id, GroupOp::AddMember { group_id: p.group_id, member: p.member })
            }
            _ => {
                let p: GroupsRemoveMemberParams = req.parse_params().map_err(invalid_params)?;
                (p.machine_id, GroupOp::RemoveMembers { group_id: p.group_id, members: p.members })
            }
        };
        self.check_machine(&machine)?;
        if view_only(req) {
            return Err(biz(
                ApiErrorCode::Forbidden,
                "changing groups needs control permission",
                Retry::Never,
            ));
        }
        let store = self.groups.clone();
        let revision = tokio::task::spawn_blocking(move || store.write(op))
            .await
            .map_err(|e| invalid_params(e.to_string()))?
            .map_err(|e| RpcError::business(&e))?;
        Ok(to_value(GroupsWriteResult { revision }))
    }

    /// `account_usage.watch`: the machine's state now,
    /// `account_usage.changed` through the watch queue once the response is
    /// written. Open to read callers.
    fn account_usage_watch(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let p: AccountUsageWatchParams = match req.parse_params() {
            Ok(p) => p,
            Err(e) => return Err(invalid_params(e)).into(),
        };
        if let Err(e) = self.check_machine(&p.machine_id) {
            return Err(e).into();
        }
        let watch_id = WatchId::from(format!(
            "au{}",
            conn.next_watch.fetch_add(1, Ordering::SeqCst)
        ));
        let (result, q) = self.account_usage.watch(watch_id, conn.notify.clone());
        conn.watches.lock().unwrap().push(q.clone());
        Reply {
            result: Ok(to_value(result)),
            activate: Some(Activate::Watch(q)),
        }
    }

    /// `account_usage.configure` and `account_usage.check`: control callers
    /// only (the hub checks first; this is the second check).
    async fn account_usage_write(&self, req: &Request<Value>) -> Result<Value, RpcError> {
        let configure = req.method == ACCOUNT_USAGE_CONFIGURE;
        let (machine, settings) = if configure {
            let p: AccountUsageConfigureParams = req.parse_params().map_err(invalid_params)?;
            (p.machine_id, Some(p.settings))
        } else {
            let p: AccountUsageCheckParams = req.parse_params().map_err(invalid_params)?;
            (p.machine_id, None)
        };
        self.check_machine(&machine)?;
        if view_only(req) {
            return Err(biz(
                ApiErrorCode::Forbidden,
                "changing account usage needs control permission",
                Retry::Never,
            ));
        }
        let usage = self.account_usage.clone();
        match settings {
            Some(s) => {
                let settings = tokio::task::spawn_blocking(move || usage.configure(s))
                    .await
                    .map_err(|e| invalid_params(e.to_string()))?
                    .map_err(|e| RpcError::business(&e))?;
                Ok(to_value(AccountUsageConfigureResult { settings }))
            }
            None => {
                usage.check();
                Ok(json!({}))
            }
        }
    }

    /// `files.watch`: the state now, `files.changed` through the watch queue
    /// once the response is written.
    async fn files_watch(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let p: FilesWatchParams = match req.parse_params() {
            Ok(p) => p,
            Err(e) => return Err(invalid_params(e)).into(),
        };
        if let Err(e) = self.check_machine(&p.machine_id) {
            return Err(e).into();
        }
        let open = conn
            .watches
            .lock()
            .unwrap()
            .iter()
            .filter(|q| q.watch_id.as_str().starts_with("fw") && !q.is_closed())
            .count();
        if open >= WATCHES_MAX {
            let mut d = serde_json::Map::new();
            d.insert("max_watches".into(), json!(WATCHES_MAX));
            return Err(RpcError::business(
                &ApiError::new(
                    ApiErrorCode::ResourceLimit,
                    format!("a connection may watch at most {WATCHES_MAX} files"),
                    Retry::UserAction,
                )
                .with_details(d),
            ))
            .into();
        }
        match self
            .files
            .watch(p, view_only(req), conn.notify.clone())
            .await
        {
            Ok((result, q)) => {
                conn.watches.lock().unwrap().push(q.clone());
                Reply {
                    result: Ok(to_value(result)),
                    activate: Some(Activate::Watch(q)),
                }
            }
            Err(e) => Err(RpcError::business(&e)).into(),
        }
    }

    /// `forward.connect`: connects to the loopback port; the connection
    /// becomes stream `stream_id` of this connection, read once the answer
    /// is written.
    async fn forward_connect(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let r = async {
            let p: ForwardConnectParams = req.parse_params().map_err(invalid_params)?;
            self.check_machine(&p.machine_id)?;
            check_forward(req, p.port)?;
            {
                let st = conn.streams.lock().unwrap();
                if st.contains_key(&p.stream_id) {
                    return Err(invalid_params(format!(
                        "stream {} is in use on this connection",
                        p.stream_id
                    )));
                }
                if st.len() >= STREAMS_PER_CONNECTION_MAX {
                    let mut d = serde_json::Map::new();
                    d.insert("max_streams".into(), json!(STREAMS_PER_CONNECTION_MAX));
                    return Err(RpcError::business(
                        &ApiError::new(
                            ApiErrorCode::ResourceLimit,
                            format!("a connection may carry at most {STREAMS_PER_CONNECTION_MAX} forwarded connections"),
                            Retry::Safe,
                        )
                        .with_details(d),
                    ));
                }
            }
            let (tcp, addr) = crate::forward::connect_loopback(
                p.port,
                yahui_protocol::forward::CONNECT_TIMEOUT,
            )
            .await
            .map_err(|e| RpcError::business(&e))?;
            let id = p.stream_id;
            let weak = Arc::downgrade(conn);
            let pump = Pump::new(
                id,
                tcp,
                Arc::new(ConnSink(weak.clone())),
                PumpOptions::default(),
                Arc::default(),
                move |end| {
                    debug!(stream = id, ?end, "forwarded connection ended");
                    if let Some(c) = weak.upgrade() {
                        c.streams.lock().unwrap().remove(&id);
                    }
                },
            );
            {
                let mut st = conn.streams.lock().unwrap();
                if conn.reader_done.load(Ordering::SeqCst) || st.contains_key(&id) {
                    drop(st);
                    pump.peer_gone("connection_lost");
                    return Err(invalid_params(format!("stream {id} is in use on this connection")));
                }
                st.insert(id, pump.clone());
            }
            Ok((
                to_value(ForwardConnectResult {
                    stream_id: id,
                    address: addr.to_string(),
                }),
                pump,
            ))
        }
        .await;
        match r {
            Ok((v, pump)) => Reply {
                result: Ok(v),
                activate: Some(Activate::Stream(pump)),
            },
            Err(e) => Err(e).into(),
        }
    }

    /// The attachment store for a caller with control permission.
    fn attachment_store(
        &self,
        req: &Request<Value>,
    ) -> Result<Arc<crate::attachment::AttachmentStore>, RpcError> {
        if view_only(req) {
            return Err(biz(
                ApiErrorCode::Forbidden,
                "attachments need control permission",
                Retry::Never,
            ));
        }
        self.agent.attachments.clone().ok_or_else(|| {
            biz(
                ApiErrorCode::NotSupported,
                "this machine has no attachment store",
                Retry::Never,
            )
        })
    }

    /// `attachment.write`: stream `stream_id` of this connection appends to
    /// the upload from `offset` (its `DATA` is written to the file; this
    /// end sends nothing but its `EOF` and the acknowledgements). The
    /// stream starts once the answer is written.
    async fn attachment_write(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let r = async {
            let p: AttachmentWriteParams = req.parse_params().map_err(invalid_params)?;
            self.check_machine(&p.machine_id)?;
            let store = self.attachment_store(req)?;
            {
                let st = conn.streams.lock().unwrap();
                if st.contains_key(&p.stream_id) {
                    return Err(invalid_params(format!(
                        "stream {} is in use on this connection",
                        p.stream_id
                    )));
                }
                if st.len() >= STREAMS_PER_CONNECTION_MAX {
                    return Err(biz(
                        ApiErrorCode::ResourceLimit,
                        format!("a connection may carry at most {STREAMS_PER_CONNECTION_MAX} streams"),
                        Retry::Safe,
                    ));
                }
            }
            let device = crate::attachment::device_of(req.caller.as_ref());
            let att = p.attachment_id.to_string();
            let slot = store
                .open_write(&device, &att, p.offset)
                .await
                .map_err(|e| RpcError::business(&e))?;
            let id = p.stream_id;
            let weak = Arc::downgrade(conn);
            let ended_rx = slot.ended.subscribe();
            let ended = slot.ended;
            let store2 = store.clone();
            let att2 = att.clone();
            let pump = Pump::with_io(
                id,
                tokio::io::empty(),
                slot.sink,
                Arc::new(ConnSink(weak.clone())),
                PumpOptions::default(),
                Arc::default(),
                move |end| {
                    debug!(stream = id, attachment = %att2, ?end, "upload stream ended");
                    if let Some(c) = weak.upgrade() {
                        c.streams.lock().unwrap().remove(&id);
                    }
                    store2.writer_ended(&att2, id);
                    let _ = ended.send(true);
                },
            );
            {
                let mut st = conn.streams.lock().unwrap();
                if conn.reader_done.load(Ordering::SeqCst) || st.contains_key(&id) {
                    drop(st);
                    pump.peer_gone("connection_lost");
                    return Err(invalid_params(format!("stream {id} is in use on this connection")));
                }
                st.insert(id, pump.clone());
            }
            store.writer_started(&att, pump.clone(), ended_rx);
            Ok((
                to_value(AttachmentWriteResult {
                    stream_id: id,
                    offset: p.offset,
                }),
                pump,
            ))
        }
        .await;
        match r {
            Ok((v, pump)) => Reply {
                result: Ok(v),
                activate: Some(Activate::Stream(pump)),
            },
            Err(e) => Err(e).into(),
        }
    }

    /// `files.stream`: bytes of an audio or video file as stream
    /// `stream_id` of this connection. This end sends the range and its
    /// `EOF` (a file that ends sooner: `RESET changed`); the peer sends
    /// nothing but `ACK`s, its `EOF` or a `RESET`. The file is read only
    /// once the answer is written, and only while the window has room.
    async fn files_stream(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let r = async {
            let p: FilesStreamParams = req.parse_params().map_err(invalid_params)?;
            self.check_machine(&p.machine_id)?;
            {
                let st = conn.streams.lock().unwrap();
                if st.contains_key(&p.stream_id) {
                    return Err(invalid_params(format!(
                        "stream {} is in use on this connection",
                        p.stream_id
                    )));
                }
                if st.len() >= STREAMS_PER_CONNECTION_MAX {
                    return Err(biz(
                        ApiErrorCode::ResourceLimit,
                        format!("a connection may carry at most {STREAMS_PER_CONNECTION_MAX} streams"),
                        Retry::Safe,
                    ));
                }
            }
            let slot = FileStreamSlot::take(&conn.file_streams).ok_or_else(|| {
                let mut d = serde_json::Map::new();
                d.insert("max_streams".into(), json!(FILE_STREAMS_MAX));
                RpcError::business(
                    &ApiError::new(
                        ApiErrorCode::ResourceLimit,
                        format!("a connection may hold at most {FILE_STREAMS_MAX} media streams"),
                        Retry::Safe,
                    )
                    .with_details(d),
                )
            })?;
            let (result, file) = self
                .files
                .stream_open(p, view_only(req))
                .await
                .map_err(|e| RpcError::business(&e))?;
            let id = result.stream_id;
            let weak = Arc::downgrade(conn);
            let shrank = weak.clone();
            let range = crate::files::StreamRange::new(file, result.length, move || {
                let Some(c) = shrank.upgrade() else { return };
                let pump = c.streams.lock().unwrap().get(&id).cloned();
                if let Some(p) = pump {
                    p.reset("changed");
                }
            });
            let pump = Pump::with_io(
                id,
                range,
                tokio::io::sink(),
                Arc::new(ConnSink(weak.clone())),
                PumpOptions::default(),
                Arc::default(),
                move |end| {
                    debug!(stream = id, ?end, "media stream ended");
                    drop(slot);
                    if let Some(c) = weak.upgrade() {
                        c.streams.lock().unwrap().remove(&id);
                    }
                },
            );
            {
                let mut st = conn.streams.lock().unwrap();
                if conn.reader_done.load(Ordering::SeqCst) || st.contains_key(&id) {
                    drop(st);
                    pump.peer_gone("connection_lost");
                    return Err(invalid_params(format!("stream {id} is in use on this connection")));
                }
                st.insert(id, pump.clone());
            }
            Ok((to_value(result), pump))
        }
        .await;
        match r {
            Ok((v, pump)) => Reply {
                result: Ok(v),
                activate: Some(Activate::Stream(pump)),
            },
            Err(e) => Err(e).into(),
        }
    }

    /// `git.watch`: the stamp now, `git.changed` through the watch queue
    /// once the response is written.
    async fn git_watch(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let p: GitWatchParams = match req.parse_params() {
            Ok(p) => p,
            Err(e) => return Err(invalid_params(e)).into(),
        };
        if let Err(e) = self.check_machine(&p.machine_id) {
            return Err(e).into();
        }
        let open = conn
            .watches
            .lock()
            .unwrap()
            .iter()
            .filter(|q| q.watch_id.as_str().starts_with("gw") && !q.is_closed())
            .count();
        if open >= GIT_WATCHES_MAX {
            let mut d = serde_json::Map::new();
            d.insert("max_watches".into(), json!(GIT_WATCHES_MAX));
            return Err(RpcError::business(
                &ApiError::new(
                    ApiErrorCode::ResourceLimit,
                    format!("a connection may watch at most {GIT_WATCHES_MAX} repositories"),
                    Retry::UserAction,
                )
                .with_details(d),
            ))
            .into();
        }
        match self
            .files
            .git_watch(p, view_only(req), conn.notify.clone())
            .await
        {
            Ok((result, q)) => {
                conn.watches.lock().unwrap().push(q.clone());
                Reply {
                    result: Ok(to_value(result)),
                    activate: Some(Activate::Watch(q)),
                }
            }
            Err(e) => Err(RpcError::business(&e)).into(),
        }
    }

    /// `agent.watch`: the snapshot now, patches through the watch queue
    /// once the response is written (like `catalog.watch`).
    async fn agent_watch(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        let p: AgentWatchParams = match req.parse_params() {
            Ok(p) => p,
            Err(e) => return Err(invalid_params(e)).into(),
        };
        if let Err(e) = self.check_machine(&p.machine_id) {
            return Err(e).into();
        }
        let view_only = req.caller.as_ref().is_some_and(|c| !c.may_write());
        let conversation = p.conversation_id.to_string();
        match self.agent.watch(p, conn.notify.clone(), view_only).await {
            Ok((result, q)) => {
                let concern = Concern::Conversation {
                    conversation,
                    terminal: result.snapshot.conversation.terminal_id.as_ref().map(|t| t.to_string()),
                };
                conn.concerns
                    .lock()
                    .unwrap()
                    .insert(q.watch_id.to_string(), (client_key(conn, req), concern));
                conn.watches.lock().unwrap().push(q.clone());
                Reply {
                    result: Ok(to_value(result)),
                    activate: Some(Activate::Watch(q)),
                }
            }
            Err(e) => Err(RpcError::business(&e)).into(),
        }
    }

    // -----------------------------------------------------------------
    // Terminal views (`terminal.view.*`, see crate::terminal_view and crate::view)

    async fn view_open(self: &Arc<Self>, conn: &Arc<Conn>, req: &Request<Value>) -> Reply {
        match self.try_view_open(conn, req).await {
            Ok((v, view)) => Reply {
                result: Ok(v),
                activate: Some(Activate::View(view)),
            },
            Err(e) => Err(e).into(),
        }
    }

    async fn try_view_open(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        req: &Request<Value>,
    ) -> Result<(Value, Arc<TerminalView>), RpcError> {
        let p: TerminalViewOpenParams = req.parse_params().map_err(invalid_params)?;
        check_control(req.caller.as_ref())?;
        self.check_machine(&p.machine_id)?;
        let target = p
            .target()
            .ok_or_else(|| invalid_params("give exactly one of tab_id and terminal_id"))?;
        if !p.geometry_valid() {
            return Err(invalid_params("cols/rows outside 2..=500 x 2..=300"));
        }
        // Reserve one of the client's view slots.
        let client_key = client_key(conn, req);
        {
            let mut vs = conn.views.lock().unwrap();
            if vs.closed {
                return Err(biz(
                    ApiErrorCode::TargetStale,
                    "the connection is closing",
                    Retry::Never,
                ));
            }
            if vs.reserved.get(&client_key).copied().unwrap_or(0) >= self.cfg.max_views {
                let mut d = serde_json::Map::new();
                d.insert("max_views".into(), json!(self.cfg.max_views));
                return Err(RpcError::business(
                    &ApiError::new(
                        ApiErrorCode::ResourceLimit,
                        format!(
                            "a client connection may hold at most {} terminal views",
                            self.cfg.max_views
                        ),
                        Retry::UserAction,
                    )
                    .with_details(d),
                ));
            }
            *vs.reserved.entry(client_key.clone()).or_default() += 1;
        }
        let r = self.open_reserved(conn, &client_key, &p, target).await;
        if r.is_err() {
            conn.views.lock().unwrap().unreserve(&client_key);
        }
        r
    }

    async fn open_reserved(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        client_key: &str,
        p: &TerminalViewOpenParams,
        target: TerminalViewTarget<'_>,
    ) -> Result<(Value, Arc<TerminalView>), RpcError> {
        let (kind, public) = match target {
            TerminalViewTarget::Tab(t) => (IdKind::Tab, t.as_str()),
            TerminalViewTarget::Terminal(t) => (IdKind::Terminal, t.as_str()),
        };
        let (rt, native) = self.engine.locate(kind, public).ok_or_else(|| {
            biz(
                ApiErrorCode::TargetStale,
                format!("no {} {public} in the current catalog", kind.name()),
                Retry::AfterResync,
            )
        })?;
        if rt.epoch != p.runtime_epoch {
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the runtime epoch changed",
                Retry::AfterResync,
            ));
        }
        if !rt.live {
            return Err(biz(
                ApiErrorCode::RuntimeOffline,
                "the runtime is stale or unreachable",
                Retry::AfterResync,
            ));
        }
        if !rt
            .capabilities
            .iter()
            .any(|c| c == TERMINAL_VIEW_CAPABILITY)
        {
            return Err(biz(
                ApiErrorCode::CapabilityUnavailable,
                "this runtime does not serve terminal views",
                Retry::Never,
            ));
        }
        let (tx, rx) = view_channel(self.cfg.views.clone(), conn.notify.clone());
        let handle = self
            .engine
            .backend()
            .open_view(
                ViewRequest {
                    session: rt.session.clone(),
                    epoch: rt.epoch.clone(),
                    target: match target {
                        TerminalViewTarget::Tab(_) => ViewTarget::Tab(native),
                        TerminalViewTarget::Terminal(_) => ViewTarget::Terminal(native),
                    },
                    cols: p.cols,
                    rows: p.rows,
                    // Only this runtime's terminals; others are skipped.
                    terminals: p
                        .terminals
                        .iter()
                        .filter_map(|t| {
                            let (trt, native) =
                                self.engine.locate(IdKind::Terminal, t.terminal_id.as_str())?;
                            (trt.runtime_id == rt.runtime_id).then_some(SizedTerminal {
                                terminal: native,
                                cols: t.cols,
                                rows: t.rows,
                            })
                        })
                        .collect(),
                    theme: p.theme.clone(),
                    client_key: client_key.to_owned(),
                },
                tx,
            )
            .await
            .map_err(|e| RpcError::business(&e))?;
        let view_id = ViewId::from(format!(
            "tv_{}",
            crate::store::base32(&crate::store::random_bytes::<16>())
        ));
        let (itx, irx) = mpsc::channel::<InputJob>(64);
        let mode = handle.mode.clone();
        let view = Arc::new(TerminalView::new(
            view_id.clone(),
            rt.runtime_id.clone(),
            self.engine.deriver().clone(),
            handle,
            rx,
            itx,
        ));
        let registered = {
            let mut vs = conn.views.lock().unwrap();
            if !vs.closed {
                vs.list.push(view.clone());
                vs.owner.insert(view.view_id.clone(), client_key.to_owned());
            }
            !vs.closed
        };
        if !registered {
            if view.stop() {
                view.control.close().await;
            }
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the connection is closing",
                Retry::Never,
            ));
        }
        tokio::spawn(dispatch_inputs(
            Arc::downgrade(&view),
            Arc::downgrade(conn),
            irx,
        ));
        let (tab_id, terminals) = view.initial_members();
        conn.concerns.lock().unwrap().insert(
            view_id.to_string(),
            (
                client_key.to_owned(),
                Concern::Terminals(terminals.iter().map(|t| t.terminal_id.to_string()).collect()),
            ),
        );
        info!(conn = conn.id, view = %view_id, mode = %mode, "terminal view opened");
        Ok((
            to_value(TerminalViewOpenResult {
                view_id,
                input_seq: 0.into(),
                source_epoch: view.source_epoch(),
                mode,
                tab_id,
                terminals,
                visibility: view.visibility,
                read_selection: view.read_selection,
                terminal_sizes: view.terminal_sizes,
            }),
            view,
        ))
    }

    /// `terminal.view.send`: the in-order checks; on success the input is
    /// queued and answered by the view's dispatch task.
    async fn view_send(&self, conn: &Arc<Conn>, req: &Request<Value>, trace: Option<TraceCtx>) -> Result<(), RpcError> {
        if !conn.has(TERMINAL) {
            return Err(terminal_unavailable());
        }
        let p: TerminalViewSendParams = req.parse_params().map_err(invalid_params)?;
        check_control(req.caller.as_ref())?;
        let view = conn.find_view(&p.view_id).ok_or_else(view_not_found)?;
        let seq = p
            .seq
            .to_u64()
            .ok_or_else(|| invalid_params("seq out of range"))?;
        let (tx, mut job) = view.admit(
            req.id.clone(),
            seq,
            p.terminal_id.as_ref(),
            &p.source_epoch,
            p.input,
        )?;
        job.trace = trace;
        conn.pending.fetch_add(1, Ordering::SeqCst);
        if tx.send(job).await.is_err() {
            conn.pending.fetch_sub(1, Ordering::SeqCst);
            conn.notify.notify_one();
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            ));
        }
        Ok(())
    }

    /// `terminal.view.read_selection`: the view's checks, then the
    /// backend's read. Not an input: no `seq`, and it runs beside the
    /// view's queued inputs.
    async fn view_read_selection(
        &self,
        conn: &Arc<Conn>,
        req: &Request<Value>,
    ) -> Result<Value, RpcError> {
        let p: TerminalViewReadSelectionParams = req.parse_params().map_err(invalid_params)?;
        let view = conn.find_view(&p.view_id).ok_or_else(view_not_found)?;
        let terminal = view.selection_target(&p.terminal_id, &p.source_epoch)?;
        let text = view
            .control
            .read_selection(SelectionRead {
                terminal,
                anchor: p.anchor,
                cursor: p.cursor,
                content_revision: p.content_revision,
            })
            .await
            .map_err(|e| RpcError::business(&e))?;
        Ok(to_value(TerminalViewReadSelectionResult { text }))
    }

    async fn view_close(&self, conn: &Arc<Conn>, req: &Request<Value>) -> Result<Value, RpcError> {
        let p: TerminalViewCloseParams = req.parse_params().map_err(invalid_params)?;
        let closed = match conn.remove_view(&p.view_id) {
            Some(v) => {
                if v.stop() {
                    v.control.close().await;
                }
                info!(conn = conn.id, view = %p.view_id, "terminal view closed by the client");
                true
            }
            None => false,
        };
        Ok(to_value(TerminalViewCloseResult { closed }))
    }

    async fn command_get(&self, req: &Request<Value>) -> Result<Value, RpcError> {
        let p: CommandGetParams = req.parse_params().map_err(invalid_params)?;
        self.check_machine(&p.machine_id)?;
        match self.journal.get(&p.command_id).await {
            Some(r) => Ok(to_value(r.to_command())),
            None => Err(biz(
                ApiErrorCode::Unknown("command_not_found".into()),
                format!("no command {}", p.command_id),
                Retry::Never,
            )),
        }
    }

    async fn worktree_list(&self, req: &Request<Value>) -> Result<Value, RpcError> {
        let p: WorktreeListParams = req.parse_params().map_err(invalid_params)?;
        self.check_machine(&p.machine_id)?;
        let rt = self
            .engine
            .runtime_view(p.runtime_id.as_str())
            .ok_or_else(|| {
                biz(
                    ApiErrorCode::TargetStale,
                    format!("no runtime {}", p.runtime_id),
                    Retry::AfterResync,
                )
            })?;
        if !rt.capabilities.iter().any(|c| c == "worktree.list") {
            return Err(biz(
                ApiErrorCode::CommandNotSupported,
                "this runtime does not support worktree.list",
                Retry::Never,
            ));
        }
        if !rt.live {
            return Err(biz(
                ApiErrorCode::RuntimeOffline,
                "runtime is stale",
                Retry::Safe,
            ));
        }
        let native = rt
            .reverse
            .native(IdKind::Workspace, p.workspace_id.as_str())
            .ok_or_else(|| {
                biz(
                    ApiErrorCode::TargetStale,
                    format!("no workspace {}", p.workspace_id),
                    Retry::AfterResync,
                )
            })?
            .to_owned();
        let mut entries = self
            .engine
            .backend()
            .worktree_list(&rt.session, &native)
            .await
            .map_err(|e| RpcError::business(&e))?;
        crate::worktrees::enrich(&mut entries).await;
        Ok(to_value(WorktreeListResult {
            worktrees: worktrees_to_public(entries, self.engine.deriver(), &rt.runtime_id),
        }))
    }

    /// `workspace.shown`: a device shows the workspace now. Read permission
    /// suffices (as for watching the catalog). The source's clock's time is
    /// kept (off the async workers) and published as `shown_at`; less than
    /// a minute after the kept one it changes nothing.
    async fn workspace_shown(&self, req: &Request<Value>) -> Result<Value, RpcError> {
        let p: yahui_protocol::command::WorkspaceShownParams = req.parse_params().map_err(invalid_params)?;
        self.check_machine(&p.machine_id)?;
        let rt = self.engine.runtime_view(p.runtime_id.as_str()).ok_or_else(|| {
            biz(ApiErrorCode::TargetStale, format!("no runtime {}", p.runtime_id), Retry::AfterResync)
        })?;
        if !rt.live {
            return Err(biz(ApiErrorCode::RuntimeOffline, "runtime is stale", Retry::Safe));
        }
        if rt.reverse.native(IdKind::Workspace, p.workspace_id.as_str()).is_none() {
            return Err(biz(ApiErrorCode::TargetStale, format!("no workspace {}", p.workspace_id), Retry::AfterResync));
        }
        let record = crate::shown::Record::now(rt.runtime_id.clone(), p.workspace_id);
        let store = self.shown.clone();
        let changed = tokio::task::spawn_blocking(move || store.set(&record))
            .await
            .map_err(|e| biz(ApiErrorCode::Unknown("io_error".into()), format!("the shown times store write did not finish: {e}"), Retry::Safe))?
            .map_err(|e| RpcError::business(&e))?;
        if changed {
            self.engine.republish();
        }
        Ok(serde_json::json!({}))
    }

    /// A management command against its runtime's current facts (§8.1,
    /// 02.06): the runtime, its epoch, liveness and capabilities; then the
    /// command with native IDs, or the first ID that runtime's catalog does
    /// not hold.
    fn check_management(
        &self,
        sub: &ManagementSubmission,
    ) -> Result<(RuntimeView, Result<ManagementCommand, Unresolved>), ApiError> {
        let rt = self
            .engine
            .runtime_view(sub.runtime_id.as_str())
            .ok_or_else(|| {
                ApiError::new(
                    ApiErrorCode::TargetStale,
                    format!("no runtime {}", sub.runtime_id),
                    Retry::AfterResync,
                )
            })?;
        if rt.epoch != sub.runtime_epoch {
            return Err(ApiError::new(
                ApiErrorCode::TargetStale,
                "the runtime epoch changed",
                Retry::AfterResync,
            ));
        }
        if !rt.live {
            return Err(ApiError::new(
                ApiErrorCode::RuntimeOffline,
                "the runtime is stale or unreachable",
                Retry::AfterResync,
            ));
        }
        if !sub.command.supported_by(&rt.capabilities) {
            return Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                format!(
                    "runtime does not support {}",
                    sub.command.required_capabilities().join(" + ")
                ),
                Retry::Never,
            ));
        }
        let native = command_to_native(sub.command.clone(), &rt.reverse);
        Ok((rt, native))
    }

    async fn command_submit(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        req: &Request<Value>,
    ) -> Result<Value, RpcError> {
        let received = Instant::now();
        let p: CommandSubmitParams = req.parse_params().map_err(invalid_params)?;
        if let Some(c) = &req.caller {
            if !Caller::may_write(c) {
                return Err(biz(
                    ApiErrorCode::Forbidden,
                    "this device has read permission only",
                    Retry::Never,
                ));
            }
        }
        self.check_machine(&p.machine_id)?;
        let mgmt = p.management().map_err(invalid_params)?;
        let request_digest = digest(&json!({
            "kind": p.kind,
            "target": p.target,
            "preconditions": p.preconditions,
            "input": p.input,
        }));
        let deadline_text = crate::time::rfc3339_after(self.cfg.dispatch_deadline);
        // The record names the objects the command acts on (the client
        // marks them pending, also after a relaunch via `command.get`);
        // the digest stays that of the request as sent.
        let mut record_target = p.target.clone();
        if let Some(sub) = &mgmt {
            let t = sub.command.target();
            record_target.workspace_id = record_target.workspace_id.or(t.workspace_id);
            record_target.tab_id = record_target.tab_id.or(t.tab_id);
            record_target.pane_id = record_target.pane_id.or(t.pane_id);
            record_target.terminal_id = record_target.terminal_id.or(t.terminal_id);
        }
        let begin = journaled(self.journal.begin(
            &p.command_id,
            &request_digest,
            &p.kind,
            &record_target,
            deadline_text,
        ))
        .await
        .map_err(journal_failure)?;
        match begin {
            Begin::Existing(r) => return Ok(to_value(r.to_command())),
            Begin::Conflict(_) => {
                return Err(biz(
                    ApiErrorCode::IdempotencyConflict,
                    format!(
                        "command {} was submitted with a different request",
                        p.command_id
                    ),
                    Retry::Never,
                ))
            }
            Begin::New(_) => {}
        }
        let id = p.command_id.clone();
        info!(command = %id, kind = %p.kind, "command accepted");
        if is_intent_kind(&p.kind) {
            return self
                .intent_submit(conn, &p, id, received, req.caller.as_ref())
                .await;
        }

        // Checks before dispatch (§8.1, 02.06). An ID a create has just
        // returned can be ahead of this source's catalog (which follows the
        // backend's change reports): the runtime is re-read before such a
        // command is refused, so a client names what it created at once.
        let checked = match &mgmt {
            None => Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                format!("this source does not support {}", p.kind),
                Retry::Never,
            )),
            Some(sub) => {
                let until = received + CATCH_UP;
                let mut reread = false;
                loop {
                    match self.check_management(sub) {
                        Ok((rt, Err(_))) if Instant::now() < until => {
                            if reread {
                                tokio::time::sleep(CATCH_UP_PAUSE).await;
                            }
                            self.engine.reread(&rt.session).await;
                            reread = true;
                        }
                        Ok((_, Err(u))) => {
                            break Err(ApiError::new(
                                ApiErrorCode::TargetStale,
                                format!("no {} {} in the current catalog", u.kind.name(), u.id),
                                Retry::AfterResync,
                            ))
                        }
                        Ok((rt, Ok(native))) => break Ok((rt, native)),
                        Err(e) => break Err(e),
                    }
                }
            }
        };
        let (rt, native) = match checked {
            Ok(x) => x,
            Err(e) => return self.fail(&id, e).await,
        };
        // Starting an agent and its answers and messages are the source's
        // own (the agent service types them, reading the screen), not a
        // backend command; `launch.answer` and `launch.send` hold the
        // terminal's write gate as an agent intent does.
        let launch = is_launch_kind(p.kind.as_str()).then(|| record_target.terminal_id.clone()).flatten();
        // Mutes are the source's own too: kept in its state store and
        // published with the catalog; no backend call, no write gate.
        let mute = mgmt.as_ref().and_then(|s| crate::mutes::Change::of(&s.command, &rt.runtime_id, &rt.epoch));
        // So is `terminal.seen` (the backend is only asked whether it keeps
        // "seen" itself): no write gate.
        let seen = match mgmt.as_ref().map(|s| &s.command) {
            Some(yahui_protocol::command::ManagementCommand::TerminalSeen(c)) => Some(c.terminal_id.clone()),
            _ => None,
        };
        if received.elapsed() > self.cfg.dispatch_deadline {
            return self
                .fail(
                    &id,
                    ApiError::new(
                        ApiErrorCode::DispatchExpired,
                        "dispatch deadline passed",
                        Retry::Never,
                    ),
                )
                .await;
        }
        // `dispatching` is durable before the backend is called.
        journaled(self.journal.update(&id, |r| r.state = CommandState::Dispatching))
            .await
            .map_err(journal_failure)?;
        let client = client_key(conn, req);

        let guard = self.inflight.enter();
        let (tx, rx) = oneshot::channel();
        // 0 = submitter waiting, 1 = submitter answered early, 2 = dispatch done.
        let phase = Arc::new(AtomicU8::new(0));
        let this = self.clone();
        let weak: Weak<Conn> = Arc::downgrade(conn);
        let phase2 = phase.clone();
        let id2 = id.clone();
        let deadline = received + self.cfg.dispatch_deadline;
        tokio::spawn(crate::trace::scope(crate::trace::current(), async move {
            let _guard = guard;
            let res = match (&launch, mute, seen) {
                (Some(terminal), _, _) => this.agent.launch_command(&id2, &rt, terminal, &native, deadline).await,
                (None, Some(change), _) => this.set_mute(change).await,
                (None, None, Some(terminal)) => this.set_seen(&rt, terminal, native).await,
                (None, None, None) => this.engine.backend().execute(&rt.session, &rt.epoch, native).await,
            };
            // A launch's typing may have happened: its outcome is unknown,
            // not a failure (never retried).
            let unknown = launch.is_some() && matches!(&res, Err(e) if e.code == ApiErrorCode::OutcomeUnknown);
            let rec = journaled(this.journal.update(&id2, |r| match res {
                    Ok(result) => {
                        let public =
                            result_to_public(result, this.engine.deriver(), &rt.runtime_id);
                        r.state = CommandState::Submitted;
                        r.result = Some(public.to_value());
                    }
                    Err(e) if unknown => {
                        r.state = CommandState::OutcomeUnknown;
                        r.error = Some(e);
                    }
                    Err(e) => {
                        r.state = CommandState::Failed;
                        r.error = Some(e);
                    }
                }))
                .await;
            let rec = match rec {
                Ok(r) => r,
                Err(e) => {
                    warn!(command = %id2, error = %e, "could not record the dispatch outcome");
                    if let Some(t) = &launch {
                        this.agent.finish(t, &id2, Delivered::Unknown);
                    }
                    return;
                }
            };
            if let Some(t) = &launch {
                this.agent.finish(t, &id2, if unknown { Delivered::Unknown } else { Delivered::Settled });
            }
            info!(command = %id2, state = %rec.state, "command finished");
            if phase2.swap(2, Ordering::SeqCst) == 1 {
                if let Some(conn) = weak.upgrade() {
                    conn.notify_command_updated(&client, rec.to_command());
                }
            }
            let _ = tx.send(rec);
        }));
        match tokio::time::timeout(self.cfg.submit_wait, rx).await {
            Ok(Ok(rec)) => Ok(to_value(rec.to_command())),
            _ => {
                let _ = phase.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
                let rec = self.journal.get(&id).await.expect("recorded");
                Ok(to_value(rec.to_command()))
            }
        }
    }

    /// `command.resolve`: the user dealt with an unknown outcome. The record
    /// keeps its state and gains `resolved_at`; an agent intent's terminal
    /// takes input again.
    async fn command_resolve(&self, req: &Request<Value>) -> Result<Value, RpcError> {
        let p: CommandResolveParams = req.parse_params().map_err(invalid_params)?;
        check_control(req.caller.as_ref())?;
        self.check_machine(&p.machine_id)?;
        match journaled(self.journal.resolve(&p.command_id)).await.map_err(journal_failure)? {
            Some(r) => {
                if (is_intent_kind(&r.kind) || is_launch_kind(r.kind.as_str())) && r.resolved_at.is_some() {
                    if let Some(t) = &r.target.terminal_id {
                        self.agent.resolved(t, &r.command_id);
                    }
                }
                Ok(to_value(r.to_command()))
            }
            None => Err(biz(
                ApiErrorCode::Unknown("command_not_found".into()),
                format!("no command {}", p.command_id),
                Retry::Never,
            )),
        }
    }

    /// An agent intent (`prompt.submit`, `agent.interrupt`): admitted
    /// against the binding it names and the agent's state (taking the
    /// terminal's write gate), `dispatching` made durable, then typed into
    /// the terminal once through the backend. The record ends `submitted`
    /// (delivered), `failed` (nothing typed; `error.details.reason`) or
    /// `outcome_unknown` (the backend's answer was cut: the gate stays
    /// closed until `command.resolve`). Never retried.
    async fn intent_submit(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        p: &CommandSubmitParams,
        id: yahui_protocol::CommandId,
        received: Instant,
        caller: Option<&Caller>,
    ) -> Result<Value, RpcError> {
        if !conn.has(AGENT) {
            return self
                .fail(&id, ApiError::new(ApiErrorCode::ProtocolUnavailable, "the agent protocol was not negotiated on this connection", Retry::Never))
                .await;
        }
        let intent = match AgentIntent::parse(&p.kind, &p.input) {
            Some(Ok(i)) => i,
            Some(Err(e)) => {
                return self
                    .fail(&id, ApiError::new(ApiErrorCode::Unknown("invalid_input".into()), format!("invalid input: {e}"), Retry::Never))
                    .await
            }
            None => unreachable!("an intent kind"),
        };
        let adm = match self.agent.admit(&id, p, &intent, caller).await {
            Ok(a) => a,
            Err(e) => {
                info!(command = %id, code = %e.code, reason = ?e.details.as_ref().and_then(|d| d.get(REFUSAL_REASON)), "intent refused");
                return self.fail(&id, e).await;
            }
        };
        let terminal = adm.terminal.clone();
        if received.elapsed() > self.cfg.dispatch_deadline {
            self.agent.finish(&terminal, &id, Delivered::Settled);
            return self
                .fail(&id, ApiError::new(ApiErrorCode::DispatchExpired, "dispatch deadline passed", Retry::Never))
                .await;
        }
        if let Err(e) = journaled(self.journal.update(&id, |r| r.state = CommandState::Dispatching)).await {
            self.agent.finish(&terminal, &id, Delivered::Settled);
            return Err(journal_failure(e));
        }

        let guard = self.inflight.enter();
        let (tx, rx) = oneshot::channel();
        // 0 = submitter waiting, 1 = submitter answered early, 2 = dispatch done.
        let phase = Arc::new(AtomicU8::new(0));
        let this = self.clone();
        let weak: Weak<Conn> = Arc::downgrade(conn);
        let phase2 = phase.clone();
        let id2 = id.clone();
        let client = client_key_of(conn, caller);
        tokio::spawn(crate::trace::scope(crate::trace::current(), async move {
            let _guard = guard;
            if let Some(ms) = test_input_delay() {
                // Test only: a window between the durable `dispatching` and
                // the delivery, to cut the source there.
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            let res = if adm.answer.is_some() {
                this.agent.answer(&adm).await.map(|a| serde_json::to_value(a).unwrap_or_else(|_| json!({})))
            } else if adm.edit.is_some() {
                // The take-back key, then the box emptied (the result: what came back).
                this.agent.take_back(&adm).await.map(|r| serde_json::to_value(r).unwrap_or_else(|_| json!({})))
            } else if adm.verify {
                // The agent's session command, its panel read and closed,
                // the terminal bound to the session it named (the result
                // says which, or why not).
                this.agent.verify_session(&adm).await.map(|r| serde_json::to_value(r).unwrap_or_else(|_| json!({})))
            } else if adm.setting.is_some() {
                // Typed like a prompt (the command, or the one that opens the
                // agent's picker, which is then walked), then confirmed from
                // the record or the screen (the result says which and what it
                // showed, or why the picker changed nothing).
                match this.agent.deliver_prompt(&adm).await {
                    Ok(()) => Ok(serde_json::to_value(this.agent.apply_setting(&adm).await).unwrap_or_else(|_| json!({}))),
                    Err(e) => Err(e),
                }
            } else if adm.message {
                // The screen checked just before the write, then the text
                // (after any image pastes) and the submit key, under the
                // gate (a failure after a write: outcome unknown). Kept as
                // delivered for an agent whose held messages only its
                // screen shows (a held one shown cut may be it).
                let anchor = this.agent.record_anchor(&adm);
                let r = this.agent.deliver_prompt(&adm).await.map(|()| json!({}));
                if let (Ok(_), Ok(after)) = (&r, anchor) {
                    this.agent.delivered_prompt(&adm, &id2, after);
                }
                r
            } else {
                let first = this.engine.backend().agent_input(&adm.session, &adm.native, adm.input.clone()).await;
                // A stop key pressed twice (opencode: the first Esc only arms
                // the interrupt). A lost second press stopped nothing.
                let presses = if adm.steer { 1 } else { adm.def.input.map_or(1, |i| i.stop_presses) };
                match (&adm.input, first) {
                    (crate::backend::AgentInput::Key { .. }, Ok(())) if presses > 1 => {
                        let mut r = Ok(());
                        for _ in 1..presses {
                            tokio::time::sleep(yahui_agents::input::STOP_REPEAT_GAP).await;
                            r = this.engine.backend().agent_input(&adm.session, &adm.native, adm.input.clone()).await;
                            if r.is_err() {
                                break;
                            }
                        }
                        r.map(|()| json!({}))
                    }
                    (_, r) => r.map(|()| json!({})),
                }
            };
            if res.is_ok() && adm.def.queue.is_some() && adm.answer.is_none() {
                this.agent.reread_soon(&adm.terminal);
            }
            let unknown = matches!(&res, Err(e) if e.code == ApiErrorCode::OutcomeUnknown);
            let rec = journaled(this.journal.update(&id2, |r| match res {
                    Ok(v) => {
                        r.state = CommandState::Submitted;
                        r.result = Some(v);
                    }
                    Err(e) if e.code == ApiErrorCode::OutcomeUnknown => {
                        r.state = CommandState::OutcomeUnknown;
                        r.error = Some(e);
                    }
                    Err(e) => {
                        r.state = CommandState::Failed;
                        r.error = Some(e);
                    }
                }))
                .await;
            let rec = match rec {
                Ok(r) => r,
                Err(e) => {
                    // The record stays `dispatching` and becomes
                    // `outcome_unknown` at the next start; hold the terminal.
                    warn!(command = %id2, error = %e, "could not record the delivery outcome");
                    this.agent.finish(&adm.terminal, &id2, Delivered::Unknown);
                    return;
                }
            };
            this.agent
                .finish(&adm.terminal, &id2, if unknown { Delivered::Unknown } else { Delivered::Settled });
            info!(command = %id2, state = %rec.state, "intent finished");
            if phase2.swap(2, Ordering::SeqCst) == 1 {
                if let Some(conn) = weak.upgrade() {
                    conn.notify_command_updated(&client, rec.to_command());
                }
            }
            let _ = tx.send(rec);
            // What the typed text opened (a command's picker or menu): read
            // the screen once more, so `menu_open` shows without waiting for
            // a status change.
            if adm.answer.is_none()
                && (matches!(adm.input, crate::backend::AgentInput::Prompt { .. })
                    || !adm.images.is_empty())
            {
                this.agent.after_typed(&adm).await;
            }
        }));
        match tokio::time::timeout(self.cfg.submit_wait, rx).await {
            Ok(Ok(rec)) => Ok(to_value(rec.to_command())),
            _ => {
                let _ = phase.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
                let rec = self.journal.get(&id).await.expect("recorded");
                Ok(to_value(rec.to_command()))
            }
        }
    }

    /// `tab.mute`, `terminal.mute`: the change written to the mutes store
    /// (off the async workers), then the catalog published with it. Setting
    /// a flag to the value it has succeeds and publishes nothing.
    async fn set_mute(&self, change: crate::mutes::Change) -> Result<yahui_protocol::command::ManagementResult, ApiError> {
        let store = self.mutes.clone();
        let changed = tokio::task::spawn_blocking(move || store.set(&change)).await.map_err(|e| {
            ApiError::new(ApiErrorCode::Unknown("io_error".into()), format!("the mutes store write did not finish: {e}"), Retry::Safe)
        })??;
        if changed {
            self.engine.republish();
        }
        Ok(yahui_protocol::command::ManagementResult::Empty)
    }

    /// `terminal.seen` (`public`: the terminal's public ID; `native`: the
    /// command with native IDs). A runtime that keeps "seen" itself records
    /// it (its catalog follows); else, while the terminal is published
    /// `done`, the source records its own mark (off the async workers) and
    /// publishes with it. Anything else is a success that changes nothing.
    async fn set_seen(
        &self,
        rt: &crate::engine::RuntimeView,
        public: yahui_protocol::TerminalId,
        native: yahui_protocol::command::ManagementCommand,
    ) -> Result<yahui_protocol::command::ManagementResult, ApiError> {
        let yahui_protocol::command::ManagementCommand::TerminalSeen(n) = native else {
            unreachable!("set_seen takes terminal.seen");
        };
        if self.engine.backend().terminal_seen(&rt.session, n.terminal_id.as_str()).await? {
            self.engine.reread(&rt.session).await;
            return Ok(yahui_protocol::command::ManagementResult::Empty);
        }
        if !self.engine.terminal(public.as_str()).is_some_and(|t| crate::seen::is_done(&t)) {
            return Ok(yahui_protocol::command::ManagementResult::Empty);
        }
        let mark = crate::seen::Mark { runtime_id: rt.runtime_id.clone(), terminal_id: public, epoch: rt.epoch.clone() };
        let store = self.seen.clone();
        let changed = tokio::task::spawn_blocking(move || store.set(&mark)).await.map_err(|e| {
            ApiError::new(ApiErrorCode::Unknown("io_error".into()), format!("the seen marks store write did not finish: {e}"), Retry::Safe)
        })??;
        if changed {
            self.engine.republish();
        }
        Ok(yahui_protocol::command::ManagementResult::Empty)
    }

    async fn fail(&self, id: &yahui_protocol::CommandId, e: ApiError) -> Result<Value, RpcError> {
        info!(command = %id, code = %e.code, "command failed before dispatch");
        let rec = journaled(self.journal.update(id, |r| {
            r.state = CommandState::Failed;
            r.error = Some(e);
        }))
        .await
        .map_err(journal_failure)?;
        Ok(to_value(rec.to_command()))
    }
}

/// The launch commands the agent service runs (`agent.launch`,
/// `launch.answer`, `launch.send`): typed into a terminal by the source.
fn is_launch_kind(kind: &str) -> bool {
    crate::backend::LAUNCH_CAPABILITIES.contains(&kind)
}

fn terminal_unavailable() -> RpcError {
    biz(
        ApiErrorCode::ProtocolUnavailable,
        "the terminal protocol was not negotiated on this connection",
        Retry::Never,
    )
}

fn view_not_found() -> RpcError {
    biz(
        ApiErrorCode::Unknown("view_not_found".into()),
        "no such terminal view on this connection",
        Retry::Never,
    )
}

/// Terminal views need `control` permission (absent caller: local, trusted).
/// A hub forwarded this for a device with read permission only.
fn view_only(req: &Request<Value>) -> bool {
    req.caller.as_ref().is_some_and(|c| !c.may_write())
}

/// Forwarding needs `control` permission (terminal-equivalent reach) and a
/// port of 1..=65535.
fn check_forward(req: &Request<Value>, port: u16) -> Result<(), RpcError> {
    if view_only(req) {
        return Err(biz(
            ApiErrorCode::Forbidden,
            "port forwarding needs control permission",
            Retry::Never,
        ));
    }
    if port == 0 {
        return Err(invalid_params("port must be 1..=65535"));
    }
    Ok(())
}

fn check_control(caller: Option<&Caller>) -> Result<(), RpcError> {
    match caller {
        Some(c) if !c.may_write() => Err(biz(
            ApiErrorCode::Forbidden,
            "terminal views need control permission",
            Retry::Never,
        )),
        _ => Ok(()),
    }
}

/// Dispatches one view's admitted inputs in order and answers them.
async fn dispatch_inputs(
    view: Weak<TerminalView>,
    conn: Weak<Conn>,
    mut rx: mpsc::Receiver<InputJob>,
) {
    while let Some(mut job) = rx.recv().await {
        let (id, seq) = (job.id.clone(), job.seq);
        let trace = job.trace.take();
        let result = match view.upgrade() {
            None => Err(biz(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            )),
            Some(v) => match v.recheck(&job) {
                Err(e) => Err(e),
                Ok(()) => {
                    let control = v.control.clone();
                    drop(v);
                    crate::trace::scope(trace.clone(), control.input(job.input))
                        .await
                        .map(|()| forwarded(seq))
                        .map_err(|r| refused_error(&r))
                }
            },
        };
        let Some(c) = conn.upgrade() else { return };
        let timing = trace.map(|t| source_timing(&t, None));
        c.respond_timed(Some(id), result.into(), Purpose::TerminalInput, timing);
        c.pending.fetch_sub(1, Ordering::SeqCst);
        c.notify.notify_one();
    }
}

/// A journal write, as the step `journal` of the current trace.
async fn journaled<T>(
    f: impl std::future::Future<Output = Result<T, crate::journal::JournalError>>,
) -> Result<T, crate::journal::JournalError> {
    crate::trace::timed("journal", |_| "journal_failed".to_owned(), f).await
}

/// A traced request's `timing` with the source's part (`result`: its
/// answer, which may name more of what the trace concerns).
fn source_timing(t: &TraceCtx, result: Option<&Value>) -> Timing {
    Timing {
        hub: None,
        source: Some(t.finish(result)),
    }
}

fn journal_failure(e: crate::journal::JournalError) -> RpcError {
    warn!(error = %e, "journal write failed");
    biz(
        ApiErrorCode::ResourceLimit,
        "the command journal could not be written",
        Retry::Safe,
    )
}

async fn write_loop<T: AsyncRead + AsyncWrite>(conn: Arc<Conn>, mut w: tokio::io::WriteHalf<T>) {
    async fn put<W: AsyncWrite + Unpin>(w: &mut W, payload: &[u8]) -> std::io::Result<()> {
        let frame = encode_frame(payload)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
        w.write_all(&frame).await?;
        w.flush().await
    }
    loop {
        let mut wrote = false;
        loop {
            let next = conn.out.lock().unwrap().pop_front();
            let Some(o) = next else { break };
            if let Err(e) = put(&mut w, &o.bytes).await {
                debug!(conn = conn.id, error = %e, "write failed");
                return;
            }
            conn.meter.record(Direction::Out, o.purpose, HEADER_LEN + o.bytes.len());
            match o.activate {
                Some(Activate::Watch(q)) => q.activate(),
                Some(Activate::View(v)) => {
                    v.activate();
                    conn.notify.notify_one();
                }
                Some(Activate::Stream(p)) => p.start(),
                None => {}
            }
            wrote = true;
        }
        let watches: Vec<Arc<WatchQueue>> = conn.watches.lock().unwrap().clone();
        for q in watches {
            let (ev, finished) = q.pop();
            if let Some(ev) = ev {
                let mut bytes = q.encode(&ev);
                if conn.traces.any() && ev.r#type != "watch.closed" {
                    bytes = crate::trace::with_marks(bytes, &conn.marks_for(q.watch_id.as_str()));
                }
                let mut purpose = Purpose::of_event_type(ev.r#type);
                let bytes = if bytes.len() > MAX_FRAME_LEN {
                    purpose = Purpose::Other;
                    warn!(watch = %q.watch_id, "event exceeds the frame limit; closing watch");
                    q.cancel();
                    serde_json::to_vec(&Notification::new(
                        WATCH_EVENT,
                        json!({"watch_id": q.watch_id, "cache_epoch": q.cache_epoch,
                               "seq": ev.seq.to_string(), "type": "watch.closed",
                               "data": {"reason": "resource_limit"}}),
                    ))
                    .unwrap()
                } else {
                    bytes
                };
                if let Err(e) = put(&mut w, &bytes).await {
                    debug!(conn = conn.id, error = %e, "write failed");
                    return;
                }
                conn.meter.record(Direction::Out, purpose, HEADER_LEN + bytes.len());
                wrote = true;
            }
            if finished {
                conn.watches.lock().unwrap().retain(|x| !Arc::ptr_eq(x, &q));
                conn.concerns.lock().unwrap().remove(q.watch_id.as_str());
            }
        }
        // At most one terminal notification per round.
        let views: Vec<Arc<TerminalView>> = conn.views.lock().unwrap().list.clone();
        if !views.is_empty() {
            let start = conn.next_view.fetch_add(1, Ordering::Relaxed);
            for k in 0..views.len() {
                let v = &views[(start + k) % views.len()];
                let Some(c) = v.claim() else { continue };
                let (bytes, finished) = if c.bytes.len() > MAX_FRAME_LEN {
                    warn!(view = %v.view_id, "terminal event exceeds the frame limit; closing the view");
                    (v.oversize(), true)
                } else if conn.traces.any() {
                    (crate::trace::with_marks(c.bytes, &conn.marks_for(v.view_id.as_str())), c.finished)
                } else {
                    (c.bytes, c.finished)
                };
                if let Err(e) = put(&mut w, &bytes).await {
                    debug!(conn = conn.id, error = %e, "write failed");
                    return;
                }
                conn.meter.record(Direction::Out, Purpose::TerminalOutput, HEADER_LEN + bytes.len());
                if finished {
                    conn.remove_view(&v.view_id);
                    release_view(v);
                }
                wrote = true;
                break;
            }
        }
        // Forwarded bytes: a bounded batch per round.
        let mut batch = 0;
        while batch < STREAM_BATCH_BYTES {
            let next = conn.stream_out.lock().unwrap().pop_front();
            let Some(f) = next else { break };
            if let Err(e) = put(&mut w, &f).await {
                debug!(conn = conn.id, error = %e, "write failed");
                return;
            }
            conn.meter
                .record(Direction::Out, Purpose::Forward, HEADER_LEN + f.len());
            batch += f.len();
            wrote = true;
        }
        if !wrote {
            if conn.reader_done.load(Ordering::SeqCst)
                && conn.pending.load(Ordering::SeqCst) == 0
                && conn.out.lock().unwrap().is_empty()
            {
                let _ = w.shutdown().await;
                return;
            }
            conn.notify.notified().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf};

    /// One JSON-RPC connection to a source; `call` answers the response.
    struct Client {
        rd: ReadHalf<DuplexStream>,
        wr: WriteHalf<DuplexStream>,
        next: u64,
    }

    impl Client {
        async fn open(source: &Arc<Source>) -> Client {
            let (a, b) = tokio::io::duplex(1 << 20);
            tokio::spawn(source.clone().serve(b));
            let (rd, wr) = tokio::io::split(a);
            let mut c = Client { rd, wr, next: 0 };
            let hello = json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "test", "client": {"platform": "test", "version": "0"}});
            assert!(c.call("session.hello", hello).await.get("result").is_some());
            c
        }

        async fn call(&mut self, method: &str, params: Value) -> Value {
            self.call_as(None, method, params).await
        }

        /// A request; `permission`: as a hub's caller with that permission.
        async fn call_as(&mut self, permission: Option<&str>, method: &str, params: Value) -> Value {
            self.next += 1;
            let id = format!("r{}", self.next);
            let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            if let Some(p) = permission {
                req["caller"] = json!({"client_id": "c1", "permission": p});
            }
            let frame = yahui_protocol::frame::encode_message(&req).unwrap();
            self.wr.write_all(&frame).await.unwrap();
            loop {
                let mut h = [0u8; 4];
                self.rd.read_exact(&mut h).await.unwrap();
                let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
                self.rd.read_exact(&mut b).await.unwrap();
                let m: Value = serde_json::from_slice(&b).unwrap();
                if m["id"] == id.as_str() {
                    return m;
                }
            }
        }
    }

    /// Commands naming what a create has just returned, sent at once (the
    /// clients' create-then-act flows: a tab in a new workspace, an agent
    /// started in its terminal): the source's catalog has not followed the
    /// backend yet (its refresh loop does not even run here), so the
    /// source re-reads the runtime instead of refusing the IDs as stale.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_command_may_name_what_a_create_just_returned() {
        use crate::agent::AgentConfig;
        use crate::engine::EngineConfig;
        use crate::fake::FakeBackend;
        use crate::ids::IdDeriver;
        use yahui_protocol::command::{AgentLaunch, TabCreate, WorkspaceCreate};
        use yahui_protocol::{CommandId, MachineId, TerminalId, WorkspaceId};

        let dir = tempfile::tempdir().unwrap();
        let machine = MachineId::from("m_t");
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], machine.clone())),
            Arc::new(FakeBackend::open(None).unwrap()),
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        engine.refresh_all().await;
        engine.set_launchers(vec![crate::launch::adapter::definition("claude").unwrap().launcher()]);
        let jdir = dir.path().join("journal");
        crate::store::ensure_private_dir(&jdir).unwrap();
        let journal = Arc::new(Journal::open(&jdir).unwrap());
        let agent = AgentConfig { env: Some(yahui_agents::binding::Env::from_home(dir.path())), ..AgentConfig::default() };
        let source = Source::new(engine.clone(), journal, None, SourceConfig { agent, ..SourceConfig::default() });
        let mut c = Client::open(&source).await;

        let snap = engine.snapshot();
        let rt = snap.runtimes.iter().find(|r| engine.runtime_view(r.id.as_str()).is_some_and(|v| v.session == "main")).unwrap();
        let mut n = 0;
        let mut submit = |command: ManagementCommand| {
            n += 1;
            let sub = ManagementSubmission { machine_id: machine.clone(), command_id: CommandId::from(format!("cmd_{n:032x}")), runtime_id: rt.id.clone(), runtime_epoch: rt.epoch.clone(), command };
            serde_json::to_value(sub.to_params()).unwrap()
        };
        let create = submit(ManagementCommand::WorkspaceCreate(WorkspaceCreate { folder: "/Users/example/app".into(), label: None }));
        let created = c.call("command.submit", create).await;
        assert_eq!(created["result"]["state"], "submitted", "{created}");
        let term = created["result"]["result"]["terminal_id"].as_str().unwrap().to_owned();
        assert!(engine.snapshot().terminals.iter().all(|t| t.id.as_str() != term), "the catalog has not followed yet");
        let launch = c.call("command.submit", submit(ManagementCommand::AgentLaunch(AgentLaunch { terminal_id: TerminalId::from(term), agent: "claude".into(), yolo: false }))).await;
        assert_eq!(launch["result"]["state"], "submitted", "{launch}");

        let create = submit(ManagementCommand::WorkspaceCreate(WorkspaceCreate { folder: "/Users/example/web".into(), label: None }));
        let created = c.call("command.submit", create).await;
        assert_eq!(created["result"]["state"], "submitted", "{created}");
        let ws = created["result"]["result"]["workspace_id"].as_str().unwrap().to_owned();
        assert!(engine.snapshot().workspaces.iter().all(|w| w.id.as_str() != ws), "the catalog has not followed yet");
        let tab = c.call("command.submit", submit(ManagementCommand::TabCreate(TabCreate { workspace_id: WorkspaceId::from(ws), label: None, folder: None, terminal_id: None }))).await;
        assert_eq!(tab["result"]["state"], "submitted", "{tab}");

        // An ID no catalog will hold is still refused (after the wait).
        let gone = c.call("command.submit", submit(ManagementCommand::TabCreate(TabCreate { workspace_id: WorkspaceId::from("w_gone"), label: None, folder: None, terminal_id: None }))).await;
        assert_eq!(gone["result"]["state"], "failed", "{gone}");
        assert_eq!(gone["result"]["error"]["code"], "target_stale", "{gone}");
    }

    /// A message sent anyway (`force`) from a device that may only view is
    /// refused like any write from it: `force` passes no permission check.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_viewer_cannot_send_a_message_anyway() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(
            Arc::new(crate::ids::IdDeriver::new(&[3; 32], yahui_protocol::MachineId::from("m_t"))),
            Arc::new(crate::fake::FakeBackend::open(None).unwrap()),
            "c_test".into(),
            crate::engine::EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: None },
        );
        let jdir = dir.path().join("journal");
        crate::store::ensure_private_dir(&jdir).unwrap();
        let source = Source::new(engine, Arc::new(Journal::open(&jdir).unwrap()), None, SourceConfig::default());
        let mut c = Client::open(&source).await;
        let p = json!({"machine_id": "m_t", "command_id": format!("cmd_{:032x}", 1), "kind": "prompt.submit",
            "target": {"terminal_id": "t_1"}, "preconditions": {"conversation_id": "c_1", "binding_token": "b_1"},
            "input": {"text": "hello", "force": true}});
        let e = c.call_as(Some("read"), "command.submit", p).await;
        assert_eq!(e["error"]["data"]["code"], "forbidden", "{e}");
    }

    /// A terminal bound by the session check alone (`session_panel`: Codex
    /// on its shared background server, whose process holds no record)
    /// takes every input a bound terminal takes, through `command.submit`:
    /// an interrupt while the agent works (its stop key), the answer to
    /// the dialog it shows, a message sent anyway past a draft. Nothing
    /// opens the panel before them. Before: each opened it first and was
    /// refused (`screen_unknown`, `request_pending`, `draft_present` not to
    /// be overridden), nothing pressed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_checked_on_its_panel_takes_every_input() {
        use crate::ids::IdKind;
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let fb = Arc::new(crate::fake::FakeBackend::open(None).unwrap());
        let engine = Engine::new(
            Arc::new(crate::ids::IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            fb.clone(),
            "c_test".into(),
            crate::engine::EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        // The pane: a shell with the agent's process below it.
        struct Pane(std::process::Child);
        impl Drop for Pane {
            fn drop(&mut self) {
                // The test's own process group.
                unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
                let _ = self.0.wait();
            }
        }
        let pane = Pane(std::process::Command::new("sh").args(["-c", "sleep 120 & wait"]).process_group(0).spawn().unwrap());
        for _ in 0..100 {
            if !yahui_agents::binding::descendants(pane.0.id()).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let set = |status: &str| {
            fb.control("fake.set_terminal", &json!({"session": "main", "terminal_id": "term-1", "pid": pane.0.id(), "agent": "codex", "status": status, "cwd": dir.path()})).unwrap().unwrap();
        };
        set("idle");
        engine.refresh_all().await;
        const SESSION: &str = "00000000-0000-4000-8000-000000000001";
        let sessions = dir.path().join(".codex/sessions/2026/01/01");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join(format!("rollout-2026-01-01T00-00-00-{SESSION}.jsonl")), format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{SESSION}\",\"source\":\"cli\"}}}}\n")).unwrap();
        let fixture = |name: &str| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../yahui-agents/tests/fixtures/screens/codex").join(name)).unwrap();
        let screen = |mut p: Value| {
            p["session"] = json!("main");
            p["terminal_id"] = json!("term-1");
            fb.control("fake.set_screen", &p).unwrap().unwrap();
        };
        let keys = || -> Vec<String> {
            let log = fb.control("fake.input_log", &json!({})).unwrap().unwrap();
            log.as_array().unwrap().iter().filter(|e| e["terminal"] == "term-1").map(|e| format!("{}:{}{}", e["kind"].as_str().unwrap_or(""), e["key"].as_str().unwrap_or(""), e["text"].as_str().unwrap_or(""))).collect()
        };
        let jdir = dir.path().join("journal");
        crate::store::ensure_private_dir(&jdir).unwrap();
        let agent = crate::agent::AgentConfig { env: Some(yahui_agents::binding::Env::from_home(dir.path())), ..Default::default() };
        let cfg = SourceConfig { agent, submit_wait: Duration::from_secs(20), ..SourceConfig::default() };
        let source = Source::new(engine.clone(), Arc::new(Journal::open(&jdir).unwrap()), None, cfg);
        let mut c = Client::open(&source).await;
        let term = engine.live_terminals().into_iter().find(|t| engine.locate(IdKind::Terminal, t.id.as_str()).is_some_and(|(_, n)| n == "term-1")).unwrap().id;
        let (rt, _) = engine.locate(IdKind::Terminal, term.as_str()).unwrap();
        let mut n = 0;
        let mut submit = |kind: &str, pre: Value, input: Value| {
            n += 1;
            let mut pre = pre;
            pre["runtime_epoch"] = json!(rt.epoch);
            json!({"machine_id": "m_t", "command_id": format!("cmd_{n:032x}"), "kind": kind,
                "target": {"runtime_id": rt.runtime_id, "terminal_id": term}, "preconditions": pre, "input": input})
        };

        // The check: `/status`, its Session tab, Esc.
        screen(json!({"text": fixture("idle-empty.ansi")}));
        screen(json!({"after": fixture("v175-status-overview.ansi"), "on_key": [
            {"key": "right", "text": fixture("v175-status-session.ansi")},
            {"key": "esc", "text": fixture("idle-empty.ansi")}
        ]}));
        let checked = c.call("command.submit", submit("agent.verify_session", json!({}), json!({}))).await;
        assert_eq!(checked["result"]["state"], "submitted", "{checked}");
        let verified = &checked["result"]["result"];
        assert_eq!(verified["session_id"], SESSION, "{checked}");
        let bound = json!({"conversation_id": verified["conversation_id"], "binding_token": verified["binding_token"]});
        let before = keys().len();

        // Interrupt while it works: Esc.
        set("working");
        engine.reread("main").await;
        screen(json!({"text": fixture("v174-working.ansi")}));
        let r = c.call("command.submit", submit("agent.interrupt", bound.clone(), json!({}))).await;
        assert_eq!(r["result"]["state"], "submitted", "{r}");
        assert_eq!(keys()[before..].to_vec(), ["key:esc"]);

        // The answer to its dialog, from the chat.
        set("blocked");
        engine.reread("main").await;
        let idle = fixture("idle-empty.ansi");
        screen(json!({"text": fixture("permission-shell.ansi"), "on_key": [{"key": "y", "text": idle}, {"key": "1", "text": idle}, {"key": "enter", "text": idle}]}));
        let shown = c.call("agent.screen", json!({"machine_id": "m_t", "terminal_id": term})).await;
        let request = shown["result"]["request_id"].clone();
        assert!(request.is_string(), "{shown}");
        let r = c.call("command.submit", submit("request.answer", bound.clone(), json!({"request_id": request, "option_id": "o1"}))).await;
        assert_eq!(r["result"]["state"], "submitted", "{r}");
        assert!(keys().len() > before + 1, "{:?}", keys());

        // A message sent anyway past a draft: the text and the submit key.
        set("idle");
        engine.reread("main").await;
        screen(json!({"text": fixture("draft.ansi")}));
        let r = c.call("command.submit", submit("prompt.submit", bound.clone(), json!({"text": "synthetic probe"}))).await;
        assert_eq!(r["result"]["state"], "failed", "{r}");
        let r = c.call("command.submit", submit("prompt.submit", bound, json!({"text": "synthetic probe", "force": true}))).await;
        assert_eq!(r["result"]["state"], "submitted", "{r}");
        assert!(keys().iter().any(|k| k.ends_with("synthetic probe")), "{:?}", keys());
        assert_eq!(keys().last().map(String::as_str), Some("key:enter"));
    }

    /// The hello reply is the protocol's source hello. It names the gateway
    /// build the source runs in when the source was given one, and leaves
    /// the field out when not.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_hello_names_the_gateway_version_it_was_given() {
        for version in [Some("9.9.9 (test)"), None] {
            let dir = tempfile::tempdir().unwrap();
            let engine = Engine::new(
                Arc::new(crate::ids::IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
                Arc::new(crate::fake::FakeBackend::open(None).unwrap()),
                "c_test".into(),
                crate::engine::EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: None },
            );
            let jdir = dir.path().join("journal");
            crate::store::ensure_private_dir(&jdir).unwrap();
            let cfg = SourceConfig { gateway_version: version.map(str::to_owned), ..SourceConfig::default() };
            let source = Source::new(engine, Arc::new(Journal::open(&jdir).unwrap()), None, cfg);
            let (a, b) = tokio::io::duplex(1 << 20);
            tokio::spawn(source.clone().serve(b));
            let (rd, wr) = tokio::io::split(a);
            let mut c = Client { rd, wr, next: 0 };
            let hello = json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "hub", "client": {"platform": "test", "version": "0"}});
            let r = c.call("session.hello", hello).await["result"].clone();
            let typed: SourceHelloResult = serde_json::from_value(r.clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
            assert_eq!(typed.gateway_version.as_deref(), version, "{r}");
            assert_eq!(r.get("gateway_version").is_some(), version.is_some(), "{r}");
            assert_eq!(typed.machine_id.as_str(), "m_t");
            assert_eq!(typed.base.gateway_id.as_str(), "m_t");
            assert_eq!(typed.role, "source");
        }
    }

    #[test]
    fn offer_override_parses_ranges_and_ignores_garbage() {
        let m = parse_offer_override(r#"{"catalog":[2,3]}"#).unwrap();
        assert_eq!(m.get(CATALOG), Some(&VersionRange::new(2, 3)));
        assert!(parse_offer_override("nope").is_none());
        // Without the variable the offer is the built-in window.
        if std::env::var(OFFER_PROTOCOLS_ENV).is_err() {
            assert_eq!(
                offered_protocols().get(CATALOG),
                Some(&VersionRange::window(CATALOG_VERSION))
            );
        }
    }
}

#[cfg(test)]
mod files_stream_tests;

#[cfg(test)]
mod trace_tests {
    //! Latency traces through one source connection carrying two hub
    //! clients (`caller.client_id` c1 and c2), with the fake backend
    //! behind the metered boundary.
    use super::*;
    use crate::agent::AgentConfig;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use std::collections::VecDeque;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
    use yahui_protocol::command::TabCreate;
    use yahui_protocol::{CommandId, WorkspaceId};

    const T1: &str = "5f0c2a9e41d87b36";

    struct Wire {
        rd: ReadHalf<DuplexStream>,
        wr: WriteHalf<DuplexStream>,
        next: u64,
        /// Notifications read while waiting for responses.
        pushes: VecDeque<Value>,
    }

    impl Wire {
        async fn read(&mut self) -> Value {
            let mut h = [0u8; 4];
            self.rd.read_exact(&mut h).await.unwrap();
            let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
            self.rd.read_exact(&mut b).await.unwrap();
            serde_json::from_slice(&b).unwrap()
        }

        /// A request as client `client` (a hub's caller), in trace `trace`.
        async fn call(&mut self, client: &str, trace: Option<&str>, method: &str, params: Value) -> Value {
            self.next += 1;
            let id = format!("r{}", self.next);
            let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params,
                                 "caller": {"client_id": client, "permission": "control"}});
            if let Some(t) = trace {
                req["trace"] = json!(t);
            }
            let frame = yahui_protocol::frame::encode_message(&req).unwrap();
            self.wr.write_all(&frame).await.unwrap();
            loop {
                let m = self.read().await;
                if m["id"] == id.as_str() {
                    return m;
                }
                self.pushes.push_back(m);
            }
        }

        /// The next `watch.event` of watch `watch` (other pushes are kept).
        async fn event(&mut self, watch: &str) -> Value {
            loop {
                if let Some(i) = self.pushes.iter().position(|m| m["params"]["watch_id"] == watch) {
                    return self.pushes.remove(i).unwrap();
                }
                let m = tokio::time::timeout(Duration::from_secs(5), self.read()).await.expect("a push");
                self.pushes.push_back(m);
            }
        }
    }

    async fn source() -> (Arc<Source>, Arc<Engine>, Wire, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let machine = MachineId::from("m_t");
        let meter = Arc::new(Meter::new(LatencyKind::Call));
        let backend = Arc::new(crate::metered::MeteredBackend::new(Arc::new(FakeBackend::open(None).unwrap()), meter));
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], machine)),
            backend,
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: Some(dir.path().to_string_lossy().into_owned()) },
        );
        engine.refresh_all().await;
        let jdir = dir.path().join("journal");
        crate::store::ensure_private_dir(&jdir).unwrap();
        let journal = Arc::new(Journal::open(&jdir).unwrap());
        let agent = AgentConfig { env: Some(yahui_agents::binding::Env::from_home(dir.path())), ..AgentConfig::default() };
        let source = Source::new(engine.clone(), journal, None, SourceConfig { agent, ..SourceConfig::default() });
        let (a, b) = tokio::io::duplex(1 << 20);
        tokio::spawn(source.clone().serve(b));
        let (rd, wr) = tokio::io::split(a);
        let mut w = Wire { rd, wr, next: 0, pushes: VecDeque::new() };
        let hello = json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "test", "client": {"platform": "test", "version": "0"}});
        assert!(w.call("hub", None, "session.hello", hello).await.get("result").is_some());
        (source, engine, w, dir)
    }

    fn tab_create(engine: &Engine, n: u32) -> Value {
        let snap = engine.snapshot();
        let rt = snap.runtimes.iter().find(|r| engine.runtime_view(r.id.as_str()).is_some_and(|v| v.session == "main")).unwrap();
        let ws: WorkspaceId = snap.workspaces.iter().find(|w| w.runtime_id == rt.id).unwrap().id.clone();
        let sub = ManagementSubmission {
            machine_id: MachineId::from("m_t"),
            command_id: CommandId::from(format!("cmd_{n:032x}")),
            runtime_id: rt.id.clone(),
            runtime_epoch: rt.epoch.clone(),
            command: ManagementCommand::TabCreate(TabCreate { workspace_id: ws, label: None, folder: None, terminal_id: None }),
        };
        serde_json::to_value(sub.to_params()).unwrap()
    }

    fn ops(steps: &Value) -> Vec<String> {
        steps.as_array().map(|a| a.iter().map(|s| s["op"].as_str().unwrap().to_owned()).collect()).unwrap_or_default()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn resources_reject_a_different_machine_before_sampling() {
        let (_source, _, mut wire, _dir) = source().await;
        let reply = wire.call("c1", None, "machine.resources", json!({"machine_id":"m_other"})).await;
        assert!(reply.get("error").is_some(), "{reply}");
        assert!(reply.get("result").is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_untraced_request_and_its_pushes_carry_nothing() {
        let (source, engine, mut w, _dir) = source().await;
        let watch = w.call("c1", None, "catalog.watch", json!({"machine_id": "m_t"})).await;
        assert!(watch.get("timing").is_none(), "{watch}");
        let wid = watch["result"]["watch_id"].as_str().unwrap().to_owned();
        let r = w.call("c1", None, "command.submit", tab_create(&engine, 1)).await;
        assert_eq!(r["result"]["state"], "submitted", "{r}");
        assert!(r.get("timing").is_none(), "{r}");
        engine.reread("main").await;
        let ev = w.event(&wid).await;
        assert!(ev.get("traces").is_none(), "{ev}");
        assert!(!source.traces.any(), "nothing kept for untraced requests");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_traced_request_is_timed_and_its_client_s_pushes_in_scope_are_marked() {
        let (source, engine, mut w, _dir) = source().await;
        let mine = w.call("c1", None, "catalog.watch", json!({"machine_id": "m_t"})).await["result"]["watch_id"].as_str().unwrap().to_owned();
        let theirs = w.call("c2", None, "catalog.watch", json!({"machine_id": "m_t"})).await["result"]["watch_id"].as_str().unwrap().to_owned();

        // The first request of the trace: at 0, with the journal and the
        // backend call as its steps.
        let r = w.call("c1", Some(T1), "command.submit", tab_create(&engine, 1)).await;
        assert_eq!(r["result"]["state"], "submitted", "{r}");
        let src = &r["timing"]["source"];
        assert_eq!(src["at_ms"], 0, "{r}");
        let steps = ops(&src["steps"]);
        assert!(steps.contains(&"journal".to_owned()) && steps.contains(&"backend.execute".to_owned()), "{steps:?}");
        assert!(r["timing"].get("hub").is_none());

        // The catalog patch that follows: marked on c1's watch only, its
        // steps already reported on the response.
        engine.reread("main").await;
        let ev = w.event(&mine).await;
        let marks = ev["traces"].as_array().unwrap_or_else(|| panic!("marked: {ev}"));
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0]["id"], T1);
        assert!(marks[0]["source_ms"].is_u64());
        assert!(ops(&marks[0]["steps"]).is_empty(), "each step goes out once: {ev}");
        let ev = w.event(&theirs).await;
        assert!(ev.get("traces").is_none(), "another client's push: {ev}");

        // A later request of the trace counts from the first.
        source.traces.advance(Duration::from_millis(50));
        let g = w.call("c1", Some(T1), "command.get", json!({"machine_id": "m_t", "command_id": format!("cmd_{:032x}", 1)})).await;
        assert!(g["timing"]["source"]["at_ms"].as_u64().unwrap() >= 50, "{g}");
        // An error answer is timed too.
        let e = w.call("c1", Some(T1), "command.get", json!({"machine_id": "m_t", "command_id": "cmd_none"})).await;
        assert!(e.get("error").is_some() && e["timing"]["source"].is_object(), "{e}");

        // After the window, pushes are no longer marked.
        source.traces.advance(Duration::from_millis(yahui_protocol::trace::MARK_WINDOW_MS + 1));
        let r = w.call("c2", None, "command.submit", tab_create(&engine, 2)).await;
        assert_eq!(r["result"]["state"], "submitted", "{r}");
        engine.reread("main").await;
        let ev = w.event(&mine).await;
        assert!(ev.get("traces").is_none(), "expired: {ev}");
        assert!(!source.traces.any());
    }
}

#[cfg(test)]
mod groups_tests {
    //! `groups.*` through source connections: the protocol offered and
    //! gated, watches on two connections, the permission check behind a hub.
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use std::collections::VecDeque;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf};

    const G1: &str = "grp_4f7q2m9x0k3c8v1b6n5t2r7w9e";

    pub(super) struct Wire {
        rd: ReadHalf<DuplexStream>,
        wr: WriteHalf<DuplexStream>,
        next: u64,
        pushes: VecDeque<Value>,
    }

    impl Wire {
        pub(super) async fn open(source: &Arc<Source>, protocols: Value) -> (Wire, Value) {
            let (a, b) = tokio::io::duplex(1 << 20);
            tokio::spawn(source.clone().serve(b));
            let (rd, wr) = tokio::io::split(a);
            let mut w = Wire { rd, wr, next: 0, pushes: VecDeque::new() };
            let hello = json!({"protocols": protocols, "device_id": "hub", "client": {"platform": "test", "version": "0"}});
            let h = w.call(None, "session.hello", hello).await;
            (w, h)
        }

        async fn read(&mut self) -> Value {
            let mut h = [0u8; 4];
            self.rd.read_exact(&mut h).await.unwrap();
            let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
            self.rd.read_exact(&mut b).await.unwrap();
            serde_json::from_slice(&b).unwrap()
        }

        /// A request; `permission`: as a hub's caller with that permission.
        pub(super) async fn call(&mut self, permission: Option<&str>, method: &str, params: Value) -> Value {
            self.next += 1;
            let id = format!("r{}", self.next);
            let mut req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            if let Some(p) = permission {
                req["caller"] = json!({"client_id": "c1", "permission": p});
            }
            let frame = yahui_protocol::frame::encode_message(&req).unwrap();
            self.wr.write_all(&frame).await.unwrap();
            loop {
                let m = self.read().await;
                if m["id"] == id.as_str() {
                    return m;
                }
                self.pushes.push_back(m);
            }
        }

        pub(super) async fn event(&mut self, watch: &str) -> Value {
            loop {
                if let Some(i) = self.pushes.iter().position(|m| m["params"]["watch_id"] == watch) {
                    return self.pushes.remove(i).unwrap();
                }
                let m = tokio::time::timeout(Duration::from_secs(5), self.read()).await.expect("a push");
                self.pushes.push_back(m);
            }
        }

        /// No push for `watch` arrives within a short while.
        pub(super) async fn quiet(&mut self, watch: &str) {
            assert!(!self.pushes.iter().any(|m| m["params"]["watch_id"] == watch));
            if let Ok(m) = tokio::time::timeout(Duration::from_millis(200), self.read()).await {
                assert_ne!(m["params"]["watch_id"], watch, "unexpected push {m}");
                self.pushes.push_back(m);
            }
        }
    }

    pub(super) fn source() -> (Arc<Source>, tempfile::TempDir) {
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            Arc::new(FakeBackend::open(None).unwrap()),
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: None },
        );
        let dir = tempfile::tempdir().unwrap();
        let jdir = dir.path().join("journal");
        crate::store::ensure_private_dir(&jdir).unwrap();
        let journal = Arc::new(Journal::open(&jdir).unwrap());
        (Source::new(engine, journal, None, SourceConfig::default()), dir)
    }

    pub(super) fn all() -> Value {
        json!(yahui_protocol::version::supported_ranges())
    }

    #[test]
    fn the_source_offers_groups_1() {
        if std::env::var(OFFER_PROTOCOLS_ENV).is_err() {
            assert_eq!(offered_protocols().get(GROUPS), Some(&VersionRange::new(1, 1)));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_reaches_watchers_on_two_connections() {
        let (s, _dir) = source();
        let (mut a, h) = Wire::open(&s, all()).await;
        let caps: Vec<String> = serde_json::from_value(h["result"]["capabilities"].clone()).unwrap();
        for m in GROUPS_METHODS {
            assert!(caps.contains(&m.to_owned()), "{m}: {caps:?}");
        }
        assert_eq!(h["result"]["protocols"]["groups"], 1);
        let (mut b, _) = Wire::open(&s, all()).await;

        let wa = a.call(Some("read"), "groups.watch", json!({"machine_id": "m_t"})).await;
        let r = &wa["result"];
        assert_eq!(r["seq"], "0", "{wa}");
        assert_eq!(r["revision"], "0");
        assert_eq!(r["groups"], json!([]));
        assert_eq!(r["cache_epoch"], s.groups.epoch().as_str());
        let wa = r["watch_id"].as_str().unwrap().to_owned();
        let wb = b.call(None, "groups.watch", json!({"machine_id": "m_t"})).await["result"]["watch_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let c = a.call(Some("control"), "groups.create", json!({"machine_id": "m_t", "group_id": G1, "name": "Release",
            "members": [{"machine_id": "m_t", "workspace_id": "ws_1"}]})).await;
        assert_eq!(c["result"], json!({"revision": "1"}), "{c}");
        for (w, id) in [(&mut a, &wa), (&mut b, &wb)] {
            let ev = w.event(id).await;
            let p = &ev["params"];
            assert_eq!(p["type"], "groups.changed");
            assert_eq!(p["seq"], "1");
            assert_eq!(p["cache_epoch"], s.groups.epoch().as_str());
            assert_eq!(p["data"]["revision"], "1");
            assert_eq!(p["data"]["groups"][0]["name"], "Release");
            assert_eq!(p["data"]["groups"][0]["members"][0]["workspace_id"], "ws_1");
        }
        // A repeated create answers the same revision and sends nothing.
        let c = b.call(None, "groups.create", json!({"machine_id": "m_t", "group_id": G1, "name": "Release"})).await;
        assert_eq!(c["result"]["revision"], "1", "{c}");
        a.quiet(&wa).await;

        // watch.close ends a's watch; b still gets the next change.
        let cl = a.call(None, "watch.close", json!({"watch_id": wa})).await;
        assert_eq!(cl["result"]["closed"], true, "{cl}");
        let r = b.call(None, "groups.rename", json!({"machine_id": "m_t", "group_id": G1, "name": "Ship"})).await;
        assert_eq!(r["result"]["revision"], "2", "{r}");
        assert_eq!(b.event(&wb).await["params"]["data"]["groups"][0]["name"], "Ship");
        a.quiet(&wa).await;

        // Reason codes reach the wire.
        let e = b.call(None, "groups.add_member", json!({"machine_id": "m_t", "group_id": "grp_00000000000000000000000000",
            "member": {"machine_id": "m_t", "workspace_id": "ws_2"}})).await;
        assert_eq!(e["error"]["data"]["code"], "group_not_found", "{e}");
        let e = b.call(None, "groups.rename", json!({"machine_id": "m_t", "group_id": G1, "name": " "})).await;
        assert_eq!(e["error"]["data"]["code"], "invalid_name", "{e}");
        // Another machine's store is not here.
        let e = b.call(None, "groups.watch", json!({"machine_id": "m_other"})).await;
        assert_eq!(e["error"]["data"]["code"], "target_stale", "{e}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_caller_may_watch_but_not_write() {
        let (s, _dir) = source();
        let (mut a, _) = Wire::open(&s, all()).await;
        let w = a.call(Some("read"), "groups.watch", json!({"machine_id": "m_t"})).await;
        assert!(w.get("result").is_some(), "{w}");
        let writes = [
            ("groups.create", json!({"machine_id": "m_t", "group_id": G1, "name": "A"})),
            ("groups.rename", json!({"machine_id": "m_t", "group_id": G1, "name": "A"})),
            ("groups.delete", json!({"machine_id": "m_t", "group_id": G1})),
            ("groups.add_member", json!({"machine_id": "m_t", "group_id": G1, "member": {"machine_id": "m_t", "workspace_id": "ws_1"}})),
            ("groups.remove_member", json!({"machine_id": "m_t", "group_id": G1, "members": []})),
        ];
        for (m, p) in writes {
            let e = a.call(Some("read"), m, p).await;
            assert_eq!(e["error"]["data"]["code"], "forbidden", "{m}: {e}");
        }
        assert_eq!(s.groups.snapshot().0.as_str(), "0", "nothing changed");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn without_the_protocol_every_method_is_refused() {
        let (s, _dir) = source();
        let mut ranges = yahui_protocol::version::supported_ranges();
        ranges.remove(GROUPS);
        let (mut a, h) = Wire::open(&s, json!(ranges)).await;
        assert!(h["result"]["protocols"].get("groups").is_none(), "{h}");
        let caps = h["result"]["capabilities"].to_string();
        assert!(!caps.contains("groups."), "{caps}");
        for m in GROUPS_METHODS {
            let e = a.call(None, m, json!({"machine_id": "m_t", "group_id": G1, "name": "A"})).await;
            assert_eq!(e["error"]["data"]["code"], "protocol_unavailable", "{m}: {e}");
        }
    }
}

#[cfg(test)]
mod account_usage_tests {
    //! `account_usage.*` through source connections: the protocol offered
    //! and gated, a watch's events, the permission check behind a hub.
    use super::groups_tests::{all, source, Wire};
    use super::*;

    const REV: &str = "1796811000000";

    fn settings(rev: &str, machine: &str) -> Value {
        json!({"revision": rev, "agents": [{"agent": "claude", "machine_id": machine, "interval_s": 600}]})
    }

    #[test]
    fn the_source_offers_account_usage_1() {
        if std::env::var(OFFER_PROTOCOLS_ENV).is_err() {
            assert_eq!(offered_protocols().get(ACCOUNT_USAGE), Some(&VersionRange::new(1, 1)));
        }
    }

    #[tokio::test]
    async fn watch_configure_and_check_from_a_control_caller() {
        let (s, _dir) = source();
        let (mut a, h) = Wire::open(&s, all()).await;
        assert_eq!(h["result"]["protocols"]["account_usage"], 1, "{h}");
        let caps = h["result"]["capabilities"].as_array().unwrap();
        for m in ACCOUNT_USAGE_METHODS {
            assert!(caps.contains(&json!(m)), "{m}");
        }
        let w = a.call(Some("read"), "account_usage.watch", json!({"machine_id": "m_t"})).await;
        let r = &w["result"];
        let wid = r["watch_id"].as_str().unwrap().to_owned();
        assert_eq!(r["seq"], "0");
        assert_eq!(r["cache_epoch"], s.engine.cache_epoch());
        assert_eq!(r["state"]["settings"]["revision"], "0");
        assert_eq!(r["state"]["tool"]["state"], "absent");
        assert_eq!(r["state"]["agents"][3], json!({"kind": "grok", "name": "Grok Build"}));
        assert_eq!(r["state"]["readings"], json!([]));

        let c = a.call(Some("control"), "account_usage.configure", json!({"machine_id": "m_t", "settings": settings(REV, "m_t")})).await;
        assert_eq!(c["result"]["settings"]["revision"], REV, "{c}");
        let ev = a.event(&wid).await;
        assert_eq!(ev["params"]["type"], "account_usage.changed");
        assert_eq!(ev["params"]["seq"], "1");
        assert_eq!(ev["params"]["data"]["readings"][0], json!({"agent": "claude", "status": "waiting", "accounts": []}));

        // An older copy: the answer is the newer one; nothing changes.
        let c = a.call(Some("control"), "account_usage.configure", json!({"machine_id": "m_t", "settings": settings("5", "m_other")})).await;
        assert_eq!(c["result"]["settings"]["revision"], REV);
        a.quiet(&wid).await;
        // Not valid.
        let e = a.call(None, "account_usage.configure", json!({"machine_id": "m_t", "settings": {"revision": "0"}})).await;
        assert_eq!(e["error"]["data"]["code"], "invalid_settings", "{e}");
        // check answers at once; the work happens in the schedule.
        let c = a.call(Some("control"), "account_usage.check", json!({"machine_id": "m_t"})).await;
        assert_eq!(c["result"], json!({}), "{c}");
        // Another machine's id.
        let e = a.call(None, "account_usage.watch", json!({"machine_id": "m_other"})).await;
        assert_eq!(e["error"]["data"]["code"], "target_stale");
    }

    #[tokio::test]
    async fn a_read_caller_watches_but_cannot_write() {
        let (s, _dir) = source();
        let (mut a, _) = Wire::open(&s, all()).await;
        let w = a.call(Some("read"), "account_usage.watch", json!({"machine_id": "m_t"})).await;
        assert!(w["result"]["watch_id"].is_string(), "{w}");
        for (m, p) in [
            ("account_usage.configure", json!({"machine_id": "m_t", "settings": settings(REV, "m_t")})),
            ("account_usage.check", json!({"machine_id": "m_t"})),
        ] {
            let e = a.call(Some("read"), m, p).await;
            assert_eq!(e["error"]["data"]["code"], "forbidden", "{m}: {e}");
        }
        assert_eq!(s.account_usage.settings().revision.as_str(), "0", "nothing changed");
    }

    #[tokio::test]
    async fn without_the_protocol_the_methods_are_unavailable() {
        let (s, _dir) = source();
        let mut ranges = yahui_protocol::version::supported_ranges();
        ranges.remove(ACCOUNT_USAGE);
        let (mut a, h) = Wire::open(&s, json!(ranges)).await;
        assert!(h["result"]["protocols"].get("account_usage").is_none(), "{h}");
        assert!(!h["result"]["capabilities"].to_string().contains("account_usage."));
        for m in ACCOUNT_USAGE_METHODS {
            let e = a.call(None, m, json!({"machine_id": "m_t", "settings": settings(REV, "m_t")})).await;
            assert_eq!(e["error"]["data"]["code"], "protocol_unavailable", "{m}: {e}");
        }
    }
}

#[cfg(test)]
mod selection_tests {
    //! `terminal.view.read_selection` through a source connection with the
    //! fake backend (rendered `lite`, stream `main`).
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use std::collections::VecDeque;
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf};

    struct Wire {
        rd: ReadHalf<DuplexStream>,
        wr: WriteHalf<DuplexStream>,
        next: u64,
        pushes: VecDeque<Value>,
    }

    impl Wire {
        async fn open(source: &Arc<Source>) -> Wire {
            let (a, b) = tokio::io::duplex(1 << 20);
            tokio::spawn(source.clone().serve(b));
            let (rd, wr) = tokio::io::split(a);
            let mut w = Wire { rd, wr, next: 0, pushes: VecDeque::new() };
            let hello = json!({"protocols": yahui_protocol::version::supported_ranges(), "device_id": "test", "client": {"platform": "test", "version": "0"}});
            assert!(w.call("session.hello", hello).await.get("result").is_some());
            w
        }

        async fn read(&mut self) -> Value {
            let mut h = [0u8; 4];
            self.rd.read_exact(&mut h).await.unwrap();
            let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
            self.rd.read_exact(&mut b).await.unwrap();
            serde_json::from_slice(&b).unwrap()
        }

        async fn call(&mut self, method: &str, params: Value) -> Value {
            self.next += 1;
            let id = format!("r{}", self.next);
            let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            let frame = yahui_protocol::frame::encode_message(&req).unwrap();
            self.wr.write_all(&frame).await.unwrap();
            loop {
                let m = self.read().await;
                if m["id"] == id.as_str() {
                    return m;
                }
                self.pushes.push_back(m);
            }
        }

        /// The first `output` event of `view` (queued or still to come).
        async fn output(&mut self, view: &str) -> Value {
            let find = |m: &Value| {
                (m["method"] == "terminal.view.event" && m["params"]["view_id"] == view)
                    .then(|| m["params"]["events"].as_array().unwrap().iter().find(|e| e["type"] == "output").cloned())
                    .flatten()
            };
            while let Some(m) = self.pushes.pop_front() {
                if let Some(o) = find(&m) {
                    return o;
                }
            }
            loop {
                let m = tokio::time::timeout(Duration::from_secs(5), self.read()).await.expect("an output event");
                if let Some(o) = find(&m) {
                    return o;
                }
            }
        }
    }

    /// The text between two cells comes back with the line the terminal
    /// wrapped joined; the frame names the rows. A changed epoch, a stale
    /// revision, an unknown view and a stream view are refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_rendered_view_reads_a_selection_with_wrapped_lines_joined() {
        let fake = Arc::new(FakeBackend::open(None).unwrap());
        let engine = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            fake.clone(),
            "c_test".into(),
            EngineConfig { min_refresh_interval: Duration::ZERO, watch_queue_bytes: 1 << 20, home: None },
        );
        engine.refresh_all().await;
        let dir = tempfile::tempdir().unwrap();
        let jdir = dir.path().join("journal");
        crate::store::ensure_private_dir(&jdir).unwrap();
        let source = Source::new(engine.clone(), Arc::new(Journal::open(&jdir).unwrap()), None, SourceConfig::default());
        let mut w = Wire::open(&source).await;

        let snap = engine.snapshot();
        let rt = |session: &str| {
            snap.runtimes
                .iter()
                .find(|r| engine.runtime_view(r.id.as_str()).is_some_and(|v| v.session == session))
                .unwrap()
                .clone()
        };
        let lite = rt("lite");
        // 20 columns: "SEL-" and 21 more cells wrap into two rows.
        let long = format!("SEL-{}", "y".repeat(21));
        let mut text: String = (0..6).map(|i| format!("line {i}\r\n")).collect();
        text.push_str(&long);
        fake.control("fake.output", &json!({"session": "lite", "terminal_id": "term-1", "text": text}))
            .unwrap()
            .unwrap();
        let tab = engine.deriver().tab_id(&lite.id, "tab-1");
        let open = w
            .call("terminal.view.open", json!({"machine_id": "m_t", "runtime_epoch": lite.epoch, "tab_id": tab, "cols": 20, "rows": 4, "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"}}))
            .await;
        let r = &open["result"];
        assert_eq!(r["read_selection"], true, "{open}");
        let (view, epoch) = (r["view_id"].as_str().unwrap().to_owned(), r["source_epoch"].as_str().unwrap().to_owned());
        let frame = w.output(&view).await;
        let term = frame["terminal_id"].clone();
        // 8 rows (6 lines, the long one in two), the last 4 on screen.
        assert_eq!(frame["top_row"], 4, "{frame}");
        let rev = frame["content_revision"].as_u64().expect("a content revision");
        let read = |epoch: &str, view: &str, rev: Option<u64>| {
            json!({"view_id": view, "terminal_id": term, "source_epoch": epoch,
                   "anchor": {"row": 6, "col": 0}, "cursor": {"row": 7, "col": 19}, "content_revision": rev})
        };
        let got = w.call("terminal.view.read_selection", read(&epoch, &view, Some(rev))).await;
        assert_eq!(got["result"], json!({"text": long}), "{got}");
        let code = |m: &Value| m["error"]["data"]["code"].as_str().unwrap_or_default().to_owned();
        let e = w.call("terminal.view.read_selection", read("se_old_1", &view, None)).await;
        assert_eq!(code(&e), "target_stale", "{e}");
        let e = w.call("terminal.view.read_selection", read(&epoch, "tv_nope", None)).await;
        assert_eq!(code(&e), "view_not_found", "{e}");
        fake.control("fake.output", &json!({"session": "lite", "terminal_id": "term-1", "text": "\r\nmore"}))
            .unwrap()
            .unwrap();
        let e = w.call("terminal.view.read_selection", read(&epoch, &view, Some(rev))).await;
        assert_eq!(code(&e), "content_stale", "{e}");

        // A stream view does not offer it.
        let main = rt("main");
        let tab = engine.deriver().tab_id(&main.id, "tab-2");
        let open = w
            .call("terminal.view.open", json!({"machine_id": "m_t", "runtime_epoch": main.epoch, "tab_id": tab, "cols": 20, "rows": 4, "theme": {"appearance": "light", "foreground": "#24292f", "background": "#ffffff"}}))
            .await;
        let r = &open["result"];
        assert!(r.get("read_selection").is_none(), "{open}");
        let (sview, sepoch) = (r["view_id"].as_str().unwrap().to_owned(), r["source_epoch"].as_str().unwrap().to_owned());
        let sframe = w.output(&sview).await;
        let e = w
            .call(
                "terminal.view.read_selection",
                json!({"view_id": sview, "terminal_id": sframe["terminal_id"], "source_epoch": sepoch,
                       "anchor": {"row": 0, "col": 0}, "cursor": {"row": 0, "col": 1}}),
            )
            .await;
        assert_eq!(code(&e), "capability_unavailable", "{e}");
    }
}
