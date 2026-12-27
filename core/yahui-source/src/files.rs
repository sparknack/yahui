//! Read-only file browsing (`files.*`, `yahui_protocol::files`,
//! docs/01-overview/01.04-files.md).
//!
//! - Roots come from the catalog: a workspace's directory (`root`, as its
//!   backend reports it now), else its worktree `checkout_path`, else the cwd
//!   of its first pane's terminal. A client never names a root directory.
//!   Paths are normalized lexically (`..` may not climb above the root), then
//!   canonicalized; a canonical path outside the root (a symlink escape) is
//!   `outside_root`.
//! - A link scope takes absolute paths on this machine: a message link (its
//!   terminal or conversation must be known here) or a path typed into a
//!   path field (neither id). Outside every workspace root it needs control
//!   permission (`forbidden` for a view-only caller).
//! - Nothing here writes, deletes or executes. Non-regular files are never
//!   opened (FIFOs, devices: `not_regular_file`); files are opened with
//!   `O_NONBLOCK | O_NOFOLLOW` and checked again with `fstat`.
//! - Every filesystem touch runs in `spawn_blocking`, at most
//!   [`MAX_CONCURRENT`] at once, so a slow disk never blocks the source's
//!   connection tasks. Nothing logs file contents (paths only, at debug).
//! - Directory reads are cached for [`DIR_CACHE_TTL`], keyed by the
//!   directory's revision, so overlapping deep listings (prefetch on expand)
//!   are cheap.
//! - `files.watch`: the source stats every watched path every
//!   [`WATCH_POLL_MS`] ms (only while watches exist) and pushes
//!   `files.changed` when the revision changes.

use crate::agent::AgentService;
use crate::engine::{Engine, WatchQueue};
use base64::Engine as _;
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};
use tracing::debug;
use yahui_protocol::catalog::CatalogSnapshot;
use yahui_protocol::files::*;
use yahui_protocol::{ApiError, ApiErrorCode, Retry, WatchId};

/// Filesystem operations running at once (the rest wait).
pub const MAX_CONCURRENT: usize = 8;
/// How long a request waits for a slot before `resource_limit`.
pub const SLOT_WAIT: Duration = Duration::from_secs(10);
/// How long a cached directory read is reused (same revision only).
pub const DIR_CACHE_TTL: Duration = Duration::from_secs(2);
/// Directories kept in the cache.
pub const DIR_CACHE_MAX: usize = 512;
/// Test only: the watch poll interval in milliseconds (default
/// [`WATCH_POLL_MS`]).
pub const POLL_ENV: &str = "YAHUI_TEST_FILES_POLL_MS";

pub(crate) fn err(code: ApiErrorCode, msg: impl Into<String>, retry: Retry) -> ApiError {
    ApiError::new(code, msg, retry)
}

pub(crate) fn with(mut e: ApiError, k: &str, v: Value) -> ApiError {
    e.details.get_or_insert_with(Map::new).insert(k.into(), v);
    e
}

pub(crate) fn outside_root(path: &str) -> ApiError {
    with(
        err(
            ApiErrorCode::OutsideRoot,
            format!("{path} leaves the root"),
            Retry::Never,
        ),
        "path",
        json!(path),
    )
}

/// An I/O error as a files reason. `seen`: the client saw the path before
/// (gave a revision), so a missing path is `deleted`.
pub(crate) fn io_error(e: &std::io::Error, path: &str, seen: bool) -> ApiError {
    let not_dir = e.raw_os_error() == Some(libc::ENOTDIR);
    let (code, retry) = match e.kind() {
        ErrorKind::NotFound if seen => (ApiErrorCode::Deleted, Retry::Never),
        ErrorKind::NotFound => (ApiErrorCode::NotFound, Retry::Never),
        _ if not_dir && seen => (ApiErrorCode::Deleted, Retry::Never),
        _ if not_dir => (ApiErrorCode::NotFound, Retry::Never),
        ErrorKind::PermissionDenied => (ApiErrorCode::PermissionDenied, Retry::Never),
        _ => (ApiErrorCode::Unknown("io_error".into()), Retry::Safe),
    };
    let msg = match code {
        ApiErrorCode::NotFound => format!("{path} does not exist"),
        ApiErrorCode::Deleted => format!("{path} was deleted"),
        ApiErrorCode::PermissionDenied => format!("{path}: permission denied"),
        _ => format!("{path}: {e}"),
    };
    with(err(code, msg, retry), "path", json!(path))
}

/// Opaque revision of a path: modification time, size and inode.
pub fn revision(m: &std::fs::Metadata) -> String {
    let ns = (m.mtime() as i128) * 1_000_000_000 + m.mtime_nsec() as i128;
    format!("{ns:x}-{:x}-{:x}", m.size(), m.ino())
}

pub(crate) fn mtime_ms(m: &std::fs::Metadata) -> Option<i64> {
    Some(m.mtime() * 1000 + m.mtime_nsec() / 1_000_000)
}

fn kind_of(t: std::fs::FileType) -> EntryKind {
    if t.is_dir() {
        EntryKind::Dir
    } else if t.is_file() {
        EntryKind::File
    } else if t.is_symlink() {
        EntryKind::Symlink
    } else {
        EntryKind::Other
    }
}

fn stat_of(m: &std::fs::Metadata) -> FileStat {
    FileStat {
        kind: kind_of(m.file_type()),
        size: m.len(),
        mtime_ms: mtime_ms(m),
        revision: revision(m),
    }
}

/// A scope resolved to what the filesystem needs.
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    pub(crate) root: FileRoot,
    /// Workspace scope: the canonical root directory. Link scope: none.
    pub(crate) dir: Option<PathBuf>,
}

/// A request path resolved: lexical path (inside the root for a
/// workspace scope) and the wire spelling.
pub(crate) struct Target {
    /// The path as the filesystem sees it (lexically normalized).
    pub(crate) path: PathBuf,
    /// Relative (workspace) or absolute (link), normalized.
    pub(crate) wire: String,
}

/// A file opened for a read or a stream ([`FileService::open_checked`]).
struct Opened {
    r: Resolved,
    t: Target,
    f: std::fs::File,
    /// `fstat` of the open file.
    m: std::fs::Metadata,
    rev: String,
    /// The first [`SNIFF_BYTES`] (fewer for a shorter file).
    head: Vec<u8>,
}

/// The bytes a `files.stream` sends: `length` bytes of a file from where it
/// was positioned. A file that ends sooner (it shrank) calls `short` once
/// and fails the read, so the stream is reset (`changed`) rather than
/// ended. Its reads are asynchronous file reads, outside the service's
/// blocking slots.
pub(crate) struct StreamRange {
    file: tokio::io::Take<tokio::fs::File>,
    short: Option<Box<dyn FnOnce() + Send>>,
}

impl StreamRange {
    pub(crate) fn new(
        file: std::fs::File,
        length: u64,
        short: impl FnOnce() + Send + 'static,
    ) -> StreamRange {
        StreamRange {
            file: tokio::io::AsyncReadExt::take(tokio::fs::File::from_std(file), length),
            short: Some(Box::new(short)),
        }
    }
}

impl tokio::io::AsyncRead for StreamRange {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        std::task::ready!(std::pin::Pin::new(&mut this.file).poll_read(cx, buf))?;
        if buf.filled().len() == before && buf.remaining() > 0 && this.file.limit() > 0 {
            if let Some(short) = this.short.take() {
                short();
            }
            return std::task::Poll::Ready(Err(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "the file ended before the range",
            )));
        }
        std::task::Poll::Ready(Ok(()))
    }
}

/// Lexical normalization: `.` and empty components dropped, `..` pops.
/// `None` when `..` climbs above the start.
fn normalize(rel: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir => {
                out.pop()?;
            }
            Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// One directory as read from disk: sorted entries with their sort keys.
#[derive(Debug)]
struct DirRead {
    revision: String,
    /// `(dir_group, lowercase name, name)` ascending; dirs (group 0) first.
    entries: Vec<((u8, String, String), DirEntry)>,
}

struct Cached {
    at: Instant,
    dir: Arc<DirRead>,
}

/// One `files.watch`.
struct Watch {
    queue: Arc<WatchQueue>,
    scope: FileScope,
    path: String,
    view_only: bool,
    root: FileRoot,
    last: Option<FileStat>,
}

pub struct FileService {
    pub(crate) engine: Arc<Engine>,
    agent: Weak<AgentService>,
    slots: Arc<Semaphore>,
    cache: Mutex<(HashMap<PathBuf, Cached>, VecDeque<PathBuf>)>,
    watches: Mutex<Vec<Watch>>,
    poller: Mutex<bool>,
    next_watch: Mutex<u64>,
    poll: Mutex<Duration>,
    /// Git changes (`git.*`, versioned reads): crate::git.
    pub(crate) git: crate::git::GitState,
}

/// What a blocking job needs from the catalog, taken before it starts.
#[derive(Clone)]
pub(crate) struct Ctx {
    snapshot: Arc<CatalogSnapshot>,
    /// cwd of the terminal or conversation of a link scope / resolve.
    origin_cwd: Option<String>,
    home: Option<String>,
}

impl FileService {
    pub fn new(engine: Arc<Engine>, agent: &Arc<AgentService>) -> Arc<FileService> {
        Arc::new(FileService {
            engine,
            agent: Arc::downgrade(agent),
            slots: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            cache: Mutex::new((HashMap::new(), VecDeque::new())),
            watches: Mutex::new(Vec::new()),
            poller: Mutex::new(false),
            next_watch: Mutex::new(0),
            poll: Mutex::new(
                std::env::var(POLL_ENV)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .map(Duration::from_millis)
                    .unwrap_or(Duration::from_millis(WATCH_POLL_MS)),
            ),
            git: crate::git::GitState::new(),
        })
    }

    /// Test only: how often watched paths are checked (from the next round).
    pub fn set_poll_interval(&self, d: Duration) {
        *self.poll.lock().unwrap() = d;
    }

    /// Catalog facts for a scope (and the cwd of a link's origin); checks
    /// that the workspace / terminal / conversation is known.
    pub(crate) fn ctx(
        &self,
        scope: Option<&FileScope>,
        terminal: Option<&yahui_protocol::TerminalId>,
        conversation: Option<&yahui_protocol::ConversationId>,
    ) -> Result<Ctx, ApiError> {
        let snapshot = Arc::new(self.engine.snapshot());
        let mut origin_cwd = None;
        let (t, c) = match scope {
            Some(FileScope::Link {
                terminal_id,
                conversation_id,
            }) => (terminal_id.as_ref(), conversation_id.as_ref()),
            Some(FileScope::Workspace { workspace_id }) => {
                if !snapshot.workspaces.iter().any(|w| &w.id == workspace_id) {
                    return Err(stale(format!(
                        "workspace {workspace_id} is not in the catalog"
                    )));
                }
                (terminal, conversation)
            }
            None => (terminal, conversation),
        };
        if let Some(t) = t {
            let term = snapshot
                .terminals
                .iter()
                .find(|x| &x.id == t)
                .ok_or_else(|| stale(format!("terminal {t} is not in the catalog")))?;
            origin_cwd = term.cwd.clone();
        }
        if let Some(c) = c {
            let agent = self
                .agent
                .upgrade()
                .ok_or_else(|| stale("the agent service is stopping".to_owned()))?;
            let cwd = agent.conversation_cwd(c)?;
            if origin_cwd.is_none() {
                origin_cwd = cwd;
            }
        }
        Ok(Ctx {
            home: snapshot.home.clone(),
            snapshot,
            origin_cwd,
        })
    }

    /// Runs a filesystem job on the blocking pool, bounded.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&FileService) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let permit = tokio::time::timeout(SLOT_WAIT, self.slots.clone().acquire_owned())
            .await
            .map_err(|_| {
                err(
                    ApiErrorCode::ResourceLimit,
                    "the machine's file reads are busy",
                    Retry::Safe,
                )
            })?
            .expect("semaphore is never closed");
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let r = f(&this);
            drop(permit);
            r
        })
        .await
        .map_err(|e| {
            err(
                ApiErrorCode::Unknown("io_error".into()),
                e.to_string(),
                Retry::Safe,
            )
        })?
    }

    // ------------------------------------------------------------------
    // Methods

    pub async fn list(
        self: &Arc<Self>,
        p: FilesListParams,
        view_only: bool,
    ) -> Result<FilesListResult, ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        self.blocking(move |s| s.list_blocking(&ctx, &p, view_only))
            .await
    }

    pub async fn stat(
        self: &Arc<Self>,
        p: FilesStatParams,
        view_only: bool,
    ) -> Result<FilesStatResult, ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        self.blocking(move |s| {
            let r = s.resolve_scope(&ctx, &p.scope)?;
            let t = s.target(&ctx, &r, &p.path, view_only)?;
            let canon = s.canonical(&r, &t, p.revision.is_some())?;
            let m = std::fs::metadata(&canon)
                .map_err(|e| io_error(&e, &t.wire, p.revision.is_some()))?;
            Ok(FilesStatResult {
                root: r.root,
                path: t.wire,
                stat: stat_of(&m),
            })
        })
        .await
    }

    pub async fn read(
        self: &Arc<Self>,
        p: FilesReadParams,
        view_only: bool,
    ) -> Result<FilesReadResult, ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        if p.version.as_ref().is_some_and(|v| !v.is_worktree()) {
            return self
                .git_blocking(move |s| s.read_version_blocking(&ctx, &p, view_only))
                .await;
        }
        self.blocking(move |s| s.read_blocking(&ctx, &p, view_only))
            .await
    }

    pub async fn resolve(
        self: &Arc<Self>,
        p: FilesResolveParams,
        view_only: bool,
    ) -> Result<FilesResolveResult, ApiError> {
        let ctx = self.ctx(None, p.terminal_id.as_ref(), p.conversation_id.as_ref())?;
        if let Some(w) = &p.workspace_id {
            if !ctx.snapshot.workspaces.iter().any(|x| &x.id == w) {
                return Err(stale(format!("workspace {w} is not in the catalog")));
            }
        }
        self.blocking(move |s| s.resolve_blocking(&ctx, &p, view_only))
            .await
    }

    /// `files.check`: which of a message's links exist and may be opened by
    /// this caller, and what they are. Every link goes through
    /// `files.resolve` and, for a file, the checks of `files.read`
    /// ([`FileService::open_checked`]); the whole check takes one blocking
    /// slot.
    pub async fn check(
        self: &Arc<Self>,
        p: FilesCheckParams,
        view_only: bool,
    ) -> Result<FilesCheckResult, ApiError> {
        if p.links.len() > CHECK_LINKS_MAX {
            return Err(with(
                err(
                    ApiErrorCode::Unknown("invalid_params".into()),
                    format!("at most {CHECK_LINKS_MAX} links"),
                    Retry::Never,
                ),
                "max",
                json!(CHECK_LINKS_MAX),
            ));
        }
        let ctx = self.ctx(None, p.terminal_id.as_ref(), p.conversation_id.as_ref())?;
        if let Some(w) = &p.workspace_id {
            if !ctx.snapshot.workspaces.iter().any(|x| &x.id == w) {
                return Err(stale(format!("workspace {w} is not in the catalog")));
            }
        }
        self.blocking(move |s| Ok(s.check_blocking(&ctx, &p, view_only)))
            .await
    }

    fn check_blocking(&self, ctx: &Ctx, p: &FilesCheckParams, view_only: bool) -> FilesCheckResult {
        let mut found: Vec<CheckedLink> = Vec::new();
        for link in &p.links {
            if found.iter().any(|f| &f.link == link) {
                continue;
            }
            let rp = FilesResolveParams {
                machine_id: p.machine_id.clone(),
                link: link.clone(),
                workspace_id: p.workspace_id.clone(),
                terminal_id: p.terminal_id.clone(),
                conversation_id: p.conversation_id.clone(),
            };
            let Ok(r) = self.resolve_blocking(ctx, &rp, view_only) else {
                continue;
            };
            let (kind, size) = if r.stat.kind == EntryKind::Dir {
                (LinkKind::Dir, 0)
            } else {
                let Ok(o) = self.open_checked(ctx, &r.scope, &r.path, None, view_only) else {
                    continue;
                };
                let kind = match sniff(&o.head) {
                    Sniffed::Image(_) => LinkKind::Image,
                    Sniffed::Media(m) if m.starts_with("video/") => LinkKind::Video,
                    Sniffed::Media(_) => LinkKind::Audio,
                    Sniffed::Binary => LinkKind::Other,
                    t @ Sniffed::Text(..) if text_mime(t, &o.head).is_some() => LinkKind::Image,
                    Sniffed::Text(..) => LinkKind::Text,
                };
                (kind, o.m.len())
            };
            found.push(CheckedLink {
                link: link.clone(),
                kind,
                size,
            });
        }
        FilesCheckResult { found }
    }

    /// `files.watch`: the state now and a queue for `files.changed`.
    pub async fn watch(
        self: &Arc<Self>,
        p: FilesWatchParams,
        view_only: bool,
        conn: Arc<Notify>,
    ) -> Result<(FilesWatchResult, Arc<WatchQueue>), ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        let scope = p.scope.clone();
        let path = p.path.clone();
        let (root, wire, stat) = self
            .blocking(move |s| {
                let r = s.resolve_scope(&ctx, &scope)?;
                let t = s.target(&ctx, &r, &path, view_only)?;
                let stat = s.current(&r, &t)?;
                Ok((r.root, t.wire, stat))
            })
            .await?;
        let watch_id = {
            let mut n = self.next_watch.lock().unwrap();
            *n += 1;
            WatchId::from(format!("fw{n}"))
        };
        let cache_epoch = self.engine.cache_epoch().to_owned();
        let q = Arc::new(WatchQueue::new(
            watch_id.clone(),
            cache_epoch.clone(),
            self.engine.config().watch_queue_bytes,
            conn,
        ));
        self.watches.lock().unwrap().push(Watch {
            queue: q.clone(),
            scope: p.scope,
            path: wire.clone(),
            view_only,
            root: root.clone(),
            last: stat.clone(),
        });
        self.start_poller();
        Ok((
            FilesWatchResult {
                watch_id,
                cache_epoch,
                seq: 0.into(),
                root,
                path: wire,
                stat,
            },
            q,
        ))
    }

    fn start_poller(self: &Arc<Self>) {
        let mut running = self.poller.lock().unwrap();
        if *running {
            return;
        }
        *running = true;
        let weak = Arc::downgrade(self);
        let every = *self.poll.lock().unwrap();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(s) = weak.upgrade() else { return };
                if !s.poll_once().await {
                    return;
                }
            }
        });
    }

    /// One round over the watches; false when none is left (the poller stops).
    async fn poll_once(self: &Arc<Self>) -> bool {
        let todo: Vec<(
            usize,
            FileScope,
            String,
            bool,
            Option<FileStat>,
            Arc<WatchQueue>,
            FileRoot,
        )> = {
            let mut ws = self.watches.lock().unwrap();
            ws.retain(|w| !w.queue.is_closed());
            if ws.is_empty() {
                *self.poller.lock().unwrap() = false;
                return false;
            }
            ws.iter()
                .enumerate()
                .map(|(i, w)| {
                    (
                        i,
                        w.scope.clone(),
                        w.path.clone(),
                        w.view_only,
                        w.last.clone(),
                        w.queue.clone(),
                        w.root.clone(),
                    )
                })
                .collect()
        };
        for (_, scope, path, view_only, last, q, root) in todo {
            let ctx = match self.ctx(Some(&scope), None, None) {
                Ok(c) => c,
                Err(e) => {
                    q.close_with_reason(e.code.as_str());
                    continue;
                }
            };
            let now = self
                .blocking(move |s| {
                    let r = s.resolve_scope(&ctx, &scope)?;
                    let t = s.target(&ctx, &r, &path, view_only)?;
                    s.current(&r, &t)
                })
                .await;
            let (stat, close) = match now {
                Ok(st) => (st, None),
                Err(e) if e.code == ApiErrorCode::RootGone => (None, Some("root_gone")),
                Err(e) if e.code == ApiErrorCode::ResourceLimit => continue,
                Err(_) => (None, None),
            };
            let changed = stat.as_ref().map(|s| &s.revision) != last.as_ref().map(|s| &s.revision);
            if changed {
                let data = FileChanged {
                    root: root.clone(),
                    path: {
                        let ws = self.watches.lock().unwrap();
                        ws.iter()
                            .find(|w| Arc::ptr_eq(&w.queue, &q))
                            .map(|w| w.path.clone())
                            .unwrap_or_default()
                    },
                    stat: stat.clone(),
                };
                let raw: Arc<RawValue> = Arc::from(
                    RawValue::from_string(serde_json::to_string(&data).expect("serializes"))
                        .expect("valid JSON"),
                );
                q.push(FILES_CHANGED, &raw);
                let mut ws = self.watches.lock().unwrap();
                if let Some(w) = ws.iter_mut().find(|w| Arc::ptr_eq(&w.queue, &q)) {
                    w.last = stat;
                }
            }
            if let Some(reason) = close {
                q.close_with_reason(reason);
            }
        }
        true
    }

    // ------------------------------------------------------------------
    // Blocking parts

    /// The root of a scope. Workspace: canonical root directory (missing:
    /// `root_gone`).
    pub(crate) fn resolve_scope(&self, ctx: &Ctx, scope: &FileScope) -> Result<Resolved, ApiError> {
        match scope {
            FileScope::Workspace { workspace_id } => {
                let raw =
                    workspace_root(&ctx.snapshot, workspace_id.as_str()).ok_or_else(|| {
                        err(
                            ApiErrorCode::RootGone,
                            format!("workspace {workspace_id} has no directory"),
                            Retry::Never,
                        )
                    })?;
                let dir = std::fs::canonicalize(&raw).map_err(|e| match e.kind() {
                    ErrorKind::NotFound => with(
                        err(
                            ApiErrorCode::RootGone,
                            format!("{raw} no longer exists"),
                            Retry::Never,
                        ),
                        "dir",
                        json!(raw),
                    ),
                    _ => io_error(&e, &raw, false),
                })?;
                if !dir.is_dir() {
                    return Err(err(
                        ApiErrorCode::RootGone,
                        format!("{raw} is not a directory"),
                        Retry::Never,
                    ));
                }
                Ok(Resolved {
                    root: FileRoot {
                        scope: scope.clone(),
                        dir: Some(dir.to_string_lossy().into_owned()),
                    },
                    dir: Some(dir),
                })
            }
            FileScope::Link { .. } => Ok(Resolved {
                root: FileRoot {
                    scope: scope.clone(),
                    dir: None,
                },
                dir: None,
            }),
        }
    }

    /// The request path inside the scope (lexical; no filesystem access
    /// except the view-only check of a link path).
    pub(crate) fn target(
        &self,
        ctx: &Ctx,
        r: &Resolved,
        path: &str,
        view_only: bool,
    ) -> Result<Target, ApiError> {
        match &r.dir {
            Some(dir) => {
                let rel = match path.strip_prefix('/') {
                    // An absolute path inside the root is accepted as its
                    // relative path.
                    Some(_) => Path::new(path)
                        .strip_prefix(dir)
                        .map_err(|_| outside_root(path))?
                        .to_string_lossy()
                        .into_owned(),
                    None => path.to_owned(),
                };
                let comps = normalize(&rel).ok_or_else(|| outside_root(path))?;
                let mut p = dir.clone();
                for c in &comps {
                    p.push(c);
                }
                Ok(Target {
                    path: p,
                    wire: comps.join("/"),
                })
            }
            None => {
                let expanded = expand_home(path, ctx.home.as_deref());
                if !expanded.starts_with('/') {
                    return Err(err(
                        ApiErrorCode::Unknown("invalid_params".into()),
                        "a link scope takes an absolute path",
                        Retry::Never,
                    ));
                }
                let comps = normalize(&expanded).ok_or_else(|| outside_root(path))?;
                let wire = format!("/{}", comps.join("/"));
                if view_only {
                    let canon =
                        std::fs::canonicalize(&wire).unwrap_or_else(|_| PathBuf::from(&wire));
                    if !roots(&ctx.snapshot)
                        .iter()
                        .any(|(_, d)| canon.starts_with(d))
                    {
                        return Err(with(
                            with(
                                err(
                                    ApiErrorCode::Forbidden,
                                    "this device has read permission only: files outside the workspaces need control permission",
                                    Retry::Never,
                                ),
                                "reason",
                                json!("outside_root"),
                            ),
                            "path",
                            json!(wire),
                        ));
                    }
                }
                Ok(Target {
                    path: PathBuf::from(&wire),
                    wire,
                })
            }
        }
    }

    /// The canonical path of a target; inside the root for a workspace.
    pub(crate) fn canonical(
        &self,
        r: &Resolved,
        t: &Target,
        seen: bool,
    ) -> Result<PathBuf, ApiError> {
        let canon = std::fs::canonicalize(&t.path).map_err(|e| io_error(&e, &t.wire, seen))?;
        if let Some(dir) = &r.dir {
            if !canon.starts_with(dir) {
                return Err(outside_root(&t.wire));
            }
        }
        Ok(canon)
    }

    /// The target's stat now; `None` when it does not exist.
    fn current(&self, r: &Resolved, t: &Target) -> Result<Option<FileStat>, ApiError> {
        match self.canonical(r, t, false) {
            Ok(c) => match std::fs::metadata(&c) {
                Ok(m) => Ok(Some(stat_of(&m))),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(io_error(&e, &t.wire, false)),
            },
            Err(e) if e.code == ApiErrorCode::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn read_dir_cached(
        &self,
        canon: &Path,
        wire: &str,
        root: Option<&Path>,
    ) -> Result<Arc<DirRead>, ApiError> {
        let m = std::fs::metadata(canon).map_err(|e| io_error(&e, wire, false))?;
        if !m.is_dir() {
            return Err(with(
                err(
                    ApiErrorCode::NotDirectory,
                    format!("{wire} is not a directory"),
                    Retry::Never,
                ),
                "path",
                json!(wire),
            ));
        }
        let rev = revision(&m);
        {
            let c = self.cache.lock().unwrap();
            if let Some(hit) = c.0.get(canon) {
                if hit.dir.revision == rev && hit.at.elapsed() < DIR_CACHE_TTL {
                    return Ok(hit.dir.clone());
                }
            }
        }
        let rd = std::fs::read_dir(canon).map_err(|e| io_error(&e, wire, false))?;
        let mut entries = Vec::new();
        for e in rd {
            let Ok(e) = e else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(lm) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            let kind = kind_of(lm.file_type());
            let mut entry = DirEntry {
                hidden: name.starts_with('.'),
                name: name.clone(),
                kind: kind.clone(),
                target_kind: None,
                outside_root: false,
                size: None,
                mtime_ms: mtime_ms(&lm),
                children: None,
            };
            let mut is_dir = kind == EntryKind::Dir;
            match kind {
                EntryKind::File => entry.size = Some(lm.len()),
                EntryKind::Symlink => match std::fs::metadata(e.path()) {
                    Ok(tm) => {
                        let tk = kind_of(tm.file_type());
                        if tk == EntryKind::File {
                            entry.size = Some(tm.len());
                        }
                        is_dir = tk == EntryKind::Dir;
                        entry.target_kind = Some(tk);
                        if let Some(root) = root {
                            entry.outside_root =
                                !std::fs::canonicalize(e.path()).is_ok_and(|c| c.starts_with(root));
                        }
                    }
                    Err(_) => entry.target_kind = Some(EntryKind::Missing),
                },
                _ => {}
            }
            let key = (u8::from(!is_dir), name.to_lowercase(), name);
            entries.push((key, entry));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let dir = Arc::new(DirRead {
            revision: rev,
            entries,
        });
        let mut c = self.cache.lock().unwrap();
        if c.0
            .insert(
                canon.to_owned(),
                Cached {
                    at: Instant::now(),
                    dir: dir.clone(),
                },
            )
            .is_none()
        {
            c.1.push_back(canon.to_owned());
        }
        while c.1.len() > DIR_CACHE_MAX {
            if let Some(old) = c.1.pop_front() {
                c.0.remove(&old);
            }
        }
        Ok(dir)
    }

    fn list_blocking(
        &self,
        ctx: &Ctx,
        p: &FilesListParams,
        view_only: bool,
    ) -> Result<FilesListResult, ApiError> {
        let r = self.resolve_scope(ctx, &p.scope)?;
        let t = self.target(ctx, &r, &p.path, view_only)?;
        let canon = self.canonical(&r, &t, false)?;
        let limit = p.limit.unwrap_or(DIR_PAGE_MAX).clamp(1, DIR_PAGE_MAX) as usize;
        let depth = match p.cursor {
            Some(_) => 1,
            None => p
                .depth
                .unwrap_or(LIST_DEPTH_DEFAULT)
                .clamp(1, LIST_DEPTH_MAX),
        };
        let mut budget = LIST_BUDGET as usize;
        let mut dirs: Vec<DirListing> = Vec::new();
        // (canonical, wire, level, cursor)
        let mut queue: VecDeque<(PathBuf, String, u32, Option<String>)> = VecDeque::new();
        queue.push_back((canon, t.wire.clone(), 1, p.cursor.clone()));
        let join = |base: &str, name: &str| -> String {
            match (&r.dir, base) {
                (Some(_), "") => name.to_owned(),
                (None, "/") => format!("/{name}"),
                _ => format!("{base}/{name}"),
            }
        };
        while let Some((dir, wire, level, cursor)) = queue.pop_front() {
            let first = dirs.is_empty();
            let read = match self.read_dir_cached(&dir, &wire, r.dir.as_deref()) {
                Ok(x) => x,
                Err(e) if first => return Err(e),
                // A descendant that vanished or is unreadable is simply not
                // loaded.
                Err(_) => {
                    mark(&mut dirs, &wire, Children::NotLoaded);
                    continue;
                }
            };
            let start = match &cursor {
                Some(c) => {
                    let key = cursor_key(c).ok_or_else(|| {
                        err(
                            ApiErrorCode::CursorInvalid,
                            "not a files.list cursor",
                            Retry::Never,
                        )
                    })?;
                    read.entries.partition_point(|(k, _)| k <= &key)
                }
                None => 0,
            };
            let room = if first { limit } else { limit.min(budget) };
            if room == 0 {
                mark(&mut dirs, &wire, Children::NotLoaded);
                continue;
            }
            let end = (start + room).min(read.entries.len());
            let page = &read.entries[start..end];
            budget = budget.saturating_sub(page.len());
            let next_cursor = match page.last() {
                Some(((g, _, name), _)) if end < read.entries.len() => {
                    Some(format!("{}:{name}", if *g == 0 { 'd' } else { 'f' }))
                }
                _ => None,
            };
            if !first {
                mark(
                    &mut dirs,
                    &wire,
                    if next_cursor.is_some() {
                        Children::Partial
                    } else {
                        Children::Loaded
                    },
                );
            }
            let mut entries = Vec::with_capacity(page.len());
            for (key, e) in page {
                let mut e = e.clone();
                if key.0 == 0 {
                    e.children = Some(
                        if e.kind == EntryKind::Symlink || e.outside_root || is_heavy_dir(&e.name) {
                            Children::Skipped
                        } else if level < depth {
                            let mut child = dir.clone();
                            child.push(&e.name);
                            queue.push_back((child, join(&wire, &e.name), level + 1, None));
                            // Settled when the child is read.
                            Children::NotLoaded
                        } else {
                            Children::NotLoaded
                        },
                    );
                }
                entries.push(e);
            }
            dirs.push(DirListing {
                path: wire,
                revision: read.revision.clone(),
                entries,
                total: read.entries.len() as u64,
                next_cursor,
            });
        }
        debug!(dirs = dirs.len(), "files.list");
        Ok(FilesListResult { root: r.root, dirs })
    }

    fn read_blocking(
        &self,
        ctx: &Ctx,
        p: &FilesReadParams,
        view_only: bool,
    ) -> Result<FilesReadResult, ApiError> {
        let seen = p.revision.is_some();
        let Opened {
            r,
            t,
            f,
            m,
            rev,
            head,
        } = self.open_checked(ctx, &p.scope, &p.path, p.revision.as_deref(), view_only)?;
        let size = m.len();
        let kind = sniff(&head);
        let media = matches!(kind, Sniffed::Media(_));
        let sized =
            |e: ApiError| with(with(e, "size", json!(size)), "limit", json!(VIEW_MAX_BYTES));
        if let Sniffed::Binary = kind {
            return Err(with(
                err(
                    ApiErrorCode::Binary,
                    format!("{} is a binary file", t.wire),
                    Retry::Never,
                ),
                "size",
                json!(size),
            ));
        }
        if size > VIEW_MAX_BYTES && !media {
            return Err(sized(err(
                ApiErrorCode::TooLarge,
                format!("{} is larger than {VIEW_MAX_BYTES} bytes", t.wire),
                Retry::Never,
            )));
        }
        let mut out = FilesReadResult {
            root: r.root,
            path: t.wire.clone(),
            kind: ReadKind::Text,
            encoding: None,
            mime: text_mime(kind, &head),
            size,
            mtime_ms: mtime_ms(&m),
            revision: rev,
            offset: p.offset,
            next_offset: p.offset,
            eof: p.offset >= size,
            text: None,
            replaced: false,
            data_base64: None,
            version: None,
            commit: None,
            width: None,
            height: None,
        };
        // Audio or video: the facts only, at any size; the bytes come only
        // through `files.stream`.
        if let Sniffed::Media(mime) = kind {
            out.kind = ReadKind::Media;
            out.mime = Some(mime.into());
            out.eof = true;
            return Ok(out);
        }
        fill_chunk(&mut out, kind, p.max_bytes, &|buf, at| read_at(&f, buf, at))
            .map_err(|e| io_error(&e, &t.wire, seen))?;
        Ok(out)
    }

    /// The file a read or a stream names, opened after the checks both
    /// make: scope, reach, the canonical path within the root, a regular
    /// file (opened with `O_NOFOLLOW`, checked again with `fstat`), the
    /// revision the client saw (`revision_conflict`; missing: `deleted`),
    /// and its first [`SNIFF_BYTES`].
    fn open_checked(
        &self,
        ctx: &Ctx,
        scope: &FileScope,
        path: &str,
        want: Option<&str>,
        view_only: bool,
    ) -> Result<Opened, ApiError> {
        let r = self.resolve_scope(ctx, scope)?;
        let t = self.target(ctx, &r, path, view_only)?;
        let seen = want.is_some();
        let canon = self.canonical(&r, &t, seen)?;
        let m = std::fs::metadata(&canon).map_err(|e| io_error(&e, &t.wire, seen))?;
        if !m.is_file() {
            return Err(with(
                err(
                    ApiErrorCode::NotRegularFile,
                    format!("{} is not a regular file", t.wire),
                    Retry::Never,
                ),
                "kind",
                json!(kind_of(m.file_type())),
            ));
        }
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&canon)
            .map_err(|e| io_error(&e, &t.wire, seen))?;
        let m = f.metadata().map_err(|e| io_error(&e, &t.wire, seen))?;
        if !m.is_file() {
            return Err(err(
                ApiErrorCode::NotRegularFile,
                format!("{} is not a regular file", t.wire),
                Retry::Never,
            ));
        }
        let rev = revision(&m);
        if let Some(want) = want {
            if want != rev {
                return Err(with(
                    err(
                        ApiErrorCode::RevisionConflict,
                        format!("{} changed", t.wire),
                        Retry::AfterResync,
                    ),
                    "revision",
                    json!(rev),
                ));
            }
        }
        let mut head = vec![0u8; SNIFF_BYTES.min(m.len() as usize)];
        let n = read_at(&f, &mut head, 0).map_err(|e| io_error(&e, &t.wire, seen))?;
        head.truncate(n);
        Ok(Opened {
            r,
            t,
            f,
            m,
            rev,
            head,
        })
    }

    /// `files.stream`'s checks in one blocking slot: those of a read
    /// ([`FileService::open_checked`]), then media by the first bytes
    /// (`not_media`), then the range. The answer, and the file positioned
    /// at `offset`.
    pub async fn stream_open(
        self: &Arc<Self>,
        p: FilesStreamParams,
        view_only: bool,
    ) -> Result<(FilesStreamResult, std::fs::File), ApiError> {
        let ctx = self.ctx(Some(&p.scope), None, None)?;
        self.blocking(move |s| s.stream_open_blocking(&ctx, &p, view_only))
            .await
    }

    fn stream_open_blocking(
        &self,
        ctx: &Ctx,
        p: &FilesStreamParams,
        view_only: bool,
    ) -> Result<(FilesStreamResult, std::fs::File), ApiError> {
        let Opened {
            r,
            t,
            mut f,
            m,
            rev,
            head,
        } = self.open_checked(ctx, &p.scope, &p.path, Some(&p.revision), view_only)?;
        let mime = match sniff(&head) {
            Sniffed::Media(mime) => mime,
            other => {
                let kind = match other {
                    Sniffed::Text(..) => "text",
                    Sniffed::Image(_) => "image",
                    _ => "binary",
                };
                return Err(with(
                    err(
                        ApiErrorCode::NotMedia,
                        format!("{} is not audio or video", t.wire),
                        Retry::Never,
                    ),
                    "kind",
                    json!(kind),
                ));
            }
        };
        let size = m.len();
        if p.offset > size {
            return Err(with(
                err(
                    ApiErrorCode::Unknown("invalid_params".into()),
                    format!("offset {} is past the end of {}", p.offset, t.wire),
                    Retry::Never,
                ),
                "size",
                json!(size),
            ));
        }
        let rest = size - p.offset;
        let length = p.length.map_or(rest, |l| l.min(rest));
        std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(p.offset))
            .map_err(|e| io_error(&e, &t.wire, true))?;
        Ok((
            FilesStreamResult {
                root: r.root,
                path: t.wire,
                stream_id: p.stream_id,
                mime: mime.into(),
                size,
                revision: rev,
                offset: p.offset,
                length,
            },
            f,
        ))
    }

    fn resolve_blocking(
        &self,
        ctx: &Ctx,
        p: &FilesResolveParams,
        view_only: bool,
    ) -> Result<FilesResolveResult, ApiError> {
        let ws_dir = match &p.workspace_id {
            Some(w) => {
                let r = self.resolve_scope(
                    ctx,
                    &FileScope::Workspace {
                        workspace_id: w.clone(),
                    },
                )?;
                r.dir
            }
            None => None,
        };
        let base = ctx
            .origin_cwd
            .clone()
            .map(PathBuf::from)
            .or_else(|| ws_dir.clone());
        let readings = parse_link(&p.link);
        let mut found = None;
        let mut first_abs = None;
        for rd in &readings {
            let expanded = expand_home(&rd.path, ctx.home.as_deref());
            let abs = if expanded.starts_with('/') {
                PathBuf::from(&expanded)
            } else {
                match &base {
                    Some(b) => b.join(&expanded),
                    None => continue,
                }
            };
            let Some(comps) = normalize(&abs.to_string_lossy()) else {
                continue;
            };
            let abs = PathBuf::from(format!("/{}", comps.join("/")));
            first_abs.get_or_insert_with(|| abs.clone());
            if let Ok(c) = std::fs::canonicalize(&abs) {
                found = Some((rd.clone(), c));
                break;
            }
        }
        let Some((rd, canon)) = found else {
            let mut e = err(
                ApiErrorCode::NotFound,
                format!("{} does not exist", p.link),
                Retry::Never,
            );
            if let Some(a) = first_abs {
                e = with(e, "path", json!(a.to_string_lossy()));
            }
            return Err(e);
        };
        let m = std::fs::metadata(&canon).map_err(|e| io_error(&e, &p.link, false))?;
        let absolute = canon.to_string_lossy().into_owned();
        // The workspace given first, else the deepest root containing it.
        let mut root: Option<(yahui_protocol::WorkspaceId, PathBuf)> =
            match (&p.workspace_id, &ws_dir) {
                (Some(w), Some(d)) if canon.starts_with(d) => Some((w.clone(), d.clone())),
                _ => None,
            };
        if root.is_none() {
            root = roots(&ctx.snapshot)
                .into_iter()
                .filter(|(_, d)| canon.starts_with(d))
                .max_by_key(|(_, d)| d.components().count());
        }
        let (scope, path, root) = match root {
            Some((w, d)) => {
                let rel = canon
                    .strip_prefix(&d)
                    .expect("checked")
                    .to_string_lossy()
                    .into_owned();
                let scope = FileScope::Workspace { workspace_id: w };
                (
                    scope.clone(),
                    rel,
                    FileRoot {
                        scope,
                        dir: Some(d.to_string_lossy().into_owned()),
                    },
                )
            }
            None => {
                if p.terminal_id.is_none() && p.conversation_id.is_none() {
                    return Err(outside_root(&absolute));
                }
                if view_only {
                    return Err(with(
                        with(
                            err(ApiErrorCode::Forbidden, "this device has read permission only: files outside the workspaces need control permission", Retry::Never),
                            "reason",
                            json!("outside_root"),
                        ),
                        "path",
                        json!(absolute),
                    ));
                }
                let scope = FileScope::Link {
                    terminal_id: p.terminal_id.clone(),
                    conversation_id: p.conversation_id.clone(),
                };
                (
                    scope.clone(),
                    absolute.clone(),
                    FileRoot { scope, dir: None },
                )
            }
        };
        Ok(FilesResolveResult {
            root,
            scope,
            path,
            absolute,
            line: rd.line,
            column: rd.column,
            stat: stat_of(&m),
        })
    }
}

pub(crate) fn stale(msg: String) -> ApiError {
    err(ApiErrorCode::TargetStale, msg, Retry::AfterResync)
}

/// Marks the entry naming `wire` in its parent listing.
fn mark(dirs: &mut [DirListing], wire: &str, c: Children) {
    let (parent, name) = match wire.rsplit_once('/') {
        Some((p, n)) => (
            if p.is_empty() && wire.starts_with('/') {
                "/"
            } else {
                p
            },
            n,
        ),
        None => ("", wire),
    };
    if let Some(d) = dirs.iter_mut().find(|d| d.path == parent) {
        if let Some(e) = d.entries.iter_mut().find(|e| e.name == name) {
            e.children = Some(c);
        }
    }
}

/// The sort key a cursor names (`d:<name>` / `f:<name>`).
fn cursor_key(c: &str) -> Option<(u8, String, String)> {
    let (g, name) = c.split_once(':')?;
    let g = match g {
        "d" => 0,
        "f" => 1,
        _ => return None,
    };
    Some((g, name.to_lowercase(), name.to_owned()))
}

fn expand_home(p: &str, home: Option<&str>) -> String {
    match (p, home) {
        ("~", Some(h)) => h.to_owned(),
        (p, Some(h)) if p.starts_with("~/") => format!("{}/{}", h.trim_end_matches('/'), &p[2..]),
        _ => p.to_owned(),
    }
}

/// A workspace's root directory as the catalog names it: its directory
/// (`Workspace.root`, as its backend reports it now: a workspace opened on a
/// subdirectory of a checkout keeps that subdirectory, and a `cd` of its
/// first tab's root pane moves it), else the worktree's checkout, else the
/// cwd of the first pane's terminal of its first tab.
pub fn workspace_root(s: &CatalogSnapshot, workspace: &str) -> Option<String> {
    let w = s.workspaces.iter().find(|w| w.id.as_str() == workspace)?;
    if let Some(r) = w.root.as_ref().filter(|r| !r.trim().is_empty()) {
        return Some(r.clone());
    }
    if let Some(wt) = &w.worktree {
        return Some(wt.checkout_path.clone());
    }
    let tab = s
        .tabs
        .iter()
        .filter(|t| t.workspace_id == w.id)
        .min_by_key(|t| t.order)?;
    tab.pane_ids.iter().find_map(|pid| {
        let pane = s.panes.iter().find(|p| &p.id == pid)?;
        let tid = match &pane.content {
            yahui_protocol::catalog::PaneContent::Terminal { terminal_id } => terminal_id,
            _ => return None,
        };
        s.terminals.iter().find(|t| &t.id == tid)?.cwd.clone()
    })
}

/// Every workspace root of the machine, canonical.
pub(crate) fn roots(s: &CatalogSnapshot) -> Vec<(yahui_protocol::WorkspaceId, PathBuf)> {
    s.workspaces
        .iter()
        .filter_map(|w| {
            let raw = workspace_root(s, w.id.as_str())?;
            Some((w.id.clone(), std::fs::canonicalize(raw).ok()?))
        })
        .collect()
}

/// Fills `out` (whose `size` and `offset` are set) with the chunk at
/// `out.offset` of a file of kind `kind`: image bytes (on the chunk at 0
/// also the size its header states), or text decoded and ending on a
/// character boundary. `read_at` reads the file's bytes.
pub(crate) fn fill_chunk(
    out: &mut FilesReadResult,
    kind: Sniffed,
    max_bytes: Option<u64>,
    read_at: &dyn Fn(&mut [u8], u64) -> std::io::Result<usize>,
) -> std::io::Result<()> {
    let max = max_bytes
        .unwrap_or(CHUNK_MAX_BYTES)
        .clamp(1, CHUNK_MAX_BYTES);
    let size = out.size;
    match kind {
        Sniffed::Binary | Sniffed::Media(_) => unreachable!("refused before"),
        Sniffed::Image(mime) => {
            let start = out.offset.min(size);
            let mut buf = vec![0u8; max.min(size - start) as usize];
            let n = read_at(&mut buf, start)?;
            buf.truncate(n);
            out.kind = ReadKind::Image;
            out.mime = Some(mime.into());
            out.offset = start;
            out.next_offset = start + n as u64;
            out.eof = out.next_offset >= size;
            out.data_base64 = Some(base64::engine::general_purpose::STANDARD.encode(&buf));
            // Read where the header lies, which may be past this chunk.
            if start == 0 {
                (out.width, out.height) = yahui_agents::image::size_at(read_at).unzip();
            }
        }
        Sniffed::Text(enc, bom) => {
            let start = out.offset.max(bom as u64).min(size);
            let mut buf = vec![0u8; max.min(size - start) as usize];
            let n = read_at(&mut buf, start)?;
            buf.truncate(n);
            let at_eof = start + n as u64 >= size;
            let (text, used, replaced) = decode(enc, &buf, at_eof);
            out.encoding = Some(enc.name().into());
            out.offset = start;
            out.next_offset = start + used as u64;
            out.eof = out.next_offset >= size;
            out.text = Some(text);
            out.replaced = replaced;
        }
    }
    Ok(())
}

pub(crate) fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read_at(&mut buf[n..], at + n as u64) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16Le => "utf-16le",
            Encoding::Utf16Be => "utf-16be",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniffed {
    /// Encoding and BOM length.
    Text(Encoding, usize),
    Image(&'static str),
    /// Audio or video the system player streams, with its MIME type.
    Media(&'static str),
    Binary,
}

/// `ftyp` major brands of MP4 video: ISO base media, MPEG-4, AVC, AV1,
/// DASH and cameras' own.
const MEDIA_BRANDS: [&[u8; 4]; 21] = [
    b"isom", b"iso2", b"iso3", b"iso4", b"iso5", b"iso6", b"iso7", b"iso8", b"iso9", b"mp41",
    b"mp42", b"mp71", b"avc1", b"av01", b"M4V ", b"M4VH", b"M4VP", b"dash", b"MSNV", b"mmp4",
    b"XAVC",
];

/// The MIME type of audio or video by its first bytes (01.04, "Media
/// streams"). Only a head with a NUL byte qualifies: text never has one, so
/// a text file that happens to begin with these letters stays text.
fn media_mime(head: &[u8]) -> Option<&'static str> {
    if !head.contains(&0) {
        return None;
    }
    let at = |i: usize, sig: &[u8]| head.get(i..i + sig.len()) == Some(sig);
    if at(4, b"ftyp") {
        return match head.get(8..12)? {
            b"M4A " | b"M4B " | b"M4P " => Some("audio/mp4"),
            b"qt  " => Some("video/quicktime"),
            b"3gp4" | b"3gp5" | b"3gp6" | b"3gp7" | b"3gp8" | b"3gp9" | b"3gr6" | b"3gs6"
            | b"3gs7" | b"3gs8" | b"3gs9" => Some("video/3gpp"),
            b"3g2a" | b"3g2b" | b"3g2c" => Some("video/3gpp2"),
            b if MEDIA_BRANDS.iter().any(|m| m.as_slice() == b) => Some("video/mp4"),
            _ => None,
        };
    }
    // QuickTime without a file type box: its first atom, whose size is 0
    // (to the end), 1 (a 64-bit size follows) or at least its 8-byte header.
    if head.len() >= 8
        && matches!(&head[4..8], b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot")
        && !(2..8).contains(&u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
    {
        return Some("video/quicktime");
    }
    if at(0, b"ID3") {
        return Some("audio/mpeg");
    }
    if at(0, b"RIFF") && at(8, b"WAVE") {
        return Some("audio/wav");
    }
    if at(0, b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC")) {
        return Some("audio/aiff");
    }
    if at(0, b"caff") {
        return Some("audio/x-caf");
    }
    if at(0, b"fLaC") {
        return Some("audio/flac");
    }
    if at(0, b"#!AMR\n") {
        return Some("audio/amr");
    }
    if at(0, &[0xFF, 0xF1]) || at(0, &[0xFF, 0xF9]) {
        return Some("audio/aac");
    }
    // An MPEG audio frame header: 11 sync bits, a layer, a bit rate index
    // that is not 15 and a sample rate index that is not 3.
    if let [0xFF, b1, b2, ..] = *head {
        if b1 & 0xE0 == 0xE0 && (b1 >> 1) & 3 != 0 && b2 >> 4 != 15 && (b2 >> 2) & 3 != 3 {
            return Some("audio/mpeg");
        }
    }
    None
}

/// Text (by BOM, else UTF-8 without NUL bytes), a known image, audio or
/// video, or binary.
pub fn sniff(head: &[u8]) -> Sniffed {
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Sniffed::Text(Encoding::Utf8, 3);
    }
    if head.starts_with(&[0xFF, 0xFE]) {
        return Sniffed::Text(Encoding::Utf16Le, 2);
    }
    if head.starts_with(&[0xFE, 0xFF]) {
        return Sniffed::Text(Encoding::Utf16Be, 2);
    }
    let image = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        Some("image/tiff")
    } else if head.starts_with(&[0, 0, 1, 0]) && head.len() >= 6 {
        Some("image/x-icon")
    } else if head.len() >= 12
        && &head[4..8] == b"ftyp"
        && matches!(&head[8..12], b"heic" | b"heix" | b"mif1" | b"avif")
    {
        Some(if &head[8..12] == b"avif" {
            "image/avif"
        } else {
            "image/heic"
        })
    } else if head.len() >= 26 && head.starts_with(b"BM") && head.contains(&0) {
        Some("image/bmp")
    } else {
        None
    };
    if let Some(m) = image {
        return Sniffed::Image(m);
    }
    if let Some(m) = media_mime(head) {
        return Sniffed::Media(m);
    }
    if head.contains(&0) {
        return Sniffed::Binary;
    }
    Sniffed::Text(Encoding::Utf8, 0)
}

/// The type a text file has besides being text: `image/svg+xml` for an SVG
/// document (its root element, after any XML declaration, comments and
/// doctype, is `<svg` and the head names the SVG namespace, without which an
/// `<img>` does not draw it). It stays text everywhere (viewer, diffs); a
/// client that draws it as an image does so through `<img>` only.
pub fn text_mime(kind: Sniffed, head: &[u8]) -> Option<String> {
    let Sniffed::Text(Encoding::Utf8, bom) = kind else {
        return None;
    };
    let mut s = &head[bom.min(head.len())..];
    loop {
        s = s.trim_ascii_start();
        let skip = if s.starts_with(b"<?") {
            find(s, b"?>").map(|i| i + 2)
        } else if s.starts_with(b"<!--") {
            find(s, b"-->").map(|i| i + 3)
        } else if s.starts_with(b"<!") {
            // A doctype, with an internal subset in `[…]`.
            let gt = find(s, b">")?;
            match find(&s[..gt], b"[") {
                Some(_) => find(s, b"]").and_then(|i| find(&s[i..], b">").map(|j| i + j + 1)),
                None => Some(gt + 1),
            }
        } else {
            break;
        };
        s = &s[skip?..];
    }
    let root = s.starts_with(b"<svg")
        && s.get(4)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/');
    (root && find(head, b"http://www.w3.org/2000/svg").is_some()).then(|| "image/svg+xml".into())
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Decodes a chunk; returns the text, the bytes it used (the chunk ends on
/// a character boundary unless `eof`) and whether anything was replaced.
pub fn decode(enc: Encoding, buf: &[u8], eof: bool) -> (String, usize, bool) {
    match enc {
        Encoding::Utf8 => {
            let mut used = buf.len();
            if !eof {
                used = utf8_boundary(buf);
                if used == 0 {
                    used = buf.len();
                }
            }
            let s = String::from_utf8_lossy(&buf[..used]);
            let replaced = matches!(s, std::borrow::Cow::Owned(_));
            (s.into_owned(), used, replaced)
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let mut used = buf.len() & !1;
            if !eof && used >= 2 {
                let last = unit(enc, &buf[used - 2..used]);
                if (0xD800..0xDC00).contains(&last) && used > 2 {
                    used -= 2;
                }
            }
            if eof {
                used = buf.len();
            }
            let units = buf[..used & !1].chunks_exact(2).map(|c| unit(enc, c));
            let mut replaced = used % 2 == 1;
            let mut s: String = char::decode_utf16(units)
                .map(|c| {
                    c.unwrap_or_else(|_| {
                        replaced = true;
                        char::REPLACEMENT_CHARACTER
                    })
                })
                .collect();
            if used % 2 == 1 {
                s.push(char::REPLACEMENT_CHARACTER);
            }
            (s, used, replaced)
        }
    }
}

fn unit(enc: Encoding, c: &[u8]) -> u16 {
    match enc {
        Encoding::Utf16Be => u16::from_be_bytes([c[0], c[1]]),
        _ => u16::from_le_bytes([c[0], c[1]]),
    }
}

/// The length of the longest prefix that does not end inside a UTF-8
/// sequence.
fn utf8_boundary(buf: &[u8]) -> usize {
    let n = buf.len();
    for back in 1..=4.min(n) {
        let b = buf[n - back];
        if b & 0xC0 == 0x80 {
            continue;
        }
        let need = if b < 0x80 {
            1
        } else if b >> 5 == 0b110 {
            2
        } else if b >> 4 == 0b1110 {
            3
        } else if b >> 3 == 0b11110 {
            4
        } else {
            1
        };
        return if need > back { n - back } else { n };
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_chunks_end_on_characters() {
        let s = "aé€😀".as_bytes();
        for cut in 1..s.len() {
            let (text, used, replaced) = decode(Encoding::Utf8, &s[..cut], false);
            assert!(!replaced, "cut {cut}");
            assert!(s[..used] == *text.as_bytes());
            let (rest, _, r2) = decode(Encoding::Utf8, &s[used..], true);
            assert!(!r2);
            assert_eq!(format!("{text}{rest}"), "aé€😀");
        }
        let (t, _, replaced) = decode(Encoding::Utf8, b"a\xffb", true);
        assert_eq!((t.as_str(), replaced), ("a\u{fffd}b", true));
    }

    #[test]
    fn utf16_with_bom_decodes_and_keeps_pairs_whole() {
        let mut le = vec![0xFF, 0xFE];
        for u in "hi😀".encode_utf16() {
            le.extend(u.to_le_bytes());
        }
        assert_eq!(sniff(&le), Sniffed::Text(Encoding::Utf16Le, 2));
        // Cut between the two halves of the surrogate pair.
        let body = &le[2..];
        let (a, used, r) = decode(Encoding::Utf16Le, &body[..6], false);
        assert_eq!((a.as_str(), used, r), ("hi", 4, false));
        let (b, _, r) = decode(Encoding::Utf16Le, &body[used..], true);
        assert_eq!((b.as_str(), r), ("😀", false));
        let mut be = vec![0xFE, 0xFF];
        for u in "ok".encode_utf16() {
            be.extend(u.to_be_bytes());
        }
        assert_eq!(sniff(&be), Sniffed::Text(Encoding::Utf16Be, 2));
        assert_eq!(decode(Encoding::Utf16Be, &be[2..], true).0, "ok");
    }

    #[test]
    fn sniffing() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nxxxx"), Sniffed::Image("image/png"));
        assert_eq!(sniff(b"plain"), Sniffed::Text(Encoding::Utf8, 0));
        assert_eq!(sniff(b"\x7fELF\x02\x01\x01\0\0"), Sniffed::Binary);
        assert_eq!(sniff(b""), Sniffed::Text(Encoding::Utf8, 0));
    }

    /// The first bytes of an `ftyp` file with major brand `brand`.
    fn ftyp(brand: &[u8; 4]) -> Vec<u8> {
        [
            &[0, 0, 0, 0x18][..],
            b"ftyp",
            brand,
            &[0, 0, 2, 0],
            b"isommp41",
            &[0, 0, 0, 8],
            b"free",
        ]
        .concat()
    }

    /// Audio and video by their first bytes; everything else is what it
    /// was.
    #[test]
    fn media_signatures() {
        let media = |h: &[u8]| match sniff(h) {
            Sniffed::Media(m) => m,
            other => panic!("{h:?}: {other:?}"),
        };
        for b in MEDIA_BRANDS {
            assert_eq!(media(&ftyp(b)), "video/mp4", "{b:?}");
        }
        for b in [b"M4A ", b"M4B ", b"M4P "] {
            assert_eq!(media(&ftyp(b)), "audio/mp4", "{b:?}");
        }
        assert_eq!(media(&ftyp(b"qt  ")), "video/quicktime");
        for b in [
            b"3gp4", b"3gp5", b"3gp6", b"3gp7", b"3gp8", b"3gp9", b"3gr6", b"3gs6", b"3gs7",
            b"3gs8", b"3gs9",
        ] {
            assert_eq!(media(&ftyp(b)), "video/3gpp", "{b:?}");
        }
        for b in [b"3g2a", b"3g2b", b"3g2c"] {
            assert_eq!(media(&ftyp(b)), "video/3gpp2", "{b:?}");
        }
        // Image brands stay images; an unknown brand stays binary.
        assert_eq!(sniff(&ftyp(b"heic")), Sniffed::Image("image/heic"));
        assert_eq!(sniff(&ftyp(b"avif")), Sniffed::Image("image/avif"));
        assert_eq!(sniff(&ftyp(b"crx ")), Sniffed::Binary);
        // QuickTime without a file type box.
        let qt = [&[0, 0, 0, 8][..], b"wide", &[0, 0x10, 0, 0], b"mdat", &[0, 0, 1]].concat();
        assert_eq!(media(&qt), "video/quicktime");
        for atom in [b"moov", b"mdat", b"free", b"skip", b"pnot"] {
            let h = [&[0, 0, 1, 0x20][..], atom, &[0; 8]].concat();
            assert_eq!(media(&h), "video/quicktime", "{atom:?}");
        }
        let h = [&[0, 0, 0, 5][..], b"moov", &[0; 8]].concat();
        assert_eq!(sniff(&h), Sniffed::Binary, "no atom is 5 bytes long");
        // Audio.
        assert_eq!(media(b"ID3\x04\x00\x00\x00\x00\x02\x01TIT2"), "audio/mpeg");
        // MPEG-1 and MPEG-2 layer III frames.
        assert_eq!(media(&[0xFF, 0xFB, 0x90, 0x64, 0, 0]), "audio/mpeg");
        assert_eq!(media(&[0xFF, 0xF3, 0x48, 0xC4, 0, 0]), "audio/mpeg");
        // Not frames: bit rate index 15, sample rate index 3, layer 0.
        for h in [
            [0xFF, 0xFB, 0xF0, 0x64, 0, 0],
            [0xFF, 0xFB, 0x9C, 0x64, 0, 0],
            [0xFF, 0xE1, 0x90, 0x64, 0, 0],
        ] {
            assert_eq!(sniff(&h), Sniffed::Binary, "{h:?}");
        }
        for h in [[0xFF, 0xF1, 0x50, 0x80, 0x02, 0x1F, 0xFC, 0], [0xFF, 0xF9, 0x50, 0x80, 0x02, 0x1F, 0xFC, 0]] {
            assert_eq!(media(&h), "audio/aac", "{h:?}");
        }
        let riff = |form: &[u8]| [&b"RIFF"[..], &[0x24, 0x08, 0, 0], form, &[16, 0, 0, 0, 1, 0]].concat();
        assert_eq!(media(&riff(b"WAVEfmt ")), "audio/wav");
        assert_eq!(sniff(&riff(b"WEBPVP8 ")), Sniffed::Image("image/webp"));
        assert_eq!(sniff(&riff(b"AVI LIST")), Sniffed::Binary);
        for form in [b"AIFF", b"AIFC"] {
            let h = [&b"FORM"[..], &[0, 0, 8, 0x24], form, b"COMM", &[0, 0, 0, 0x12]].concat();
            assert_eq!(media(&h), "audio/aiff", "{form:?}");
        }
        assert_eq!(media(b"caff\x00\x01\x00\x00desc"), "audio/x-caf");
        assert_eq!(media(b"fLaC\x00\x00\x00\x22\x10\x00"), "audio/flac");
        assert_eq!(media(b"#!AMR\n\x3c\x48\xf5\x1f\x00"), "audio/amr");
        // What the system player does not play stays binary: WebM and
        // Matroska, Ogg, MPEG-TS.
        for h in [
            &[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01, 0x00][..],
            b"OggS\x00\x02\x00\x00\x00\x00",
            &[0x47, 0x40, 0x00, 0x10, 0x00, 0x00, 0xB0],
        ] {
            assert_eq!(sniff(h), Sniffed::Binary, "{h:?}");
        }
        // Text that begins with these letters stays text.
        for t in [
            "Get free stuff\n",
            "caffeine notes\n",
            "ID3 tags are read here\n",
            "fLaC is a format\n",
            "RIFF....WAVE is the header\n",
            "#!AMR\nnot a recording\n",
        ] {
            assert_eq!(sniff(t.as_bytes()), Sniffed::Text(Encoding::Utf8, 0), "{t}");
        }
    }

    #[test]
    fn an_svg_document_is_text_typed_as_an_svg_image() {
        let svg = |h: &[u8]| text_mime(sniff(h), h);
        let ns = r#"xmlns="http://www.w3.org/2000/svg""#;
        for h in [
            format!("<svg {ns} width=\"4\"><rect/></svg>"),
            format!("\u{feff}\n  <?xml version=\"1.0\"?>\n<!-- made by a tool -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x.dtd\" [ <!ENTITY a \"b\"> ]>\n<svg\n {ns}><script>alert(1)</script></svg>"),
        ] {
            assert_eq!(svg(h.as_bytes()).as_deref(), Some("image/svg+xml"), "{h}");
        }
        for h in [
            // Not the root element, no namespace, another element, not text.
            format!("<!DOCTYPE html><html><body><svg {ns}></svg></body></html>"),
            "<svg width=\"4\"></svg>".to_owned(),
            format!("<svgx {ns}/>"),
            "plain text".to_owned(),
            "<!-- never closed <svg".to_owned(),
        ] {
            assert_eq!(svg(h.as_bytes()), None, "{h}");
        }
        assert_eq!(text_mime(Sniffed::Image("image/png"), b"<svg"), None);
    }

    #[test]
    fn normalization_never_climbs_above_the_root() {
        assert_eq!(normalize("a/./b/../c").unwrap(), vec!["a", "c"]);
        assert!(normalize("../x").is_none());
        assert!(normalize("a/../../x").is_none());
        assert_eq!(normalize("").unwrap(), Vec::<String>::new());
    }
}

#[cfg(test)]
mod service_tests {
    use super::*;
    use crate::engine::EngineConfig;
    use crate::fake::FakeBackend;
    use crate::ids::IdDeriver;
    use std::os::unix::fs::symlink;
    use yahui_protocol::command::ManagementCommand;
    use yahui_protocol::MachineId;

    struct T {
        _dir: tempfile::TempDir,
        root: PathBuf,
        outside: PathBuf,
        agent: Arc<AgentService>,
        files: Arc<FileService>,
        ws: yahui_protocol::WorkspaceId,
        term: yahui_protocol::TerminalId,
    }

    fn m() -> MachineId {
        MachineId::from("m_t")
    }

    async fn setup() -> T {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let root = base.join("ws");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join("big")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        std::fs::write(root.join("B.md"), "# b\n").unwrap();
        std::fs::write(root.join(".hidden"), "h").unwrap();
        std::fs::write(root.join("src/lib.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("src/deep/x.rs"), "x").unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "1").unwrap();
        for i in 0..1200 {
            std::fs::write(root.join(format!("big/f{i:04}")), "").unwrap();
        }
        std::fs::write(outside.join("secret.txt"), "secret").unwrap();
        symlink(&outside, root.join("link_out")).unwrap();
        symlink(outside.join("secret.txt"), root.join("secret_link")).unwrap();
        symlink(root.join("src"), root.join("link_in")).unwrap();
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let d = Arc::new(IdDeriver::new(&[3; 32], m()));
        let engine = Engine::new(
            d,
            fb.clone(),
            "c_test".into(),
            EngineConfig {
                min_refresh_interval: Duration::ZERO,
                watch_queue_bytes: 1 << 20,
                home: Some(base.to_string_lossy().into_owned()),
            },
        );
        let cmd = ManagementCommand::parse(
            "workspace.create",
            &json!({"folder": root.to_str().unwrap()}),
        )
        .unwrap()
        .unwrap();
        fb.external("main", &cmd).unwrap();
        engine.refresh_all().await;
        let snap = engine.snapshot();
        let ws = snap
            .workspaces
            .iter()
            .find(|w| w.label == "ws")
            .unwrap()
            .id
            .clone();
        let term = snap
            .terminals
            .iter()
            .find(|t| t.cwd.as_deref() == root.to_str())
            .unwrap()
            .id
            .clone();
        let agent = AgentService::new(engine.clone(), Default::default());
        let files = FileService::new(engine.clone(), &agent);
        T {
            _dir: dir,
            root,
            outside,
            agent,
            files,
            ws,
            term,
        }
    }

    impl T {
        fn scope(&self) -> FileScope {
            FileScope::Workspace {
                workspace_id: self.ws.clone(),
            }
        }
        fn link(&self) -> FileScope {
            FileScope::Link {
                terminal_id: Some(self.term.clone()),
                conversation_id: None,
            }
        }
        async fn list(
            &self,
            path: &str,
            depth: u32,
            cursor: Option<String>,
        ) -> Result<FilesListResult, ApiError> {
            self.files
                .list(
                    FilesListParams {
                        machine_id: m(),
                        scope: self.scope(),
                        path: path.into(),
                        cursor,
                        limit: None,
                        depth: Some(depth),
                    },
                    false,
                )
                .await
        }
        async fn read(
            &self,
            scope: FileScope,
            path: &str,
            offset: u64,
            max: u64,
            rev: Option<String>,
            view_only: bool,
        ) -> Result<FilesReadResult, ApiError> {
            self.files
                .read(
                    FilesReadParams {
                        machine_id: m(),
                        scope,
                        path: path.into(),
                        offset,
                        max_bytes: Some(max),
                        revision: rev,
                        version: None,
                    },
                    view_only,
                )
                .await
        }
    }

    fn names(d: &DirListing) -> Vec<&str> {
        d.entries.iter().map(|e| e.name.as_str()).collect()
    }

    fn entry<'a>(d: &'a DirListing, name: &str) -> &'a DirEntry {
        d.entries.iter().find(|e| e.name == name).unwrap()
    }

    #[tokio::test]
    async fn deep_listing_sorts_skips_heavy_dirs_and_marks_children() {
        let t = setup().await;
        let r = t.list("", 3, None).await.unwrap();
        assert_eq!(r.root.dir.as_deref(), t.root.to_str());
        let top = &r.dirs[0];
        assert_eq!(top.path, "");
        // Dirs first (symlinks to dirs count), then by name ignoring case.
        assert_eq!(
            names(top),
            vec![
                "big",
                "link_in",
                "link_out",
                "node_modules",
                "src",
                ".hidden",
                "a.txt",
                "B.md",
                "secret_link"
            ]
        );
        assert!(entry(top, ".hidden").hidden);
        assert_eq!(entry(top, "a.txt").size, Some(6));
        assert_eq!(entry(top, "node_modules").children, Some(Children::Skipped));
        assert_eq!(entry(top, "link_in").children, Some(Children::Skipped));
        let out = entry(top, "link_out");
        assert_eq!(
            (out.kind.clone(), out.target_kind.clone(), out.outside_root),
            (EntryKind::Symlink, Some(EntryKind::Dir), true)
        );
        assert!(entry(top, "secret_link").outside_root);
        assert!(!entry(top, "link_in").outside_root);
        assert_eq!(entry(top, "src").children, Some(Children::Loaded));
        // big has 1200 entries: its first page (500) is in the answer.
        assert_eq!(entry(top, "big").children, Some(Children::Partial));
        let paths: Vec<&str> = r.dirs.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, vec!["", "big", "src", "src/deep"]);
        let src = &r.dirs[2];
        assert_eq!(entry(src, "deep").children, Some(Children::Loaded));
        // Depth 1: nothing below is loaded.
        let one = t.list("", 1, None).await.unwrap();
        assert_eq!(one.dirs.len(), 1);
        assert_eq!(
            entry(&one.dirs[0], "src").children,
            Some(Children::NotLoaded)
        );
        // A heavy directory asked for itself is listed.
        let nm = t.list("node_modules", 2, None).await.unwrap();
        assert_eq!(names(&nm.dirs[0]), vec!["pkg"]);
        assert_eq!(nm.dirs.len(), 2);
    }

    #[tokio::test]
    async fn big_directories_page_with_a_stable_cursor() {
        let t = setup().await;
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let r = t.list("big", 1, cursor.clone()).await.unwrap();
            let d = &r.dirs[0];
            assert!(d.entries.len() <= DIR_PAGE_MAX as usize);
            seen.extend(d.entries.iter().map(|e| e.name.clone()));
            // An entry added before the cursor does not shift the pages.
            if cursor.is_none() {
                assert_eq!(d.total, 1200);
                std::fs::write(t.root.join("big/a_new"), "").unwrap();
            }
            match &d.next_cursor {
                Some(c) => cursor = Some(c.clone()),
                None => break,
            }
        }
        assert_eq!(seen.len(), 1200);
        assert_eq!(seen[0], "f0000");
        assert_eq!(seen[1199], "f1199");
        let err = t.list("big", 1, Some("garbage".into())).await.unwrap_err();
        assert_eq!(err.code, ApiErrorCode::CursorInvalid);
    }

    #[tokio::test]
    async fn the_budget_bounds_a_deep_answer() {
        let t = setup().await;
        for i in 0..6 {
            let d = t.root.join(format!("many/d{i}"));
            std::fs::create_dir_all(&d).unwrap();
            for j in 0..450 {
                std::fs::write(d.join(format!("x{j}")), "").unwrap();
            }
        }
        let r = t.list("many", 2, None).await.unwrap();
        let n: usize = r.dirs.iter().map(|d| d.entries.len()).sum();
        assert!(n <= LIST_BUDGET as usize, "{n}");
        let top = &r.dirs[0];
        let states: Vec<_> = top
            .entries
            .iter()
            .map(|e| e.children.clone().unwrap())
            .collect();
        assert!(states.contains(&Children::Loaded));
        assert!(states.contains(&Children::Partial), "{states:?}");
        assert!(states.contains(&Children::NotLoaded), "{states:?}");
    }

    #[tokio::test]
    async fn traversal_and_symlink_escapes_are_refused() {
        let t = setup().await;
        for p in [
            "../outside/secret.txt",
            "src/../../outside/secret.txt",
            "link_out/secret.txt",
            "secret_link",
        ] {
            let e = t.read(t.scope(), p, 0, 100, None, false).await.unwrap_err();
            assert_eq!(e.code, ApiErrorCode::OutsideRoot, "{p}");
        }
        let e = t.list("link_out", 1, None).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::OutsideRoot);
        let abs = t.outside.join("secret.txt");
        let e = t
            .read(t.scope(), abs.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::OutsideRoot);
        // A symlink that stays inside is followed.
        let r = t
            .read(t.scope(), "link_in/lib.rs", 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(r.text.as_deref(), Some("fn main() {}\n"));
    }

    #[tokio::test]
    async fn reads_text_in_ranges_and_detects_changes() {
        let t = setup().await;
        let body: String = (0..40_000).map(|i| format!("line {i} é\n")).collect();
        std::fs::write(t.root.join("big.txt"), &body).unwrap();
        let mut text = String::new();
        let mut off = 0;
        let mut rev = None;
        let mut n = 0;
        loop {
            let r = t
                .read(
                    t.scope(),
                    "big.txt",
                    off,
                    CHUNK_MAX_BYTES,
                    rev.clone(),
                    false,
                )
                .await
                .unwrap();
            assert_eq!(
                (r.kind.clone(), r.encoding.as_deref(), r.replaced),
                (ReadKind::Text, Some("utf-8"), false)
            );
            assert!(r.next_offset - r.offset <= CHUNK_MAX_BYTES);
            text.push_str(r.text.as_deref().unwrap());
            rev = Some(r.revision.clone());
            off = r.next_offset;
            n += 1;
            if r.eof {
                break;
            }
        }
        assert!(n > 1);
        assert_eq!(text, body);
        // Odd chunk sizes still end on characters.
        let r = t
            .read(t.scope(), "big.txt", 0, 8, None, false)
            .await
            .unwrap();
        assert_eq!(r.text.as_deref(), Some("line 0 "));
        assert_eq!(r.next_offset, 7);
        // The file changes between chunks.
        std::fs::write(t.root.join("big.txt"), "short").unwrap();
        let e = t
            .read(t.scope(), "big.txt", 10, 100, rev.clone(), false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::RevisionConflict);
        // Deleted while open.
        std::fs::remove_file(t.root.join("big.txt")).unwrap();
        let e = t
            .read(t.scope(), "big.txt", 10, 100, rev, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Deleted);
        let e = t
            .read(t.scope(), "big.txt", 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::NotFound);
    }

    #[tokio::test]
    async fn binary_images_utf16_large_and_special_files() {
        let t = setup().await;
        std::fs::write(t.root.join("bin"), b"\x7fELF\0\0\x01").unwrap();
        let e = t
            .read(t.scope(), "bin", 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Binary);
        assert_eq!(e.details.unwrap()["size"], 7);
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        std::fs::write(t.root.join("p.png"), &png).unwrap();
        let r = t
            .read(t.scope(), "p.png", 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.kind, r.mime.as_deref()),
            (ReadKind::Image, Some("image/png"))
        );
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(r.data_base64.unwrap())
                .unwrap(),
            png
        );
        let mut u16 = vec![0xFF, 0xFE];
        for u in "héllo 😀\n".encode_utf16() {
            u16.extend(u.to_le_bytes());
        }
        std::fs::write(t.root.join("u16.txt"), &u16).unwrap();
        let r = t
            .read(t.scope(), "u16.txt", 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.encoding.as_deref(), r.text.as_deref(), r.offset),
            (Some("utf-16le"), Some("héllo 😀\n"), 2)
        );
        std::fs::write(t.root.join("bad.txt"), b"ok \xff\xfe end").unwrap();
        let r = t
            .read(t.scope(), "bad.txt", 0, 100, None, false)
            .await
            .unwrap();
        assert!(r.replaced);
        assert_eq!(r.text.as_deref(), Some("ok \u{fffd}\u{fffd} end"));
        let big: Vec<u8> = vec![b'a'; (VIEW_MAX_BYTES + 1) as usize];
        std::fs::write(t.root.join("huge.log"), &big).unwrap();
        let e = t
            .read(t.scope(), "huge.log", 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TooLarge);
        assert_eq!(e.details.unwrap()["size"], VIEW_MAX_BYTES + 1);
        // A FIFO is never opened (the read would block).
        let fifo = t.root.join("pipe");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let e = t
            .read(t.scope(), "pipe", 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::NotRegularFile);
        let e = t
            .read(t.scope(), "src", 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::NotRegularFile);
        let e = t.list("a.txt", 1, None).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::NotDirectory);
    }

    /// An image's first chunk states the size its header gives, read from
    /// the file wherever the header lies (past the chunk too). A later
    /// chunk, an image format the header reader does not know and SVG text
    /// state none.
    #[tokio::test]
    async fn the_first_chunk_of_an_image_states_its_size() {
        /// A JPEG segment: marker, big-endian length (with itself), payload.
        fn seg(marker: u8, payload: &[u8]) -> Vec<u8> {
            let mut b = vec![0xff, marker];
            b.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
            b.extend_from_slice(payload);
            b
        }
        /// A JPEG: `segments`, a baseline frame header of `w`×`h`, a scan,
        /// the end of image.
        fn jpeg(segments: &[Vec<u8>], w: u16, h: u16) -> Vec<u8> {
            let mut frame = vec![8];
            frame.extend_from_slice(&h.to_be_bytes());
            frame.extend_from_slice(&w.to_be_bytes());
            frame.extend_from_slice(&[1, 1, 0x11, 0]);
            let mut b = vec![0xff, 0xd8];
            for s in segments {
                b.extend_from_slice(s);
            }
            b.extend_from_slice(&seg(0xc0, &frame));
            b.extend_from_slice(&seg(0xda, &[1, 1, 0, 0, 0x3f, 0]));
            b.extend_from_slice(&[0x12, 0x34, 0xff, 0xd9]);
            b
        }
        let t = setup().await;
        let size = |r: &FilesReadResult| (r.width, r.height);

        // A PNG of 300×120 in chunks of 64 bytes: only the first states it.
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&300u32.to_be_bytes());
        png.extend_from_slice(&120u32.to_be_bytes());
        png.resize(200, 0);
        std::fs::write(t.root.join("wide.png"), &png).unwrap();
        let r = t
            .read(t.scope(), "wide.png", 0, 64, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.kind.clone(), r.next_offset, r.eof),
            (ReadKind::Image, 64, false)
        );
        assert_eq!(size(&r), (Some(300), Some(120)));
        let r = t
            .read(t.scope(), "wide.png", 64, 64, Some(r.revision), false)
            .await
            .unwrap();
        assert_eq!((r.kind.clone(), r.offset), (ReadKind::Image, 64));
        assert_eq!(size(&r), (None, None));

        // A JPEG whose frame header lies past the first chunk, after 320 KiB
        // of metadata segments.
        let meta: Vec<Vec<u8>> = (0..5).map(|_| seg(0xe2, &[0x77; 65_533])).collect();
        let frame_at = 2 + meta.iter().map(Vec::len).sum::<usize>();
        assert!(frame_at as u64 > CHUNK_MAX_BYTES);
        std::fs::write(t.root.join("photo.jpg"), jpeg(&meta, 640, 480)).unwrap();
        let r = t
            .read(t.scope(), "photo.jpg", 0, CHUNK_MAX_BYTES, None, false)
            .await
            .unwrap();
        assert_eq!((r.next_offset, r.eof), (CHUNK_MAX_BYTES, false));
        assert_eq!(size(&r), (Some(640), Some(480)));

        // A JPEG stored 40×30 with EXIF orientation 6 (a quarter turn) is
        // drawn 30×40.
        let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0".to_vec();
        exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        exif.extend_from_slice(&[0, 0, 0, 0]);
        let turned = jpeg(&[seg(0xe1, &exif)], 40, 30);
        std::fs::write(t.root.join("turned.jpg"), turned).unwrap();
        let r = t
            .read(t.scope(), "turned.jpg", 0, CHUNK_MAX_BYTES, None, false)
            .await
            .unwrap();
        assert_eq!((r.eof, size(&r)), (true, (Some(30), Some(40))));

        // A TIFF is an image whose size the header reader does not read.
        let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
        tiff.resize(100, 0);
        std::fs::write(t.root.join("scan.tiff"), &tiff).unwrap();
        let r = t
            .read(t.scope(), "scan.tiff", 0, 64, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.kind.clone(), r.mime.as_deref(), size(&r)),
            (ReadKind::Image, Some("image/tiff"), (None, None))
        );

        // An SVG is text, whatever size it names.
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"300\" height=\"120\"/>\n";
        std::fs::write(t.root.join("logo.svg"), svg).unwrap();
        let r = t
            .read(t.scope(), "logo.svg", 0, 1 << 20, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.kind.clone(), r.mime.as_deref(), size(&r)),
            (ReadKind::Text, Some("image/svg+xml"), (None, None))
        );
    }

    /// A video far over the view limit reads as `media`: the facts only,
    /// at any offset, for a read device too; its bytes come through
    /// `files.stream`.
    #[tokio::test]
    async fn a_large_video_reads_as_media_with_its_facts_only() {
        let t = setup().await;
        let path = t.root.join("clip.mp4");
        std::fs::write(&path, b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2\0\0\0\x08free").unwrap();
        let size = 20 * 1024 * 1024;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(size)
            .unwrap();
        for (offset, view_only) in [(0, false), (4096, true)] {
            let r = t
                .read(t.scope(), "clip.mp4", offset, CHUNK_MAX_BYTES, None, view_only)
                .await
                .unwrap();
            assert_eq!(
                (r.kind.clone(), r.mime.as_deref(), r.size),
                (ReadKind::Media, Some("video/mp4"), size)
            );
            assert_eq!((r.offset, r.next_offset, r.eof), (offset, offset, true));
            assert_eq!(
                (r.text, r.data_base64, r.encoding, r.replaced),
                (None, None, None, false)
            );
            assert!(r.mtime_ms.is_some());
            let st = t
                .files
                .stat(
                    FilesStatParams {
                        machine_id: m(),
                        scope: t.scope(),
                        path: "clip.mp4".into(),
                        revision: None,
                    },
                    false,
                )
                .await
                .unwrap();
            assert_eq!(r.revision, st.stat.revision);
        }
    }

    #[tokio::test]
    async fn link_scope_reach_depends_on_permission() {
        let t = setup().await;
        let secret = t.outside.join("secret.txt");
        let r = t
            .read(t.link(), secret.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(r.text.as_deref(), Some("secret"));
        assert_eq!(r.mime, None);
        assert_eq!(r.root.scope, t.link());
        // An SVG a message names outside the workspace: text, typed as an SVG
        // image, so the page can draw it through `<img>` (its script never runs).
        let svg = t.outside.join("chart.svg");
        let doc = "<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"><script>x()</script></svg>\n";
        std::fs::write(&svg, doc).unwrap();
        let r = t
            .read(t.link(), svg.to_str().unwrap(), 0, 1 << 20, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.kind, r.mime.as_deref(), r.text.as_deref()),
            (ReadKind::Text, Some("image/svg+xml"), Some(doc))
        );
        // A PNG there is an image.
        let png = t.outside.join("plot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        let r = t
            .read(t.link(), png.to_str().unwrap(), 0, 1 << 20, None, false)
            .await
            .unwrap();
        assert_eq!(
            (r.kind, r.mime.as_deref()),
            (ReadKind::Image, Some("image/png"))
        );
        let e = t
            .read(t.link(), secret.to_str().unwrap(), 0, 100, None, true)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Forbidden);
        assert_eq!(e.details.unwrap()["reason"], "outside_root");
        // Inside a workspace root a view-only device may read it.
        let inside = t.root.join("a.txt");
        let r = t
            .read(t.link(), inside.to_str().unwrap(), 0, 100, None, true)
            .await
            .unwrap();
        assert_eq!(r.text.as_deref(), Some("hello\n"));
        // `~` is the machine's home.
        let r = t
            .read(t.link(), "~/outside/secret.txt", 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(r.path, secret.to_str().unwrap());
        // The origin must be known.
        let bad = FileScope::Link {
            terminal_id: Some("t_nope".into()),
            conversation_id: None,
        };
        let e = t
            .read(bad, secret.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
        // Without an origin (a path typed into a path field) a control device
        // reaches the same file.
        let none = FileScope::Link {
            terminal_id: None,
            conversation_id: None,
        };
        let r = t
            .read(none, secret.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(r.text.as_deref(), Some("secret"));
        let conv = FileScope::Link {
            terminal_id: None,
            conversation_id: Some("c_nope".into()),
        };
        // Not found yet before the binder's first pass, gone after it.
        let e = t
            .read(conv.clone(), secret.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::IndexNotReady);
        t.agent.bind_tick().await;
        let e = t
            .read(conv, secret.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
    }

    #[tokio::test]
    async fn link_scope_view_only_follows_symlinks_before_the_root_check() {
        let t = setup().await;
        let forbidden = |e: ApiError| {
            assert_eq!(e.code, ApiErrorCode::Forbidden);
            assert_eq!(e.details.unwrap()["reason"], "outside_root");
        };
        // A symlink inside the workspace pointing out of it (to a file, or to
        // a directory and a file through it).
        let file_link = t.root.join("secret_link");
        let dir_link = t.root.join("link_out");
        let through = dir_link.join("secret.txt");
        for p in [&file_link, &through] {
            let p = p.to_str().unwrap();
            forbidden(t.read(t.link(), p, 0, 100, None, true).await.unwrap_err());
            let st = FilesStatParams {
                machine_id: m(),
                scope: t.link(),
                path: p.into(),
                revision: None,
            };
            forbidden(t.files.stat(st, true).await.unwrap_err());
        }
        let ls = FilesListParams {
            machine_id: m(),
            scope: t.link(),
            path: dir_link.to_str().unwrap().into(),
            depth: Some(1),
            cursor: None,
            limit: None,
        };
        forbidden(t.files.list(ls, true).await.unwrap_err());
        let w = FilesWatchParams {
            machine_id: m(),
            scope: t.link(),
            path: file_link.to_str().unwrap().into(),
        };
        forbidden(
            t.files
                .watch(w, true, Arc::new(Notify::new()))
                .await
                .err()
                .unwrap(),
        );
        // resolve names the canonical target, which lies outside every root.
        for link in ["secret_link", "link_out/secret.txt"] {
            let p = FilesResolveParams {
                machine_id: m(),
                link: link.into(),
                workspace_id: Some(t.ws.clone()),
                terminal_id: Some(t.term.clone()),
                conversation_id: None,
            };
            forbidden(t.files.resolve(p, true).await.unwrap_err());
        }
        // A control device reads through the same link.
        let r = t
            .read(t.link(), file_link.to_str().unwrap(), 0, 100, None, false)
            .await
            .unwrap();
        assert_eq!(r.text.as_deref(), Some("secret"));
    }

    /// A path field lists one level in a link scope that names no origin:
    /// the same reach as a link, `~` is the machine's home, and a symlink
    /// says what it points to.
    #[tokio::test]
    async fn link_scope_without_origin_reaches_like_a_link() {
        let t = setup().await;
        std::fs::create_dir(t.outside.join("sub")).unwrap();
        std::fs::create_dir(t.outside.join(".cache")).unwrap();
        symlink(t.outside.join("sub"), t.outside.join("to_sub")).unwrap();
        symlink(t.outside.join("gone"), t.outside.join("broken")).unwrap();
        let none = FileScope::Link {
            terminal_id: None,
            conversation_id: None,
        };
        let ls = |path: &str, view_only: bool| {
            let p = FilesListParams {
                machine_id: m(),
                scope: none.clone(),
                path: path.into(),
                depth: Some(1),
                cursor: None,
                limit: None,
            };
            let f = t.files.clone();
            async move { f.list(p, view_only).await }
        };
        let outside = t.outside.to_str().unwrap();
        // A control device lists a directory outside every root.
        let r = ls(outside, false).await.unwrap();
        assert_eq!(r.root.scope, none);
        assert_eq!(r.dirs.len(), 1);
        let d = &r.dirs[0];
        assert_eq!(d.path, outside);
        assert_eq!(
            names(d),
            [".cache", "sub", "to_sub", "broken", "secret.txt"]
        );
        assert!(entry(d, ".cache").hidden);
        assert!(!entry(d, "sub").hidden);
        // Symlinks: to a directory, and broken.
        let s = entry(d, "to_sub");
        assert_eq!(
            (&s.kind, &s.target_kind),
            (&EntryKind::Symlink, &Some(EntryKind::Dir))
        );
        let b = entry(d, "broken");
        assert_eq!(
            (&b.kind, &b.target_kind),
            (&EntryKind::Symlink, &Some(EntryKind::Missing))
        );
        // A view-only device: not outside the roots, but inside them.
        let e = ls(outside, true).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Forbidden);
        assert_eq!(e.details.unwrap()["reason"], "outside_root");
        let r = ls(t.root.to_str().unwrap(), true).await.unwrap();
        assert_eq!(r.dirs[0].path, t.root.to_str().unwrap());
        assert!(names(&r.dirs[0]).contains(&"src"));
        // `~` and `~/` are the machine's home.
        let home = t.outside.parent().unwrap().to_str().unwrap();
        for typed in ["~/", "~"] {
            let r = ls(typed, false).await.unwrap();
            assert_eq!(r.dirs[0].path, home, "{typed}");
            assert_eq!(names(&r.dirs[0]), ["outside", "ws"], "{typed}");
        }
        // files.resolve still needs an origin outside the roots.
        let p = FilesResolveParams {
            machine_id: m(),
            link: t.outside.join("secret.txt").to_str().unwrap().into(),
            workspace_id: None,
            terminal_id: None,
            conversation_id: None,
        };
        let e = t.files.resolve(p, false).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::OutsideRoot);
    }

    #[tokio::test]
    async fn resolve_links_as_written() {
        let t = setup().await;
        let res = |link: &str, view_only: bool| {
            let p = FilesResolveParams {
                machine_id: m(),
                link: link.into(),
                workspace_id: Some(t.ws.clone()),
                terminal_id: Some(t.term.clone()),
                conversation_id: None,
            };
            let f = t.files.clone();
            async move { f.resolve(p, view_only).await }
        };
        let r = res("src/lib.rs:12:3", false).await.unwrap();
        assert_eq!(
            (r.path.as_str(), r.line, r.column),
            ("src/lib.rs", Some(12), Some(3))
        );
        assert_eq!(r.scope, t.scope());
        assert_eq!(r.stat.kind, EntryKind::File);
        let r = res("./src/lib.rs#L4", false).await.unwrap();
        assert_eq!((r.path.as_str(), r.line), ("src/lib.rs", Some(4)));
        let abs = t.root.join("a.txt");
        let r = res(&format!("{}:2", abs.display()), true).await.unwrap();
        assert_eq!((r.path.as_str(), r.line), ("a.txt", Some(2)));
        let r = res("~/outside/secret.txt", false).await.unwrap();
        assert_eq!(r.scope, t.link());
        assert_eq!(r.absolute, t.outside.join("secret.txt").to_str().unwrap());
        let e = res("~/outside/secret.txt", true).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Forbidden);
        let e = res("nope.rs:3", false).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::NotFound);
        // A file whose name has a colon is found by its whole name.
        std::fs::write(t.root.join("odd:7"), "").unwrap();
        let r = res("odd:7", false).await.unwrap();
        assert_eq!((r.path.as_str(), r.line), ("odd:7", None));
    }

    /// `files.check`: each link resolved as `files.resolve` resolves it, read
    /// as `files.read` would read it, and only what exists within the
    /// caller's reach answered, with its kind and size.
    #[tokio::test]
    async fn check_answers_what_exists_and_what_it_is() {
        let t = setup().await;
        std::fs::create_dir(t.root.join("out")).unwrap();
        std::fs::write(t.root.join("out/shot.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        let mut mp4 = vec![0, 0, 0, 0x18];
        mp4.extend_from_slice(b"ftypisom\0\0\0\0isommp42");
        std::fs::write(t.root.join("out/demo.mp4"), &mp4).unwrap();
        std::fs::write(t.root.join("out/tone.mp3"), b"ID3\x03\0\0\0\0\0\0").unwrap();
        std::fs::write(t.root.join("out/blob.bin"), b"\x01\0\x02").unwrap();
        std::fs::write(
            t.root.join("out/mark.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#,
        )
        .unwrap();
        let check = |links: &[&str], view_only: bool| {
            let p = FilesCheckParams {
                machine_id: m(),
                links: links.iter().map(|l| l.to_string()).collect(),
                workspace_id: Some(t.ws.clone()),
                terminal_id: Some(t.term.clone()),
                conversation_id: None,
            };
            let f = t.files.clone();
            async move { f.check(p, view_only).await.unwrap().found }
        };
        let abs_png = t.root.join("out/shot.png");
        let abs_png = abs_png.to_str().unwrap();
        let found = check(
            &[
                "out/shot.png",
                "./out/demo.mp4:12",
                "out/tone.mp3",
                "src/lib.rs:3:1",
                "out/blob.bin",
                "out/mark.svg",
                "out",
                "out/missing.png",
                abs_png,
                "~/outside/secret.txt",
                "out/shot.png",
            ],
            false,
        )
        .await;
        let got: Vec<(&str, &LinkKind, u64)> = found
            .iter()
            .map(|f| (f.link.as_str(), &f.kind, f.size))
            .collect();
        assert_eq!(
            got,
            [
                ("out/shot.png", &LinkKind::Image, 16),
                ("./out/demo.mp4:12", &LinkKind::Video, 24),
                ("out/tone.mp3", &LinkKind::Audio, 10),
                ("src/lib.rs:3:1", &LinkKind::Text, 13),
                ("out/blob.bin", &LinkKind::Other, 3),
                ("out/mark.svg", &LinkKind::Image, 46),
                ("out", &LinkKind::Dir, 0),
                (abs_png, &LinkKind::Image, 16),
                ("~/outside/secret.txt", &LinkKind::Text, 6),
            ]
        );
        // A read device reaches only the workspaces: the file outside them,
        // and a symlink from the workspace to it, are not answered.
        let found = check(&["~/outside/secret.txt", "secret_link", "a.txt"], true).await;
        let links: Vec<&str> = found.iter().map(|f| f.link.as_str()).collect();
        assert_eq!(links, ["a.txt"]);
        // Too many links at once.
        let p = FilesCheckParams {
            machine_id: m(),
            links: vec!["a.txt".into(); CHECK_LINKS_MAX + 1],
            workspace_id: None,
            terminal_id: Some(t.term.clone()),
            conversation_id: None,
        };
        let e = t.files.check(p, false).await.unwrap_err();
        assert_eq!(e.code.as_str(), "invalid_params");
        // An unknown terminal is the request's error, not a missing link.
        let p = FilesCheckParams {
            machine_id: m(),
            links: vec!["a.txt".into()],
            workspace_id: None,
            terminal_id: Some("t_nope".into()),
            conversation_id: None,
        };
        let e = t.files.check(p, false).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
    }

    #[tokio::test]
    async fn root_gone_and_unknown_workspace() {
        let t = setup().await;
        std::fs::rename(&t.root, t.root.with_file_name("moved")).unwrap();
        let e = t.list("", 1, None).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::RootGone);
        let bad = FileScope::Workspace {
            workspace_id: "w_nope".into(),
        };
        let e = t.read(bad, "a.txt", 0, 1, None, false).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
    }

    #[tokio::test]
    async fn watches_report_changes_and_end_with_the_root() {
        let t = setup().await;
        t.files.set_poll_interval(Duration::from_millis(20));
        let (r, q) = t
            .files
            .watch(
                FilesWatchParams {
                    machine_id: m(),
                    scope: t.scope(),
                    path: "a.txt".into(),
                },
                false,
                Arc::new(Notify::new()),
            )
            .await
            .unwrap();
        q.activate();
        assert_eq!(r.stat.as_ref().unwrap().size, 6);
        let next = || async {
            for _ in 0..300 {
                if let (Some(ev), _) = q.pop() {
                    let v: Value = serde_json::from_slice(&q.encode(&ev)).unwrap();
                    return v["params"].clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("no event")
        };
        std::fs::write(t.root.join("a.txt"), "hello world\n").unwrap();
        let ev = next().await;
        assert_eq!(ev["type"], FILES_CHANGED);
        assert_eq!(ev["data"]["stat"]["size"], 12);
        assert_eq!(ev["data"]["path"], "a.txt");
        std::fs::remove_file(t.root.join("a.txt")).unwrap();
        let ev = next().await;
        assert!(ev["data"].get("stat").is_none());
        std::fs::remove_dir_all(&t.root).unwrap();
        let ev = next().await;
        assert_eq!(ev["type"], "watch.closed");
        assert_eq!(ev["data"]["reason"], "root_gone");
    }
}
