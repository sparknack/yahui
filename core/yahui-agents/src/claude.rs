//! Claude Code session files (`~/.claude/projects/<project>/<session>.jsonl`,
//! sub-agents in `<session>/subagents/agent-<id>.jsonl`). Facts from
//! Claude Code's published SDK types and documentation and from real
//! session files (structure only).
//!
//! Records are projected in file order. Claude writes each content block of
//! one API message as its own `assistant` record (same `message.id`); text
//! blocks of one message become one `assistant_message` item, a `tool_use`
//! and its `tool_result` one `tool_call` item. The `parentUuid` chain is not
//! used to prune branches: parallel tool results branch it on every turn,
//! and rewinds were not observed. It only says which message a `file`
//! attachment belongs to.

use crate::content::{first_line, Render};
use crate::follower::{Child, Format, Outcome};
use crate::projection::{Facts, Projection, Rec};
use crate::tools;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use yahui_protocol::agent::*;

pub const KIND: &str = "claude";

/// Attachment kinds that only carry model context (K04: dropped by the
/// source) or the harness's own bookkeeping.
const MODEL_CONTEXT: &[&str] = &[
    "edited_text_file",
    "environment",
    "date",
    "model",
    "session_context",
    "credential_org",
    "remote_session_change",
    "deferred_tools_delta",
    "mcp_instructions_delta",
    "agent_listing_delta",
    "skill_listing",
    "tool_hosts_notice",
    "task_reminder",
    "silent_turn_reminder",
    "total_tokens_reminder",
    "compact_file_reference",
    "nested_memory",
    "read_truncation_notice",
    "instructions",
    "critical_system_reminder",
    "companion_intro",
    "hook_additional_context",
    "plan_mode",
    "plan_mode_exit",
    // Plan mode entered again (2.1.332): the plan file for the model.
    "plan_mode_reentry",
    // The plan carried into the context after a compaction (2.1.332).
    "plan_file_reference",
    "todo_reminder",
    // How auto mode behaves, for the model (2.1.346: boolean fields only).
    "auto_mode",
];
const BOOKKEEPING_ATTACHMENTS: &[&str] = &[
    "deferred_tools_record",
    "prompt_snapshot",
    "thinking_drop",
    "token_usage",
];
const BOOKKEEPING_TYPES: &[&str] = &[
    "last-prompt",
    "atis-latch",
    "tools-used",
    "frame-link",
    "mode",
    "file-history-snapshot",
    // A checkpoint backup of one edited file (2.1.332).
    "file-history-delta",
    "progress",
    "api-request",
    "api-request-blob",
    "api-request-shape",
    // Where the next API request goes (2.1.346: `provider`, `credential`;
    // one before each request, no uuid).
    "api-request-route",
    "bridge-session",
    "agent-setting",
    // The session moved into a background job (2.1.337): names the job's
    // own session.
    "continued-in",
];

/// A local command's output was written: the command ran in Claude Code
/// itself (no model call), so the turn it opened is over.
fn end_local_command(p: &mut Projection, ts: Option<&str>) {
    p.with_turn(|t| {
        let by_command = t.origin.as_ref().and_then(|o| o.item_id.as_ref()).is_some_and(|i| i.as_str().starts_with("c:"));
        if t.state == TurnState::Running && by_command {
            t.state = TurnState::Ended;
            t.outcome = Some(TurnOutcome::Completed);
            t.ended_at = ts.map(str::to_owned);
        }
    });
}

/// The title a record of type `t` sets: `(true, …)` for `custom-title`
/// (the user's own, which no generated title replaces), `(false, …)` for
/// `ai-title`, `summary` and `agent-name` (generated); `None` for any
/// other record. The reader and the bounded read ([`title_of`]) both go by
/// it.
fn title_record(t: &str, v: &Value) -> Option<(bool, Option<String>)> {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).map(str::to_owned);
    match t {
        "custom-title" => Some((true, s("/customTitle"))),
        "ai-title" | "summary" | "agent-name" => Some((false, s("/aiTitle").or_else(|| s("/summary")).or_else(|| s("/agentName")))),
        _ => None,
    }
}

/// The session's title from the last [`TITLE_TAIL`](crate::agents::TITLE_TAIL)
/// bytes of its file ([`AgentDef::title`](crate::agents::AgentDef::title)),
/// by the reader's rule over the title records there; `None` when there
/// are none. Each title is a record of its own, written when it is set.
pub fn title_of(path: &Path, _session: &str) -> Option<Option<String>> {
    let needles: [&[u8]; 4] = [b"\"custom-title\"", b"\"ai-title\"", b"\"summary\"", b"\"agent-name\""];
    let mut by_user = false;
    let mut found = None;
    for v in crate::agents::tail_records(path, crate::agents::TITLE_TAIL, &needles)? {
        let Some((user, title)) = v.get("type").and_then(Value::as_str).and_then(|t| title_record(t, &v)) else { continue };
        if user || !by_user {
            by_user |= user;
            found = Some(title);
        }
    }
    found
}

pub fn factory(path: &Path) -> Box<dyn Format> {
    Box::new(Claude::new(path))
}

pub struct Claude {
    /// `<session>` directory beside the file (sub-agents, spilled output).
    dir: PathBuf,
    /// Tool item ids by call id, with the tool name.
    tools: HashMap<String, String>,
    /// The user's message each record belongs to, by uuid: a prompt (typed
    /// or steered) owns itself; an attachment or a hidden user record
    /// belongs to the message its parent (`parentUuid`) belongs to. A
    /// compaction's summary owns nothing, so the files it attaches again
    /// are no one's mention.
    message_of: HashMap<String, ItemId>,
    last_command: Option<ItemId>,
    last_compaction: Option<ItemId>,
    mode: Option<String>,
    has_custom_title: bool,
    children: BTreeMap<String, Child>,
    subagents_mtime: Option<std::time::SystemTime>,
    /// Inputs of schedule calls (`ScheduleWakeup`, `Cron*`) until their result.
    schedule_inputs: HashMap<String, Value>,
    /// Inputs of task-list calls (`TaskCreate`, `TaskUpdate`, `TaskGet`,
    /// `TaskList`) until their result.
    task_inputs: HashMap<String, Value>,
    /// The reports of `SubagentHandback` calls until their result.
    handbacks: HashMap<String, Body>,
    /// The task list those calls built, in creation order.
    task_list: Vec<PlanEntry>,
    /// The Stop hooks' summary after the turn's final answer: (turn,
    /// answer, hook). If the agent works on in that turn before its
    /// `turn_duration`, a hook sent it back: the answer was not final.
    stop_blocked: Option<(TurnId, ItemId, ItemId)>,
    /// The notice of the usage limit in `live.limit` (its synthetic error):
    /// the agent's note that it will go on by itself takes its place.
    limit_notice: Option<ItemId>,
    /// Entries Claude Code holds in its queue that are not the user's: its
    /// notices (`<task-notification>` blocks, other agents' messages) and
    /// every `enqueue` made while no turn ran (Claude Code queues a message
    /// the user types only while it works). Never in `live.queue`; kept so
    /// a `dequeue` (which names nothing) is not taken for a held message.
    /// Forgotten when delivered or removed, on `popAll` / `clear`, and when
    /// a turn begins by a prompt typed at idle: Claude Code did not take
    /// them, and no later `dequeue` is theirs.
    private: Vec<String>,
    /// The `enqueue` just read, while no other record followed: a `system`
    /// `agents_killed` next to it says it was Claude Code's line that it
    /// stopped a background agent.
    last_enqueue: Option<String>,
    /// An `agents_killed` just read (its uuid and time), while no other
    /// record followed: the `enqueue` next to it is that line.
    killed: Option<(String, Option<String>)>,
    /// The turn the model's answer ended while Claude Code may still run
    /// its Stop hooks: it is busy (what the user types is queued) until
    /// `turn_duration` (observed at the real end of every turn, after the
    /// hooks and after work a blocking hook sent it back to), an
    /// interrupt, or another turn. Never `stop_hook_summary`: a hook that
    /// sends it back to work writes `preventedContinuation: false` too.
    stop_phase: Option<TurnId>,
    /// Dequeues that may have taken a notification: the next delivered
    /// input says which entry left.
    dequeued: usize,
    /// The entry the last `dequeue` took at once (the first held): Claude
    /// Code's own prompt delivered next says it took that prompt instead.
    took: Option<QueueEntry>,
    /// The `<task-notification>` blocks that ended a task (a hash of each
    /// block's text): the same end comes up to three times, and a copy
    /// after the agent was resumed is not its next end.
    ends_seen: HashSet<u64>,
    /// Claude Code's configuration directory (`<config>/projects/<dir>/<id>.jsonl`):
    /// its `settings.json` may set the window (`window::claude`).
    config: Option<PathBuf>,
    /// The models the window was last derived from (requested, answered).
    window_of: Option<(Option<String>, Option<String>)>,
}

/// At most this many private entries are remembered (one Claude Code
/// drops without a record would otherwise stay until the next prompt).
const PRIVATE_MAX: usize = 32;

/// A `<task-notification>` block: Claude Code's own word that a background
/// task ended (`<status>`) or that a monitor saw something (`<event>`, no
/// status). Measured (one real session, structure only): `<task-id>`,
/// `<tool-use-id>` (often absent for a background agent, whose task id is
/// then its agent id), `<output-file>`, `<status>`, `<summary>`, and for an
/// agent `<note>`, `<result>`, `<usage>` after them.
struct Notification {
    task: String,
    call: Option<String>,
    state: Option<TaskState>,
    summary: Option<String>,
}

/// `PeerMessage.message_type` of a sub-agent's report to its caller: the
/// record's own word (`origin.handback`, the `SubagentHandback` call).
const HANDBACK: &str = "handback";

const NOTIFICATION_OPEN: &str = "<task-notification>";
const NOTIFICATION_CLOSE: &str = "</task-notification>";

/// Whether `text` is Claude Code's notifications: it begins with a block.
fn is_notification(text: &str) -> bool {
    text.trim_start().starts_with(NOTIFICATION_OPEN)
}

/// The fields of one block (`block`: its text). Tags are read before
/// `<result>`: what the agent handed back may quote any tag.
fn parse_block(block: &str) -> Notification {
    let head = block.split("<result>").next().unwrap_or(block);
    Notification {
        task: tag(head, "task-id").unwrap_or_default().to_owned(),
        call: tag(head, "tool-use-id").filter(|c| !c.is_empty()).map(str::to_owned),
        state: notice_state(head),
        summary: tag(head, "summary").map(str::to_owned),
    }
}

/// Every `<task-notification>` block of `text`, in order, each with its
/// fields (one record may carry several, with or without text between
/// them). A block ends at the closing tag that matches its opening one, so
/// a result that quotes whole blocks stays inside its block; one that never
/// closes runs to the end of the text.
fn notifications(text: &str) -> Vec<(&str, Notification)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(NOTIFICATION_OPEN) {
        let body = &rest[at..];
        let mut end = body.len();
        let (mut depth, mut from) = (0usize, 0);
        loop {
            let open = body[from..].find(NOTIFICATION_OPEN).map(|i| from + i);
            let Some(close) = body[from..].find(NOTIFICATION_CLOSE).map(|i| from + i) else { break };
            match open.filter(|o| *o < close) {
                Some(o) => {
                    depth += 1;
                    from = o + NOTIFICATION_OPEN.len();
                }
                None => {
                    depth -= 1;
                    from = close + NOTIFICATION_CLOSE.len();
                    if depth == 0 {
                        end = from;
                        break;
                    }
                }
            }
        }
        out.push((&body[..end], parse_block(&body[..end])));
        rest = &body[end..];
    }
    out
}

/// The state a notification's tags give (`head`: its text before
/// `<result>`). A sub-agent's interim report is `waiting_background`:
/// Claude Code (2.1.332, observed) writes it `<status>completed</status>`
/// like the final one, and says only in words that the agent stopped with
/// background work of its own still running: its `<note>` ("This agent
/// stopped with background work of its own still running. … the result
/// below may be interim.") and its `<summary>` ("Agent "…" is waiting on
/// its own background work"). No structured field was seen to tell the two
/// apart; either sentence marks it (03.04 R83).
fn notice_state(head: &str) -> Option<TaskState> {
    let s = tag(head, "status").map(task_state)?;
    let interim = tag(head, "note").is_some_and(|n| n.contains("background work of its own still running"))
        || tag(head, "summary").is_some_and(|x| x.trim_end().ends_with("is waiting on its own background work"));
    Some(if s == TaskState::Completed && interim { TaskState::WaitingBackground } else { s })
}

/// Another agent's message as Claude Code queues it for the model:
/// `<agent-message from="…">` (another session, as its delivery shows
/// it) or the whole text `<teammate-message>` blocks (agent teams), never
/// a message the user typed.
fn from_agent(text: &str) -> bool {
    let t = text.trim_start();
    t.strip_prefix("<agent-message").is_some_and(|r| r.starts_with(|c: char| c == '>' || c.is_whitespace())) || teammate_messages(text).is_some()
}

fn same_text(a: &str, b: &str) -> bool {
    a.trim() == b.trim()
}

/// The first line of the report `/context` leaves in the session
/// (2.1.332): a hidden (`isMeta`) user record after the command's two
/// `local_command` records.
const CONTEXT_REPORT: &str = "## Context Usage";

/// A token count as the report rounds it: "476", "1.8k", "~480", "1.2M".
fn report_tokens(s: &str) -> Option<u64> {
    let s = s.trim().trim_start_matches('~').replace(',', "");
    let (num, scale) = match s.chars().last()? {
        'k' | 'K' => (&s[..s.len() - 1], 1e3),
        'm' | 'M' => (&s[..s.len() - 1], 1e6),
        _ => (s.as_str(), 1.0),
    };
    let n: f64 = num.trim().parse().ok()?;
    (n.is_finite() && n >= 0.0).then(|| (n * scale).round() as u64)
}

fn category_kind(label: &str) -> ContextCategoryKind {
    match label.to_ascii_lowercase().as_str() {
        "system prompt" => ContextCategoryKind::SystemPrompt,
        "system tools" => ContextCategoryKind::SystemTools,
        "mcp tools" => ContextCategoryKind::McpTools,
        "custom agents" => ContextCategoryKind::Agents,
        "memory files" => ContextCategoryKind::Memory,
        "skills" => ContextCategoryKind::Skills,
        "messages" => ContextCategoryKind::Messages,
        "free space" => ContextCategoryKind::Free,
        "autocompact buffer" => ContextCategoryKind::AutocompactBuffer,
        _ => ContextCategoryKind::Other,
    }
}

/// Claude Code's `/context` report read into a breakdown.
/// The report is Markdown: `**Tokens:** <used> / <window> (<p>%)`, then
/// `### <heading>` sections each holding one table. The categories come
/// from the section whose heading ends "by category"; detail sections are
/// known by their heading, their columns by their header. Unknown
/// sections and rows whose tokens do not read are left out. `None` when
/// the text is not the report or has no category.
pub fn context_breakdown(text: &str) -> Option<ContextBreakdown> {
    let mut lines = text.trim_start().lines();
    if lines.next()?.trim() != CONTEXT_REPORT {
        return None;
    }
    let mut out = ContextBreakdown::default();
    let mut section = String::new();
    let mut header: Option<Vec<String>> = None;
    for line in lines {
        let l = line.trim();
        if let Some(h) = l.strip_prefix("### ") {
            section = h.trim().to_ascii_lowercase();
            if section.ends_with("by category") {
                out.estimated = section.starts_with("estimated").then_some(true);
            }
            header = None;
            continue;
        }
        if let Some(t) = l.strip_prefix("**Tokens:**") {
            let t = t.split('(').next().unwrap_or_default();
            if let Some((used, window)) = t.split_once('/') {
                out.used_tokens = report_tokens(used);
                out.window_tokens = report_tokens(window);
            }
            continue;
        }
        let Some(inner) = l.strip_prefix('|').and_then(|r| r.strip_suffix('|')) else {
            header = None;
            continue;
        };
        let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
        let Some(head) = &header else {
            header = Some(cells.iter().map(|c| c.to_ascii_lowercase()).collect());
            continue;
        };
        if cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':')) {
            continue;
        }
        let col = |name: &str| head.iter().position(|h| h == name).and_then(|i| cells.get(i)).copied();
        let Some(tokens) = head.iter().position(|h| h.starts_with("tokens")).and_then(|i| cells.get(i)).and_then(|c| report_tokens(c)) else {
            continue;
        };
        if section.ends_with("by category") {
            let Some(label) = col("category").filter(|l| !l.is_empty()) else { continue };
            let base = label.strip_suffix("(deferred)").map(str::trim);
            out.categories.push(ContextCategory {
                kind: category_kind(base.unwrap_or(label)),
                label: label.to_owned(),
                tokens,
                percent: col("percentage").and_then(|p| p.trim_end_matches('%').trim().parse().ok()),
                deferred: base.map(|_| true),
            });
            continue;
        }
        // (list, the name's column, the source's column, the count's column)
        let (list, name, source, count) = match section.as_str() {
            "memory files" => (&mut out.memory_files, "path", Some("type"), None),
            "skills" => (&mut out.skills, "skill", Some("source"), None),
            "custom agents" => (&mut out.agents, "agent type", Some("source"), None),
            "mcp tools" => (&mut out.mcp_tools, "tool", Some("server"), None),
            "other mcp tools, by server" => (&mut out.mcp_servers, "server", None, Some("tools")),
            _ => continue,
        };
        let Some(name) = col(name).filter(|n| !n.is_empty()) else { continue };
        list.push(ContextEntry {
            name: name.to_owned(),
            source: source.and_then(col).filter(|s| !s.is_empty()).map(str::to_owned),
            tokens,
            count: count.and_then(col).and_then(|c| c.parse().ok()),
        });
    }
    (!out.categories.is_empty()).then_some(out)
}

/// The latest `/context` report: a reference to its breakdown, with when it
/// was written and the context reading then; a report that does not read
/// removes the one before it.
fn context_report(p: &mut Projection, rec: &Rec, pointer: &str) {
    let found = rec
        .str("/timestamp")
        .zip(p.reference(rec, pointer, Render::ClaudeContext))
        .map(|(at, content)| (at.to_owned(), content));
    p.set_info(|i| match found {
        Some((observed_at, content)) => {
            let c = i.context.get_or_insert_with(ContextUsage::default);
            c.breakdown = Some(ContextBreakdownRef { observed_at, at_used_tokens: c.used_tokens, content });
        }
        None => {
            if let Some(c) = &mut i.context {
                c.breakdown = None;
            }
        }
    });
}

/// A time a schedule result gives: RFC 3339 as written, or epoch milliseconds / seconds
/// (the form is not documented).
fn when(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if crate::agents::unix_ms_from_rfc3339(s).is_some() => Some(s.clone()),
        Value::Number(n) => {
            let n = n.as_i64()?;
            Some(if n > 100_000_000_000 { crate::agents::rfc3339_from_unix_ms(n) } else { crate::agents::rfc3339_from_unix(n) })
        }
        _ => None,
    }
}

fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let a = s.find(&open)? + open.len();
    let b = s[a..].find(&close)? + a;
    Some(s[a..b].trim())
}

/// The model and effort a local command's output says were set: the
/// `/model` picker (`Set model to `X` for this session only with `high`
/// effort`, or `… and saved as your default for new sessions`; the
/// default model's name ends in ` (default)`) and `/effort` (`Set effort
/// level to high (this session only): …`); 2.1.332. Backticks around the
/// values are optional (the record has them, the screen not).
pub fn switched(out: &str) -> Vec<(SettingCategory, String)> {
    let line = out.lines().next().unwrap_or("").trim();
    let clean = |v: &str| v.trim().trim_matches('`').trim().to_owned();
    let mut found = Vec::new();
    if let Some(rest) = line.strip_prefix("Set model to ") {
        let end = [" for this session only", " and saved as", " with "].iter().filter_map(|m| rest.find(m)).min().unwrap_or(rest.len());
        let model = clean(&rest[..end]);
        let model = model.strip_suffix(" (default)").map(|m| clean(m)).unwrap_or(model);
        if !model.is_empty() {
            found.push((SettingCategory::Model, model));
        }
        if let Some(w) = rest[end..].split_once(" with ").and_then(|(_, w)| w.strip_suffix(" effort").or_else(|| w.split_once(" effort").map(|x| x.0))) {
            let e = clean(w);
            if !e.is_empty() && !e.contains(' ') {
                found.push((SettingCategory::Effort, e));
            }
        }
    } else if let Some(rest) = line.strip_prefix("Set effort level to ") {
        let e = clean(rest.split([' ', ':']).next().unwrap_or(""));
        if !e.is_empty() {
            found.push((SettingCategory::Effort, e));
        }
    }
    found
}

/// A `/model` answer's model ([`switched`]) in the form the next reply's
/// `requestedModel` names it, so the model setting means one thing
/// before and after that reply: an id as printed (a gateway's
/// `router/model-a[1m]`, the default row's name without its mark); a
/// first-party model's display name (a family and a version) as its id,
/// its 1M context as `[1m]` (`Sonnet 5.5` → `claude-sonnet-5-5`, `Opus 5.5
/// (1M context)` → `claude-opus-5-5[1m]`). Any other name (a gateway
/// row's display name) stays as printed.
pub fn requested_form(name: &str) -> String {
    const FAMILIES: &[&str] = &["opus", "sonnet", "haiku", "fable", "mythos"];
    let lower = name.trim().to_ascii_lowercase();
    let (base, one_m) = match lower.strip_suffix("(1m context)") {
        Some(b) => (b.trim(), true),
        None => (lower.as_str(), false),
    };
    let version = |v: &str| v.split('.').all(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
    match base.split(' ').collect::<Vec<_>>()[..] {
        [family, v] if FAMILIES.contains(&family) && version(v) => format!("claude-{family}-{}{}", v.replace('.', "-"), if one_m { "[1m]" } else { "" }),
        _ => name.to_owned(),
    }
}

/// A local command's output that refuses the change its command asked for
/// ([`switched`] reads the ones that made it): an environment variable fixes
/// the value for the session, `NAME=value overrides …` anywhere in the
/// first line (2.1.346, `/effort`'s picker applied with `s` while
/// `CLAUDE_CODE_EFFORT_LEVEL` is set: `CLAUDE_CODE_EFFORT_LEVEL=low overrides
/// this session — clear it and medium takes over`; nothing is changed).
/// That line, trimmed and bounded.
pub fn refused(out: &str) -> Option<String> {
    let line = first_line(out)?;
    let variable = |w: &str| w.split_once('=').is_some_and(|(n, v)| !n.is_empty() && !v.is_empty() && n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
    let words: Vec<&str> = line.split_whitespace().collect();
    words.windows(2).any(|w| variable(w[0]) && w[1] == "overrides").then_some(line)
}

/// A message's text: the string, or its blocks when all are text.
fn plain_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) if !a.is_empty() => a
            .iter()
            .map(|b| (b.get("type").and_then(Value::as_str) == Some("text")).then(|| b.get("text").and_then(Value::as_str)).flatten())
            .collect::<Option<Vec<&str>>>()
            .map(|t| t.join("\n")),
        _ => None,
    }
}

/// One `<teammate-message>` block: the teammate's id, the text, and the
/// kind of a notification.
struct Teammate {
    from: Option<String>,
    body: String,
    kind: Option<String>,
}

/// Claude Code's line before a message from another session; its note
/// follows the blocks (observed 2.1.332).
const PEER_LEAD: &str = "Another Claude session sent a message:";

/// Messages from teammates (agent teams): `<teammate-message
/// teammate_id="…" …>body</teammate-message>`, one or more, as the whole
/// text or inside Claude Code's wrapper (its line first, its note after
/// the blocks). A body that is a JSON object
/// with a `type` is a notification (observed: `idle_notification {from,
/// timestamp, idleReason?, result?}`): its type is the kind, its `result`
/// the text.
fn teammate_messages(text: &str) -> Option<Vec<Teammate>> {
    const OPEN: &str = "<teammate-message";
    const CLOSE: &str = "</teammate-message>";
    let text = text.trim();
    let (mut rest, wrapped) = match text.strip_prefix(PEER_LEAD) {
        Some(r) => (r.trim_start(), true),
        None => (text, false),
    };
    let mut out = Vec::new();
    while !rest.is_empty() {
        let Some(after) = rest.strip_prefix(OPEN) else {
            // The wrapper's note.
            if wrapped && !out.is_empty() {
                break;
            }
            return None;
        };
        if !after.starts_with(|c: char| c == '>' || c.is_whitespace()) {
            return None;
        }
        let gt = after.find('>')?;
        let attrs = &after[..gt];
        let inner = &after[gt + 1..];
        let end = inner.find(CLOSE)?;
        let id = attrs
            .match_indices("teammate_id=\"")
            .find(|(i, _)| *i == 0 || attrs.as_bytes()[i - 1].is_ascii_whitespace())
            .and_then(|(i, k)| {
                let v = &attrs[i + k.len()..];
                Some(v[..v.find('"')?].to_owned())
            })
            .filter(|v| !v.is_empty());
        let raw = inner[..end].trim();
        let notice = serde_json::from_str::<Value>(raw).ok().filter(|v| v.get("type").and_then(Value::as_str).is_some());
        let (body, kind) = match notice {
            Some(n) => (n.get("result").and_then(Value::as_str).unwrap_or_default().trim().to_owned(), n.get("type").and_then(Value::as_str).map(str::to_owned)),
            None => (raw.to_owned(), None),
        };
        out.push(Teammate { from: id, body, kind });
        rest = inner[end + CLOSE.len()..].trim_start();
    }
    (!out.is_empty()).then_some(out)
}

/// The user ran `/login` (inferred: the command echo is documented, not
/// that `/login` writes one): the sign-in is theirs now;
/// a turn that fails on auth again sets it back.
fn login_seen(p: &mut Projection, name: &str) {
    if name.trim().trim_start_matches('/') == "login" && p.facts().auth.is_some() {
        p.set_facts(|f| f.auth = None);
    }
}

fn tool_item(id: &str) -> ItemId {
    ItemId::from(format!("t:{id}"))
}

/// A call the user rejected, told by its result when the record does not
/// name the denial (`toolDenialKind`): an error result whose
/// `toolUseResult` is "User rejected tool use", or whose content or
/// `toolUseResult` starts with Claude Code's rejection sentence (the user's
/// feedback may follow it) or the SDK's "User declined tool execution". A
/// result that only contains these words elsewhere keeps its outcome.
fn rejection(is_error: bool, text: &str, tur: &Value) -> bool {
    const STARTS: &[&str] = &["The user doesn't want to proceed with this tool use.", "User declined tool execution"];
    let starts = |s: &str| {
        let s = s.trim_start();
        let s = s.strip_prefix("Error: ").unwrap_or(s);
        STARTS.iter().any(|m| s.starts_with(m))
    };
    is_error && (tur.as_str() == Some("User rejected tool use") || starts(text) || tur.as_str().is_some_and(starts))
}

/// The words the user gave with a rejection ("No, and tell Claude what to
/// do differently"): the record's `userFeedback` (observed 2.1.332), else
/// what follows Claude Code's "the user said:" in the result's text.
fn rejection_feedback(rec: &Rec, text: &str) -> Option<String> {
    const SAID: &str = "To tell you how to proceed, the user said:";
    rec.str("/userFeedback")
        .map(str::to_owned)
        .or_else(|| text.split_once(SAID).map(|(_, f)| f.to_owned()))
        .map(|f| f.trim().to_owned())
        .filter(|f| !f.is_empty())
}

fn task_state(s: &str) -> TaskState {
    match s {
        "completed" | "success" => TaskState::Completed,
        "failed" | "error" => TaskState::Failed,
        "killed" | "stopped" | "cancelled" => TaskState::Stopped,
        "running" | "started" => TaskState::Running,
        other => TaskState::from(other),
    }
}

/// Whether a record's status word names a state the reader knows. A word it
/// does not know (and `unknown`) changes no task: it keeps the state it had
/// (03.04 R19, inferred); a task notice still shows the word.
fn known(s: &TaskState) -> bool {
    s.is_known() && *s != TaskState::Indeterminate
}

/// What Claude Code says of its wait after a usage limit, and the state
/// each saying puts the limit in: the fixed words its notes (`system` /
/// `informational`) and the output record of its limit menu
/// (`/rate-limit-options`, `Claude::command_output`) start with, up to
/// their variable part ("at 4:30pm", "shortly", "when your usage limit
/// resets"). A text counts only when it starts with them.
/// Read from the CLI's own code (2.1.332). The note when the limit hit,
/// "Usage limit reached · set to continue automatically at {time}", was
/// seen in a record (`system` / `informational`); the others were not:
/// inferred (03.04 R30). Its notes "Usage limit reset · Continuing automatically"
/// and "Usage limit available again · continuing now" are not here: they
/// change nothing, and the wait stays `scheduled` until its continuation
/// prompt starts the turn (`limit_reset`).
static WAIT_WORDS: [(&str, AutoContinue); 9] = [
    // Set when the limit hit (again), or from the menu.
    ("Usage limit reached · set to continue automatically", AutoContinue::Scheduled),
    ("Usage limit reached again · set to continue automatically", AutoContinue::Scheduled),
    ("Claude Code will continue automatically", AutoContinue::Scheduled),
    // Esc on the wait, or "Don’t continue automatically" in the menu.
    ("Automatic continue cancelled · /rate-limit-options to wait again", AutoContinue::Cancelled),
    ("Automatic continue cancelled. Your session will wait for you instead; /rate-limit-options can arm it again.", AutoContinue::Cancelled),
    // It stopped waiting by itself.
    ("Automatic continue was turned off · this task will not resume on its own", AutoContinue::Cancelled),
    ("Automatic continue stopped · your login changed or ended · send a prompt to continue", AutoContinue::Cancelled),
    ("Automatic continue stopped after repeated usage limit hits · This task will not resume on its own (/rate-limit-options to try again)", AutoContinue::Cancelled),
    // The reset passed while the machine slept: it waits for Enter.
    ("Usage limit has reset · Press enter to continue", AutoContinue::AwaitingUser),
];

/// Whether command `name` (with or without its slash) is the limit menu.
fn is_limit_menu(name: &str) -> bool {
    name.trim_start_matches('/') == "rate-limit-options"
}

/// While a usage limit holds, the state Claude Code's note or menu output
/// `text` (written at `ts`) puts its wait in (`WAIT_WORDS`), now set:
/// `scheduled` continues at the clock time the text names, if any (the
/// next time this machine's clock reads it after `ts`); any other state has
/// no continue time. `awaiting_user` says the limit has reset: a reset time
/// later than `ts` (a clock time read as the next day) becomes `ts`. A
/// wait for the agent or the user keeps `ts` (`Facts::limit_wait_at`).
fn say_of_wait(p: &mut Projection, text: &str, ts: Option<&str>) -> Option<AutoContinue> {
    p.facts().limit.as_ref()?;
    let t = text.trim_start();
    let state = WAIT_WORDS.iter().find(|(w, _)| t.starts_with(w)).map(|(_, s)| s.clone())?;
    let continues_at = (state == AutoContinue::Scheduled)
        .then(|| crate::agents::clock_time_in(t).zip(ts).and_then(|((h, m), at)| crate::agents::next_local_clock(at, h, m)))
        .flatten();
    let at = ts.and_then(crate::agents::unix_ms_from_rfc3339);
    let waits = matches!(state, AutoContinue::Scheduled | AutoContinue::AwaitingUser);
    p.set_facts(|f| {
        if let Some(l) = &mut f.limit {
            let later = l.resets_at.as_deref().and_then(crate::agents::unix_ms_from_rfc3339).zip(at).is_some_and(|(r, at)| r > at);
            if state == AutoContinue::AwaitingUser && later {
                l.resets_at = ts.map(str::to_owned);
            }
            l.auto_continue = Some(state.clone());
            l.continues_at = continues_at;
        }
        f.limit_wait_at = at.filter(|_| waits);
    });
    Some(state)
}

fn error_category(code: &str) -> ErrorCategory {
    match code {
        "rate_limit" | "rate_limit_error" => ErrorCategory::RateLimit,
        "authentication_failed" | "authentication_error" | "oauth_org_not_allowed" => ErrorCategory::Auth,
        "billing_error" | "usage_limit" => ErrorCategory::UsageLimit,
        "invalid_request" | "invalid_request_error" => ErrorCategory::InvalidRequest,
        "prompt_too_long" | "context_too_long" => ErrorCategory::ContextTooLong,
        "overloaded" | "overloaded_error" | "api_error" | "server_error" => ErrorCategory::Provider,
        "permission_error" | "policy" => ErrorCategory::Policy,
        _ => ErrorCategory::Indeterminate,
    }
}

/// Tool kind, display data at call time, one-line summary and locations.
fn tool_meta(name: &str, input: &Value) -> (ToolKind, Option<ToolDisplay>, Option<String>, Vec<Location>) {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_owned);
    let n = |k: &str| input.get(k).and_then(Value::as_u64).map(|v| v as u32);
    let loc = |p: Option<String>| p.map(|path| vec![Location { path, line: None }]).unwrap_or_default();
    match name {
        "Bash" | "PowerShell" => {
            let command = s("command").unwrap_or_default();
            let summary = s("description").or_else(|| first_line(&command));
            (
                ToolKind::Execute,
                Some(ToolDisplay::Shell {
                    command,
                    cwd: None,
                    description: s("description"),
                    exit_code: None,
                    task_id: None,
                }),
                summary,
                vec![],
            )
        }
        "Read" => {
            let path = s("file_path").unwrap_or_default();
            let start = n("offset");
            let end = match (start, n("limit")) {
                (Some(a), Some(l)) if l > 0 => Some(a + l - 1),
                _ => None,
            };
            (
                ToolKind::Read,
                Some(ToolDisplay::Read {
                    path: path.clone(),
                    start_line: start,
                    end_line: end,
                    total_lines: None,
                    media: None,
                    entries: None,
                }),
                Some(path.clone()),
                loc(Some(path)),
            )
        }
        "Edit" | "MultiEdit" => {
            let path = s("file_path").unwrap_or_default();
            // Before the result: the diff the source computes from the
            // call's own old and new text, a passage of the file whose
            // place the call does not give (no line numbers).
            let display = match (s("old_string"), s("new_string")) {
                (Some(o), Some(nw)) => {
                    let (d, a, r) = tools::snippet_diff(&path, &o, &nw, None);
                    Some(ToolDisplay::Diff {
                        files: vec![FileChange {
                            path: path.clone(),
                            op: FileOp::Modify,
                            move_to: None,
                            added: Some(a),
                            removed: Some(r),
                            diff: Some(crate::content::bounded(&d)),
                        }],
                    })
                }
                _ => None,
            };
            (ToolKind::Edit, display, Some(path.clone()), loc(Some(path)))
        }
        "Write" | "NotebookEdit" => {
            let path = s("file_path").or_else(|| s("notebook_path")).unwrap_or_default();
            (ToolKind::Edit, None, Some(path.clone()), loc(Some(path)))
        }
        "Grep" => {
            let mode = match s("output_mode").as_deref() {
                Some("content") => SearchMode::Content,
                Some("count") => SearchMode::Count,
                _ => SearchMode::Files,
            };
            (
                ToolKind::Search,
                Some(ToolDisplay::Search {
                    mode,
                    pattern: s("pattern"),
                    root: s("path"),
                    matches: None,
                    files: None,
                    truncated: None,
                    hits: None,
                }),
                s("pattern"),
                vec![],
            )
        }
        "Glob" => (
            ToolKind::Search,
            Some(ToolDisplay::Search {
                mode: SearchMode::Files,
                pattern: s("pattern"),
                root: s("path"),
                matches: None,
                files: None,
                truncated: None,
                hits: None,
            }),
            s("pattern"),
            vec![],
        ),
        "WebFetch" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web {
                op: WebOp::Fetch,
                url: s("url"),
                query: None,
                status_code: None,
                bytes: None,
                results: vec![],
            }),
            s("url"),
            vec![],
        ),
        // `web_search`: the search the API runs itself (a `server_tool_use`).
        "WebSearch" | "web_search" => (
            ToolKind::Fetch,
            Some(ToolDisplay::Web {
                op: WebOp::Search,
                url: None,
                query: s("query"),
                status_code: None,
                bytes: None,
                results: vec![],
            }),
            s("query"),
            vec![],
        ),
        "TodoWrite" => (
            ToolKind::Plan,
            Some(ToolDisplay::Todo {
                entries: tools::plan_entries(input.get("todos").unwrap_or(&Value::Null), &["content"]),
                explanation: None,
            }),
            None,
            vec![],
        ),
        "TaskCreate" | "TaskUpdate" | "TaskGet" | "TaskList" | "EnterPlanMode" => {
            (ToolKind::Plan, None, s("subject").or_else(|| s("taskId")), vec![])
        }
        "Agent" | "Task" => (
            ToolKind::Agent,
            None, // set by the caller: needs the call id
            s("description"),
            vec![],
        ),
        "AskUserQuestion" => {
            let questions = questions(input.get("questions").unwrap_or(&Value::Null));
            let summary = questions.first().map(|q| q.text.clone());
            (
                ToolKind::Other,
                Some(ToolDisplay::Question {
                    questions,
                    answers: vec![],
                }),
                summary,
                vec![],
            )
        }
        "ExitPlanMode" => (
            ToolKind::Plan,
            Some(ToolDisplay::Plan {
                body: s("plan").map(|p| crate::content::bounded(&p)),
                path: None,
                edited_by_user: None,
            }),
            None,
            vec![],
        ),
        "ListMcpResourcesTool" | "ReadMcpResourceTool" | "ReadMcpResourceDirTool" => (
            ToolKind::Mcp,
            Some(ToolDisplay::Mcp {
                server: s("server").unwrap_or_default(),
                tool: name.to_owned(),
                resource_uri: s("uri"),
            }),
            s("uri").or_else(|| s("server")),
            vec![],
        ),
        "TaskStop" | "KillShell" | "Monitor" => (ToolKind::Execute, None, s("description").or_else(|| s("task_id")), vec![]),
        // A skill the model loads (`{skill, args?}`).
        "Skill" => match s("skill").or_else(|| s("name")).filter(|n| !n.is_empty()) {
            Some(skill) => (
                ToolKind::Other,
                Some(ToolDisplay::Skill { name: skill.clone(), args: s("args").filter(|a| !a.trim().is_empty()) }),
                Some(skill),
                vec![],
            ),
            None => (ToolKind::Other, None, None, vec![]),
        },
        _ => {
            if let Some(d) = tools::mcp_display(name) {
                return (ToolKind::Mcp, Some(d), None, vec![]);
            }
            let summary = s("description").or_else(|| s("query")).or_else(|| s("name"));
            (ToolKind::Other, None, summary, vec![])
        }
    }
}

fn questions(v: &Value) -> Vec<Question> {
    v.as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, q)| {
            let text = q.get("question").and_then(Value::as_str)?.to_owned();
            Some(Question {
                id: QuestionId::from(format!("q{i}")),
                text,
                header: q.get("header").and_then(Value::as_str).map(str::to_owned),
                options: q
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(j, o)| {
                        Some(QuestionOption {
                            id: OptionId::from(format!("q{i}o{j}")),
                            label: o.get("label").and_then(Value::as_str)?.to_owned(),
                            description: o.get("description").and_then(Value::as_str).map(str::to_owned),
                            preview: None,
                        })
                    })
                    .collect(),
                multi_select: q.get("multiSelect").and_then(Value::as_bool),
                allows_text: Some(true),
                secret: None,
                value_type: None,
                secret_unknown: None,
                required: None,
            })
        })
        .collect()
}

impl Claude {
    pub fn new(path: &Path) -> Self {
        Claude {
            dir: path.with_extension(""),
            tools: HashMap::new(),
            message_of: HashMap::new(),
            last_command: None,
            last_compaction: None,
            mode: None,
            has_custom_title: false,
            children: BTreeMap::new(),
            subagents_mtime: None,
            schedule_inputs: HashMap::new(),
            task_inputs: HashMap::new(),
            handbacks: HashMap::new(),
            task_list: Vec::new(),
            stop_blocked: None,
            limit_notice: None,
            private: Vec::new(),
            last_enqueue: None,
            killed: None,
            stop_phase: None,
            dequeued: 0,
            took: None,
            ends_seen: HashSet::new(),
            config: crate::window::above(path, "projects"),
            window_of: None,
        }
    }

    /// The window of the model Claude Code requested (`requestedModel`, or a
    /// `/model` answer's name) and the one that answered, derived again
    /// when either changes (03.04 R80).
    fn window(&mut self, p: &mut Projection, requested: Option<&str>, answered: Option<&str>) {
        let key = (requested.map(str::to_owned), answered.map(str::to_owned));
        if self.window_of.as_ref() == Some(&key) {
            return;
        }
        let w = crate::window::claude(self.config.as_deref(), p.info().cwd.as_deref(), requested, answered);
        crate::window::apply(p, w);
        self.window_of = Some(key);
    }

    /// The key of the task a record names: by the call that launched it,
    /// by its own id (a background command's `backgroundTaskId`), by the
    /// agent id of a background agent (keyed by its call), or by an agent's
    /// name.
    fn task_key(&self, f: &Facts, call: Option<&str>, task: &str) -> Option<String> {
        call.filter(|c| f.tasks.contains_key(*c))
            .map(str::to_owned)
            .or_else(|| f.tasks.iter().find(|(_, t)| !task.is_empty() && t.id.as_str() == task).map(|(k, _)| k.clone()))
            .or_else(|| self.children.get(task).and_then(|c| c.task_id.as_ref()).map(|t| t.as_str().to_owned()).filter(|k| f.tasks.contains_key(k)))
            .or_else(|| f.tasks.iter().find(|(_, t)| !task.is_empty() && t.agent.as_ref().and_then(|a| a.name.as_deref()) == Some(task)).map(|(k, _)| k.clone()))
    }

    /// The task a notification names (`task_key`). Sets the state its
    /// `<status>` gives (`set_state`), if any and known (an event, or a
    /// word the reader does not know, changes nothing); the first record of
    /// an end keeps its time (the notification comes up to three times:
    /// queued, then taken into a turn or delivered as one). `block`: the
    /// block's text (none for a `task_status`); a block that already ended
    /// its task is not counted again, so a copy of an earlier end does not
    /// end an agent resumed since. An interim report (`waiting_background`)
    /// is counted once the same way and never takes a final state back (a
    /// late copy of it after the final report). Each new one keeps its time
    /// on the agent's child (`Child::interim_at`), also when the task
    /// already waits: the agent may have run again by itself since the
    /// report before (only its own record shows that), and it waits again
    /// from this one. A final word for a task this record does not list (a
    /// sub-agent's shell: it starts in the sub-agent's own record; a shell
    /// whose launch result comes later) is kept with its time by the task's
    /// id (`Facts::unlisted_ends`). Returns whether the task
    /// changed and the call that launched it.
    fn end_task(&mut self, p: &mut Projection, n: &Notification, block: Option<&str>, ts: Option<&str>) -> (bool, Option<ItemId>) {
        let f = p.facts();
        let Some(key) = self.task_key(f, n.call.as_deref(), &n.task) else {
            let end = n.state.clone().filter(|s| known(s) && s.is_final()).filter(|_| !n.task.is_empty());
            let Some(s) = end.filter(|_| !f.unlisted_ends.contains_key(&n.task)) else {
                return (false, None);
            };
            let id = n.task.clone();
            let at = ts.map(str::to_owned);
            p.set_facts(|f| {
                f.unlisted_ends.insert(id, (s, at));
            });
            return (true, None);
        };
        let launched = f.tasks.get(&key).and_then(|t| t.launched_by.clone());
        let Some(s) = n.state.clone().filter(known) else { return (false, launched) };
        let interim = s == TaskState::WaitingBackground;
        if interim && f.tasks.get(&key).is_some_and(|t| t.state.is_final()) {
            return (false, launched);
        }
        if let Some(b) = block.filter(|_| s.is_final() || interim) {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (key.as_str(), b.trim()).hash(&mut h);
            if !self.ends_seen.insert(h.finish()) {
                return (false, launched);
            }
        }
        let reported = match ts.and_then(crate::agents::unix_ms_from_rfc3339).filter(|_| interim) {
            Some(at) => self.child_of(&key).is_some_and(|c| c.interim_at.replace(at) != Some(at)),
            None => false,
        };
        let changed = self.set_state(p, &key, s, ts);
        (changed || reported, launched)
    }

    /// Applies every notification block of `text`, in order, to the task it
    /// names (`end_task`). Whether a task changed.
    fn apply_notifications(&mut self, p: &mut Projection, text: &str, ts: Option<&str>) -> bool {
        let mut changed = false;
        for (block, n) in notifications(text) {
            changed |= self.end_task(p, &n, Some(block), ts).0;
        }
        changed
    }

    /// Task `key` is in state `s` as a record at `at` says: a final state
    /// ends it then; any other only changes its state. The one setter for
    /// every record that ends a task or says its state (notifications,
    /// `task_status`, the launch call's result, `TaskStop`). The first
    /// recorded end of a run stands: nothing changes a task that has ended
    /// (Claude Code writes `stopped` on resume for work that had `killed`
    /// at exit, or that finished in a background job; a late copy of an end
    /// may come after a word that it runs). Only a resume starts a new run
    /// (`run_again`). Whether it changed.
    fn set_state(&mut self, p: &mut Projection, key: &str, s: TaskState, at: Option<&str>) -> bool {
        let Some(was) = p.facts().tasks.get(key).map(|t| t.state.clone()) else { return false };
        if was == s || was.is_final() {
            return false;
        }
        p.set_facts(|f| {
            if let Some(t) = f.tasks.get_mut(key) {
                t.ended_at = if s.is_final() { at.map(str::to_owned) } else { None };
                t.state = s;
            }
        });
        true
    }

    /// Task `key` runs again (`state`, not final) from a record at `at`: a
    /// new run, so its state and its `started_at` move together. Its
    /// `started_at` is `at` and its end (`ended_at`, `duration_ms`) goes;
    /// an end it had is kept on its agent's child as the end before this
    /// run (`keep_end`). The one path for a resume: no other record takes a
    /// task that has ended back to a state that is not final (`set_state`).
    fn run_again(&mut self, p: &mut Projection, key: &str, state: TaskState, at: Option<&str>) {
        self.keep_end(p.facts(), key);
        p.set_facts(|f| {
            if let Some(t) = f.tasks.get_mut(key) {
                t.state = state;
                t.started_at = at.map(str::to_owned);
                t.ended_at = None;
                t.duration_ms = None;
            }
        });
    }

    /// Before task `key` runs again: if it had ended, its end is kept on
    /// its agent's child as the end before its latest resume
    /// (`Child::ended_at`).
    fn keep_end(&mut self, f: &Facts, key: &str) {
        let end = f.tasks.get(key).filter(|t| t.state.is_final()).and_then(|t| t.ended_at.as_deref());
        if let Some(at) = end.and_then(crate::agents::unix_ms_from_rfc3339) {
            if let Some(c) = self.child_of(key) {
                c.ended_at = Some(at);
            }
        }
    }

    /// The child whose agent's task is `key`.
    fn child_of(&mut self, key: &str) -> Option<&mut Child> {
        self.children.values_mut().find(|c| c.task_id.as_ref().is_some_and(|t| t.as_str() == key))
    }

    /// Whether `text` is the output record of the last command: the whole
    /// text is the output (it starts with `<local-command-stdout>` or
    /// `<bash-stdout>`), and that command has no output yet. `Some(menu)`:
    /// it is, and the command is the limit menu (`/rate-limit-options`),
    /// whose words set the wait (`say_of_wait`). A prompt the user typed or
    /// pasted is never a command's output, whatever it holds.
    fn command_output(&self, p: &Projection, text: &str) -> Option<bool> {
        let t = text.trim_start();
        if !t.starts_with("<local-command-stdout>") && !t.starts_with("<bash-stdout>") {
            return None;
        }
        let last = self.last_command.as_ref().and_then(|id| p.item(id))?;
        match &last.body {
            ItemBody::Command(c) if c.output.is_none() => Some(is_limit_menu(&c.name) && t.starts_with("<local-command-stdout>")),
            _ => None,
        }
    }

    /// Whether Claude Code queues what the user types now: a turn runs, or
    /// the model's answer ended it and `turn_duration` has not followed
    /// (observed: typing during a Stop hook after `end_turn` is queued).
    fn busy(&self, p: &Projection) -> bool {
        p.current_turn().is_some_and(|t| t.state == TurnState::Running) || (self.stop_phase.is_some() && self.stop_phase.as_ref() == p.current_turn_id())
    }

    /// A private entry left Claude Code's queue: whether one had its text.
    fn forget_private(&mut self, text: &str) -> bool {
        let at = self.private.iter().position(|h| same_text(h, text));
        if let Some(i) = at {
            self.private.remove(i);
        }
        at.is_some()
    }

    /// A turn began with input from Claude Code's queue: one of its own
    /// (`notice`: a notification, another agent's message, a private
    /// entry) or what the user typed (`text`). It settles a `dequeue` that
    /// could not say which entry it took: a typed message leaves
    /// `live.queue` (the one with its text, else the first). A `dequeue`
    /// that took the first held message at once took Claude Code's own
    /// input instead: that message is held again.
    fn delivered(&mut self, p: &mut Projection, text: &str, notice: bool) {
        let took = self.took.take();
        if self.dequeued == 0 {
            if let Some(e) = took.filter(|_| notice) {
                p.set_facts(|f| f.queue.insert(0, e));
            }
            return;
        }
        self.dequeued -= 1;
        if notice {
            return;
        }
        p.set_facts(|f| {
            let i = f.queue.iter().position(|q| q.text.text.as_deref().is_some_and(|t| same_text(t, text))).unwrap_or(0);
            if i < f.queue.len() {
                f.queue.remove(i);
            }
        });
    }

    /// Claude Code's own prompt began a turn. Its `enqueue` named no origin:
    /// made while no turn ran (as after a usage limit), it is private and
    /// settles as a notice does. Made while a turn ran, it was held like a
    /// typed message: the entry with its text (the latest) leaves
    /// `live.queue`, and no other. It settles a `dequeue` waiting for its
    /// turn; a `dequeue` that took another entry at once took this one
    /// instead, and that entry is held again.
    fn internal_delivered(&mut self, p: &mut Projection, text: &str) {
        // Queued while no turn ran (the limit had ended it): private.
        if self.forget_private(text) {
            self.delivered(p, text, true);
            return;
        }
        let held = |q: &QueueEntry| q.text.text.as_deref().is_some_and(|t| same_text(t, text));
        let waiting = self.dequeued > 0;
        self.dequeued = self.dequeued.saturating_sub(1);
        let took = self.took.take().filter(|_| !waiting);
        if took.as_ref().is_some_and(held) {
            return;
        }
        p.set_facts(|f| {
            if let Some(i) = f.queue.iter().rposition(held) {
                f.queue.remove(i);
                if let Some(e) = took {
                    f.queue.insert(0, e);
                }
            }
        });
    }

    /// The task list after a successful `TaskCreate`, `TaskUpdate`, `TaskGet`
    /// or `TaskList` result, as the live plan (kind `tasks`). Shapes:
    /// create `{subject, activeForm?}` → `{task {id, subject}}`; update
    /// `{taskId, subject?, activeForm?, status?}`, a `deleted` status removes
    /// it; get → `{task}`; list → `{tasks[]}`.
    #[allow(clippy::too_many_arguments)]
    fn task_changed(&mut self, p: &mut Projection, name: &str, input: &Value, tur: &Value, text: &str, item: &ItemId, ts: Option<&str>) {
        let id_of = |v: Option<&Value>| match v? {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        };
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).filter(|x| !x.trim().is_empty()).map(str::to_owned);
        let status = |v: &Value| s(v, "status").map(|x| PlanStatus::from(tools::normalize_status(&x)));
        let entry = |t: &Value| -> Option<PlanEntry> {
            if s(t, "status").as_deref() == Some("deleted") {
                return None;
            }
            Some(PlanEntry {
                content: s(t, "subject")?,
                status: status(t).unwrap_or(PlanStatus::Pending),
                id: id_of(t.get("id")),
                priority: None,
                active_form: s(t, "activeForm"),
                note: None,
            })
        };
        let list = &mut self.task_list;
        let mut upsert = |e: PlanEntry| match list.iter_mut().find(|x| x.id.is_some() && x.id == e.id) {
            Some(x) => *x = e,
            None => list.push(e),
        };
        match name {
            "TaskCreate" => {
                let task = tur.get("task").unwrap_or(&Value::Null);
                // Without a `toolUseResult` (a record with several results) the
                // text names it: "Task #N created successfully: …".
                let numbered = text.split_once("Task #").map(|(_, r)| r.chars().take_while(char::is_ascii_digit).collect::<String>()).filter(|n| !n.is_empty());
                let Some(content) = s(task, "subject").or_else(|| s(input, "subject")) else { return };
                upsert(PlanEntry {
                    content,
                    status: status(task).unwrap_or(PlanStatus::Pending),
                    id: id_of(task.get("id")).or(numbered),
                    priority: None,
                    active_form: s(input, "activeForm").or_else(|| s(task, "activeForm")),
                    note: None,
                });
            }
            "TaskUpdate" => {
                let Some(id) = id_of(input.get("taskId")).or_else(|| id_of(tur.get("taskId"))) else { return };
                if s(input, "status").as_deref() == Some("deleted") {
                    list.retain(|e| e.id.as_deref() != Some(id.as_str()));
                } else if let Some(e) = list.iter_mut().find(|e| e.id.as_deref() == Some(id.as_str())) {
                    if let Some(x) = s(input, "subject") {
                        e.content = x;
                    }
                    if let Some(x) = s(input, "activeForm") {
                        e.active_form = Some(x);
                    }
                    if let Some(x) = status(input) {
                        e.status = x;
                    }
                } else if let Some(content) = s(input, "subject") {
                    // A task made before this file (a resumed session).
                    list.push(PlanEntry { content, status: status(input).unwrap_or(PlanStatus::Pending), id: Some(id), priority: None, active_form: s(input, "activeForm"), note: None });
                } else {
                    return;
                }
            }
            "TaskGet" => {
                let Some(e) = tur.get("task").and_then(entry) else { return };
                upsert(e);
            }
            _ => {
                let Some(tasks) = tur.get("tasks").and_then(Value::as_array) else { return };
                *list = tasks.iter().filter_map(entry).collect();
            }
        }
        let entries = self.task_list.clone();
        p.set_facts(|f| {
            if entries.is_empty() {
                if f.plan.as_ref().is_some_and(|pl| pl.kind == PlanKind::Tasks) {
                    f.plan = None;
                }
            } else {
                f.plan = Some(Plan { kind: PlanKind::Tasks, entries, explanation: None, updated_at: ts.map(str::to_owned), source_item: Some(item.clone()) });
            }
        });
    }

    /// `live.schedules` from this conversation's own schedule calls: a
    /// succeeded `ScheduleWakeup`, `CronCreate` or `CronDelete` result changes the list.
    fn schedule(&mut self, p: &mut Projection, call: &str, name: &str, tur: &Value, ts: Option<&str>) {
        let input = self.schedule_inputs.remove(call).unwrap_or(Value::Null);
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let yes = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
        let label = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).and_then(first_line).map(|l| l.chars().take(120).collect::<String>());
        match name {
            "ScheduleWakeup" => {
                if yes(&input, "noop") {
                    return;
                }
                let stop = yes(&input, "stop") || yes(tur, "stopped");
                let next_at = when(tur.get("scheduledFor"))
                    .or_else(|| {
                        let secs = tur.get("clampedDelaySeconds").or_else(|| input.get("delaySeconds")).and_then(Value::as_u64)?;
                        crate::agents::rfc3339_plus_ms(ts?, secs.saturating_mul(1000))
                    });
                p.set_facts(|f| {
                    // One pending wakeup per conversation (inferred): a new one replaces it.
                    f.schedules.retain(|x| x.kind != ScheduleKind::Wakeup);
                    if !stop && next_at.is_some() {
                        f.schedules.push(Schedule {
                            id: call.to_owned(),
                            kind: ScheduleKind::Wakeup,
                            label: label(&input, "reason").or_else(|| label(&input, "prompt")),
                            next_at,
                            recurring: Some(false),
                            expression: None,
                        });
                    }
                });
            }
            "CronCreate" => {
                let id = s(tur, "id").unwrap_or_else(|| call.to_owned());
                let recurring = tur.get("recurring").or_else(|| input.get("recurring")).and_then(Value::as_bool);
                let sched = Schedule {
                    id: id.clone(),
                    kind: ScheduleKind::Cron,
                    label: label(tur, "humanSchedule").or_else(|| label(&input, "prompt")),
                    next_at: when(tur.get("nextFireAt")),
                    recurring,
                    expression: s(&input, "cron"),
                };
                p.set_facts(|f| {
                    f.schedules.retain(|x| x.id != id);
                    f.schedules.push(sched);
                });
            }
            "CronDelete" => {
                if let Some(id) = s(tur, "id").or_else(|| s(&input, "id")) {
                    p.set_facts(|f| f.schedules.retain(|x| x.kind != ScheduleKind::Cron || x.id != id));
                }
            }
            _ => {}
        }
    }

    /// Time passes: a usage limit whose reset time has passed is over,
    /// unless its wait is for the agent or the user: `scheduled` (past its
    /// continue time it is about to continue, until its continuation prompt
    /// or another word of Claude Code's) or `awaiting_user` (after the
    /// reset by its nature, until the user goes on). Such a limit keeps
    /// whether its reset has passed (`Facts::limit_reset_passed`): its wait
    /// may not be the bound process's.
    fn sync_limit(p: &mut Projection) {
        let Some(l) = p.facts().limit.as_ref() else { return };
        let passed = l.resets_at.as_deref().and_then(crate::agents::unix_ms_from_rfc3339).is_some_and(|t| t <= crate::codex::clock::unix_ms());
        let waits = matches!(l.auto_continue, Some(AutoContinue::Scheduled | AutoContinue::AwaitingUser));
        if passed && !waits {
            p.set_facts(|f| f.limit = None);
        } else if passed != p.facts().limit_reset_passed {
            p.set_facts(|f| f.limit_reset_passed = passed);
        }
    }

    fn envelope(&mut self, p: &mut Projection, rec: &Rec) {
        let cwd = rec.str("/cwd");
        let branch = rec.str("/gitBranch");
        let ts = rec.str("/timestamp");
        if cwd.is_none() && branch.is_none() && ts.is_none() {
            return;
        }
        let need = (cwd.is_some() && p.info().cwd.as_deref() != cwd)
            || (branch.is_some() && p.info().branch.as_deref() != branch)
            || (ts.is_some() && p.info().started_at.is_none());
        if need {
            p.set_info(|i| {
                if let Some(c) = cwd {
                    i.cwd = Some(c.to_owned());
                }
                if let Some(b) = branch.filter(|b| !b.is_empty()) {
                    i.branch = Some(b.to_owned());
                }
                if i.started_at.is_none() {
                    i.started_at = ts.map(str::to_owned);
                }
            });
        }
    }

    /// A setting the user set (a local command's output): its time is
    /// renewed even when the value is the one shown (another alias of the
    /// same model), so a switch from Yahui sees that it was applied.
    fn switched_setting(p: &mut Projection, category: SettingCategory, value: &str, at: Option<&str>) {
        p.set_info(|i| {
            i.settings.retain(|s| s.category != category);
            i.settings.push(Setting { category, value: value.to_owned(), label: None, observed_at: at.map(str::to_owned) });
        });
    }

    /// The output `out` of command `name` (None: the command just echoed),
    /// when that command is one of Claude Code's setting commands
    /// (`CLAUDE_SWITCH`) and the output refuses the change ([`refused`]):
    /// the refusal, for `setting.set` (`Facts::setting_refused`).
    fn refused_setting(&self, p: &mut Projection, name: Option<&str>, out: &str, at: Option<&str>) {
        let name = match (name, self.last_command.as_ref().and_then(|id| p.item(id)).map(|it| &it.body)) {
            (Some(n), _) => n.to_owned(),
            (None, Some(ItemBody::Command(c))) => c.name.clone(),
            _ => return,
        };
        let (Some(category), Some(message)) = (crate::commands::setting_of(&crate::commands::CLAUDE_SWITCH, &name), refused(out)) else { return };
        p.set_facts(|f| f.setting_refused = Some(crate::projection::SettingRefusal { category, message, observed_at: at.map(str::to_owned) }));
    }

    fn setting(p: &mut Projection, category: SettingCategory, value: &str, at: Option<&str>) -> Option<String> {
        let prev = p.info().setting(&category).map(|s| s.value.clone());
        if prev.as_deref() == Some(value) {
            return prev;
        }
        p.set_info(|i| {
            i.settings.retain(|s| s.category != category);
            i.settings.push(Setting {
                category,
                value: value.to_owned(),
                label: None,
                observed_at: at.map(str::to_owned),
            });
        });
        prev
    }

    // -----------------------------------------------------------------
    // user

    fn user_blocks(&mut self, p: &mut Projection, rec: &Rec, pointer: &str) -> Vec<Block> {
        let v = rec.get(pointer);
        match v {
            Value::String(_) => p
                .body(rec, pointer, Render::Prompt)
                .map(|body| vec![Block::Text { body }])
                .unwrap_or_default(),
            Value::Array(arr) => {
                let mut out = Vec::new();
                for (i, b) in arr.iter().enumerate() {
                    let bp = format!("{pointer}/{i}");
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(body) = p.body(rec, &format!("{bp}/text"), Render::Prompt) {
                                out.push(Block::Text { body });
                            }
                        }
                        Some("image") => {
                            let mime = b.pointer("/source/media_type").and_then(Value::as_str);
                            out.push(Block::Image(p.image(rec, &format!("{bp}/source/data"), mime)));
                        }
                        Some("document") => out.push(Block::File(FileBlock {
                            name: b.get("title").and_then(Value::as_str).unwrap_or("document").to_owned(),
                            mime: b.pointer("/source/media_type").and_then(Value::as_str).map(str::to_owned),
                            size: None,
                            content: None,
                            path: None,
                            attachment_id: None,
                        })),
                        _ => {}
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn tool_result(&mut self, p: &mut Projection, rec: &Rec, i: usize, block: &Value, single: bool) -> bool {
        let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
            return false;
        };
        let item = tool_item(id);
        let ts = rec.str("/timestamp");
        let out_ptr = format!("/message/content/{i}/content");
        let output = p.body(rec, &out_ptr, Render::Text);
        let text = crate::content::render(rec.get(&out_ptr), Render::Text);
        let text = String::from_utf8_lossy(&text);
        let is_error = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let tur = if single { rec.get("/toolUseResult") } else { &Value::Null };
        let images = result_images(p, rec, &out_ptr, tur);
        // The result Claude Code writes for a call its process left open when
        // the session goes on after it (2.1.332, observed: an error result
        // with `toolDenialKind: "interrupted"`, written with the next prompt
        // after a resume): the call was cut off, not denied.
        let cut_off = rec.str("/toolDenialKind") == Some("interrupted");
        let denied = !cut_off && (rec.get("/toolDenialKind").as_str().is_some() || rejection(is_error, &text, tur));
        let feedback = denied.then(|| rejection_feedback(rec, &text)).flatten();
        let interrupted = cut_off
            || text.starts_with("[Request interrupted by user")
            || tur.get("interrupted").and_then(Value::as_bool) == Some(true);
        let name = self.tools.get(id).cloned();
        if !p.has(&item) {
            // A result whose call is not in this file (resumed session).
            p.upsert(
                item.clone(),
                rec.pos(),
                ts,
                ItemBody::ToolCall(Box::new(ToolCall {
                    call_id: id.to_owned(),
                    name: "unknown".into(),
                    kind: ToolKind::Other,
                    state: ToolState::Indeterminate,
                    title: None,
                    summary: None,
                    decision: None,
                    input: None,
                    output: None,
                    images: vec![],
                    error: None,
                    output_cleared: None,
                    display: None,
                    locations: vec![],
                    duration_ms: None,
                    requester: None,
                    started_at: None,
                    ended_at: None,
                })),
            );
        }
        let mut child: Option<(String, Option<TaskState>, bool)> = None;
        p.tool(&item, |t| {
            t.output = output;
            t.images = images;
            t.ended_at = ts.map(str::to_owned);
            t.state = if interrupted {
                ToolState::Interrupted
            } else if denied {
                t.decision = Some(Decision {
                    outcome: RequestOutcome::Denied,
                    label: rec.str("/toolDenialKind").map(str::to_owned),
                    text: feedback.clone(),
                });
                ToolState::Rejected
            } else if is_error {
                t.error = first_line(&text);
                ToolState::Failed
            } else {
                ToolState::Succeeded
            };
            if let Some(ms) = tur.get("durationMs").and_then(Value::as_u64) {
                t.duration_ms = Some(ms);
            }
            enrich(t, tur, name.as_deref(), &mut child);
            // A question left unanswered until `askUserQuestionTimeout` ran
            // out (2.1.332, observed in a test session: the result's
            // `toolUseResult` holds the timeout it waited, `afkTimeoutMs`,
            // and no answers; its text, "No response after 60s — …", is
            // written for the model): it timed out.
            let afk = tur.get("afkTimeoutMs").is_some_and(|v| !v.is_null()) && tur.get("answers").and_then(Value::as_object).is_some_and(|a| a.is_empty());
            if name.as_deref() == Some("AskUserQuestion") && afk {
                t.decision = Some(Decision { outcome: RequestOutcome::TimedOut, label: None, text: None });
            }
        });
        // A command moved to the background (`Bash` `run_in_background`, or
        // backgrounded by the user): the call returned at once with its
        // `backgroundTaskId` and the command runs on; its end comes as a
        // `<task-notification>` (or a `task_status` attachment) naming it,
        // or as a `TaskStop` result. Until then it is a running task. An end
        // read before this result (a command that ended before it was
        // written: kept in `unlisted_ends`) is its end, and it is listed now.
        let bg = p.item(&item).and_then(|it| match &it.body {
            ItemBody::ToolCall(tc) => match &tc.display {
                Some(ToolDisplay::Shell { task_id: Some(t), command, .. }) if tc.state == ToolState::Succeeded => Some((t.clone(), first_line(command))),
                _ => None,
            },
            _ => None,
        });
        if let Some((task_id, title)) = bg.filter(|_| !p.facts().tasks.contains_key(id)) {
            p.set_facts(|f| {
                let (state, ended_at) = f.unlisted_ends.remove(task_id.as_str()).unwrap_or((TaskState::Running, None));
                f.tasks.insert(id.to_owned(), Task {
                    id: task_id,
                    kind: TaskKind::BackgroundShell,
                    state,
                    title,
                    agent: None,
                    model: None,
                    launched_by: Some(item.clone()),
                    parent_task_id: None,
                    child_conversation: None,
                    background: Some(true),
                    started_at: ts.map(str::to_owned),
                    ended_at,
                    duration_ms: None,
                    progress: None,
                    summary: None,
                    output: None,
                    last_event: None,
                });
            });
        }
        if let Some((agent_id, state, background)) = child {
            let path = self.dir.join("subagents").join(format!("agent-{agent_id}.jsonl"));
            self.children.entry(agent_id.clone()).or_insert(Child {
                key: agent_id,
                path,
                launched_by: Some(item.clone()),
                task_id: Some(TaskId::from(id)),
                interim_at: None,
                ended_at: None,
            });
            if let Some(s) = state {
                self.set_state(p, id, s, ts);
            }
            if background {
                p.set_facts(|f| {
                    if let Some(task) = f.tasks.get_mut(id) {
                        task.background = Some(true);
                        task.kind = TaskKind::BackgroundAgent;
                    }
                });
            }
        } else if matches!(name.as_deref(), Some("Agent" | "Task")) {
            let st = if interrupted { TaskState::Interrupted } else if is_error { TaskState::Failed } else { TaskState::Completed };
            self.set_state(p, id, st, ts);
        }
        if let Some(n @ ("TaskCreate" | "TaskUpdate" | "TaskGet" | "TaskList")) = name.as_deref() {
            let input = self.task_inputs.remove(id).unwrap_or(Value::Null);
            let refused = tur.get("success").and_then(Value::as_bool) == Some(false) || tur.get("error").is_some_and(|e| !e.is_null() && e.as_str() != Some(""));
            if !is_error && !denied && !interrupted && !refused {
                self.task_changed(p, n, &input, tur, &text, &item, ts);
            }
        }
        if let Some(n @ ("ScheduleWakeup" | "CronCreate" | "CronDelete")) = name.as_deref() {
            if !is_error && !denied && !interrupted {
                self.schedule(p, id, n, tur, ts);
            } else {
                self.schedule_inputs.remove(id);
            }
        }
        // `TaskStop` stopped the background task its result names
        // (`toolUseResult {message, task_id, task_type, command}`). A
        // background command stopped so gets no `<task-notification>`: this
        // result is its end's only record. A task that already ended (an
        // agent's `killed` notification is queued before this result) keeps
        // its end.
        if name.as_deref() == Some("TaskStop") && !is_error && !denied && !interrupted {
            if let Some(key) = tur.get("task_id").and_then(Value::as_str).and_then(|t| self.task_key(p.facts(), None, t)) {
                self.set_state(p, &key, TaskState::Stopped, ts);
            }
        }
        // `SendMessage` to an agent that had ended (or whose turn ended
        // while it waits on its background work, or that ended with the
        // process before this one, which its record never says) resumes it:
        // the result names it (`toolUseResult.resumedAgentId`, with
        // `revivedAgentId` the same id; "Resuming agent …"). Its task runs
        // again, the same entry, from the result's time until its next end.
        // A message to an agent that still runs is only queued for it (no
        // such id): nothing changes.
        if name.as_deref() == Some("SendMessage") && !is_error && !denied && !interrupted {
            let agent = tur.get("resumedAgentId").or_else(|| tur.get("revivedAgentId")).and_then(Value::as_str).filter(|a| !a.is_empty());
            if let Some(key) = agent.and_then(|a| self.task_key(p.facts(), None, a)) {
                self.run_again(p, &key, TaskState::Running, ts);
            }
        }
        // `SubagentHandback` (2.1.352, observed; only in the sub-agent's own
        // record): the sub-agent hands its whole report (`input.message`) to
        // its caller. Once its result says the report was delivered
        // (`toolUseResult.success`), the call is that message, not a tool
        // row. A call whose result failed stays the call (inferred, 03.04 R21).
        if name.as_deref() == Some("SubagentHandback") {
            let report = self.handbacks.remove(id);
            let refused = tur.get("success").and_then(Value::as_bool) == Some(false);
            if let Some(report) = report.filter(|_| !is_error && !denied && !interrupted && !refused) {
                p.update(&item, |b| {
                    *b = ItemBody::PeerMessage(PeerMessage {
                        state: PeerState::Delivered,
                        from: None,
                        from_session: None,
                        body: Some(report),
                        to: None,
                        message_type: Some(HANDBACK.to_owned()),
                        encrypted: None,
                        task_id: None,
                    })
                });
            }
        }
        true
    }

    fn user(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let uuid = rec.str("/uuid").unwrap_or_default().to_owned();
        let content = rec.get("/message/content");
        if let Some(m) = rec.str("/permissionMode") {
            if self.mode.as_deref() != Some(m) {
                self.mode = Some(m.to_owned());
                Self::setting(p, SettingCategory::Mode, m, ts);
            }
        }
        if rec.get("/isCompactSummary").as_bool() == Some(true) {
            let body = p.body(rec, "/message/content", Render::Text);
            if let Some(id) = self.last_compaction.clone() {
                p.update(&id, |b| {
                    if let ItemBody::Compaction(c) = b {
                        c.summary = body;
                    }
                });
                return Outcome::Merged;
            }
            p.upsert(
                format!("k:{uuid}"),
                rec.pos(),
                ts,
                ItemBody::Compaction(Compaction {
                    state: CompactionState::Completed,
                    trigger: None,
                    tokens_before: None,
                    tokens_after: None,
                    duration_ms: None,
                    while_idle: None,
                    summary: body,
                    earlier: None,
                }),
            );
            return Outcome::Mapped;
        }
        // Tool results.
        if let Some(arr) = content.as_array() {
            let results: Vec<(usize, &Value)> = arr
                .iter()
                .enumerate()
                .filter(|(_, b)| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                .collect();
            if !results.is_empty() {
                let single = results.len() == 1;
                for (i, b) in results {
                    self.tool_result(p, rec, i, b, single);
                }
                // A call cut off by the end of its process ([`Self::tool_result`]):
                // its turn ended with that process, if nothing said so before
                // (the `cost-state` written as it left; none after a kill).
                // When is not known.
                if rec.str("/toolDenialKind") == Some("interrupted") && p.current_turn().is_some_and(|t| t.state == TurnState::Running) {
                    self.interrupt(p, None);
                }
                return Outcome::Merged;
            }
        }
        let origin = rec.str("/origin/kind");
        let text = content.as_str().unwrap_or_default();
        let meta = rec.get("/isMeta").as_bool() == Some(true);
        // A record without an `origin` (older versions; inferred) is a
        // notification when its text is the block.
        let lead = content.as_str().or_else(|| match content.as_array().map(Vec::as_slice) {
            Some([b]) => b.get("text").and_then(Value::as_str),
            _ => None,
        });
        let notice = origin.is_none() && lead.is_some_and(is_notification);
        let teammates = origin.is_none() && plain_text(content).as_deref().and_then(teammate_messages).is_some();
        match origin {
            Some("peer") => return self.peer(p, rec, meta, "", "/message/content", true),
            Some("task-notification") => return self.task_notification(p, rec, "/message/content", meta),
            _ if notice => return self.task_notification(p, rec, "/message/content", meta),
            _ if teammates => return self.peer(p, rec, meta, "", "/message/content", true),
            Some("auto-continuation") => return self.limit_reset(p, rec),
            _ => {}
        }
        // The interrupt marker: a plain string, or (as Claude Code writes it
        // after a stop) one text block.
        let marker = |t: &str| t.starts_with("[Request interrupted by user");
        let block_marker = content.as_array().is_some_and(|a| {
            a.len() == 1
                && a[0].get("type").and_then(Value::as_str) == Some("text")
                && a[0].get("text").and_then(Value::as_str).is_some_and(marker)
        });
        if marker(text) || block_marker {
            self.interrupt(p, ts);
            return Outcome::Mapped;
        }
        if meta && lead.is_some_and(|t| t.trim_start().starts_with(CONTEXT_REPORT)) {
            // The `/context` report: model context, and the breakdown in `info`.
            let pointer = if content.is_string() { "/message/content" } else { "/message/content/0/text" };
            context_report(p, rec, pointer);
            return Outcome::Hidden("model_context");
        }
        if meta {
            self.inherit(rec);
        }
        if meta || origin == Some("coordinator") {
            return Outcome::Hidden("model_context");
        }
        if text.contains("<local-command-caveat>") && !text.contains("<command-name>") {
            return Outcome::Hidden("model_context");
        }
        // The output record of the command just echoed is its output; any
        // other record is a prompt, whatever it holds (`command_output`).
        if let Some(menu) = self.command_output(p, text) {
            if let Some(out) = tag(text, "local-command-stdout") {
                // A model or effort set in Claude Code's pickers: written at
                // once, before any turn (the next assistant record states it
                // again).
                for (c, v) in switched(out) {
                    if c == SettingCategory::Model {
                        self.window(p, Some(&v), None);
                    }
                    let v = if c == SettingCategory::Model { requested_form(&v) } else { v };
                    Self::switched_setting(p, c, &v, ts);
                }
                // Or the change refused.
                self.refused_setting(p, None, out, ts);
                // What the limit menu says of the wait.
                if menu {
                    say_of_wait(p, out, ts);
                }
            }
            let out = tag(text, "local-command-stdout").or_else(|| tag(text, "bash-stdout")).unwrap_or_default();
            let err = tag(text, "bash-stderr").unwrap_or_default();
            let joined = if err.is_empty() { out.to_owned() } else { format!("{out}\n{err}") };
            if let Some(id) = self.last_command.clone() {
                let body = p.body_text(rec, "/message/content", Render::Text, &joined, None);
                p.update(&id, |b| {
                    if let ItemBody::Command(c) = b {
                        c.output = Some(body);
                    }
                });
            }
            end_local_command(p, ts);
            return Outcome::Merged;
        }
        if let Some(name) = tag(text, "command-name") {
            login_seen(p, name);
            self.delivered(p, text, false);
            let id = ItemId::from(format!("c:{uuid}"));
            let pos = rec.pos();
            p.begin_turn(format!("turn:{uuid}"), pos, ts, TurnOriginKind::Prompt, Some(id.as_str()));
            p.upsert(
                id.clone(),
                pos,
                ts,
                ItemBody::Command(CommandEcho {
                    name: name.to_owned(),
                    args: tag(text, "command-args").filter(|a| !a.is_empty()).map(str::to_owned),
                    shell: None,
                    output: None,
                }),
            );
            self.last_command = Some(id);
            return Outcome::Mapped;
        }
        if let Some(cmd) = tag(text, "bash-input") {
            self.delivered(p, text, false);
            let id = ItemId::from(format!("c:{uuid}"));
            let pos = rec.pos();
            p.begin_turn(format!("turn:{uuid}"), pos, ts, TurnOriginKind::Prompt, Some(id.as_str()));
            p.upsert(
                id.clone(),
                pos,
                ts,
                ItemBody::Command(CommandEcho {
                    name: "!".into(),
                    args: Some(cmd.to_owned()),
                    shell: Some(true),
                    output: None,
                }),
            );
            self.last_command = Some(id);
            return Outcome::Mapped;
        }
        // A prompt.
        let blocks = self.user_blocks(p, rec, "/message/content");
        if blocks.is_empty() {
            return Outcome::Hidden("empty_prompt");
        }
        let typed = String::from_utf8_lossy(&crate::content::render(content, Render::Prompt)).into_owned();
        // Typed at idle (it came out of no `dequeue`, and does not say it
        // was queued: observed `promptSource` `typed` at idle, `queued`
        // after a dequeue): Claude Code takes whatever it holds before such
        // a prompt, so nothing held now is waiting for a turn. Entries left
        // (its own that it never delivers, or one whose `dequeue` was not
        // recorded) go.
        if self.dequeued == 0 && self.took.is_none() && rec.str("/promptSource") != Some("queued") {
            self.private.clear();
            p.set_facts(|f| f.queue.clear());
        }
        self.delivered(p, &typed, false);
        let id = ItemId::from(format!("u:{uuid}"));
        let pos = rec.pos();
        p.begin_turn(format!("turn:{uuid}"), pos, ts, TurnOriginKind::Prompt, Some(id.as_str()));
        p.upsert(
            id.clone(),
            pos,
            ts,
            ItemBody::UserMessage(UserMessage {
                blocks,
                delivery: None,
                command_id: None,
            }),
        );
        self.message_of.insert(uuid, id);
        Outcome::Mapped
    }

    /// A record that only adds context to its parent (an attachment, a
    /// hidden user record) belongs to the message its parent belongs to.
    fn inherit(&mut self, rec: &Rec) {
        let message = rec.str("/parentUuid").and_then(|p| self.message_of.get(p)).cloned();
        if let (Some(uuid), Some(message)) = (rec.str("/uuid"), message) {
            self.message_of.insert(uuid.to_owned(), message);
        }
    }

    fn interrupt(&mut self, p: &mut Projection, ts: Option<&str>) {
        self.stop_phase = None;
        let running: Vec<ItemId> = p
            .current_turn_id()
            .map(|t| p.turn_item_ids(t).to_vec())
            .unwrap_or_default();
        for id in running {
            p.tool(&id, |t| {
                if !t.state.is_final() {
                    t.state = ToolState::Interrupted;
                }
            });
        }
        p.with_turn(|t| {
            t.state = TurnState::Ended;
            t.outcome = Some(TurnOutcome::Interrupted);
            t.ended_at = ts.map(str::to_owned);
        });
    }

    /// A message from another session or a teammate: `origin.body` when the
    /// record has it, else the `<teammate-message>` blocks of the text (one
    /// item each), else the text. A sub-agent's report (`origin.handback`,
    /// 2.1.352, observed) is the report itself (`origin.handbackReportText`),
    /// not `origin.body` (Claude Code's frame around it). A sender that is a
    /// task of this conversation (`origin.from`: an agent id or name) is that
    /// task (`task_id`). `base` is where the record
    /// keeps `origin` ("" or "/attachment"), `text` its text; `turn`: a
    /// delivered message wakes the agent (a turn of its own unless one runs
    /// and the record is the model's copy).
    fn peer(&mut self, p: &mut Projection, rec: &Rec, meta: bool, base: &str, text: &str, turn: bool) -> Outcome {
        // It left Claude Code's queue; its own record (not the `queued_command`
        // copy of a running turn) settles a dequeue made while it was held.
        let raw = plain_text(rec.get(text)).unwrap_or_default();
        self.forget_private(&raw);
        if turn {
            self.delivered(p, &raw, true);
        }
        let ts = rec.str("/timestamp");
        let uuid = rec.str("/uuid").unwrap_or_default();
        let report = format!("{base}/origin/handbackReportText");
        let handback = rec.get(&format!("{base}/origin/handback")).as_bool() == Some(true) && !rec.get(&report).is_null();
        let origin_body = if handback { report } else { format!("{base}/origin/body") };
        let sender = rec.str(&format!("{base}/origin/from"));
        let named = rec.str(&format!("{base}/origin/name")).or(sender).map(str::to_owned);
        let parsed = if rec.get(&origin_body).is_null() { plain_text(rec.get(text)).as_deref().and_then(teammate_messages) } else { None };
        let task_id = sender.filter(|_| parsed.is_none()).and_then(|s| self.task_key(p.facts(), None, s)).map(TaskId::from);
        let messages: Vec<(Option<String>, Option<Body>, Option<String>)> = match parsed {
            Some(list) => list.into_iter().map(|t| (t.from.or_else(|| named.clone()), (!t.body.is_empty()).then(|| crate::content::bounded(&t.body)), t.kind)).collect(),
            None => vec![(named, p.body(rec, &origin_body, Render::Text).or_else(|| p.body(rec, text, Render::Text)), handback.then(|| HANDBACK.to_owned()))],
        };
        let first = ItemId::from(format!("p:{uuid}"));
        let pos = rec.pos();
        if turn && (!meta || p.current_turn().is_none_or(|t| t.state != TurnState::Running)) {
            p.begin_turn(format!("turn:{uuid}"), pos, ts, TurnOriginKind::Peer, Some(first.as_str()));
        }
        for (i, (from, body, message_type)) in messages.into_iter().enumerate() {
            let (id, pos) = if i == 0 { (first.clone(), pos) } else { (ItemId::from(format!("p:{uuid}:{i}")), rec.pos()) };
            p.upsert(
                id,
                pos,
                ts,
                ItemBody::PeerMessage(PeerMessage {
                    state: PeerState::Delivered,
                    from,
                    from_session: None,
                    body,
                    to: None,
                    message_type,
                    encrypted: None,
                    task_id: task_id.clone(),
                }),
            );
        }
        Outcome::Mapped
    }

    /// The prompt Claude Code writes itself to go on once a usage limit
    /// resets (a meta record, `origin.kind: "auto-continuation"`): no
    /// message of the user's. It starts a turn that says so, and the wait
    /// is over (if the request meets the limit again, its error sets a new
    /// one).
    fn limit_reset(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let text = String::from_utf8_lossy(&crate::content::render(rec.get("/message/content"), Render::Prompt)).into_owned();
        self.internal_delivered(p, &text);
        p.set_facts(|f| f.limit = None);
        if p.current_turn().is_none_or(|t| t.state != TurnState::Running) {
            let uuid = rec.str("/uuid").unwrap_or_default();
            p.begin_turn(format!("turn:{uuid}"), rec.pos(), rec.str("/timestamp"), TurnOriginKind::LimitReset, None);
        }
        Outcome::Mapped
    }

    /// A record of Claude Code's notifications: every block applies to its
    /// task, in order (`end_task`), each a task notice of its own (the
    /// first `n:<uuid>`, the next `n:<uuid>:<i>`). `meta`: it starts no
    /// turn of its own. A delivered notice opens a turn only when Claude
    /// Code runs one for it: one it writes only into the transcript
    /// (`queueTranscriptOnly`, 2.1.337: the `stopped` notices on resume)
    /// opens none.
    fn task_notification(&mut self, p: &mut Projection, rec: &Rec, pointer: &str, meta: bool) -> Outcome {
        let ts = rec.str("/timestamp");
        let uuid = rec.str("/uuid").unwrap_or_default();
        let text = String::from_utf8_lossy(&crate::content::render(rec.get(pointer), Render::Text)).into_owned();
        // The origin may say so of text that holds no block: its tags, if
        // any, are still read.
        let mut blocks = notifications(&text);
        if blocks.is_empty() {
            blocks.push((text.as_str(), parse_block(&text)));
        }
        self.forget_private(&text);
        if !meta {
            self.delivered(p, &text, true);
        }
        let first = ItemId::from(format!("n:{uuid}"));
        let pos = rec.pos();
        let turn = !meta && rec.get("/queueTranscriptOnly").as_bool() != Some(true);
        if turn && p.current_turn().is_none_or(|t| t.state != TurnState::Running) {
            p.begin_turn(format!("turn:{uuid}"), pos, ts, TurnOriginKind::BackgroundTask, Some(first.as_str()));
            let task = blocks[0].1.task.clone();
            p.with_turn(|t| {
                if let Some(o) = &mut t.origin {
                    o.task_id = (!task.is_empty()).then(|| TaskId::from(task.as_str()));
                }
            });
        }
        for (i, (block, n)) in blocks.into_iter().enumerate() {
            let (_, found) = self.end_task(p, &n, Some(block), ts);
            let (id, pos) = if i == 0 { (first.clone(), pos) } else { (ItemId::from(format!("n:{uuid}:{i}")), rec.pos()) };
            p.upsert(
                id,
                pos,
                ts,
                ItemBody::TaskNotice(TaskNotice {
                    task_id: TaskId::from(n.task),
                    state: n.state.unwrap_or(TaskState::Indeterminate),
                    title: None,
                    launched_by: n.call.as_deref().map(tool_item).or(found),
                    duration_ms: None,
                    summary: n.summary.as_deref().map(crate::content::bounded),
                }),
            );
        }
        Outcome::Mapped
    }

    // -----------------------------------------------------------------
    // assistant

    /// More work after the Stop hooks ran behind the turn's final answer,
    /// before its `turn_duration` and with no user input between: a hook
    /// sent the agent back, so that turn goes on (reopened: the answer's
    /// `end_turn` had ended it) and the answer was interim. Its `final`
    /// mark goes, and the hook run is `blocked` and points at it
    /// (`target`).
    fn stop_hook_continues(&mut self, p: &mut Projection, msg_id: &str) {
        let Some((turn, answer, hook)) = self.stop_blocked.take() else { return };
        if answer.as_str() == format!("m:{msg_id}") {
            // A later block of the answer itself.
            self.stop_blocked = Some((turn, answer, hook));
            return;
        }
        if p.current_turn_id() != Some(&turn) || self.stop_phase.as_ref() != Some(&turn) {
            // Another turn began since, or this one's `turn_duration` came.
            return;
        }
        p.with_turn(|t| {
            t.state = TurnState::Running;
            t.outcome = None;
            t.end_reason = None;
            t.ended_at = None;
            t.duration_ms = None;
        });
        p.update(&answer, |b| {
            if let ItemBody::AssistantMessage(m) = b {
                m.final_answer = None;
            }
        });
        p.update(&hook, |b| {
            if let ItemBody::Hook(h) = b {
                h.outcome = HookOutcome::Blocked;
                h.target = Some(answer.clone());
            }
        });
    }

    fn assistant(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let uuid = rec.str("/uuid").unwrap_or_default().to_owned();
        let msg_id = rec.str("/message/id").unwrap_or(&uuid).to_owned();
        let model = rec.str("/message/model").filter(|m| *m != "<synthetic>");
        let stop = rec.str("/message/stop_reason");
        if let Some(m) = model {
            // The model the session asked for (`requestedModel`: an alias
            // already resolved, `[1m]` kept), the form the catalog names its
            // options by (`resolved_model`); else the one that answered.
            let requested = rec.str("/requestedModel").filter(|r| !r.is_empty());
            Self::setting(p, SettingCategory::Model, requested.unwrap_or(m), ts);
            self.window(p, requested, Some(m));
        }
        if let Some(e) = rec.str("/effort") {
            Self::setting(p, SettingCategory::Effort, e, ts);
        }
        // Any assistant record ends a retry: the request got an answer, or
        // the retries gave up with an error message (below).
        let api_error = rec.get("/isApiErrorMessage").as_bool() == Some(true);
        // Claude Code's own filler after the result it writes for a call cut
        // off by the end of its process (2.1.332, observed: model
        // `<synthetic>`, no API error, "No response requested."): no reply,
        // and the turn stays as it ended.
        if rec.str("/message/model") == Some("<synthetic>") && !api_error && !p.current_turn().is_some_and(|t| t.state == TurnState::Running) {
            return Outcome::Hidden("synthetic_filler");
        }
        if p.facts().retry.is_some() || (!api_error && (p.facts().limit.is_some() || p.facts().auth.is_some())) {
            // A real reply (not a synthetic error): a usage limit is over,
            // and the agent is signed in.
            p.set_facts(|f| {
                f.retry = None;
                if !api_error {
                    f.limit = None;
                    f.auth = None;
                }
            });
        }
        if api_error {
            let text = String::from_utf8_lossy(&crate::content::render(rec.get("/message/content"), Render::Text)).into_owned();
            let code = rec
                .str("/error")
                .or_else(|| rec.str("/apiErrorType"))
                .map(str::to_owned);
            // A usage limit: the synthetic error says the limit was reached
            // (observed: `apiError: usage_limit_reached`, beside `error:
            // rate_limit` and `quotaLimits {status, resetsAt, rateLimitType,
            // …}`; quota data alone is no such mark), or (inferred) says "Usage
            // limit reached…" or has a usage-limit code. Its text is the
            // limit's message, and the turn failed on the usage limit. The reset
            // time is `resetsAt` (epoch seconds), else the clock time its words
            // name, on this machine's clock (inferred). The window is
            // `rateLimitType` as written ("five_hour", the names of the
            // account's windows; its words inferred).
            let usage_limit = rec.str("/apiError") == Some("usage_limit_reached")
                || code.as_deref().map(error_category) == Some(ErrorCategory::UsageLimit)
                || text.trim_start().starts_with("Usage limit reached");
            let mut resets_at = None;
            if usage_limit {
                let message = text.trim().to_owned();
                resets_at = rec
                    .get("/quotaLimits/resetsAt")
                    .as_i64()
                    .or_else(|| rec.get("/apiErrorParams/rate_limit_info/resetsAt").as_i64())
                    .map(crate::agents::rfc3339_from_unix)
                    .or_else(|| crate::agents::clock_time_in(&message).zip(ts).and_then(|((h, m), at)| crate::agents::next_local_clock(at, h, m)));
                let resets = resets_at.clone();
                let window = rec
                    .str("/quotaLimits/rateLimitType")
                    .or_else(|| rec.str("/apiErrorParams/rate_limit_info/rateLimitType"))
                    .filter(|w| !w.is_empty())
                    .map(str::to_owned);
                p.set_facts(|f| {
                    f.limit = Some(LimitState { window, resets_at: resets, continues_at: None, auto_continue: Some(AutoContinue::Indeterminate), message: Some(message), limit_type: None });
                    f.limit_wait_at = None;
                    f.limit_reset_passed = false;
                });
                self.limit_notice = Some(ItemId::from(format!("e:{uuid}")));
            }
            // An auth error: signed out until a reply or `/login`.
            if code.as_deref().map(error_category) == Some(ErrorCategory::Auth) {
                let detail = first_line(&text);
                p.set_facts(|f| f.auth = Some(AuthState { state: AuthStatus::SignedOut, detail, url: None, code: None }));
            }
            let pos = rec.pos();
            p.ensure_turn(format!("turn:{uuid}"), pos, ts);
            p.upsert(
                format!("e:{uuid}"),
                pos,
                ts,
                ItemBody::Notice(Notice {
                    text: text.clone(),
                    level: Some(NoticeLevel::Error),
                    source_label: None,
                    attempt: None,
                    max_attempts: None,
                    resets_at: None,
                    ephemeral: None,
                }),
            );
            p.with_turn(|t| {
                t.state = TurnState::Ended;
                t.outcome = Some(TurnOutcome::Failed);
                t.ended_at = ts.map(str::to_owned);
                t.error = Some(TurnError {
                    category: if usage_limit { ErrorCategory::UsageLimit } else { code.as_deref().map(error_category).unwrap_or(ErrorCategory::Indeterminate) },
                    code: code.clone(),
                    message: Some(crate::content::bounded(&text)),
                    retryable: None,
                    resets_at,
                });
            });
            return Outcome::Mapped;
        }
        let blocks = rec.get("/message/content").as_array().cloned().unwrap_or_default();
        let mut created = false;
        let mut merged = false;
        if !blocks.is_empty() {
            self.stop_hook_continues(p, &msg_id);
            p.ensure_turn(format!("turn:{uuid}"), rec.offset * 256, ts);
        }
        let phase = match stop {
            Some("tool_use") => Some(MessagePhase::Commentary),
            Some("end_turn") | Some("stop_sequence") => Some(MessagePhase::Answer),
            _ => None,
        };
        let ending = match stop {
            Some("max_tokens") => Some(MessageEnding::MaxTokens),
            Some("refusal") => Some(MessageEnding::Refusal),
            _ => None,
        };
        let final_answer = (stop == Some("end_turn")).then_some(true);
        for (i, b) in blocks.iter().enumerate() {
            let bp = format!("/message/content/{i}");
            match b.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    let Some(body) = p.body(rec, &format!("{bp}/text"), Render::Text) else { continue };
                    let id = ItemId::from(format!("m:{msg_id}"));
                    if p.has(&id) {
                        p.update(&id, |x| {
                            if let ItemBody::AssistantMessage(m) = x {
                                m.blocks.push(Block::Text { body });
                                if phase.is_some() {
                                    m.phase = phase.clone();
                                }
                                if ending.is_some() {
                                    m.ending = ending.clone();
                                }
                                if final_answer.is_some() {
                                    m.final_answer = final_answer;
                                }
                            }
                        });
                        merged = true;
                    } else {
                        p.upsert(
                            id,
                            rec.pos(),
                            ts,
                            ItemBody::AssistantMessage(AssistantMessage {
                                blocks: vec![Block::Text { body }],
                                phase: phase.clone(),
                                model: model.map(str::to_owned),
                                ending: ending.clone(),
                                streaming: None,
                                author: None,
                                final_answer,
                            }),
                        );
                        created = true;
                    }
                }
                "thinking" | "redacted_thinking" => {
                    let body = p.body(rec, &format!("{bp}/thinking"), Render::Text);
                    let visibility = match (&body, rec.str("/thinkingDisplay")) {
                        (None, _) => ReasoningVisibility::Redacted,
                        (Some(_), Some("summarized" | "summary" | "highlights")) => ReasoningVisibility::Summary,
                        (Some(_), _) => ReasoningVisibility::Full,
                    };
                    p.upsert(
                        format!("r:{uuid}:{i}"),
                        rec.pos(),
                        ts,
                        ItemBody::Reasoning(Reasoning {
                            visibility,
                            body,
                            subject: None,
                            duration_ms: rec.u64("/thinkingDurationMs"),
                            tokens: None,
                            streaming: None,
                        }),
                    );
                    created = true;
                }
                "tool_use" | "server_tool_use" => {
                    let Some(call) = b.get("id").and_then(Value::as_str) else { continue };
                    let name = b.get("name").and_then(Value::as_str).unwrap_or("unknown");
                    let input = b.get("input").cloned().unwrap_or(Value::Null);
                    let (kind, mut display, summary, locations) = tool_meta(name, &input);
                    if kind == ToolKind::Agent {
                        display = Some(ToolDisplay::Task {
                            task_id: TaskId::from(call),
                            agent_type: input.get("subagent_type").and_then(Value::as_str).map(str::to_owned),
                            description: input.get("description").and_then(Value::as_str).map(str::to_owned),
                            background: input.get("run_in_background").and_then(Value::as_bool),
                        });
                        let item = tool_item(call);
                        let background = input.get("run_in_background").and_then(Value::as_bool) == Some(true);
                        p.set_facts(|f| {
                            f.tasks.insert(
                                call.to_owned(),
                                Task {
                                    id: TaskId::from(call),
                                    kind: if background { TaskKind::BackgroundAgent } else { TaskKind::Subagent },
                                    state: TaskState::Running,
                                    title: input.get("description").and_then(Value::as_str).map(str::to_owned),
                                    agent: Some(AgentRef {
                                        task_id: Some(TaskId::from(call)),
                                        name: input.get("name").and_then(Value::as_str).map(str::to_owned),
                                        agent_type: input.get("subagent_type").and_then(Value::as_str).map(str::to_owned),
                                    }),
                                    model: input.get("model").and_then(Value::as_str).map(str::to_owned),
                                    launched_by: Some(item),
                                    parent_task_id: None,
                                    child_conversation: None,
                                    background: background.then_some(true),
                                    started_at: ts.map(str::to_owned),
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
                    if let Some(ToolDisplay::Todo { entries, .. }) = &display {
                        let entries = entries.clone();
                        let item = tool_item(call);
                        p.set_facts(|f| {
                            f.plan = Some(Plan {
                                kind: PlanKind::Todo,
                                entries,
                                explanation: None,
                                updated_at: ts.map(str::to_owned),
                                source_item: Some(item),
                            })
                        });
                    }
                    let input_body = p.body(rec, &format!("{bp}/input"), Render::Json);
                    self.tools.insert(call.to_owned(), name.to_owned());
                    if matches!(name, "ScheduleWakeup" | "CronCreate" | "CronDelete") {
                        self.schedule_inputs.insert(call.to_owned(), input.clone());
                    }
                    if matches!(name, "TaskCreate" | "TaskUpdate" | "TaskGet" | "TaskList") {
                        self.task_inputs.insert(call.to_owned(), input.clone());
                    }
                    if name == "SubagentHandback" {
                        if let Some(report) = p.body(rec, &format!("{bp}/input/message"), Render::Text) {
                            self.handbacks.insert(call.to_owned(), report);
                        }
                    }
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
                            input: input_body,
                            output: None,
                            images: vec![],
                            error: None,
                            output_cleared: None,
                            display,
                            locations,
                            duration_ms: None,
                            requester: None,
                            started_at: ts.map(str::to_owned),
                            ended_at: None,
                        })),
                    );
                    created = true;
                }
                t if t.ends_with("_tool_result") => {
                    // Server tool results (web search) merge into their call:
                    // a list of results (`url`, `title`), or an error object
                    // with its `error_code`.
                    if let Some(call) = b.get("tool_use_id").and_then(Value::as_str) {
                        let out = p.body(rec, &format!("{bp}/content"), Render::Json);
                        let content = b.get("content").unwrap_or(&Value::Null);
                        let error = content.get("error_code").and_then(Value::as_str).map(str::to_owned);
                        let links: Vec<WebResult> = content
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|r| {
                                Some(WebResult {
                                    url: r.get("url").and_then(Value::as_str)?.to_owned(),
                                    title: r.get("title").and_then(Value::as_str).map(str::to_owned),
                                })
                            })
                            .take(20)
                            .collect();
                        p.tool(&tool_item(call), |t| {
                            t.output = out;
                            t.state = if error.is_some() { ToolState::Failed } else { ToolState::Succeeded };
                            t.error = error;
                            if let Some(ToolDisplay::Web { results, .. }) = &mut t.display {
                                *results = links;
                            }
                        });
                        merged = true;
                    }
                }
                other => {
                    let label = format!("assistant:{other}");
                    p.unsupported(rec, label, b.get("signature").is_some() || b.get("data").is_some());
                    created = true;
                }
            }
        }
        // Context occupancy from the latest main-thread usage.
        if let Some(u) = rec.get("/message/usage").as_object() {
            let g = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
            let used = g("input_tokens") + g("cache_read_input_tokens") + g("cache_creation_input_tokens");
            if used > 0 {
                p.set_info(|i| {
                    i.context.get_or_insert_with(ContextUsage::default).used_tokens = Some(used);
                });
            }
        }
        match stop {
            Some("end_turn") | Some("stop_sequence") | Some("max_tokens") | Some("refusal") => {
                let outcome = match stop {
                    Some("max_tokens") => TurnOutcome::Truncated,
                    Some("refusal") => TurnOutcome::Refused,
                    _ => TurnOutcome::Completed,
                };
                p.with_turn(|t| {
                    t.state = TurnState::Ended;
                    t.outcome = Some(outcome);
                    t.end_reason = stop.map(str::to_owned);
                    t.ended_at = ts.map(str::to_owned);
                });
                self.stop_phase = p.current_turn_id().cloned();
            }
            _ => {}
        }
        if created {
            Outcome::Mapped
        } else if merged {
            Outcome::Merged
        } else {
            Outcome::Hidden("empty_message")
        }
    }

    // -----------------------------------------------------------------
    // system

    fn system(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let uuid = rec.str("/uuid").unwrap_or_default().to_owned();
        let sub = rec.str("/subtype").unwrap_or("");
        let level = |rec: &Rec| rec.str("/level").map(|l| match l {
            "suggestion" | "notice" => NoticeLevel::Info,
            other => NoticeLevel::from(other),
        });
        match sub {
            "compact_boundary" => {
                let id = ItemId::from(format!("k:{uuid}"));
                let after = rec.u64("/compactMetadata/postTokens");
                p.upsert(
                    id.clone(),
                    rec.pos(),
                    ts,
                    ItemBody::Compaction(Compaction {
                        state: CompactionState::Completed,
                        trigger: rec.str("/compactMetadata/trigger").map(str::to_owned),
                        tokens_before: rec.u64("/compactMetadata/preTokens"),
                        tokens_after: after,
                        duration_ms: rec.u64("/compactMetadata/durationMs"),
                        while_idle: None,
                        summary: None,
                        earlier: None,
                    }),
                );
                self.last_compaction = Some(id);
                // The context the last reading and a `/context` report
                // described is gone: the reading is `postTokens` until the
                // next reply (none without it).
                p.set_info(|i| {
                    if after.is_some() || i.context.is_some() {
                        let c = i.context.get_or_insert_with(ContextUsage::default);
                        c.used_tokens = after;
                        c.breakdown = None;
                    }
                });
                Outcome::Mapped
            }
            "stop_hook_summary" => {
                // `preventedContinuation` is not read: observed `false` when
                // a hook sent the model back to work (`decision: "block"`,
                // with one `hookErrors` entry) and `true` when a hook made it
                // stop (`continue: false`). Whether it was sent back shows
                // when the turn goes on before its `turn_duration`
                // (`stop_hook_continues`): the run is `blocked` then.
                let errors = rec.get("/hookErrors").as_array().map_or(0, Vec::len);
                let outcome = if errors > 0 { HookOutcome::Failed } else { HookOutcome::Passed };
                let infos = rec.get("/hookInfos").as_array().cloned().unwrap_or_default();
                let duration: u64 = infos.iter().filter_map(|h| h.get("durationMs").and_then(Value::as_u64)).sum();
                let output = if errors > 0 { p.body(rec, "/hookErrors", Render::Json) } else { None };
                let id = ItemId::from(format!("h:{uuid}"));
                {
                    // The answer it ran after, if the turn has one.
                    self.stop_blocked = p.current_turn_id().cloned().and_then(|turn| {
                        let answer = p.turn_item_ids(&turn).iter().rev().find(|i| {
                            p.item(*i).is_some_and(|it| matches!(&it.body, ItemBody::AssistantMessage(m) if m.final_answer == Some(true)))
                        })?;
                        Some((turn.clone(), answer.clone(), id.clone()))
                    });
                }
                p.upsert(
                    id,
                    rec.pos(),
                    ts,
                    ItemBody::Hook(HookRun {
                        outcome,
                        event: Some("Stop".into()),
                        name: infos.first().and_then(|h| h.get("command")).and_then(Value::as_str).and_then(first_line),
                        exit_code: None,
                        duration_ms: (!infos.is_empty()).then_some(duration),
                        output,
                        target: None,
                    }),
                );
                Outcome::Mapped
            }
            "turn_duration" => {
                self.stop_phase = None;
                let ms = rec.u64("/durationMs");
                p.with_turn(|t| {
                    t.duration_ms = ms;
                    if t.state == TurnState::Running {
                        t.state = TurnState::Ended;
                        t.outcome.get_or_insert(TurnOutcome::Completed);
                        t.ended_at = ts.map(str::to_owned);
                    }
                });
                Outcome::Mapped
            }
            "informational" | "bridge_status" => {
                let text = rec.str("/content").unwrap_or_default().to_owned();
                // While a usage limit holds, a note (`informational`) about its wait
                // (`WAIT_WORDS`) sets the wait's state. The note that sets it to go on by
                // itself takes the place of the limit's error notice (one item for the one
                // event); any other note, with or without a time, is a notice of its own.
                let informational = rec.str("/subtype") == Some("informational");
                if informational && say_of_wait(p, &text, ts) == Some(AutoContinue::Scheduled) {
                    let note = Notice { text, level: level(rec), source_label: None, attempt: None, max_attempts: None, resets_at: None, ephemeral: None };
                    if let Some(id) = self.limit_notice.clone() {
                        if p.update(&id, |b| *b = ItemBody::Notice(note.clone())) {
                            return Outcome::Merged;
                        }
                    }
                    p.upsert(format!("i:{uuid}"), rec.pos(), ts, ItemBody::Notice(note));
                    return Outcome::Mapped;
                }
                p.upsert(
                    format!("i:{uuid}"),
                    rec.pos(),
                    ts,
                    ItemBody::Notice(Notice {
                        text,
                        level: level(rec),
                        source_label: None,
                        attempt: None,
                        max_attempts: None,
                        resets_at: None,
                        ephemeral: None,
                    }),
                );
                Outcome::Mapped
            }
            "local_command" => {
                let content = rec.str("/content").unwrap_or_default();
                // Claude Code 2.1.332 writes a local command as two system
                // records: the command (`<command-name>`, args), then its
                // output (`<local-command-stdout>`), merged into it.
                if !content.contains("<command-name>") {
                    if let Some(out) = tag(content, "local-command-stdout") {
                        // What a picker set, and what the limit menu says of the wait.
                        for (c, v) in switched(out) {
                            Self::switched_setting(p, c, &v, ts);
                        }
                        self.refused_setting(p, rec.str("/commandRun/command"), out, ts);
                        // What the limit menu says of the wait, in its own output
                        // only (the command the record names, else the one just
                        // echoed).
                        let menu = match rec.str("/commandRun/command") {
                            Some(n) => is_limit_menu(n) && content.trim_start().starts_with("<local-command-stdout>"),
                            None => self.command_output(p, content) == Some(true),
                        };
                        if menu {
                            say_of_wait(p, out, ts);
                        }
                    }
                    if let (Some(out), Some(id)) = (tag(content, "local-command-stdout").or_else(|| tag(content, "local-command-stderr")), self.last_command.clone()) {
                        let body = p.body_text(rec, "/content", Render::Text, out, None);
                        p.update(&id, |b| {
                            if let ItemBody::Command(c) = b {
                                c.output = Some(body);
                            }
                        });
                        end_local_command(p, ts);
                        return Outcome::Merged;
                    }
                } else {
                    login_seen(p, tag(content, "command-name").unwrap_or_default());
                    self.delivered(p, content, false);
                    let id = ItemId::from(format!("c:{uuid}"));
                    let pos = rec.pos();
                    p.begin_turn(format!("turn:{uuid}"), pos, ts, TurnOriginKind::Prompt, Some(id.as_str()));
                    p.upsert(
                        id.clone(),
                        pos,
                        ts,
                        ItemBody::Command(CommandEcho {
                            name: tag(content, "command-name").unwrap_or("command").to_owned(),
                            args: tag(content, "command-args").filter(|a| !a.is_empty()).map(str::to_owned),
                            shell: None,
                            output: None,
                        }),
                    );
                    self.last_command = Some(id);
                    return Outcome::Mapped;
                }
                let name = rec
                    .str("/commandRun/command")
                    .map(str::to_owned)
                    .or_else(|| tag(content, "command-name").map(str::to_owned))
                    .unwrap_or_else(|| "command".into());
                login_seen(p, &name);
                let out = tag(content, "local-command-stdout").unwrap_or(content).to_owned();
                let output = (!out.is_empty()).then(|| p.body_text(rec, "/content", Render::Text, &out, None));
                let id = ItemId::from(format!("c:{uuid}"));
                p.upsert(
                    id.clone(),
                    rec.pos(),
                    ts,
                    ItemBody::Command(CommandEcho {
                        name,
                        args: rec.str("/commandRun/args").filter(|a| !a.is_empty()).map(str::to_owned),
                        shell: None,
                        output,
                    }),
                );
                self.last_command = Some(id);
                Outcome::Mapped
            }
            "away_summary" => {
                let Some(body) = p.body(rec, "/content", Render::Text) else {
                    return Outcome::Hidden("empty_recap");
                };
                p.upsert(format!("s:{uuid}"), rec.pos(), ts, ItemBody::Recap(Recap { body }));
                Outcome::Mapped
            }
            "api_error" => {
                let attempt = rec.u64("/retryAttempt").map(|v| v as u32);
                let max = rec.u64("/maxRetries").map(|v| v as u32);
                let text = rec
                    .str("/error/error/message")
                    .or_else(|| rec.str("/error/message"))
                    .or_else(|| rec.str("/content"))
                    .unwrap_or("API error")
                    .to_owned();
                p.upsert(
                    format!("i:{uuid}"),
                    rec.pos(),
                    ts,
                    ItemBody::Notice(Notice {
                        text: text.clone(),
                        level: Some(NoticeLevel::Error),
                        source_label: None,
                        attempt,
                        max_attempts: max,
                        resets_at: None,
                        ephemeral: None,
                    }),
                );
                // The next attempt: the record's time plus its `retryInMs`.
                let next_at = rec.u64("/retryInMs").zip(ts).and_then(|(ms, at)| crate::agents::rfc3339_plus_ms(at, ms));
                p.set_facts(|f| {
                    f.retry = Some(RetryState {
                        attempt,
                        max_attempts: max,
                        next_at,
                        reason: Some(text),
                    })
                });
                Outcome::Mapped
            }
            // The user stopped background agents (measured next to the
            // `enqueue` of Claude Code's line that it did, 2.1.337; its own
            // fields are not read). That `enqueue` is Claude Code's own.
            "agents_killed" => {
                let Some(text) = self.last_enqueue.take() else {
                    self.killed = Some((uuid, ts.map(str::to_owned)));
                    return Outcome::Hidden("queue_bookkeeping");
                };
                let mut public = false;
                p.set_facts(|f| {
                    if let Some(i) = f.queue.iter().rposition(|q| q.text.text.as_deref().is_some_and(|t| same_text(t, &text))) {
                        f.queue.remove(i);
                        public = true;
                    }
                });
                if public {
                    self.private.push(text.clone());
                }
                self.agent_stopped(p, &text, &uuid, rec.pos(), ts);
                Outcome::Mapped
            }
            other => {
                if other == "scheduled_task_fire" {
                    // A schedule fired: the record's own fields are not
                    // described, so the one-shots due by its time (a minute's slack) go.
                    if let Some(at) = ts.and_then(crate::agents::unix_ms_from_rfc3339) {
                        p.fire_due(at, 60_000);
                    }
                }
                p.unsupported(rec, format!("system:{other}"), false);
                Outcome::Unsupported(format!("system:{other}"))
            }
        }
    }

    // -----------------------------------------------------------------
    // attachment

    fn attachment(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let ts = rec.str("/timestamp");
        let uuid = rec.str("/uuid").unwrap_or_default().to_owned();
        let kind = rec.str("/attachment/type").unwrap_or("");
        // A queued command is a message of its own; any other attachment
        // adds context to the message before it.
        if kind != "queued_command" {
            self.inherit(rec);
        }
        if MODEL_CONTEXT.contains(&kind) {
            return Outcome::Hidden("model_context");
        }
        if BOOKKEEPING_ATTACHMENTS.contains(&kind) {
            return Outcome::Hidden("bookkeeping");
        }
        match kind {
            "queued_command" => {
                // Measured: `commandMode` and `origin.kind` both say
                // `task-notification`; either, or the block itself, will do.
                let notice = rec.str("/attachment/commandMode") == Some("task-notification")
                    || rec.str("/attachment/origin/kind") == Some("task-notification")
                    || (rec.get("/attachment/origin").is_null() && rec.str("/attachment/prompt").is_some_and(is_notification));
                if rec.get("/attachment/isMeta").as_bool() == Some(true) {
                    // No row. Hiding concerns only the row: the ends its
                    // notifications say still apply.
                    if notice {
                        let text = String::from_utf8_lossy(&crate::content::render(rec.get("/attachment/prompt"), Render::Text)).into_owned();
                        self.forget_private(&text);
                        if self.apply_notifications(p, &text, ts) {
                            return Outcome::Mapped;
                        }
                    }
                    return Outcome::Hidden("model_context");
                }
                let teammates = rec.get("/attachment/origin").is_null() && rec.str("/attachment/prompt").and_then(teammate_messages).is_some();
                match rec.str("/attachment/origin/kind") {
                    Some("task-notification") => return self.task_notification(p, rec, "/attachment/prompt", true),
                    _ if notice => return self.task_notification(p, rec, "/attachment/prompt", true),
                    Some("peer") => return self.peer(p, rec, true, "/attachment", "/attachment/prompt", false),
                    _ if teammates => return self.peer(p, rec, true, "/attachment", "/attachment/prompt", false),
                    // Any other origin than the user's (Claude Code's
                    // prompt to go on after a limit, …) is model context.
                    Some(kind) if kind != "human" => {
                        let text = String::from_utf8_lossy(&crate::content::render(rec.get("/attachment/prompt"), Render::Prompt)).into_owned();
                        self.forget_private(&text);
                        return Outcome::Hidden("model_context");
                    }
                    _ => {}
                }
                let blocks = self.user_blocks(p, rec, "/attachment/prompt");
                if blocks.is_empty() {
                    return Outcome::Hidden("empty_prompt");
                }
                let id = ItemId::from(format!("q:{uuid}"));
                // The user's message, not the hook, goes on from the answer.
                self.stop_blocked = None;
                p.upsert(
                    id.clone(),
                    rec.pos(),
                    ts,
                    ItemBody::UserMessage(UserMessage {
                        blocks,
                        delivery: Some(Delivery::Steer),
                        command_id: None,
                    }),
                );
                self.message_of.insert(uuid, id);
                Outcome::Mapped
            }
            "task_status" => {
                // Names its task as a notification does: measured, a
                // background agent by its agent id.
                let task = rec.str("/attachment/taskId").unwrap_or_default().to_owned();
                let state = rec.str("/attachment/status").map(task_state);
                let summary = p.body(rec, "/attachment/deltaSummary", Render::Text);
                let n = Notification { task: task.clone(), call: None, state: state.clone(), summary: None };
                let (_, launched) = self.end_task(p, &n, None, ts);
                p.upsert(
                    format!("n:{uuid}"),
                    rec.pos(),
                    ts,
                    ItemBody::TaskNotice(TaskNotice {
                        task_id: TaskId::from(task),
                        state: state.unwrap_or(TaskState::Indeterminate),
                        title: rec.str("/attachment/description").map(str::to_owned),
                        launched_by: launched,
                        duration_ms: None,
                        summary,
                    }),
                );
                Outcome::Mapped
            }
            "goal_status" => {
                let met = rec.get("/attachment/met").as_bool() == Some(true);
                let objective = rec.str("/attachment/condition").map(str::to_owned);
                let tokens = rec.u64("/attachment/tokens");
                let at = ts.map(str::to_owned);
                p.set_facts(|f| {
                    f.goal = Some(Goal {
                        status: if met { GoalStatus::Met } else { GoalStatus::Active },
                        objective,
                        tokens_used: tokens,
                        token_budget: None,
                        time_used_s: None,
                        set_at: at,
                    })
                });
                Outcome::Mapped
            }
            "file" => {
                let path = rec
                    .str("/attachment/displayPath")
                    .or_else(|| rec.str("/attachment/filename"))
                    .unwrap_or_default()
                    .to_owned();
                // A mention of the message the file belongs to (`message_of`).
                // A file under a compaction's summary, or under anything
                // that is not the user's message, is model context.
                match rec.str("/parentUuid").and_then(|p| self.message_of.get(p)).cloned() {
                    Some(id) => {
                        p.update(&id, |b| {
                            if let ItemBody::UserMessage(m) = b {
                                m.blocks.push(Block::Mention { path, target: None });
                            }
                        });
                        Outcome::Merged
                    }
                    None => Outcome::Hidden("model_context"),
                }
            }
            "hook_permission_decision" => {
                if let (Some(call), Some(d)) = (rec.str("/attachment/toolUseID"), rec.str("/attachment/decision")) {
                    let outcome = if d == "deny" { RequestOutcome::Denied } else { RequestOutcome::Allowed };
                    p.tool(&tool_item(call), |t| {
                        t.decision = Some(Decision {
                            outcome,
                            label: Some(format!("hook: {d}")),
                            text: None,
                        })
                    });
                }
                Outcome::Merged
            }
            k if k.starts_with("hook_") => {
                let outcome = match k {
                    "hook_success" => HookOutcome::Passed,
                    "hook_blocking_error" => HookOutcome::Blocked,
                    "hook_cancelled" => HookOutcome::Failed,
                    _ if k.contains("error") => HookOutcome::Failed,
                    other => HookOutcome::from(other.trim_start_matches("hook_")),
                };
                let output = p
                    .body(rec, "/attachment/stdout", Render::Text)
                    .or_else(|| p.body(rec, "/attachment/stderr", Render::Text))
                    .or_else(|| p.body(rec, "/attachment/content", Render::Text));
                let target = rec.str("/attachment/toolUseID").map(tool_item).filter(|t| p.has(t));
                p.upsert(
                    format!("h:{uuid}"),
                    rec.pos(),
                    ts,
                    ItemBody::Hook(HookRun {
                        outcome,
                        event: rec.str("/attachment/hookEvent").map(str::to_owned),
                        name: rec.str("/attachment/hookName").map(str::to_owned),
                        exit_code: rec.get("/attachment/exitCode").as_i64(),
                        duration_ms: rec.u64("/attachment/durationMs"),
                        output,
                        target,
                    }),
                );
                Outcome::Mapped
            }
            other => {
                let label = format!("attachment:{other}");
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        }
    }

    fn queue_op(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        let op = rec.str("/operation").unwrap_or("");
        let id = rec
            .str("/deliveryId")
            .or_else(|| rec.str("/commandUuid"))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("q{}", rec.offset));
        // As a prompt is shown (a collapsed paste unwrapped), so a held
        // message reads as typed and matches the user message it becomes.
        let text = String::from_utf8_lossy(&crate::content::render(rec.get("/content"), Render::Prompt)).into_owned();
        // Claude Code queues a background task's end for the model the way
        // it queues the user's messages: its own event, never a held
        // message. It ends the task at once (the queue may be its only
        // record: some are removed without a delivery record). Another
        // agent's message is queued the same way and is no message of the
        // user's either.
        let notice = is_notification(&text);
        let own = notice || from_agent(&text);
        match op {
            "enqueue" => {
                if text.is_empty() {
                    return Outcome::Hidden("queue_bookkeeping");
                }
                // Claude Code queues a message the user types only while it
                // works (its turn runs, or its Stop hooks after the
                // answer): an `enqueue` at idle is its own (its prompt to go
                // on after a usage limit, its line that it stopped a
                // background agent), as is one next to an `agents_killed`
                // record.
                let idle = !self.busy(p);
                let killed = if own { None } else { self.killed.take() };
                if own || idle || killed.is_some() {
                    self.private.push(text.trim().to_owned());
                    if self.private.len() > PRIVATE_MAX {
                        self.private.remove(0);
                    }
                    if let Some((uuid, ts)) = killed {
                        self.agent_stopped(p, &text, &uuid, rec.pos(), ts.as_deref());
                        return Outcome::Mapped;
                    }
                    if !own {
                        self.last_enqueue = Some(text.trim().to_owned());
                    }
                    if notice && self.apply_notifications(p, &text, rec.str("/timestamp")) {
                        return Outcome::Mapped;
                    }
                    return Outcome::Hidden("queue_bookkeeping");
                }
                self.last_enqueue = Some(text.trim().to_owned());
                let body = p.body_text(rec, "/content", Render::Prompt, &text, None);
                p.set_facts(|f| {
                    f.queue.push(QueueEntry {
                        id,
                        text: body,
                        delivery: Some(Delivery::Queued),
                        command_id: None,
                        text_cut: false,
                    })
                });
            }
            // A dequeue names nothing: while an entry of Claude Code's own
            // is held too, the turn it starts says which entry it took.
            "dequeue" if !self.private.is_empty() => {
                self.dequeued += 1;
                return Outcome::Hidden("queue_bookkeeping");
            }
            "remove" if own => {
                self.forget_private(&text);
                return Outcome::Hidden("queue_bookkeeping");
            }
            "dequeue" | "remove" => {
                let mut took = None;
                let mut found = false;
                p.set_facts(|f| {
                    // By id, by its text (a `remove` carries it from 2.1.205).
                    let at = f
                        .queue
                        .iter()
                        .position(|q| q.id == id)
                        .or_else(|| (!text.is_empty()).then(|| f.queue.iter().position(|q| q.text.text.as_deref().is_some_and(|t| same_text(t, &text)))).flatten());
                    if let Some(i) = at {
                        f.queue.remove(i);
                        found = true;
                    }
                });
                // A private entry's text, else (nothing named) the first.
                if !found && !self.forget_private(&text) && text.is_empty() {
                    p.set_facts(|f| {
                        if !f.queue.is_empty() {
                            took = Some(f.queue.remove(0));
                        }
                    });
                }
                if op == "dequeue" {
                    self.took = took;
                }
            }
            // Claude Code's whole queue goes (Up takes it back into the
            // box): its own entries too.
            "popAll" | "clear" => {
                self.dequeued = 0;
                self.took = None;
                self.private.clear();
                p.set_facts(|f| f.queue.clear())
            }
            _ => return Outcome::Hidden("queue_bookkeeping"),
        }
        Outcome::Mapped
    }

    /// Claude Code's line that it stopped a background agent (`text`, from
    /// the `enqueue` next to the `agents_killed` record `uuid`): the
    /// stopped agent's task ends, with a task notice, when exactly one
    /// running background agent has the description the line quotes; else
    /// the line is a notice. The `enqueue` is never a held message.
    fn agent_stopped(&mut self, p: &mut Projection, text: &str, uuid: &str, pos: u64, ts: Option<&str>) {
        let line = text.trim();
        let running: Vec<(String, Task)> = p
            .facts()
            .tasks
            .iter()
            .filter(|(_, t)| t.kind == TaskKind::BackgroundAgent && !t.state.is_final() && t.title.as_deref().is_some_and(|d| !d.is_empty() && line.contains(&format!("\"{d}\""))))
            .map(|(k, t)| (k.clone(), t.clone()))
            .collect();
        if let [(key, task)] = running.as_slice() {
            p.set_facts(|f| {
                if let Some(t) = f.tasks.get_mut(key) {
                    t.state = TaskState::Stopped;
                    t.ended_at = ts.map(str::to_owned);
                }
            });
            p.upsert(
                format!("n:{uuid}"),
                pos,
                ts,
                ItemBody::TaskNotice(TaskNotice {
                    task_id: task.id.clone(),
                    state: TaskState::Stopped,
                    title: task.title.clone(),
                    launched_by: task.launched_by.clone(),
                    duration_ms: None,
                    summary: None,
                }),
            );
            return;
        }
        p.upsert(
            format!("i:{uuid}"),
            pos,
            ts,
            ItemBody::Notice(Notice { text: line.to_owned(), level: Some(NoticeLevel::Info), source_label: None, attempt: None, max_attempts: None, resets_at: None, ephemeral: None }),
        );
    }

    fn scan_subagents(&mut self) {
        let dir = self.dir.join("subagents");
        let Ok(meta) = std::fs::metadata(&dir) else { return };
        let mtime = meta.modified().ok();
        if mtime.is_some() && mtime == self.subagents_mtime {
            return;
        }
        self.subagents_mtime = mtime;
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for e in rd.flatten().take(4096) {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(agent) = name.strip_prefix("agent-").and_then(|n| n.strip_suffix(".meta.json")) else { continue };
            if self.children.contains_key(agent) {
                continue;
            }
            // A small descriptor; read bounded.
            let Ok(bytes) = std::fs::read(e.path()) else { continue };
            if bytes.len() > 64 * 1024 {
                continue;
            }
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let call = v.get("toolUseId").and_then(Value::as_str);
            self.children.insert(
                agent.to_owned(),
                Child {
                    key: agent.to_owned(),
                    path: dir.join(format!("agent-{agent}.jsonl")),
                    launched_by: call.map(tool_item),
                    task_id: call.map(TaskId::from),
                    interim_at: None,
                    ended_at: None,
                },
            );
        }
    }
}

/// The images of a tool result's content (`{type: "image", source:
/// {type: "base64", media_type, data}}` blocks), in order, each by
/// reference, with the size its header states. A `Read` of an image states
/// its size in `toolUseResult.file.dimensions`, which is taken instead: the
/// display size (the bytes the result holds), else the original.
fn result_images(p: &mut Projection, rec: &Rec, out_ptr: &str, tur: &Value) -> Vec<MediaBlock> {
    let mut out = Vec::new();
    for (j, b) in rec.get(out_ptr).as_array().into_iter().flatten().enumerate() {
        if b.get("type").and_then(Value::as_str) == Some("image") {
            let mime = b.pointer("/source/media_type").and_then(Value::as_str);
            out.push(p.image(rec, &format!("{out_ptr}/{j}/source/data"), mime));
        }
    }
    if let (Some("image"), Some(img), Some(d)) = (tur.get("type").and_then(Value::as_str), out.first_mut(), tur.pointer("/file/dimensions")) {
        let px = |a: &str, b: &str| d.get(a).or_else(|| d.get(b)).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
        if let (Some(w), Some(h)) = (px("displayWidth", "originalWidth"), px("displayHeight", "originalHeight")) {
            (img.width, img.height) = (Some(w), Some(h));
        }
    }
    out
}

/// Typed display data and states from the structured result.
fn enrich(t: &mut ToolCall, tur: &Value, name: Option<&str>, child: &mut Option<(String, Option<TaskState>, bool)>) {
    let s = |k: &str| tur.get(k).and_then(Value::as_str);
    let n = |k: &str| tur.get(k).and_then(Value::as_u64);
    match (name, &mut t.display) {
        (Some("Bash" | "PowerShell"), Some(ToolDisplay::Shell { task_id, .. })) => {
            if let Some(bg) = s("backgroundTaskId") {
                *task_id = Some(TaskId::from(bg));
            }
        }
        (Some("Read"), Some(ToolDisplay::Read { start_line, end_line, total_lines, media, .. })) => {
            let file = tur.get("file");
            let f = |k: &str| file.and_then(|f| f.get(k)).and_then(Value::as_u64).map(|v| v as u32);
            if let (Some(a), Some(c)) = (f("startLine"), f("numLines")) {
                *start_line = Some(a);
                *end_line = Some(a + c.saturating_sub(1));
            }
            *total_lines = f("totalLines");
            *media = s("type").map(|t| match t {
                "text" => ReadMedia::Text,
                "image" => ReadMedia::Image,
                "pdf" | "parts" => ReadMedia::Pdf,
                "notebook" => ReadMedia::Notebook,
                other => ReadMedia::from(other),
            });
        }
        (Some("Edit" | "MultiEdit" | "Write"), _) => {
            if let Some(hunks) = tur.get("structuredPatch").and_then(Value::as_array) {
                let path = s("filePath").unwrap_or_default().to_owned();
                let op = if s("type") == Some("create") { FileOp::Add } else { FileOp::Modify };
                let (diff, a, r) = tools::diff_from_hunks(&path, hunks);
                let (diff, a, r) = if hunks.is_empty() && op == FileOp::Add {
                    let content = s("content").unwrap_or_default();
                    tools::replace_diff(&path, "", content)
                } else {
                    (diff, a, r)
                };
                t.display = Some(ToolDisplay::Diff {
                    files: vec![FileChange {
                        path,
                        op,
                        move_to: None,
                        added: Some(a),
                        removed: Some(r),
                        diff: Some(crate::content::bounded(&diff)),
                    }],
                });
            }
        }
        (Some("Grep" | "Glob"), Some(ToolDisplay::Search { matches, files, truncated, .. })) => {
            *files = n("numFiles");
            *matches = n("numMatches").or_else(|| n("numLines"));
            *truncated = tur.get("truncated").and_then(Value::as_bool);
        }
        (Some("WebFetch"), Some(ToolDisplay::Web { status_code, bytes, .. })) => {
            *status_code = n("code").map(|c| c as u16);
            *bytes = n("bytes");
        }
        (Some("WebSearch"), Some(ToolDisplay::Web { results, .. })) => {
            for r in tur.get("results").and_then(Value::as_array).into_iter().flatten() {
                for c in r.get("content").and_then(Value::as_array).into_iter().flatten() {
                    if results.len() >= 20 {
                        break;
                    }
                    if let Some(url) = c.get("url").and_then(Value::as_str) {
                        results.push(WebResult {
                            url: url.to_owned(),
                            title: c.get("title").and_then(Value::as_str).map(str::to_owned),
                        });
                    }
                }
            }
        }
        (Some("AskUserQuestion"), Some(ToolDisplay::Question { questions, answers })) => {
            if let Some(map) = tur.get("answers").and_then(Value::as_object) {
                for (q, a) in map {
                    let qid = questions.iter().find(|x| &x.text == q).map(|x| x.id.clone());
                    let list = match a {
                        Value::String(s) => vec![s.clone()],
                        Value::Array(v) => v.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
                        other => vec![other.to_string()],
                    };
                    answers.push(RecordedAnswer {
                        question_id: qid,
                        question: Some(q.clone()),
                        answers: list,
                        secret: None,
                    });
                }
            }
        }
        (Some("ExitPlanMode"), Some(ToolDisplay::Plan { path, edited_by_user, .. })) => {
            *path = s("filePath").map(str::to_owned);
            *edited_by_user = tur.get("planWasEdited").and_then(Value::as_bool);
        }
        (Some("Agent" | "Task"), _) => {
            if let Some(agent) = s("agentId") {
                // A launch word (the work goes on in the background,
                // remotely, or as a team member) leaves the task as its call
                // made it: running. So does a word the reader does not know,
                // unless the result carries the run's totals
                // (`totalDurationMs`, written when the sub-agent's run
                // returned): the run is over and the word does not say how,
                // so the task has `ended` (03.03 §7.1; inferred, 03.04 R94).
                let state = match s("status") {
                    Some("completed") => Some(TaskState::Completed),
                    Some("async_launched" | "remote_launched" | "teammate_spawned") => None,
                    Some(other) => Some(task_state(other)).filter(known).or_else(|| n("totalDurationMs").map(|_| TaskState::Ended)),
                    None => Some(TaskState::Completed),
                };
                let background = matches!(s("status"), Some("async_launched" | "remote_launched"));
                *child = Some((agent.to_owned(), state, background));
            }
            if let Some(ms) = n("totalDurationMs") {
                t.duration_ms = Some(ms);
            }
        }
        _ => {}
    }
}

impl Format for Claude {
    fn label(&self, v: &Value) -> String {
        let t = v.get("type").and_then(Value::as_str).unwrap_or("<untyped>");
        match t {
            "system" => format!("system:{}", v.get("subtype").and_then(Value::as_str).unwrap_or("")),
            "attachment" => format!(
                "attachment:{}",
                v.pointer("/attachment/type").and_then(Value::as_str).unwrap_or("")
            ),
            other => other.to_owned(),
        }
    }

    fn record(&mut self, p: &mut Projection, rec: &Rec) -> Outcome {
        self.envelope(p, rec);
        let t = rec.str("/type").unwrap_or("");
        if BOOKKEEPING_TYPES.contains(&t) {
            return Outcome::Hidden("bookkeeping");
        }
        // An `enqueue` and an `agents_killed` pair only next to each other.
        let pairs = match t {
            "queue-operation" => rec.str("/operation") == Some("enqueue"),
            "system" => rec.str("/subtype") == Some("agents_killed"),
            _ => false,
        };
        if !pairs {
            self.last_enqueue = None;
            self.killed = None;
        }
        match t {
            "user" => self.user(p, rec),
            "assistant" => self.assistant(p, rec),
            "system" => self.system(p, rec),
            "attachment" => self.attachment(p, rec),
            "queue-operation" => self.queue_op(p, rec),
            "cost-state" => {
                // Claude Code writes its cost state as its process leaves the
                // session (2.1.332, observed at each quit and nowhere else): a
                // turn still running ended with that process, and nothing is
                // busy any more. When is not known (the record has no time).
                if p.current_turn().is_some_and(|t| t.state == TurnState::Running) {
                    self.interrupt(p, None);
                }
                self.stop_phase = None;
                let mut u = Usage::default();
                let mut any = false;
                for (_, m) in rec.get("/modelUsage").as_object().into_iter().flatten() {
                    let g = |k: &str| m.get(k).and_then(Value::as_u64);
                    let add = |slot: &mut Option<u64>, v: Option<u64>| {
                        if let Some(v) = v {
                            *slot = Some(slot.unwrap_or(0) + v);
                        }
                    };
                    add(&mut u.input_tokens, g("inputTokens"));
                    add(&mut u.output_tokens, g("outputTokens"));
                    add(&mut u.cache_read_tokens, g("cacheReadInputTokens"));
                    add(&mut u.cache_write_tokens, g("cacheCreationInputTokens"));
                    add(&mut u.reasoning_tokens, g("thinkingTokens"));
                    any = true;
                }
                if let Some(c) = rec.get("/totalCostUSD").as_f64() {
                    u.cost = Some(Cost { amount: c, currency: "USD".into() });
                    any = true;
                }
                if any {
                    p.set_info(|i| i.usage = Some(u));
                }
                Outcome::Mapped
            }
            "custom-title" | "ai-title" | "summary" | "agent-name" => {
                if let Some((by_user, title)) = title_record(t, rec.value) {
                    if by_user || !self.has_custom_title {
                        self.has_custom_title |= by_user;
                        p.set_info(|i| i.title = title);
                    }
                }
                Outcome::Mapped
            }
            "permission-mode" => {
                let Some(m) = rec.str("/permissionMode") else {
                    return Outcome::Hidden("bookkeeping");
                };
                let ts = rec.str("/timestamp");
                let prev = Self::setting(p, SettingCategory::Mode, m, ts);
                if prev.is_some() && prev.as_deref() != Some(m) {
                    p.upsert(
                        format!("cfg{}", rec.offset),
                        rec.pos(),
                        ts,
                        ItemBody::ConfigChange(ConfigChange {
                            category: SettingCategory::Mode,
                            value: m.to_owned(),
                            previous: prev,
                            by: None,
                            reason: None,
                        }),
                    );
                }
                self.mode = Some(m.to_owned());
                Outcome::Mapped
            }
            "pr-link" => {
                let Some(url) = rec.str("/prUrl").map(str::to_owned) else {
                    return Outcome::Hidden("bookkeeping");
                };
                let label = rec.u64("/prNumber").map(|n| format!("#{n}"));
                p.set_info(|i| {
                    if !i.links.iter().any(|l| l.url == url) {
                        i.links.push(SessionLink { kind: "pull_request".into(), url, label });
                    }
                });
                Outcome::Mapped
            }
            "fork-context-ref" => {
                p.upsert(
                    format!("b{}", rec.offset),
                    rec.pos(),
                    None,
                    ItemBody::Boundary(Boundary {
                        reason: BoundaryReason::Forked,
                        detail: rec.u64("/contextLength").map(|n| format!("{n} messages of context")),
                        turns_hidden: None,
                    }),
                );
                Outcome::Mapped
            }
            other => {
                let label = if other.is_empty() { "<untyped>".to_owned() } else { other.to_owned() };
                p.unsupported(rec, label.clone(), false);
                Outcome::Unsupported(label)
            }
        }
    }

    fn settle(&mut self, p: &mut Projection) {
        self.scan_subagents();
        p.sync_schedules();
        Self::sync_limit(p);
    }

    fn children(&self) -> Vec<Child> {
        self.children.values().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    //! Records in the shapes Claude Code wrote for a prompt sent from Yahui
    //! with a long text and an image; the text is invented.

    use serde_json::{json, Value};
    use yahui_protocol::agent::*;

    /// A 1×1 PNG.
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    const TYPED: &str = "The build fails on the second step.\n\nIt started after the update and only on this machine.\n\nPlease look at the screenshot.";
    const PATH: &str = "/Users/example/.yahui/attachments/att_1/shot.png";

    fn wrapped(inner: &str) -> String {
        format!("\n\n<pasted_content id=\"5c1d\">\n{inner}\n</pasted_content id=\"5c1d\">\n")
    }

    fn rec(uuid: &str, ts: &str, extra: Value) -> Value {
        let mut v = json!({"uuid": uuid, "parentUuid": null, "isSidechain": false, "sessionId": "s1",
            "timestamp": ts, "cwd": "/w", "version": "2.1.0", "userType": "external"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    /// The prompt: `[Image #N]`, then the collapsed paste (Yahui's text, the
    /// image path taken out), then the image; and its meta companion naming
    /// the image's path.
    fn prompt_with_image(uuid: &str, inner: &str) -> [Value; 2] {
        [
            rec(uuid, "2026-01-01T00:00:01.000Z", json!({"type": "user", "origin": {"kind": "human"}, "promptSource": "typed", "imagePasteIds": [10],
                "message": {"role": "user", "content": [
                    {"type": "text", "text": format!("[Image #10]{}", wrapped(inner))},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG}}]}})),
            rec(&format!("{uuid}-m"), "2026-01-01T00:00:01.000Z", json!({"type": "user", "isMeta": true,
                "message": {"role": "user", "content": [{"type": "text", "text": format!("[Image: source: {PATH}]")}]}})),
        ]
    }

    fn read(lines: &[Value]) -> (crate::Follower, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, lines.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
        (crate::read_all(&path, super::factory).unwrap(), dir)
    }

    /// The client's state of what the reader made, the agent idle.
    fn state(f: &crate::Follower) -> ConversationState {
        let p = f.projection();
        let s = json!({
            "conversation": {"id": "conv-c", "machine_id": "m", "agent": {"kind": "claude"}, "generation": "g1", "terminal_id": "term-1", "binding": "b"},
            "revision": "1",
            "info": {},
            "live": {"activity": {"state": "idle", "observed_at": "2026-01-01T00:00:00Z", "freshness": "live"}, "queue": p.facts().queue},
            "capabilities": {"available": ["prompt.submit"]},
            "turns": p.turns_in_order(),
            "items": p.items_in_order(),
            "page": {"has_more": false, "index_state": "ready"},
        });
        ConversationState::from_snapshot(serde_json::from_value(s).unwrap()).unwrap()
    }

    /// An outbox with the prompt `text` sent (with `attachments`) on an empty
    /// conversation and delivered.
    fn sent(text: &str, attachments: &[&str]) -> Outbox {
        let (empty, _dir) = read(&[]);
        let mut ob = Outbox::default();
        let attachments = attachments.iter().map(|a| AttachmentId::from((*a).to_owned())).collect();
        ob.track(yahui_protocol::CommandId::new("c1"), AgentIntent::Prompt(PromptSubmit { text: text.into(), attachments, delivery: None, force: false }), &state(&empty));
        let delivered: yahui_protocol::command::Command = serde_json::from_value(json!({
            "id": "c1", "kind": "prompt.submit", "state": "submitted",
            "created_at": "2026-01-01T00:00:00Z", "dispatch_deadline": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            "target": {"terminal_id": "term-1"}, "result": {}, "error": null
        }))
        .unwrap();
        ob.on_command(&delivered);
        ob
    }

    fn texts(f: &crate::Follower) -> Vec<String> {
        f.projection()
            .items_in_order()
            .iter()
            .filter_map(|it| match &it.body {
                ItemBody::UserMessage(m) => Some(m.blocks.iter().filter_map(|b| match b {
                    Block::Text { body } => body.text.clone(),
                    _ => None,
                }).collect::<Vec<_>>().join("\n")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_long_prompt_with_an_image_reads_as_typed_and_settles_its_outbox_entry() {
        // As observed: one line break before the lead-in, where Yahui typed a
        // blank line; the user's own text as sent. Then the same with the
        // user's blank lines made single too (assumed: the same rule).
        for inner in [format!("{TYPED}\nAttached files:"), format!("{}\nAttached files:", TYPED.replace("\n\n", "\n"))] {
            let (f, _dir) = read(&prompt_with_image("u1", &inner));
            assert_eq!(texts(&f), vec![format!("[Image #10]{inner}")], "no paste tags; the meta companion hidden");
            let item = f.projection().item("u:u1").unwrap();
            assert!(matches!(&item.body, ItemBody::UserMessage(m) if matches!(m.blocks[1], Block::Image(_))));
            let mut ob = sent(TYPED, &["att_1"]);
            ob.settle(&state(&f));
            assert!(ob.get("c1").is_none(), "settled by the user message: {inner:?}");
            assert_eq!(ob.shown("c1").map(|i| i.as_str()), Some("u:u1"));
        }
    }

    #[test]
    fn a_held_message_with_a_collapsed_paste_reads_as_typed() {
        let held = |op: &str| rec(&format!("q-{op}"), "2026-01-01T00:00:01.000Z", json!({"type": "queue-operation", "operation": op, "content": wrapped(TYPED)}));
        // Queued while a turn runs, as Claude Code queues what the user types.
        let working = rec("u0", "2026-01-01T00:00:00.000Z", json!({"type": "user", "message": {"role": "user", "content": "survey the parser"}}));
        let (f, _dir) = read(&[working.clone(), held("enqueue")]);
        let queue = &f.projection().facts().queue;
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].text.text.as_deref(), Some(TYPED));
        let mut ob = sent(TYPED, &[]);
        ob.settle(&state(&f));
        assert_eq!(ob.get("c1").unwrap().queue, Some(Delivery::Queued), "the pending entry reads Queued");
        // Taken back out by its text.
        let (f, _dir) = read(&[working, held("enqueue"), held("remove")]);
        assert!(f.projection().facts().queue.is_empty());
    }
}

#[cfg(test)]
mod sub_agent_report_tests {
    //! A background sub-agent's reports in the parent's records, and the
    //! main session's background shells as tasks (03.03 §7.1). The shapes
    //! follow Claude Code 2.1.332 as observed on a synthetic test session
    //! (structure only): the parent's notifications carry the agent's id and
    //! `<status>completed</status>`; an interim one says in its `<summary>`
    //! that the agent "is waiting on its own background work" and in its
    //! `<note>` that it "stopped with background work of its own still
    //! running"; the agent's `<usage>` so far follows its `<result>`. Every
    //! record here is CONSTRUCTED, with invented ids, numbers and text.

    use serde_json::{json, Value};
    use yahui_protocol::agent::*;

    fn rec(uuid: &str, ts: &str, extra: Value) -> Value {
        let mut v = json!({"uuid": uuid, "parentUuid": null, "isSidechain": false, "sessionId": "s1",
            "timestamp": ts, "cwd": "/w", "version": "2.1.0", "userType": "external"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    fn read(lines: &[Value]) -> (crate::Follower, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, lines.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
        (crate::read_all(&path, super::factory).unwrap(), dir)
    }

    fn ms(ts: &str) -> i64 {
        crate::agents::unix_ms_from_rfc3339(ts).unwrap()
    }

    fn launch() -> Vec<Value> {
        vec![
            rec("u1", "2026-01-01T00:00:00.000Z", json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": "run the slow check in a sub-agent"}})),
            rec("a1", "2026-01-01T00:00:01.000Z", json!({"type": "assistant", "message": {"id": "m1", "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": "toolu_agent", "name": "Agent", "input": {"description": "Run the slow check", "prompt": "run it", "subagent_type": "general-purpose", "run_in_background": true}}]}})),
            rec("r1", "2026-01-01T00:00:01.020Z", json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_agent", "content": "Async agent launched"}]},
                "toolUseResult": {"isAsync": true, "status": "async_launched", "agentId": "ag-1", "description": "Run the slow check", "resolvedModel": "x", "outputFile": "/tmp/example/ag-1.output"}})),
        ]
    }

    const INTERIM_NOTE: &str = "This agent stopped with background work of its own still running. It may resume on its own when that work completes or reports, and the same task-id notifies again if it does; the result below may be interim.";

    /// A notification about the agent; `tokens`: its usage so far.
    fn note(uuid: &str, ts: &str, call: Option<&str>, summary: &str, note: &str, tokens: u64) -> Value {
        let call = call.map(|c| format!("<tool-use-id>{c}</tool-use-id>\n")).unwrap_or_default();
        let text = format!("<task-notification>\n<task-id>ag-1</task-id>\n{call}<output-file>/tmp/example/ag-1.output</output-file>\n<status>completed</status>\n<summary>Agent \"Run the slow check\" {summary}</summary>\n<note>{note}</note>\n<result>Invented result.</result>\n<usage>total_tokens: {tokens}</usage>\n</task-notification>");
        rec(uuid, ts, json!({"type": "user", "origin": {"kind": "task-notification", "producer": "session-task"}, "message": {"role": "user", "content": text}}))
    }

    fn interim(uuid: &str, ts: &str, tokens: u64) -> Value {
        note(uuid, ts, Some("toolu_agent"), "is waiting on its own background work", INTERIM_NOTE, tokens)
    }

    fn last(uuid: &str, ts: &str) -> Value {
        note(uuid, ts, None, "finished", "A task-notification fires each time this agent stops with no live background children of its own.", 900)
    }

    fn agent(f: &crate::Follower) -> Task {
        f.projection().facts().tasks.get("toolu_agent").cloned().expect("the agent's task")
    }

    /// When the agent's latest interim report came, as its child says.
    fn interim_at(f: &crate::Follower) -> Option<i64> {
        f.children().into_iter().find(|c| c.key == "ag-1").expect("the agent's child").interim_at
    }

    fn notices(f: &crate::Follower) -> Vec<TaskState> {
        f.projection()
            .items_in_order()
            .iter()
            .filter_map(|it| match &it.body {
                ItemBody::TaskNotice(n) => Some(n.state.clone()),
                _ => None,
            })
            .collect()
    }

    /// Running from its launch until its first report; the interim report
    /// makes it `waiting_background` (not ended; its child keeps the
    /// report's time), the final one `completed`.
    #[test]
    fn an_interim_report_waits_on_background_work_and_the_final_one_completes() {
        let mut lines = launch();
        let (f, _d) = read(&lines);
        assert_eq!(agent(&f).state, TaskState::Running);
        assert_eq!(interim_at(&f), None);

        lines.push(interim("n1", "2026-01-01T00:00:05.000Z", 100));
        let (f, _d) = read(&lines);
        let t = agent(&f);
        assert_eq!(t.state, TaskState::WaitingBackground);
        assert_eq!((t.ended_at, t.duration_ms), (None, None));
        assert_eq!(interim_at(&f), Some(ms("2026-01-01T00:00:05.000Z")));
        assert_eq!(notices(&f), [TaskState::WaitingBackground]);

        lines.push(last("n2", "2026-01-01T00:01:05.000Z"));
        let (f, _d) = read(&lines);
        let t = agent(&f);
        assert_eq!(t.state, TaskState::Completed);
        assert_eq!(t.ended_at.as_deref(), Some("2026-01-01T00:01:05.000Z"));
        assert_eq!(notices(&f), [TaskState::WaitingBackground, TaskState::Completed]);

        // A copy of the interim report after the final one (a queued copy
        // delivered late) does not take the end back.
        lines.push(interim("n3", "2026-01-01T00:01:06.000Z", 100));
        let (f, _d) = read(&lines);
        assert_eq!(agent(&f).state, TaskState::Completed);
    }

    /// Every new interim report counts, also while the task already waits
    /// (the agent ran again by itself in between, which only its own record
    /// shows): its time is the one the child's records are compared with
    /// next. A copy of the same report (the same block delivered again)
    /// does not move it. Before: a report while the task waited changed
    /// nothing, so an agent that had run again never waited again.
    #[test]
    fn every_interim_report_moves_the_time_its_childs_records_are_compared_with() {
        let mut lines = launch();
        lines.push(interim("n1", "2026-01-01T00:00:05.000Z", 100));
        lines.push(interim("n1b", "2026-01-01T00:00:06.000Z", 100));
        let (f, _d) = read(&lines);
        assert_eq!(agent(&f).state, TaskState::WaitingBackground);
        assert_eq!(interim_at(&f), Some(ms("2026-01-01T00:00:05.000Z")), "a copy keeps the first time");

        for (i, minute) in (2..24).enumerate() {
            let ts = format!("2026-01-01T00:{minute:02}:00.000Z");
            lines.push(interim(&format!("n{}", i + 2), &ts, 200 + i as u64));
            let (f, _d) = read(&lines);
            assert_eq!(agent(&f).state, TaskState::WaitingBackground, "report {}", i + 2);
            assert_eq!(interim_at(&f), Some(ms(&ts)), "report {}", i + 2);
        }
    }

    /// A background shell of the main session is a task from its launch's
    /// result until its own end; the launch call names it.
    #[test]
    fn a_background_shell_is_a_task_until_its_end() {
        let lines = [
            rec("u1", "2026-01-01T00:00:00.000Z", json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": "run it in the background"}})),
            rec("a1", "2026-01-01T00:00:01.000Z", json!({"type": "assistant", "message": {"id": "m1", "model": "x", "role": "assistant", "stop_reason": "tool_use",
                "content": [{"type": "tool_use", "id": "toolu_shell", "name": "Bash", "input": {"command": "sleep 60", "description": "Slow check", "run_in_background": true}}]}})),
            rec("r1", "2026-01-01T00:00:01.050Z", json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_shell", "is_error": false, "content": "Command running in background with ID: bsh-1."}]},
                "toolUseResult": {"stdout": "", "stderr": "", "interrupted": false, "isImage": false, "noOutputExpected": false, "backgroundTaskId": "bsh-1"}})),
        ];
        let (f, _d) = read(&lines);
        let tasks = &f.projection().facts().tasks;
        assert_eq!(tasks.len(), 1, "{tasks:?}");
        let t = &tasks["toolu_shell"];
        assert_eq!((t.id.as_str(), t.kind.clone(), t.state.clone()), ("bsh-1", TaskKind::BackgroundShell, TaskState::Running));
        assert_eq!((t.launched_by.as_ref().map(|l| l.as_str()), t.parent_task_id.as_ref()), (Some("t:toolu_shell"), None));
        assert_eq!(t.started_at.as_deref(), Some("2026-01-01T00:00:01.050Z"));
        let call = f.projection().item("t:toolu_shell").expect("the launch call");
        assert!(matches!(&call.body, ItemBody::ToolCall(c) if matches!(&c.display, Some(ToolDisplay::Shell { task_id: Some(id), .. }) if id.as_str() == "bsh-1")));

        let mut lines = lines.to_vec();
        lines.push(rec("n1", "2026-01-01T00:01:01.000Z", json!({"type": "user", "origin": {"kind": "task-notification", "producer": "session-task"},
            "message": {"role": "user", "content": "<task-notification>\n<task-id>bsh-1</task-id>\n<tool-use-id>toolu_shell</tool-use-id>\n<output-file>/tmp/example/bsh-1.output</output-file>\n<status>completed</status>\n<summary>Background command \"Slow check\" completed (exit code 0)</summary>\n</task-notification>"}})));
        let (f, _d) = read(&lines);
        let t = &f.projection().facts().tasks["toolu_shell"];
        assert_eq!((t.state.clone(), t.ended_at.as_deref()), (TaskState::Completed, Some("2026-01-01T00:01:01.000Z")));
        assert_eq!(notices(&f), [TaskState::Completed]);
    }
}
