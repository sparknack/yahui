//! Read-only Git changes over a machine's selected route (`git.*` and
//! versioned `files.read`, docs/01-overview/01.05-changes.md):
//!
//! - one-shot calls: [`Client::git_status`], [`Client::git_diff`] (one
//!   file's unified patch), [`Client::files_read_version`] (one chunk of a
//!   side) and [`Client::read_side`] (a whole side, chunk by chunk);
//! - [`GitWatch`]: the change notice of a workspace's repository; it
//!   follows route moves and lost connections by watching again;
//! - [`Changes`]: the cache a Changes panel keeps per workspace (Mac and
//!   phone share it): the status snapshot of the chosen comparison, the
//!   two sides of the files opened (or prefetched), reloaded when the
//!   watch says the status may have changed.
//!
//! Staleness: every answer names its root, comparison and HEAD; the cache
//! drops answers for another scope, comparison or generation, and resets
//! when the root moved to another directory.

use crate::agent::conn_key;
use crate::client::Client;
use crate::conn::Connection;
use crate::files::FilesError;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tracing::debug;
use yahui_protocol::catalog::WatchEvent;
use yahui_protocol::files::{FileRoot, FileScope, FilesReadResult, ReadKind};
use yahui_protocol::git::*;
use yahui_protocol::MachineId;

/// Files whose sides a [`Changes`] cache keeps (the least recently opened
/// are dropped first).
pub const CHANGES_FILES_KEPT: usize = 32;
/// Files whose sides are loaded again after a change (the most recently
/// opened); the others are dropped and load again when opened.
pub const CHANGES_RELOAD_MAX: usize = 8;

impl Client {
    /// `git.status` of a workspace: the files of `comparison` (default
    /// uncommitted), the repository's state and the counts of both
    /// comparisons.
    pub async fn git_status(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        comparison: Option<&Comparison>,
        base: Option<&str>,
    ) -> Result<GitStatusResult, FilesError> {
        self.files_call(
            machine,
            GIT_STATUS,
            json!({"machine_id": machine, "scope": scope, "comparison": comparison, "base": base}),
        )
        .await
    }

    /// `git.diff`: the unified patch of one listed file (capped at 1 MiB).
    /// `merge_base`: the branch section's merge base from the status.
    pub async fn git_diff(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        path: &str,
        old_path: Option<&str>,
        section: &Section,
        merge_base: Option<&str>,
    ) -> Result<GitDiffResult, FilesError> {
        self.files_call(
            machine,
            GIT_DIFF,
            json!({"machine_id": machine, "scope": scope, "path": path, "old_path": old_path,
                   "section": section, "merge_base": merge_base}),
        )
        .await
    }

    /// A whole side of a changed file, read chunk by chunk (a side that
    /// changes meanwhile is read again, twice at most).
    pub async fn read_side(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        side: &Side,
    ) -> Result<SideContent, FilesError> {
        let mut attempts = 0;
        'again: loop {
            attempts += 1;
            let mut first: Option<FilesReadResult> = None;
            let mut text = String::new();
            let mut data = Vec::new();
            let mut replaced = false;
            let mut offset = 0;
            loop {
                let r = self
                    .files_read_version(
                        machine,
                        scope,
                        &side.path,
                        Some(&side.version),
                        offset,
                        None,
                        first.as_ref().map(|f| f.revision.as_str()),
                    )
                    .await;
                let r = match r {
                    Err(e) if e.code().as_deref() == Some("revision_conflict") && attempts < 3 => {
                        continue 'again
                    }
                    r => r?,
                };
                if let Some(t) = &r.text {
                    text.push_str(t);
                }
                if let Some(b) = &r.data_base64 {
                    data.extend(
                        base64::engine::general_purpose::STANDARD
                            .decode(b)
                            .map_err(|e| FilesError::Protocol(e.to_string()))?,
                    );
                }
                replaced |= r.replaced;
                let (eof, next) = (r.eof, r.next_offset);
                if first.is_none() {
                    first = Some(r);
                }
                if eof || next <= offset {
                    break;
                }
                offset = next;
            }
            let f = first.expect("one chunk at least");
            return Ok(SideContent {
                side: side.clone(),
                image: f.kind == ReadKind::Image,
                text: (f.kind != ReadKind::Image).then_some(text),
                data: (f.kind == ReadKind::Image).then_some(data),
                mime: f.mime,
                encoding: f.encoding,
                size: f.size,
                revision: f.revision,
                commit: f.commit,
                replaced,
            });
        }
    }

    /// Watches a workspace's repository; see [`GitWatch`].
    pub fn watch_git(&self, machine: &MachineId, scope: &FileScope) -> GitWatch {
        let (events, _) = broadcast::channel(64);
        let shared = Arc::new(WatchShared {
            client: self.clone(),
            machine: machine.clone(),
            scope: scope.clone(),
            events,
            current: Mutex::new(None),
            last: Mutex::new(None),
        });
        let task = tokio::spawn(watch_run(Arc::downgrade(&shared)));
        GitWatch { shared, task }
    }

    /// The Changes cache of a workspace; see [`Changes`]. Nothing loads
    /// before the first `load`, so a subscriber misses nothing.
    pub fn changes(&self, machine: &MachineId, scope: &FileScope) -> Changes {
        let (events, _) = broadcast::channel(256);
        Changes {
            shared: Arc::new(ChangesShared {
                client: self.clone(),
                machine: machine.clone(),
                scope: scope.clone(),
                events,
                state: Mutex::new(ChangesState::new()),
            }),
        }
    }
}

/// A whole side of a changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideContent {
    pub side: Side,
    /// Bytes in `data` (with `mime`) instead of text.
    pub image: bool,
    pub text: Option<String>,
    pub data: Option<Vec<u8>>,
    pub mime: Option<String>,
    pub encoding: Option<String>,
    pub size: u64,
    /// `git:<blob id>` for a Git version, the file's revision for the work
    /// tree.
    pub revision: String,
    /// The commit a `head` / `merge_base` / `commit` side was read from.
    pub commit: Option<String>,
    pub replaced: bool,
}

// ---------------------------------------------------------------------------
// GitWatch

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitWatchEvent {
    /// The status stamp now (first after every (re)watch), then each time
    /// the status may have changed.
    Changed {
        root: FileRoot,
        stamp: String,
        head: Option<String>,
    },
    /// Ended for good (`root_gone`, `target_stale`, `not_a_repository`,
    /// `git_unavailable`, …).
    Closed { reason: String },
}

struct WatchCurrent {
    conn: Arc<Connection>,
    watch_id: String,
}

struct WatchShared {
    client: Client,
    machine: MachineId,
    scope: FileScope,
    events: broadcast::Sender<GitWatchEvent>,
    current: Mutex<Option<WatchCurrent>>,
    last: Mutex<Option<GitWatchEvent>>,
}

impl WatchShared {
    fn emit(&self, e: GitWatchEvent) {
        *self.last.lock().unwrap() = Some(e.clone());
        let _ = self.events.send(e);
    }

    fn unwatch(&self) {
        if let Some(c) = self.current.lock().unwrap().take() {
            self.client
                .agent_routes()
                .lock()
                .unwrap()
                .unregister(conn_key(&c.conn), &c.watch_id);
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(async move {
                    let _ = c
                        .conn
                        .request("watch.close", json!({"watch_id": c.watch_id}))
                        .await;
                });
            }
        }
    }
}

/// The change notice of a workspace's repository (`git.watch`, polled on
/// the source while watched). Dropping it closes the watch.
pub struct GitWatch {
    shared: Arc<WatchShared>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for GitWatch {
    fn drop(&mut self) {
        self.task.abort();
        self.shared.unwatch();
    }
}

impl GitWatch {
    pub fn subscribe(&self) -> broadcast::Receiver<GitWatchEvent> {
        self.shared.events.subscribe()
    }

    /// The latest event (the stamp now), if any.
    pub fn last(&self) -> Option<GitWatchEvent> {
        self.shared.last.lock().unwrap().clone()
    }
}

enum Next {
    Again(String),
    Stop(String),
}

async fn watch_run(weak: Weak<WatchShared>) {
    let mut pause = Duration::ZERO;
    loop {
        if !pause.is_zero() {
            tokio::time::sleep(pause).await;
        }
        let Some(sh) = weak.upgrade() else { return };
        match watch_once(&sh).await {
            Next::Again(reason) => {
                debug!(%reason, "git watch: watching again");
                pause = (pause * 2).clamp(Duration::from_millis(200), Duration::from_secs(5));
            }
            Next::Stop(reason) => {
                sh.unwatch();
                sh.emit(GitWatchEvent::Closed { reason });
                return;
            }
        }
    }
}

async fn watch_once(sh: &Arc<WatchShared>) -> Next {
    sh.unwatch();
    let Some(conn) = sh.client.route_conn(&sh.machine) else {
        return Next::Again("no route to the machine".into());
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let v = match conn
        .request(
            GIT_WATCH,
            json!({"machine_id": sh.machine, "scope": sh.scope}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return match e.code().as_deref() {
                Some("runtime_offline") | Some("resource_limit") | Some("git_failed") | None => {
                    Next::Again(e.to_string())
                }
                Some(code) => Next::Stop(code.to_owned()),
            }
        }
    };
    let r: GitWatchResult = match serde_json::from_value(v) {
        Ok(r) => r,
        Err(e) => return Next::Stop(format!("undecodable watch result: {e}")),
    };
    sh.client
        .agent_routes()
        .lock()
        .unwrap()
        .register(conn_key(&conn), r.watch_id.as_str(), tx);
    *sh.current.lock().unwrap() = Some(WatchCurrent {
        conn: conn.clone(),
        watch_id: r.watch_id.to_string(),
    });
    sh.emit(GitWatchEvent::Changed {
        root: r.root,
        stamp: r.stamp,
        head: r.head,
    });
    let mut seq = 0u64;
    let mut route_check = tokio::time::interval(Duration::from_millis(500));
    route_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let ev = tokio::select! {
            ev = rx.recv() => ev,
            _ = conn.closed() => return Next::Again("connection closed".into()),
            _ = route_check.tick() => {
                if sh.client.route_conn(&sh.machine).is_some_and(|c| !Arc::ptr_eq(&c, &conn)) {
                    return Next::Again("route moved".into());
                }
                continue;
            }
        };
        let Some(raw) = ev else {
            return Next::Again("watch route dropped".into());
        };
        let Ok(we) = serde_json::from_value::<WatchEvent<Value>>(raw) else {
            return Next::Again("undecodable event".into());
        };
        let s = we.seq.to_u64().unwrap_or(0);
        if s != seq + 1 {
            return Next::Again(format!("seq gap: expected {}, got {s}", seq + 1));
        }
        seq = s;
        match we.r#type.as_str() {
            GIT_CHANGED => match serde_json::from_value::<GitChanged>(we.data) {
                Ok(c) => sh.emit(GitWatchEvent::Changed {
                    root: c.root,
                    stamp: c.stamp,
                    head: c.head,
                }),
                Err(e) => return Next::Again(format!("undecodable change: {e}")),
            },
            "watch.closed" => {
                let reason = we
                    .data
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("closed")
                    .to_owned();
                return match reason.as_str() {
                    "root_gone" | "target_stale" | "not_a_repository" => Next::Stop(reason),
                    _ => Next::Again(format!("watch closed: {reason}")),
                };
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Changes

/// A file of the status: its section and path.
pub type FileKey = (Section, String);

/// One side of an opened file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideState {
    /// The file has no such side (added: no old side; deleted: no new).
    Absent,
    Loaded(Arc<SideContent>),
    /// The side cannot be shown as text or image: `binary`, `too_large`,
    /// `not_found`, `not_regular_file` (a submodule), …
    Unavailable {
        code: String,
        message: String,
    },
}

/// Both sides of an opened file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub file: ChangedFile,
    pub old: SideState,
    pub new: SideState,
    /// The status stamp the file was loaded for.
    pub stamp: String,
}

/// Where an opened file stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileLoad {
    Loading,
    Loaded(Arc<FileDiff>),
    /// Loading failed as a whole (`no_route`, `runtime_offline`, …).
    Failed {
        code: String,
        message: String,
    },
}

/// What changed in a [`Changes`] cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangesEvent {
    /// A (new) status snapshot: read it with `status()`.
    Loaded,
    /// Loading the status failed (`not_a_repository`, `git_unavailable`,
    /// `root_gone`, `no_route`, …).
    Failed { code: String, message: String },
    /// The sides of a file were loaded (or reloaded after a change).
    FileLoaded { section: Section, path: String },
    /// Loading a file failed as a whole.
    FileFailed {
        section: Section,
        path: String,
        code: String,
        message: String,
    },
    /// The root moved to another directory: every file was dropped.
    Reset,
}

struct ChangesState {
    comparison: Comparison,
    base: Option<String>,
    /// Bumped when the comparison changes: older answers are dropped.
    generation: u64,
    status: Option<Arc<GitStatusResult>>,
    loading: bool,
    again: bool,
    files: HashMap<FileKey, FileLoad>,
    /// Opened files, least recently opened first.
    order: VecDeque<FileKey>,
    /// Files whose sides are being read.
    inflight: std::collections::HashSet<FileKey>,
    watch: Option<(GitWatch, tokio::task::JoinHandle<()>)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl ChangesState {
    fn new() -> Self {
        ChangesState {
            comparison: Comparison::Uncommitted,
            base: None,
            generation: 0,
            status: None,
            loading: false,
            again: false,
            files: HashMap::new(),
            order: VecDeque::new(),
            inflight: Default::default(),
            watch: None,
            tasks: Vec::new(),
        }
    }
}

struct ChangesShared {
    client: Client,
    machine: MachineId,
    scope: FileScope,
    events: broadcast::Sender<ChangesEvent>,
    state: Mutex<ChangesState>,
}

/// The Changes cache of one workspace: the status of the chosen comparison
/// and the sides of the files opened. `load()` starts it (status and
/// watch); a change notice reloads the status, and the files opened most
/// recently whose entry changed. Dropping it stops its loads and watch;
/// a workspace switch makes a new one.
pub struct Changes {
    shared: Arc<ChangesShared>,
}

impl Drop for Changes {
    fn drop(&mut self) {
        let mut st = self.shared.state.lock().unwrap();
        for t in st.tasks.drain(..) {
            t.abort();
        }
        if let Some((_, t)) = st.watch.take() {
            t.abort();
        }
    }
}

impl Changes {
    pub fn subscribe(&self) -> broadcast::Receiver<ChangesEvent> {
        self.shared.events.subscribe()
    }

    pub fn scope(&self) -> &FileScope {
        &self.shared.scope
    }

    /// The latest status snapshot.
    pub fn status(&self) -> Option<Arc<GitStatusResult>> {
        self.shared.state.lock().unwrap().status.clone()
    }

    pub fn comparison(&self) -> (Comparison, Option<String>) {
        let st = self.shared.state.lock().unwrap();
        (st.comparison.clone(), st.base.clone())
    }

    /// Whether a status load is on its way.
    pub fn loading(&self) -> bool {
        self.shared.state.lock().unwrap().loading
    }

    /// Loads the status (again) and starts watching the repository.
    pub fn load(&self) {
        self.ensure_watch();
        status_fetch(&self.shared);
    }

    /// Shows another comparison (and base): the status loads again;
    /// opened files of other sections stay cached.
    pub fn set_comparison(&self, comparison: Comparison, base: Option<String>) {
        {
            let mut st = self.shared.state.lock().unwrap();
            if st.comparison == comparison && st.base == base {
                return;
            }
            st.comparison = comparison;
            st.base = base;
            st.generation += 1;
            st.status = None;
            st.loading = false;
        }
        self.load();
    }

    /// An opened file as known now.
    pub fn file(&self, section: &Section, path: &str) -> Option<FileLoad> {
        self.shared
            .state
            .lock()
            .unwrap()
            .files
            .get(&(section.clone(), path.to_owned()))
            .cloned()
    }

    /// The user opened a listed file: what is known now; its two sides
    /// load unless they are loaded or loading (`FileLoaded` follows).
    pub fn open(&self, section: &Section, path: &str) -> Option<FileLoad> {
        let key = (section.clone(), path.to_owned());
        let file = {
            let st = self.shared.state.lock().unwrap();
            st.status
                .as_ref()
                .and_then(|s| {
                    s.files
                        .iter()
                        .find(|f| f.section == *section && f.path == path)
                })
                .cloned()
        };
        let Some(file) = file else {
            return self.file(section, path);
        };
        file_fetch(&self.shared, key.clone(), file, false);
        self.file(section, path)
    }

    /// Opens (loads) the first `count` listed files that have text to show
    /// (not binary, not submodules), e.g. those on screen.
    pub fn prefetch(&self, count: usize) {
        let files: Vec<ChangedFile> = match self.status() {
            Some(s) => s
                .files
                .iter()
                .filter(|f| !f.binary && !f.submodule)
                .take(count)
                .cloned()
                .collect(),
            None => return,
        };
        for f in files {
            let key = (f.section.clone(), f.path.clone());
            file_fetch(&self.shared, key, f, false);
        }
    }

    /// The unified patch of a listed file (not cached here; the source
    /// caches it).
    pub async fn patch(&self, section: &Section, path: &str) -> Result<GitDiffResult, FilesError> {
        let (file, mb) = {
            let st = self.shared.state.lock().unwrap();
            let s = st.status.as_ref();
            (
                s.and_then(|s| {
                    s.files
                        .iter()
                        .find(|f| f.section == *section && f.path == path)
                })
                .cloned(),
                s.and_then(|s| s.base.merge_base.clone()),
            )
        };
        let old = file.as_ref().and_then(|f| f.old_path.clone());
        self.shared
            .client
            .git_diff(
                &self.shared.machine,
                &self.shared.scope,
                path,
                old.as_deref(),
                section,
                mb.as_deref().filter(|_| *section == Section::Branch),
            )
            .await
    }

    fn ensure_watch(&self) {
        let mut st = self.shared.state.lock().unwrap();
        if st.watch.is_some() {
            return;
        }
        let w = self
            .shared
            .client
            .watch_git(&self.shared.machine, &self.shared.scope);
        let mut rx = w.subscribe();
        let weak = Arc::downgrade(&self.shared);
        let task = tokio::spawn(async move {
            let mut first = true;
            loop {
                let ev = match rx.recv().await {
                    Ok(e) => e,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => return,
                };
                let Some(sh) = weak.upgrade() else { return };
                match ev {
                    GitWatchEvent::Changed { stamp, .. } => {
                        let known = sh
                            .state
                            .lock()
                            .unwrap()
                            .status
                            .as_ref()
                            .map(|s| s.stamp.clone());
                        // The first state after a (re)watch reloads only
                        // when it differs from what is shown.
                        if (!first || known.is_some()) && known.as_deref() != Some(&stamp) {
                            status_fetch(&sh);
                        }
                        first = false;
                    }
                    GitWatchEvent::Closed { .. } => {
                        sh.state.lock().unwrap().watch = None;
                        // Why it ended (no longer a repository, the folder gone) shows as
                        // the status's failure; `load()` watches again.
                        status_fetch(&sh);
                        return;
                    }
                }
            }
        });
        st.watch = Some((w, task));
    }
}

/// Starts a status load (or marks one more when one is on its way).
fn status_fetch(sh: &Arc<ChangesShared>) {
    let mut st = sh.state.lock().unwrap();
    if st.loading {
        st.again = true;
        return;
    }
    st.loading = true;
    st.again = false;
    let (comparison, base, generation) = (st.comparison.clone(), st.base.clone(), st.generation);
    st.tasks.retain(|t| !t.is_finished());
    let weak = Arc::downgrade(sh);
    st.tasks.push(tokio::spawn(async move {
        let Some(sh) = weak.upgrade() else { return };
        let r = sh
            .client
            .git_status(&sh.machine, &sh.scope, Some(&comparison), base.as_deref())
            .await;
        status_loaded(&sh, generation, r);
    }));
}

fn status_loaded(sh: &Arc<ChangesShared>, generation: u64, r: Result<GitStatusResult, FilesError>) {
    let mut st = sh.state.lock().unwrap();
    if st.generation != generation {
        return;
    }
    st.loading = false;
    let again = std::mem::take(&mut st.again);
    let mut events = Vec::new();
    match r {
        Ok(r) if r.root.scope == sh.scope && r.comparison == st.comparison => {
            let prev = st.status.clone();
            if prev.as_ref().is_some_and(|p| p.root.dir != r.root.dir) {
                st.files.clear();
                st.order.clear();
                events.push(ChangesEvent::Reset);
            }
            let r = Arc::new(r);
            st.status = Some(r.clone());
            events.push(ChangesEvent::Loaded);
            // Opened files: reload the most recent ones whose entry or
            // stamp changed, drop the rest of the changed ones.
            let mut reload = Vec::new();
            let keys: Vec<FileKey> = st.order.iter().rev().cloned().collect();
            for (i, key) in keys.iter().enumerate() {
                let entry = r
                    .files
                    .iter()
                    .find(|f| f.section == key.0 && f.path == key.1)
                    .cloned();
                let current = match st.files.get(key) {
                    Some(FileLoad::Loaded(d)) => {
                        d.stamp == r.stamp && Some(&d.file) == entry.as_ref()
                    }
                    _ => false,
                };
                if current {
                    continue;
                }
                match entry {
                    Some(f) if i < CHANGES_RELOAD_MAX => reload.push((key.clone(), f)),
                    _ => {
                        // Not listed any more (or too old to reload).
                        st.files.remove(key);
                        st.order.retain(|k| k != key);
                    }
                }
            }
            drop(st);
            for e in events {
                let _ = sh.events.send(e);
            }
            for (key, f) in reload {
                file_fetch(sh, key, f, true);
            }
        }
        Ok(_) => {}
        Err(e) => {
            drop(st);
            let _ = sh.events.send(ChangesEvent::Failed {
                code: e.code().unwrap_or_else(|| "error".into()),
                message: e.to_string(),
            });
        }
    }
    if again {
        status_fetch(sh);
    }
}

/// Loads both sides of a file unless they are loaded for this entry (or
/// loading); `force`: load again even when loaded (a change).
fn file_fetch(sh: &Arc<ChangesShared>, key: FileKey, file: ChangedFile, force: bool) {
    let mut st = sh.state.lock().unwrap();
    let stamp = st
        .status
        .as_ref()
        .map(|s| s.stamp.clone())
        .unwrap_or_default();
    if st.inflight.contains(&key) {
        touch(&mut st, &key);
        return;
    }
    match st.files.get(&key) {
        Some(FileLoad::Loaded(d)) if !force && d.file == file && d.stamp == stamp => {
            touch(&mut st, &key);
            return;
        }
        // Reloading: the old sides stay visible until the new ones arrive.
        Some(FileLoad::Loaded(_)) => {}
        _ => {
            st.files.insert(key.clone(), FileLoad::Loading);
        }
    }
    st.inflight.insert(key.clone());
    touch(&mut st, &key);
    // Keep at most CHANGES_FILES_KEPT files.
    while st.order.len() > CHANGES_FILES_KEPT {
        if let Some(old) = st.order.pop_front() {
            st.files.remove(&old);
        }
    }
    st.tasks.retain(|t| !t.is_finished());
    let weak = Arc::downgrade(sh);
    st.tasks.push(tokio::spawn(async move {
        let Some(sh) = weak.upgrade() else { return };
        let side = |s: Option<Side>| {
            let sh = sh.clone();
            async move {
                match s {
                    None => Ok(SideState::Absent),
                    Some(s) => match sh.client.read_side(&sh.machine, &sh.scope, &s).await {
                        Ok(c) => Ok(SideState::Loaded(Arc::new(c))),
                        Err(e) => match e.code() {
                            Some(c)
                                if c != "no_route"
                                    && c != "runtime_offline"
                                    && c != "resource_limit" =>
                            {
                                Ok(SideState::Unavailable {
                                    code: c,
                                    message: e.to_string(),
                                })
                            }
                            _ => Err(e),
                        },
                    },
                }
            }
        };
        let (old, new) = tokio::join!(side(file.old.clone()), side(file.new.clone()));
        let mut st = sh.state.lock().unwrap();
        st.inflight.remove(&key);
        // Dropped meanwhile (evicted or reset): nothing to store.
        if !st.order.contains(&key) {
            return;
        }
        let current = st.status.as_ref().map(|s| s.stamp.clone());
        let listed = st.status.as_ref().and_then(|s| {
            s.files
                .iter()
                .find(|f| f.section == key.0 && f.path == key.1)
                .cloned()
        });
        let ev = match (old, new) {
            (Ok(old), Ok(new)) => {
                st.files.insert(
                    key.clone(),
                    FileLoad::Loaded(Arc::new(FileDiff {
                        file,
                        old,
                        new,
                        stamp: stamp.clone(),
                    })),
                );
                ChangesEvent::FileLoaded {
                    section: key.0.clone(),
                    path: key.1.clone(),
                }
            }
            (Err(e), _) | (_, Err(e)) => {
                let code = e.code().unwrap_or_else(|| "error".into());
                st.files.insert(
                    key.clone(),
                    FileLoad::Failed {
                        code: code.clone(),
                        message: e.to_string(),
                    },
                );
                ChangesEvent::FileFailed {
                    section: key.0.clone(),
                    path: key.1.clone(),
                    code,
                    message: e.to_string(),
                }
            }
        };
        drop(st);
        let _ = sh.events.send(ev);
        // The status moved on while the sides were read: read them again.
        if current.is_some_and(|c| c != stamp) {
            if let Some(f) = listed {
                file_fetch(&sh, key, f, true);
            }
        }
    }));
}

fn touch(st: &mut ChangesState, key: &FileKey) {
    st.order.retain(|k| k != key);
    st.order.push_back(key.clone());
}
