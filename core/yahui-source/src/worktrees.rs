//! Worktree facts every backend shares:
//!
//! - [`annotate_groups`]: the linked-worktree group of each workspace
//!   (`Workspace.worktree_group`), by Herdr's own rule;
//! - [`group_of`]: the members of the group a workspace leads, for the
//!   backends' `workspace.close {group}` / `workspace.move {group}`;
//! - [`enrich`]: `dirty`, `changes` and `last_commit_at` of `worktree.list`
//!   entries, read with local git by the source, bounded in time.
//!
//! Everything here works on whatever IDs the workspaces carry (backends call
//! it with native IDs).

use std::path::Path;
use std::time::{Duration, Instant};

use yahui_protocol::catalog::{Workspace, WorktreeGroup};
use yahui_protocol::command::WorktreeEntry;
use yahui_protocol::WorkspaceId;

/// The group `ws` leads, if it is a group parent: `(parent, members)` with
/// the members (linked worktrees of the same repository) in catalog order.
///
/// A group exists when `ws` is a main checkout (`is_linked_worktree: false`),
/// no *other* workspace is a main checkout of the same `repo_key`, and at
/// least one workspace is a linked worktree of it (Herdr
/// `client/shell/sidebar.rs` `workspace_close_is_group`).
pub fn group_of<'a>(workspaces: &'a [Workspace], ws: &str) -> Option<(&'a Workspace, Vec<&'a Workspace>)> {
    let parent = workspaces.iter().find(|w| w.id.as_str() == ws)?;
    let key = parent.worktree.as_ref().filter(|t| !t.is_linked_worktree)?.repo_key.as_str();
    let mut members = Vec::new();
    for w in workspaces {
        if w.id == parent.id {
            continue;
        }
        let Some(t) = w.worktree.as_ref().filter(|t| t.repo_key == key) else {
            continue;
        };
        if !t.is_linked_worktree {
            return None;
        }
        members.push(w);
    }
    (!members.is_empty()).then_some((parent, members))
}

/// Sets `worktree_group` on every workspace of one runtime (and clears it
/// where there is none). `close_closes_group`: the backend closes a group
/// parent's members with it when `workspace.close` has no `group`.
pub fn annotate_groups(workspaces: &mut [Workspace], close_closes_group: bool) {
    let mut groups: Vec<WorktreeGroup> = Vec::new();
    for w in workspaces.iter() {
        if let Some((p, members)) = group_of(workspaces, w.id.as_str()) {
            groups.push(WorktreeGroup {
                parent_workspace_id: p.id.clone(),
                member_workspace_ids: members.iter().map(|m| m.id.clone()).collect(),
                close_closes_group,
            });
        }
    }
    for w in workspaces.iter_mut() {
        w.worktree_group = groups
            .iter()
            .find(|g| g.parent_workspace_id == w.id || g.member_workspace_ids.contains(&w.id))
            .cloned();
    }
}

/// The block a group move or close acts on: the parent, then its members.
pub fn group_block(workspaces: &[Workspace], ws: &str) -> Option<Vec<WorkspaceId>> {
    let (p, members) = group_of(workspaces, ws)?;
    Some(std::iter::once(p.id.clone()).chain(members.iter().map(|m| m.id.clone())).collect())
}

// ---------------------------------------------------------------------------
// Checkout status

/// Longest a single checkout's git may take before its facts are unknown.
pub const PER_CHECKOUT: Duration = Duration::from_secs(2);
/// Longest the whole enrichment may take; what is not done by then is unknown.
pub const OVERALL: Duration = Duration::from_secs(4);
/// Checkouts read at the same time.
const PARALLEL: usize = 8;

/// What git says about one checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutStatus {
    /// Entries of `git status --porcelain`; `None`: unknown.
    pub changes: Option<u32>,
    /// HEAD's committer date, Unix seconds; `None`: unknown.
    pub last_commit: Option<i64>,
}

async fn git(dir: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(limit, cmd.output()).await.ok()?.ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Counts the entries of `git status --porcelain -z` output (a rename or
/// copy carries its source path as one more NUL-terminated field).
pub fn count_porcelain_z(out: &str) -> u32 {
    let mut n = 0;
    let mut fields = out.split('\0').filter(|f| !f.is_empty());
    while let Some(f) = fields.next() {
        n += 1;
        let x = f.as_bytes();
        if x.len() >= 2 && (matches!(x[0], b'R' | b'C') || matches!(x[1], b'R' | b'C')) {
            fields.next();
        }
    }
    n
}

/// Status of one checkout, each read within `limit` (read-only: no index
/// refresh is written, `core.fsmonitor` is off, as herdr-app's worktree mod
/// does). A missing folder is unknown.
pub async fn checkout_status(path: &str, bare: bool, limit: Duration) -> CheckoutStatus {
    let dir = Path::new(path);
    if !dir.is_dir() {
        return CheckoutStatus::default();
    }
    let started = Instant::now();
    let changes = if bare {
        None
    } else {
        git(
            dir,
            &["--no-optional-locks", "-c", "core.fsmonitor=false", "status", "--porcelain", "-z"],
            limit,
        )
        .await
        .map(|o| count_porcelain_z(&o))
    };
    let left = limit.saturating_sub(started.elapsed()).max(Duration::from_millis(200));
    let last_commit = git(dir, &["log", "-1", "--format=%ct", "HEAD"], left)
        .await
        .and_then(|o| o.trim().parse::<i64>().ok());
    CheckoutStatus { changes, last_commit }
}

fn rfc3339(secs: i64) -> Option<String> {
    let t = std::time::UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(secs).ok()?))?;
    Some(crate::time::format_rfc3339(t))
}

/// Fills `dirty`, `changes` and `last_commit_at` of entries that do not have
/// them yet. Prunable entries stay unknown; bare ones get only the commit
/// time. Bounded by [`PER_CHECKOUT`] per checkout and [`OVERALL`] in all.
pub async fn enrich(entries: &mut [WorktreeEntry]) {
    let deadline = tokio::time::Instant::now() + OVERALL;
    let todo: Vec<(usize, String, bool)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.prunable && (e.changes.is_none() || e.last_commit_at.is_none()))
        .map(|(i, e)| (i, e.path.clone(), e.bare))
        .collect();
    let mut set = tokio::task::JoinSet::new();
    let mut queue = todo.into_iter();
    let mut results: Vec<(usize, CheckoutStatus)> = Vec::new();
    loop {
        while set.len() < PARALLEL {
            let Some((i, path, bare)) = queue.next() else { break };
            set.spawn(async move { (i, checkout_status(&path, bare, PER_CHECKOUT).await) });
        }
        if set.is_empty() {
            break;
        }
        match tokio::time::timeout_at(deadline, set.join_next()).await {
            Ok(Some(Ok(r))) => results.push(r),
            Ok(Some(Err(_))) => {}
            Ok(None) => break,
            Err(_) => {
                set.abort_all();
                break;
            }
        }
    }
    for (i, st) in results {
        let e = &mut entries[i];
        if e.changes.is_none() {
            e.changes = st.changes;
            e.dirty = st.changes.map(|n| n > 0);
        }
        if e.last_commit_at.is_none() {
            e.last_commit_at = st.last_commit.and_then(rfc3339);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ws(id: &str, key: Option<(&str, bool)>) -> Workspace {
        serde_json::from_value(json!({
            "id": id, "runtime_id": "", "label": id, "order": 0, "active_tab_id": null,
            "worktree": key.map(|(k, linked)| json!({"repo_key": k, "repo_name": k,
                "checkout_path": format!("/{id}"), "is_linked_worktree": linked})),
            "branch": null, "revision": "0"
        }))
        .unwrap()
    }

    #[test]
    fn groups_follow_herdrs_rule() {
        let mut v = vec![
            ws("main", Some(("r", false))),
            ws("plain", None),
            ws("a", Some(("r", true))),
            ws("b", Some(("r", true))),
            ws("other", Some(("s", false))),
            ws("orphan", Some(("t", true))),
        ];
        annotate_groups(&mut v, true);
        let g = v[0].worktree_group.clone().unwrap();
        assert_eq!(g.parent_workspace_id.as_str(), "main");
        assert_eq!(g.member_workspace_ids, vec!["a".into(), "b".into()] as Vec<WorkspaceId>);
        assert!(g.close_closes_group);
        assert_eq!(v[2].worktree_group.as_ref(), Some(&g));
        assert_eq!(v[3].worktree_group.as_ref(), Some(&g));
        assert!(v[1].worktree_group.is_none());
        // A main checkout without open linked worktrees, and a linked one
        // without its main: no group.
        assert!(v[4].worktree_group.is_none());
        assert!(v[5].worktree_group.is_none());
        assert_eq!(group_block(&v, "main").unwrap().len(), 3);
        assert!(group_block(&v, "a").is_none());
        // A second main checkout of the same repository: no group (Herdr
        // closes and moves each one alone).
        v.push(ws("main2", Some(("r", false))));
        annotate_groups(&mut v, false);
        assert!(v.iter().all(|w| w.worktree_group.is_none()));
    }

    #[test]
    fn porcelain_counts_renames_once() {
        assert_eq!(count_porcelain_z(""), 0);
        assert_eq!(count_porcelain_z(" M a\0?? b c\0"), 2);
        assert_eq!(count_porcelain_z("R  new\0old\0 M x\0"), 2);
        assert_eq!(count_porcelain_z("RM n\0o\0"), 1);
    }

    fn sh(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
    }

    #[tokio::test]
    async fn status_of_clean_dirty_missing_and_bare_checkouts() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        sh(&repo, &["init", "-q"]);
        sh(&repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
        let wt = d.path().join("wt");
        sh(&repo, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
        std::fs::write(wt.join("new.txt"), "x").unwrap();
        std::fs::create_dir(wt.join("dir")).unwrap();
        std::fs::write(wt.join("dir/a"), "x").unwrap();
        std::fs::write(wt.join("dir/b"), "x").unwrap();
        let bare = d.path().join("bare.git");
        sh(d.path(), &["clone", "-q", "--bare", repo.to_str().unwrap(), bare.to_str().unwrap()]);
        let mut e = vec![
            WorktreeEntry { path: repo.display().to_string(), is_main: true, ..Default::default() },
            WorktreeEntry { path: wt.display().to_string(), is_linked: true, ..Default::default() },
            WorktreeEntry { path: d.path().join("gone").display().to_string(), is_linked: true, prunable: true, ..Default::default() },
            WorktreeEntry { path: bare.display().to_string(), is_main: true, bare: true, ..Default::default() },
        ];
        enrich(&mut e).await;
        assert_eq!((e[0].dirty, e[0].changes), (Some(false), Some(0)));
        // An untracked folder counts once.
        assert_eq!((e[1].dirty, e[1].changes), (Some(true), Some(2)));
        assert!(e[0].last_commit_at.as_deref().is_some_and(|t| t.ends_with('Z')), "{:?}", e[0]);
        assert_eq!(e[0].last_commit_at, e[1].last_commit_at);
        assert_eq!((e[2].dirty, e[2].changes, e[2].last_commit_at.clone()), (None, None, None));
        assert_eq!((e[3].dirty, e[3].changes), (None, None));
        assert!(e[3].last_commit_at.is_some());
    }

    #[tokio::test]
    async fn a_slow_checkout_is_unknown_not_guessed() {
        // A path that is not a repository: git fails, so unknown.
        let d = tempfile::tempdir().unwrap();
        let st = checkout_status(d.path().to_str().unwrap(), false, Duration::from_secs(2)).await;
        assert_eq!(st, CheckoutStatus::default());
        // A limit too short for any git run: unknown.
        let st = checkout_status(d.path().to_str().unwrap(), false, Duration::from_nanos(1)).await;
        assert_eq!(st.changes, None);
    }
}
