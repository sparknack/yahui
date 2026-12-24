//! The per-machine catalog engine (architecture §6.1–6.4, 02.05).
//!
//! One [`CatalogState`] per machine, built from the runtimes' native
//! snapshots with derived IDs. The engine owns the machine `revision`. On each
//! (coalesced) backend change it:
//!
//! 1. re-lists runtimes if asked, and re-reads the snapshot of each
//!    invalidated runtime that is online;
//! 2. validates each runtime's snapshot on its own; an invalid snapshot is
//!    not used: the runtime keeps its last good entities and is marked stale
//!    (and the problem is logged);
//! 3. diffs the candidate against the published state into complete-object
//!    upserts and deletes; only entities whose content changed get the new
//!    entity revision;
//! 4. applies the patch to a copy of the published state (full validation)
//!    and only then publishes it, atomically, to every watcher.
//!
//! Invalidations are coalesced: at most one refresh per
//! `min_refresh_interval`, each covering everything that arrived meanwhile.
//!
//! Watches: [`Engine::watch`] takes the snapshot and registers the watcher
//! under the same lock that publishing holds, so no patch falls between the
//! snapshot and the first event. Each watch has a bounded queue; when a patch
//! does not fit, the queue gets a final `watch.closed {reason:
//! "resync_required"}` and the watch ends: a patch is never dropped silently.

use crate::backend::{Backend, EventSink, Liveness, Pending, RuntimeInfo};
use crate::idmap::{map_snapshot, Mapped, Reverse};
use crate::ids::IdDeriver;
use serde::Serialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tracing::{debug, error, warn};
use yahui_protocol::catalog::{
    event_type, CatalogDelete, CatalogPatch, CatalogSnapshot, CatalogState, CatalogUpserts,
    EntityKind, Freshness, Pane, Runtime, Tab, Terminal, WatchClosed, Workspace,
};
use yahui_protocol::{MachineId, Revision, RuntimeId, WatchId};

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Lower bound between two refreshes (bursts are coalesced).
    pub min_refresh_interval: Duration,
    /// Bound of each watch's pending event bytes.
    pub watch_queue_bytes: usize,
    /// The machine's home directory, published as the snapshot's `home`
    /// (default: [`crate::config::user_home`]).
    pub home: Option<String>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            min_refresh_interval: Duration::from_millis(50),
            watch_queue_bytes: 4 * 1024 * 1024,
            home: crate::config::user_home(),
        }
    }
}

/// What command dispatch needs to know about one runtime.
#[derive(Debug, Clone)]
pub struct RuntimeView {
    pub runtime_id: RuntimeId,
    pub session: String,
    pub epoch: String,
    /// Online and its latest snapshot was valid.
    pub live: bool,
    pub capabilities: Vec<String>,
    pub reverse: Arc<Reverse>,
}

struct Slot {
    info: RuntimeInfo,
    /// The backend's name for this runtime ([`Backend::session_key`]): what
    /// calls and change hints use. Not an id input.
    key: String,
    /// The latest snapshot attempt succeeded and validated.
    valid: bool,
    /// The last good entities (public IDs).
    mapped: Option<Mapped>,
    reverse: Arc<Reverse>,
}

impl Slot {
    fn live(&self) -> bool {
        self.info.liveness == Liveness::Online && self.valid && self.mapped.is_some()
    }
}

struct Inner {
    state: CatalogState,
    rev: u64,
    slots: BTreeMap<RuntimeId, Slot>,
    watchers: Vec<Arc<WatchQueue>>,
    /// The backend has listed its runtimes at least once: a runtime
    /// without a slot is one it no longer lists.
    listed: bool,
}

/// The catalog engine of one machine.
pub struct Engine {
    machine_id: MachineId,
    cache_epoch: String,
    deriver: Arc<IdDeriver>,
    backend: Arc<dyn Backend>,
    sink: EventSink,
    cfg: EngineConfig,
    inner: Mutex<Inner>,
    /// One refresh at a time: snapshots are read and published in order,
    /// so an older read never replaces a newer one.
    refreshing: tokio::sync::Mutex<()>,
    /// Fills in what the source adds to each terminal (the chat binding).
    decorator: Mutex<Option<Arc<dyn TerminalDecorator>>>,
    /// The agents installed on the machine (the source's probe): each
    /// runtime that can start agents lists them (`Runtime.launchers`).
    launchers: Mutex<Vec<yahui_protocol::catalog::Launcher>>,
    /// Repositories and their remotes (`Workspace.worktree`, `remote_url`),
    /// read off the async threads and outside the lock.
    repos: crate::remotes::Repos,
    /// The user's mutes ([`crate::mutes`]): set on the published tabs and
    /// terminals, and pruned when publishing.
    mutes: Mutex<Option<Arc<crate::mutes::MuteStore>>>,
    /// The seen marks ([`crate::seen`]): a marked terminal's `done` is
    /// published `idle`; pruned when publishing.
    seen: Mutex<Option<Arc<crate::seen::SeenStore>>>,
    /// When each workspace was last shown ([`crate::shown`]): published as
    /// `Workspace.shown_at`; pruned when publishing.
    shown: Mutex<Option<Arc<crate::shown::ShownStore>>>,
    /// Each workspace's hue ([`crate::hues`]): published as `Workspace.hue`;
    /// chosen for a new workspace and pruned when publishing.
    hues: Mutex<Option<Arc<crate::hues::HuesStore>>>,
}

/// A runtime's capabilities with the commands the source runs itself, for
/// every backend: the mutes, `terminal.seen` and `workspace.shown`.
pub fn source_capabilities(capabilities: &[String]) -> Vec<String> {
    crate::shown::with_shown_capability(crate::seen::with_seen_capability(crate::mutes::with_mute_capabilities(capabilities)))
}

/// What pruning the shown times and the hues needs
/// ([`crate::shown::Shown::prune`]): every runtime, with the workspace IDs
/// of each live one; `None` before the backend listed its runtimes once.
fn workspace_listing(inner: &Inner) -> Option<HashMap<&str, crate::shown::Listed<'_>>> {
    inner.listed.then(|| {
        inner
            .slots
            .iter()
            .map(|(id, slot)| {
                let live = slot.mapped.as_ref().filter(|_| slot.live()).map(|m| m.workspaces.iter().map(|w| w.id.as_str()).collect());
                (id.as_str(), live)
            })
            .collect()
    })
}

/// What pruning the seen marks needs ([`crate::seen::Seen::prune`]): every
/// runtime with its epoch, and of each live one its terminals as about to
/// be published (`candidates`) and whether each is `done`; `None` before
/// the backend listed its runtimes once.
fn seen_listing<'a>(inner: &'a Inner, candidates: &'a [Terminal]) -> Option<HashMap<&'a str, crate::seen::Listed<'a>>> {
    inner.listed.then(|| {
        let mut live: HashMap<&str, HashMap<&str, bool>> = inner
            .slots
            .iter()
            .filter(|(_, slot)| slot.live())
            .map(|(id, _)| (id.as_str(), HashMap::new()))
            .collect();
        for t in candidates {
            if let Some(ts) = live.get_mut(t.runtime_id.as_str()) {
                ts.insert(t.id.as_str(), crate::seen::is_done(t));
            }
        }
        inner
            .slots
            .iter()
            .map(|(id, slot)| {
                (id.as_str(), crate::seen::Listed { epoch: &slot.info.epoch, live: live.remove(id.as_str()) })
            })
            .collect()
    })
}

/// Adds the source's own facts to a terminal before publishing (the chat
/// binding the agent service resolved). Called under the engine lock: it
/// must not call back into the engine.
pub trait TerminalDecorator: Send + Sync {
    fn decorate(&self, terminal: &mut Terminal);
}

trait Entity: Clone + PartialEq {
    fn id(&self) -> &str;
    fn revision_mut(&mut self) -> &mut Revision;
    fn revision(&self) -> &Revision;
    fn kind() -> EntityKind;
}

macro_rules! entity {
    ($t:ty, $k:ident) => {
        impl Entity for $t {
            fn id(&self) -> &str {
                self.id.as_str()
            }
            fn revision_mut(&mut self) -> &mut Revision {
                &mut self.revision
            }
            fn revision(&self) -> &Revision {
                &self.revision
            }
            fn kind() -> EntityKind {
                EntityKind::$k
            }
        }
    };
}
entity!(Runtime, Runtime);
entity!(Workspace, Workspace);
entity!(Tab, Tab);
entity!(Pane, Pane);
entity!(Terminal, Terminal);

/// Diffs one collection: unchanged entities keep their revision; changed or
/// new ones get `next`; missing ones become deletes.
fn diff<'a, E: Entity + 'a>(
    old: impl Iterator<Item = &'a E>,
    new: Vec<E>,
    next: &Revision,
    ups: &mut Vec<E>,
    dels: &mut Vec<CatalogDelete>,
) {
    let old: HashMap<&str, &E> = old.map(|e| (e.id(), e)).collect();
    let mut seen = BTreeSet::new();
    for mut e in new {
        seen.insert(e.id().to_owned());
        match old.get(e.id()) {
            Some(prev) => {
                *e.revision_mut() = prev.revision().clone();
                if &e != *prev {
                    *e.revision_mut() = next.clone();
                    ups.push(e);
                }
            }
            None => {
                *e.revision_mut() = next.clone();
                ups.push(e);
            }
        }
    }
    let mut gone: Vec<&str> = old
        .keys()
        .filter(|k| !seen.contains(**k))
        .copied()
        .collect();
    gone.sort_unstable();
    dels.extend(gone.into_iter().map(|id| CatalogDelete {
        entity: E::kind(),
        id: id.to_owned(),
    }));
}

/// What pruning the mutes needs of the slots ([`crate::mutes::Mutes::prune`]):
/// every runtime with its epoch, and the tab and terminal IDs of each live
/// one; `None` before the backend listed its runtimes once.
fn mute_listing(inner: &Inner) -> Option<HashMap<&str, crate::mutes::Listed<'_>>> {
    inner.listed.then(|| {
        inner
            .slots
            .iter()
            .map(|(id, slot)| {
                let live = slot.mapped.as_ref().filter(|_| slot.live()).map(|m| {
                    (
                        m.tabs.iter().map(|t| t.id.as_str()).collect(),
                        m.terminals.iter().map(|t| t.id.as_str()).collect(),
                    )
                });
                (
                    id.as_str(),
                    crate::mutes::Listed {
                        epoch: &slot.info.epoch,
                        live,
                    },
                )
            })
            .collect()
    })
}

impl Engine {
    pub fn new(
        deriver: Arc<IdDeriver>,
        backend: Arc<dyn Backend>,
        cache_epoch: String,
        cfg: EngineConfig,
    ) -> Arc<Engine> {
        let machine_id = deriver.machine_id().clone();
        let sink = EventSink::new();
        backend.start(sink.clone());
        let state = CatalogState::from_snapshot(CatalogSnapshot {
            machine_id: machine_id.clone(),
            revision: Revision::from(0),
            home: cfg.home.clone(),
            runtimes: vec![],
            workspaces: vec![],
            tabs: vec![],
            panes: vec![],
            terminals: vec![],
        })
        .expect("empty catalog is valid");
        Arc::new(Engine {
            machine_id,
            cache_epoch,
            deriver,
            backend,
            sink,
            cfg,
            refreshing: tokio::sync::Mutex::new(()),
            decorator: Mutex::new(None),
            launchers: Mutex::new(Vec::new()),
            repos: Default::default(),
            mutes: Mutex::new(None),
            seen: Mutex::new(None),
            shown: Mutex::new(None),
            hues: Mutex::new(None),
            inner: Mutex::new(Inner {
                state,
                rev: 0,
                slots: BTreeMap::new(),
                watchers: Vec::new(),
                listed: false,
            }),
        })
    }

    pub fn machine_id(&self) -> &MachineId {
        &self.machine_id
    }
    pub fn cache_epoch(&self) -> &str {
        &self.cache_epoch
    }
    pub fn deriver(&self) -> &Arc<IdDeriver> {
        &self.deriver
    }
    pub fn backend(&self) -> &Arc<dyn Backend> {
        &self.backend
    }
    pub fn config(&self) -> &EngineConfig {
        &self.cfg
    }

    /// Installs the terminal decorator (once, at startup).
    pub fn set_decorator(&self, d: Arc<dyn TerminalDecorator>) {
        *self.decorator.lock().unwrap() = Some(d);
    }

    /// The agents installed on the machine (the probe found them); every
    /// runtime with the `agent.launch` capability lists them. Publishes
    /// when they changed; `true` then.
    pub fn set_launchers(&self, launchers: Vec<yahui_protocol::catalog::Launcher>) -> bool {
        {
            let mut l = self.launchers.lock().unwrap();
            if *l == launchers {
                return false;
            }
            *l = launchers;
        }
        self.publish();
        true
    }

    /// The agents installed on the machine, as last probed.
    pub fn launchers(&self) -> Vec<yahui_protocol::catalog::Launcher> {
        self.launchers.lock().unwrap().clone()
    }

    /// Installs the mutes store (once, at startup) and publishes with it.
    pub fn set_mutes(&self, m: Arc<crate::mutes::MuteStore>) {
        *self.mutes.lock().unwrap() = Some(m);
        self.publish();
    }

    /// Installs the seen marks store (once, at startup) and publishes with
    /// it.
    pub fn set_seen(&self, s: Arc<crate::seen::SeenStore>) {
        *self.seen.lock().unwrap() = Some(s);
        self.publish();
    }

    /// Installs the shown times store (once, at startup) and publishes with
    /// it.
    pub fn set_shown(&self, s: Arc<crate::shown::ShownStore>) {
        *self.shown.lock().unwrap() = Some(s);
        self.publish();
    }

    /// Installs the workspace hues store (once, at startup) and publishes
    /// with it.
    pub fn set_hues(&self, h: Arc<crate::hues::HuesStore>) {
        *self.hues.lock().unwrap() = Some(h);
        self.publish();
    }

    /// Publishes again from the last snapshots (the decoration, a mute or
    /// a seen mark changed).
    pub fn republish(&self) {
        self.publish();
    }

    /// One published terminal.
    pub fn terminal(&self, id: &str) -> Option<Terminal> {
        self.inner.lock().unwrap().state.terminal(id).cloned()
    }

    /// The published terminals that have an agent (or a binding).
    /// Every live terminal (the binder probes those the backend names no
    /// agent for too: Yahui's own evidence can identify one).
    pub fn live_terminals(&self) -> Vec<Terminal> {
        let inner = self.inner.lock().unwrap();
        inner
            .state
            .terminals()
            .filter(|t| t.agent.is_some() || t.lifecycle == yahui_protocol::catalog::Lifecycle::Live)
            .cloned()
            .collect()
    }

    /// Whether the catalog holds what the backend has: it listed its
    /// runtimes, and each online one was read at least once.
    pub fn read_once(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.listed
            && inner
                .slots
                .values()
                .all(|s| s.info.liveness != Liveness::Online || s.mapped.is_some())
    }

    pub fn agent_terminals(&self) -> Vec<Terminal> {
        let inner = self.inner.lock().unwrap();
        inner
            .state
            .terminals()
            .filter(|t| t.agent.is_some())
            .cloned()
            .collect()
    }

    /// The current published snapshot.
    pub fn snapshot(&self) -> CatalogSnapshot {
        self.inner.lock().unwrap().state.to_snapshot()
    }

    /// Atomic snapshot + registration of a new watcher. Events wait until the
    /// connection activates the queue (after writing the watch response).
    pub fn watch(
        &self,
        watch_id: WatchId,
        conn: Arc<Notify>,
    ) -> (CatalogSnapshot, Arc<WatchQueue>) {
        let mut inner = self.inner.lock().unwrap();
        inner.watchers.retain(|w| !w.is_closed());
        let q = Arc::new(WatchQueue::new(
            watch_id,
            self.cache_epoch.clone(),
            self.cfg.watch_queue_bytes,
            conn,
        ));
        inner.watchers.push(q.clone());
        (inner.state.to_snapshot(), q)
    }

    /// Runtime facts for command dispatch, by public runtime ID.
    pub fn runtime_view(&self, runtime_id: &str) -> Option<RuntimeView> {
        let inner = self.inner.lock().unwrap();
        let (id, slot) = inner
            .slots
            .iter()
            .find(|(id, _)| id.as_str() == runtime_id)?;
        Some(Self::view_of(id, slot))
    }

    /// The runtime whose current catalog holds the public ID `public` of
    /// `kind`, and its native ID. Public IDs are derived per runtime, so at
    /// most one runtime matches.
    pub fn locate(&self, kind: crate::ids::IdKind, public: &str) -> Option<(RuntimeView, String)> {
        let inner = self.inner.lock().unwrap();
        inner.slots.iter().find_map(|(id, slot)| {
            let native = slot.reverse.native(kind, public)?.to_owned();
            Some((Self::view_of(id, slot), native))
        })
    }

    fn view_of(id: &RuntimeId, slot: &Slot) -> RuntimeView {
        RuntimeView {
            runtime_id: id.clone(),
            session: slot.key.clone(),
            epoch: slot.info.epoch.clone(),
            live: slot.live(),
            capabilities: source_capabilities(&slot.info.capabilities),
            reverse: slot.reverse.clone(),
        }
    }

    /// Runs the coalescing refresh loop forever.
    pub async fn run(self: Arc<Self>) {
        let interval = self.cfg.min_refresh_interval;
        let mut last: Option<Instant> = None;
        loop {
            self.sink.wait().await;
            if let Some(last) = last {
                let since = last.elapsed();
                if since < interval {
                    tokio::time::sleep(interval - since).await;
                }
            }
            let pending = self.sink.take();
            if pending.is_empty() {
                continue;
            }
            self.refresh(pending).await;
            last = Some(Instant::now());
        }
    }

    /// Lists runtimes and reads every snapshot (used at startup).
    pub async fn refresh_all(&self) {
        self.refresh(Pending {
            runtimes: true,
            sessions: BTreeMap::new(),
        })
        .await;
    }

    /// Re-reads the runtime of session key `session` now (after a refresh
    /// already running), so that what its backend has done is in the
    /// catalog when this returns.
    pub async fn reread(&self, session: &str) {
        self.refresh(Pending {
            runtimes: false,
            sessions: BTreeMap::from([(session.to_owned(), None)]),
        })
        .await;
    }

    /// One refresh: re-list runtimes if asked, re-read invalidated runtimes,
    /// publish one patch if anything changed.
    pub async fn refresh(&self, mut pending: Pending) {
        let _one = self.refreshing.lock().await;
        if pending.runtimes {
            match self.backend.runtimes().await {
                Ok(infos) => {
                    let mut inner = self.inner.lock().unwrap();
                    let mut seen = BTreeSet::new();
                    for info in infos {
                        let id = self
                            .deriver
                            .runtime_id(info.backend.as_str(), &info.session_name);
                        seen.insert(id.clone());
                        let key = self.backend.session_key(&info);
                        let wants_snapshot = match inner.slots.get_mut(&id) {
                            Some(slot) => {
                                let again = info.liveness == Liveness::Online
                                    && (slot.info.liveness != Liveness::Online
                                        || slot.info.epoch != info.epoch);
                                slot.info = info.clone();
                                slot.key = key.clone();
                                again
                            }
                            None => {
                                inner.slots.insert(
                                    id,
                                    Slot {
                                        info: info.clone(),
                                        key: key.clone(),
                                        valid: false,
                                        mapped: None,
                                        reverse: Arc::new(Reverse::default()),
                                    },
                                );
                                true
                            }
                        };
                        if wants_snapshot {
                            pending.sessions.entry(key).or_insert(None);
                        }
                    }
                    inner.slots.retain(|id, _| seen.contains(id));
                    inner.listed = true;
                }
                Err(e) => {
                    warn!(error = %e, "backend did not list its runtimes; marking them stale");
                    let mut inner = self.inner.lock().unwrap();
                    for slot in inner.slots.values_mut() {
                        slot.info.liveness = Liveness::Stale;
                    }
                }
            }
        }

        // Which runtimes to re-read (online ones only).
        let targets: Vec<(RuntimeId, Runtime, String, Option<_>)> = {
            let inner = self.inner.lock().unwrap();
            pending
                .sessions
                .into_iter()
                .filter_map(|(session, hint)| {
                    let (id, slot) = inner.slots.iter().find(|(_, s)| s.key == session)?;
                    (slot.info.liveness == Liveness::Online).then(|| {
                        (
                            id.clone(),
                            self.runtime_entity(id, &slot.info),
                            session,
                            hint,
                        )
                    })
                })
                .collect()
        };
        for (id, rt, session, hint) in targets {
            let snap = match hint {
                Some(s) => Ok(s),
                None => self.backend.snapshot(&session).await,
            };
            let mut outcome = snap.map_err(|e| e.to_string()).and_then(|native| {
                let (mapped, reverse) = map_snapshot(&self.deriver, &id, native);
                self.validate_runtime(&rt, &mapped)
                    .map(|()| (mapped, reverse))
                    .map_err(|e| format!("invalid snapshot: {e}"))
            });
            if let Ok((mapped, _)) = &mut outcome {
                self.repos.annotate(&session, &self.sink, mapped).await;
            }
            let mut guard = self.inner.lock().unwrap();
            let inner = &mut *guard;
            let Some(slot) = inner.slots.get_mut(&id) else {
                continue;
            };
            match outcome {
                Ok((mapped, reverse)) => {
                    slot.mapped = Some(mapped);
                    slot.reverse = Arc::new(reverse);
                    slot.valid = true;
                }
                Err(e) => {
                    warn!(runtime = %id, session = %session, error = %e,
                        "not publishing this runtime's snapshot; keeping its last good state and marking it stale");
                    slot.valid = false;
                }
            }
        }
        self.publish();
    }

    fn runtime_entity(&self, id: &RuntimeId, info: &RuntimeInfo) -> Runtime {
        Runtime {
            id: id.clone(),
            machine_id: self.machine_id.clone(),
            backend: info.backend.clone(),
            session_name: info.session_name.clone(),
            epoch: info.epoch.clone(),
            revision: Revision::from(0),
            freshness: Freshness::Live,
            observed_at: String::new(),
            // The source runs the mute commands and `terminal.seen` itself,
            // for every backend.
            capabilities: source_capabilities(&info.capabilities),
            launchers: if info.capabilities.iter().any(|c| c == crate::backend::LAUNCH_CAPABILITIES[0]) {
                self.launchers.lock().unwrap().clone()
            } else {
                Vec::new()
            },
            ratio_range: info.ratio_range.clone(),
            backend_version: info.backend_version.clone(),
            extra: Default::default(),
        }
    }

    fn validate_runtime(&self, rt: &Runtime, m: &Mapped) -> Result<(), String> {
        CatalogState::from_snapshot(CatalogSnapshot {
            machine_id: self.machine_id.clone(),
            revision: Revision::from(0),
            home: None,
            runtimes: vec![rt.clone()],
            workspaces: m.workspaces.clone(),
            tabs: m.tabs.clone(),
            panes: m.panes.clone(),
            terminals: m.terminals.clone(),
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    /// Diffs the slots against the published state and publishes one patch.
    fn publish(&self) {
        let mut guard = self.inner.lock().unwrap();
        let inner = &mut *guard;
        let next = Revision::from(inner.rev + 1);
        let now = crate::time::now_rfc3339();

        // The mutes, pruned against what the slots hold now (in memory; the
        // store writes its file from its own task).
        let mutes = match self.mutes.lock().unwrap().as_ref() {
            Some(m) => m.prune(|| mute_listing(inner)),
            None => crate::mutes::Mutes::default(),
        };
        let mut cand = CatalogUpserts::default();
        for (id, slot) in &inner.slots {
            let mut rt = self.runtime_entity(id, &slot.info);
            rt.freshness = if slot.live() {
                Freshness::Live
            } else {
                Freshness::Stale
            };
            // observed_at moves only when the runtime's own fields change, so
            // an unchanged runtime is not re-sent on every refresh.
            rt.observed_at = match inner.state.runtime(id.as_str()) {
                Some(prev) => {
                    let mut same = rt.clone();
                    same.observed_at = prev.observed_at.clone();
                    same.revision = prev.revision.clone();
                    if &same == prev {
                        prev.observed_at.clone()
                    } else {
                        now.clone()
                    }
                }
                None => now.clone(),
            };
            cand.runtimes.push(rt);
            if let Some(m) = &slot.mapped {
                cand.workspaces.extend(m.workspaces.iter().cloned());
                cand.tabs.extend(m.tabs.iter().cloned().map(|mut t| {
                    t.muted = mutes.tab(id.as_str(), t.id.as_str());
                    t
                }));
                cand.panes.extend(m.panes.iter().cloned());
                cand.terminals.extend(m.terminals.iter().cloned().map(|mut t| {
                    t.muted = mutes.terminal(id.as_str(), t.id.as_str(), &slot.info.epoch);
                    t
                }));
            }
        }
        // The times the workspaces were last shown, pruned against what the
        // slots hold now.
        if let Some(store) = self.shown.lock().unwrap().as_ref() {
            let shown = store.prune_with(|s| s.prune(workspace_listing(inner).as_ref()));
            for w in &mut cand.workspaces {
                w.shown_at = shown.at(w.runtime_id.as_str(), w.id.as_str()).map(crate::shown::Record::rfc3339);
            }
        }
        // Each workspace's hue: the gone ones' dropped, a new one's chosen.
        if let Some(store) = self.hues.lock().unwrap().as_ref() {
            let listing = workspace_listing(inner);
            let hues = store.update_with(|h| {
                let pruned = h.prune(listing.as_ref());
                let chosen = h.assign(cand.workspaces.iter().map(|w| (w.runtime_id.as_str(), w.id.as_str(), w.order)));
                pruned | chosen
            });
            for w in &mut cand.workspaces {
                w.hue = hues.hue(w.runtime_id.as_str(), w.id.as_str());
            }
        }
        if let Some(d) = self.decorator.lock().unwrap().as_ref() {
            for t in &mut cand.terminals {
                d.decorate(t);
            }
        }
        // The seen marks, pruned against the statuses as decorated (every
        // terminal, with or without an agent), then a marked `done` is
        // published `idle`.
        if let Some(store) = self.seen.lock().unwrap().as_ref() {
            let seen = store.prune_with(|s| s.prune(seen_listing(inner, &cand.terminals).as_ref()));
            if !seen.terminals.is_empty() {
                for t in &mut cand.terminals {
                    if let Some(slot) = inner.slots.get(&t.runtime_id) {
                        seen.decorate(t, &slot.info.epoch);
                    }
                }
            }
        }

        let st = &inner.state;
        let mut up = CatalogUpserts::default();
        let mut dels = Vec::new();
        diff(
            st.runtimes(),
            cand.runtimes,
            &next,
            &mut up.runtimes,
            &mut dels,
        );
        diff(
            st.workspaces(),
            cand.workspaces,
            &next,
            &mut up.workspaces,
            &mut dels,
        );
        diff(st.tabs(), cand.tabs, &next, &mut up.tabs, &mut dels);
        diff(st.panes(), cand.panes, &next, &mut up.panes, &mut dels);
        diff(
            st.terminals(),
            cand.terminals,
            &next,
            &mut up.terminals,
            &mut dels,
        );
        if up.is_empty() && dels.is_empty() {
            return;
        }
        let patch = CatalogPatch {
            machine_id: self.machine_id.clone(),
            base_revision: st.revision().clone(),
            revision: next,
            upserts: up,
            deletes: dels,
        };
        let mut candidate = inner.state.clone();
        if let Err(e) = candidate.apply_patch(&patch) {
            // Per-runtime validation should make this unreachable.
            error!(error = %e, "catalog patch failed validation; not publishing");
            return;
        }
        let text = serde_json::to_string(&patch).expect("patch serializes");
        let data: Arc<RawValue> =
            Arc::from(RawValue::from_string(text).expect("serde_json output is valid JSON"));
        inner.state = candidate;
        inner.rev += 1;
        debug!(
            revision = inner.rev,
            bytes = data.get().len(),
            "published catalog patch"
        );
        inner
            .watchers
            .retain(|w| w.push(event_type::CATALOG_PATCH, &data));
    }
}

// ---------------------------------------------------------------------------
// Watch queues

/// One queued `watch.event`.
#[derive(Debug, Clone)]
pub struct QueuedEvent {
    pub seq: u64,
    pub r#type: &'static str,
    pub data: Arc<RawValue>,
}

#[derive(Debug, Default)]
struct WqInner {
    next_seq: u64,
    events: VecDeque<QueuedEvent>,
    bytes: usize,
    /// No more events will be added.
    closed: bool,
    /// The watch response has been written; events may follow.
    active: bool,
}

/// The bounded per-watch event queue shared by the engine (producer) and the
/// connection writer (consumer).
#[derive(Debug)]
pub struct WatchQueue {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    limit: usize,
    conn: Arc<Notify>,
    inner: Mutex<WqInner>,
}

/// The `params` of a `watch.event` notification, with pre-serialized data.
#[derive(Serialize)]
struct WatchEventOut<'a> {
    watch_id: &'a WatchId,
    cache_epoch: &'a str,
    seq: String,
    r#type: &'a str,
    data: &'a RawValue,
}

impl WatchQueue {
    pub fn new(watch_id: WatchId, cache_epoch: String, limit: usize, conn: Arc<Notify>) -> Self {
        WatchQueue {
            watch_id,
            cache_epoch,
            limit,
            conn,
            inner: Mutex::new(WqInner {
                next_seq: 1,
                ..Default::default()
            }),
        }
    }

    /// Enqueues an event; returns false once the watch has ended. On overflow
    /// the event is replaced by a final `watch.closed {resync_required}`.
    pub fn push(&self, r#type: &'static str, data: &Arc<RawValue>) -> bool {
        let mut q = self.inner.lock().unwrap();
        if q.closed {
            return false;
        }
        let size = data.get().len();
        if q.bytes + size > self.limit {
            warn!(watch = %self.watch_id, "watch queue full; closing with resync_required");
            Self::close_with(&mut q, "resync_required");
            drop(q);
            self.conn.notify_one();
            return false;
        }
        let seq = q.next_seq;
        q.next_seq += 1;
        q.bytes += size;
        q.events.push_back(QueuedEvent {
            seq,
            r#type,
            data: data.clone(),
        });
        drop(q);
        self.conn.notify_one();
        true
    }

    fn close_with(q: &mut WqInner, reason: &str) {
        let text = serde_json::to_string(&WatchClosed {
            reason: reason.to_owned(),
        })
        .expect("serializes");
        let seq = q.next_seq;
        q.next_seq += 1;
        q.events.push_back(QueuedEvent {
            seq,
            r#type: event_type::WATCH_CLOSED,
            data: Arc::from(RawValue::from_string(text).expect("valid JSON")),
        });
        q.closed = true;
    }

    /// Ends the watch from the server side with a final `watch.closed`.
    pub fn close_with_reason(&self, reason: &str) {
        let mut q = self.inner.lock().unwrap();
        if !q.closed {
            Self::close_with(&mut q, reason);
        }
        drop(q);
        self.conn.notify_one();
    }

    /// Ends the watch silently (client `watch.close` or disconnect).
    pub fn cancel(&self) {
        let mut q = self.inner.lock().unwrap();
        q.closed = true;
        q.events.clear();
        q.bytes = 0;
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().unwrap().closed
    }

    /// Allows events to be delivered (after the watch response is written).
    pub fn activate(&self) {
        self.inner.lock().unwrap().active = true;
        self.conn.notify_one();
    }

    /// Takes the next deliverable event. Returns `(event, finished)` where
    /// `finished` means the queue is closed and now empty.
    pub fn pop(&self) -> (Option<QueuedEvent>, bool) {
        let mut q = self.inner.lock().unwrap();
        if !q.active {
            return (None, q.closed && q.events.is_empty());
        }
        let ev = q.events.pop_front();
        if let Some(e) = &ev {
            q.bytes = q.bytes.saturating_sub(e.data.get().len());
        }
        let finished = q.closed && q.events.is_empty();
        (ev, finished)
    }

    /// Encodes an event as a complete `watch.event` notification (JSON bytes).
    pub fn encode(&self, ev: &QueuedEvent) -> Vec<u8> {
        let n = yahui_protocol::jsonrpc::Notification::new(
            yahui_protocol::methods::WATCH_EVENT,
            WatchEventOut {
                watch_id: &self.watch_id,
                cache_epoch: &self.cache_epoch,
                seq: ev.seq.to_string(),
                r#type: ev.r#type,
                data: &ev.data,
            },
        );
        serde_json::to_vec(&n).expect("serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeBackend;
    use yahui_protocol::catalog::{WatchEvent, WatchEventData};
    use yahui_protocol::command::ManagementCommand;

    fn engine(limit: usize) -> (Arc<Engine>, Arc<FakeBackend>) {
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let d = Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t")));
        let e = Engine::new(
            d,
            fb.clone(),
            "c_test".into(),
            EngineConfig {
                min_refresh_interval: Duration::ZERO,
                watch_queue_bytes: limit,
                home: Some("/home/t".into()),
            },
        );
        (e, fb)
    }

    fn events(q: &WatchQueue) -> Vec<WatchEventData> {
        let mut out = Vec::new();
        while let (Some(ev), _) = q.pop() {
            let v: serde_json::Value = serde_json::from_slice(&q.encode(&ev)).unwrap();
            let we: WatchEvent = serde_json::from_value(v["params"].clone()).unwrap();
            assert_eq!(we.seq.to_u64(), Some(ev.seq));
            out.push(we.typed().unwrap());
        }
        out
    }

    #[tokio::test]
    async fn patches_follow_snapshot_and_only_changed_entities_bump() {
        let (e, fb) = engine(1 << 20);
        e.refresh_all().await;
        let (snap, q) = e.watch("w1".into(), Arc::new(Notify::new()));
        assert_eq!(snap.revision.as_str(), "1");
        assert_eq!(snap.runtimes.len(), 2);
        assert_eq!(snap.home.as_deref(), Some("/home/t"), "the configured home");
        q.activate();
        let mut local = CatalogState::from_snapshot(snap).unwrap();
        // No change → no patch.
        e.refresh_all().await;
        assert!(events(&q).is_empty());

        let cmd = ManagementCommand::parse(
            "tab.rename",
            &serde_json::json!({"tab_id": "tab-1", "label": "renamed"}),
        )
        .unwrap()
        .unwrap();
        fb.external("main", &cmd).unwrap();
        e.refresh(e.sink.take()).await;
        let evs = events(&q);
        assert_eq!(evs.len(), 1);
        let WatchEventData::CatalogPatch(p) = &evs[0] else {
            panic!()
        };
        assert_eq!(p.base_revision.as_str(), "1");
        assert_eq!(p.revision.as_str(), "2");
        assert_eq!(p.upserts.tabs.len(), 1, "only the renamed tab");
        assert!(p.upserts.runtimes.is_empty() && p.deletes.is_empty());
        assert_eq!(p.upserts.tabs[0].revision.as_str(), "2");
        local.apply_patch(p).unwrap();
        assert_eq!(local.to_snapshot(), e.snapshot());
        // Unchanged entities keep revision 1.
        assert!(local.workspaces().all(|w| w.revision.as_str() == "1"));
    }

    /// `Workspace.root` is the backend's, as it changes; the source does not
    /// keep the first one it saw: a `cd` in the first terminal moves it out
    /// of the home directory and back.
    #[tokio::test]
    async fn workspace_root_is_the_backends_and_follows_a_cd() {
        let (e, fb) = engine(1 << 20);
        e.refresh_all().await;
        let cd = |dir: &str| {
            fb.control(
                "fake.set_terminal",
                &serde_json::json!({"session": "main", "terminal_id": "term-4", "cwd": dir}),
            )
            .unwrap()
            .unwrap();
        };
        let root = |e: &Engine| {
            let s = e.snapshot();
            s.workspaces
                .iter()
                .find(|w| w.label == "Beta")
                .unwrap()
                .root
                .clone()
        };
        cd("/home/t");
        e.refresh(e.sink.take()).await;
        assert_eq!(root(&e).as_deref(), Some("/home/t"));
        cd("/home/t/src/app");
        e.refresh(e.sink.take()).await;
        assert_eq!(root(&e).as_deref(), Some("/home/t/src/app"));
        cd("/home/t");
        e.refresh(e.sink.take()).await;
        assert_eq!(root(&e).as_deref(), Some("/home/t"));
    }

    /// A read in a workspace's directory that does not return (macOS holds
    /// `open` in a folder it protects until the user answers its prompt;
    /// here `.git/HEAD` is a FIFO nobody writes) does not hold up the
    /// catalog: the refresh, and so the source's start, ends within its
    /// bound without that workspace's repository, and once the read lands
    /// the runtime is invalidated and the next refresh publishes it.
    #[test]
    fn a_directory_read_that_never_returns_does_not_hold_up_the_catalog() {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let held = std::fs::canonicalize(dir.path()).unwrap().join("held");
        std::fs::create_dir_all(held.join(".git")).unwrap();
        let head = held.join(".git/HEAD");
        let c = std::ffi::CString::new(head.to_str().unwrap()).unwrap();
        // SAFETY: a valid C string.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (e, fb) = engine(1 << 20);
        let cmd = ManagementCommand::parse(
            "workspace.create",
            &serde_json::json!({"folder": held.to_str().unwrap()}),
        )
        .unwrap()
        .unwrap();
        fb.external("main", &cmd).unwrap();
        let held_ws = |e: &Engine| {
            e.snapshot()
                .workspaces
                .into_iter()
                .find(|w| w.root.as_deref() == held.to_str())
        };

        let (tx, rx) = std::sync::mpsc::channel();
        let e2 = e.clone();
        rt.spawn(async move {
            e2.refresh_all().await;
            let _ = tx.send(());
        });
        let done = rx.recv_timeout(Duration::from_secs(5));
        if done.is_err() {
            // Let the held read go, so the test ends.
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&head);
        }
        assert!(done.is_ok(), "the refresh waited for a directory read that does not return");
        let ws = held_ws(&e).expect("the workspace is published");
        assert_eq!(ws.worktree, None, "its repository is not known yet");
        let _ = e.sink.take();

        // The read lands: a writer on the FIFO (the reader is in `open`), and
        // a plain HEAD from now on.
        let mut w = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&head)
            .expect("the read is waiting in open");
        w.write_all(b"ref: refs/heads/main\n").unwrap();
        drop(w);
        std::fs::write(held.join(".git/HEAD.new"), "ref: refs/heads/main\n").unwrap();
        std::fs::rename(held.join(".git/HEAD.new"), &head).unwrap();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), e.sink.wait())
                .await
                .expect("the late read invalidates the runtime");
            e.refresh(e.sink.take()).await;
        });
        let ws = held_ws(&e).unwrap();
        let wt = ws.worktree.expect("published once the read landed");
        assert_eq!(wt.checkout_path, held.to_str().unwrap());
        assert_eq!(ws.branch.as_deref(), Some("main"));
    }

    #[tokio::test]
    async fn overflow_closes_watch_with_resync() {
        let (e, fb) = engine(600);
        e.refresh_all().await;
        let (_, q) = e.watch("w1".into(), Arc::new(Notify::new()));
        for i in 0..20 {
            let cmd = ManagementCommand::parse(
                "tab.rename",
                &serde_json::json!({"tab_id": "tab-1", "label": format!("l{i}")}),
            )
            .unwrap()
            .unwrap();
            fb.external("main", &cmd).unwrap();
            e.refresh(e.sink.take()).await;
        }
        q.activate();
        let evs = events(&q);
        assert!(evs.len() >= 2 && evs.len() < 20, "{}", evs.len());
        assert!(
            matches!(evs.last(), Some(WatchEventData::WatchClosed(c)) if c.reason == "resync_required")
        );
        assert!(evs[..evs.len() - 1]
            .iter()
            .all(|e| matches!(e, WatchEventData::CatalogPatch(_))));
        assert!(q.is_closed());
    }

    /// The fake's runtimes with `version` as their backend's version; with
    /// `fail`, the listing fails.
    struct Versioned {
        inner: Arc<FakeBackend>,
        version: Mutex<Option<String>>,
        fail: std::sync::atomic::AtomicBool,
    }

    impl Backend for Versioned {
        fn start(&self, sink: EventSink) {
            self.inner.start(sink)
        }
        fn runtimes(
            &self,
        ) -> crate::backend::BoxFuture<'_, Result<Vec<RuntimeInfo>, crate::backend::BackendError>>
        {
            Box::pin(async move {
                if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(crate::backend::BackendError("down".into()));
                }
                let version = self.version.lock().unwrap().clone();
                let mut rts = self.inner.runtimes().await?;
                for r in &mut rts {
                    r.backend_version = version.clone();
                }
                Ok(rts)
            })
        }
        fn snapshot<'a>(
            &'a self,
            s: &'a str,
        ) -> crate::backend::BoxFuture<
            'a,
            Result<crate::backend::NativeSnapshot, crate::backend::BackendError>,
        > {
            self.inner.snapshot(s)
        }
        fn execute<'a>(
            &'a self,
            s: &'a str,
            e: &'a str,
            c: ManagementCommand,
        ) -> crate::backend::BoxFuture<
            'a,
            Result<yahui_protocol::command::ManagementResult, yahui_protocol::ApiError>,
        > {
            self.inner.execute(s, e, c)
        }
        fn worktree_list<'a>(
            &'a self,
            s: &'a str,
            w: &'a str,
        ) -> crate::backend::BoxFuture<
            'a,
            Result<Vec<yahui_protocol::command::WorktreeEntry>, yahui_protocol::ApiError>,
        > {
            self.inner.worktree_list(s, w)
        }
    }

    /// The version a backend reports of itself is published on its
    /// runtimes. A new version is a patch of the runtimes alone, and a
    /// runtime that turns stale keeps the last version.
    #[tokio::test]
    async fn the_backends_version_is_published_on_its_runtimes() {
        let b = Arc::new(Versioned {
            inner: Arc::new(FakeBackend::open(None).unwrap()),
            version: Mutex::new(Some("0.9.5".into())),
            fail: Default::default(),
        });
        let e = Engine::new(
            Arc::new(IdDeriver::new(&[3; 32], MachineId::from("m_t"))),
            b.clone(),
            "c_test".into(),
            EngineConfig {
                min_refresh_interval: Duration::ZERO,
                watch_queue_bytes: 1 << 20,
                home: None,
            },
        );
        let versions = |rts: &[Runtime]| {
            rts.iter()
                .map(|r| (r.backend_version.clone(), r.freshness.clone()))
                .collect::<Vec<_>>()
        };
        e.refresh_all().await;
        let (snap, q) = e.watch("w1".into(), Arc::new(Notify::new()));
        let live = |v: &str| (Some(v.to_owned()), Freshness::Live);
        assert_eq!(versions(&snap.runtimes), [live("0.9.5"), live("0.9.5")]);
        q.activate();

        *b.version.lock().unwrap() = Some("0.9.6".into());
        e.refresh_all().await;
        let evs = events(&q);
        assert_eq!(evs.len(), 1);
        let WatchEventData::CatalogPatch(p) = &evs[0] else {
            panic!()
        };
        assert_eq!(versions(&p.upserts.runtimes), [live("0.9.6"), live("0.9.6")]);
        assert!(p.deletes.is_empty());
        assert!(
            p.upserts.workspaces.is_empty()
                && p.upserts.tabs.is_empty()
                && p.upserts.panes.is_empty()
                && p.upserts.terminals.is_empty(),
            "only the runtimes"
        );

        b.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        e.refresh_all().await;
        let stale = (Some("0.9.6".to_owned()), Freshness::Stale);
        assert_eq!(versions(&e.snapshot().runtimes), [stale.clone(), stale]);
    }
}
