//! Codex rollout files (`$CODEX_HOME/sessions/YYYY/MM/DD/rollout-<ts>-<thread>.jsonl`).
//! Facts from Codex's source at `rust-v0.170.0` (rollout envelope,
//! `RolloutItem`, `ResponseItem`, persisted `EventMsg`, `TurnItem`).
//! Checked against a real Codex 0.170 session (code mode with paginated
//! items; constructed fixture in tests/readers.rs).
//!
//! What the model saw (`response_item` messages) and what the UI shows
//! (legacy `event_msg` or paginated `item_completed`) are written twice;
//! visible items come from the UI copy, tool calls from the response items
//! (they are written in both modes), reasoning from the response item (it
//! says when the content is encrypted).

use crate::content::{first_line, Render};
use crate::follower::{Child, Format, Outcome};
use crate::projection::{Projection, Rec};
use crate::tools;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use yahui_protocol::agent::*;

pub const KIND: &str = "codex";

const BOOKKEEPING: &[&str] = &[
    "world_state",
    "retained_context",
    "dynamic_tools_updated",
    "security_risk_score",
    "inter_agent_communication_metadata",
];

pub fn factory(path: &Path) -> Box<dyn Format> {
    Box::new(Codex::new(path))
}

pub struct Codex {
    /// `$CODEX_HOME/sessions` when the file sits in its date folders.
    sessions_root: Option<PathBuf>,
    tools: HashMap<String, String>,
    last_compaction: Option<ItemId>,
    /// The last token count reached the auto-compaction limit (`AUTO_COMPACT_PERCENT`)
    /// and neither the model nor a compaction record followed yet.
    compact_due: bool,
    /// While `compact_due`: when the last record was read (the turn silent since).
    quiet_since: Option<std::time::Instant>,
    settings_seen: bool,
    children: BTreeMap<String, Child>,
    wanted_children: Vec<(String, ItemId)>,
    /// Sub-agent threads and agent paths → the spawn call (the task's id).
    thread_task: HashMap<String, String>,
    path_task: HashMap<String, String>,
    /// Children whose rollout was not there yet (it appears when the
    /// child starts): looked for again, at most every `CHILD_RETRY`.
    retry_children: Vec<(String, ItemId, u32)>,
    retry_at: Option<std::time::Instant>,
    /// A sub-agent's rollout begins with its parent's context, copied
    /// (`session_meta.subagent_history_start_ordinal`): records before this
    /// ordinal are not the sub-agent's own and are hidden.
    inherited_until: Option<u64>,
    records: u64,
    /// Commands still running after their call returned ("Process running
    /// with session ID N"): session → the `exec_command` call.
    exec_sessions: HashMap<String, String>,
    /// `write_stdin` calls → the session they poll.
    stdin_session: HashMap<String, String>,
    /// The last `rate_limits.rate_limit_reached_type`, verbatim.
    limit_type: Option<String>,
    /// The last `!` command's row (command, call id, made from the history
    /// message): its paginated item and its history message are one row.
    shell_pending: Option<(String, String, bool)>,
    /// The header sizes of the `input_image` items, in order, of the last
    /// user `response_item` message: the model's copy of the user's images,
    /// written just before the user message that names them by path.
    user_images: Option<Vec<Option<(u32, u32)>>>,
    /// Between `EnteredReviewMode` and `ExitedReviewMode` (or the turn's end).
    in_review: bool,
}

/// The session of a command that is still running when its call returned
/// (`exec_command`, "Process running with session ID N": long running
/// commands return a session id, `write_stdin` continues).
fn running_session(text: &str) -> Option<String> {
    text.lines().take(8).find_map(|l| l.trim().strip_prefix("Process running with session ID ").map(|r| r.trim().to_owned())).filter(|s| !s.is_empty())
}

/// How often a sub-agent's rollout that was not found is looked for, and
/// how many times.
/// Codex compacts on its own once a response's tokens reach its limit: by
/// default 90% of the model's context window, while `model_context_window`
/// in `token_count` is the window Codex lets the model use (95% of it); so
/// about 94% of the window the record names (inferred).
const AUTO_COMPACT_PERCENT: u64 = 94;
/// How long the turn stays silent past the limit before "compacting" is said, and the
/// longest it is said without the compaction record.
const COMPACT_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
const COMPACT_BOUND: std::time::Duration = std::time::Duration::from_secs(180);

/// The clock the compaction guards read; tests move it forward on their own thread.
pub mod clock {
    use std::cell::Cell;
    use std::time::{Duration, Instant};
    thread_local!(static AHEAD: Cell<Duration> = const { Cell::new(Duration::ZERO) });
    thread_local!(static AT_MS: Cell<Option<i64>> = const { Cell::new(None) });
    pub fn now() -> Instant {
        Instant::now() + AHEAD.with(Cell::get)
    }
    /// Wall-clock milliseconds since the epoch, moved forward with `advance`
    /// (when a usage limit resets); the time `set_unix_ms` gave, if any.
    pub fn unix_ms() -> i64 {
        let ahead = AHEAD.with(Cell::get);
        match AT_MS.with(Cell::get) {
            Some(at) => at + ahead.as_millis() as i64,
            None => (std::time::SystemTime::now() + ahead).duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0),
        }
    }
    /// Tests only: this thread's clock runs `d` ahead from now on.
    #[doc(hidden)]
    pub fn advance(d: Duration) {
        AHEAD.with(|a| a.set(a.get() + d));
    }
    /// Tests only: this thread's wall clock stands at `ms` (milliseconds
    /// since the epoch) until `advance` moves it or it is set again: a
    /// recording read at its own time.
    #[doc(hidden)]
    pub fn set_unix_ms(ms: i64) {
        let ahead = AHEAD.with(Cell::get).as_millis() as i64;
        AT_MS.with(|a| a.set(Some(ms - ahead)));
    }
}
const CHILD_RETRY: std::time::Duration = std::time::Duration::from_secs(2);
const CHILD_TRIES: u32 = 30;

/// Codex's agent-message header ("Message Type: T\nTask name: N\nSender:
/// S\nPayload:\n<payload>", `InterAgentCommunication::to_model_input_item`
/// and the completion message) → (type, sender, payload); a text without
/// it is all payload.
fn split_agent_message(text: &str) -> (Option<String>, Option<String>, String) {
    let Some(rest) = text.strip_prefix("Message Type: ") else { return (None, None, text.to_owned()) };
    let (first, mut rest) = rest.split_once('\n').unwrap_or((rest, ""));
    let ty = Some(first.trim().to_owned());
    let mut sender = None;
    loop {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        if line.trim_end() == "Payload:" {
            return (ty, sender, after.to_owned());
        }
        if let Some(x) = line.strip_prefix("Sender: ") {
            sender = Some(x.trim().to_owned());
        } else if !line.starts_with("Task name: ") {
            return (ty, sender, rest.to_owned());
        }
        if after.is_empty() {
            return (ty, sender, String::new());
        }
        rest = after;
    }
}

/// Codex 0.172's answer to an asynchronous question, as the user message
/// it sends (observed; `async_question_reply.rs` at
/// `rust-v0.172.0`): `<send_user_message_question_reply>` + JSON
/// `[{"answer", "question", "questionItemId"}]` + the closing tag,
/// optionally after the IDE context prefix; the item id is the JSON text
/// `["request_user_input_async","<call id>",<index>]`. Returns (call id,
/// index, question, answer) per reply.
fn async_replies(text: &str) -> Option<Vec<(String, usize, String, String)>> {
    let mut t = text.trim();
    if t.starts_with("# Context from my IDE setup:\n") {
        t = t.rsplit_once("\n## My request for Codex:\n")?.1.trim();
    }
    let json = t.strip_prefix("<send_user_message_question_reply>")?.strip_suffix("</send_user_message_question_reply>")?;
    let v: Value = serde_json::from_str(json).ok()?;
    let list = match v {
        Value::Array(a) => a,
        o @ Value::Object(_) => vec![o],
        _ => return None,
    };
    let mut out = Vec::new();
    for r in list {
        let id: Value = serde_json::from_str(r.get("questionItemId")?.as_str()?).ok()?;
        let call = id.get(1)?.as_str()?.to_owned();
        let index = id.get(2)?.as_u64()? as usize;
        out.push((call, index, r.get("question")?.as_str()?.to_owned(), r.get("answer")?.as_str()?.to_owned()));
    }
    (!out.is_empty()).then_some(out)
}

/// A goal's status word as Codex writes it: lower-case single words
/// (`active`, `paused`, `blocked`, `complete`: observed 0.135–0.172), the
/// two-word ones snake_case in its goals database (`budget_limited`,
/// `usage_limited`: observed in `goals_1.sqlite`'s schema) and possibly
/// camelCase in JSON like its other fields (inferred): both are read.
fn goal_status(word: &str) -> GoalStatus {
    match word {
        "active" => GoalStatus::Active,
        "paused" => GoalStatus::Paused,
        "blocked" => GoalStatus::Blocked,
        "complete" | "completed" | "met" => GoalStatus::Met,
        "budget_limited" | "budgetLimited" => GoalStatus::BudgetLimited,
        "usage_limited" | "usageLimited" => GoalStatus::UsageLimited,
        "failed" => GoalStatus::Failed,
        other => GoalStatus::from(other),
    }
}

/// A goal object (`thread_goal_updated.goal`, or the `goal` of an
/// `update_goal` / `get_goal` result). Codex writes it camelCase
/// (`tokensUsed`, `timeUsedSeconds`, `tokenBudget`: observed 0.135–0.172);
/// the snake_case names of the earlier survey are read too.
fn goal_of(g: &Value, ts: Option<&str>) -> Goal {
    let num = |camel: &str, snake: &str| g.get(camel).or_else(|| g.get(snake)).and_then(Value::as_u64);
    Goal {
        status: g.get("status").and_then(Value::as_str).map(goal_status).unwrap_or(GoalStatus::Active),
        objective: g.get("objective").and_then(Value::as_str).map(str::to_owned),
        tokens_used: num("tokensUsed", "tokens_used"),
        token_budget: num("tokenBudget", "token_budget"),
        time_used_s: num("timeUsedSeconds", "time_used_seconds"),
        set_at: ts.map(str::to_owned),
    }
}

/// The goal a goal tool's result carries: `{"goal":{…,"status",…},…}` as
/// the whole output or one of its text parts (code mode: `exec` running
/// `tools.update_goal({status})`, its output parts "Script completed…" and
/// the JSON; observed 0.170 and 0.172). The model's `complete` and
/// `blocked` are written only here: no `thread_goal_updated` follows them.
fn goal_in_output(out: &Value) -> Option<Value> {
    let parts: Vec<&str> = match out {
        Value::String(s) => vec![s.as_str()],
        Value::Array(a) => a.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect(),
        _ => Vec::new(),
    };
    parts.into_iter().find_map(|t| {
        let t = t.trim();
        if !t.starts_with("{\"goal\"") {
            return None;
        }
        let mut v: Value = serde_json::from_str(t).ok()?;
        let g = v.get_mut("goal")?.take();
        (g.get("status").is_some_and(Value::is_string) && g.get("objective").is_some()).then_some(g)
    })
}

/// What a `<codex_internal_context source="user_goal">` message says the
/// user did with `/goal` (observed 0.170 and 0.172; the message is the only
/// record of the command, no `user_message` is written): the command's
/// arguments as typed, and whether it cleared the goal.
///
/// - `User set the goal: "<objective>"` (with `User set goal status:
///   "active".`): `/goal <objective>`
/// - `User set goal status: "paused".` alone: `/goal pause`; `"active"`
///   alone: `/goal resume`
/// - `User cleared the goal.`: `/goal clear` (a replaced goal writes this
///   and then a new set)
fn user_goal(text: &str) -> Option<(Option<String>, bool)> {
    let body = text.trim().strip_prefix("<codex_internal_context source=\"user_goal\">")?;
    let body = body.trim_end().strip_suffix("</codex_internal_context>").unwrap_or(body).trim();
    if body.starts_with("User cleared the goal") {
        return Some((Some("clear".into()), true));
    }
    if let Some(rest) = body.strip_prefix("User set the goal: \"") {
        // The objective runs to the last quote before the status line (it may hold quotes and lines).
        let end = rest.find("\"\nUser set goal status:").or_else(|| rest.rfind('"')).unwrap_or(rest.len());
        return Some((Some(rest[..end].to_owned()), false));
    }
    if let Some(rest) = body.strip_prefix("User set goal status: \"") {
        let word = rest.split('"').next().unwrap_or("");
        let args = match word {
            "paused" => "pause".to_owned(),
            "active" => "resume".to_owned(),
            w => w.to_owned(),
        };
        return Some((Some(args), false));
    }
    Some((None, false))
}

fn tool_item(id: &str) -> ItemId {
    ItemId::from(format!("t:{id}"))
}

/// A `!` command the user ran, as the history message Codex records for it
/// (public source `core/src/user_shell_command.rs`, `rust-v0.170.0`):
/// `<user_shell_command>`, `<command>` with the command, `<result>` with
/// "Exit code: N", "Duration: S seconds", "Output:" and the output.
struct UserShell {
    command: String,
    exit: Option<i64>,
    duration_ms: Option<u64>,
    output: Option<String>,
}

fn user_shell(text: &str) -> Option<UserShell> {
    let inner = text.trim().strip_prefix("<user_shell_command>")?.strip_suffix("</user_shell_command>")?;
    let a = inner.find("<command>")? + "<command>".len();
    let b = inner[a..].find("</command>")? + a;
    let command = inner[a..b].trim().to_owned();
    if command.is_empty() {
        return None;
    }
    let result = inner[b..].find("<result>").map(|i| &inner[b + i + "<result>".len()..]).unwrap_or("");
    let result = result.rfind("</result>").map_or(result, |e| &result[..e]);
    let exit = result.lines().find_map(|l| l.trim().strip_prefix("Exit code: ")).and_then(|n| n.trim().parse().ok());
    let duration_ms = result
        .lines()
        .find_map(|l| l.trim().strip_prefix("Duration: "))
        .and_then(|d| d.trim().trim_end_matches("seconds").trim().parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| (d * 1000.0).round() as u64);
    let output = result.split_once("Output:\n").map(|(_, o)| o.trim_end_matches('\n').to_owned()).filter(|o| !o.is_empty());
    Some(UserShell { command, exit, duration_ms, output })
}

/// Token counts as Codex writes them (`total_token_usage`,
/// `last_token_usage`, `turn_token_usage`): `input_tokens` includes the
/// cached input (Codex's own exit line shows input minus cached).
/// `info.account` from `session_meta`'s ChatGPT user and account ids
/// (`creator_user_id`, `creator_account_id`; Codex's open source): a hash,
/// so one login reads the same on every machine and the ids never leave
/// this one. None without a user id: an account id alone may be a
/// workspace whose members each have their own limits. Codex keeps the
/// creator's ids when a session is resumed under another login.
fn account_key(user: Option<&str>, account: Option<&str>) -> Option<String> {
    use sha2::{Digest, Sha256};
    let user = user.filter(|u| !u.is_empty())?;
    let mut h = Sha256::new();
    h.update(b"codex\0");
    h.update(user.as_bytes());
    h.update(b"\0");
    h.update(account.unwrap_or_default().as_bytes());
    Some(h.finalize()[..16].iter().map(|b| format!("{b:02x}")).collect())
}

fn usage_of(v: &Value) -> Usage {
    let g = |k: &str| v.get(k).and_then(Value::as_u64);
    Usage {
        input_tokens: g("input_tokens"),
        output_tokens: g("output_tokens"),
        cache_read_tokens: g("cached_input_tokens"),
        cache_write_tokens: g("cache_write_input_tokens"),
        reasoning_tokens: g("reasoning_output_tokens"),
        total_tokens: g("total_tokens"),
        cost: None,
    }
}

/// The paginated review items (observed 0.170):
/// entering carries `target {type}` and `user_facing_hint` ("current
/// changes"); leaving carries `review_output {findings[],
/// overall_correctness, overall_explanation, overall_confidence_score}`,
/// and the rendered review follows as the turn's own message, so the notice
/// only counts the findings.
fn review_item_text(item: &Value, entered: bool) -> String {
    if entered {
        return item.get("user_facing_hint").and_then(Value::as_str).filter(|h| !h.trim().is_empty()).unwrap_or("Review started").to_owned();
    }
    match item.pointer("/review_output/findings").and_then(Value::as_array).map(Vec::len) {
        Some(0) => "Review finished: no findings".to_owned(),
        Some(1) => "Review finished: 1 finding".to_owned(),
        Some(n) => format!("Review finished: {n} findings"),
        None => "Review finished".to_owned(),
    }
}

/// Review mode starting or ending: a "Review" notice, from the legacy event
/// or the paginated item alike.
fn review_notice(p: &mut Projection, rec: &Rec, ts: Option<&str>, text: String) {
    p.upsert(
        format!("i{}", rec.offset),
        rec.pos(),
        ts,
        ItemBody::Notice(Notice { text, level: Some(NoticeLevel::Info), source_label: Some("Review".into()), attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
    );
}

fn shell_command(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            let parts: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
            // `bash -lc "<script>"`: the script is the command.
            if parts.len() == 3 && parts[1] == "-lc" {
                parts[2].to_owned()
            } else {
                parts.join(" ")
            }
        }
        _ => String::new(),
    }
}

/// The line where Codex prints a command's exit code into its output text
/// (unified exec: in a header after `Chunk ID` and `Wall time`; older: the
/// first line), and the code.
fn exit_line(text: &str) -> Option<(&str, i64)> {
    for l in text.lines().take(8) {
        let l = l.trim();
        for p in ["Process exited with code ", "Exit code: "] {
            if let Some(rest) = l.strip_prefix(p) {
                if let Ok(c) = rest.trim().parse() {
                    return Some((l, c));
                }
            }
        }
    }
    None
}

/// A path given as a `file://` URL (percent-decoded), or the string as given.
pub(crate) fn path_of_file_url(s: &str) -> String {
    let Some(rest) = s.strip_prefix("file://") else { return s.to_owned() };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let b = rest.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| rest.to_owned())
}

/// The files of a patch: `changes` as `patch_apply_end` and the rollout's
/// `FileChange` item write it (an object path → `{type, unified_diff |
/// content, move_path}`, seen in Codex 0.170), or as the
/// app-server's list (`[{path, kind: {type, move_path}, diff}]`).
fn file_changes(changes: &Value) -> Vec<FileChange> {
    let mut entries: Vec<(String, &Value)> = Vec::new();
    if let Some(m) = changes.as_object() {
        entries.extend(m.iter().map(|(k, v)| (k.clone(), v)));
    } else if let Some(a) = changes.as_array() {
        entries.extend(a.iter().filter_map(|c| Some((c.get("path")?.as_str()?.to_owned(), c))));
    }
    let mut files = Vec::new();
    for (path, ch) in entries {
        let kind = ch
            .get("type")
            .or_else(|| ch.pointer("/kind/type"))
            .or_else(|| ch.get("kind").filter(|k| k.is_string()))
            .and_then(Value::as_str)
            .unwrap_or("update");
        let text = |k: &str| ch.get(k).and_then(Value::as_str);
        let (op, diff) = match kind {
            "add" => (FileOp::Add, text("content").map(|c| tools::replace_diff(&path, "", c).0).or_else(|| text("diff").map(str::to_owned))),
            "delete" => (FileOp::Delete, text("content").map(|c| tools::replace_diff(&path, c, "").0).or_else(|| text("diff").map(str::to_owned))),
            _ => (FileOp::Modify, text("unified_diff").or_else(|| text("diff")).map(str::to_owned)),
        };
        let move_to = text("move_path").or_else(|| ch.pointer("/kind/move_path").and_then(Value::as_str)).map(str::to_owned);
        let (a, r) = diff.as_deref().map(tools::diff_counts).unwrap_or((0, 0));
        files.push(FileChange {
            op: if move_to.is_some() { FileOp::Move } else { op },
            move_to,
            added: diff.as_ref().map(|_| a),
            removed: diff.as_ref().map(|_| r),
            diff: diff.as_deref().map(crate::content::bounded),
            path,
        });
    }
    files
}

/// What a shell command did, as Codex parsed it (`parsed_cmd`): one read,
/// one search or one listing is that tool family's display; anything else
/// (several commands, `unknown`) stays a shell command. (03.03 §12 K12, K15)
fn parsed_display(parsed: &Value, cwd: Option<&str>) -> Option<(ToolKind, ToolDisplay)> {
    let [one] = parsed.as_array()?.as_slice() else { return None };
    let s = |k: &str| one.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
    let under_cwd = |p: Option<String>| match (p, cwd) {
        (Some(p), Some(c)) if !p.starts_with('/') && !c.is_empty() => Some(format!("{}/{p}", c.trim_end_matches('/'))),
        (p, _) => p,
    };
    match one.get("type").and_then(Value::as_str)? {
        "read" => {
            let path = under_cwd(s("path").or_else(|| s("name")))?;
            Some((ToolKind::Read, ToolDisplay::Read { path, start_line: None, end_line: None, total_lines: None, media: None, entries: None }))
        }
        "search" => Some((
            ToolKind::Search,
            ToolDisplay::Search { mode: SearchMode::Content, pattern: s("query"), root: under_cwd(s("path")).or(cwd.map(str::to_owned)), matches: None, files: None, truncated: None, hits: None },
        )),
        "list_files" => Some((
            ToolKind::Search,
            ToolDisplay::Search { mode: SearchMode::Files, pattern: None, root: under_cwd(s("path")).or(cwd.map(str::to_owned)), matches: None, files: None, truncated: None, hits: None },
        )),
        _ => None,
    }
}

/// The images among a tool output's items (`{type: "input_image",
/// image_url, detail}` beside `input_text` items: code mode's `exec`,
/// `view_image`), in order. A base64 data URL is a reference to its decoded
/// bytes; an image named only by `file_id` (or by a remote URL) has no
/// content.
fn output_images(p: &mut Projection, rec: &Rec, ptr: &str) -> Vec<MediaBlock> {
    let mut out = Vec::new();
    for (i, it) in rec.get(ptr).as_array().into_iter().flatten().enumerate() {
        if it.get("type").and_then(Value::as_str) == Some("input_image") {
            let mime = it.get("image_url").and_then(Value::as_str).and_then(crate::content::data_url_mime);
            out.push(p.image(rec, &format!("{ptr}/{i}/image_url"), mime));
        }
    }
    out
}

/// A generated image (`image_generation_call` at `/payload`, an
/// `ImageGeneration` item at `/payload/item`): its base64 `result` by
/// reference (PNG, as Codex generates it) and the file Codex saved it to
/// (`savedPath`) as `path`; one named only by a file id has neither.
/// `None` when the record names no image.
fn generated_image(p: &mut Projection, rec: &Rec, base: &str) -> Option<MediaBlock> {
    let v = rec.get(base);
    let result = v.get("result").filter(|r| !r.is_null());
    let saved = v.get("savedPath").or_else(|| v.get("saved_path")).and_then(Value::as_str).map(str::to_owned);
    let file_id = v.get("fileId").or_else(|| v.get("file_id")).is_some_and(|f| !f.is_null());
    if result.is_none() && saved.is_none() && !file_id {
        return None;
    }
    let mime = result.map(|r| r.as_str().and_then(crate::content::data_url_mime).unwrap_or("image/png"));
    let mut img = p.image(rec, &format!("{base}/result"), mime);
    img.path = saved;
    Some(img)
}

/// The image `view_image` looked at (an `ImageView` item names only its
/// file): by `path`, which the page reads where it may; a relative path is
/// taken from the cwd, as Codex resolves it.
fn viewed_image(path: &str, cwd: Option<&str>) -> MediaBlock {
    let path = match cwd {
        Some(c) if !path.starts_with('/') && !path.starts_with('~') && c.starts_with('/') => format!("{}/{path}", c.trim_end_matches('/')),
        _ => path.to_owned(),
    };
    MediaBlock { content: None, mime: None, name: None, width: None, height: None, path: Some(path), size: None, attachment_id: None }
}

/// The one image of a generation or of an image view. Two records can
/// name it (the response item and the `ImageGeneration` item; an output and
/// an `ImageView` item of the same id): the later fills what the earlier
/// lacked.
fn merge_one(images: &mut Vec<MediaBlock>, img: MediaBlock) {
    match images.first_mut() {
        None => images.push(img),
        Some(first) => {
            first.content = first.content.take().or(img.content);
            first.mime = first.mime.take().or(img.mime);
            first.path = first.path.take().or(img.path);
            if first.width.is_none() || first.height.is_none() {
                (first.width, first.height) = (img.width, img.height);
            }
        }
    }
}

fn tool_meta(name: &str, namespace: Option<&str>, args: &Value) -> (ToolKind, Option<ToolDisplay>, Option<String>) {
    let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_owned);
    match name {
        "exec_command" | "shell" | "shell_command" | "container.exec" | "local_shell" => {
            let command = args
                .get("cmd")
                .or_else(|| args.get("command"))
                .map(shell_command)
                .unwrap_or_default();
            (
                ToolKind::Execute,
                Some(ToolDisplay::Shell {
                    command: command.clone(),
                    cwd: s("workdir").or_else(|| s("working_directory")),
                    description: s("justification"),
                    exit_code: None,
                    task_id: None,
                }),
                first_line(&command),
            )
        }
        "write_stdin" => (ToolKind::Execute, None, s("chars").and_then(|c| first_line(&c))),
        "apply_patch" => (ToolKind::Edit, None, None),
        "update_plan" => (
            ToolKind::Plan,
            Some(ToolDisplay::Todo {
                entries: tools::plan_entries(args.get("plan").unwrap_or(&Value::Null), &["step", "content"]),
                explanation: s("explanation"),
            }),
            s("explanation"),
        ),
        "view_image" => {
            let path = s("path").unwrap_or_default();
            (
                ToolKind::Read,
                Some(ToolDisplay::Read {
                    path: path.clone(),
                    start_line: None,
                    end_line: None,
                    total_lines: None,
                    media: Some(ReadMedia::Image),
                    entries: None,
                }),
                Some(path),
            )
        }
        // Code mode (Codex 0.170): `exec` runs model-written JavaScript that
        // calls the other tools (they are recorded as their own items) and
        // `wait {cell_id}` waits for such a script; neither is an agent tool.
        "wait" if args.get("cell_id").is_some() => (ToolKind::Other, None, None),
        "spawn_agent" | "send_input" | "resume_agent" | "wait_agent" | "wait" | "close_agent" | "send_message"
        | "followup_task" | "list_agents" | "interrupt_agent" => (
            ToolKind::Agent,
            None,
            s("task_name").or_else(|| s("message")).and_then(|m| first_line(&m)),
        ),
        "request_user_input" => {
            let questions: Vec<Question> = args
                .get("questions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, q)| {
                    let id = q.get("id").and_then(Value::as_str).map(str::to_owned).unwrap_or(format!("q{i}"));
                    Some(Question {
                        id: QuestionId::from(id.clone()),
                        text: q.get("question").and_then(Value::as_str)?.to_owned(),
                        header: q.get("header").and_then(Value::as_str).map(str::to_owned),
                        options: q
                            .get("options")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .filter_map(|(j, o)| {
                                Some(QuestionOption {
                                    id: OptionId::from(format!("{id}.{j}")),
                                    label: o.get("label").and_then(Value::as_str)?.to_owned(),
                                    description: o.get("description").and_then(Value::as_str).map(str::to_owned),
                                    preview: None,
                                })
                            })
                            .collect(),
                        multi_select: None,
                        // Codex sets `is_other` on every question before the
                        // TUI shows it (`normalize_request_user_input_tool_args`,
                        // rust-v0.170.0): "None of the above" with notes is
                        // always offered (observed 0.170).
                        allows_text: Some(true),
                        secret: q.get("is_secret").and_then(Value::as_bool),
                        value_type: None,
                        required: None,
                    })
                })
                .collect();
            let summary = questions.first().map(|q| q.text.clone());
            (
                ToolKind::Other,
                Some(ToolDisplay::Question { questions, answers: vec![] }),
                summary,
            )
        }
        // Codex 0.172's asynchronous question: `{questions: [{title,
        // options?}]}`; the call returns `{"accepted":true}` at once and the
        // turn goes on. The answer comes later as a user message (see
        // `async_replies`); a free-text answer is always possible.
        "request_user_input_async" => {
            let questions: Vec<Question> = args
                .get("questions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, q)| {
                    let id = format!("q{i}");
                    Some(Question {
                        id: QuestionId::from(id.clone()),
                        text: q.get("title").and_then(Value::as_str)?.to_owned(),
                        header: None,
                        options: q
                            .get("options")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .filter_map(|(j, o)| {
                                Some(QuestionOption {
                                    id: OptionId::from(format!("{id}.{j}")),
                                    label: o.as_str()?.to_owned(),
                                    description: None,
                                    preview: None,
                                })
                            })
                            .collect(),
                        multi_select: None,
                        allows_text: Some(true),
                        secret: None,
                        value_type: None,
                        required: None,
                    })
                })
                .collect();
            let summary = questions.first().map(|q| q.text.clone());
            (ToolKind::Other, Some(ToolDisplay::Question { questions, answers: vec![] }), summary)
        }
        _ => {
            if let Some(d) = tools::mcp_display(name) {
                return (ToolKind::Mcp, Some(d), None);
            }
            if let Some(ns) = namespace.filter(|n| !n.is_empty() && !n.starts_with("multi_agent")) {
                return (
                    ToolKind::Mcp,
                    Some(ToolDisplay::Mcp {
                        server: ns.to_owned(),
                        tool: name.to_owned(),
                        resource_uri: None,
                    }),
                    None,
                );
            }
            (ToolKind::Other, None, None)
        }
    }
}

impl Codex {
    pub fn new(path: &Path) -> Self {
        // sessions/YYYY/MM/DD/<file>
        let root = path
            .ancestors()
            .nth(4)
            .filter(|r| r.file_name().is_some_and(|n| n == "sessions"))
            .map(Path::to_path_buf);
        Codex {
            sessions_root: root,
            tools: HashMap::new(),
            last_compaction: None,
            compact_due: false,
            quiet_since: None,
            settings_seen: false,
            children: BTreeMap::new(),
            wanted_children: Vec::new(),
            thread_task: HashMap::new(),
            path_task: HashMap::new(),
            retry_children: Vec::new(),
            retry_at: None,
            inherited_until: None,
            records: 0,
            exec_sessions: HashMap::new(),
            stdin_session: HashMap::new(),
            limit_type: None,
            shell_pending: None,
            user_images: None,
            in_review: false,
        }
    }

    // -----------------------------------------------------------------
    // Sub-agents (multi-agent v1 and v2, Codex 0.170 source).
    //
    // v2: `spawn_agent` (function call, the task) returns `{task_name,
    // nickname}` (the agent path, no thread id); the thread is named by the
    // `SubAgentActivity` written while the call runs (`id` = the call id,
    // `agent_thread_id`, `agent_path`, `kind: started`): an `item_completed`
    // item in paginated rollouts, a `sub_agent_activity` event in legacy
    // ones. `completed` (id `subagent-completed-<turn>`) and `interrupted`
    // name the thread only; `interacted` (id = the call id) follows
    // `send_message` (queues only: the task keeps its state) and
    // `followup_task` (a new turn: the task runs again). The child's result reaches the parent as an agent
    // message ("Message Type: FINAL_ANSWER"). v1: the output's `agent_id`,
    // or a `CollabAgentToolCall` item's `receiverThreadIds` and
    // `agentsStates`.

    /// The sub-agent task launched by `call` (the spawn's call id).
    fn spawn_task(p: &mut Projection, call: &str, title: Option<String>, agent_type: Option<String>, model: Option<String>, ts: Option<&str>) {
        if p.facts().tasks.contains_key(call) {
            return;
        }
        let item = tool_item(call);
        let cid = call.to_owned();
        let started = ts.map(str::to_owned);
        p.set_facts(|f| {
            f.tasks.insert(
                cid.clone(),
                Task {
                    id: TaskId::from(cid.as_str()),
                    kind: TaskKind::Subagent,
                    state: TaskState::Running,
                    title,
                    agent: agent_type.map(|a| AgentRef { task_id: Some(TaskId::from(cid.as_str())), name: None, agent_type: Some(a) }),
                    model,
                    launched_by: Some(item),
                    parent_task_id: None,
                    child_conversation: None,
                    background: None,
                    started_at: started,
                    ended_at: None,
                    duration_ms: None,
                    progress: None,
                    summary: None,
                    output: None,
                    last_event: None,
                },
            );
        });
    }

    fn update_task(p: &mut Projection, call: &str, f: impl FnOnce(&mut Task)) {
        let call = call.to_owned();
        p.set_facts(move |x| {
            if let Some(t) = x.tasks.get_mut(&call) {
                f(t);
            }
        });
    }

    /// Ties a sub-agent's thread and agent path to its task; the thread's
    /// rollout becomes the task's child conversation.
    fn link_child(&mut self, thread: &str, path: Option<&str>, call: &str) {
        if !thread.is_empty() && !self.thread_task.contains_key(thread) {
            self.thread_task.insert(thread.to_owned(), call.to_owned());
            self.wanted_children.push((thread.to_owned(), tool_item(call)));
        }
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            self.path_task.insert(path.to_owned(), call.to_owned());
        }
    }

    /// A `SubAgentActivity` (item or legacy event): `v` holds its fields,
    /// `id` the activity's id (the call id for `started` and `interacted`).
    fn sub_agent_activity(&mut self, p: &mut Projection, rec: &Rec, v: &Value, id: Option<&str>) -> Outcome {
        let ts = rec.str("/timestamp");
        let g = |a: &str, b: &str| v.get(a).or_else(|| v.get(b)).and_then(Value::as_str).map(str::to_owned);
        let thread = g("agent_thread_id", "agentThreadId").unwrap_or_default();
        let path = g("agent_path", "agentPath");
        let model = g("model", "model");
        let kind = v.get("kind").and_then(Value::as_str).unwrap_or("");
        let call = id
            .filter(|c| p.facts().tasks.contains_key(*c))
            .map(str::to_owned)
            .or_else(|| self.thread_task.get(&thread).cloned())
            .or_else(|| path.as_ref().and_then(|x| self.path_task.get(x).cloned()));
        // `interacted` carries the id of the call that sent the message:
        // `followup_task` starts a new turn of the child (TriggerTurn) and
        // reopens it; `send_message` only queues the message (QueueOnly),
        // and a call this file cannot name proves no new turn either, so
        // both leave the task as it is (Codex 0.172 source).
        let reopens = kind != "interacted" || id.and_then(|c| self.tools.get(c)).is_some_and(|n| n == "followup_task");
        let state = match kind {
            "started" | "interacted" => TaskState::Running,
            "completed" => TaskState::Completed,
            "interrupted" => TaskState::Interrupted,
            o if !o.is_empty() => TaskState::from(o),
            _ => TaskState::Indeterminate,
        };
        let Some(call) = call else {
            // A sub-agent this file did not launch: what the record says.
            p.upsert(
                format!("n{}", rec.offset),
                rec.pos(),
                ts,
                ItemBody::TaskNotice(TaskNotice { task_id: TaskId::from(thread), state, title: path, launched_by: None, duration_ms: None, summary: None }),
            );
            return Outcome::Mapped;
        };
        self.link_child(&thread, path.as_deref(), &call);
        let end = ts.map(str::to_owned);
        let fin = state.is_final();
        let st = state.clone();
        Self::update_task(p, &call, |t| {
            if reopens {
                if fin || st == TaskState::Running {
                    t.state = st;
                }
                t.ended_at = if fin { end } else { None };
            }
            if let Some(path) = path {
                let a = t.agent.get_or_insert(AgentRef { task_id: Some(t.id.clone()), name: None, agent_type: None });
                if a.name.is_none() {
                    a.name = Some(path);
                }
            }
            if model.is_some() {
                t.model = model;
            }
        });
        if !fin {
            // The launch (or the message) row shows it already.
            return Outcome::Mapped;
        }
        let title = p.facts().tasks.get(&call).and_then(|t| t.title.clone().or_else(|| t.agent.as_ref().and_then(|a| a.name.clone())));
        p.upsert(
            format!("n{}", rec.offset),
            rec.pos(),
            ts,
            ItemBody::TaskNotice(TaskNotice { task_id: TaskId::from(call.as_str()), state, title, launched_by: Some(tool_item(&call)), duration_ms: None, summary: None }),
        );
        Outcome::Mapped
    }

    /// A message between agents of the tree (`agent_message` response item
    /// or `inter_agent_communication`): the header Codex writes ("Message
    /// Type: …\nTask name: …\nSender: …\nPayload:\n") becomes fields, the
    /// payload the body; an encrypted payload is said, not shown. A child's
    /// FINAL_ANSWER is its task's result and ends it.
    fn agent_message(&mut self, p: &mut Projection, rec: &Rec, author: Option<String>, recipient: Option<String>, texts: Vec<String>, encrypted: bool) -> Outcome {
        let ts = rec.str("/timestamp");
        let (message_type, sender, payload) = split_agent_message(&texts.concat());
        let from = author.or(sender);
        let task = from
            .as_ref()
            .and_then(|a| self.path_task.get(a))
            .or_else(|| recipient.as_ref().and_then(|r| self.path_task.get(r)))
            .cloned();
        let body = (!payload.trim().is_empty()).then(|| crate::content::bounded(payload.trim_end()));
        if let (Some(call), Some("FINAL_ANSWER")) = (&task, message_type.as_deref()) {
            let (sum, end) = (body.clone(), ts.map(str::to_owned));
            Self::update_task(p, call, |t| {
                if sum.is_some() {
                    t.summary = sum;
                }
                if !t.state.is_final() {
                    t.state = TaskState::Completed;
                    t.ended_at = end;
                }
            });
        }
        p.upsert(
            format!("p{}", rec.offset),
            rec.pos(),
            ts,
            ItemBody::PeerMessage(PeerMessage {
                state: PeerState::Delivered,
                from,
                from_session: None,
                body,
                to: recipient,
                message_type,
                encrypted: encrypted.then_some(true),
                task_id: task.map(|c| TaskId::from(c.as_str())),
            }),
        );
        Outcome::Mapped
    }

    fn setting(&mut self, p: &mut Projection, rec: &Rec, category: SettingCategory, value: Option<&str>) {
        let Some(value) = value.filter(|v| !v.is_empty()) else { return };
        let ts = rec.str("/timestamp");
        let prev = p.info().setting(&category).map(|s| s.value.clone());
        if prev.as_deref() == Some(value) {
            return;
        }
        p.set_info(|i| {
            i.settings.retain(|s| s.category != category);
            i.settings.push(Setting {
                category: category.clone(),
                value: value.to_owned(),
                label: None,
                observed_at: ts.map(str::to_owned),
            });
        });
        if self.settings_seen && prev.is_some() {
            p.upsert(
                format!("cfg{}:{}", rec.offset, category.as_str()),
                rec.pos(),
                ts,
                ItemBody::ConfigChange(ConfigChange {
                    category,
                    value: value.to_owned(),
                    previous: prev,
                    by: None,
                    reason: None,
                }),
            );
        }
    }

    /// The row of a `!` command whose other record came first (its
    /// paginated item, or its history message): the same command, from the
    /// other kind of record, since the task began.
    fn shell_twin(&mut self, command: &str, from_message: bool) -> Option<String> {
        match &self.shell_pending {
            Some((c, _, m)) if c == command && *m != from_message => self.shell_pending.take().map(|(_, call, _)| call),
            _ => None,
        }
    }

    /// A running turn that has no prompt yet (Codex began a task for the
    /// command) is the command's: its origin is `shell`.
    fn shell_turn(p: &mut Projection, item: &ItemId) {
        p.with_turn(|t| {
            if t.state == TurnState::Running && t.origin.as_ref().is_none_or(|o| o.item_id.is_none() && o.kind == TurnOriginKind::Indeterminate) {
                t.origin = Some(TurnOrigin { kind: TurnOriginKind::Shell, item_id: Some(item.clone()), task_id: None, label: None });
            }
        });
    }

    /// A `!` command's history message: a `user_shell` row,
    /// in the running turn, else in a turn of its own that it ends.
    fn user_shell_message(&mut self, p: &mut Projection, rec: &Rec, sh: UserShell) -> Outcome {
        let ts = rec.str("/timestamp");
        let output = sh.output.as_deref().map(crate::content::bounded);
        if let Some(call) = self.shell_twin(&sh.command, true) {
            p.tool(&tool_item(&call), |tc| {
                if tc.output.is_none() {
                    tc.output = output;
                }
                if tc.duration_ms.is_none() {
                    tc.duration_ms = sh.duration_ms;
                }
                if let Some(ToolDisplay::Shell { exit_code: e @ None, .. }) = &mut tc.display {
                    *e = sh.exit;
                }
            });
            return Outcome::Merged;
        }
        let call = format!("user_shell@{}", rec.offset);
        let item = tool_item(&call);
        let own = !p.current_turn().is_some_and(|t| t.state == TurnState::Running);
        if own {
            p.begin_turn(format!("turn@{}", rec.offset), rec.pos(), ts, TurnOriginKind::Shell, Some(item.as_str()));
        } else {
            Self::shell_turn(p, &item);
        }
        let cwd = p.info().cwd.clone();
        let display = ToolDisplay::Shell { command: sh.command.clone(), cwd, description: None, exit_code: sh.exit, task_id: None };
        self.new_tool(p, rec, &call, "user_shell", ToolKind::Execute, Some(display), first_line(&sh.command), None);
        p.tool(&item, |tc| {
            tc.state = match sh.exit {
                Some(0) => ToolState::Succeeded,
                Some(_) => ToolState::Failed,
                None => ToolState::Indeterminate,
            };
            tc.output = output;
            tc.duration_ms = sh.duration_ms;
            tc.ended_at = ts.map(str::to_owned);
        });
        if own {
            p.with_turn(|t| {
                t.state = TurnState::Ended;
                t.outcome = Some(TurnOutcome::Completed);
                t.ended_at = ts.map(str::to_owned);
            });
        }
        self.shell_pending = Some((sh.command, call, true));
        Outcome::Mapped
    }

    fn new_tool_in(&mut self, p: &mut Projection, rec: &Rec, call: &str, name: &str, kind: ToolKind, display: Option<ToolDisplay>, summary: Option<String>, turn: &TurnId) {
        self.tools.insert(call.to_owned(), name.to_owned());
        let ts = rec.str("/timestamp");
        p.upsert_in_turn(
            tool_item(call),
            rec.pos(),
            ts,
            ItemBody::ToolCall(Box::new(ToolCall {
                call_id: call.to_owned(),
                name: name.to_owned(),
                kind,
                state: ToolState::Running,
                title: None,
                summary,
                decision: None,
                input: None,
                output: None,
                images: vec![],
                error: None,
                output_cleared: None,
                display,
                locations: vec![],
                duration_ms: None,
                requester: None,
                started_at: ts.map(str::to_owned),
                ended_at: None,
            })),
            turn,
        );
    }

    fn new_tool(&mut self, p: &mut Projection, rec: &Rec, call: &str, name: &str, kind: ToolKind, display: Option<ToolDisplay>, summary: Option<String>, input: Option<Body>) {
        self.tools.insert(call.to_owned(), name.to_owned());
        let ts = rec.str("/timestamp");
        p.ensure_turn(format!("turn@{}", rec.offset), rec.offset * 256, ts);
        p.upsert(
            tool_item(call),
            rec.pos(),
            ts,
            ItemBody::ToolCall(Box::new(ToolCall {
                call_id: call.to_owned(),
                name: name.to_owned(),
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
                started_at: ts.map(str::to_owned),
                ended_at: None,
            })),
        );
    }

    fn response_item(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let t = rec.str("/payload/type").unwrap_or("");
        match t {
            "message" => {
                // `/goal` leaves no user message: this harness message is its only record. Shown as
                // the command the user ran (a command row in a turn of its own, like Claude Code's
                // local commands), so a `/goal` sent from Yahui settles into it.
                let text = rec.str("/payload/content/0/text").unwrap_or("");
                if rec.str("/payload/role") != Some("user") {
                    return Outcome::Hidden("model_history");
                }
                // The user's images as the model got them (`input_image`, a
                // data URL each, in input order), just before the user message
                // that names them by path: that message takes their sizes. Each
                // user message replaces them; one without images clears them.
                let sizes: Vec<Option<(u32, u32)>> = rec
                    .get("/payload/content")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c.get("type").and_then(Value::as_str) == Some("input_image"))
                    .map(|c| c.get("image_url").and_then(crate::content::image_size))
                    .collect();
                self.user_images = (!sizes.is_empty()).then_some(sizes);
                if let Some(sh) = user_shell(text) {
                    return self.user_shell_message(p, rec, sh);
                }
                let Some((args, cleared)) = user_goal(text) else {
                    return Outcome::Hidden("model_history");
                };
                if cleared {
                    p.set_facts(|f| f.goal = None);
                }
                let id = format!("c:{}", rec.offset);
                let pos = rec.pos();
                let body = ItemBody::Command(CommandEcho { name: "/goal".into(), args, shell: None, output: None });
                // Run during a turn (a pause, say): a row in that turn, which goes on.
                if p.current_turn().is_some_and(|t| t.state == TurnState::Running) {
                    p.upsert(id, pos, ts, body);
                    return Outcome::Mapped;
                }
                p.begin_turn(format!("turn@{}", rec.offset), pos, ts, TurnOriginKind::Prompt, Some(&id));
                p.upsert(id, pos, ts, body);
                p.with_turn(|t| {
                    t.state = TurnState::Ended;
                    t.outcome = Some(TurnOutcome::Completed);
                    t.ended_at = ts.map(str::to_owned);
                });
                Outcome::Mapped
            }
            "reasoning" => {
                let summary: Vec<&str> = rec
                    .get("/payload/summary")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.get("text").and_then(Value::as_str))
                    .collect();
                let (visibility, body) = if !summary.is_empty() {
                    let text = summary.join("\n");
                    (ReasoningVisibility::Summary, Some(p.body_text(rec, "/payload/summary", Render::Text, &text, None)))
                } else if let Some(b) = p.body(rec, "/payload/content", Render::Text) {
                    (ReasoningVisibility::Full, Some(b))
                } else if rec.get("/payload/encrypted_content").is_string() {
                    (ReasoningVisibility::Encrypted, None)
                } else {
                    (ReasoningVisibility::Redacted, None)
                };
                p.ensure_turn(format!("turn@{}", rec.offset), rec.offset * 256, ts);
                let id = rec.str("/payload/id").map(|i| format!("r:{i}")).unwrap_or(format!("r{}", rec.offset));
                p.upsert(
                    id,
                    rec.pos(),
                    ts,
                    ItemBody::Reasoning(Reasoning {
                        visibility,
                        body,
                        subject: summary.first().and_then(|s| s.strip_prefix("**")).and_then(|s| s.split_once("**")).map(|(t, _)| t.trim().to_owned()).filter(|s| !s.is_empty()),
                        duration_ms: None,
                        tokens: None,
                        streaming: None,
                    }),
                );
                Outcome::Mapped
            }
            "function_call" | "custom_tool_call" | "local_shell_call" | "tool_search_call" => {
                let call = rec
                    .str("/payload/call_id")
                    .or_else(|| rec.str("/payload/id"))
                    .map(str::to_owned)
                    .unwrap_or(format!("o{}", rec.offset));
                let name = rec.str("/payload/name").unwrap_or(match t {
                    "local_shell_call" => "local_shell",
                    "tool_search_call" => "tool_search",
                    _ => "unknown",
                });
                let namespace = rec.str("/payload/namespace");
                let (args, input_ptr, how) = match t {
                    "function_call" => (
                        rec.str("/payload/arguments").and_then(|a| serde_json::from_str(a).ok()).unwrap_or(Value::Null),
                        "/payload/arguments",
                        Render::JsonString,
                    ),
                    "custom_tool_call" => (Value::Null, "/payload/input", Render::Text),
                    "local_shell_call" => (
                        serde_json::json!({"command": rec.get("/payload/action/command"), "workdir": rec.get("/payload/action/working_directory")}),
                        "/payload/action",
                        Render::Json,
                    ),
                    _ => (rec.get("/payload/arguments").clone(), "/payload/arguments", Render::Json),
                };
                let (kind, mut display, summary) = tool_meta(name, namespace, &args);
                if name == "apply_patch" {
                    let patch = rec.str("/payload/input").map(str::to_owned).or_else(|| args.get("input").and_then(Value::as_str).map(str::to_owned));
                    if let Some(patch) = patch {
                        let files = tools::parse_patch(&patch)
                            .into_iter()
                            .map(|(mut fc, diff)| {
                                fc.diff = (!diff.is_empty()).then(|| crate::content::bounded(&diff));
                                fc
                            })
                            .collect::<Vec<_>>();
                        if !files.is_empty() {
                            display = Some(ToolDisplay::Diff { files });
                        }
                    }
                }
                if name == "write_stdin" {
                    if let Some(sid) = args.get("session_id").map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).filter(|s| s != "null") {
                        self.stdin_session.insert(call.clone(), sid);
                    }
                }
                if name == "spawn_agent" {
                    display = Some(ToolDisplay::Task {
                        task_id: TaskId::from(call.as_str()),
                        agent_type: args.get("agent_type").and_then(Value::as_str).map(str::to_owned),
                        description: args.get("task_name").or_else(|| args.get("message")).and_then(Value::as_str).map(str::to_owned),
                        background: None,
                    });
                    let title = args.get("task_name").and_then(Value::as_str).map(str::to_owned);
                    let agent_type = args.get("agent_type").and_then(Value::as_str).map(str::to_owned);
                    let model = args.get("model").and_then(Value::as_str).map(str::to_owned);
                    Self::spawn_task(p, &call, title, agent_type, model, ts);
                }
                if let Some(ToolDisplay::Todo { entries, explanation }) = &display {
                    let plan = Plan {
                        kind: PlanKind::Todo,
                        entries: entries.clone(),
                        explanation: explanation.clone(),
                        updated_at: ts.map(str::to_owned),
                        source_item: Some(tool_item(&call)),
                    };
                    p.set_facts(|f| f.plan = Some(plan));
                }
                let input = p.body(rec, input_ptr, how);
                self.new_tool(p, rec, &call, name, kind, display, summary, input);
                Outcome::Mapped
            }
            "function_call_output" | "custom_tool_call_output" | "tool_search_output" => {
                // The goal's objective given to the model at each goal turn (no call; observed 0.170, 0.172).
                if rec.str("/payload/name") == Some("goal_objective") && rec.str("/payload/call_id").is_none() {
                    return Outcome::Hidden("goal_context");
                }
                // A goal tool's result: the goal as the model left it (complete, blocked, paused).
                let goal_tool = rec
                    .str("/payload/call_id")
                    .and_then(|c| self.tools.get(c))
                    .map(String::as_str)
                    .or_else(|| rec.str("/payload/name"))
                    .is_some_and(|n| matches!(n, "exec" | "update_goal" | "get_goal" | "create_goal"));
                if goal_tool {
                    if let Some(g) = goal_in_output(rec.get("/payload/output")) {
                        let goal = goal_of(&g, ts);
                        p.set_facts(|f| f.goal = Some(goal));
                    }
                }
                let Some(call) = rec.str("/payload/call_id") else {
                    p.unsupported(rec, format!("response_item:{t}"), false);
                    return Outcome::Unsupported(format!("response_item:{t}"));
                };
                let item = tool_item(call);
                let out_v = rec.get("/payload/output");
                // Older rollouts: {content, success}.
                let (ptr, success) = match out_v {
                    Value::Object(o) if o.contains_key("content") => {
                        ("/payload/output/content", o.get("success").and_then(Value::as_bool))
                    }
                    _ => ("/payload/output", None),
                };
                let output = p.body(rec, ptr, Render::Text);
                let images = output_images(p, rec, ptr);
                let text = String::from_utf8_lossy(&crate::content::render(rec.get(ptr), Render::Text)).into_owned();
                let exit = exit_line(&text);
                let code = exit.map(|(_, c)| c);
                let created = !p.has(&item);
                if created {
                    let name = rec.str("/payload/name").unwrap_or("unknown").to_owned();
                    self.new_tool(p, rec, call, &name, ToolKind::Other, None, None, None);
                }
                let truncated = text.contains("command output truncated for persistence");
                let name = self.tools.get(call).cloned();
                // The command runs on after its call returned: running work
                // (a background command) until a poll or its end says it ended.
                let still = running_session(&text).filter(|_| name.as_deref() != Some("write_stdin"));
                if let Some(sid) = &still {
                    self.exec_sessions.insert(sid.clone(), call.to_owned());
                }
                p.tool(&item, |tc| {
                    // The output's images replace an image named only by its file.
                    if !images.is_empty() {
                        tc.images = images;
                    }
                    tc.output = output.map(|mut b| {
                        if truncated {
                            b.truncated = Some(SourceTruncation { by: Some("agent".into()), limit: Some("64 KiB".into()) });
                        }
                        b
                    });
                    tc.ended_at = ts.map(str::to_owned);
                    // A call Codex could not run: its arguments did not parse (seen live with 0.172's
                    // asynchronous question, whose model first sent an unknown field).
                    let failed = success == Some(false)
                        || code.is_some_and(|c| c != 0)
                        || text.starts_with("failed to parse function arguments");
                    // Codex writes this output when the user interrupts the
                    // call (Esc, or Esc in an approval dialog), seen in 0.170.
                    let aborted = text.starts_with("aborted by user");
                    tc.state = if aborted {
                        ToolState::Interrupted
                    } else if still.is_some() && !failed {
                        tc.ended_at = None;
                        ToolState::Running
                    } else if failed {
                        ToolState::Failed
                    } else {
                        ToolState::Succeeded
                    };
                    if failed {
                        // A command that exited non-zero: its exit-code line, not the
                        // header's first line (`Chunk ID: …`).
                        tc.error = match exit {
                            Some((line, c)) if c != 0 => Some(line.to_owned()),
                            _ => first_line(&text),
                        };
                    }
                    if let Some(ToolDisplay::Shell { exit_code, .. }) = &mut tc.display {
                        *exit_code = code;
                    }
                    // request_user_input's output: {"answers": {<question id>:
                    // {"answers": [label or note, ...]}}} (Codex 0.170).
                    if let Some(ToolDisplay::Question { questions, answers }) = &mut tc.display {
                        if let Some(map) = serde_json::from_str::<Value>(&text).ok().as_ref().and_then(|v| v.get("answers")).and_then(Value::as_object) {
                            answers.clear();
                            for (qid, a) in map {
                                let list = a
                                    .get("answers")
                                    .and_then(Value::as_array)
                                    .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                                    .unwrap_or_default();
                                let q = questions.iter().find(|q| q.id.as_str() == qid);
                                let secret = q.and_then(|q| q.secret).filter(|s| *s);
                                answers.push(RecordedAnswer {
                                    question_id: Some(QuestionId::from(qid.as_str())),
                                    question: q.map(|q| q.text.clone()),
                                    // A secret answer is never sent.
                                    answers: if secret.is_some() { vec![] } else { list },
                                    secret,
                                });
                            }
                        }
                    }
                });
                if let Some(sid) = &still {
                    let title = p.item(&item).and_then(|it| match &it.body {
                        ItemBody::ToolCall(tc) => tc.summary.clone(),
                        _ => None,
                    });
                    let item = item.clone();
                    let at = ts.map(str::to_owned);
                    p.set_facts(|f| {
                        f.tasks.entry(call.to_owned()).or_insert(Task {
                            id: TaskId::from(format!("session {sid}")),
                            kind: TaskKind::BackgroundShell,
                            state: TaskState::Running,
                            title,
                            agent: None,
                            model: None,
                            launched_by: Some(item),
                            parent_task_id: None,
                            child_conversation: None,
                            background: Some(true),
                            started_at: at,
                            ended_at: None,
                            duration_ms: None,
                            progress: None,
                            summary: None,
                            output: None,
                            last_event: None,
                        });
                    });
                }
                // A poll of a running command that says it ended: the
                // command's own call ends (its task with it).
                if name.as_deref() == Some("write_stdin") && running_session(&text).is_none() {
                    if let (Some(c), Some(exec)) = (code, self.stdin_session.get(call).and_then(|s| self.exec_sessions.get(s)).cloned()) {
                        let at = ts.map(str::to_owned);
                        p.tool(&tool_item(&exec), |tc| {
                            if !tc.state.is_final() {
                                tc.state = if c == 0 { ToolState::Succeeded } else { ToolState::Failed };
                                tc.ended_at = at;
                                if let Some(ToolDisplay::Shell { exit_code, .. }) = &mut tc.display {
                                    *exit_code = Some(c);
                                }
                            }
                        });
                    }
                }
                if name.as_deref() == Some("spawn_agent") {
                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                        // v1: the child thread id.
                        for k in ["agent_id", "thread_id", "new_thread_id"] {
                            if let Some(th) = v.get(k).and_then(Value::as_str) {
                                self.link_child(th, None, call);
                            }
                        }
                        // v2: the agent path (`task_name`) and nickname.
                        if let Some(path) = v.get("task_name").and_then(Value::as_str) {
                            self.path_task.insert(path.to_owned(), call.to_owned());
                        }
                        if let Some(nick) = v.get("nickname").and_then(Value::as_str).map(str::to_owned) {
                            Self::update_task(p, call, |t| {
                                let a = t.agent.get_or_insert(AgentRef { task_id: Some(t.id.clone()), name: None, agent_type: None });
                                a.name = Some(nick);
                            });
                        }
                    }
                    if text.starts_with("aborted by user") || success == Some(false) {
                        let end = ts.map(str::to_owned);
                        let st = if text.starts_with("aborted by user") { TaskState::Interrupted } else { TaskState::Failed };
                        Self::update_task(p, call, |t| {
                            t.state = st;
                            t.ended_at = end;
                        });
                    }
                }
                if created { Outcome::Mapped } else { Outcome::Merged }
            }
            "web_search_call" => {
                let id = rec.str("/payload/id").map(str::to_owned).unwrap_or(format!("w{}", rec.offset));
                let action = rec.get("/payload/action");
                let (op, url, query) = match action.get("type").and_then(Value::as_str) {
                    Some("open_page") | Some("find_in_page") => (WebOp::Fetch, action.get("url").and_then(Value::as_str).map(str::to_owned), None),
                    _ => (WebOp::Search, None, action.get("query").and_then(Value::as_str).map(str::to_owned)),
                };
                let summary = query.clone().or_else(|| url.clone());
                let input = p.body(rec, "/payload/action", Render::Json);
                self.new_tool(
                    p,
                    rec,
                    &id,
                    "web_search",
                    ToolKind::Fetch,
                    Some(ToolDisplay::Web { op, url, query, status_code: None, bytes: None, results: vec![] }),
                    summary,
                    input,
                );
                let status = rec.str("/payload/status");
                p.tool(&tool_item(&id), |tc| {
                    tc.state = match status {
                        Some("completed") => ToolState::Succeeded,
                        Some("failed") => ToolState::Failed,
                        Some("in_progress") | None => ToolState::Running,
                        Some(other) => ToolState::from(other),
                    }
                });
                Outcome::Mapped
            }
            "image_generation_call" => {
                let id = rec.str("/payload/id").map(str::to_owned).unwrap_or(format!("i{}", rec.offset));
                let summary = rec.str("/payload/revised_prompt").and_then(first_line);
                self.new_tool(p, rec, &id, "image_generation", ToolKind::Other, None, summary, None);
                let image = generated_image(p, rec, "/payload");
                p.tool(&tool_item(&id), |tc| {
                    tc.state = if rec.str("/payload/status") == Some("failed") { ToolState::Failed } else { ToolState::Succeeded };
                    if let Some(img) = image {
                        merge_one(&mut tc.images, img);
                    }
                });
                Outcome::Mapped
            }
            "agent_message" => {
                let content = rec.get("/payload/content");
                let (texts, encrypted) = match content {
                    Value::String(t) => (vec![t.clone()], false),
                    Value::Array(parts) => (
                        parts.iter().filter_map(|c| c.get("text").and_then(Value::as_str).map(str::to_owned)).collect(),
                        parts.iter().any(|c| c.get("type").and_then(Value::as_str) == Some("encrypted_content") || c.get("encrypted_content").is_some()),
                    ),
                    _ => (vec![], false),
                };
                let author = rec.str("/payload/author").map(str::to_owned);
                let recipient = rec.str("/payload/recipient").map(str::to_owned);
                self.agent_message(p, rec, author, recipient, texts, encrypted)
            }
            "compaction" | "compaction_summary" | "context_compaction" => Outcome::Hidden("encrypted_model_history"),
            "additional_tools" | "configuration_update" => Outcome::Hidden("bookkeeping"),
            other => {
                let label = format!("response_item:{other}");
                p.unsupported(rec, label.clone(), rec.get("/payload/encrypted_content").is_string());
                Outcome::Unsupported(label)
            }
        }
    }

    /// The sizes of a user message's `n` path images, in order: those of the
    /// user response item before it when it has exactly `n` images (the
    /// message's URL images, or a local image Codex could not read, make the
    /// counts differ: then none). Taken, so a later message does not get them.
    fn user_image_sizes(&mut self, n: usize) -> Vec<Option<(u32, u32)>> {
        self.user_images.take().filter(|s| s.len() == n).unwrap_or_else(|| vec![None; n])
    }

    fn user_message(&mut self, p: &mut Projection, rec: &Rec, id: String, text_ptr: &str, images: &[(String, Option<String>)]) -> Outcome {
        let ts = rec.str("/timestamp");
        let mut blocks = Vec::new();
        if let Some(body) = p.body(rec, text_ptr, Render::Text) {
            blocks.push(Block::Text { body });
        }
        let sizes = self.user_image_sizes(images.len());
        for ((path, mime), size) in images.iter().zip(sizes) {
            let (width, height) = size.unzip();
            blocks.push(Block::Image(MediaBlock {
                content: None,
                mime: mime.clone(),
                name: None,
                width,
                height,
                path: Some(path.clone()),
                size: None,
                attachment_id: None,
            }));
        }
        let pos = rec.pos();
        let running = p.current_turn().is_some_and(|t| t.state == TurnState::Running);
        let has_origin_item = p.current_turn().and_then(|t| t.origin.as_ref()).and_then(|o| o.item_id.as_ref()).is_some();
        if !running || has_origin_item {
            p.begin_turn(format!("turn@{}", rec.offset), pos, ts, TurnOriginKind::Prompt, Some(&id));
        } else {
            let item = ItemId::from(id.as_str());
            p.with_turn(|t| {
                t.origin = Some(TurnOrigin {
                    kind: TurnOriginKind::Prompt,
                    item_id: Some(item),
                    task_id: None,
                    label: None,
                })
            });
        }
        p.upsert(
            id,
            pos,
            ts,
            ItemBody::UserMessage(UserMessage { blocks, delivery: None, command_id: None }),
        );
        Outcome::Mapped
    }

    fn compaction(&mut self, p: &mut Projection, rec: &Rec, summary_ptr: Option<&str>) -> Outcome {
        self.compact_due = false;
        let ts = rec.str("/timestamp");
        let summary = summary_ptr.and_then(|s| p.body(rec, s, Render::Text));
        if let Some(id) = self.last_compaction.clone() {
            let merged = p.item(&id).is_some_and(|i| match &i.body {
                ItemBody::Compaction(c) => c.summary.is_none() || summary.is_none(),
                _ => false,
            });
            if merged && p.current_turn_id() == p.item(&id).and_then(|i| i.turn_id.as_ref()) {
                if summary.is_some() {
                    p.update(&id, |b| {
                        if let ItemBody::Compaction(c) = b {
                            c.summary = summary;
                        }
                    });
                }
                return Outcome::Merged;
            }
        }
        let id = ItemId::from(format!("k{}", rec.offset));
        p.upsert(
            id.clone(),
            rec.pos(),
            ts,
            ItemBody::Compaction(Compaction {
                state: CompactionState::Completed,
                trigger: None,
                tokens_before: None,
                tokens_after: None,
                duration_ms: None,
                while_idle: None,
                summary,
                earlier: None,
            }),
        );
        self.last_compaction = Some(id);
        Outcome::Mapped
    }

    fn event(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let t = rec.str("/payload/type").unwrap_or("");
        match t {
            "task_started" | "turn_started" => {
                self.shell_pending = None;
                let id = rec.str("/payload/turn_id").map(|i| format!("turn:{i}")).unwrap_or(format!("turn@{}", rec.offset));
                // A turn Codex starts inside a running one (`turn_attribution
                // .parent_turn_id`; `/review`'s sub-agent, observed 0.170) is
                // part of that turn, which `task_complete` ends.
                let parent = rec
                    .str("/payload/turn_attribution/parent_turn_id")
                    .map(|i| TurnId::from(format!("turn:{i}")))
                    .filter(|t| p.turn(t).is_some_and(|t| t.state == TurnState::Running));
                if parent.is_none() {
                    p.begin_turn(id, rec.offset * 256, ts, TurnOriginKind::Indeterminate, None);
                }
                if let Some(w) = rec.u64("/payload/model_context_window") {
                    p.set_info(|i| {
                        i.context.get_or_insert_with(ContextUsage::default).window_tokens = Some(w);
                    });
                }
                Outcome::Mapped
            }
            "task_complete" | "turn_complete" => {
                self.in_review = false;
                let err = rec.get("/payload/error");
                let failed = !err.is_null();
                let msg = err.get("message").and_then(Value::as_str).map(str::to_owned);
                let code = err.get("codex_error_info").map(|c| match c {
                    Value::String(s) => s.clone(),
                    Value::Object(o) => o.keys().next().cloned().unwrap_or_default(),
                    other => other.to_string(),
                });
                let dur = rec.u64("/payload/duration_ms");
                let category = match code.as_deref() {
                    Some("context_window_exceeded") => ErrorCategory::ContextTooLong,
                    Some("usage_limit_exceeded" | "usageLimitExceeded") => ErrorCategory::UsageLimit,
                    Some("unauthorized") => ErrorCategory::Auth,
                    Some("bad_request") => ErrorCategory::InvalidRequest,
                    Some("server_overloaded") | Some("internal_server_error") => ErrorCategory::Provider,
                    Some("http_connection_failed") | Some("response_stream_disconnected") => ErrorCategory::Transient,
                    _ => ErrorCategory::Indeterminate,
                };
                // A usage limit: the window the last `rate_limits` shows used up,
                // and when it resets; until then `live.limit`.
                let limit = (failed && category == ErrorCategory::UsageLimit).then(|| self.limit_of(p, msg.clone()));
                let resets_at = limit.as_ref().and_then(|l| l.resets_at.clone());
                let signed_out = failed && category == ErrorCategory::Auth;
                p.with_turn(|turn| {
                    turn.state = TurnState::Ended;
                    turn.outcome = Some(if failed { TurnOutcome::Failed } else { TurnOutcome::Completed });
                    turn.ended_at = ts.map(str::to_owned);
                    turn.duration_ms = dur;
                    if failed {
                        turn.error = Some(TurnError {
                            category,
                            code,
                            message: msg.as_deref().map(crate::content::bounded),
                            retryable: None,
                            resets_at,
                        });
                    }
                });
                if limit.is_some() || !failed {
                    // A turn that completed got its answers: no longer limited.
                    p.set_facts(|f| f.limit = limit);
                    self.sync_limit(p);
                }
                // Signed out until a turn completes.
                if signed_out {
                    let detail = msg.as_deref().and_then(first_line);
                    p.set_facts(|f| f.auth = Some(AuthState { state: AuthStatus::SignedOut, detail, url: None, code: None }));
                } else if !failed && p.facts().auth.is_some() {
                    p.set_facts(|f| f.auth = None);
                }
                Outcome::Mapped
            }
            "turn_aborted" => {
                self.compact_due = false;
                let reason = rec.str("/payload/reason").unwrap_or("interrupted");
                let outcome = match reason {
                    "interrupted" => TurnOutcome::Interrupted,
                    "replaced" => TurnOutcome::Replaced,
                    "budget_limited" => TurnOutcome::BudgetLimited,
                    "review_ended" => TurnOutcome::Completed,
                    other => TurnOutcome::from(other),
                };
                let ids: Vec<ItemId> = p.current_turn_id().map(|t| p.turn_item_ids(t).to_vec()).unwrap_or_default();
                for id in ids {
                    p.tool(&id, |tc| {
                        if !tc.state.is_final() {
                            tc.state = ToolState::Interrupted;
                        }
                    });
                }
                p.with_turn(|turn| {
                    turn.state = TurnState::Ended;
                    turn.outcome = Some(outcome);
                    turn.end_reason = Some(reason.to_owned());
                    turn.ended_at = ts.map(str::to_owned);
                });
                Outcome::Mapped
            }
            "user_message" => {
                let images: Vec<(String, Option<String>)> = rec
                    .get("/payload/local_images")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(|s| (s.to_owned(), None)))
                    .collect();
                self.user_message(p, rec, format!("u{}", rec.offset), "/payload/message", &images)
            }
            "agent_message" => {
                if rec.get("/payload/questions").is_array() {
                    return Outcome::Hidden("async_question_message");
                }
                // The model answered: a usage limit is over.
                p.set_facts(|f| f.limit = None);
                let Some(body) = p.body(rec, "/payload/message", Render::Text) else {
                    return Outcome::Hidden("empty_message");
                };
                let final_answer = (rec.str("/payload/phase") == Some("final_answer")).then_some(true);
                let phase = match rec.str("/payload/phase") {
                    Some("commentary") => Some(MessagePhase::Commentary),
                    Some("final_answer") | Some("partial_answer") => Some(MessagePhase::Answer),
                    Some(other) => Some(MessagePhase::from(other)),
                    None => None,
                };
                p.ensure_turn(format!("turn@{}", rec.offset), rec.offset * 256, ts);
                let model = p.info().setting(&SettingCategory::Model).map(|s| s.value.clone());
                p.upsert(
                    format!("m{}", rec.offset),
                    rec.pos(),
                    ts,
                    ItemBody::AssistantMessage(AssistantMessage { blocks: vec![Block::Text { body }], phase, model, ending: None, streaming: None, author: None, final_answer }),
                );
                Outcome::Mapped
            }
            "agent_reasoning" | "agent_reasoning_raw_content" | "agent_reasoning_section_break" => Outcome::Hidden("duplicate_of_response_item"),
            "token_count" => {
                let info = rec.get("/payload/info");
                if let Some(total) = info.get("total_token_usage") {
                    let u = usage_of(total);
                    let last = info.get("last_token_usage").and_then(|l| l.get("input_tokens")).and_then(Value::as_u64);
                    let window = info.get("model_context_window").and_then(Value::as_u64);
                    // Auto-compaction: the record says nothing until it is done; the last
                    // response's tokens past Codex's limit say it starts now (inferred, not seen).
                    let spent = info.get("last_token_usage").and_then(|l| l.get("total_tokens")).and_then(Value::as_u64).or(last);
                    if let (Some(spent), Some(window)) = (spent, window) {
                        self.compact_due = spent * 100 >= window * AUTO_COMPACT_PERCENT;
                    }
                    p.set_info(|i| {
                        i.usage = Some(u);
                        let c = i.context.get_or_insert_with(ContextUsage::default);
                        if last.is_some() {
                            c.used_tokens = last;
                        }
                        if window.is_some() {
                            c.window_tokens = window;
                        }
                    });
                }
                let rl = rec.get("/payload/rate_limits");
                if rl.is_object() {
                    self.limit_type = rl.get("rate_limit_reached_type").and_then(Value::as_str).map(str::to_owned);
                    let mut windows = Vec::new();
                    for k in ["primary", "secondary"] {
                        if let Some(w) = rl.get(k).filter(|w| w.is_object()) {
                            let minutes = w.get("window_minutes").and_then(Value::as_u64);
                            let name = minutes.map(|m| format!("{m}m")).unwrap_or_else(|| k.to_owned());
                            let resets = w.get("resets_at").and_then(|r| match r {
                                Value::String(s) => Some(s.clone()),
                                Value::Number(n) => n.as_i64().map(|s| crate::agents::rfc3339_from_unix(s)),
                                _ => None,
                            });
                            windows.push(RateLimitWindow {
                                window: name,
                                used_percent: w.get("used_percent").and_then(Value::as_f64),
                                resets_at: resets,
                                // The window's length; it ends at `resets_at`.
                                period_s: minutes.and_then(|m| m.checked_mul(60)).filter(|s| *s > 0),
                                observed_at: ts.map(str::to_owned),
                                ..Default::default()
                            });
                        }
                    }
                    if !windows.is_empty() {
                        p.set_info(|i| i.rate_limits = windows);
                    }
                }
                Outcome::Mapped
            }
            "thread_goal_updated" => {
                let goal = goal_of(rec.get("/payload/goal"), ts);
                p.set_facts(|f| f.goal = Some(goal));
                Outcome::Mapped
            }
            // A future Codex may write the app-server's `thread/goal/cleared` as a record.
            "thread_goal_cleared" => {
                p.set_facts(|f| f.goal = None);
                Outcome::Mapped
            }
            "thread_rolled_back" => {
                p.upsert(
                    format!("b{}", rec.offset),
                    rec.pos(),
                    ts,
                    ItemBody::Boundary(Boundary {
                        reason: BoundaryReason::RolledBack,
                        detail: None,
                        turns_hidden: rec.u64("/payload/num_turns").map(|n| n as u32),
                    }),
                );
                Outcome::Mapped
            }
            "thread_settings_applied" => {
                let s = rec.get("/payload/thread_settings");
                let model = s.get("model").and_then(Value::as_str).map(str::to_owned);
                let effort = s.get("reasoning_effort").or_else(|| s.get("effort")).and_then(Value::as_str).map(str::to_owned);
                let approval = s.get("approval_policy").and_then(Value::as_str).map(str::to_owned);
                self.setting(p, rec, SettingCategory::Model, model.as_deref());
                self.setting(p, rec, SettingCategory::Effort, effort.as_deref());
                self.setting(p, rec, SettingCategory::ApprovalPolicy, approval.as_deref());
                Outcome::Mapped
            }
            "context_compacted" => self.compaction(p, rec, None),
            "patch_apply_end" => {
                let Some(call) = rec.str("/payload/call_id") else {
                    return Outcome::Hidden("orphan_result");
                };
                let files = file_changes(rec.get("/payload/changes"));
                let status = rec.str("/payload/status");
                let success = rec.get("/payload/success").as_bool();
                let stderr = rec.str("/payload/stderr").and_then(first_line);
                let item = tool_item(call);
                if !p.has(&item) {
                    self.new_tool(p, rec, call, "apply_patch", ToolKind::Edit, None, None, None);
                }
                p.tool(&item, |tc| {
                    if !files.is_empty() {
                        tc.display = Some(ToolDisplay::Diff { files });
                    }
                    tc.state = match (status, success) {
                        (Some("declined"), _) => ToolState::Rejected,
                        (Some("failed"), _) | (_, Some(false)) => ToolState::Failed,
                        (Some("completed"), _) | (_, Some(true)) => ToolState::Succeeded,
                        (Some(other), _) => ToolState::from(other),
                        _ => tc.state.clone(),
                    };
                    if tc.state == ToolState::Failed {
                        tc.error = stderr;
                    }
                });
                Outcome::Merged
            }
            "mcp_tool_call_end" => {
                let Some(call) = rec.str("/payload/call_id") else {
                    return Outcome::Hidden("orphan_result");
                };
                let item = tool_item(call);
                let server = rec.str("/payload/invocation/server").unwrap_or_default().to_owned();
                let tool = rec.str("/payload/invocation/tool").unwrap_or_default().to_owned();
                let created = !p.has(&item);
                if created {
                    let input = p.body(rec, "/payload/invocation/arguments", Render::Json);
                    self.new_tool(p, rec, call, &format!("mcp__{server}__{tool}"), ToolKind::Mcp, Some(ToolDisplay::Mcp { server, tool, resource_uri: None }), None, input);
                }
                let (ptr, failed) = if rec.get("/payload/result/Err").is_null() {
                    ("/payload/result/Ok/content", false)
                } else {
                    ("/payload/result/Err", true)
                };
                let output = p.body(rec, ptr, Render::Text);
                p.tool(&item, |tc| {
                    tc.state = if failed { ToolState::Failed } else { ToolState::Succeeded };
                    if failed {
                        tc.error = output.as_ref().and_then(|b| b.text.as_deref()).and_then(first_line);
                    }
                    tc.output = output;
                });
                if created { Outcome::Mapped } else { Outcome::Merged }
            }
            "web_search_end" => {
                let Some(call) = rec.str("/payload/call_id") else {
                    return Outcome::Hidden("orphan_result");
                };
                let item = tool_item(call);
                let query = rec.str("/payload/query").map(str::to_owned);
                let created = !p.has(&item);
                if created {
                    self.new_tool(p, rec, call, "web_search", ToolKind::Fetch, Some(ToolDisplay::Web { op: WebOp::Search, url: None, query: query.clone(), status_code: None, bytes: None, results: vec![] }), query, None);
                }
                p.tool(&item, |tc| tc.state = ToolState::Succeeded);
                if created { Outcome::Mapped } else { Outcome::Merged }
            }
            "exec_command_end" => {
                let Some(call) = rec.str("/payload/call_id") else {
                    return Outcome::Hidden("orphan_result");
                };
                let code = rec.get("/payload/exit_code").as_i64();
                let status = rec.str("/payload/status");
                let output = p.body(rec, "/payload/aggregated_output", Render::Text);
                let dur = rec.u64("/payload/duration/secs").map(|s| s * 1000);
                let item = tool_item(call);
                let cmd = shell_command(rec.get("/payload/command"));
                if !p.has(&item) {
                    self.new_tool(p, rec, call, "exec_command", ToolKind::Execute, Some(ToolDisplay::Shell { command: cmd.clone(), cwd: rec.str("/payload/cwd").map(str::to_owned), description: None, exit_code: None, task_id: None }), first_line(&cmd), None);
                }
                let parsed = parsed_display(rec.get("/payload/parsed_cmd"), rec.str("/payload/cwd"));
                p.tool(&item, |tc| {
                    if let Some(ToolDisplay::Shell { exit_code, .. }) = &mut tc.display {
                        *exit_code = code;
                    }
                    if let Some((kind, display)) = parsed {
                        tc.kind = kind;
                        tc.display = Some(display);
                        if tc.summary.is_none() {
                            tc.summary = first_line(&cmd);
                        }
                    }
                    tc.state = match status {
                        Some("declined") => ToolState::Rejected,
                        Some("failed") => ToolState::Failed,
                        _ if code.is_some_and(|c| c != 0) => ToolState::Failed,
                        _ => ToolState::Succeeded,
                    };
                    if output.is_some() {
                        tc.output = output;
                    }
                    if dur.is_some() {
                        tc.duration_ms = dur;
                    }
                });
                Outcome::Merged
            }
            "entered_review_mode" | "exited_review_mode" => {
                let text = if t == "entered_review_mode" {
                    rec.str("/payload/user_facing_hint").unwrap_or("Review started").to_owned()
                } else {
                    rec.str("/payload/review_output/overall_explanation").unwrap_or("Review finished").to_owned()
                };
                review_notice(p, rec, ts, text);
                Outcome::Mapped
            }
            "sub_agent_activity" => {
                let v = rec.get("/payload").clone();
                let id = rec.str("/payload/event_id").map(str::to_owned);
                self.sub_agent_activity(p, rec, &v, id.as_deref())
            }
            "item_completed" => self.turn_item(p, rec),
            "warning" | "error" | "stream_error" => {
                let text = rec.str("/payload/message").unwrap_or_default().to_owned();
                p.upsert(
                    format!("i{}", rec.offset),
                    rec.pos(),
                    ts,
                    ItemBody::Notice(Notice { text, level: Some(if t == "warning" { NoticeLevel::Warning } else { NoticeLevel::Error }), source_label: None, attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
                );
                Outcome::Mapped
            }
            other => {
                let label = format!("event_msg:{other}");
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        }
    }

    /// Paginated rollouts: `item_completed` with a `TurnItem`.
    fn turn_item(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let item = rec.get("/payload/item");
        let t = item.get("type").and_then(Value::as_str).unwrap_or("");
        let iid = item.get("id").and_then(Value::as_str).map(str::to_owned).unwrap_or(format!("{}", rec.offset));
        match t {
            // `/review`: the review runs as a sub-agent whose items Codex also
            // writes here (under the sub-agent's `thread_id`), its own prompt
            // first: Codex's review instructions, not a message the user
            // typed (observed 0.170). A review turn takes no
            // steering, so no user message comes in between.
            "UserMessage" | "userMessage" if self.in_review => Outcome::Hidden("review_prompt"),
            "UserMessage" | "userMessage" => {
                // Text of `content[]` (`{type:"text", text}`).
                let text: Vec<&str> = item
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                    .collect();
                let joined = text.join("\n");
                // An answer to an asynchronous question: recorded on the
                // question's call, and shown as an answer to it (a request
                // record: "Answered", the question, the answer), not as a
                // message the user typed.
                let replies = async_replies(&joined);
                if let Some(replies) = &replies {
                    for (call, index, question, answer) in replies {
                        let qid = QuestionId::from(format!("q{index}"));
                        p.tool(&tool_item(call), |tc| {
                            if let Some(ToolDisplay::Question { answers, .. }) = &mut tc.display {
                                answers.retain(|a| a.question_id.as_ref() != Some(&qid));
                                answers.push(RecordedAnswer {
                                    question_id: Some(qid.clone()),
                                    question: Some(question.clone()),
                                    answers: vec![answer.clone()],
                                    secret: None,
                                });
                            }
                        });
                    }
                }
                let images: Vec<(String, Option<String>)> = item
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.get("path").and_then(Value::as_str).map(|p| (p.to_owned(), None)))
                    .collect();
                let sizes = self.user_image_sizes(images.len());
                let id = format!("u:{iid}");
                let pos = rec.pos();
                let running = p.current_turn().is_some_and(|t| t.state == TurnState::Running);
                // A further prompt inside a running turn that already has one.
                let steered = running && p.current_turn().is_some_and(|t| t.origin.as_ref().and_then(|o| o.item_id.as_ref()).is_some());
                if !running {
                    p.begin_turn(format!("turn@{}", rec.offset), pos, ts, TurnOriginKind::Prompt, Some(&id));
                } else {
                    let iid2 = ItemId::from(id.as_str());
                    p.with_turn(|t| {
                        if t.origin.as_ref().and_then(|o| o.item_id.as_ref()).is_none() {
                            t.origin = Some(TurnOrigin { kind: TurnOriginKind::Prompt, item_id: Some(iid2), task_id: None, label: None });
                        }
                    });
                }
                if let Some(replies) = replies {
                    for (n, (_, _, question, answer)) in replies.into_iter().enumerate() {
                        let rid = if n == 0 { id.clone() } else { format!("{id}#{n}") };
                        p.upsert(
                            rid,
                            pos + n as u64,
                            ts,
                            ItemBody::RequestRecord(RequestRecord {
                                request_kind: RequestKind::Question,
                                decision: Decision { outcome: RequestOutcome::Answered, label: Some(answer), text: None },
                                title: Some(question),
                            }),
                        );
                    }
                    return Outcome::Mapped;
                }
                let mut blocks = vec![];
                if !joined.is_empty() {
                    blocks.push(Block::Text { body: p.body_text(rec, "/payload/item/content", Render::Text, &joined, None) });
                }
                for ((path, mime), size) in images.into_iter().zip(sizes) {
                    let (width, height) = size.unzip();
                    blocks.push(Block::Image(MediaBlock { content: None, mime, name: None, width, height, path: Some(path), size: None, attachment_id: None }));
                }
                // A message recorded inside a running turn was taken into it
                // (typed while Codex worked: Codex 0.170 adds it to the turn).
                let delivery = steered.then_some(Delivery::Steer);
                p.upsert(id, pos, ts, ItemBody::UserMessage(UserMessage { blocks, delivery, command_id: None }));
                Outcome::Mapped
            }
            "AgentMessage" | "agentMessage" => {
                // The message an asynchronous question emits (its text is
                // the question and options again): the question's call
                // shows it.
                if item.get("questions").is_some_and(Value::is_array) {
                    return Outcome::Hidden("async_question_message");
                }
                let ptr = if item.get("text").is_some() { "/payload/item/text" } else { "/payload/item/content" };
                let Some(body) = p.body(rec, ptr, Render::Text) else { return Outcome::Hidden("empty_message") };
                p.ensure_turn(format!("turn@{}", rec.offset), rec.offset * 256, ts);
                let final_answer = (item.get("phase").and_then(Value::as_str) == Some("final_answer")).then_some(true);
                let phase = item.get("phase").and_then(Value::as_str).map(|ph| match ph {
                    "commentary" => MessagePhase::Commentary,
                    "final_answer" | "partial_answer" => MessagePhase::Answer,
                    o => MessagePhase::from(o),
                });
                let model = p.info().setting(&SettingCategory::Model).map(|s| s.value.clone());
                p.upsert(format!("m:{iid}"), rec.pos(), ts, ItemBody::AssistantMessage(AssistantMessage { blocks: vec![Block::Text { body }], phase, model, ending: None, streaming: None, author: None, final_answer }));
                Outcome::Mapped
            }
            "Reasoning" | "reasoning" => Outcome::Hidden("duplicate_of_response_item"),
            "Plan" | "plan" => {
                let body = p.body(rec, "/payload/item/text", Render::Text);
                self.new_tool(p, rec, &format!("plan:{iid}"), "plan", ToolKind::Plan, Some(ToolDisplay::Plan { body, path: None, edited_by_user: None }), None, None);
                p.tool(&tool_item(&format!("plan:{iid}")), |tc| tc.state = ToolState::Succeeded);
                Outcome::Mapped
            }
            "ContextCompaction" | "contextCompaction" => self.compaction(p, rec, None),
            "CommandExecution" | "commandExecution" | "FileChange" | "fileChange" | "McpToolCall" | "mcpToolCall" | "WebSearch" | "webSearch"
            | "CollabAgentToolCall" | "collabAgentToolCall" | "DynamicToolCall" | "dynamicToolCall" | "FunctionCallOutput" | "functionCallOutput"
            | "ImageView" | "imageView" | "ImageGeneration" | "imageGeneration" => {
                // A `!` command the user ran (`source: user_shell`).
                let user_shell = matches!(t, "CommandExecution" | "commandExecution") && matches!(item.get("source").and_then(Value::as_str), Some("user_shell" | "userShell"));
                let shell_cmd = user_shell.then(|| shell_command(item.get("command").unwrap_or(&Value::Null)));
                let iid = match &shell_cmd {
                    Some(c) => self.shell_twin(c, false).unwrap_or(iid),
                    None => iid,
                };
                let call = tool_item(&iid);
                let status = item.get("status").and_then(Value::as_str);
                let state = match status {
                    Some("completed") => Some(ToolState::Succeeded),
                    Some("failed") => Some(ToolState::Failed),
                    Some("declined") => Some(ToolState::Rejected),
                    Some("interrupted") => Some(ToolState::Interrupted),
                    Some("inProgress") | Some("in_progress") => Some(ToolState::Running),
                    Some(o) => Some(ToolState::from(o)),
                    None => None,
                };
                let collab = item.get("tool").and_then(Value::as_str);
                let spawn = matches!(t, "CollabAgentToolCall" | "collabAgentToolCall") && matches!(collab, Some("spawnAgent" | "spawn_agent"));
                if spawn {
                    let prompt = item.get("prompt").and_then(Value::as_str).and_then(first_line);
                    let model = item.get("model").and_then(Value::as_str).map(str::to_owned);
                    Self::spawn_task(p, &iid, prompt, None, model, ts);
                }
                let threads: Vec<String> = ["receiverThreadIds", "receiver_thread_ids"]
                    .iter()
                    .filter_map(|k| item.get(*k).and_then(Value::as_array))
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                for th in &threads {
                    if spawn {
                        self.link_child(th, None, &iid);
                    } else if !self.thread_task.contains_key(th) {
                        self.wanted_children.push((th.clone(), call.clone()));
                    }
                }
                // v1 states of the agents the call names (`agentsStates`).
                for (th, st) in item.get("agentsStates").or_else(|| item.get("agents_states")).and_then(Value::as_object).into_iter().flatten() {
                    let Some(task) = self.thread_task.get(th).cloned() else { continue };
                    let status = st.get("status").and_then(Value::as_str).or_else(|| st.as_str()).unwrap_or("");
                    let state = match status {
                        "completed" => TaskState::Completed,
                        "errored" | "not_found" => TaskState::Failed,
                        "interrupted" => TaskState::Interrupted,
                        "shutdown" => TaskState::Stopped,
                        _ => continue,
                    };
                    let (end, msg) = (ts.map(str::to_owned), st.get("message").and_then(Value::as_str).map(crate::content::bounded));
                    Self::update_task(p, &task, |t| {
                        t.state = state;
                        t.ended_at = end;
                        if msg.is_some() {
                            t.summary = msg;
                        }
                    });
                }
                let created = !p.has(&call);
                if created {
                    let name = match t {
                        "CommandExecution" | "commandExecution" => "exec_command",
                        "FileChange" | "fileChange" => "apply_patch",
                        "WebSearch" | "webSearch" => "web_search",
                        "ImageView" | "imageView" => "view_image",
                        "ImageGeneration" | "imageGeneration" => "image_generation",
                        _ => item.get("tool").and_then(Value::as_str).unwrap_or(t),
                    };
                    let (kind, mut display, summary) = tool_meta(name, item.get("server").and_then(Value::as_str), item);
                    let name = if user_shell { "user_shell" } else { name };
                    if spawn {
                        display = Some(ToolDisplay::Task {
                            task_id: TaskId::from(iid.as_str()),
                            agent_type: None,
                            description: item.get("prompt").and_then(Value::as_str).map(str::to_owned),
                            background: None,
                        });
                    }
                    // An item of a turn that has already ended (a background
                    // command finishing after an interrupt, Codex 0.170) stays
                    // in that turn instead of starting one of its own.
                    let ended = rec
                        .str("/payload/turn_id")
                        .map(|t| TurnId::from(format!("turn:{t}")))
                        .filter(|t| p.turn(t).is_some_and(|t| t.state != TurnState::Running));
                    match ended {
                        Some(turn) => {
                            self.new_tool_in(p, rec, &iid, name, kind, display, summary, &turn);
                        }
                        None => {
                            self.new_tool(p, rec, &iid, name, kind, display, summary, None);
                            if user_shell {
                                Self::shell_turn(p, &call);
                            }
                        }
                    }
                    if let Some(c) = shell_cmd {
                        self.shell_pending = Some((c, iid.clone(), false));
                    }
                }
                let code = item.get("exitCode").or_else(|| item.get("exit_code")).and_then(Value::as_i64);
                // camelCase (app-server items) or snake_case (rollout items, Codex 0.170).
                let out = p
                    .body(rec, "/payload/item/aggregatedOutput", Render::Text)
                    .or_else(|| p.body(rec, "/payload/item/aggregated_output", Render::Text));
                // Codex 0.170 writes the cwd of a CommandExecution as a file URL.
                let cwd_owned = item.get("cwd").and_then(Value::as_str).map(path_of_file_url);
                let cwd = cwd_owned.as_deref();
                let parsed = parsed_display(item.get("parsedCmd").or_else(|| item.get("parsed_cmd")).unwrap_or(&Value::Null), cwd);
                let files = if matches!(t, "FileChange" | "fileChange") { file_changes(item.get("changes").unwrap_or(&Value::Null)) } else { vec![] };
                let dur = item
                    .get("durationMs")
                    .and_then(Value::as_u64)
                    .or_else(|| item.pointer("/duration/secs").and_then(Value::as_u64).map(|s| s * 1000 + item.pointer("/duration/nanos").and_then(Value::as_u64).unwrap_or(0) / 1_000_000));
                let failed_by_code = code.is_some_and(|c| c != 0);
                let image = match t {
                    "ImageView" | "imageView" => item.get("path").and_then(Value::as_str).map(|path| viewed_image(path, p.info().cwd.as_deref())),
                    "ImageGeneration" | "imageGeneration" => generated_image(p, rec, "/payload/item"),
                    _ => None,
                };
                p.tool(&call, |tc| {
                    if let Some(img) = image {
                        merge_one(&mut tc.images, img);
                    }
                    if let Some(s) = state {
                        tc.state = if s == ToolState::Succeeded && failed_by_code { ToolState::Failed } else { s };
                    } else if !tc.state.is_final() {
                        tc.state = ToolState::Succeeded;
                    }
                    if let Some(ToolDisplay::Shell { exit_code, cwd: shell_cwd, .. }) = &mut tc.display {
                        if code.is_some() {
                            *exit_code = code;
                        }
                        if shell_cwd.is_none() {
                            *shell_cwd = cwd.map(str::to_owned);
                        }
                    }
                    if let Some((kind, display)) = parsed {
                        tc.kind = kind;
                        tc.display = Some(display);
                    }
                    if !files.is_empty() {
                        tc.display = Some(ToolDisplay::Diff { files });
                    }
                    if out.is_some() {
                        tc.output = out;
                    }
                    if dur.is_some() {
                        tc.duration_ms = dur;
                    }
                });
                if created { Outcome::Mapped } else { Outcome::Merged }
            }
            "SubAgentActivity" | "subAgentActivity" => {
                let v = item.clone();
                self.sub_agent_activity(p, rec, &v, Some(iid.as_str()))
            }
            // The paginated twins of `entered_review_mode` / `exited_review_mode`.
            // `/review` writes no `task_started` for its own turn: entering
            // review starts it.
            "EnteredReviewMode" | "enteredReviewMode" | "ExitedReviewMode" | "exitedReviewMode" => {
                let entered = matches!(t, "EnteredReviewMode" | "enteredReviewMode");
                let running = p.current_turn_id().and_then(|c| p.turn(c)).is_some_and(|t| t.state == TurnState::Running);
                if entered && !running {
                    if let Some(turn) = rec.str("/payload/turn_id") {
                        p.begin_turn(format!("turn:{turn}"), rec.offset * 256, ts, TurnOriginKind::Indeterminate, None);
                    }
                }
                self.in_review = entered;
                review_notice(p, rec, ts, review_item_text(item, entered));
                Outcome::Mapped
            }
            "HookPrompt" | "hookPrompt" => {
                let body = p.body(rec, "/payload/item/fragments", Render::Text);
                p.upsert(format!("h:{iid}"), rec.pos(), ts, ItemBody::Hook(HookRun { outcome: HookOutcome::Passed, event: None, name: None, exit_code: None, duration_ms: None, output: body, target: None }));
                Outcome::Mapped
            }
            other => {
                let label = format!("item:{other}");
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        }
    }

    fn find_rollout(&self, thread: &str) -> Option<PathBuf> {
        let root = self.sessions_root.as_ref()?;
        let suffix = format!("-{thread}.jsonl");
        let mut seen = 0;
        let years = std::fs::read_dir(root).ok()?;
        for y in years.flatten() {
            for m in std::fs::read_dir(y.path()).ok()?.flatten() {
                for d in std::fs::read_dir(m.path()).ok()?.flatten() {
                    for f in std::fs::read_dir(d.path()).ok()?.flatten() {
                        seen += 1;
                        if seen > 20_000 {
                            return None;
                        }
                        let n = f.file_name();
                        let n = n.to_string_lossy();
                        if n.starts_with("rollout-") && n.ends_with(&suffix) {
                            return Some(f.path());
                        }
                    }
                }
            }
        }
        None
    }
}

impl Format for Codex {
    fn label(&self, v: &Value) -> String {
        let t = v.get("type").and_then(Value::as_str).unwrap_or("<untyped>");
        match t {
            "event_msg" | "response_item" => format!("{t}:{}", v.pointer("/payload/type").and_then(Value::as_str).unwrap_or("")),
            other => other.to_owned(),
        }
    }

    fn record(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let out = self.map(p, rec);
        // Any record is the turn not being silent: the grace starts again.
        self.quiet_since = self.compact_due.then(clock::now);
        self.sync_compacting(p);
        out
    }

    fn settle(&mut self, p: &mut Projection) {
        // Time passes without records: the grace and the bound are judged here too.
        self.sync_compacting(p);
        self.sync_limit(p);
        let mut wanted: Vec<(String, ItemId, u32)> = std::mem::take(&mut self.wanted_children).into_iter().map(|(t, i)| (t, i, 0)).collect();
        if !self.retry_children.is_empty() && self.retry_at.is_none_or(|at| at.elapsed() >= CHILD_RETRY) {
            wanted.append(&mut self.retry_children);
            self.retry_at = Some(std::time::Instant::now());
        }
        if wanted.is_empty() {
            return;
        }
        for (thread, item, tries) in wanted {
            if self.children.contains_key(&thread) {
                continue;
            }
            let Some(path) = self.find_rollout(&thread) else {
                if tries + 1 < CHILD_TRIES {
                    self.retry_children.push((thread, item, tries + 1));
                }
                continue;
            };
            {
                self.children.insert(
                    thread.clone(),
                    Child {
                        key: thread,
                        path,
                        task_id: Some(TaskId::from(item.as_str().trim_start_matches("t:"))),
                        launched_by: Some(item),
                        interim_at: None,
                        ended_at: None,
                    },
                );
            }
        }
    }

    fn children(&self) -> Vec<Child> {
        self.children.values().cloned().collect()
    }
}

impl Codex {
    /// `facts.compacting`: inferred, so conservative. The limit was reached, no
    /// call of the turn runs, nothing was recorded for `COMPACT_GRACE`, and not yet for
    /// `COMPACT_BOUND` (then the plain working row: a compaction that long is more likely a guess
    /// gone wrong than a compaction).
    fn sync_compacting(&self, p: &mut Projection) {
        let tool_runs = p.current_turn_id().is_some_and(|t| {
            p.turn_item_ids(t).iter().any(|id| matches!(p.item(id).map(|i| &i.body), Some(ItemBody::ToolCall(tc)) if !tc.state.is_final()))
        });
        let quiet = self.quiet_since.map(|at| clock::now().saturating_duration_since(at));
        let compacting = self.compact_due && !tool_runs && quiet.is_some_and(|q| q >= COMPACT_GRACE && q < COMPACT_BOUND);
        p.set_facts(|f| f.compacting = compacting);
    }

    /// The usage limit a turn failed on: the window of the last `rate_limits`
    /// that is used up (`used_percent` ≥ 100; of several, the one that resets last), its
    /// reset time, the error's message and `rate_limit_reached_type`. No window used up in
    /// the last snapshot: no window and no time (never guessed).
    fn limit_of(&self, p: &Projection, message: Option<String>) -> LimitState {
        let hit = p
            .info()
            .rate_limits
            .iter()
            .filter(|w| w.used_percent.is_some_and(|u| u >= 100.0))
            .max_by_key(|w| w.resets_at.as_deref().and_then(crate::agents::unix_ms_from_rfc3339).unwrap_or(i64::MIN));
        LimitState {
            window: hit.map(|w| w.window.clone()),
            resets_at: hit.and_then(|w| w.resets_at.clone()),
            continues_at: None,
            auto_continue: None,
            message,
            limit_type: self.limit_type.clone(),
        }
    }

    /// A limit whose reset time has passed is over (judged on every record and poll).
    fn sync_limit(&self, p: &mut Projection) {
        let over = p
            .facts()
            .limit
            .as_ref()
            .and_then(|l| l.resets_at.as_deref())
            .and_then(crate::agents::unix_ms_from_rfc3339)
            .is_some_and(|at| at <= clock::unix_ms());
        if over {
            p.set_facts(|f| f.limit = None);
        }
    }

    fn map(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let t = rec.str("/type").unwrap_or("");
        // Paginated rollouts number their lines (`ordinal`); legacy ones
        // are counted.
        let ordinal = rec.get("/ordinal").as_u64().unwrap_or(self.records);
        self.records += 1;
        if t != "session_meta" && self.inherited_until.is_some_and(|start| ordinal < start) {
            return Outcome::Hidden("inherited_context");
        }
        // A response's usage record carries the turn's running total
        // (`turn_token_usage`, observed 0.170):
        // the latest one is the turn's usage.
        if t == "token_usage_record" {
            let tu = rec.get("/payload/turn_token_usage");
            let turn = rec.str("/payload/turn_id").map(|i| TurnId::from(format!("turn:{i}"))).filter(|t| p.turn(t).is_some()).or_else(|| p.current_turn_id().cloned());
            if let (true, Some(turn)) = (tu.is_object(), turn) {
                let u = usage_of(tu);
                p.turn_mut(&turn, |t| t.usage = Some(u));
                return Outcome::Mapped;
            }
            return Outcome::Hidden("bookkeeping");
        }
        if BOOKKEEPING.contains(&t) {
            return Outcome::Hidden("bookkeeping");
        }
        match t {
            "session_meta" => {
                if let Some(start) = rec.get("/payload/subagent_history_start_ordinal").as_u64() {
                    self.inherited_until = Some(start);
                }
                let cwd = rec.str("/payload/cwd").map(str::to_owned);
                let started = rec.str("/payload/timestamp").or_else(|| rec.str("/timestamp")).map(str::to_owned);
                let branch = rec.str("/payload/git/branch").map(str::to_owned);
                let account = account_key(rec.str("/payload/creator_user_id"), rec.str("/payload/creator_account_id"));
                if let Some(v) = rec.str("/payload/cli_version") {
                    let v = v.to_owned();
                    p.set_facts(|f| f.agent_version = Some(v));
                }
                p.set_info(|i| {
                    if cwd.is_some() {
                        i.cwd = cwd;
                    }
                    if account.is_some() {
                        i.account = account;
                    }
                    if i.started_at.is_none() {
                        i.started_at = started;
                    }
                    if branch.is_some() {
                        i.branch = branch;
                    }
                });
                Outcome::Mapped
            }
            "turn_context" => {
                let model = rec.str("/payload/model").map(str::to_owned);
                let effort = rec.str("/payload/effort").map(str::to_owned);
                let approval = rec.str("/payload/approval_policy").map(str::to_owned);
                let sandbox = rec
                    .str("/payload/sandbox_policy/type")
                    .or_else(|| rec.str("/payload/sandbox_policy/mode"))
                    .or_else(|| rec.str("/payload/sandbox_policy"))
                    .map(str::to_owned);
                let mode = rec
                    .str("/payload/collaboration_mode/mode")
                    .or_else(|| rec.str("/payload/collaboration_mode/kind"))
                    .or_else(|| rec.str("/payload/collaboration_mode"))
                    .map(str::to_owned);
                self.setting(p, rec, SettingCategory::Model, model.as_deref());
                self.setting(p, rec, SettingCategory::Effort, effort.as_deref());
                self.setting(p, rec, SettingCategory::ApprovalPolicy, approval.as_deref());
                self.setting(p, rec, SettingCategory::Sandbox, sandbox.as_deref());
                self.setting(p, rec, SettingCategory::Mode, mode.as_deref());
                self.settings_seen = true;
                if let Some(c) = rec.str("/payload/cwd").map(str::to_owned) {
                    p.set_info(|i| i.cwd = Some(c));
                }
                Outcome::Mapped
            }
            "response_item" => {
                // The model answers again: a compaction the token count announced is over
                // (a tool's output, a prompt or context is not the model's).
                let model_output = match rec.str("/payload/type") {
                    Some("message") => rec.str("/payload/role") == Some("assistant"),
                    Some(t) => !t.ends_with("_output"),
                    None => false,
                };
                if model_output {
                    self.compact_due = false;
                }
                self.response_item(p, rec)
            }
            "event_msg" => self.event(p, rec),
            "compacted" => self.compaction(p, rec, Some("/payload/message")),
            "inter_agent_communication" => {
                let text = rec.str("/payload/content").unwrap_or_default().to_owned();
                let encrypted = rec.get("/payload/encrypted_content").is_string();
                let author = rec.str("/payload/author").map(str::to_owned);
                let recipient = rec.str("/payload/recipient").map(str::to_owned);
                self.agent_message(p, rec, author, recipient, vec![text], encrypted)
            }
            other => {
                let label = if other.is_empty() { "<untyped>".to_owned() } else { other.to_owned() };
                p.unsupported(rec, label.clone(), rec.get("/payload/encrypted_content").is_string());
                Outcome::Unsupported(label)
            }
        }
    }
}
