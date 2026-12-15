//! One runtime: one configured Herdr session (server).
//!
//! A supervisor task per session owns liveness, the epoch and change
//! detection:
//!
//! 1. **Probe**: connect to the JSON API socket, take the peer's process
//!    identity, `ping`. Success → online with the epoch of that server
//!    instance ([`crate::epoch`]) and the version its pong names; failure →
//!    stale (the engine keeps the last entities, the runtime its last
//!    version) and the probe is retried with a short backoff, so recovery
//!    is automatic.
//! 2. **Subscribe** to Herdr's directory events plus
//!    `pane.agent_status_changed` for every current pane (status is the only
//!    per-pane event; output events are never subscribed). Every event is an
//!    invalidation hint for the engine, which coalesces them and re-reads the
//!    snapshot (architecture §6.4). After (re)subscribing the session is
//!    invalidated once, covering anything that happened before the
//!    subscription.
//! 3. The stream ending (`events_lost`, an error, the server going away)
//!    sends the supervisor back to 1. So does a changed pane set (to extend
//!    the status subscriptions) and a failed snapshot read.
//! 4. A slow periodic reconcile (default 30 s) re-probes and invalidates, as
//!    a safety net for changes Herdr reports no event for (cwd, branch).
//! 5. **Boot evidence**: once the server has a workspace, one inactive
//!    ClientShell connection (`surface_active: false`) is held for the
//!    server's lifetime and its `boot_id` confirms the epoch. It is never
//!    opened while the server has no workspace (Herdr would create one).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use herdr_client::wire::api::schema::{LayoutNode, SessionSnapshot};
use herdr_client::{ApiClient, CallObserver, EventItem, SessionSockets, ShellConnection, ShellOptions};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{watch, Notify};
use tracing::{debug, info, warn};
use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};
use yahui_source::backend::{AgentInput, BackendError, EventSink, LaunchLine, Liveness, NativeSnapshot, RuntimeInfo};

use crate::epoch::{self, Instance};
use crate::git::BranchCache;
use crate::mapping::{self, MapError, MapInputs, StatusObs};

/// Epoch reported before the first server instance was ever seen.
pub const NO_EPOCH: &str = "none";

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF_MIN: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_millis(1000);
const BOOT_RETRY: Duration = Duration::from_secs(5);
const MAP_ATTEMPTS: usize = 4;
/// How often `agent.start` is asked again while the pane's shell is not
/// idle yet (a new terminal before its first prompt).
const LAUNCH_RETRY: Duration = Duration::from_millis(200);
/// How many names `agent.start` may find taken since the snapshot it chose
/// the name from.
const NAME_ATTEMPTS: usize = 8;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Runtime session name (`default` for Herdr's default session).
    pub name: String,
    pub sockets: SessionSockets,
    /// Safety-net reconcile interval.
    pub reconcile: Duration,
}

#[derive(Debug)]
struct State {
    liveness: Liveness,
    /// Process evidence of the current server instance (from the probe).
    instance: Option<Instance>,
    /// The version the server said in the last `ping` that succeeded; kept
    /// while it does not answer.
    version: Option<String>,
    /// What the epoch is derived from (the instance key, possibly extended
    /// by a contradicting boot ID).
    epoch_key: Option<String>,
    epoch: String,
    /// ClientShell boot ID confirmed for the current instance.
    boot: Option<String>,
    /// Panes of the latest snapshot (status subscriptions follow it).
    panes: BTreeSet<String>,
    /// The latest snapshot had at least one workspace.
    has_workspaces: bool,
    /// A snapshot read failed since the last subscription.
    read_failed: bool,
}

#[derive(Default)]
struct ReadCache {
    /// Tab → (layout signature, exported tree).
    layouts: HashMap<String, (String, LayoutNode)>,
    branches: BranchCache,
    statuses: HashMap<String, StatusObs>,
}

/// The inactive ClientShell connection that carries the boot ID.
struct BootConn {
    conn: Arc<ShellConnection>,
    drain: tokio::task::JoinHandle<()>,
}

impl Drop for BootConn {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

pub struct Session {
    cfg: SessionConfig,
    api: ApiClient,
    cmd_api: ApiClient,
    sink: OnceLock<EventSink>,
    st: Mutex<State>,
    kick: Notify,
    probed: watch::Sender<bool>,
    cmd_lock: tokio::sync::Mutex<()>,
    read: tokio::sync::Mutex<ReadCache>,
}

fn offline(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::RuntimeOffline, msg, Retry::Safe)
}

/// The version a `ping` reply names (`result.version` of the pong, e.g.
/// `0.9.5` or `0.9.5-preview.12`); `None` when it names none.
fn pong_version(reply: &serde_json::Value) -> Option<String> {
    reply["result"]["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// Herdr API calls made for a latency trace are its steps
/// `herdr.<method>` (`yahui_source::trace`).
struct TraceSteps;

impl CallObserver for TraceSteps {
    fn wants(&self) -> bool {
        yahui_source::trace::active()
    }

    fn observed(&self, method: &str, elapsed: Duration, error: Option<&str>) {
        yahui_source::trace::record(&format!("herdr.{method}"), elapsed, error);
    }
}

impl Session {
    pub fn new(cfg: SessionConfig) -> Arc<Session> {
        Arc::new(Session {
            api: ApiClient::new(&cfg.sockets.api).with_timeout(Duration::from_secs(10)).with_observer(Arc::new(TraceSteps)),
            // Worktree commands run git; give them time.
            cmd_api: ApiClient::new(&cfg.sockets.api).with_timeout(Duration::from_secs(120)).with_observer(Arc::new(TraceSteps)),
            cfg,
            sink: OnceLock::new(),
            st: Mutex::new(State {
                liveness: Liveness::Stale,
                instance: None,
                version: None,
                epoch_key: None,
                epoch: NO_EPOCH.to_owned(),
                boot: None,
                panes: BTreeSet::new(),
                has_workspaces: false,
                read_failed: false,
            }),
            kick: Notify::new(),
            probed: watch::channel(false).0,
            cmd_lock: tokio::sync::Mutex::new(()),
            read: tokio::sync::Mutex::new(ReadCache::default()),
        })
    }

    /// Marks the session online at `epoch` without a probe (tests against a
    /// scripted server).
    #[cfg(test)]
    pub(crate) fn set_online_for_test(&self, epoch: &str) {
        let mut st = self.st.lock().unwrap();
        st.liveness = Liveness::Online;
        st.epoch = epoch.to_owned();
        // The scripted server runs in the test's own process.
        st.instance = epoch::identify(&self.cfg.sockets.api, Some(std::process::id()));
    }

    pub fn name(&self) -> &str {
        &self.cfg.name
    }

    /// The session's sockets.
    pub fn sockets(&self) -> &SessionSockets {
        &self.cfg.sockets
    }

    /// The JSON API client for reads.
    pub fn api(&self) -> &ApiClient {
        &self.api
    }

    /// The current epoch and whether the runtime is online.
    pub fn epoch_and_liveness(&self) -> (String, bool) {
        let st = self.st.lock().unwrap();
        (st.epoch.clone(), st.liveness == Liveness::Online)
    }

    pub fn start(self: &Arc<Self>, sink: EventSink) {
        let _ = self.sink.set(sink);
        tokio::spawn(self.clone().supervise());
    }

    fn invalidate(&self) {
        if let Some(s) = self.sink.get() {
            s.invalidate(&self.cfg.name);
        }
    }

    fn runtimes_changed(&self) {
        if let Some(s) = self.sink.get() {
            s.runtimes_changed();
            s.invalidate(&self.cfg.name);
        }
    }

    /// The runtime as the engine sees it. Waits (bounded) for the first
    /// probe so a starting daemon does not publish a spurious stale runtime.
    pub async fn info(&self) -> RuntimeInfo {
        let mut rx = self.probed.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|p| *p)).await;
        let st = self.st.lock().unwrap();
        RuntimeInfo {
            backend: yahui_protocol::catalog::Backend::Herdr,
            session_name: self.cfg.name.clone(),
            epoch: st.epoch.clone(),
            capabilities: mapping::capabilities(),
            liveness: st.liveness,
            backend_version: st.version.clone(),
        }
    }

    // -----------------------------------------------------------------
    // Probe and supervisor

    /// Connects to the API socket, identifies the peer process and pings.
    /// Returns the instance and the version the server said in its pong.
    async fn probe(&self) -> std::io::Result<(Instance, Option<String>)> {
        let path = self.cfg.sockets.api.clone();
        let work = async {
            let stream = UnixStream::connect(&path).await?;
            let pid = epoch::peer_pid(&stream);
            let (r, mut w) = stream.into_split();
            w.write_all(b"{\"id\":\"yahui-probe\",\"method\":\"ping\",\"params\":{}}\n")
                .await?;
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await?;
            let v: serde_json::Value = serde_json::from_str(&line)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            if v.get("result").is_none() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("ping failed: {line}"),
                ));
            }
            let inst = epoch::identify(&path, pid).ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "server identity unavailable")
            })?;
            Ok((inst, pong_version(&v)))
        };
        tokio::time::timeout(PROBE_TIMEOUT, work)
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "probe timed out"))?
    }

    /// Records a successful probe and the version the server said. Returns
    /// true when it is a different server instance than before.
    fn on_probe_ok(&self, inst: Instance, version: Option<String>) -> bool {
        let (new_instance, changed) = {
            let mut st = self.st.lock().unwrap();
            let new_instance = st.instance.as_ref().map(|i| &i.key) != Some(&inst.key);
            if new_instance {
                st.epoch_key = Some(inst.key.clone());
                st.epoch = epoch::epoch_of(&inst.key);
                st.boot = None;
                st.instance = Some(inst);
                info!(session = %self.cfg.name, epoch = %st.epoch, version = ?version, "herdr server instance");
            }
            let new_version = st.version != version;
            st.version = version;
            let was = st.liveness;
            st.liveness = Liveness::Online;
            (new_instance, new_instance || new_version || was != Liveness::Online)
        };
        if changed {
            self.runtimes_changed();
        }
        let _ = self.probed.send(true);
        new_instance
    }

    fn on_probe_failed(&self, e: &std::io::Error) {
        let changed = {
            let mut st = self.st.lock().unwrap();
            let was = st.liveness;
            st.liveness = Liveness::Stale;
            was != Liveness::Stale
        };
        if changed {
            info!(session = %self.cfg.name, error = %e, "herdr server unreachable; runtime stale");
            self.runtimes_changed();
        }
        let _ = self.probed.send(true);
    }

    async fn supervise(self: Arc<Self>) {
        let mut backoff = BACKOFF_MIN;
        let mut boot: Option<BootConn> = None;
        let mut boot_retry_at = Instant::now();
        loop {
            let (inst, version) = match self.probe().await {
                Ok(p) => p,
                Err(e) => {
                    boot = None;
                    self.on_probe_failed(&e);
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                    continue;
                }
            };
            backoff = BACKOFF_MIN;
            if self.on_probe_ok(inst.clone(), version) {
                boot = None;
                boot_retry_at = Instant::now();
                let mut rc = self.read.lock().await;
                rc.layouts.clear();
            }

            let panes: Vec<String> = {
                let mut st = self.st.lock().unwrap();
                st.read_failed = false;
                st.panes.iter().cloned().collect()
            };
            let mut stream = match self.api.subscribe_directory(&panes).await {
                Ok(s) => s,
                Err(herdr_client::ApiError::Herdr { code, message }) => {
                    // Typically a pane that is gone: learn the current panes.
                    debug!(session = %self.cfg.name, %code, %message, "subscription refused; re-reading panes");
                    if let Ok(s) = self.api.session_snapshot().await {
                        self.note_snapshot(&s);
                    }
                    tokio::time::sleep(BACKOFF_MIN).await;
                    continue;
                }
                Err(e) => {
                    debug!(session = %self.cfg.name, error = %e, "subscription failed");
                    tokio::time::sleep(BACKOFF_MIN).await;
                    continue;
                }
            };
            let subscribed: BTreeSet<String> = panes.into_iter().collect();
            self.invalidate();

            let mut tick = tokio::time::interval(self.cfg.reconcile);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await; // the first tick is immediate
            loop {
                if boot
                    .as_ref()
                    .is_some_and(|b| b.conn.close_reason().is_some())
                {
                    boot = None;
                }
                let wants_boot = boot.is_none()
                    && Instant::now() >= boot_retry_at
                    && self.st.lock().unwrap().has_workspaces;
                if wants_boot {
                    boot = self.connect_boot(&inst).await;
                    if boot.is_none() {
                        boot_retry_at = Instant::now() + BOOT_RETRY;
                    }
                }
                tokio::select! {
                    item = stream.next() => match item {
                        Some(EventItem::End(end)) => {
                            debug!(session = %self.cfg.name, ?end, "event stream ended; resubscribing");
                            break;
                        }
                        None => break,
                        Some(_) => self.invalidate(),
                    },
                    _ = tick.tick() => {
                        match self.probe().await {
                            Ok((i, _)) if i.key == inst.key => self.invalidate(),
                            _ => break,
                        }
                    }
                    _ = self.kick.notified() => {
                        let st = self.st.lock().unwrap();
                        if st.read_failed || st.panes != subscribed {
                            break;
                        }
                    }
                    _ = tokio::time::sleep_until(boot_retry_at.into()), if boot.is_none() && Instant::now() < boot_retry_at => {}
                }
            }
        }
    }

    /// Opens the inactive ClientShell connection and confirms the boot ID.
    /// Only when the server has a workspace right now.
    async fn connect_boot(&self, inst: &Instance) -> Option<BootConn> {
        // Re-check immediately before connecting: a ClientShell connection
        // to an empty server makes Herdr create a default workspace.
        match self.api.session_snapshot().await {
            Ok(s) if !s.workspaces.is_empty() => {}
            Ok(s) => {
                self.note_snapshot(&s);
                return None;
            }
            Err(_) => return None,
        }
        let opts = ShellOptions {
            surface_active: false,
            resync_on_reset: false,
            ..ShellOptions::default()
        };
        let conn = match ShellConnection::connect(&self.cfg.sockets.client, opts).await {
            Ok(c) => Arc::new(c),
            Err(e) => {
                warn!(session = %self.cfg.name, error = %e, "could not open the boot-evidence connection");
                return None;
            }
        };
        let boot_id = conn.snapshot()?.boot_id.clone();
        self.confirm_boot(inst, &boot_id);
        let c = conn.clone();
        let drain = tokio::spawn(async move { while c.next_event().await.is_some() {} });
        Some(BootConn { conn, drain })
    }

    fn confirm_boot(&self, inst: &Instance, boot_id: &str) {
        let changed = {
            let mut st = self.st.lock().unwrap();
            if st.instance.as_ref() != Some(inst) {
                return;
            }
            let contradicts = match &st.boot {
                None => !epoch::boot_matches(inst, boot_id),
                Some(b) => b != boot_id,
            };
            st.boot = Some(boot_id.to_owned());
            if contradicts {
                let key = format!("{}|boot:{boot_id}", inst.key);
                st.epoch = epoch::epoch_of(&key);
                st.epoch_key = Some(key);
                warn!(session = %self.cfg.name, %boot_id, epoch = %st.epoch,
                    "boot ID contradicts the server process evidence; new epoch");
            } else {
                debug!(session = %self.cfg.name, %boot_id, "boot ID confirms the epoch");
            }
            contradicts
        };
        if changed {
            self.runtimes_changed();
        }
    }

    /// Records what the supervisor needs from a snapshot (pane set, whether
    /// there is a workspace) and wakes it when that changed.
    fn note_snapshot(&self, s: &SessionSnapshot) {
        let panes: BTreeSet<String> = s.panes.iter().map(|p| p.pane_id.clone()).collect();
        let wake = {
            let mut st = self.st.lock().unwrap();
            let has = !s.workspaces.is_empty();
            let wake = st.panes != panes || (has && !st.has_workspaces);
            st.panes = panes;
            st.has_workspaces = has;
            wake
        };
        if wake {
            self.kick.notify_one();
        }
    }

    fn note_read_failure(&self) {
        self.st.lock().unwrap().read_failed = true;
        self.kick.notify_one();
    }

    // -----------------------------------------------------------------
    // Reads

    /// `session.snapshot` plus `layout.export` for multi-pane tabs whose
    /// shape changed since the last read (one batch, concurrently), mapped
    /// to the catalog.
    pub async fn snapshot(&self) -> Result<NativeSnapshot, BackendError> {
        let mut rc = self.read.lock().await;
        for attempt in 0..MAP_ATTEMPTS {
            let snap = match self.api.session_snapshot().await {
                Ok(s) => s,
                Err(e) => {
                    self.note_read_failure();
                    return Err(BackendError(format!("session.snapshot: {e}")));
                }
            };
            let sigs: HashMap<&str, String> = snap
                .layouts
                .iter()
                .map(|l| (l.tab_id.as_str(), mapping::layout_signature(l)))
                .collect();
            let mut inputs = MapInputs::default();
            let mut fetch = Vec::new();
            for t in mapping::tabs_needing_export(&snap) {
                match (rc.layouts.get(&t), sigs.get(t.as_str())) {
                    (Some((old, node)), Some(sig)) if old == sig => {
                        inputs.layouts.insert(t, node.clone());
                    }
                    _ => fetch.push(t),
                }
            }
            let mut set = tokio::task::JoinSet::new();
            for t in fetch {
                let api = self.api.clone();
                set.spawn(async move {
                    let r = api.layout_export(Some(&t), None).await;
                    (t, r)
                });
            }
            let mut retry = false;
            while let Some(j) = set.join_next().await {
                let Ok((t, r)) = j else { continue };
                match r {
                    Ok(desc) => {
                        if let Some(sig) = sigs.get(t.as_str()) {
                            rc.layouts
                                .insert(t.clone(), (sig.clone(), desc.root.clone()));
                        }
                        inputs.layouts.insert(t, desc.root);
                    }
                    // The tab went away after the snapshot: read again.
                    Err(herdr_client::ApiError::Herdr { .. }) => retry = true,
                    Err(e) => {
                        self.note_read_failure();
                        return Err(BackendError(format!("layout.export: {e}")));
                    }
                }
            }
            let tabs: BTreeSet<&str> = snap.tabs.iter().map(|t| t.tab_id.as_str()).collect();
            rc.layouts.retain(|t, _| tabs.contains(t.as_str()));
            if retry {
                continue;
            }
            let checkouts: Vec<String> = snap
                .workspaces
                .iter()
                .filter_map(|w| w.worktree.as_ref().map(|wt| wt.checkout_path.clone()))
                .collect();
            inputs.branches = rc.branches.branches(&checkouts).await;
            mapping::observe_statuses(&mut rc.statuses, &snap, &yahui_source::time::now_rfc3339());
            inputs.statuses = rc.statuses.clone();
            match mapping::map_snapshot(&snap, &inputs) {
                Ok(n) => {
                    self.note_snapshot(&snap);
                    return Ok(n);
                }
                Err(MapError::Inconsistent(t)) | Err(MapError::MissingLayout(t)) => {
                    debug!(session = %self.cfg.name, tab = %t, attempt, "layout changed while reading; again");
                    rc.layouts.remove(&t);
                }
            }
        }
        // Still changing: try again soon rather than publish a mix.
        self.invalidate();
        Err(BackendError(
            "the session kept changing while it was read".into(),
        ))
    }

    pub async fn worktree_list(&self, workspace: &str) -> Result<Vec<WorktreeEntry>, ApiError> {
        if self.st.lock().unwrap().liveness != Liveness::Online {
            return Err(offline("herdr is not reachable"));
        }
        let (_, list) = self
            .api
            .worktree_list(herdr_client::wire::api::schema::WorktreeListParams {
                workspace_id: Some(workspace.to_owned()),
                cwd: None,
                trust_repository: crate::commands::TRUST_REPOSITORY,
            })
            .await
            .map_err(|e| mapping::map_transport_error(&e))?;
        // Unusable rows (bare, prunable) are kept and flagged;
        // dirtiness and commit times are added by the source.
        Ok(list
            .into_iter()
            .map(|w| WorktreeEntry {
                path: w.path,
                branch: w.branch,
                workspace_id: w.open_workspace_id.map(Into::into),
                is_main: !w.is_linked_worktree,
                is_linked: w.is_linked_worktree,
                detached: w.is_detached,
                bare: w.is_bare,
                prunable: w.is_prunable,
                ..Default::default()
            })
            .collect())
    }

    // -----------------------------------------------------------------
    // Terminal input (agent intents)

    /// Types into the agent of a terminal through Herdr's own agent input:
    /// `agent.prompt` (paste, bracketed when the pane asked for it, then
    /// Enter after 300 ms) for a prompt, `agent.send_keys` (keys encoded for
    /// the pane's current keyboard mode) for a key. Both check that the
    /// pane's foreground is the agent Herdr detected; `agent.prompt` also
    /// refuses, before it writes anything, while Herdr reports the agent
    /// `blocked` (a dialog): that refusal is the guard that keeps a prompt
    /// out of a dialog which opened after the source's last screen read, so
    /// a prompt never goes around it. A prompt to a pane where Herdr detects
    /// no agent is refused with nothing written (`not_ready`): the source
    /// types there as a paste and a key, reading the screen between them.
    /// A paste without submit is Herdr's pane input `pane.send_input
    /// {text}`, which pastes (bracketed when the pane asked) and presses
    /// nothing; literal text is `pane.send_text`, which writes its bytes
    /// as they are (a picker's search box that ignores a paste); a key to a
    /// pane without a detected agent is the pane input too. One call, never retried; see [`mapping::map_input_error`] for
    /// what an error means.
    pub async fn agent_input(&self, terminal: &str, input: AgentInput) -> Result<(), ApiError> {
        let pane = self.input_pane(terminal).await?;
        match (&input, pane.agent.is_some()) {
            (AgentInput::Paste { .. } | AgentInput::Text { .. }, _) | (AgentInput::Key { .. }, false) => {
                return self.pane_input(&pane.pane_id, &input).await
            }
            (AgentInput::Prompt { .. }, false) => {
                return Err(mapping::map_input_error(&herdr_client::ApiError::Herdr {
                    code: "agent_not_ready".into(),
                    message: format!("herdr detects no agent in pane {}", pane.pane_id),
                }))
            }
            _ => {}
        }
        let (method, params) = match &input {
            // Herdr's agent.prompt submits with Enter: the key every agent
            // Yahui knows uses.
            AgentInput::Prompt { text, submit_key } if *submit_key == "enter" => {
                ("agent.prompt", serde_json::json!({"target": pane.pane_id, "text": text}))
            }
            AgentInput::Prompt { .. } => {
                return Err(mapping::map_input_error(&herdr_client::ApiError::Herdr {
                    code: "invalid_key".into(),
                    message: "herdr submits a prompt with enter only".into(),
                }))
            }
            AgentInput::Key { key } => ("agent.send_keys", serde_json::json!({"target": pane.pane_id, "keys": [key]})),
            AgentInput::Paste { .. } | AgentInput::Text { .. } => unreachable!("handled above"),
        };
        // agent.prompt answers once the paste and the Enter are written
        // (≥ 300 ms); the command client allows for that.
        self.cmd_api.call_raw(method, params).await.map(|_| ()).map_err(|e| mapping::map_input_error(&e))
    }

    /// Types into an agent the source is starting (`launch.answer`,
    /// `launch.send`): always Herdr's pane input. While Herdr's own launch
    /// tracking has not seen the agent ready it refuses its agent methods
    /// (`agent_not_ready`), and the source has read the agent's screen just
    /// before.
    pub async fn launch_input(&self, terminal: &str, input: AgentInput) -> Result<(), ApiError> {
        let pane = self.input_pane(terminal).await?;
        self.pane_input(&pane.pane_id, &input).await
    }

    /// The pane that shows `terminal`, for typing into it.
    async fn input_pane(&self, terminal: &str) -> Result<herdr_client::wire::api::schema::PaneInfo, ApiError> {
        if !self.epoch_and_liveness().1 {
            return Err(mapping::input_refusal(ApiErrorCode::RuntimeOffline, "offline", "", "herdr is not reachable"));
        }
        let snap = self.api.session_snapshot().await.map_err(|e| mapping::map_transport_error(&e))?;
        snap.panes.into_iter().find(|p| p.terminal_id == terminal).ok_or_else(|| {
            mapping::map_input_error(&herdr_client::ApiError::Herdr {
                code: "pane_not_found".into(),
                message: format!("no pane shows terminal {terminal}"),
            })
        })
    }

    /// Types `input` with Herdr's pane input (`pane.send_input`), whatever
    /// the pane runs: a prompt is its text (Herdr brackets it when the
    /// program turned bracketed paste on), the same 300 ms as Herdr's
    /// `agent.prompt`, then the submit key; a key is pressed; a paste is
    /// the text alone (`agent.prompt` always presses Enter); literal text
    /// is Herdr's `pane.send_text`, its bytes as they are, unbracketed.
    async fn pane_input(&self, pane_id: &str, input: &AgentInput) -> Result<(), ApiError> {
        let send = |params: serde_json::Value| async move { self.cmd_api.call_raw("pane.send_input", params).await.map(|_| ()) };
        match input {
            AgentInput::Prompt { text, submit_key } => {
                send(serde_json::json!({"pane_id": pane_id, "text": text})).await.map_err(|e| mapping::map_input_error(&e))?;
                tokio::time::sleep(yahui_agents::input::SUBMIT_GAP).await;
                // The text is written: a lost Enter has an unknown outcome.
                send(serde_json::json!({"pane_id": pane_id, "keys": [submit_key]})).await.map_err(|e| mapping::unknown_after_write(&e))
            }
            AgentInput::Key { key } => send(serde_json::json!({"pane_id": pane_id, "keys": [key]})).await.map_err(|e| mapping::map_input_error(&e)),
            AgentInput::Paste { text } => send(serde_json::json!({"pane_id": pane_id, "text": text})).await.map_err(|e| mapping::map_input_error(&e)),
            AgentInput::Text { text } => self
                .cmd_api
                .call_raw("pane.send_text", serde_json::json!({"pane_id": pane_id, "text": text}))
                .await
                .map(|_| ())
                .map_err(|e| mapping::map_input_error(&e)),
        }
    }

    // -----------------------------------------------------------------
    // Agent launch

    /// Starts an agent in the shell of `terminal`'s pane with Herdr's
    /// `agent.start {name, kind, pane_id, args}`: Herdr checks that the
    /// pane's foreground is an idle shell, types its executable for `kind`
    /// with the arguments (quoted for that shell) and Enter, and answers at
    /// once; it tracks the agent's startup itself. The name is the agent
    /// kind, or `kind-2`, `kind-3`… when that is taken. A pane whose shell
    /// is not idle yet (`agent_pane_busy`: a new terminal before its first
    /// prompt) is asked again every [`LAUNCH_RETRY`] until `deadline`, then
    /// refused `terminal_busy`; Herdr refuses before it types, so nothing
    /// is sent twice. See [`mapping::map_launch_error`] for what an error
    /// means.
    pub async fn launch_agent(&self, epoch: &str, terminal: &str, line: &LaunchLine, deadline: Instant) -> Result<(), ApiError> {
        use herdr_client::ApiError as H;
        let Some(kind) = mapping::herdr_kind(&line.agent) else {
            return Err(mapping::map_launch_error(&H::Herdr {
                code: "unsupported_agent_kind".into(),
                message: format!("herdr cannot start {}", line.agent),
            }));
        };
        self.check_instance(epoch).await?;
        let mut taken_since: Vec<String> = Vec::new();
        loop {
            // A read: nothing is typed when it fails.
            let snap = self
                .cmd_api
                .session_snapshot()
                .await
                .map_err(|e| offline(format!("herdr did not answer session.snapshot: {e}")))?;
            let Some(pane) = snap.panes.iter().find(|p| p.terminal_id == terminal) else {
                return Err(mapping::target_stale(format!("no pane shows terminal {terminal}")));
            };
            let mut taken: Vec<&str> = snap.agents.iter().filter_map(|a| a.name.as_deref()).collect();
            taken.extend(taken_since.iter().map(String::as_str));
            let name = mapping::agent_name(&line.agent, &taken);
            let params = serde_json::json!({"name": name, "kind": kind, "pane_id": pane.pane_id, "args": line.args});
            match self.cmd_api.call_raw("agent.start", params).await {
                Ok(_) => {
                    self.invalidate();
                    return Ok(());
                }
                Err(H::Herdr { code, .. }) if code == "agent_name_taken" && taken_since.len() < NAME_ATTEMPTS => {
                    taken_since.push(name);
                }
                Err(H::Herdr { code, .. }) if code == "agent_pane_busy" && Instant::now() + LAUNCH_RETRY < deadline => {
                    tokio::time::sleep(LAUNCH_RETRY).await;
                }
                Err(e) => return Err(mapping::map_launch_error(&e)),
            }
        }
    }

    /// The live screen of a terminal's pane with its styles (format `ansi`):
    /// one read, nothing scrolled. At the bottom it is `pane.read` source
    /// `visible`. When the user has scrolled the pane back (`PaneInfo.scroll`
    /// `offset_from_bottom > 0`), `visible` is the viewport the user looks
    /// at (Herdr 0.9.5 `read_ansi_viewport`), with the agent's input box
    /// out of it; the read is then source `recent` with as many lines as the
    /// viewport has rows: the bottom of the live screen, read in screen
    /// coordinates whatever the viewport shows (`read_ansi_screen`). Neither
    /// read moves the user's scroll position (Herdr scrolls a full-screen
    /// program only for `text` reads of `recent`, never for `ansi`).
    pub async fn terminal_screen(&self, terminal: &str) -> Result<yahui_source::backend::ScreenText, ApiError> {
        use herdr_client::wire::api::schema::{ReadFormat, ReadSource};
        if !self.epoch_and_liveness().1 {
            return Err(offline("herdr is not reachable"));
        }
        let snap = self.api.session_snapshot().await.map_err(|e| mapping::map_transport_error(&e))?;
        let Some(pane) = snap.panes.iter().find(|p| p.terminal_id == terminal) else {
            return Err(mapping::target_stale(format!("no pane shows terminal {terminal}")));
        };
        let (source, lines) = match &pane.scroll {
            Some(s) if s.offset_from_bottom > 0 && s.viewport_rows > 0 => {
                (ReadSource::Recent, Some(u32::try_from(s.viewport_rows).unwrap_or(u32::MAX)))
            }
            _ => (ReadSource::Visible, None),
        };
        let read = self
            .api
            .pane_read(&pane.pane_id, source, lines, ReadFormat::Ansi, false)
            .await
            .map_err(|e| mapping::map_transport_error(&e))?;
        Ok(yahui_source::backend::ScreenText { text: read.text, ansi: true })
    }

    // -----------------------------------------------------------------
    // Commands

    pub async fn execute(
        &self,
        epoch: &str,
        cmd: ManagementCommand,
    ) -> Result<ManagementResult, ApiError> {
        let _serial = self.cmd_lock.lock().await;
        self.check_instance(epoch).await?;
        let snap = self
            .cmd_api
            .session_snapshot()
            .await
            .map_err(|e| mapping::map_transport_error(&e))?;
        let r = crate::commands::run(&self.cmd_api, &snap, cmd).await;
        // Events will say the same; this also covers changes Herdr has no
        // event for.
        self.invalidate();
        r
    }

    /// Checks that the runtime is online at `epoch` and that the server
    /// answering now is the instance the epoch names.
    async fn check_instance(&self, epoch: &str) -> Result<(), ApiError> {
        let instance = {
            let st = self.st.lock().unwrap();
            if st.epoch != epoch {
                return Err(mapping::target_stale("the runtime epoch changed"));
            }
            if st.liveness != Liveness::Online {
                return Err(offline("herdr is not reachable"));
            }
            st.instance.clone()
        };
        match self.probe().await {
            Ok((i, _)) if Some(&i) == instance.as_ref() => Ok(()),
            Ok(_) => {
                self.kick.notify_one();
                Err(mapping::target_stale("the herdr server was restarted"))
            }
            Err(e) => Err(offline(format!("herdr is not reachable: {e}"))),
        }
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod screen_tests;

#[cfg(test)]
#[path = "launch_tests.rs"]
mod launch_tests;
