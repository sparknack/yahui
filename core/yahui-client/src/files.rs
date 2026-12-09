//! Read-only file browsing over a machine's selected route (`files.*`,
//! docs/01-overview/01.04-files.md):
//!
//! - one-shot calls: [`Client::files_list`], [`Client::files_stat`],
//!   [`Client::files_resolve`], [`Client::files_read`] (one chunk; the
//!   caller loops, which gives progress and cancellation for free);
//! - [`FileWatch`]: the change notice of one open file or directory; it
//!   follows route moves and lost connections by watching again;
//! - [`FileTree`]: a tree cache for one root, so each UI does not rebuild
//!   one: directories known so far with their load state, `expand` answers
//!   from the cache at once and prefetches [`PREFETCH_DEPTH`] levels below,
//!   expanded directories are watched and reloaded when they change.
//!
//! Staleness: every answer names the root it is for; a tree drops answers
//! for another root, and a dropped tree's requests are abandoned (their
//! answers are ignored).

use crate::agent::conn_key;
use crate::client::Client;
use crate::conn::{CallError, Connection};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tracing::debug;
use yahui_protocol::catalog::WatchEvent;
use yahui_protocol::files::*;
use yahui_protocol::MachineId;

/// Levels a tree loads below a directory it expands (the directory, its
/// children's entries and their children's entries).
pub const PREFETCH_DEPTH: u32 = 3;
/// Expanded directories a tree watches at once (the oldest expanded stops
/// being watched first; it is reloaded on its next expand).
pub const TREE_WATCHES_MAX: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    #[error("no hub reaches machine {0}")]
    NoRoute(MachineId),
    #[error(transparent)]
    Call(#[from] CallError),
    #[error("unexpected answer: {0}")]
    Protocol(String),
}

impl FilesError {
    /// The business code (`not_found`, `outside_root`, …), when there is one.
    pub fn code(&self) -> Option<String> {
        match self {
            FilesError::Call(c) => c.code(),
            FilesError::NoRoute(_) => Some("no_route".into()),
            FilesError::Protocol(_) => None,
        }
    }
}

impl Client {
    pub(crate) async fn files_call<T: DeserializeOwned>(
        &self,
        machine: &MachineId,
        method: &str,
        params: Value,
    ) -> Result<T, FilesError> {
        let conn = self
            .route_conn(machine)
            .ok_or_else(|| FilesError::NoRoute(machine.clone()))?;
        let v = conn.request(method, params).await?;
        serde_json::from_value(v).map_err(|e| FilesError::Protocol(e.to_string()))
    }

    /// `files.list`: `path` and, unless `depth` is 1, its descendants.
    pub async fn files_list(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        path: &str,
        depth: Option<u32>,
        cursor: Option<&str>,
    ) -> Result<FilesListResult, FilesError> {
        self.files_call(
            machine,
            FILES_LIST,
            json!({"machine_id": machine, "scope": scope, "path": path, "depth": depth, "cursor": cursor}),
        )
        .await
    }

    /// `files.stat`; with `revision` a vanished path is `deleted`.
    pub async fn files_stat(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        path: &str,
        revision: Option<&str>,
    ) -> Result<FilesStatResult, FilesError> {
        self.files_call(
            machine,
            FILES_STAT,
            json!({"machine_id": machine, "scope": scope, "path": path, "revision": revision}),
        )
        .await
    }

    /// `files.resolve`: a link as written in a message of `terminal` /
    /// `conversation` (relative links: their cwd) in `workspace`.
    pub async fn files_resolve(
        &self,
        machine: &MachineId,
        link: &str,
        workspace: Option<&yahui_protocol::WorkspaceId>,
        terminal: Option<&yahui_protocol::TerminalId>,
        conversation: Option<&yahui_protocol::ConversationId>,
    ) -> Result<FilesResolveResult, FilesError> {
        self.files_call(
            machine,
            FILES_RESOLVE,
            json!({"machine_id": machine, "link": link, "workspace_id": workspace,
                   "terminal_id": terminal, "conversation_id": conversation}),
        )
        .await
    }

    /// One `files.read` chunk. Pass the first chunk's `revision` with every
    /// later one (a change is then `revision_conflict`, a deletion
    /// `deleted`).
    pub async fn files_read(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        path: &str,
        offset: u64,
        max_bytes: Option<u64>,
        revision: Option<&str>,
    ) -> Result<FilesReadResult, FilesError> {
        self.files_read_version(machine, scope, path, None, offset, max_bytes, revision)
            .await
    }

    /// One `files.read` chunk of a version of the file (`None` or
    /// `worktree`: the file on disk; `index`, `head`, `merge_base`,
    /// `commit`: from Git, see docs/01-overview/01.05-changes.md).
    #[allow(clippy::too_many_arguments)]
    pub async fn files_read_version(
        &self,
        machine: &MachineId,
        scope: &FileScope,
        path: &str,
        version: Option<&yahui_protocol::git::FileVersion>,
        offset: u64,
        max_bytes: Option<u64>,
        revision: Option<&str>,
    ) -> Result<FilesReadResult, FilesError> {
        let version = version.filter(|v| !v.is_worktree());
        self.files_call(
            machine,
            FILES_READ,
            json!({"machine_id": machine, "scope": scope, "path": path, "offset": offset,
                   "max_bytes": max_bytes, "revision": revision, "version": version}),
        )
        .await
    }

    /// Watches one file or directory; see [`FileWatch`].
    pub fn watch_file(&self, machine: &MachineId, scope: &FileScope, path: &str) -> FileWatch {
        let (events, _) = broadcast::channel(64);
        let shared = Arc::new(WatchShared {
            client: self.clone(),
            machine: machine.clone(),
            scope: scope.clone(),
            path: path.to_owned(),
            events,
            current: Mutex::new(None),
            last: Mutex::new(None),
        });
        let task = tokio::spawn(watch_run(Arc::downgrade(&shared)));
        FileWatch { shared, task }
    }

    /// A tree cache of one root; see [`FileTree`]. Nothing loads until
    /// the first `expand` (`expand("")` loads the root), so a subscriber
    /// misses nothing.
    pub fn file_tree(&self, machine: &MachineId, scope: &FileScope) -> FileTree {
        let (events, _) = broadcast::channel(256);
        let shared = Arc::new(TreeShared {
            client: self.clone(),
            machine: machine.clone(),
            scope: scope.clone(),
            events,
            state: Mutex::new(TreeState::default()),
        });
        FileTree { shared }
    }
}

// ---------------------------------------------------------------------------
// FileWatch

/// What happened to a watched path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileWatchEvent {
    /// The path's facts now (`None`: it does not exist). Sent first after
    /// every (re)watch, then on every change.
    Changed {
        root: FileRoot,
        stat: Option<FileStat>,
    },
    /// The watch ended for good (`root_gone`, `target_stale`, `forbidden`,
    /// …): the UI shows the state, nothing more will come.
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
    path: String,
    events: broadcast::Sender<FileWatchEvent>,
    current: Mutex<Option<WatchCurrent>>,
    last: Mutex<Option<FileWatchEvent>>,
}

impl WatchShared {
    fn emit(&self, e: FileWatchEvent) {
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

/// The change notice of one open file or directory (`files.watch`, polled
/// on the source every couple of seconds). Dropping it closes the watch.
pub struct FileWatch {
    shared: Arc<WatchShared>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        self.task.abort();
        self.shared.unwatch();
    }
}

impl FileWatch {
    pub fn subscribe(&self) -> broadcast::Receiver<FileWatchEvent> {
        self.shared.events.subscribe()
    }

    /// The latest event (the state now), if any.
    pub fn last(&self) -> Option<FileWatchEvent> {
        self.shared.last.lock().unwrap().clone()
    }

    pub fn path(&self) -> &str {
        &self.shared.path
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
                debug!(path = %sh.path, %reason, "file watch: watching again");
                pause = (pause * 2).clamp(Duration::from_millis(200), Duration::from_secs(5));
            }
            Next::Stop(reason) => {
                sh.unwatch();
                sh.emit(FileWatchEvent::Closed { reason });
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
            FILES_WATCH,
            json!({"machine_id": sh.machine, "scope": sh.scope, "path": sh.path}),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return match e.code().as_deref() {
                Some("runtime_offline") | Some("resource_limit") | None => {
                    Next::Again(e.to_string())
                }
                Some(code) => Next::Stop(code.to_owned()),
            }
        }
    };
    let r: FilesWatchResult = match serde_json::from_value(v) {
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
    let root = r.root.clone();
    sh.emit(FileWatchEvent::Changed {
        root: root.clone(),
        stat: r.stat,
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
            FILES_CHANGED => match serde_json::from_value::<FileChanged>(we.data) {
                Ok(c) => sh.emit(FileWatchEvent::Changed {
                    root: c.root,
                    stat: c.stat,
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
                    "root_gone" | "target_stale" => Next::Stop(reason),
                    _ => Next::Again(format!("watch closed: {reason}")),
                };
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// FileTree

/// One directory a tree knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirNode {
    pub path: String,
    pub revision: String,
    /// Every page loaded so far, in order.
    pub entries: Vec<DirEntry>,
    pub total: u64,
    /// More entries to load ([`FileTree::load_more`]).
    pub next_cursor: Option<String>,
}

/// What changed in a tree; read the directories with [`FileTree::dir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeEvent {
    /// These directories were loaded or reloaded.
    Loaded { paths: Vec<String> },
    /// Loading `path` failed (`code`: `not_found`, `permission_denied`,
    /// `root_gone`, `no_route`, …).
    Failed {
        path: String,
        code: String,
        message: String,
    },
    /// The root resolved to another directory: everything was dropped and
    /// is being loaded again.
    Reset,
}

#[derive(Default)]
struct TreeState {
    root: Option<FileRoot>,
    dirs: HashMap<String, DirNode>,
    inflight: HashSet<String>,
    /// Expanded directories, oldest first, with their watches.
    watched: VecDeque<(String, FileWatch, tokio::task::JoinHandle<()>)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

struct TreeShared {
    client: Client,
    machine: MachineId,
    scope: FileScope,
    events: broadcast::Sender<TreeEvent>,
    state: Mutex<TreeState>,
}

/// A tree cache of one root (workspace or link scope). Dropping it stops
/// its loads and watches. Keep one per root shown; a workspace switch makes
/// a new tree (answers for the old one cannot reach it).
pub struct FileTree {
    shared: Arc<TreeShared>,
}

impl Drop for FileTree {
    fn drop(&mut self) {
        let mut st = self.shared.state.lock().unwrap();
        for t in st.tasks.drain(..) {
            t.abort();
        }
        for (_, _, t) in st.watched.drain(..) {
            t.abort();
        }
    }
}

impl FileTree {
    pub fn subscribe(&self) -> broadcast::Receiver<TreeEvent> {
        self.shared.events.subscribe()
    }

    pub fn scope(&self) -> &FileScope {
        &self.shared.scope
    }

    /// The root the latest answer was for.
    pub fn root(&self) -> Option<FileRoot> {
        self.shared.state.lock().unwrap().root.clone()
    }

    /// A directory as known now.
    pub fn dir(&self, path: &str) -> Option<DirNode> {
        self.shared.state.lock().unwrap().dirs.get(path).cloned()
    }

    /// Whether a load of `path` is on its way.
    pub fn loading(&self, path: &str) -> bool {
        self.shared.state.lock().unwrap().inflight.contains(path)
    }

    /// The user expanded `path`: returns what is known now and loads it
    /// with [`PREFETCH_DEPTH`] levels below (the next levels are then ready
    /// before they are expanded), and watches it.
    pub fn expand(&self, path: &str) -> Option<DirNode> {
        self.fetch(path.to_owned(), PREFETCH_DEPTH);
        self.watch_dir(path);
        self.dir(path)
    }

    /// The user collapsed `path`: its watch stops (its entries stay cached).
    pub fn collapse(&self, path: &str) {
        let mut st = self.shared.state.lock().unwrap();
        if let Some(i) = st.watched.iter().position(|(p, _, _)| p == path) {
            if let Some((_, _, t)) = st.watched.remove(i) {
                t.abort();
            }
        }
    }

    /// Reloads the root and every expanded directory.
    pub fn refresh(&self) {
        let mut paths: Vec<String> = vec![String::new()];
        paths.extend(
            self.shared
                .state
                .lock()
                .unwrap()
                .watched
                .iter()
                .map(|(p, _, _)| p.clone()),
        );
        for p in paths {
            self.fetch(p, 2);
        }
    }

    /// Loads the next page of `path` (if it has one) and waits for it.
    pub async fn load_more(&self, path: &str) -> Result<Option<DirNode>, FilesError> {
        let Some(cursor) = self.dir(path).and_then(|d| d.next_cursor) else {
            return Ok(self.dir(path));
        };
        let r = self
            .shared
            .client
            .files_list(
                &self.shared.machine,
                &self.shared.scope,
                path,
                Some(1),
                Some(&cursor),
            )
            .await?;
        {
            let mut st = self.shared.state.lock().unwrap();
            if !accept_root(&mut st, &self.shared, &r.root) {
                return Ok(None);
            }
            if let (Some(node), Some(page)) = (st.dirs.get_mut(path), r.dirs.into_iter().next()) {
                if node.next_cursor.as_deref() == Some(cursor.as_str()) {
                    node.entries.extend(page.entries);
                    node.next_cursor = page.next_cursor;
                    node.total = page.total;
                    node.revision = page.revision;
                }
            }
        }
        let _ = self.shared.events.send(TreeEvent::Loaded {
            paths: vec![path.to_owned()],
        });
        Ok(self.dir(path))
    }

    fn fetch(&self, path: String, depth: u32) {
        tree_fetch(&self.shared, path, depth);
    }

    fn watch_dir(&self, path: &str) {
        let mut st = self.shared.state.lock().unwrap();
        if let Some(i) = st.watched.iter().position(|(p, _, _)| p == path) {
            // Most recently expanded last.
            let w = st.watched.remove(i).expect("found");
            st.watched.push_back(w);
            return;
        }
        if st.watched.len() >= TREE_WATCHES_MAX {
            if let Some((_, _, t)) = st.watched.pop_front() {
                t.abort();
            }
        }
        let w = self
            .shared
            .client
            .watch_file(&self.shared.machine, &self.shared.scope, path);
        let task = spawn_dir_watch(&self.shared, path.to_owned(), w.subscribe());
        st.watched.push_back((path.to_owned(), w, task));
    }
}

/// Follows the watch of an expanded directory: reloads it when its state
/// differs from the cache (or nothing is cached).
fn spawn_dir_watch(
    sh: &Arc<TreeShared>,
    p: String,
    mut rx: broadcast::Receiver<FileWatchEvent>,
) -> tokio::task::JoinHandle<()> {
    let weak = Arc::downgrade(sh);
    tokio::spawn(async move {
        loop {
            let ev = match rx.recv().await {
                Ok(e) => e,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return,
            };
            let Some(sh) = weak.upgrade() else { return };
            match ev {
                FileWatchEvent::Changed { stat, .. } => {
                    let known = sh
                        .state
                        .lock()
                        .unwrap()
                        .dirs
                        .get(&p)
                        .map(|d| d.revision.clone());
                    let now = stat.map(|s| s.revision);
                    // Every state, the first after a (re)watch included,
                    // reloads when it differs from the cache. Nothing
                    // cached (the first load failed, say while the machine
                    // was unreachable) differs from any state; a load still
                    // on its way is not started twice.
                    if known != now {
                        tree_fetch(&sh, p.clone(), 2);
                    }
                }
                FileWatchEvent::Closed { .. } => return,
            }
        }
    })
}

/// Starts a load unless one of `path` is on its way.
fn tree_fetch(sh: &Arc<TreeShared>, path: String, depth: u32) {
    let mut st = sh.state.lock().unwrap();
    if !st.inflight.insert(path.clone()) {
        return;
    }
    st.tasks.retain(|t| !t.is_finished());
    let weak = Arc::downgrade(sh);
    st.tasks.push(tokio::spawn(async move {
        let Some(sh) = weak.upgrade() else { return };
        let r = sh
            .client
            .files_list(&sh.machine, &sh.scope, &path, Some(depth), None)
            .await;
        tree_loaded(&sh, &path, r);
    }));
}

/// The path of `name` in directory `parent` (as `files.list` spells it).
pub fn child_path(parent: &str, name: &str) -> String {
    match parent {
        "" => name.to_owned(),
        "/" => format!("/{name}"),
        p => format!("{p}/{name}"),
    }
}

/// Records the root an answer is for; false (drop the answer) when it is
/// for another scope. A root that moved to another directory resets the tree.
fn accept_root(st: &mut TreeState, sh: &TreeShared, root: &FileRoot) -> bool {
    if root.scope != sh.scope {
        return false;
    }
    match &st.root {
        Some(r) if r.dir != root.dir => {
            st.dirs.clear();
            st.root = Some(root.clone());
            let _ = sh.events.send(TreeEvent::Reset);
        }
        Some(_) => {}
        None => st.root = Some(root.clone()),
    }
    true
}

fn tree_loaded(sh: &Arc<TreeShared>, path: &str, r: Result<FilesListResult, FilesError>) {
    let mut st = sh.state.lock().unwrap();
    st.inflight.remove(path);
    match r {
        Ok(r) => {
            if !accept_root(&mut st, sh, &r.root) {
                return;
            }
            let mut paths = Vec::with_capacity(r.dirs.len());
            for d in r.dirs {
                paths.push(d.path.clone());
                let keep_pages = st
                    .dirs
                    .get(&d.path)
                    .filter(|old| old.revision == d.revision && old.entries.len() > d.entries.len())
                    .cloned();
                let mut node = match keep_pages {
                    // Same entries: keep the pages loaded beyond the first.
                    Some(old) => old,
                    None => DirNode {
                        path: d.path.clone(),
                        revision: d.revision,
                        entries: d.entries,
                        total: d.total,
                        next_cursor: d.next_cursor,
                    },
                };
                // An answer of lesser depth must not hide children that an
                // earlier answer loaded: keep the better state.
                for e in node.entries.iter_mut() {
                    if e.children == Some(Children::NotLoaded) {
                        let child = child_path(&node.path, &e.name);
                        if let Some(c) = st.dirs.get(&child) {
                            e.children = Some(if c.next_cursor.is_some() {
                                Children::Partial
                            } else {
                                Children::Loaded
                            });
                        }
                    }
                }
                node.path = d.path.clone();
                st.dirs.insert(d.path, node);
            }
            drop(st);
            let _ = sh.events.send(TreeEvent::Loaded { paths });
        }
        Err(e) => {
            drop(st);
            let code = e.code().unwrap_or_else(|| "error".into());
            let _ = sh.events.send(TreeEvent::Failed {
                path: path.to_owned(),
                code,
                message: e.to_string(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientOptions;
    use yahui_protocol::WorkspaceId;

    fn scope() -> FileScope {
        FileScope::Workspace {
            workspace_id: WorkspaceId::from("w_1"),
        }
    }

    fn state(revision: &str) -> FileWatchEvent {
        FileWatchEvent::Changed {
            root: FileRoot {
                scope: scope(),
                dir: Some("/Users/example/project".into()),
            },
            stat: Some(FileStat {
                kind: EntryKind::Dir,
                size: 0,
                mtime_ms: None,
                revision: revision.into(),
            }),
        }
    }

    async fn next_event(rx: &mut broadcast::Receiver<TreeEvent>) -> Option<TreeEvent> {
        tokio::time::timeout(Duration::from_millis(300), rx.recv())
            .await
            .ok()
            .and_then(Result::ok)
    }

    /// The root's first load failed (the machine was unreachable), so
    /// nothing is cached. When the machine is back, the watch's first state
    /// reloads the root (here it fails again: the test client has no hubs,
    /// which shows the load was made).
    #[tokio::test]
    async fn a_root_whose_first_load_failed_reloads_on_the_watchs_first_state() {
        let c = Client::start(Vec::new(), ClientOptions::default());
        let tree = c.file_tree(&MachineId::from("m_1"), &scope());
        let mut events = tree.subscribe();
        tree_loaded(
            &tree.shared,
            "",
            Err(FilesError::NoRoute(MachineId::from("m_1"))),
        );
        assert!(matches!(
            next_event(&mut events).await,
            Some(TreeEvent::Failed { .. })
        ));
        let (tx, rx) = broadcast::channel(8);
        let _task = spawn_dir_watch(&tree.shared, String::new(), rx);
        tx.send(state("r1")).unwrap();
        match next_event(&mut events).await {
            Some(TreeEvent::Failed { path, code, .. }) => {
                assert_eq!((path.as_str(), code.as_str()), ("", "no_route"))
            }
            other => panic!("the root was not reloaded: {other:?}"),
        }
        c.shutdown();
    }

    /// A loaded root whose revision has not changed is not loaded again
    /// after a (re)watch; a changed one is.
    #[tokio::test]
    async fn a_loaded_root_reloads_only_when_its_revision_changed() {
        let c = Client::start(Vec::new(), ClientOptions::default());
        let tree = c.file_tree(&MachineId::from("m_1"), &scope());
        tree.shared.state.lock().unwrap().dirs.insert(
            String::new(),
            DirNode {
                path: String::new(),
                revision: "r1".into(),
                entries: Vec::new(),
                total: 0,
                next_cursor: None,
            },
        );
        let mut events = tree.subscribe();
        let (tx, rx) = broadcast::channel(8);
        let _task = spawn_dir_watch(&tree.shared, String::new(), rx);
        tx.send(state("r1")).unwrap();
        assert_eq!(next_event(&mut events).await, None);
        tx.send(state("r2")).unwrap();
        assert!(matches!(
            next_event(&mut events).await,
            Some(TreeEvent::Failed { .. })
        ));
        c.shutdown();
    }
}
