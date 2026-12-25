//! `yahui agent`: dump or follow the conversation of a terminal's agent (or
//! of a conversation id) as text or JSON lines; `yahui agent send|stop`
//! type into it (control devices), `check|resolve` look after what was
//! sent.

use crate::{at_ms, print};
use serde_json::json;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use yahui_client::{AgentWatch, AgentWatchEvent, Client};
use yahui_protocol::agent::{AnswerItem, Block, Body, ChatBinding, ConversationState, Item, ItemBody, Receipt, Request, SettingCategory, ToolDisplay, AGENT_SCREEN, PROMPT_SUBMIT, REQUEST_ANSWER, SETTING_SET};
use yahui_protocol::methods::COMMAND_RESOLVE;
use yahui_protocol::{CommandId, ConversationId, MachineId};

pub struct Opts {
    pub target: String,
    pub follow: bool,
    pub json: bool,
    pub all: bool,
    pub limit: Option<u32>,
}

fn body(b: &Body) -> String {
    match (&b.text, &b.preview, &b.content) {
        (Some(t), _, _) => t.clone(),
        (None, Some(p), Some(c)) => format!("{p}… [{} bytes by reference]", c.size),
        (None, None, Some(c)) => format!("[{} bytes by reference]", c.size),
        _ => String::new(),
    }
}

fn one_line(s: &str, max: usize) -> String {
    let l = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if l.len() > max {
        let mut cut = max;
        while !l.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}…", &l[..cut])
    } else {
        l.to_owned()
    }
}

fn blocks(bs: &[Block]) -> String {
    bs.iter()
        .map(|b| match b {
            Block::Text { body: t } => one_line(&body(t), 160),
            Block::Image(_) => "[image]".into(),
            Block::File(f) => format!("[file {}]", f.name),
            Block::Mention { path, .. } => format!("@{path}"),
            Block::Paste { .. } => "[paste]".into(),
            Block::Command { name, .. } => name.clone(),
            Block::Link { uri, .. } => uri.clone(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One line per item, brand-free.
pub fn text_line(it: &Item) -> String {
    let what = match &it.body {
        ItemBody::UserMessage(m) => format!("user: {}", blocks(&m.blocks)),
        ItemBody::AssistantMessage(m) => format!("assistant: {}", blocks(&m.blocks)),
        ItemBody::Reasoning(r) => format!(
            "reasoning ({:?}){}",
            r.visibility,
            r.body.as_ref().map(|b| format!(": {}", one_line(&body(b), 100))).unwrap_or_default()
        ),
        ItemBody::ToolCall(t) => {
            let disp = match &t.display {
                Some(ToolDisplay::Shell { command, exit_code, .. }) => {
                    format!("$ {}{}", one_line(command, 100), exit_code.map(|c| format!(" → {c}")).unwrap_or_default())
                }
                Some(ToolDisplay::Diff { files }) => files
                    .iter()
                    .map(|f| format!("{} {} +{} -{}", f.op, f.path, f.added.unwrap_or(0), f.removed.unwrap_or(0)))
                    .collect::<Vec<_>>()
                    .join(", "),
                Some(ToolDisplay::Read { path, .. }) => format!("read {path}"),
                Some(ToolDisplay::Search { mode, pattern, .. }) => format!("search {mode} {}", pattern.clone().unwrap_or_default()),
                Some(ToolDisplay::Web { op, url, query, .. }) => format!("web {op} {}", url.clone().or(query.clone()).unwrap_or_default()),
                Some(ToolDisplay::Todo { entries, .. }) => format!("todo ({} entries)", entries.len()),
                Some(ToolDisplay::Task { agent_type, description, .. }) => {
                    format!("task {} {}", agent_type.clone().unwrap_or_default(), description.clone().unwrap_or_default())
                }
                Some(ToolDisplay::Question { questions, answers }) => format!("question ({} asked, {} answered)", questions.len(), answers.len()),
                Some(ToolDisplay::Plan { .. }) => "plan".into(),
                Some(ToolDisplay::Mcp { server, tool, .. }) => format!("mcp {server}/{tool}"),
                Some(ToolDisplay::Skill { name, args }) => format!("skill {name} {}", args.clone().unwrap_or_default()),
                None => t.summary.clone().map(|s| one_line(&s, 100)).unwrap_or_default(),
            };
            format!("tool {} [{}] {}: {}", t.name, t.kind, t.state, disp)
        }
        ItemBody::Compaction(c) => format!(
            "compaction {} {:?}→{:?}",
            c.trigger.clone().unwrap_or_default(),
            c.tokens_before,
            c.tokens_after
        ),
        ItemBody::Command(c) => format!("command {} {}", c.name, c.args.clone().unwrap_or_default()),
        ItemBody::Hook(h) => format!("hook {} {}", h.event.clone().unwrap_or_default(), h.outcome),
        ItemBody::ConfigChange(c) => format!("config {} = {}", c.category, c.value),
        ItemBody::Notice(n) => format!("notice: {}", one_line(&n.text, 160)),
        ItemBody::Recap(r) => format!("recap: {}", one_line(&body(&r.body), 160)),
        ItemBody::SideQuestion(q) => format!(
            "side question {}: {} → {}",
            q.state,
            q.question.as_ref().map(|b| one_line(&body(b), 80)).unwrap_or_default(),
            q.answer.as_ref().map(|b| one_line(&body(b), 120)).unwrap_or_default()
        ),
        ItemBody::PeerMessage(p) => format!("peer {}: {}", p.from.clone().unwrap_or_default(), p.body.as_ref().map(|b| one_line(&body(b), 120)).unwrap_or_default()),
        ItemBody::TaskNotice(t) => format!("task {} {}", t.task_id, t.state),
        ItemBody::RequestRecord(r) => format!("request {} {}", r.request_kind, r.decision.outcome),
        ItemBody::Boundary(b) => format!("boundary {}", b.reason),
        ItemBody::Gap(g) => format!("gap {} ({} records)", g.reason, g.records.unwrap_or(0)),
        ItemBody::Unsupported(u) => format!("unsupported {} ({} bytes)", u.label, u.size.unwrap_or(0)),
        ItemBody::Work(w) => format!("work: {} tools, {} thinking, {} messages", w.tool_calls, w.reasoning, w.messages),
    };
    format!("{} {}", it.position, what)
}

fn emit(st: &ConversationState, seen: &mut HashMap<String, String>, json_out: bool, start: Instant, first: bool) {
    if json_out && first {
        print(&json!({
            "type": "snapshot",
            "at_ms": at_ms(start),
            "conversation": st.conversation(),
            "revision": st.revision(),
            "info": st.info(),
            "live": st.live(),
            "capabilities": st.capabilities(),
            "turns": st.turns(),
            "items": st.items(),
        }));
        for it in st.items() {
            seen.insert(it.id.to_string(), it.revision.to_string());
        }
        return;
    }
    let mut changed: Vec<&Item> = Vec::new();
    for it in st.items() {
        let rev = it.revision.to_string();
        if seen.get(it.id.as_str()) != Some(&rev) {
            seen.insert(it.id.to_string(), rev);
            changed.push(it);
        }
    }
    if json_out {
        if !changed.is_empty() {
            print(&json!({"type": "items", "at_ms": at_ms(start), "revision": st.revision(), "live": st.live(), "capabilities": st.capabilities(), "items": changed}));
        }
        // Live state and capabilities changes without item changes
        // (requests appearing and leaving, activity).
        let live = json!({"live": st.live(), "capabilities": st.capabilities()}).to_string();
        if seen.get("\0live") != Some(&live) {
            if changed.is_empty() {
                print(&json!({"type": "live", "at_ms": at_ms(start), "revision": st.revision(), "live": st.live(), "capabilities": st.capabilities()}));
            }
            seen.insert("\0live".into(), live);
        }
    } else {
        if first {
            let c = st.conversation();
            println!(
                "# {} {} {} ({} items{})",
                c.agent.name.clone().unwrap_or(c.agent.kind.clone()),
                c.id,
                st.info().title.clone().unwrap_or_default(),
                st.items().len(),
                if st.page().has_more { ", earlier pages not loaded" } else { "" }
            );
        }
        for it in changed {
            println!("{}", text_line(it));
        }
        if let Some(l) = st.live() {
            if first {
                println!("# activity: {}", l.activity.state);
            }
        }
    }
}

/// The conversation a terminal's agent is bound to (waits for the binding).
async fn bound_conversation(client: &Client, m: &MachineId, terminal: &str, timeout: Duration) -> Result<ConversationId, String> {
    client.watch_catalog(m);
    let mut last = String::new();
    let r = client
        .wait_for(timeout, |c| {
            let v = c.catalog(m)?;
            let t = v.state.terminal(terminal)?;
            match &t.chat_binding {
                ChatBinding::Bound { conversation_id, .. } => Some(conversation_id.clone()),
                ChatBinding::Unavailable { reason, .. } => {
                    last = reason.clone();
                    None
                }
            }
        })
        .await;
    r.ok_or_else(|| format!("terminal {terminal} has no bound conversation (last reason: {last})"))
}

pub async fn run(client: &Client, m: &MachineId, o: Opts, timeout: Duration) -> Result<(), String> {
    let start = Instant::now();
    let conv = if o.target.starts_with("conv_") {
        ConversationId::from(o.target.as_str())
    } else {
        bound_conversation(client, m, &o.target, timeout).await?
    };
    let w = client.watch_agent(m, &conv, o.limit);
    let mut events = w.subscribe();
    let deadline = tokio::time::Instant::now() + timeout;
    // The first snapshot.
    loop {
        if w.state().is_some() {
            break;
        }
        let e = tokio::select! {
            e = events.recv() => e,
            _ = tokio::time::sleep_until(deadline) => return Err("timed out waiting for the conversation".into()),
        };
        if let Ok(AgentWatchEvent::Closed { reason }) = e {
            return Err(format!("conversation watch closed: {reason}"));
        }
    }
    if o.all {
        while w.load_earlier(Some(200)).await.map_err(|e| e.to_string())? > 0 {}
    }
    let mut seen = HashMap::new();
    emit(&w.state().unwrap(), &mut seen, o.json, start, true);
    if !o.follow {
        return Ok(());
    }
    loop {
        let e = tokio::select! {
            e = events.recv() => e,
            _ = tokio::time::sleep_until(deadline), if !timeout.is_zero() => return Ok(()),
        };
        match e {
            Ok(AgentWatchEvent::Patched { .. }) => {
                if let Some(st) = w.state() {
                    emit(&st, &mut seen, o.json, start, false);
                }
            }
            Ok(AgentWatchEvent::Snapshot { .. }) => {
                if let Some(st) = w.state() {
                    seen.clear();
                    emit(&st, &mut seen, o.json, start, true);
                }
            }
            Ok(AgentWatchEvent::Resync { reason }) => {
                if o.json {
                    print(&json!({"type": "resync", "at_ms": at_ms(start), "reason": reason}));
                } else {
                    println!("# resync: {reason}");
                }
            }
            Ok(AgentWatchEvent::Closed { reason }) => return Err(format!("conversation watch closed: {reason}")),
            Ok(AgentWatchEvent::Outbox) => {}
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(_) => return Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// Sending: `yahui agent send|stop|check|resolve`

/// `yahui agent send|stop|check|resolve`.
#[derive(clap::Subcommand)]
pub enum AgentCmd {
    /// Send a prompt to the agent of a terminal (or a conversation id). The
    /// text is an argument, or stdin with --stdin. Prints the receipt
    /// (`delivered`, `refused` with its reason, whether it may be sent
    /// anyway (`overridable`) and, for an unrecognised screen, its
    /// `diagnosis`; `unknown`, `pending`); with --wait, then waits until
    /// the agent's record shows the message.
    Send {
        machine: String,
        target: String,
        text: Option<String>,
        /// Read the text from stdin (all of it, line breaks kept).
        #[arg(long)]
        stdin: bool,
        /// Wait until the record shows the message (the outbox empties).
        #[arg(long)]
        wait: bool,
        /// Attach a file (repeatable): referred to in place when the
        /// machine is this computer, else uploaded. The text may then be
        /// empty.
        #[arg(long = "attach")]
        attach: Vec<std::path::PathBuf>,
        /// Send anyway (`force: true`): past Yahui's own reading of the
        /// agent's screen and state (a refusal marked `overridable`). The
        /// text is pasted and the submit key pressed, added to any draft in
        /// the agent's input box; every other check stands.
        #[arg(long)]
        force: bool,
    },
    /// Attach files for the conversation without sending (prints one JSON
    /// line per progress change and the attachment: id, kind, path).
    Attach {
        machine: String,
        target: String,
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
    },
    /// Stop the agent's running turn (its stop key, once). With --wait,
    /// waits until the agent is no longer working.
    Stop {
        machine: String,
        target: String,
        #[arg(long)]
        wait: bool,
    },
    /// Send the messages the agent holds before its turn ends (`agent.steer`:
    /// the agent's own gesture; agy's alt+m at the turn's next opening,
    /// Claude Code's ctrl+enter at once). Prints the receipt.
    Steer { machine: String, target: String },
    /// Take a held message back to edit it (`agent.edit_queued`: the agent's
    /// own take-back gesture, then its input box emptied). Prints the
    /// receipt, one line per message taken back, and the outbox and the
    /// agent's queue after. With --send, first sends `text` as a prompt and
    /// waits until the agent holds it (the outbox is this process's own, so
    /// its entry leaving shows here).
    EditQueued {
        machine: String,
        target: String,
        /// The held message's text (as sent, or as the agent's queue shows it).
        text: String,
        #[arg(long)]
        send: bool,
    },
    /// The requests the agent has pending now (`live.requests`), one JSON
    /// line each: id, kind, title, options (id, label, kind) and whether
    /// Yahui can answer it.
    Requests { machine: String, target: String },
    /// Answer a pending request with one of its options (keys pressed after
    /// the source checked the dialog on the screen is this request). Prints
    /// the receipt and the answer result.
    Answer {
        machine: String,
        target: String,
        request_id: String,
        option_id: String,
        /// Text for an option that takes text (typed where the request
        /// `types_text`).
        #[arg(long)]
        text: Option<String>,
        /// A question request's answers (`answer_by: questions`, option
        /// `submit`): a JSON array of `{"question_id", "option_ids",
        /// "text"}`, one per question.
        #[arg(long)]
        answers: Option<String>,
    },
    /// The agent's slash commands (built-in table pinned to a version, the
    /// user's and the project's command and skill files) and its model /
    /// effort choices: one JSON line per command, per setting, then a
    /// summary. No file bodies.
    Commands { machine: String, target: String },
    /// Change the conversation's model or effort (`model` | `effort`) to a
    /// value `commands` lists: the agent's own session-scoped command,
    /// confirmed from the record or the screen. Prints the receipt and the
    /// result (`confirmed`, `observed`, `from`).
    Set {
        machine: String,
        target: String,
        category: String,
        value: String,
    },
    /// What the terminal's screen shows now, as the agent's screen reader
    /// classifies it (input box empty / draft, menu, dialog with its
    /// options, unknown); no screen content beyond a dialog.
    Screen { machine: String, terminal: String },
    /// The journal record of a sent command and its receipt.
    Check { machine: String, command_id: String },
    /// Resolve a command whose outcome is unknown (after looking at the
    /// terminal): the terminal takes input again. Nothing is resent.
    Resolve { machine: String, command_id: String },
}

fn receipt_json(r: &Receipt) -> serde_json::Value {
    match r {
        Receipt::Refused { reason, message, overridable, diagnosis } => {
            json!({"receipt": "refused", "reason": reason, "message": message, "overridable": overridable, "diagnosis": diagnosis})
        }
        Receipt::Unknown { resolved, typed } => json!({"receipt": "unknown", "resolved": resolved, "typed": typed}),
        other => json!({"receipt": other.word()}),
    }
}

async fn loaded(client: &Client, m: &MachineId, target: &str, timeout: Duration) -> Result<AgentWatch, String> {
    let conv = if target.starts_with("conv_") {
        ConversationId::from(target)
    } else {
        bound_conversation(client, m, target, timeout).await?
    };
    let w = client.watch_agent(m, &conv, Some(1));
    let mut events = w.subscribe();
    let deadline = tokio::time::Instant::now() + timeout;
    while w.state().is_none() {
        let e = tokio::select! {
            e = events.recv() => e,
            _ = tokio::time::sleep_until(deadline) => return Err("timed out waiting for the conversation".into()),
        };
        if let Ok(AgentWatchEvent::Closed { reason }) = e {
            return Err(format!("conversation watch closed: {reason}"));
        }
    }
    Ok(w)
}

/// Exit status of a receipt: 0 delivered, 3 refused or unknown, 1 pending.
fn exit_of(r: &Receipt) -> u8 {
    match r {
        Receipt::Delivered => 0,
        Receipt::Pending => 1,
        _ => 3,
    }
}

impl AgentCmd {
    pub fn machine(&self) -> &str {
        match self {
            AgentCmd::Send { machine, .. }
            | AgentCmd::Attach { machine, .. }
            | AgentCmd::Stop { machine, .. }
            | AgentCmd::Steer { machine, .. }
            | AgentCmd::EditQueued { machine, .. }
            | AgentCmd::Requests { machine, .. }
            | AgentCmd::Answer { machine, .. }
            | AgentCmd::Screen { machine, .. }
            | AgentCmd::Commands { machine, .. }
            | AgentCmd::Set { machine, .. }
            | AgentCmd::Check { machine, .. }
            | AgentCmd::Resolve { machine, .. } => machine,
        }
    }
}

/// Attaches one file, printing its progress and the result.
async fn attach_one(w: &yahui_client::AgentWatch, p: std::path::PathBuf, start: Instant) -> Result<yahui_protocol::attachment::AttachmentInfo, String> {
    let mut a = w.attach(yahui_client::AttachmentSource::Path(p.clone())).map_err(|e| e.to_string())?;
    let mut last = 0;
    while let Some(pr) = a.changed().await {
        if matches!(pr.state, yahui_client::AttachmentState::Uploading) && (pr.sent == 0 || pr.sent - last >= 1024 * 1024 || pr.sent == pr.size) {
            last = pr.sent;
            print(&json!({"type": "upload", "at_ms": at_ms(start), "name": pr.name, "sent": pr.sent, "size": pr.size}));
        }
        if !matches!(pr.state, yahui_client::AttachmentState::Preparing | yahui_client::AttachmentState::Uploading) {
            break;
        }
    }
    match a.wait().await {
        Ok(i) => {
            print(&json!({"type": "attachment", "at_ms": at_ms(start), "file": p, "attachment": i}));
            Ok(i)
        }
        Err(e) => {
            print(&json!({"type": "attachment_failed", "at_ms": at_ms(start), "file": p, "code": e.code(), "message": e.to_string()}));
            Err(format!("{}: {e}", p.display()))
        }
    }
}

pub async fn run_cmd(client: &Client, m: &MachineId, cmd: AgentCmd, timeout: Duration) -> Result<u8, String> {
    let start = Instant::now();
    match cmd {
        AgentCmd::Attach { target, paths, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            for p in paths {
                attach_one(&w, p, start).await?;
            }
            Ok(0)
        }
        AgentCmd::Send { target, text, stdin, wait, attach, force, .. } => {
            let text = match (text, stdin) {
                (Some(t), false) => t,
                (None, true) => {
                    let mut s = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| e.to_string())?;
                    s
                }
                (None, false) if !attach.is_empty() => String::new(),
                _ => return Err("give the text as an argument or use --stdin".into()),
            };
            let w = loaded(client, m, &target, timeout).await?;
            let mut events = w.subscribe();
            let mut ids = Vec::new();
            for p in attach {
                ids.push(attach_one(&w, p, start).await?.attachment_id);
            }
            let sent = w.send_prompt_with(&text, ids, force, timeout).await.map_err(|e| e.to_string())?;
            let mut line = receipt_json(&sent.receipt);
            line["type"] = json!("receipt");
            line["at_ms"] = json!(at_ms(start));
            line["command_id"] = json!(sent.command_id);
            line["command"] = json!(sent.command);
            print(&line);
            let mut receipt = sent.receipt.clone();
            if !wait || matches!(receipt, Receipt::Refused { .. }) {
                return Ok(exit_of(&receipt));
            }
            // Wait for the final record and for the record to show it.
            let deadline = tokio::time::Instant::now() + timeout;
            // The held state (the agent's queue: queued, steer) and unseen, as they change.
            let mut held: Option<(Option<String>, bool)> = None;
            loop {
                let entry = w.outbox().into_iter().find(|e| e.command_id == sent.command_id);
                if let Some(e) = &entry {
                    let now = (e.queue.as_ref().map(|d| d.to_string()), e.unseen);
                    if held.as_ref() != Some(&now) {
                        print(&json!({"type": "held", "at_ms": at_ms(start), "command_id": sent.command_id, "queue": now.0, "unseen": now.1}));
                        held = Some(now);
                    }
                }
                match entry {
                    None => {
                        let item = w.shown(&sent.command_id);
                        print(&json!({"type": "shown", "at_ms": at_ms(start), "command_id": sent.command_id, "item_id": item}));
                        return Ok(0);
                    }
                    Some(e) => {
                        let r = e.receipt();
                        if r != receipt {
                            receipt = r.clone();
                            let mut line = receipt_json(&r);
                            line["type"] = json!("receipt");
                            line["at_ms"] = json!(at_ms(start));
                            line["command_id"] = json!(sent.command_id);
                            print(&line);
                            if !matches!(r, Receipt::Delivered | Receipt::Pending) {
                                return Ok(exit_of(&r));
                            }
                        }
                    }
                }
                tokio::select! {
                    _ = events.recv() => {}
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    _ = tokio::time::sleep_until(deadline) => {
                        print(&json!({"type": "timeout", "at_ms": at_ms(start), "command_id": sent.command_id, "outbox": w.outbox().len()}));
                        return Ok(1);
                    }
                }
            }
        }
        AgentCmd::Stop { target, wait, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            let mut events = w.subscribe();
            let sent = w.stop(timeout).await.map_err(|e| e.to_string())?;
            let mut line = receipt_json(&sent.receipt);
            line["type"] = json!("receipt");
            line["at_ms"] = json!(at_ms(start));
            line["command_id"] = json!(sent.command_id);
            line["command"] = json!(sent.command);
            print(&line);
            if !wait || sent.receipt != Receipt::Delivered {
                return Ok(exit_of(&sent.receipt));
            }
            let deadline = tokio::time::Instant::now() + timeout;
            loop {
                let activity = w.state().and_then(|s| s.live().map(|l| l.activity.state.to_string()));
                if activity.as_deref() != Some("working") {
                    print(&json!({"type": "stopped", "at_ms": at_ms(start), "activity": activity}));
                    return Ok(0);
                }
                tokio::select! {
                    _ = events.recv() => {}
                    _ = tokio::time::sleep_until(deadline) => {
                        print(&json!({"type": "timeout", "at_ms": at_ms(start), "activity": activity}));
                        return Ok(1);
                    }
                }
            }
        }
        AgentCmd::Steer { target, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            let sent = w.steer(timeout).await.map_err(|e| e.to_string())?;
            let mut line = receipt_json(&sent.receipt);
            line["type"] = json!("receipt");
            line["at_ms"] = json!(at_ms(start));
            line["command_id"] = json!(sent.command_id);
            line["command"] = json!(sent.command);
            print(&line);
            Ok(exit_of(&sent.receipt))
        }
        AgentCmd::EditQueued { target, text, send, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            let queue_len = |w: &AgentWatch| w.state().and_then(|s| s.live().map(|l| l.queue.len()));
            let mut sent_id = None;
            if send {
                let sent = w.send_prompt(&text, timeout).await.map_err(|e| e.to_string())?;
                let mut line = receipt_json(&sent.receipt);
                line["type"] = json!("sent");
                line["at_ms"] = json!(at_ms(start));
                line["command_id"] = json!(sent.command_id);
                print(&line);
                if matches!(sent.receipt, Receipt::Refused { .. }) {
                    return Ok(exit_of(&sent.receipt));
                }
                // Until the agent holds it (its queue), or it is shown (the turn took it).
                let deadline = tokio::time::Instant::now() + timeout;
                loop {
                    let e = w.outbox().into_iter().find(|e| e.command_id == sent.command_id);
                    match &e {
                        Some(e) if e.queue.is_some() => {
                            print(&json!({"type": "held", "at_ms": at_ms(start), "queue": e.queue.as_ref().map(|d| d.to_string()), "agent_queue": queue_len(&w)}));
                            break;
                        }
                        None => {
                            print(&json!({"type": "shown", "at_ms": at_ms(start), "command_id": sent.command_id}));
                            return Ok(1);
                        }
                        _ => {}
                    }
                    if tokio::time::Instant::now() >= deadline {
                        print(&json!({"type": "timeout", "at_ms": at_ms(start), "outbox": w.outbox().len()}));
                        return Ok(1);
                    }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                sent_id = Some(sent.command_id);
            }
            let (sent, taken) = w.edit_queued(&text, timeout).await.map_err(|e| e.to_string())?;
            let mut line = receipt_json(&sent.receipt);
            line["type"] = json!("receipt");
            line["at_ms"] = json!(at_ms(start));
            line["command_id"] = json!(sent.command_id);
            line["command"] = json!(sent.command);
            print(&line);
            for t in &taken {
                print(&json!({"type": "taken", "text": t.text, "attachments": t.attachments.len(), "command_id": t.command_id}));
            }
            // The agent's screen and the outbox settle a moment after the receipt.
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let outbox = w.outbox();
            print(&json!({"type": "after", "at_ms": at_ms(start), "agent_queue": queue_len(&w), "outbox": outbox.len(),
                          "sent_in_outbox": sent_id.as_ref().map(|id| outbox.iter().any(|e| &e.command_id == id))}));
            Ok(exit_of(&sent.receipt))
        }
        AgentCmd::Requests { target, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            let st = w.state().ok_or("no conversation state")?;
            let caps = st.capabilities().clone();
            let reqs = st.live().map(|l| l.requests.clone()).unwrap_or_default();
            for r in &reqs {
                print(&request_json(r));
            }
            print(&json!({"type": "summary", "requests": reqs.len(), "answer": caps.reason(REQUEST_ANSWER).map(|r| r.word()).unwrap_or_else(|| "available".into()),
                          "prompt": caps.reason(PROMPT_SUBMIT).map(|r| r.word()).unwrap_or_else(|| "available".into()),
                          "activity": st.live().map(|l| l.activity.state.to_string())}));
            Ok(0)
        }
        AgentCmd::Answer { target, request_id, option_id, text, answers, .. } => {
            let answers: Vec<AnswerItem> = match answers.as_deref() {
                Some(j) => serde_json::from_str(j).map_err(|e| format!("--answers: {e}"))?,
                None => Vec::new(),
            };
            let w = loaded(client, m, &target, timeout).await?;
            let sent = w.answer(&request_id, &option_id, text, answers, timeout).await.map_err(|e| e.to_string())?;
            let mut receipt = sent.receipt.clone();
            // Wait for the final record (the answer reads the screen and
            // presses keys; it takes a few seconds).
            let deadline = tokio::time::Instant::now() + timeout;
            let mut rec = sent.command.clone();
            while receipt == Receipt::Pending && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(300)).await;
                if let Ok(r) = client.command_get(m, &sent.command_id).await {
                    receipt = Receipt::of(&r);
                    rec = Some(r);
                }
            }
            let mut line = receipt_json(&receipt);
            line["type"] = json!("receipt");
            line["at_ms"] = json!(at_ms(start));
            line["command_id"] = json!(sent.command_id);
            line["result"] = json!(rec.as_ref().and_then(|r| r.result.clone()));
            line["details"] = json!(rec.as_ref().and_then(|r| r.error.as_ref()).and_then(|e| e.details.clone()));
            print(&line);
            Ok(exit_of(&receipt))
        }
        AgentCmd::Commands { target, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            let r = w.commands().await.map_err(|e| e.to_string())?;
            for c in &r.commands {
                print(&json!({"type": "command", "command": c}));
            }
            for st in &r.settings {
                print(&json!({"type": "setting", "setting": st}));
            }
            let current = w.state().map(|s| s.info().settings.clone()).unwrap_or_default();
            let shown = w.state().and_then(|s| s.live().map(|l| l.settings.clone())).unwrap_or_default();
            print(&json!({"type": "summary", "agent": r.agent, "table_version": r.table_version, "running_version": r.running_version,
                          "commands": r.commands.len(), "notes": r.notes, "current": current, "shown": shown,
                          "set": w.state().and_then(|s| s.capabilities().reason(SETTING_SET).map(|x| x.word())).unwrap_or_else(|| "available".into())}));
            Ok(0)
        }
        AgentCmd::Set { target, category, value, .. } => {
            let w = loaded(client, m, &target, timeout).await?;
            let sent = w
                .set_setting(SettingCategory::from(category.as_str()), &value, timeout)
                .await
                .map_err(|e| e.to_string())?;
            let mut receipt = sent.receipt.clone();
            let deadline = tokio::time::Instant::now() + timeout;
            let mut rec = sent.command.clone();
            while receipt == Receipt::Pending && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(300)).await;
                if let Ok(r) = client.command_get(m, &sent.command_id).await {
                    receipt = Receipt::of(&r);
                    rec = Some(r);
                }
            }
            let mut line = receipt_json(&receipt);
            line["type"] = json!("receipt");
            line["at_ms"] = json!(at_ms(start));
            line["command_id"] = json!(sent.command_id);
            line["result"] = json!(rec.as_ref().and_then(|r| r.result.clone()));
            print(&line);
            Ok(exit_of(&receipt))
        }
        AgentCmd::Screen { terminal, .. } => {
            let v = client
                .call(m, AGENT_SCREEN, json!({"machine_id": m, "terminal_id": terminal}))
                .await
                .map_err(|e| e.to_string())?;
            print(&json!({"type": "screen", "result": v}));
            Ok(0)
        }
        AgentCmd::Check { command_id, .. } => {
            let rec = client.command_get(m, &CommandId::from(command_id)).await.map_err(|e| e.to_string())?;
            let r = Receipt::of(&rec);
            let mut line = receipt_json(&r);
            line["type"] = json!("receipt");
            line["command"] = json!(rec);
            print(&line);
            Ok(exit_of(&r))
        }
        AgentCmd::Resolve { command_id, .. } => {
            let v = client
                .call(m, COMMAND_RESOLVE, json!({"machine_id": m, "command_id": command_id}))
                .await
                .map_err(|e| e.to_string())?;
            print(&json!({"type": "resolved", "command": v}));
            Ok(0)
        }
    }
}

/// One line of `agent requests`: what a request offers and until when
/// (`deadline`, `default_option`: what the agent takes when it runs out).
fn request_json(r: &Request) -> serde_json::Value {
    json!({"type": "request", "id": r.id, "kind": r.kind, "title": r.title, "subject": r.subject,
           "question": r.questions.first().map(|q| q.text.clone()),
           "questions": r.questions, "answer_by": r.answer_by, "types_text": r.types_text,
           "options": r.options.iter().map(|o| json!({"id": o.id, "label": o.label, "kind": o.kind, "description": o.description})).collect::<Vec<_>>(),
           "tool_call": r.tool_call, "deadline": r.deadline, "default_option": r.default_option, "blocking": r.blocking,
           "unavailable": r.unavailable, "unavailable_detail": r.unavailable_detail, "lapsed": r.lapsed})
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use yahui_protocol::agent::ScreenDiagnosis;

    #[derive(clap::Parser)]
    struct Cli {
        #[command(subcommand)]
        cmd: AgentCmd,
    }

    fn force_of(args: &[&str]) -> bool {
        match Cli::try_parse_from(args).unwrap().cmd {
            AgentCmd::Send { force, .. } => force,
            _ => panic!("not send"),
        }
    }

    /// `agent send --force` asks for `force: true`; without it a prompt is
    /// not forced. A refusal prints whether it may be sent anyway and what
    /// an unrecognised screen looked like.
    #[test]
    fn send_force_and_the_refusal_it_answers() {
        assert!(force_of(&["t", "send", "m", "term-1", "hello", "--force"]));
        assert!(!force_of(&["t", "send", "m", "term-1", "hello"]));
        let r = Receipt::Refused {
            reason: "screen_unknown".into(),
            message: "not recognised".into(),
            overridable: true,
            diagnosis: Some(ScreenDiagnosis { screen_shape: "text / blank / text(>)".into(), agent_version: Some("0.174.0".into()) }),
        };
        assert_eq!(
            receipt_json(&r),
            json!({"receipt": "refused", "reason": "screen_unknown", "message": "not recognised", "overridable": true,
                   "diagnosis": {"screen_shape": "text / blank / text(>)", "agent_version": "0.174.0"}})
        );
        let r = Receipt::Refused { reason: "binding_changed".into(), message: "m".into(), overridable: false, diagnosis: None };
        assert_eq!(receipt_json(&r)["overridable"], false);
        assert!(receipt_json(&r)["diagnosis"].is_null());
    }

    /// A request's line says until when it is open and what the agent then
    /// takes. Before: neither, so a request counting down read as one that
    /// waits for ever.
    #[test]
    fn a_requests_line_carries_its_deadline_and_default() {
        let r: Request = serde_json::from_value(json!({"id": "rq_1", "kind": "question", "deadline": "2026-01-01T00:00:30Z", "default_option": "q1.o2", "blocking": true})).unwrap();
        let line = request_json(&r);
        assert_eq!((&line["deadline"], &line["default_option"], &line["blocking"]), (&json!("2026-01-01T00:00:30Z"), &json!("q1.o2"), &json!(true)));
    }
}
