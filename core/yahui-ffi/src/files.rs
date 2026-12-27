//! Read-only file browsing for Swift (docs/01-overview/01.04-files.md):
//! one-shot calls on [`YahuiClient`] (`files_list`, `files_stat`,
//! `files_resolve`, `files_read`), the paths of a message (`path_candidates`,
//! `files_check`), a change notice per open file
//! ([`FileWatch`]) and a tree cache per root ([`FileTree`]).
//!
//! Reading a file is chunked: `files_read` returns one chunk (at most
//! 256 KiB of the file); Swift loops with `next_offset` and the first
//! chunk's `revision`, shows progress as `next_offset / size` and cancels
//! by not asking for the next chunk. Errors are `FfiError::Refused` with
//! the protocol's reason code (`not_found`, `deleted`, `binary`, …).
//!
//! An audio or video file (`kind: "media"`) is not read in chunks: the
//! player asks for byte ranges with `files_stream` ([`FileStream`]).

use crate::client::{Stop, YahuiClient};
use crate::error::FfiError;
use crate::rt::Rt;
use base64::Engine as _;
use std::sync::Arc;
use tokio::sync::broadcast;
use yahui_client::{
    FileStream as ClientStream, FileTree as ClientTree, FileWatch as ClientWatch, FileWatchEvent,
    FilesError, TreeEvent,
};
use yahui_protocol::files::{
    DirEntry, DirListing, FileRoot, FileScope, FileStat, FilesListResult, FilesReadResult,
    FilesResolveResult, FilesStatResult,
};
use yahui_protocol::{ConversationId, MachineId, TerminalId, WorkspaceId};

impl From<FilesError> for FfiError {
    fn from(e: FilesError) -> Self {
        match e {
            FilesError::NoRoute(m) => FfiError::NoRoute {
                machine_id: m.to_string(),
            },
            FilesError::Call(c) => c.into(),
            FilesError::Protocol(message) => FfiError::Internal { message },
        }
    }
}

/// Where a path lives: a workspace (paths relative to its root) or a
/// message link of a terminal/conversation (absolute paths).
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FileScopeRecord {
    Workspace {
        workspace_id: String,
    },
    Link {
        terminal_id: Option<String>,
        conversation_id: Option<String>,
    },
}

impl From<&FileScopeRecord> for FileScope {
    fn from(s: &FileScopeRecord) -> Self {
        match s {
            FileScopeRecord::Workspace { workspace_id } => FileScope::Workspace {
                workspace_id: WorkspaceId::from(workspace_id.as_str()),
            },
            FileScopeRecord::Link {
                terminal_id,
                conversation_id,
            } => FileScope::Link {
                terminal_id: terminal_id.as_deref().map(TerminalId::from),
                conversation_id: conversation_id.as_deref().map(ConversationId::from),
            },
        }
    }
}

impl From<&FileScope> for FileScopeRecord {
    fn from(s: &FileScope) -> Self {
        match s {
            FileScope::Workspace { workspace_id } => FileScopeRecord::Workspace {
                workspace_id: workspace_id.to_string(),
            },
            FileScope::Link {
                terminal_id,
                conversation_id,
            } => FileScopeRecord::Link {
                terminal_id: terminal_id.as_ref().map(|t| t.to_string()),
                conversation_id: conversation_id.as_ref().map(|c| c.to_string()),
            },
        }
    }
}

/// The root an answer is for; drop answers for a root no longer shown.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct FileRootRecord {
    pub scope: FileScopeRecord,
    /// A workspace's canonical directory.
    pub dir: Option<String>,
}

pub(crate) fn root(r: &FileRoot) -> FileRootRecord {
    FileRootRecord {
        scope: (&r.scope).into(),
        dir: r.dir.clone(),
    }
}

/// One directory entry. `kind`: `file`, `dir`, `symlink`, `other`;
/// `target_kind` (symlinks): `file`, `dir`, `other`, `missing`; `children`
/// (directories): `loaded`, `partial`, `not_loaded`, `skipped`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileEntryRecord {
    pub name: String,
    pub kind: String,
    pub target_kind: Option<String>,
    pub outside_root: bool,
    pub size: Option<u64>,
    pub mtime_ms: Option<i64>,
    pub hidden: bool,
    pub children: Option<String>,
}

fn entry(e: &DirEntry) -> FileEntryRecord {
    FileEntryRecord {
        name: e.name.clone(),
        kind: e.kind.as_str().to_owned(),
        target_kind: e.target_kind.as_ref().map(|k| k.as_str().to_owned()),
        outside_root: e.outside_root,
        size: e.size,
        mtime_ms: e.mtime_ms,
        hidden: e.hidden,
        children: e.children.as_ref().map(|c| c.as_str().to_owned()),
    }
}

/// One directory: entries loaded so far (dirs first, then by name).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DirRecord {
    /// Relative to the root (`""`: the root), or absolute (link scope).
    pub path: String,
    pub revision: String,
    pub entries: Vec<FileEntryRecord>,
    /// Entries in the whole directory.
    pub total: u64,
    /// More to load (`FileTree.load_more`, or `files_list` with it).
    pub next_cursor: Option<String>,
}

fn dir(d: &DirListing) -> DirRecord {
    DirRecord {
        path: d.path.clone(),
        revision: d.revision.clone(),
        entries: d.entries.iter().map(entry).collect(),
        total: d.total,
        next_cursor: d.next_cursor.clone(),
    }
}

fn node(d: &yahui_client::DirNode) -> DirRecord {
    DirRecord {
        path: d.path.clone(),
        revision: d.revision.clone(),
        entries: d.entries.iter().map(entry).collect(),
        total: d.total,
        next_cursor: d.next_cursor.clone(),
    }
}

/// `files_list`: the directory first, then its descendants.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DirListingRecord {
    pub root: FileRootRecord,
    pub dirs: Vec<DirRecord>,
}

/// A path's facts. `kind`: `file`, `dir`, `other`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileStatRecord {
    pub kind: String,
    pub size: u64,
    pub mtime_ms: Option<i64>,
    pub revision: String,
}

fn stat(s: &FileStat) -> FileStatRecord {
    FileStatRecord {
        kind: s.kind.as_str().to_owned(),
        size: s.size,
        mtime_ms: s.mtime_ms,
        revision: s.revision.clone(),
    }
}

/// `files_stat`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileStatResultRecord {
    pub root: FileRootRecord,
    pub path: String,
    pub stat: FileStatRecord,
}

/// `files_resolve`: open `scope` + `path`, at `line`/`column`.
/// A part of a message's text that may be a path (`path_candidates`):
/// `start` and `length` in UTF-16 units of the text given, and the link as
/// written there (with its `:line[:col]` suffix).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PathCandidateRecord {
    pub start: u32,
    pub length: u32,
    pub link: String,
}

/// A message's path that exists and that this device may open
/// (`files_check`): `kind` is `image`, `video`, `audio`, `text`, `other` or
/// `dir`; `size` in bytes (0 for a directory).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CheckedPathRecord {
    pub link: String,
    pub kind: String,
    pub size: u64,
}

/// The paths in a message's text, by the one rule of the client library
/// (`yahui_client::path_candidates`): an inline code span's whole content
/// (`code_span`), else the paths in a run of prose.
#[uniffi::export]
pub fn path_candidates(text: String, code_span: bool) -> Vec<PathCandidateRecord> {
    yahui_client::path_candidates(&text, code_span)
        .into_iter()
        .map(|c| PathCandidateRecord {
            start: c.start as u32,
            length: (c.end - c.start) as u32,
            link: c.link,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ResolvedLinkRecord {
    pub root: FileRootRecord,
    pub scope: FileScopeRecord,
    pub path: String,
    pub absolute: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub stat: FileStatRecord,
}

/// One chunk of a file. `kind`: `text` (decoded, in `text`), `image`
/// (bytes in `data`, `mime`) or `media` (audio or video: `mime` and `size`
/// only, `eof`; the bytes come through `files_stream`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileChunkRecord {
    pub root: FileRootRecord,
    pub path: String,
    pub kind: String,
    /// `utf-8`, `utf-16le`, `utf-16be`.
    pub encoding: Option<String>,
    pub mime: Option<String>,
    pub size: u64,
    pub mtime_ms: Option<i64>,
    /// Pass it with the next chunk.
    pub revision: String,
    pub offset: u64,
    pub next_offset: u64,
    pub eof: bool,
    pub text: Option<String>,
    /// Invalid sequences in this chunk were shown as U+FFFD.
    pub replaced: bool,
    pub data: Option<Vec<u8>>,
    /// The Git version read (`files_read_version`), if any.
    pub version: Option<crate::git::FileVersionRecord>,
    /// The commit a `head` / `merge_base` / `commit` version resolved to.
    pub commit: Option<String>,
    /// Image, on the chunk at offset 0: the size its header states, in
    /// pixels (both or neither; absent on later chunks).
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub(crate) fn chunk(r: FilesReadResult) -> Result<FileChunkRecord, FfiError> {
    let data = match &r.data_base64 {
        Some(b) => Some(
            base64::engine::general_purpose::STANDARD
                .decode(b)
                .map_err(|e| FfiError::Internal {
                    message: e.to_string(),
                })?,
        ),
        None => None,
    };
    Ok(FileChunkRecord {
        root: root(&r.root),
        path: r.path,
        kind: r.kind.as_str().to_owned(),
        encoding: r.encoding,
        mime: r.mime,
        size: r.size,
        mtime_ms: r.mtime_ms,
        revision: r.revision,
        offset: r.offset,
        next_offset: r.next_offset,
        eof: r.eof,
        text: r.text,
        replaced: r.replaced,
        data,
        version: r.version.as_ref().map(Into::into),
        commit: r.commit,
        width: r.width,
        height: r.height,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FileWatchEventRecord {
    /// The path's facts now (`None`: it does not exist); first after every
    /// (re)watch, then on each change.
    Changed {
        root: FileRootRecord,
        stat: Option<FileStatRecord>,
    },
    /// Ended for good (`root_gone`, `target_stale`, `forbidden`, …).
    Closed { reason: String },
    /// Events were missed: read `last()`.
    Lagged { missed: u64 },
}

fn watch_event(e: FileWatchEvent) -> FileWatchEventRecord {
    match e {
        FileWatchEvent::Changed { root: r, stat: s } => FileWatchEventRecord::Changed {
            root: root(&r),
            stat: s.as_ref().map(stat),
        },
        FileWatchEvent::Closed { reason } => FileWatchEventRecord::Closed { reason },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FileTreeEventRecord {
    /// These directories were (re)loaded: read them with `dir`.
    Loaded { paths: Vec<String> },
    /// Loading `path` failed (`code`: `not_found`, `permission_denied`,
    /// `root_gone`, `no_route`, …).
    Failed {
        path: String,
        code: String,
        message: String,
    },
    /// The root moved to another directory: everything is being reloaded.
    Reset,
    /// Events were missed: read the expanded directories again.
    Lagged { missed: u64 },
}

/// The change notice of one open file or directory. `close()` (or
/// releasing it) ends it.
#[derive(uniffi::Object)]
pub struct FileWatch {
    rt: Arc<Rt>,
    watch: std::sync::Mutex<Option<ClientWatch>>,
    rx: tokio::sync::Mutex<broadcast::Receiver<FileWatchEvent>>,
    own: Stop,
    client_stop: Arc<Stop>,
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.watch.lock().unwrap().take();
    }
}

#[uniffi::export]
impl FileWatch {
    /// The latest state, if any.
    pub fn last(&self) -> Option<FileWatchEventRecord> {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|w| w.last())
            .map(watch_event)
    }

    /// The next event; `None` once closed.
    pub async fn next(self: Arc<Self>) -> Option<FileWatchEventRecord> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut rx = self.rx.lock().await;
            if self.own.is_set() || self.client_stop.is_set() {
                return None;
            }
            tokio::select! {
                _ = self.own.wait() => None,
                _ = self.client_stop.wait() => None,
                r = rx.recv() => match r {
                    Ok(e) => Some(watch_event(e)),
                    Err(broadcast::error::RecvError::Lagged(n)) => Some(FileWatchEventRecord::Lagged { missed: n }),
                    Err(broadcast::error::RecvError::Closed) => None,
                },
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Ends the watch; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
        let _g = self.rt.handle().enter();
        self.watch.lock().unwrap().take();
    }
}

/// A tree cache of one root: directories known so far, `expand` answers
/// from the cache at once and prefetches the levels below, expanded
/// directories are watched and reloaded on change. Make a new one when
/// the shown root changes; `close()` (or releasing it) stops it.
#[derive(uniffi::Object)]
pub struct FileTree {
    rt: Arc<Rt>,
    tree: std::sync::Mutex<Option<Arc<ClientTree>>>,
    rx: tokio::sync::Mutex<broadcast::Receiver<TreeEvent>>,
    own: Stop,
    client_stop: Arc<Stop>,
}

impl Drop for FileTree {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.tree.lock().unwrap().take();
    }
}

impl FileTree {
    fn with<R>(&self, f: impl FnOnce(&ClientTree) -> R) -> Option<R> {
        let _g = self.rt.handle().enter();
        self.tree.lock().unwrap().as_ref().map(|t| f(t))
    }
}

#[uniffi::export]
impl FileTree {
    /// The root the latest answer was for.
    pub fn root(&self) -> Option<FileRootRecord> {
        self.with(|t| t.root()).flatten().map(|r| root(&r))
    }

    /// A directory as known now (`""`: the root).
    pub fn dir(&self, path: String) -> Option<DirRecord> {
        self.with(|t| t.dir(&path)).flatten().map(|d| node(&d))
    }

    /// Whether a load of `path` is on its way.
    pub fn loading(&self, path: String) -> bool {
        self.with(|t| t.loading(&path)).unwrap_or(false)
    }

    /// The user expanded `path`: what is known now; loads it and the
    /// levels below, and watches it (`Loaded` events follow).
    pub fn expand(&self, path: String) -> Option<DirRecord> {
        self.with(|t| t.expand(&path)).flatten().map(|d| node(&d))
    }

    /// The user collapsed `path` (its watch stops; entries stay cached).
    pub fn collapse(&self, path: String) {
        self.with(|t| t.collapse(&path));
    }

    /// Reloads the root and every expanded directory (e.g. on focus).
    pub fn refresh(&self) {
        self.with(|t| t.refresh());
    }

    /// Loads the next page of a large directory and returns it whole.
    pub async fn load_more(self: Arc<Self>, path: String) -> Result<Option<DirRecord>, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let t = self.tree.lock().unwrap().clone();
            let Some(t) = t else { return Ok(None) };
            Ok(t.load_more(&path).await?.map(|d| node(&d)))
        })
        .await?
    }

    /// The next event; `None` once closed.
    pub async fn next(self: Arc<Self>) -> Option<FileTreeEventRecord> {
        let rt = self.rt.clone();
        rt.run(async move {
            let mut rx = self.rx.lock().await;
            if self.own.is_set() || self.client_stop.is_set() {
                return None;
            }
            tokio::select! {
                _ = self.own.wait() => None,
                _ = self.client_stop.wait() => None,
                r = rx.recv() => match r {
                    Ok(TreeEvent::Loaded { paths }) => Some(FileTreeEventRecord::Loaded { paths }),
                    Ok(TreeEvent::Failed { path, code, message }) => Some(FileTreeEventRecord::Failed { path, code, message }),
                    Ok(TreeEvent::Reset) => Some(FileTreeEventRecord::Reset),
                    Err(broadcast::error::RecvError::Lagged(n)) => Some(FileTreeEventRecord::Lagged { missed: n }),
                    Err(broadcast::error::RecvError::Closed) => None,
                },
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Stops the tree; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
        let _g = self.rt.handle().enter();
        self.tree.lock().unwrap().take();
    }
}

/// One byte range of an audio or video file (`files_stream`), for the
/// system player. `next()` gives the bytes in order as they arrive; a route
/// that is cut or moves is followed by the library from the first byte not
/// given out yet. `cancel()` (or releasing it) ends the stream on the
/// machine. Nothing is kept on disk.
#[derive(uniffi::Object)]
pub struct FileStream {
    rt: Arc<Rt>,
    stream: ClientStream,
    client_stop: Arc<Stop>,
}

impl Drop for FileStream {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.stream.cancel();
    }
}

#[uniffi::export]
impl FileStream {
    /// What has arrived, in order, at most 256 KiB, waiting until something
    /// has; `None` once the whole range was given out, and after `cancel`.
    /// An error ends the stream: `Refused { code }` with
    /// `revision_conflict` (the file changed), `runtime_offline` (a cut
    /// that did not heal) or the machine's reason; `NoRoute`.
    pub async fn next(self: Arc<Self>) -> Result<Option<Vec<u8>>, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            if self.client_stop.is_set() {
                return Ok(None);
            }
            tokio::select! {
                _ = self.client_stop.wait() => Ok(None),
                r = self.stream.next() => r.map_err(FfiError::from),
            }
        })
        .await?
    }

    /// Ends the stream; a waiting `next` returns `None`.
    pub fn cancel(&self) {
        let _g = self.rt.handle().enter();
        self.stream.cancel();
    }
}

#[uniffi::export]
impl YahuiClient {
    /// `files.list`: `path` and its descendants to `depth` (default 3, 1:
    /// the directory alone), within an entry budget; `cursor`: the next
    /// page of `path` alone.
    pub async fn files_list(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
        depth: Option<u32>,
        cursor: Option<String>,
    ) -> Result<DirListingRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r: FilesListResult = rt
            .run(async move {
                c.files_list(
                    &m,
                    &FileScope::from(&scope),
                    &path,
                    depth,
                    cursor.as_deref(),
                )
                .await
            })
            .await??;
        Ok(DirListingRecord {
            root: root(&r.root),
            dirs: r.dirs.iter().map(dir).collect(),
        })
    }

    /// `files.stat`; with the `revision` seen before, a vanished path is
    /// `deleted` instead of `not_found`.
    pub async fn files_stat(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
        revision: Option<String>,
    ) -> Result<FileStatResultRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r: FilesStatResult = rt
            .run(async move {
                c.files_stat(&m, &FileScope::from(&scope), &path, revision.as_deref())
                    .await
            })
            .await??;
        Ok(FileStatResultRecord {
            root: root(&r.root),
            path: r.path,
            stat: stat(&r.stat),
        })
    }

    /// Which of a message's paths exist on its machine and may be opened
    /// from this device (`files.check` through the client's cache: a found
    /// path is kept, a missing one asked again on the next call). Never
    /// fails: a path not answered is not verified.
    pub async fn files_check(
        self: Arc<Self>,
        machine_id: String,
        links: Vec<String>,
        workspace_id: Option<String>,
        terminal_id: Option<String>,
        conversation_id: Option<String>,
    ) -> Vec<CheckedPathRecord> {
        let ctx = yahui_client::PathContext {
            machine: MachineId::from(machine_id),
            workspace: workspace_id.map(WorkspaceId::from),
            terminal: terminal_id.map(TerminalId::from),
            conversation: conversation_id.map(ConversationId::from),
        };
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        rt.run(async move { c.check_paths(&ctx, &links).await })
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|f| CheckedPathRecord {
                link: f.link,
                kind: f.kind.as_str().to_owned(),
                size: f.size,
            })
            .collect()
    }

    /// `files.resolve`: a link as written in a message (`path`,
    /// `path:line[:col]`, `path#L12`, `~/…`, `file://…`) of a terminal or
    /// conversation in a workspace.
    pub async fn files_resolve(
        self: Arc<Self>,
        machine_id: String,
        link: String,
        workspace_id: Option<String>,
        terminal_id: Option<String>,
        conversation_id: Option<String>,
    ) -> Result<ResolvedLinkRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r: FilesResolveResult = rt
            .run(async move {
                let w = workspace_id.map(WorkspaceId::from);
                let t = terminal_id.map(TerminalId::from);
                let cv = conversation_id.map(ConversationId::from);
                c.files_resolve(&m, &link, w.as_ref(), t.as_ref(), cv.as_ref())
                    .await
            })
            .await??;
        Ok(ResolvedLinkRecord {
            root: root(&r.root),
            scope: (&r.scope).into(),
            path: r.path,
            absolute: r.absolute,
            line: r.line,
            column: r.column,
            stat: stat(&r.stat),
        })
    }

    /// One chunk of a file (`max_bytes` at most and by default 256 KiB);
    /// pass the first chunk's `revision` with the later ones.
    pub async fn files_read(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
        offset: u64,
        max_bytes: Option<u64>,
        revision: Option<String>,
    ) -> Result<FileChunkRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move {
                c.files_read(
                    &m,
                    &FileScope::from(&scope),
                    &path,
                    offset,
                    max_bytes,
                    revision.as_deref(),
                )
                .await
            })
            .await??;
        chunk(r)
    }

    /// A byte range of a file `files_read` called `media`, at the
    /// `revision` that read gave: `offset` to `offset + length` (to the end
    /// without `length`; a length past the end stops at it). Returns once
    /// the machine has opened it. Errors: `Refused { code }` (`not_media`,
    /// `revision_conflict`, `forbidden`, `resource_limit` past 16 open
    /// streams of this client, `runtime_offline`, …) or `NoRoute` (no route
    /// within 10 s).
    pub async fn files_stream(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
        revision: String,
        offset: u64,
        length: Option<u64>,
    ) -> Result<Arc<FileStream>, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let stream = rt
            .run(async move {
                c.files_stream(
                    &m,
                    &FileScope::from(&scope),
                    &path,
                    &revision,
                    offset,
                    length,
                )
                .await
            })
            .await??;
        Ok(Arc::new(FileStream {
            rt: self.rt().clone(),
            stream,
            client_stop: self.stop_latch(),
        }))
    }

    /// Watches one open file or directory (change notices).
    pub fn watch_file(
        &self,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
    ) -> Arc<FileWatch> {
        let _g = self.rt().handle().enter();
        let w = self.inner_client().watch_file(
            &MachineId::from(machine_id),
            &FileScope::from(&scope),
            &path,
        );
        let rx = w.subscribe();
        Arc::new(FileWatch {
            rt: self.rt().clone(),
            watch: std::sync::Mutex::new(Some(w)),
            rx: tokio::sync::Mutex::new(rx),
            own: Stop::default(),
            client_stop: self.stop_latch(),
        })
    }

    /// A tree cache of one root. Nothing loads before the first `expand`:
    /// call `expand("")` to load the root (and two levels below).
    pub fn file_tree(&self, machine_id: String, scope: FileScopeRecord) -> Arc<FileTree> {
        let _g = self.rt().handle().enter();
        let t = self
            .inner_client()
            .file_tree(&MachineId::from(machine_id), &FileScope::from(&scope));
        let rx = t.subscribe();
        Arc::new(FileTree {
            rt: self.rt().clone(),
            tree: std::sync::Mutex::new(Some(Arc::new(t))),
            rx: tokio::sync::Mutex::new(rx),
            own: Stop::default(),
            client_stop: self.stop_latch(),
        })
    }
}
