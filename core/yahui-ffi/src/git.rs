//! Read-only Git changes for Swift (docs/01-overview/01.05-changes.md):
//! one-shot calls on [`YahuiClient`] (`git_status`, `git_diff`,
//! `files_read_version`, `git_read_side`), a change notice per workspace
//! ([`GitWatch`]) and the Changes cache per workspace ([`Changes`]) that
//! the Mac's Changes tab and the phone's sheet share.
//!
//! Words cross as strings: comparison `uncommitted` | `branch`; section
//! `conflicted` | `staged` | `unstaged` | `untracked` | `branch`; status
//! `added` | `modified` | `deleted` | `renamed` | `copied` | `type_changed`
//! | `unmerged` | `untracked`; operation `merge` | `rebase` | `am` |
//! `cherry_pick` | `revert` | `bisect`. Errors are `FfiError::Refused` with
//! the reason code (`not_a_repository`, `git_unavailable`, `git_failed`,
//! `not_found`, `binary`, `too_large`, …).

use crate::client::{Stop, YahuiClient};
use crate::error::FfiError;
use crate::files::{chunk, root, FileChunkRecord, FileRootRecord, FileScopeRecord};
use crate::rt::Rt;
use std::sync::Arc;
use tokio::sync::broadcast;
use yahui_client::{
    Changes as ClientChanges, ChangesEvent, FileDiff, FileLoad, GitWatch as ClientWatch,
    GitWatchEvent, SideContent, SideState,
};
use yahui_protocol::files::FileScope;
use yahui_protocol::git::{
    BranchBase, ChangeCounts, ChangedFile, Comparison, FileVersion, GitDiffResult, GitStatusResult,
    RepoState, Section, Side,
};
use yahui_protocol::MachineId;

/// Which version of a file to read.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FileVersionRecord {
    /// The file on disk.
    Worktree,
    /// The staged version.
    Index,
    /// The version in HEAD.
    Head,
    /// The version in the merge base of HEAD and `base` (none: detected).
    MergeBase { base: Option<String> },
    /// The version in a commit.
    Commit { commit: String },
}

impl From<&FileVersion> for FileVersionRecord {
    fn from(v: &FileVersion) -> Self {
        match v {
            FileVersion::Worktree => FileVersionRecord::Worktree,
            FileVersion::Index => FileVersionRecord::Index,
            FileVersion::Head => FileVersionRecord::Head,
            FileVersion::MergeBase { base } => FileVersionRecord::MergeBase { base: base.clone() },
            FileVersion::Commit { commit } => FileVersionRecord::Commit {
                commit: commit.clone(),
            },
        }
    }
}

impl From<&FileVersionRecord> for FileVersion {
    fn from(v: &FileVersionRecord) -> Self {
        match v {
            FileVersionRecord::Worktree => FileVersion::Worktree,
            FileVersionRecord::Index => FileVersion::Index,
            FileVersionRecord::Head => FileVersion::Head,
            FileVersionRecord::MergeBase { base } => FileVersion::MergeBase { base: base.clone() },
            FileVersionRecord::Commit { commit } => FileVersion::Commit {
                commit: commit.clone(),
            },
        }
    }
}

/// One side of a changed file: read it with `files_read_version(path,
/// version)` (or whole with `git_read_side`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct GitSideRecord {
    pub version: FileVersionRecord,
    pub path: String,
}

fn side(s: &Side) -> GitSideRecord {
    GitSideRecord {
        version: (&s.version).into(),
        path: s.path.clone(),
    }
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangedFileRecord {
    /// Relative to the root.
    pub path: String,
    /// Renames and copies: where it came from.
    pub old_path: Option<String>,
    pub section: String,
    pub status: String,
    /// Lines added / removed (none: binary, submodule, conflicted, large
    /// untracked).
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub binary: bool,
    pub submodule: bool,
    /// The file's size in the work tree, when it exists there.
    pub size: Option<u64>,
    /// None: added or untracked.
    pub old: Option<GitSideRecord>,
    /// None: deleted.
    pub new: Option<GitSideRecord>,
}

fn file(f: &ChangedFile) -> ChangedFileRecord {
    ChangedFileRecord {
        path: f.path.clone(),
        old_path: f.old_path.clone(),
        section: f.section.as_str().to_owned(),
        status: f.status.as_str().to_owned(),
        additions: f.additions,
        deletions: f.deletions,
        binary: f.binary,
        submodule: f.submodule,
        size: f.size,
        old: f.old.as_ref().map(side),
        new: f.new.as_ref().map(side),
    }
}

/// The repository the workspace's root belongs to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RepoStateRecord {
    pub top_level: String,
    /// The root relative to the top level (`""` or ending with `/`).
    pub prefix: String,
    /// None: no commit yet.
    pub head: Option<String>,
    /// None: detached HEAD.
    pub branch: Option<String>,
    pub detached: bool,
    pub unborn: bool,
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    /// An operation in progress: `merge`, `rebase`, `am`, `cherry_pick`,
    /// `revert`, `bisect`.
    pub operation: Option<String>,
    pub linked_worktree: bool,
    pub submodule: bool,
    pub sparse: bool,
    pub shallow: bool,
}

fn repo(r: &RepoState) -> RepoStateRecord {
    RepoStateRecord {
        top_level: r.top_level.clone(),
        prefix: r.prefix.clone(),
        head: r.head.clone(),
        branch: r.branch.clone(),
        detached: r.detached,
        unborn: r.unborn,
        upstream: r.upstream.clone(),
        ahead: r.ahead,
        behind: r.behind,
        operation: r.operation.as_ref().map(|o| o.as_str().to_owned()),
        linked_worktree: r.linked_worktree,
        submodule: r.submodule,
        sparse: r.sparse,
        shallow: r.shallow,
    }
}

/// The base of the branch comparison.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchBaseRecord {
    pub requested: Option<String>,
    /// The base ref used (`refs/remotes/origin/main`, `refs/heads/main`, …).
    pub ref_name: Option<String>,
    pub merge_base: Option<String>,
    /// Why there is none: `unborn`, `no_base`, `base_not_found`,
    /// `no_merge_base`.
    pub unavailable: Option<String>,
}

fn base(b: &BranchBase) -> BranchBaseRecord {
    BranchBaseRecord {
        requested: b.requested.clone(),
        ref_name: b.ref_name.clone(),
        merge_base: b.merge_base.clone(),
        unavailable: b.unavailable.clone(),
    }
}

/// Counts of both comparisons (distinct paths).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangeCountsRecord {
    pub uncommitted: u64,
    pub conflicted: u64,
    pub staged: u64,
    pub unstaged: u64,
    pub untracked: u64,
    /// None: no merge base (see `base.unavailable`).
    pub branch: Option<u64>,
}

fn counts(c: &ChangeCounts) -> ChangeCountsRecord {
    ChangeCountsRecord {
        uncommitted: c.uncommitted,
        conflicted: c.conflicted,
        staged: c.staged,
        unstaged: c.unstaged,
        untracked: c.untracked,
        branch: c.branch,
    }
}

/// `git_status`: the files of one comparison (grouped by section, sorted
/// by path), the repository's state and the counts of both comparisons.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GitStatusRecord {
    pub root: FileRootRecord,
    pub comparison: String,
    pub repo: RepoStateRecord,
    /// Changes whenever the status may have changed.
    pub stamp: String,
    pub base: BranchBaseRecord,
    pub counts: ChangeCountsRecord,
    pub files: Vec<ChangedFileRecord>,
    /// Entries before the 5,000 cap.
    pub total: u64,
    pub truncated: bool,
}

fn status(s: &GitStatusResult) -> GitStatusRecord {
    GitStatusRecord {
        root: root(&s.root),
        comparison: s.comparison.as_str().to_owned(),
        repo: repo(&s.repo),
        stamp: s.stamp.clone(),
        base: base(&s.base),
        counts: counts(&s.counts),
        files: s.files.iter().map(file).collect(),
        total: s.total,
        truncated: s.truncated,
    }
}

/// `git_diff`: one file's unified patch.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GitPatchRecord {
    pub root: FileRootRecord,
    pub path: String,
    pub section: String,
    pub head: Option<String>,
    pub patch: String,
    /// Bytes before the 1 MiB cap.
    pub size: u64,
    pub truncated: bool,
    pub binary: bool,
    pub replaced: bool,
}

fn patch(p: GitDiffResult) -> GitPatchRecord {
    GitPatchRecord {
        root: root(&p.root),
        path: p.path,
        section: p.section.as_str().to_owned(),
        head: p.head,
        patch: p.patch,
        size: p.size,
        truncated: p.truncated,
        binary: p.binary,
        replaced: p.replaced,
    }
}

/// A whole side of a file: text, or image bytes with `mime`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SideContentRecord {
    pub side: GitSideRecord,
    pub image: bool,
    pub text: Option<String>,
    pub data: Option<Vec<u8>>,
    pub mime: Option<String>,
    pub encoding: Option<String>,
    pub size: u64,
    pub revision: String,
    pub commit: Option<String>,
    pub replaced: bool,
}

fn content(c: &SideContent) -> SideContentRecord {
    SideContentRecord {
        side: side(&c.side),
        image: c.image,
        text: c.text.clone(),
        data: c.data.clone(),
        mime: c.mime.clone(),
        encoding: c.encoding.clone(),
        size: c.size,
        revision: c.revision.clone(),
        commit: c.commit.clone(),
        replaced: c.replaced,
    }
}

/// One side of an opened file in the cache.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SideStateRecord {
    /// The file has no such side (added: no old; deleted: no new).
    Absent,
    Loaded {
        content: SideContentRecord,
    },
    /// Not shown as text or image: `binary`, `too_large`, `not_found`,
    /// `not_regular_file` (a submodule), …
    Unavailable {
        code: String,
        message: String,
    },
}

fn side_state(s: &SideState) -> SideStateRecord {
    match s {
        SideState::Absent => SideStateRecord::Absent,
        SideState::Loaded(c) => SideStateRecord::Loaded {
            content: content(c),
        },
        SideState::Unavailable { code, message } => SideStateRecord::Unavailable {
            code: code.clone(),
            message: message.clone(),
        },
    }
}

/// Both sides of an opened file: give `old` and `new` to the merge view.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileDiffRecord {
    pub file: ChangedFileRecord,
    pub old: SideStateRecord,
    pub new: SideStateRecord,
    pub stamp: String,
}

fn diff(d: &FileDiff) -> FileDiffRecord {
    FileDiffRecord {
        file: file(&d.file),
        old: side_state(&d.old),
        new: side_state(&d.new),
        stamp: d.stamp.clone(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FileLoadRecord {
    Loading,
    Loaded {
        diff: FileDiffRecord,
    },
    /// The whole load failed (`no_route`, `runtime_offline`, …).
    Failed {
        code: String,
        message: String,
    },
}

fn load(l: &FileLoad) -> FileLoadRecord {
    match l {
        FileLoad::Loading => FileLoadRecord::Loading,
        FileLoad::Loaded(d) => FileLoadRecord::Loaded { diff: diff(d) },
        FileLoad::Failed { code, message } => FileLoadRecord::Failed {
            code: code.clone(),
            message: message.clone(),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ChangesEventRecord {
    /// A (new) status: read it with `status()`.
    Loaded,
    /// The status failed (`not_a_repository`, `git_unavailable`,
    /// `root_gone`, `no_route`, …).
    Failed { code: String, message: String },
    /// An opened file's sides were (re)loaded: read it with `file`.
    FileLoaded { section: String, path: String },
    FileFailed {
        section: String,
        path: String,
        code: String,
        message: String,
    },
    /// The root moved to another directory: every file was dropped.
    Reset,
    /// Events were missed: read `status()` and the open files again.
    Lagged { missed: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GitWatchEventRecord {
    /// The status stamp now (first after every (re)watch), then on each
    /// change.
    Changed {
        root: FileRootRecord,
        stamp: String,
        head: Option<String>,
    },
    /// Ended for good (`root_gone`, `target_stale`, `not_a_repository`, …).
    Closed {
        reason: String,
    },
    Lagged {
        missed: u64,
    },
}

fn watch_event(e: GitWatchEvent) -> GitWatchEventRecord {
    match e {
        GitWatchEvent::Changed {
            root: r,
            stamp,
            head,
        } => GitWatchEventRecord::Changed {
            root: root(&r),
            stamp,
            head,
        },
        GitWatchEvent::Closed { reason } => GitWatchEventRecord::Closed { reason },
    }
}

/// The change notice of a workspace's repository. `close()` (or releasing
/// it) ends it.
#[derive(uniffi::Object)]
pub struct GitWatch {
    rt: Arc<Rt>,
    watch: std::sync::Mutex<Option<ClientWatch>>,
    rx: tokio::sync::Mutex<broadcast::Receiver<GitWatchEvent>>,
    own: Stop,
    client_stop: Arc<Stop>,
}

impl Drop for GitWatch {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.watch.lock().unwrap().take();
    }
}

#[uniffi::export]
impl GitWatch {
    pub fn last(&self) -> Option<GitWatchEventRecord> {
        self.watch
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|w| w.last())
            .map(watch_event)
    }

    /// The next event; `None` once closed.
    pub async fn next(self: Arc<Self>) -> Option<GitWatchEventRecord> {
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
                    Err(broadcast::error::RecvError::Lagged(n)) => Some(GitWatchEventRecord::Lagged { missed: n }),
                    Err(broadcast::error::RecvError::Closed) => None,
                },
            }
        })
        .await
        .ok()
        .flatten()
    }

    pub fn close(&self) {
        self.own.stop();
        let _g = self.rt.handle().enter();
        self.watch.lock().unwrap().take();
    }
}

/// The Changes cache of one workspace (Mac Changes tab, phone sheet):
/// `load()` loads the status and watches the repository; `open` loads a
/// file's two sides; a change reloads the status and the files opened
/// most recently. Make a new one on a workspace switch; `close()` (or
/// releasing it) stops it.
#[derive(uniffi::Object)]
pub struct Changes {
    rt: Arc<Rt>,
    changes: std::sync::Mutex<Option<Arc<ClientChanges>>>,
    rx: tokio::sync::Mutex<broadcast::Receiver<ChangesEvent>>,
    own: Stop,
    client_stop: Arc<Stop>,
}

impl Drop for Changes {
    fn drop(&mut self) {
        let _g = self.rt.handle().enter();
        self.changes.lock().unwrap().take();
    }
}

impl Changes {
    fn with<R>(&self, f: impl FnOnce(&ClientChanges) -> R) -> Option<R> {
        let _g = self.rt.handle().enter();
        self.changes.lock().unwrap().as_ref().map(|c| f(c))
    }
}

#[uniffi::export]
impl Changes {
    /// The latest status snapshot.
    pub fn status(&self) -> Option<GitStatusRecord> {
        self.with(|c| c.status()).flatten().map(|s| status(&s))
    }

    /// Whether a status load is on its way.
    pub fn loading(&self) -> bool {
        self.with(|c| c.loading()).unwrap_or(false)
    }

    /// Loads the status (again) and watches the repository.
    pub fn load(&self) {
        self.with(|c| c.load());
    }

    /// `uncommitted` or `branch` (with an explicit base, or none:
    /// detected). The status loads again.
    pub fn set_comparison(&self, comparison: String, base: Option<String>) {
        self.with(|c| c.set_comparison(Comparison::from(comparison.as_str()), base));
    }

    /// An opened file as known now.
    pub fn file(&self, section: String, path: String) -> Option<FileLoadRecord> {
        self.with(|c| c.file(&Section::from(section.as_str()), &path))
            .flatten()
            .map(|l| load(&l))
    }

    /// The user opened a listed file: what is known now; its sides load
    /// (`FileLoaded` follows).
    pub fn open(&self, section: String, path: String) -> Option<FileLoadRecord> {
        self.with(|c| c.open(&Section::from(section.as_str()), &path))
            .flatten()
            .map(|l| load(&l))
    }

    /// Loads the first `count` listed text files (e.g. those on screen).
    pub fn prefetch(&self, count: u32) {
        self.with(|c| c.prefetch(count as usize));
    }

    /// A listed file's unified patch (capped at 1 MiB).
    pub async fn patch(
        self: Arc<Self>,
        section: String,
        path: String,
    ) -> Result<GitPatchRecord, FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let c = self.changes.lock().unwrap().clone();
            let Some(c) = c else {
                return Err(FfiError::Internal {
                    message: "closed".into(),
                });
            };
            Ok(patch(
                c.patch(&Section::from(section.as_str()), &path).await?,
            ))
        })
        .await?
    }

    /// The next event; `None` once closed.
    pub async fn next(self: Arc<Self>) -> Option<ChangesEventRecord> {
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
                    Ok(ChangesEvent::Loaded) => Some(ChangesEventRecord::Loaded),
                    Ok(ChangesEvent::Failed { code, message }) => Some(ChangesEventRecord::Failed { code, message }),
                    Ok(ChangesEvent::FileLoaded { section, path }) => Some(ChangesEventRecord::FileLoaded { section: section.as_str().to_owned(), path }),
                    Ok(ChangesEvent::FileFailed { section, path, code, message }) => Some(ChangesEventRecord::FileFailed { section: section.as_str().to_owned(), path, code, message }),
                    Ok(ChangesEvent::Reset) => Some(ChangesEventRecord::Reset),
                    Err(broadcast::error::RecvError::Lagged(n)) => Some(ChangesEventRecord::Lagged { missed: n }),
                    Err(broadcast::error::RecvError::Closed) => None,
                },
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Stops the cache; a pending `next` returns `None`.
    pub fn close(&self) {
        self.own.stop();
        let _g = self.rt.handle().enter();
        self.changes.lock().unwrap().take();
    }
}

#[uniffi::export]
impl YahuiClient {
    /// `git.status` of a workspace: `comparison` `uncommitted` (default) or
    /// `branch`; `base`: the branch comparison's base (none: detected).
    pub async fn git_status(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        comparison: Option<String>,
        base: Option<String>,
    ) -> Result<GitStatusRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move {
                let cmp = comparison.as_deref().map(Comparison::from);
                c.git_status(&m, &FileScope::from(&scope), cmp.as_ref(), base.as_deref())
                    .await
            })
            .await??;
        Ok(status(&r))
    }

    /// `git.diff`: the unified patch of a listed file (`section` as listed;
    /// `merge_base`: the branch section's merge base from the status).
    pub async fn git_diff(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
        old_path: Option<String>,
        section: String,
        merge_base: Option<String>,
    ) -> Result<GitPatchRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move {
                c.git_diff(
                    &m,
                    &FileScope::from(&scope),
                    &path,
                    old_path.as_deref(),
                    &Section::from(section.as_str()),
                    merge_base.as_deref(),
                )
                .await
            })
            .await??;
        Ok(patch(r))
    }

    /// One chunk of a version of a file (`files_read` with a version; none
    /// or `Worktree`: the file on disk). Pass the first chunk's `revision`
    /// with the later ones.
    pub async fn files_read_version(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        path: String,
        version: Option<FileVersionRecord>,
        offset: u64,
        max_bytes: Option<u64>,
        revision: Option<String>,
    ) -> Result<FileChunkRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move {
                let v = version.as_ref().map(FileVersion::from);
                c.files_read_version(
                    &m,
                    &FileScope::from(&scope),
                    &path,
                    v.as_ref(),
                    offset,
                    max_bytes,
                    revision.as_deref(),
                )
                .await
            })
            .await??;
        chunk(r)
    }

    /// A whole side of a changed file (every chunk; at most 10 MiB).
    pub async fn git_read_side(
        self: Arc<Self>,
        machine_id: String,
        scope: FileScopeRecord,
        side: GitSideRecord,
    ) -> Result<SideContentRecord, FfiError> {
        let m = MachineId::from(machine_id);
        let c = self.inner_client().clone();
        let rt = self.rt().clone();
        let r = rt
            .run(async move {
                let s = Side {
                    version: FileVersion::from(&side.version),
                    path: side.path,
                };
                c.read_side(&m, &FileScope::from(&scope), &s).await
            })
            .await??;
        Ok(content(&r))
    }

    /// Watches a workspace's repository (change notices).
    pub fn watch_git(&self, machine_id: String, scope: FileScopeRecord) -> Arc<GitWatch> {
        let _g = self.rt().handle().enter();
        let w = self
            .inner_client()
            .watch_git(&MachineId::from(machine_id), &FileScope::from(&scope));
        let rx = w.subscribe();
        Arc::new(GitWatch {
            rt: self.rt().clone(),
            watch: std::sync::Mutex::new(Some(w)),
            rx: tokio::sync::Mutex::new(rx),
            own: Stop::default(),
            client_stop: self.stop_latch(),
        })
    }

    /// The Changes cache of a workspace. Nothing loads before `load()`.
    pub fn changes(&self, machine_id: String, scope: FileScopeRecord) -> Arc<Changes> {
        let _g = self.rt().handle().enter();
        let c = self
            .inner_client()
            .changes(&MachineId::from(machine_id), &FileScope::from(&scope));
        let rx = c.subscribe();
        Arc::new(Changes {
            rt: self.rt().clone(),
            changes: std::sync::Mutex::new(Some(Arc::new(c))),
            rx: tokio::sync::Mutex::new(rx),
            own: Stop::default(),
            client_stop: self.stop_latch(),
        })
    }
}
