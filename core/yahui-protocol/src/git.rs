//! The Git changes protocol: read-only status and diffs of a workspace's
//! checkout for the "Changes" tab of the right-side panel
//! (docs/01-overview/01.05-changes.md).
//!
//! Scope and root are those of the files protocol ([`crate::files`]): a
//! workspace scope, answers carry the [`FileRoot`]. Every answer also names
//! the comparison and the HEAD commit, so a client drops an answer for a
//! workspace or branch it no longer shows.
//!
//! Methods: `git.status` (the changed files of one comparison, the
//! repository's state and the counts of both comparisons), `git.diff` (the
//! unified patch of one file) and `git.watch` (a change notice: `git.changed`
//! whenever the status may have changed). The two sides of a file are read
//! with `files.read` and a [`FileVersion`] (chunked, decoded and limited like
//! any file).
//!
//! Nothing here writes to the repository: no stage, unstage, discard or
//! commit, ever.
//!
//! Errors are [`crate::ApiError`]s: `not_a_repository`, `git_unavailable`,
//! `git_failed`, and the files codes (`not_found`, `too_large`, `binary`,
//! `outside_root`, `root_gone`, `forbidden`, `target_stale`,
//! `resource_limit`, …).

use crate::files::FileRoot;
use crate::files::FileScope;
use crate::ids::{MachineId, Seq, WatchId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

pub use crate::version::{GIT, GIT_VERSION};

pub const GIT_STATUS: &str = "git.status";
pub const GIT_DIFF: &str = "git.diff";
pub const GIT_WATCH: &str = "git.watch";
/// `watch.event` type of a change notice (data: [`GitChanged`]).
pub const GIT_CHANGED: &str = "git.changed";

/// Every request method of the protocol.
pub const GIT_METHODS: [&str; 3] = [GIT_STATUS, GIT_DIFF, GIT_WATCH];

/// Changed files in one `git.status` answer (the rest: `truncated`).
pub const CHANGES_MAX: usize = 5000;
/// Largest unified patch of one file (the rest: `truncated`).
pub const PATCH_MAX_BYTES: u64 = 1024 * 1024;
/// Oldest `git` the source uses (porcelain v2, `--no-optional-locks`,
/// `%(upstream:remotename)`).
pub const GIT_MIN_VERSION: (u32, u32) = (2, 20);
/// Shortest interval between two status checks of a watched repository;
/// the source waits at least ten times as long as the last check took.
pub const GIT_POLL_MS: u64 = 2000;
/// Longest interval between two checks of a watched repository.
pub const GIT_POLL_MAX_MS: u64 = 60_000;
/// `git.watch` watches one connection may hold.
pub const GIT_WATCHES_MAX: usize = 16;
/// Untracked files up to this size get line counts (read on the source).
pub const UNTRACKED_COUNT_MAX: u64 = 1024 * 1024;

open_enum! {
    /// What a status compares.
    pub enum Comparison {
        /// Staged (index vs HEAD), unstaged (work tree vs index), untracked.
        Uncommitted => "uncommitted",
        /// Everything the branch changed: the work tree (untracked files
        /// included) vs the merge base of HEAD and the base branch.
        Branch => "branch",
    }
}

open_enum! {
    /// The group a changed file is listed in.
    pub enum Section {
        /// Unmerged paths of a merge, rebase, cherry-pick … (uncommitted).
        Conflicted => "conflicted",
        /// Index vs HEAD.
        Staged => "staged",
        /// Work tree vs index.
        Unstaged => "unstaged",
        /// Not tracked, not ignored.
        Untracked => "untracked",
        /// Work tree vs the merge base (the branch comparison).
        Branch => "branch",
    }
}

open_enum! {
    /// How a file changed.
    pub enum ChangeStatus {
        Added => "added",
        Modified => "modified",
        Deleted => "deleted",
        Renamed => "renamed",
        Copied => "copied",
        /// File ↔ symlink ↔ submodule.
        TypeChanged => "type_changed",
        /// Conflicted (unmerged).
        Unmerged => "unmerged",
        Untracked => "untracked",
    }
}

open_enum! {
    /// An operation in progress in the work tree.
    pub enum Operation {
        Merge => "merge",
        Rebase => "rebase",
        /// `git am` (a mailbox being applied).
        Am => "am",
        CherryPick => "cherry_pick",
        Revert => "revert",
        Bisect => "bisect",
    }
}

/// Which version of a file `files.read` (and a [`Side`]) means.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileVersion {
    /// The file on disk (the files protocol's plain read).
    #[default]
    Worktree,
    /// The staged version (stage 0 of the index).
    Index,
    /// The version in the HEAD commit.
    Head,
    /// The version in the merge base of HEAD and `base` (absent: the base
    /// the source detects, as in `git.status`).
    MergeBase {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    },
    /// The version in a commit (an object id or any revision naming a
    /// commit).
    Commit { commit: String },
}

impl FileVersion {
    pub fn is_worktree(&self) -> bool {
        matches!(self, FileVersion::Worktree)
    }
}

/// One side of a changed file: read it with `files.read {path, version}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Side {
    pub version: FileVersion,
    /// Relative to the root (the old path for the old side of a rename).
    pub path: String,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Relative to the root (lossy UTF-8 for names that are not UTF-8).
    pub path: String,
    /// Renames and copies: where it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub section: Section,
    pub status: ChangeStatus,
    /// Lines added and removed (absent for binary files, submodules,
    /// conflicted files and large untracked files).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletions: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// A submodule (gitlink): its sides are commits, not files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub submodule: bool,
    /// The size of the file in the work tree, when it exists there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// The old side (absent: added or untracked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<Side>,
    /// The new side (absent: deleted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<Side>,
}

/// The repository the root belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RepoState {
    /// The work tree's top directory (absolute).
    pub top_level: String,
    /// The root relative to `top_level` (`""`: the same; else ends with `/`).
    /// Paths in answers are relative to the root; only changes inside it
    /// are listed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// The HEAD commit (absent: no commit yet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The checked-out branch (absent: detached HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    /// The branch has no commit yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unborn: bool,
    /// The upstream branch (`origin/main`), when one is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Commits ahead of / behind the upstream (absent: no upstream, or it
    /// is gone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<Operation>,
    /// A linked work tree (`git worktree add`) of another repository.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub linked_worktree: bool,
    /// The repository is a submodule of another one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub submodule: bool,
    /// Sparse checkout: files outside the sparse set are not on disk and
    /// are not listed as deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sparse: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shallow: bool,
}

/// The base of the branch comparison.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BranchBase {
    /// The base the request named (absent: detected).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<String>,
    /// The base ref used (`refs/remotes/origin/main`, `refs/heads/main`, or
    /// the requested revision).
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<String>,
    /// The merge base of HEAD and the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_base: Option<String>,
    /// Why there is no merge base: `unborn` (no commit yet), `no_base` (none
    /// detected), `base_not_found` (the requested base does not resolve),
    /// `no_merge_base` (unrelated histories).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

/// Cheap counts of both comparisons (distinct paths).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangeCounts {
    /// Paths changed in any uncommitted section.
    pub uncommitted: u64,
    pub conflicted: u64,
    pub staged: u64,
    pub unstaged: u64,
    pub untracked: u64,
    /// Paths the branch changed (absent: no merge base, see `base`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<u64>,
}

/// `git.status` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatusParams {
    pub machine_id: MachineId,
    /// A workspace scope.
    pub scope: FileScope,
    /// Default: `uncommitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Comparison>,
    /// The branch comparison's base (a branch, a remote branch or any
    /// revision); absent: detected (the upstream's default branch, else
    /// `origin/HEAD`, else `main`, `master`, `origin/main`, `origin/master`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// `git.status` result. `files` lists the requested comparison, grouped by
/// section (conflicted, staged, unstaged, untracked; or branch) and sorted
/// by path inside a section; a file both staged and unstaged is listed in
/// both. `counts` covers both comparisons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatusResult {
    pub root: FileRoot,
    pub comparison: Comparison,
    pub repo: RepoState,
    /// Opaque; changes whenever the status may have changed (HEAD, index,
    /// refs, files in the work tree). `git.changed` carries the new one.
    pub stamp: String,
    pub base: BranchBase,
    pub counts: ChangeCounts,
    pub files: Vec<ChangedFile>,
    /// Entries of the comparison before the [`CHANGES_MAX`] cap.
    pub total: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

/// `git.diff` params: the unified patch of one listed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
    pub path: String,
    /// Renames and copies: the old path (as listed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub section: Section,
    /// The `branch` section: the merge base from the status answer
    /// (absent: detected again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_base: Option<String>,
}

/// `git.diff` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffResult {
    pub root: FileRoot,
    pub path: String,
    pub section: Section,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The patch as `git diff` prints it (paths relative to the top level,
    /// `a/` and `b/` prefixes), UTF-8 (invalid sequences replaced).
    pub patch: String,
    /// The patch's size in bytes before the cap.
    pub size: u64,
    /// Cut at [`PATCH_MAX_BYTES`] (on a line end).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// Git reports a binary change (no hunks).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
}

/// `git.watch` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWatchParams {
    pub machine_id: MachineId,
    pub scope: FileScope,
}

/// `git.watch` result: the stamp now; `git.changed` follows each change
/// (in `watch.event`, closed with `watch.close`). The watch ends with
/// `watch.closed {reason}`: `root_gone`, `target_stale`, `not_a_repository`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub root: FileRoot,
    pub stamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

/// `git.changed` data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitChanged {
    pub root: FileRoot,
    pub stamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_and_words_encode() {
        assert_eq!(
            serde_json::to_value(FileVersion::Head).unwrap(),
            json!({"kind": "head"})
        );
        assert_eq!(
            serde_json::to_value(FileVersion::MergeBase { base: None }).unwrap(),
            json!({"kind": "merge_base"})
        );
        let v: FileVersion =
            serde_json::from_value(json!({"kind": "commit", "commit": "abc1"})).unwrap();
        assert_eq!(
            v,
            FileVersion::Commit {
                commit: "abc1".into()
            }
        );
        let s: ChangeStatus = serde_json::from_value(json!("type_changed")).unwrap();
        assert_eq!(s, ChangeStatus::TypeChanged);
        let b = BranchBase {
            ref_name: Some("refs/heads/main".into()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(b).unwrap(),
            json!({"ref": "refs/heads/main"})
        );
    }
}
