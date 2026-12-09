//! `yahui git`: read-only Git changes of a workspace (`git.*`,
//! docs/01-overview/01.05-changes.md).
//!
//! ```text
//! yahui git status <machine> --workspace W [--branch] [--base REF]
//! yahui git diff <machine> --workspace W PATH --section S [--old-path P] [--merge-base C]
//! yahui git show-side <machine> --workspace W PATH --version V [--json]
//! yahui git watch <machine> --workspace W
//! ```
//!
//! `status` prints the `git.status` answer (uncommitted, or the branch
//! comparison with `--branch`); `diff` writes one file's unified patch to
//! stdout (`--json`: the answer); `show-side` writes one version of a file
//! (`worktree`, `index`, `head`, `merge-base[:BASE]`, or a commit) read in
//! 256 KiB chunks, or with `--json` one line per chunk without the content;
//! `watch` prints one JSON line per change notice until `--timeout` (0:
//! forever). Errors print the business code (`yahui: not_a_repository: …`)
//! and exit 1.

use crate::print;
use base64::Engine as _;
use clap::Subcommand;
use serde_json::json;
use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;
use yahui_client::{Client, FilesError, GitWatchEvent};
use yahui_protocol::files::FileScope;
use yahui_protocol::git::{Comparison, FileVersion, Section};
use yahui_protocol::MachineId;

#[derive(Subcommand)]
pub enum GitCmd {
    /// The changed files, the repository's state and the counts.
    Status {
        machine: String,
        /// A workspace id or label.
        #[arg(long)]
        workspace: String,
        /// The branch comparison (work tree vs the merge base).
        #[arg(long)]
        branch: bool,
        /// The branch comparison's base (default: detected).
        #[arg(long)]
        base: Option<String>,
    },
    /// The unified patch of one file.
    Diff {
        machine: String,
        #[arg(long)]
        workspace: String,
        path: String,
        /// conflicted, staged, unstaged, untracked or branch.
        #[arg(long)]
        section: String,
        #[arg(long)]
        old_path: Option<String>,
        /// The branch section: the merge base from the status.
        #[arg(long)]
        merge_base: Option<String>,
        /// The answer as JSON instead of the patch text.
        #[arg(long)]
        json: bool,
    },
    /// One version of a file: worktree, index, head, merge-base[:BASE] or
    /// a commit.
    ShowSide {
        machine: String,
        #[arg(long)]
        workspace: String,
        path: String,
        #[arg(long, default_value = "head")]
        version: String,
        /// One JSON line per chunk (without the content).
        #[arg(long)]
        json: bool,
    },
    /// Print a line per change notice of the repository.
    Watch {
        machine: String,
        #[arg(long)]
        workspace: String,
    },
}

impl GitCmd {
    pub fn machine(&self) -> &str {
        match self {
            GitCmd::Status { machine, .. }
            | GitCmd::Diff { machine, .. }
            | GitCmd::ShowSide { machine, .. }
            | GitCmd::Watch { machine, .. } => machine,
        }
    }
}

fn fail(e: FilesError) -> String {
    match e.code() {
        Some(c) => format!("{c}: {e}"),
        None => e.to_string(),
    }
}

/// `head`, `index`, `worktree`, `merge-base`, `merge-base:BASE`, or a
/// commit.
pub fn parse_version(v: &str) -> FileVersion {
    match v {
        "worktree" => FileVersion::Worktree,
        "index" => FileVersion::Index,
        "head" | "HEAD" => FileVersion::Head,
        "merge-base" | "merge_base" => FileVersion::MergeBase { base: None },
        v => match v
            .strip_prefix("merge-base:")
            .or_else(|| v.strip_prefix("merge_base:"))
        {
            Some(b) => FileVersion::MergeBase {
                base: Some(b.to_owned()),
            },
            None => FileVersion::Commit {
                commit: v.to_owned(),
            },
        },
    }
}

pub async fn run(
    client: &Client,
    m: &MachineId,
    cmd: GitCmd,
    timeout: Duration,
) -> Result<ExitCode, String> {
    client
        .wait_for(timeout, |c| c.route_conn(m).map(|_| ()))
        .await
        .ok_or_else(|| format!("no route to machine {m}"))?;
    let scope = |w: &str| {
        let w = w.to_owned();
        async move {
            Ok::<_, String>(FileScope::Workspace {
                workspace_id: crate::files::workspace_id(client, m, &w, timeout).await?,
            })
        }
    };
    match cmd {
        GitCmd::Status {
            workspace,
            branch,
            base,
            ..
        } => {
            let sc = scope(&workspace).await?;
            let c = if branch {
                Comparison::Branch
            } else {
                Comparison::Uncommitted
            };
            let r = client
                .git_status(m, &sc, Some(&c), base.as_deref())
                .await
                .map_err(fail)?;
            print(&serde_json::to_value(r).expect("serializes"));
        }
        GitCmd::Diff {
            workspace,
            path,
            section,
            old_path,
            merge_base,
            json,
            ..
        } => {
            let sc = scope(&workspace).await?;
            let r = client
                .git_diff(
                    m,
                    &sc,
                    &path,
                    old_path.as_deref(),
                    &Section::from(section.as_str()),
                    merge_base.as_deref(),
                )
                .await
                .map_err(fail)?;
            if json {
                print(&serde_json::to_value(r).expect("serializes"));
            } else {
                let mut out = std::io::stdout().lock();
                out.write_all(r.patch.as_bytes())
                    .and_then(|_| out.flush())
                    .map_err(|e| e.to_string())?;
            }
        }
        GitCmd::ShowSide {
            workspace,
            path,
            version,
            json,
            ..
        } => {
            let sc = scope(&workspace).await?;
            let v = parse_version(&version);
            let mut at = 0;
            let mut revision: Option<String> = None;
            let mut out = std::io::stdout().lock();
            loop {
                let r = client
                    .files_read_version(m, &sc, &path, Some(&v), at, None, revision.as_deref())
                    .await
                    .map_err(fail)?;
                if json {
                    let mut val = serde_json::to_value(&r).expect("serializes");
                    let obj = val.as_object_mut().expect("object");
                    obj.remove("text");
                    obj.remove("data_base64");
                    print(&val);
                } else {
                    if let Some(t) = &r.text {
                        out.write_all(t.as_bytes()).map_err(|e| e.to_string())?;
                    }
                    if let Some(b) = &r.data_base64 {
                        let bytes = base64::engine::general_purpose::STANDARD
                            .decode(b)
                            .map_err(|e| e.to_string())?;
                        out.write_all(&bytes).map_err(|e| e.to_string())?;
                    }
                }
                revision = Some(r.revision.clone());
                if r.eof || r.next_offset <= at {
                    break;
                }
                at = r.next_offset;
            }
            out.flush().map_err(|e| e.to_string())?;
        }
        GitCmd::Watch { workspace, .. } => {
            let sc = scope(&workspace).await?;
            let w = client.watch_git(m, &sc);
            let mut rx = w.subscribe();
            let start = std::time::Instant::now();
            let deadline = tokio::time::Instant::now() + timeout;
            loop {
                let ev = tokio::select! {
                    e = rx.recv() => e,
                    _ = tokio::time::sleep_until(deadline), if !timeout.is_zero() => break,
                };
                match ev {
                    Ok(GitWatchEvent::Changed { root, stamp, head }) => print(
                        &json!({"type": "changed", "at_ms": crate::at_ms(start), "root": root, "stamp": stamp, "head": head}),
                    ),
                    Ok(GitWatchEvent::Closed { reason }) => {
                        print(
                            &json!({"type": "closed", "at_ms": crate::at_ms(start), "reason": reason}),
                        );
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
