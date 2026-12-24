//! Google Antigravity CLI (`agy`, 1.5.18–1.5.30): the plain-text transcript agy
//! writes for every conversation, and the files that bind a process to it.
//!
//! Plain files and the screen are read, and from the binary store only
//! the error that ends a turn (`conversations/<id>.db`, see [`errors`]); no
//! daemon. Observed:
//!
//! - `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/
//!   transcript.jsonl` (the path agy's hook docs name as `transcriptPath`;
//!   long values cut, tool arguments as JSON strings) and, beside it,
//!   `transcript_full.jsonl` (the same records untruncated, arguments as
//!   JSON values). Both exist from the first prompt on; the full one is
//!   read.
//! - One record per **settled step** (no streaming): `step_index`, `source`
//!   (`USER_EXPLICIT`, `MODEL`, `SYSTEM`), `type` (`USER_INPUT`,
//!   `PLANNER_RESPONSE`, `GENERIC` = a tool result, `SYSTEM_MESSAGE`,
//!   `CHECKPOINT` = `/compact`, `ERROR_MESSAGE`), `status` (`DONE`,
//!   `RUNNING`, `ERROR`), `created_at` (UTC, seconds), then `content`,
//!   `thinking`, `tool_calls [{name, args}]`, `error`, `model`,
//!   `input_tokens`, `cache_read_tokens`, `output_tokens`.
//! - A tool call has **no id**: a response at step N with K calls is
//!   followed by their results at N+1 … N+K (paired by position). A call
//!   interrupted by Esc gets no result and its step number is skipped; a
//!   declined call's result is `ERROR` with "user denied permission".
//! - The prompt is wrapped: `<USER_REQUEST>…</USER_REQUEST>`, then
//!   `<ADDITIONAL_METADATA>` (local time) and, when a setting changed,
//!   `<USER_SETTINGS_CHANGE>` ("The user changed setting `X` from A to B.").
//! - A background task (a `run_command` still running when its wait ended,
//!   a `schedule` timer): its call's result is `RUNNING` with "task id:
//!   <conversation id>/task-N" (N: that result's step), never written
//!   again. What a task sends the model comes as a `SYSTEM_MESSAGE` record
//!   with no `sender` field; the text holds a `[Message] … sender=<task id>
//!   … content=…` header (observed 1.5.21, structure only; see `report`).
//! - `schedule` (observed 1.5.30): `DurationSeconds`, `Prompt` and an
//!   optional `TimerCondition`: `never` (the default), `any`, or the id of a
//!   running task or sub-agent of the conversation. A timer fires once: a
//!   message from its own task id whose text is its prompt. With a
//!   condition, a message from that sender (from any sender) before then
//!   cancels it, and nothing says so: no message of the timer's, its
//!   `RUNNING` result not rewritten. A timer is a schedule here, not a task.
//! - `manage_task` (observed 1.5.30): `Action` (`kill`, `status`) and
//!   `TaskId`. A kill of a running task: `Task "<id>" cancelled.`; of an
//!   ended one: `DONE` with `Task "<id>" is not running (status: <word>);
//!   nothing to kill.` (an older version: `ERROR`, the `error` `cannot kill
//!   task "<id>": task is not running (status: <word>)`). A status: lines
//!   `Task: <id>`, `Status: <word>`, `Log: …`. The only word seen is `DONE`,
//!   also for a timer cancelled by its condition and one stopped by a
//!   restart (see `not_running`). A command's own report can come seconds
//!   after a kill said it was not running (observed, the older version).
//! - agy quit and started again on the conversation: the next prompt is
//!   followed by a message from `system` saying every sub-agent and
//!   background task was stopped (observed 1.5.30). Tasks and timers pending
//!   at the quit never report.
//! - Images (observed 1.5.23): a step's `media: [{mime_type, uri}]`, each a
//!   copy agy keeps under the conversation's folder: a prompt's pasted
//!   images by absolute path (`.user_uploaded/uploaded_media_*`), a tool
//!   result's by `file://` URL (`.system_generated/logs/media/step_*`). No
//!   bytes in the record; see `media`.
//! - `presence/<id>.lock`: held open by the agy process for the
//!   conversation it shows **now** (from start, before the first prompt; it
//!   moves at once on `/new`, `/fork` and `/resume`); the lock file stays
//!   behind when the process ends, so only a held one counts.
//! - `cache/last_conversations.json` (agy's resume docs: working directory →
//!   its last conversation) and `history.jsonl` (`workspace`,
//!   `conversationId` per submitted prompt): the conversation's working
//!   directory.

pub mod errors;

use crate::content::{first_line, Render};
use crate::follower::{Format, Outcome};
use crate::projection::{Projection, Rec};
use crate::tools;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use yahui_protocol::agent::*;

pub const KIND: &str = "agy";

/// agy's app-data folder for the CLI.
pub fn app_dir(home: &Path) -> PathBuf {
    home.join(".gemini/antigravity-cli")
}

/// The transcript of conversation `id` (it may not exist yet).
pub fn transcript_path(home: &Path, id: &str) -> PathBuf {
    app_dir(home).join("brain").join(id).join(".system_generated/logs/transcript_full.jsonl")
}

/// The conversation id of a presence lock path (`…/presence/<uuid>.lock`)
/// under `presence`.
pub fn lock_id(path: &Path, presence: &Path) -> Option<String> {
    if path.parent()? != presence {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let id = name.strip_suffix(".lock")?;
    valid_uuid(id).then(|| id.to_owned())
}

pub fn valid_uuid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// The working directory of a conversation from agy's plain files:
/// `cache/last_conversations.json` (directory → last conversation), else the
/// last `history.jsonl` line naming it (at most the last 512 KiB read).
pub fn cwd_of(app: &Path, id: &str) -> Option<String> {
    if let Some(Value::Object(m)) = crate::binding::read_small_json(&app.join("cache/last_conversations.json"), 256 * 1024) {
        if let Some((dir, _)) = m.iter().find(|(_, v)| v.as_str() == Some(id)) {
            return Some(dir.clone());
        }
    }
    let bytes = std::fs::read(app.join("history.jsonl")).ok()?;
    let tail = &bytes[bytes.len().saturating_sub(512 * 1024)..];
    String::from_utf8_lossy(tail)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("conversationId").and_then(Value::as_str) == Some(id))
        .and_then(|v| v.get("workspace").and_then(Value::as_str).map(str::to_owned))
}

pub fn factory(path: &Path) -> Box<dyn Format> {
    // …/<app>/brain/<id>/.system_generated/logs/transcript_full.jsonl
    let id = path.ancestors().nth(3).and_then(|d| d.file_name()).and_then(|n| n.to_str()).map(str::to_owned);
    let app = path.ancestors().nth(5).map(Path::to_path_buf);
    let (cwd, db) = match (&app, &id) {
        (Some(a), Some(i)) if valid_uuid(i) => (cwd_of(a, i), Some(errors::db_path(a, i))),
        _ => (None, None),
    };
    Box::new(Agy { cwd, db, ..Agy::default() })
}

/// The text the user typed: the `<USER_REQUEST>` wrapper undone, agy's
/// metadata blocks after it left out. Without a wrapper, the text as is.
pub fn unwrap_request(s: &str) -> String {
    const OPEN: &str = "<USER_REQUEST>";
    const CLOSE: &str = "</USER_REQUEST>";
    let Some(rest) = s.strip_prefix(OPEN) else { return s.to_owned() };
    let Some(end) = rest.rfind(CLOSE) else { return s.to_owned() };
    let inner = &rest[..end];
    let inner = inner.strip_prefix('\n').unwrap_or(inner);
    inner.strip_suffix('\n').unwrap_or(inner).to_owned()
}

/// A settings change agy tells the model about (`<USER_SETTINGS_CHANGE>`):
/// (setting, from, to) of every "The user changed setting `X` from A to B."
pub fn settings_changes(s: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find("<USER_SETTINGS_CHANGE>") {
        let block = &rest[i + "<USER_SETTINGS_CHANGE>".len()..];
        let end = block.find("</USER_SETTINGS_CHANGE>").unwrap_or(block.len());
        for sent in block[..end].split("The user changed setting `").skip(1) {
            let Some((name, tail)) = sent.split_once("` from ") else { continue };
            let Some((from, to)) = tail.split_once(" to ") else { continue };
            let to = to.split(". ").next().unwrap_or(to).trim().trim_end_matches('.').to_owned();
            out.push((name.to_owned(), from.trim().to_owned(), to));
        }
        rest = &block[end..];
    }
    out
}

/// A tool result's text without agy's `Created At:` / `Completed At:`
/// header lines.
pub fn result_body(s: &str) -> &str {
    let mut rest = s;
    loop {
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let line = &rest[..line_end];
        if line.starts_with("Created At: ") || line.starts_with("Completed At: ") {
            rest = rest.get(line_end + 1..).unwrap_or("");
        } else {
            return rest;
        }
    }
}

fn header_time(s: &str, key: &str) -> Option<i64> {
    s.lines().take(8).find_map(|l| l.strip_prefix(key)).and_then(|t| local_secs(t.trim()))
}

/// `2026-11-27T15:40:26+08:00` as Unix seconds.
fn local_secs(t: &str) -> Option<i64> {
    let (date, rest) = t.split_once('T')?;
    let d: Vec<i64> = date.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [y, m, dd] = d.as_slice() else { return None };
    let (hms, off) = match rest.find(['+', '-']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest.trim_end_matches('Z'), "+00:00"),
    };
    let h: Vec<i64> = hms.split('.').next()?.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [hh, mm, ss] = h.as_slice() else { return None };
    let sign = if off.starts_with('-') { -1 } else { 1 };
    let o: Vec<i64> = off[1..].split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let off_s = sign * (o.first()? * 3600 + o.get(1).copied().unwrap_or(0) * 60);
    Some(crate::binding::days_from_civil(*y, *m, *dd) * 86_400 + hh * 3600 + mm * 60 + ss - off_s)
}

/// The exit code a `run_command` result states ("Command exited with code
/// N.").
fn exit_code(s: &str) -> Option<i64> {
    let i = s.find("exited with code ")?;
    let n: String = s[i + 17..].chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    n.parse().ok()
}

/// A message one of agy's background tasks sent the model, as the
/// transcript records it (observed 1.5.21, structure only): a
/// `SYSTEM_MESSAGE` record with no `sender` field whose `content` holds,
/// inside `<SYSTEM_MESSAGE>…</SYSTEM_MESSAGE>`, a header line
/// `[Message] timestamp=… sender=<task id> priority=… content=<text>`; the
/// text runs on to the closing tag.
struct Report<'a> {
    sender: &'a str,
    text: &'a str,
}

fn report(s: &str) -> Option<Report<'_>> {
    const HEAD: &str = "[Message] ";
    const TEXT: &str = " content=";
    let start = s.match_indices(HEAD).map(|(i, _)| i).find(|&i| i == 0 || s.as_bytes()[i - 1] == b'\n')?;
    let line = s[start..].lines().next().unwrap_or("");
    let fields = &line[..line.find(TEXT)?];
    let sender = fields.split(' ').find_map(|w| w.strip_prefix("sender=")).filter(|w| !w.is_empty())?;
    let text = &s[start + fields.len() + TEXT.len()..];
    let text = text.trim_end();
    let text = text.strip_suffix("</SYSTEM_MESSAGE>").unwrap_or(text).trim_end();
    Some(Report { sender, text })
}

/// How a report says its task ended, or `None` when it says no end.
/// Observed (1.5.21): `Task id "<id>" finished with result:` (then a line
/// `Command exited with code N.`) and `Task id "<id>" was canceled with
/// result:` end it; `Background command is still running …` does not, nor
/// does any other text. A finished report states its outcome by that line:
/// code 0 is `completed`, another code `failed`; without the line it says
/// the task finished and not how, so `ended` (03.03 §7.1; inferred, 03.04
/// R94: a command a signal ended still had the line, observed 1.5.31).
fn report_end(text: &str) -> Option<(TaskState, Option<i64>)> {
    let head = text.lines().next().unwrap_or("");
    if !(head.starts_with("Task id \"") && head.ends_with(" with result:")) {
        return None;
    }
    if head.ends_with("\" finished with result:") {
        let code = exit_code(text);
        let state = match code {
            Some(0) => TaskState::Completed,
            Some(_) => TaskState::Failed,
            None => TaskState::Ended,
        };
        return Some((state, code));
    }
    Some((TaskState::Stopped, None))
}

/// What agy's `system` message after a restart says (observed 1.5.30, the
/// marker only).
const RESTARTED: &str = "All your subagents and background tasks have been stopped";

/// The task a `manage_task` result (`text`: its content or its error) says
/// no longer runs (observed 1.5.30): a kill's `Task "<id>" is not running
/// (status: <word>)…` or an older version's error `cannot kill task
/// "<id>": task is not running (status: <word>)`, whatever the word (agy
/// says it is not running); the result of a `status` action (`status`)
/// with `Task: <id>` only with `Status: DONE` (another word may be a
/// running one). The word does not say how or when the task ended: `DONE`,
/// the only one seen, was given for a timer cancelled by its condition and
/// for one stopped by a restart alike. Only a timer is ended by it: a
/// command's own report can still follow (observed: seconds after such a
/// kill), and it says how the command ended.
fn not_running(text: &str, status: bool) -> Option<&str> {
    const NOT: &str = "is not running (status: ";
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
    let id = match text.find(NOT) {
        Some(i) => {
            let head = &text[..i];
            let close = head.rfind('"')?;
            let open = head[..close].rfind('"')?;
            &head[open + 1..close]
        }
        None if status => field("Task: ").filter(|_| field("Status: ") == Some("DONE"))?,
        None => return None,
    };
    Some(id).filter(|id| !id.is_empty())
}

/// A timer's words as a label: the first line, at most 120 characters.
fn short_line(s: &str) -> Option<String> {
    first_line(s).map(|l| l.chars().take(120).collect())
}

/// The images of a step (`media`, observed 1.5.23), in record order. The
/// bytes stay in the file the entry names: a block carries its `path` (the
/// page reads it where it may read that path, as any path image), never a
/// content reference. An entry whose `uri` names no local absolute path
/// (another scheme, a relative path, not a string) is a block without path
/// or content.
fn media(rec: &Rec) -> Vec<MediaBlock> {
    rec.get("/media")
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| MediaBlock {
            content: None,
            mime: m.get("mime_type").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
            name: None,
            width: None,
            height: None,
            path: m.get("uri").and_then(Value::as_str).and_then(media_path),
            size: None,
            attachment_id: None,
        })
        .collect()
}

/// A `media` uri as a local path: an absolute path as is, a `file://` URL
/// decoded.
fn media_path(uri: &str) -> Option<String> {
    let path = if uri.starts_with("file://") { crate::codex::path_of_file_url(uri) } else { uri.to_owned() };
    path.starts_with('/').then_some(path)
}

/// What a declined call's error says (observed 1.5.18: "permission check
/// failed … user denied permission …").
fn denied(err: &str) -> bool {
    err.contains("user denied permission") || err.contains("User declined")
}

#[derive(Default)]
pub struct Agy {
    cwd: Option<String>,
    /// Result step → (call item id, tool name, args), from each response's
    /// position (N+1 … N+K).
    by_step: HashMap<u64, (String, String, Value)>,
    /// Calls of the running turn still without a result, in order.
    pending: Vec<String>,
    last_step: Option<u64>,
    /// Usage of the current turn's responses (step → usage).
    usage: HashMap<u64, (TurnId, Usage)>,
    /// The conversation's database, for the error that ends a turn
    /// ([`errors`]).
    db: Option<PathBuf>,
    /// It has been looked at once.
    db_looked: bool,
    /// Its files when last read.
    db_stamp: Option<Vec<(u64, Option<std::time::SystemTime>)>>,
    /// Errors read from it (by [`errors::StepError::key`]), so each is
    /// taken once.
    seen_errors: HashSet<String>,
    /// Errors read and not yet placed, by step.
    pending_errors: BTreeMap<u64, errors::StepError>,
    /// Every `schedule` timer set, by agy's task id, with the sender whose
    /// message cancels it early (a task id, `any`, or none). Pending while
    /// in `live.schedules`; still known after, so a late message of its own
    /// is still its firing.
    timers: HashMap<String, Option<String>>,
    /// A position after the last record's items, and its time.
    last_pos: u64,
    last_at: Option<String>,
}

fn ts(rec: &Rec) -> Option<String> {
    rec.str("/created_at").map(str::to_owned)
}

/// The file's line where an edit call's target text begins (`args`: the
/// call's, or one chunk of a multi-replace): `StartLine` when
/// `StartLine`..`EndLine` spans exactly as many lines as the target (the
/// target lies in that range, so it starts at its first line). Any other
/// range, or none (a record without them), leaves it unknown.
fn target_start(args: &Value, target: &str) -> Option<u32> {
    let n = |k: &str| args.get(k).and_then(Value::as_u64);
    let (first, last) = (n("StartLine")?, n("EndLine")?);
    let lines = target.lines().count() as u64;
    (first >= 1 && lines >= 1 && last + 1 == first + lines).then_some(first).and_then(|f| u32::try_from(f).ok())
}

/// The file's line where an edit's one replacement starts, as its result
/// says it (observed 1.5.24, `edit_file`: "Made 1 replacement in <path>
/// starting at line N (+a/-b lines)."). Several replacements give no single
/// place.
fn replaced_at(body: &str) -> Option<u32> {
    let line = body.lines().find(|l| l.starts_with("Made 1 replacement in "))?;
    let (_, rest) = line.rsplit_once(" starting at line ")?;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok().filter(|n| *n >= 1)
}

/// The diff of a one-passage edit call (`edit_file`, `replace_file_content`):
/// numbered from `at` (where the result says the replacement starts), else
/// from where the call's own range pins the target, else without numbers.
fn replace_display(args: &Value, at: Option<u32>) -> Option<ToolDisplay> {
    let path = arg(args, PATH_KEYS).filter(|p| !p.is_empty())?;
    let old = arg(args, &["Target", "TargetContent", "old_string"])?;
    let new = arg(args, &["Replacement", "ReplacementContent", "new_string"])?;
    let (diff, added, removed) = tools::snippet_diff(path, old, new, at.or_else(|| target_start(args, old)));
    Some(ToolDisplay::Diff {
        files: vec![FileChange { path: path.to_owned(), op: FileOp::Modify, move_to: None, added: Some(added), removed: Some(removed), diff: Some(crate::content::bounded(&diff)) }],
    })
}

fn arg<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| args.get(*k).and_then(Value::as_str))
}

/// The compact transcript stores each argument as a JSON string: parse it
/// back (the full one has values).
fn norm_args(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| {
                    let x = match x {
                        Value::String(s) if s.starts_with(['"', '[', '{']) || s.parse::<f64>().is_ok() || s == "true" || s == "false" => {
                            serde_json::from_str(s).unwrap_or_else(|_| x.clone())
                        }
                        _ => x.clone(),
                    };
                    (k.clone(), x)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

const PATH_KEYS: &[&str] = &["Path", "AbsolutePath", "TargetFile", "FilePath", "File", "path", "file_path"];

/// Kind, display and summary of a call by its name and arguments (agy's
/// tool names: its hooks docs and the 1.5.18 transcripts).
fn tool_meta(name: &str, args: &Value) -> (ToolKind, Option<ToolDisplay>, Option<String>) {
    let s = |k: &[&str]| arg(args, k).map(str::to_owned);
    let summary = s(&["toolSummary"]);
    match name {
        "run_command" => {
            let command = s(&["CommandLine", "Command", "command"]).unwrap_or_default();
            (
                ToolKind::Execute,
                Some(ToolDisplay::Shell { command: command.clone(), cwd: s(&["Cwd", "cwd"]), description: summary, exit_code: None, task_id: None }),
                first_line(&command),
            )
        }
        "view_file" | "read_file" => {
            let path = s(PATH_KEYS).unwrap_or_default();
            let n = |k: &str| args.get(k).and_then(Value::as_u64).map(|v| v as u32);
            (
                ToolKind::Read,
                Some(ToolDisplay::Read { path: path.clone(), start_line: n("StartLine"), end_line: n("EndLine"), total_lines: None, media: None, entries: None }),
                Some(path),
            )
        }
        "list_dir" => {
            let path = s(&["DirectoryPath", "Path", "path"]).unwrap_or_default();
            (
                ToolKind::Search,
                Some(ToolDisplay::Search { mode: SearchMode::Files, pattern: None, root: Some(path.clone()), matches: None, files: None, truncated: None, hits: None }),
                Some(path),
            )
        }
        "find_by_name" => (
            ToolKind::Search,
            Some(ToolDisplay::Search { mode: SearchMode::Files, pattern: s(&["Pattern", "pattern"]), root: s(&["SearchDirectory", "SearchPath", "path"]), matches: None, files: None, truncated: None, hits: None }),
            s(&["Pattern", "pattern"]),
        ),
        "grep_search" => (
            ToolKind::Search,
            Some(ToolDisplay::Search { mode: SearchMode::Content, pattern: s(&["Query", "query", "Pattern"]), root: s(&["SearchPath", "path"]), matches: None, files: None, truncated: None, hits: None }),
            s(&["Query", "query", "Pattern"]),
        ),
        "search_web" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web { op: WebOp::Search, url: None, query: s(&["query", "Query"]), status_code: None, bytes: None, results: vec![] }),
            s(&["query", "Query"]),
        ),
        "read_url_content" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web { op: WebOp::Fetch, url: s(&["Url", "url"]), query: None, status_code: None, bytes: None, results: vec![] }),
            s(&["Url", "url"]),
        ),
        "write_file" | "write_to_file" => {
            let path = s(PATH_KEYS).unwrap_or_default();
            let content = s(&["Content", "CodeContent", "content"]).unwrap_or_default();
            let (diff, added, removed) = tools::replace_diff(&path, "", &content);
            let display = (!path.is_empty()).then(|| ToolDisplay::Diff {
                files: vec![FileChange { path: path.clone(), op: FileOp::Add, move_to: None, added: Some(added), removed: Some(removed), diff: Some(crate::content::bounded(&diff)) }],
            });
            (ToolKind::Edit, display, Some(path))
        }
        // The target is a passage of the file: numbered from the file's line only where the call pins it (the result may, later).
        "edit_file" | "replace_file_content" => (ToolKind::Edit, replace_display(args, None), s(PATH_KEYS).filter(|p| !p.is_empty())),
        "multi_replace_file_content" => {
            // One hunk per chunk, in the call's order, each numbered only where its own range pins its target.
            let path = s(PATH_KEYS).unwrap_or_default();
            let chunks: Vec<(&str, &str, Option<u32>)> = args
                .get("ReplacementChunks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    let old = arg(c, &["TargetContent", "Target"])?;
                    Some((old, arg(c, &["ReplacementContent", "Replacement"])?, target_start(c, old)))
                })
                .collect();
            let display = (!path.is_empty() && !chunks.is_empty()).then(|| {
                let (diff, added, removed) = tools::snippets_diff(&path, &chunks);
                ToolDisplay::Diff {
                    files: vec![FileChange { path: path.clone(), op: FileOp::Modify, move_to: None, added: Some(added), removed: Some(removed), diff: Some(crate::content::bounded(&diff)) }],
                }
            });
            (ToolKind::Edit, display, Some(path).filter(|p| !p.is_empty()))
        }
        "ask_question" => {
            let questions: Vec<Question> = args
                .get("questions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, q)| Question {
                    id: QuestionId::from(format!("q{i}")),
                    text: q.get("question").and_then(Value::as_str).unwrap_or("").to_owned(),
                    header: None,
                    options: q
                        .get("options")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .filter_map(|(j, o)| {
                            let label = o.as_str().or_else(|| o.get("label").and_then(Value::as_str))?;
                            Some(QuestionOption { id: OptionId::from(format!("q{i}.{j}")), label: label.to_owned(), description: None, preview: None })
                        })
                        .collect(),
                    multi_select: q.get("is_multi_select").and_then(Value::as_bool),
                    // agy's question dialog always offers "Write-in…".
                    allows_text: Some(true),
                    secret: None,
                    value_type: None,
                    secret_unknown: None,
                    required: None,
                })
                .collect();
            let summary = questions.first().map(|q| q.text.clone());
            (ToolKind::Other, Some(ToolDisplay::Question { questions, answers: vec![] }), summary)
        }
        "invoke_subagent" | "define_subagent" | "send_message" | "manage_subagents" => {
            (ToolKind::Agent, None, summary.or_else(|| s(&["Prompt", "prompt", "Task", "task", "Name", "name"]).as_deref().and_then(first_line)))
        }
        "manage_task" | "schedule" => (ToolKind::Other, None, summary),
        _ => match tools::mcp_display(name) {
            Some(d) => (ToolKind::Mcp, Some(d), summary),
            None => (ToolKind::Other, None, summary),
        },
    }
}

fn add_usage(acc: &mut Usage, u: &Usage) {
    let sum = |a: &mut Option<u64>, b: Option<u64>| {
        if let Some(b) = b {
            *a = Some(a.unwrap_or(0) + b);
        }
    };
    sum(&mut acc.input_tokens, u.input_tokens);
    sum(&mut acc.output_tokens, u.output_tokens);
    sum(&mut acc.cache_read_tokens, u.cache_read_tokens);
}

impl Agy {
    /// Ends the task with agy's id `task`, if it still runs, and the call
    /// that launched it. Returns that call (also for a task already ended).
    fn end_task(p: &mut Projection, task: &str, state: TaskState, code: Option<i64>, at: Option<&str>) -> Option<ItemId> {
        let (key, launched, running) = p.facts().tasks.iter().find(|(_, t)| t.id.as_str() == task).map(|(k, t)| (k.clone(), t.launched_by.clone(), !t.state.is_final()))?;
        if !running {
            return launched;
        }
        p.set_facts(|f| {
            if let Some(t) = f.tasks.get_mut(&key) {
                t.state = state.clone();
                t.ended_at = at.map(str::to_owned);
            }
        });
        if let Some(item) = &launched {
            p.tool(item, |tc| {
                if !tc.state.is_final() {
                    tc.state = match state {
                        TaskState::Completed => ToolState::Succeeded,
                        TaskState::Failed => ToolState::Failed,
                        TaskState::Interrupted => ToolState::Interrupted,
                        TaskState::Ended => ToolState::Indeterminate,
                        _ => ToolState::Cancelled,
                    };
                    tc.ended_at = at.map(str::to_owned);
                    if let (Some(ToolDisplay::Shell { exit_code: e, .. }), Some(c)) = (&mut tc.display, code) {
                        *e = Some(c);
                    }
                }
            });
        }
        launched
    }

    /// Ends the pending timer with agy's task id `id`, however it ended
    /// (fired, cancelled by its condition, killed, said not running, gone
    /// with agy's process): it leaves `live.schedules`. The call that set
    /// it returned long before.
    fn end_timer(p: &mut Projection, id: &str) {
        if p.facts().schedules.iter().any(|x| x.id == id) {
            p.set_facts(|f| f.schedules.retain(|x| x.id != id));
        }
    }

    /// Ends what agy's task id `id` names here: a task (as `state`, at `at`)
    /// or a timer.
    fn end_id(p: &mut Projection, id: &str, state: TaskState, at: Option<&str>) {
        Self::end_task(p, id, state, None, at);
        Self::end_timer(p, id);
    }

    /// agy's own text for the model (`SYSTEM_MESSAGE`). A message
    /// (`report`) from sender S first cancels every pending timer whose
    /// condition is S or `any`; then, by sender:
    /// - `system` saying every background task was stopped: agy was
    ///   restarted, and every running task and pending timer ended with the
    ///   process before, unseen (interrupted, no end time);
    /// - a timer: it fired. Between turns it wakes the model: a turn whose
    ///   origin is the schedule, labelled with the timer's prompt;
    /// - a task: a report in the `Task id "…" … with result:` form ends it
    ///   and is its `task_notice`; between turns it opens a turn whose
    ///   origin is the task. Other text ("still running") ends nothing.
    ///
    /// agy's other reminders are model context.
    fn system_message(&mut self, p: &mut Projection, rec: &Rec, step: u64, at: Option<&str>) -> Outcome {
        let Some(r) = report(rec.str("/content").unwrap_or("")) else {
            return Outcome::Hidden("model_context");
        };
        let waiting: Vec<String> = self
            .timers
            .iter()
            .filter(|(id, c)| id.as_str() != r.sender && c.as_deref().is_some_and(|c| c == r.sender || c == "any"))
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            Self::end_timer(p, &id);
        }
        if r.sender == "system" && r.text.contains(RESTARTED) {
            let running: Vec<String> = p.facts().tasks.values().filter(|t| !t.state.is_final()).map(|t| t.id.as_str().to_owned()).collect();
            let pending: Vec<String> = p.facts().schedules.iter().map(|x| x.id.clone()).collect();
            for id in running.iter().chain(&pending) {
                Self::end_id(p, id, TaskState::Interrupted, None);
            }
            return Outcome::Mapped;
        }
        if self.timers.contains_key(r.sender) {
            Self::end_timer(p, r.sender);
            if !Self::running(p) {
                p.begin_turn(format!("turn:{step}"), rec.pos(), at, TurnOriginKind::Schedule, None);
                let label = short_line(r.text);
                p.with_turn(|t| {
                    if let Some(o) = &mut t.origin {
                        o.label = label;
                    }
                });
            }
            return Outcome::Mapped;
        }
        let known = p.facts().tasks.values().any(|t| t.id.as_str() == r.sender);
        let Some((state, code)) = report_end(r.text) else {
            return Outcome::Hidden(if known { "task_progress" } else { "model_context" });
        };
        let launched = Self::end_task(p, r.sender, state.clone(), code, at);
        let id = format!("n:{step}");
        if !Self::running(p) {
            p.begin_turn(format!("turn:{step}"), rec.pos(), at, TurnOriginKind::BackgroundTask, Some(&id));
            p.with_turn(|t| {
                if let Some(o) = &mut t.origin {
                    o.task_id = Some(TaskId::from(r.sender));
                }
            });
        }
        // The line after the result header.
        let rest = r.text.split_once('\n').map_or("", |(_, x)| x);
        p.upsert(
            id,
            rec.pos(),
            at,
            ItemBody::TaskNotice(TaskNotice {
                task_id: TaskId::from(r.sender),
                state,
                title: None,
                launched_by: launched,
                duration_ms: None,
                summary: first_line(rest).map(|s| crate::content::bounded(&s)),
            }),
        );
        Outcome::Mapped
    }

    /// Reads the database's shown errors again when its files changed. A
    /// read that fails (busy, locked, not there) is tried at the next look.
    fn refresh_errors(&mut self) {
        self.db_looked = true;
        let Some(db) = &self.db else { return };
        let stamp = errors::stamp(db);
        if stamp.is_none() || stamp == self.db_stamp {
            return;
        }
        let Ok(found) = errors::read_errors(db) else { return };
        self.db_stamp = stamp;
        for e in found {
            if self.seen_errors.insert(e.key()) {
                self.pending_errors.insert(e.step, e);
            }
        }
    }

    /// Places the database's errors before step `before` (all, without
    /// one): each that comes after the last step read ends the turn running
    /// then; one at or before it was read too late to place and is left out.
    fn take_errors(&mut self, p: &mut Projection, before: Option<u64>) {
        let due: Vec<u64> = self.pending_errors.keys().copied().filter(|s| before.is_none_or(|b| *s < b)).collect();
        for step in due {
            let Some(e) = self.pending_errors.remove(&step) else { continue };
            if self.last_step.is_some_and(|l| step <= l) {
                continue;
            }
            let text = e.text().unwrap_or("error").to_owned();
            let at = self.last_at.clone();
            self.fail(p, format!("e:{step}"), self.last_pos, at.as_deref(), &text, e.error_code, &e.rpc_error_details);
            self.last_step = Some(step);
        }
    }

    /// An error that ends the running turn: an error notice, the turn
    /// failed with the error's category, its exact text and, for a usage
    /// limit, `live.limit` with the reset time (the quota's own time, else
    /// its delay counted from the turn's start: the error comes right after
    /// the request).
    #[allow(clippy::too_many_arguments)]
    fn fail(&mut self, p: &mut Projection, id: String, pos: u64, at: Option<&str>, text: &str, code: Option<u64>, details: &[String]) {
        let c = errors::classify(text, code, details);
        let limited = c.category == ErrorCategory::UsageLimit;
        let start = p.current_turn().filter(|t| t.state == TurnState::Running).and_then(|t| t.started_at.clone()).or_else(|| at.map(str::to_owned));
        let resets_at = c.resets_at.clone().or_else(|| c.reset_delay_ms.zip(start.as_deref()).and_then(|(ms, s)| crate::agents::rfc3339_plus_ms(s, ms)));
        let resets_at = resets_at.filter(|_| limited);
        let shown = c.provider_message.clone().or_else(|| first_line(text)).unwrap_or_else(|| "error".into());
        p.upsert(
            id,
            pos,
            at,
            ItemBody::Notice(Notice { text: shown.clone(), level: Some(NoticeLevel::Error), source_label: None, attempt: None, max_attempts: None, resets_at: resets_at.clone(), ephemeral: None }),
        );
        for id in std::mem::take(&mut self.pending) {
            p.tool(&id, |tc| {
                if !tc.state.is_final() {
                    tc.state = ToolState::Interrupted;
                }
            });
        }
        if let Some(cur) = p.current_turn_id().cloned() {
            p.turn_mut(&cur, |t| {
                if t.state == TurnState::Running {
                    t.state = TurnState::Ended;
                    t.outcome = Some(TurnOutcome::Failed);
                    t.ended_at = at.map(str::to_owned);
                    t.error = Some(TurnError { category: c.category.clone(), code: c.code.clone(), message: Some(crate::content::bounded(text)), retryable: None, resets_at: resets_at.clone() });
                }
            });
        }
        p.set_facts(|f| {
            f.retry = None;
            if limited {
                f.limit = Some(LimitState { window: None, resets_at: resets_at.clone(), continues_at: None, auto_continue: None, message: Some(shown.clone()), limit_type: c.reason.clone() });
            }
        });
    }

    fn running(p: &Projection) -> bool {
        p.current_turn().is_some_and(|t| t.state == TurnState::Running)
    }

    fn end_turn(p: &mut Projection, outcome: TurnOutcome, reason: &str, at: Option<&str>) {
        if p.facts().retry.is_some() {
            p.set_facts(|f| f.retry = None);
        }
        let Some(cur) = p.current_turn_id().cloned() else { return };
        p.turn_mut(&cur, |t| {
            if t.state == TurnState::Running {
                t.state = TurnState::Ended;
                t.outcome = Some(outcome.clone());
                t.end_reason = Some(reason.to_owned());
                t.ended_at = at.map(str::to_owned);
            }
        });
    }

    /// The running turn's calls without a result are interrupted (Esc writes
    /// nothing for them; only a skipped step number shows it).
    fn interrupt_pending(&mut self, p: &mut Projection, at: Option<&str>) {
        for id in std::mem::take(&mut self.pending) {
            p.tool(&id, |tc| {
                if !tc.state.is_final() {
                    tc.state = ToolState::Interrupted;
                }
            });
        }
        Self::end_turn(p, TurnOutcome::Interrupted, "interrupted", at);
    }

    /// Work after an ended turn (a model step with no prompt before it) runs
    /// in that turn again if it was ended by a denial, else in a turn of
    /// unknown origin.
    fn ensure_running(&mut self, p: &mut Projection, rec: &Rec, step: u64, at: Option<&str>) {
        if Self::running(p) {
            return;
        }
        let reopen = p.current_turn().is_some_and(|t| t.end_reason.as_deref() == Some("declined"));
        if reopen {
            p.with_turn(|t| {
                t.state = TurnState::Running;
                t.outcome = None;
                t.end_reason = None;
                t.ended_at = None;
            });
        } else {
            p.ensure_turn(format!("turn:{step}"), rec.pos(), at);
        }
    }

    fn setting(p: &mut Projection, rec: &Rec, at: Option<&str>, category: SettingCategory, value: &str, previous: Option<String>) {
        p.set_info(|i| {
            i.settings.retain(|s| s.category != category);
            i.settings.push(Setting { category: category.clone(), value: value.to_owned(), label: None, observed_at: at.map(str::to_owned) });
        });
        p.upsert(
            format!("cfg{}:{}", rec.offset, category.as_str()),
            rec.pos() + 1,
            at,
            ItemBody::ConfigChange(ConfigChange { category, value: value.to_owned(), previous, by: Some(ChangedBy::User), reason: None }),
        );
    }

    fn user(&mut self, p: &mut Projection, rec: &Rec, step: u64, at: Option<&str>) -> Outcome {
        let raw = rec.str("/content").unwrap_or("");
        let text = unwrap_request(raw);
        let item = format!("u:{step}");
        // An interruption skips a step number (observed 1.5.18): the
        // running turn ended there.
        let skipped = self.last_step.is_some_and(|l| step > l + 1);
        if Self::running(p) && (skipped || !self.pending.is_empty()) {
            self.interrupt_pending(p, at);
        }
        let mut blocks = Vec::new();
        if !text.is_empty() {
            blocks.push(Block::Text { body: p.body_text(rec, "/content", Render::AgyPrompt, &text, None) });
        }
        // Pasted images, in paste order. The record does not say where they
        // sat in the text: they follow it.
        blocks.extend(media(rec).into_iter().map(Block::Image));
        let delivery = if Self::running(p) { Some(Delivery::Steer) } else { None };
        if delivery.is_none() {
            p.begin_turn(format!("turn:{step}"), rec.pos(), at, TurnOriginKind::Prompt, Some(&item));
        }
        p.upsert(item, rec.pos(), at, ItemBody::UserMessage(UserMessage { blocks, delivery, command_id: None }));
        for (name, from, to) in settings_changes(raw) {
            let category = if name == "Model Selection" { SettingCategory::Model } else { SettingCategory::Other };
            // A model agy names with an empty string (a custom gateway
            // model, observed) says nothing.
            if to.is_empty() || to == "None" {
                continue;
            }
            let previous = Some(from).filter(|f| !f.is_empty() && f != "None");
            Self::setting(p, rec, at, category, &to, previous);
        }
        Outcome::Mapped
    }

    fn response(&mut self, p: &mut Projection, rec: &Rec, step: u64, at: Option<&str>) -> Outcome {
        self.ensure_running(p, rec, step, at);
        // The model answered: a retry is over, and so is a usage limit.
        if p.facts().retry.is_some() || p.facts().limit.is_some() {
            p.set_facts(|f| {
                f.retry = None;
                f.limit = None;
            });
        }
        let calls = rec.get("/tool_calls").as_array().cloned().unwrap_or_default();
        let mut any = false;
        if let Some(body) = p.body(rec, "/thinking", Render::Text) {
            p.upsert(format!("r:{step}"), rec.pos(), at, ItemBody::Reasoning(Reasoning { visibility: ReasoningVisibility::Full, body: Some(body), subject: None, duration_ms: None, tokens: None, streaming: None }));
            any = true;
        }
        if let Some(body) = p.body(rec, "/content", Render::Text) {
            let phase = if calls.is_empty() { MessagePhase::Answer } else { MessagePhase::Commentary };
            p.upsert(
                format!("m:{step}"),
                rec.pos() + 1,
                at,
                ItemBody::AssistantMessage(AssistantMessage { blocks: vec![Block::Text { body }], phase: Some(phase), model: None, ending: None, streaming: None, author: None, final_answer: None }),
            );
            any = true;
        }
        for (i, c) in calls.iter().enumerate() {
            let name = c.get("name").and_then(Value::as_str).unwrap_or("unknown").to_owned();
            let args = norm_args(c.get("args").unwrap_or(&Value::Null));
            let (kind, display, summary) = tool_meta(&name, &args);
            let id = format!("t:{step}.{i}");
            let input = p.body(rec, &format!("/tool_calls/{i}/args"), Render::Json);
            p.upsert(
                id.clone(),
                rec.pos() + 2 + i as u64,
                at,
                ItemBody::ToolCall(Box::new(ToolCall {
                    call_id: id.clone(),
                    name: name.clone(),
                    kind,
                    state: ToolState::Running,
                    title: None,
                    summary,
                    decision: None,
                    input,
                    output: None,
                    images: vec![],
                    error: None,
                    output_cleared: None,
                    display,
                    locations: vec![],
                    duration_ms: None,
                    requester: None,
                    started_at: at.map(str::to_owned),
                    ended_at: None,
                })),
            );
            self.by_step.insert(step + 1 + i as u64, (id.clone(), name, args));
            if !self.pending.contains(&id) {
                self.pending.push(id);
            }
            any = true;
        }
        // Usage of this step; the turn's total over its steps.
        let g = |k: &str| rec.get(k).as_u64();
        let u = Usage { input_tokens: g("/input_tokens"), output_tokens: g("/output_tokens"), cache_read_tokens: g("/cache_read_tokens"), ..Usage::default() };
        if let (Some(input), Some(turn)) = (u.input_tokens, p.current_turn_id().cloned()) {
            let used = input + u.cache_read_tokens.unwrap_or(0);
            p.set_info(|i| i.context.get_or_insert_with(ContextUsage::default).used_tokens = Some(used));
            self.usage.insert(step, (turn.clone(), u));
            let mut total = Usage::default();
            for (t, x) in self.usage.values() {
                if *t == turn {
                    add_usage(&mut total, x);
                }
            }
            p.turn_mut(&turn, |t| t.usage = Some(total.clone()));
        }
        // A response without calls is the turn's answer: the turn ends.
        if calls.is_empty() && self.pending.is_empty() {
            Self::end_turn(p, TurnOutcome::Completed, "answered", at);
        }
        if any {
            Outcome::Mapped
        } else {
            Outcome::Hidden("empty_response")
        }
    }

    fn result(&mut self, p: &mut Projection, rec: &Rec, step: u64, at: Option<&str>) -> Outcome {
        let paired = self.by_step.get(&step).cloned().or_else(|| {
            // Not where its position says: the oldest call still waiting.
            let id = self.pending.first()?.clone();
            self.by_step.values().find(|(i, _, _)| *i == id).cloned()
        });
        let Some((id, name, args)) = paired else {
            p.unsupported(rec, "GENERIC:unpaired", false);
            return Outcome::Unsupported("GENERIC:unpaired".into());
        };
        let status = rec.str("/status").unwrap_or("");
        let raw = rec.str("/content").unwrap_or("");
        let body = result_body(raw);
        let err = rec.str("/error");
        let declined = status == "ERROR" && err.is_some_and(denied);
        // A step cut off because agy quit with it open: "Step was canceled",
        // in the record once the conversation is resumed, whose screen then
        // says the turn was interrupted (1.6.3, observed for a question; for
        // other calls inferred). The turn stopped there.
        let canceled = body.trim_start().starts_with("Step was canceled");
        // A call agy moved to the background (`RUNNING` with "task id: …").
        // A `schedule` call's task is its timer, and the call itself has
        // returned (it "returns immediately", agy's description says).
        let task = (status == "RUNNING").then(|| body.lines().find_map(|l| l.split_once("task id: ").map(|(_, t)| t.trim().to_owned()))).flatten();
        let timer = name == "schedule" && task.is_some();
        let st = match status {
            "RUNNING" if !timer => ToolState::Running,
            "ERROR" if declined => ToolState::Rejected,
            "ERROR" => ToolState::Failed,
            // A question keeps its own ending (`Cancelled`, below).
            _ if canceled && name != "ask_question" => ToolState::Interrupted,
            _ => ToolState::Succeeded,
        };
        let output = (!body.trim().is_empty()).then(|| p.body_text(rec, "/content", Render::AgyResult, body, None));
        let started = header_time(raw, "Created At: ");
        let ended = header_time(raw, "Completed At: ");
        let dur = match (started, ended) {
            (Some(a), Some(b)) if b >= a => Some(((b - a) * 1000) as u64),
            _ => None,
        };
        let answers: Vec<RecordedAnswer> = if name == "ask_question" && st == ToolState::Succeeded {
            let qs: Vec<String> = args.get("questions").and_then(Value::as_array).into_iter().flatten().map(|q| q.get("question").and_then(Value::as_str).unwrap_or("").to_owned()).collect();
            body.lines()
                .filter_map(|l| {
                    let rest = l.strip_prefix('A')?;
                    let (n, a) = rest.split_once(": ")?;
                    let n: usize = n.parse().ok()?;
                    Some(RecordedAnswer { question_id: Some(QuestionId::from(format!("q{}", n.saturating_sub(1)))), question: qs.get(n.saturating_sub(1)).cloned(), answers: vec![a.to_owned()], secret: None })
                })
                .collect()
        } else {
            Vec::new()
        };
        // A question the user skipped (Esc: "A1: User Skipped", the turn goes
        // on) or whose step was cancelled (quit with it open: "Step was
        // canceled"), in agy's own words (1.6.3, observed). A skipped
        // question has no answer.
        const SKIPPED: &str = "User Skipped";
        let ending = (name == "ask_question" && st == ToolState::Succeeded)
            .then(|| {
                if canceled {
                    Some(RequestOutcome::Cancelled)
                } else {
                    (!answers.is_empty() && answers.iter().all(|a| a.answers == [SKIPPED])).then_some(RequestOutcome::Skipped)
                }
            })
            .flatten();
        let answers: Vec<RecordedAnswer> = answers.into_iter().filter(|a| a.answers != [SKIPPED]).collect();
        let ended_at = ended.map(crate::agents::rfc3339_from_unix).or_else(|| at.map(str::to_owned));
        // The images the result returned (a `read_file` of an image: the
        // text says "Showing binary file of type …", the image is `media`).
        let images = media(rec);
        // An edit's result that names the line its one replacement starts at
        // numbers the call's diff from there.
        let replaced = match (name.as_str(), &st) {
            ("edit_file" | "replace_file_content", ToolState::Succeeded) => replaced_at(body).and_then(|at| replace_display(&args, Some(at))),
            _ => None,
        };
        p.tool(&id, |tc| {
            tc.state = st.clone();
            tc.output = output.clone();
            tc.images = images.clone();
            tc.duration_ms = dur;
            if st.is_final() {
                tc.ended_at = ended_at.clone();
            }
            if st == ToolState::Failed {
                tc.error = err.and_then(first_line);
            }
            if declined {
                tc.decision = Some(Decision { outcome: RequestOutcome::Denied, label: None, text: None });
            }
            if let Some(outcome) = &ending {
                tc.decision = Some(Decision { outcome: outcome.clone(), label: None, text: None });
            }
            if let Some(d) = &replaced {
                tc.display = Some(d.clone());
            }
            match &mut tc.display {
                Some(ToolDisplay::Shell { exit_code: e, task_id: t, .. }) => {
                    *e = exit_code(body);
                    if let Some(id) = task.clone() {
                        *t = Some(TaskId::from(id));
                    }
                }
                Some(ToolDisplay::Question { answers: a, .. }) => *a = answers.clone(),
                Some(ToolDisplay::Read { media: m, .. }) if !images.is_empty() => *m = Some(ReadMedia::Image),
                _ => {}
            }
        });
        // A background task (a command still running when its wait ended:
        // `RUNNING` with "task id: …", never written again; observed 1.5.18)
        // does not hold the turn open: the model answers while it runs. It
        // is running work (a background task) until the task's own report
        // (`SYSTEM_MESSAGE`, see `system_message`), the model's kill of it
        // (below) or agy's restart notice ends it.
        if let (Some(tid), false) = (&task, timer) {
            let title = p.item(&id).and_then(|it| match &it.body {
                ItemBody::ToolCall(tc) => tc.summary.clone(),
                _ => None,
            });
            let item = ItemId::from(id.as_str());
            let started = at.map(str::to_owned);
            p.set_facts(|f| {
                f.tasks.entry(id.clone()).or_insert(Task {
                    id: TaskId::from(tid.as_str()),
                    kind: TaskKind::BackgroundShell,
                    state: TaskState::Running,
                    title,
                    agent: None,
                    model: None,
                    launched_by: Some(item),
                    parent_task_id: None,
                    child_conversation: None,
                    background: Some(true),
                    started_at: started,
                    ended_at: None,
                    duration_ms: None,
                    progress: None,
                    summary: None,
                    output: None,
                    last_event: None,
                });
            });
        }
        // A `schedule` timer is a pending wakeup, `live.schedules`, the
        // record's time plus `DurationSeconds` its time, until it ends
        // (`end_timer`: its message, its condition, a kill, a restart, a
        // `manage_task` saying it is not running, or its time well past).
        if let (Some(tid), true) = (&task, timer) {
            let secs = args.get("DurationSeconds").and_then(Value::as_u64);
            let next_at = secs.and_then(|d| {
                at.and_then(|t| crate::agents::rfc3339_plus_ms(t, d.saturating_mul(1000)))
                    .or_else(|| Some(crate::agents::rfc3339_from_unix(started?.saturating_add(i64::try_from(d).ok()?))))
            });
            let label = args.get("Prompt").and_then(Value::as_str).and_then(short_line).or_else(|| args.get("toolSummary").and_then(Value::as_str).and_then(short_line));
            let condition = args.get("TimerCondition").and_then(Value::as_str).filter(|c| !c.is_empty() && *c != "never").map(str::to_owned);
            self.timers.insert(tid.clone(), condition);
            let id = tid.clone();
            p.set_facts(|f| {
                f.schedules.retain(|x| x.id != id);
                f.schedules.push(Schedule { id, kind: ScheduleKind::Wakeup, label, next_at, recurring: Some(false), expression: None });
            });
        }
        // The model's `manage_task`: a result saying a timer is not running
        // (`not_running`) ends the timer, which never reports; a command
        // said so is left to its own report. A kill that went through
        // (observed 1.5.21: `Task "<id>" cancelled.`) stops the task or the
        // timer (a timer killed so sends no message).
        if name == "manage_task" {
            let action = args.get("Action").and_then(Value::as_str);
            if let Some(t) = not_running(body, action == Some("status")).or_else(|| err.and_then(|e| not_running(e, false))) {
                Self::end_timer(p, t);
            } else if st == ToolState::Succeeded && action == Some("kill") {
                if let Some(t) = args.get("TaskId").and_then(Value::as_str) {
                    Self::end_id(p, t, TaskState::Stopped, ended_at.as_deref());
                }
            }
        }
        if st.is_final() || task.is_some() {
            self.pending.retain(|x| *x != id);
        }
        // A declined call stops the turn ("Interrupted · What should
        // Antigravity CLI do instead?", observed 1.5.18); work that follows
        // after all runs in it again.
        if declined && self.pending.is_empty() {
            Self::end_turn(p, TurnOutcome::Interrupted, "declined", at);
        }
        // A step cut off by the quit: so was its turn.
        if canceled && self.pending.is_empty() {
            Self::end_turn(p, TurnOutcome::Interrupted, "cancelled", at);
        }
        Outcome::Merged
    }
}

impl Format for Agy {
    fn record(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        if let Some(c) = self.cwd.take() {
            p.set_info(|i| i.cwd = Some(c.clone()));
        }
        let Some(step) = rec.u64("/step_index") else {
            p.unsupported(rec, "record_without_step", false);
            return Outcome::Unsupported("record_without_step".into());
        };
        let ty = rec.str("/type").unwrap_or("").to_owned();
        let at = ts(rec);
        let at = at.as_deref();
        // The database's errors that came before this step end the turn
        // they belong to first (a prompt after a failed turn opens a new
        // one). It is looked at again before each prompt.
        if ty == "USER_INPUT" || !self.db_looked {
            self.refresh_errors();
        }
        self.take_errors(p, Some(step));
        if p.info().started_at.is_none() {
            let s = at.map(str::to_owned);
            p.set_info(|i| i.started_at = s.clone());
        }
        // A step written again (a background command's RUNNING line, then
        // its end) replaces the earlier one: item ids are the step's. A step
        // number reused by another kind of record is one more record (its
        // ids differ by kind). A rewrite of the file is the tail's to see.
        let out = match ty.as_str() {
            "USER_INPUT" => self.user(p, rec, step, at),
            "PLANNER_RESPONSE" => self.response(p, rec, step, at),
            "GENERIC" => self.result(p, rec, step, at),
            "SYSTEM_MESSAGE" => self.system_message(p, rec, step, at),
            "CHECKPOINT" => {
                let summary = p.body(rec, "/content", Render::Text);
                let g = |k: &str| rec.get(k).as_u64();
                p.upsert(
                    format!("k:{step}"),
                    rec.pos(),
                    at,
                    ItemBody::Compaction(Compaction {
                        state: CompactionState::Completed,
                        trigger: None,
                        tokens_before: None,
                        tokens_after: g("/output_tokens"),
                        duration_ms: None,
                        while_idle: None,
                        summary,
                        earlier: None,
                    }),
                );
                // `/compact` is typed as a prompt and ends with its checkpoint.
                if self.pending.is_empty() {
                    Self::end_turn(p, TurnOutcome::Completed, "compacted", at);
                }
                Outcome::Mapped
            }
            "ERROR_MESSAGE" => {
                self.ensure_running(p, rec, step, at);
                let text = rec.str("/error").or_else(|| rec.str("/content")).unwrap_or("").to_owned();
                // A retry agy makes by itself (observed 1.5.26, 1.5.27: "API
                // error (attempt N): …", up to eight, the turn going on): a
                // notice and `live.retry`. The error that ends the turn is
                // not in the transcript but in the database ([`errors`]).
                if let Some(attempt) = errors::retry_attempt(&text) {
                    let line = first_line(&text).unwrap_or_else(|| text.clone());
                    p.upsert(
                        format!("e:{step}"),
                        rec.pos(),
                        at,
                        ItemBody::Notice(Notice { text: line.clone(), level: Some(NoticeLevel::Warning), source_label: None, attempt: Some(attempt), max_attempts: None, resets_at: None, ephemeral: None }),
                    );
                    p.set_facts(|f| f.retry = Some(RetryState { attempt: Some(attempt), max_attempts: None, next_at: None, reason: Some(line) }));
                } else {
                    // Any other error step (not observed since 1.5.18) ends the turn.
                    let text = if text.trim().is_empty() { "error".to_owned() } else { text };
                    self.fail(p, format!("e:{step}"), rec.pos(), at, &text, None, &[]);
                }
                Outcome::Mapped
            }
            other => {
                let label = format!("step:{other}");
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        };
        self.last_step = Some(self.last_step.map_or(step, |l| l.max(step)));
        self.last_pos = self.last_pos.max((rec.offset + u64::from(rec.len)) * 256);
        if let Some(a) = at {
            self.last_at = Some(a.to_owned());
        }
        out
    }

    /// New errors in the database after the last step read end the turn
    /// running now; a usage limit whose reset time has passed is over; a
    /// timer well past its time is gone (as Claude Code's one-shot
    /// schedules: it fires only while agy runs).
    fn settle(&mut self, p: &mut Projection) {
        self.refresh_errors();
        self.take_errors(p, None);
        p.sync_schedules();
        let over = p
            .facts()
            .limit
            .as_ref()
            .and_then(|l| l.resets_at.as_deref())
            .and_then(crate::agents::unix_ms_from_rfc3339)
            .is_some_and(|t| t <= crate::codex::clock::unix_ms());
        if over {
            p.set_facts(|f| f.limit = None);
        }
    }

    fn label(&self, v: &Value) -> String {
        v.get("type").and_then(Value::as_str).unwrap_or("?").to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_the_request() {
        assert_eq!(unwrap_request("<USER_REQUEST>\nhi\nthere\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>"), "hi\nthere");
        assert_eq!(unwrap_request("plain"), "plain");
        assert_eq!(unwrap_request("<USER_REQUEST>\nno end"), "<USER_REQUEST>\nno end");
        // The user's own text may name the tag.
        assert_eq!(unwrap_request("<USER_REQUEST>\na </USER_REQUEST> b\n</USER_REQUEST>\n"), "a </USER_REQUEST> b");
    }

    #[test]
    fn reads_settings_changes() {
        let s = "<USER_REQUEST>\nx\n</USER_REQUEST>\n<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection` from A One to B Two. No need to comment on this change.\n</USER_SETTINGS_CHANGE>";
        assert_eq!(settings_changes(s), vec![("Model Selection".into(), "A One".into(), "B Two".into())]);
        let empty = "<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection` from None to . No need\n</USER_SETTINGS_CHANGE>";
        assert_eq!(settings_changes(empty), vec![("Model Selection".into(), "None".into(), "".into())]);
    }

    #[test]
    fn result_headers_and_times() {
        let r = "Created At: 2026-01-02T10:00:00+08:00\nCompleted At: 2026-01-02T10:00:03+08:00\nCommand exited with code 2.\n\nCommand output:\nx";
        assert_eq!(result_body(r), "Command exited with code 2.\n\nCommand output:\nx");
        assert_eq!(exit_code(r), Some(2));
        assert_eq!(header_time(r, "Completed At: ").unwrap() - header_time(r, "Created At: ").unwrap(), 3);
        assert_eq!(local_secs("1970-01-01T08:00:00+08:00"), Some(0));
        assert_eq!(local_secs("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn not_running_forms() {
        assert_eq!(not_running("Task \"c/task-4\" is not running (status: DONE); nothing to kill.", false), Some("c/task-4"));
        assert_eq!(not_running("cannot kill task \"c/task-4\": task is not running (status: DONE)", false), Some("c/task-4"));
        assert_eq!(not_running("Task: c/task-4\nStatus: DONE\nLog: x", true), Some("c/task-4"));
        assert_eq!(not_running("Task: c/task-4\nStatus: RUNNING\nLog: x", true), None);
        assert_eq!(not_running("Task: c/task-4\nStatus: DONE\nLog: x", false), None, "only a status result");
        assert_eq!(not_running("Task \"c/task-4\" cancelled.", false), None);
    }

    #[test]
    fn lock_ids() {
        let pres = Path::new("/h/.gemini/antigravity-cli/presence");
        assert_eq!(lock_id(&pres.join("00000000-0000-4000-8000-000000000001.lock"), pres).as_deref(), Some("00000000-0000-4000-8000-000000000001"));
        assert_eq!(lock_id(&pres.join("x.lock"), pres), None);
        assert_eq!(lock_id(Path::new("/elsewhere/00000000-0000-4000-8000-000000000001.lock"), pres), None);
    }
}
