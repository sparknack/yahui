//! `yahui files`: read-only file browsing (`files.*`).
//!
//! ```text
//! yahui files ls <machine> [--workspace W | --terminal T | --conversation C] [PATH] [--depth N] [--cursor C]
//! yahui files stat <machine> <scope> PATH [--revision R]
//! yahui files cat <machine> <scope> PATH [--offset N] [--max-bytes N] [--json]
//! yahui files resolve <machine> LINK [--workspace W] [--terminal T] [--conversation C]
//! yahui files watch <machine> <scope> PATH
//! yahui files stream <machine> <scope> PATH [--offset N] [--length N]
//! ```
//!
//! The scope is a workspace (id or label; paths relative to its root), a
//! terminal / conversation (a message link: absolute paths), or none of the
//! three (absolute paths on the machine, as a path field lists). `ls` prints
//! the `files.list` answer; `cat` writes the decoded text (or image bytes)
//! to stdout, reading 256 KiB chunks with the first chunk's revision, or
//! with `--json` one line per chunk without the content; `watch` prints one
//! JSON line per change until `--timeout` (0: forever); `stream` writes a
//! byte range of an audio or video file to stdout as `files.stream`
//! carries it (the revision from a `files.read` first), for measuring a
//! route. Errors print the business code (`yahui: not_found: …`) and exit 1.

use crate::print;
use base64::Engine as _;
use clap::{Args, Subcommand};
use serde_json::json;
use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;
use yahui_client::{Client, FileWatchEvent, FilesError};
use yahui_protocol::files::FileScope;
use yahui_protocol::{ConversationId, MachineId, TerminalId, WorkspaceId};

#[derive(Args, Clone)]
pub struct ScopeArgs {
    /// A workspace id or label: paths are relative to its root.
    #[arg(long, conflicts_with_all = ["terminal", "conversation"])]
    workspace: Option<String>,
    /// A terminal id: absolute paths of a link in its messages.
    #[arg(long)]
    terminal: Option<String>,
    /// A conversation id: absolute paths of a link in its messages.
    #[arg(long)]
    conversation: Option<String>,
}

#[derive(Subcommand)]
pub enum FilesCmd {
    /// List a directory (and its descendants to --depth).
    Ls {
        machine: String,
        #[command(flatten)]
        scope: ScopeArgs,
        #[arg(default_value = "")]
        path: String,
        #[arg(long)]
        depth: Option<u32>,
        #[arg(long)]
        cursor: Option<String>,
    },
    /// A path's kind, size, mtime and revision.
    Stat {
        machine: String,
        #[command(flatten)]
        scope: ScopeArgs,
        path: String,
        #[arg(long)]
        revision: Option<String>,
    },
    /// Print a file (text decoded, images as bytes).
    Cat {
        machine: String,
        #[command(flatten)]
        scope: ScopeArgs,
        path: String,
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// Stop after this many bytes of the file (default: to the end).
        #[arg(long)]
        max_bytes: Option<u64>,
        /// One JSON line per chunk (without the content).
        #[arg(long)]
        json: bool,
    },
    /// Resolve a link as written in a message.
    Resolve {
        machine: String,
        link: String,
        #[arg(long)]
        workspace: Option<String>,
        #[arg(long)]
        terminal: Option<String>,
        #[arg(long)]
        conversation: Option<String>,
    },
    /// Print a line per change of a file or directory.
    Watch {
        machine: String,
        #[command(flatten)]
        scope: ScopeArgs,
        #[arg(default_value = "")]
        path: String,
    },
    /// Write a byte range of an audio or video file (files.stream).
    Stream {
        machine: String,
        #[command(flatten)]
        scope: ScopeArgs,
        path: String,
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// Bytes to write (default: to the end).
        #[arg(long)]
        length: Option<u64>,
    },
}

impl FilesCmd {
    pub fn machine(&self) -> &str {
        match self {
            FilesCmd::Ls { machine, .. }
            | FilesCmd::Stat { machine, .. }
            | FilesCmd::Cat { machine, .. }
            | FilesCmd::Resolve { machine, .. }
            | FilesCmd::Watch { machine, .. }
            | FilesCmd::Stream { machine, .. } => machine,
        }
    }
}

fn fail(e: FilesError) -> String {
    match e.code() {
        Some(c) => format!("{c}: {e}"),
        None => e.to_string(),
    }
}

pub(crate) async fn workspace_id(
    client: &Client,
    m: &MachineId,
    w: &str,
    timeout: Duration,
) -> Result<WorkspaceId, String> {
    client.watch_catalog(m);
    let state = crate::catalog(client, m, timeout).await?;
    let id = state
        .workspaces()
        .find(|x| x.id.as_str() == w || x.label == w)
        .map(|x| x.id.clone())
        .ok_or_else(|| format!("no workspace {w}"))?;
    Ok(id)
}

async fn scope(
    client: &Client,
    m: &MachineId,
    s: &ScopeArgs,
    timeout: Duration,
) -> Result<FileScope, String> {
    match &s.workspace {
        Some(w) => Ok(FileScope::Workspace {
            workspace_id: workspace_id(client, m, w, timeout).await?,
        }),
        None => Ok(link_scope(s)),
    }
}

/// Without `--workspace`: absolute paths, of a link in the terminal's or
/// conversation's messages, or (neither given) any on the machine.
fn link_scope(s: &ScopeArgs) -> FileScope {
    FileScope::Link {
        terminal_id: s.terminal.as_deref().map(TerminalId::from),
        conversation_id: s.conversation.as_deref().map(ConversationId::from),
    }
}

pub async fn run(
    client: &Client,
    m: &MachineId,
    cmd: FilesCmd,
    timeout: Duration,
) -> Result<ExitCode, String> {
    // The route must be known before the first call.
    client
        .wait_for(timeout, |c| c.route_conn(m).map(|_| ()))
        .await
        .ok_or_else(|| format!("no route to machine {m}"))?;
    match cmd {
        FilesCmd::Ls {
            scope: s,
            path,
            depth,
            cursor,
            ..
        } => {
            let sc = scope(client, m, &s, timeout).await?;
            let r = client
                .files_list(m, &sc, &path, depth, cursor.as_deref())
                .await
                .map_err(fail)?;
            print(&serde_json::to_value(r).expect("serializes"));
        }
        FilesCmd::Stat {
            scope: s,
            path,
            revision,
            ..
        } => {
            let sc = scope(client, m, &s, timeout).await?;
            let r = client
                .files_stat(m, &sc, &path, revision.as_deref())
                .await
                .map_err(fail)?;
            print(&serde_json::to_value(r).expect("serializes"));
        }
        FilesCmd::Cat {
            scope: s,
            path,
            offset,
            max_bytes,
            json,
            ..
        } => {
            let sc = scope(client, m, &s, timeout).await?;
            let mut at = offset;
            let mut revision: Option<String> = None;
            let mut out = std::io::stdout().lock();
            loop {
                let want = max_bytes.map(|mx| (offset + mx).saturating_sub(at));
                if want == Some(0) {
                    break;
                }
                let want = want.map(|w| w.min(yahui_protocol::files::CHUNK_MAX_BYTES));
                let r = client
                    .files_read(m, &sc, &path, at, want, revision.as_deref())
                    .await
                    .map_err(fail)?;
                if json {
                    let mut v = serde_json::to_value(&r).expect("serializes");
                    let obj = v.as_object_mut().expect("object");
                    obj.remove("text");
                    obj.remove("data_base64");
                    print(&v);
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
        FilesCmd::Resolve {
            link,
            workspace,
            terminal,
            conversation,
            ..
        } => {
            let ws = match &workspace {
                Some(w) => Some(workspace_id(client, m, w, timeout).await?),
                None => None,
            };
            let t = terminal.as_deref().map(TerminalId::from);
            let c = conversation.as_deref().map(ConversationId::from);
            let r = client
                .files_resolve(m, &link, ws.as_ref(), t.as_ref(), c.as_ref())
                .await
                .map_err(fail)?;
            print(&serde_json::to_value(r).expect("serializes"));
        }
        FilesCmd::Watch { scope: s, path, .. } => {
            let sc = scope(client, m, &s, timeout).await?;
            let w = client.watch_file(m, &sc, &path);
            let mut rx = w.subscribe();
            let start = std::time::Instant::now();
            let deadline = tokio::time::Instant::now() + timeout;
            loop {
                let ev = tokio::select! {
                    e = rx.recv() => e,
                    _ = tokio::time::sleep_until(deadline), if !timeout.is_zero() => break,
                };
                match ev {
                    Ok(FileWatchEvent::Changed { root, stat }) => print(
                        &json!({"type": "changed", "at_ms": crate::at_ms(start), "root": root, "path": path, "stat": stat}),
                    ),
                    Ok(FileWatchEvent::Closed { reason }) => {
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
        FilesCmd::Stream {
            scope: s,
            path,
            offset,
            length,
            ..
        } => {
            let sc = scope(client, m, &s, timeout).await?;
            // The revision the stream is pinned to (a media file's read
            // carries no bytes).
            let meta = client
                .files_read(m, &sc, &path, 0, None, None)
                .await
                .map_err(fail)?;
            let st = client
                .files_stream(m, &sc, &path, &meta.revision, offset, length)
                .await
                .map_err(fail)?;
            let mut out = std::io::stdout().lock();
            while let Some(b) = st.next().await.map_err(fail)? {
                out.write_all(&b).map_err(|e| e.to_string())?;
            }
            out.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(clap::Parser)]
    struct Cli {
        #[command(subcommand)]
        cmd: FilesCmd,
    }

    fn ls_scope(args: &[&str]) -> ScopeArgs {
        match Cli::try_parse_from(args).unwrap().cmd {
            FilesCmd::Ls { scope, .. } => scope,
            _ => panic!("not ls"),
        }
    }

    /// `ls /abs/dir` without a scope flag lists an absolute path on the
    /// machine: a link scope that names no origin.
    #[test]
    fn ls_without_a_scope_flag_lists_an_absolute_path() {
        let s = ls_scope(&["t", "ls", "machine-a", "/Users/example/src"]);
        assert_eq!(
            link_scope(&s),
            FileScope::Link {
                terminal_id: None,
                conversation_id: None
            }
        );
        let s = ls_scope(&["t", "ls", "machine-a", "--terminal", "t_1", "/abs"]);
        assert_eq!(
            link_scope(&s),
            FileScope::Link {
                terminal_id: Some("t_1".into()),
                conversation_id: None
            }
        );
    }

    /// `stream` takes a range: from the start to the end unless told.
    #[test]
    fn stream_takes_an_offset_and_a_length() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).unwrap().cmd {
            FilesCmd::Stream {
                machine,
                path,
                offset,
                length,
                ..
            } => (machine, path, offset, length),
            _ => panic!("not stream"),
        };
        assert_eq!(
            parse(&["t", "stream", "machine-a", "--workspace", "w", "a.mp4"]),
            ("machine-a".into(), "a.mp4".into(), 0, None)
        );
        assert_eq!(
            parse(&[
                "t", "stream", "machine-a", "/abs/a.mp4", "--offset", "1024", "--length", "65536"
            ]),
            ("machine-a".into(), "/abs/a.mp4".into(), 1024, Some(65536))
        );
    }
}
