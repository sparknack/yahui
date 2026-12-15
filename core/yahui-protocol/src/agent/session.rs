//! Conversation header, session information, capabilities and the chat
//! binding. Provider names are origin information only: nothing here grants
//! or hides an operation by brand.

use super::{BindingToken, ContentRef, TaskId, Timestamp};
use crate::ids::{CommandId, ConversationId, MachineId, Revision, TerminalId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Which agent produced a conversation. Provenance and appearance only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOrigin {
    /// Stable short key ("claude", "codex", "pi", "agy", or an ACP agent's
    /// id; "grok" names Grok Build, which only account usage knows:
    /// `crate::account_usage::GROK`).
    pub kind: String,
    /// Display name ("Claude", "Ferret").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// The identity of a sub-agent or task inside a conversation: who raised a
/// request, or ran a tool, when it was not the main agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// Display name ("Explore gateway reader").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The agent type in the source's words ("Explore").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
}

/// A conversation is one agent session (one native session file, one ACP
/// session, or one sub-agent transcript).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: ConversationId,
    pub machine_id: MachineId,
    pub agent: AgentOrigin,
    /// Changes when the source can no longer keep item identity or positions
    /// (file rewritten, parser changed); clients then re-watch.
    pub generation: String,
    /// The terminal whose agent process is bound to this conversation now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    /// The current binding; absent when no process is bound (history only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<BindingToken>,
    /// The native session id, for diagnostics; never parsed by clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Set on a sub-agent's conversation: its parent and its task there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentLink {
    pub conversation_id: ConversationId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
}

open_enum! {
    /// What a setting is, so the client knows where to show it.
    pub enum SettingCategory {
        Model => "model",
        Effort => "effort",
        Mode => "mode",
        ApprovalPolicy => "approval_policy",
        Sandbox => "sandbox",
        Fast => "fast",
        Other => "other",
    }
}

/// One observed setting (latest record wins).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub category: SettingCategory,
    /// The raw value as recorded ("acceptEdits", "on-request").
    pub value: String,
    /// The source's display words, when it has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<Timestamp>,
}

/// Context-window occupancy. Unknown values are absent, never zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_tokens: Option<u64>,
    /// The window size is derived (e.g. from a model table), not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_estimated: Option<bool>,
    /// The agent's own latest report of what the context holds (Claude
    /// Code's `/context`, run by the user). Absent when there is none, or
    /// when the context it described is gone (a compaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breakdown: Option<ContextBreakdownRef>,
}

/// Where the latest context breakdown is. The breakdown itself is read on
/// demand (`agent.content.read`): it is drawn only when asked for, and
/// `info` travels whole with every change of `used_tokens`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBreakdownRef {
    /// When the agent wrote the report.
    pub observed_at: Timestamp,
    /// `used_tokens` as it was when the report was written; absent when
    /// there was no reading yet. A different `used_tokens` now means the
    /// context has changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_used_tokens: Option<u64>,
    /// A [`ContextBreakdown`] as JSON (`application/json`).
    pub content: ContentRef,
}

open_enum! {
    /// What a context category holds.
    pub enum ContextCategoryKind {
        SystemPrompt => "system_prompt",
        SystemTools => "system_tools",
        McpTools => "mcp_tools",
        Agents => "agents",
        Memory => "memory",
        Skills => "skills",
        Messages => "messages",
        AutocompactBuffer => "autocompact_buffer",
        Free => "free",
        Other => "other",
    }
}

/// One category of a context breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextCategory {
    pub kind: ContextCategoryKind,
    /// The agent's own words ("System tools (deferred)").
    pub label: String,
    /// As the agent rounds them ("1.8k" is 1800).
    pub tokens: u64,
    /// Of the window, as the agent states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    /// Not in the context now (loaded when needed): not part of the used
    /// total, and not a share of the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred: Option<bool>,
}

/// One row of a breakdown's detail lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextEntry {
    /// A skill's, agent's or tool's name, a memory file's path, an MCP
    /// server's name; or the agent's words for the rows it left out
    /// ("and 5 more").
    pub name: String,
    /// Where it comes from in the agent's words ("User", "Built-in"); an
    /// MCP tool's server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub tokens: u64,
    /// How many things the row stands for (an MCP server's tools).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}

/// The content of [`ContextBreakdownRef::content`]: the agent's report.
/// Lists are omitted when empty.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContextBreakdown {
    /// The report's own total (the categories that are not deferred, free
    /// space or the autocompact buffer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_tokens: Option<u64>,
    /// The window as the report states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_tokens: Option<u64>,
    /// The agent says the split is an estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated: Option<bool>,
    /// In the report's order.
    pub categories: Vec<ContextCategory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory_files: Vec<ContextEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<ContextEntry>,
    /// Custom agents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<ContextEntry>,
    /// MCP tools one by one (`source`: the server).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_tools: Vec<ContextEntry>,
    /// MCP tools not loaded, by server (`count`: its tools; `tokens`: if
    /// all were loaded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<ContextEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub amount: f64,
    /// ISO 4217 or the source's unit ("credits").
    pub currency: String,
}

/// Token usage from the source's own counters (never summed from what is
/// rendered). Every field may be unknown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}

/// One provider rate-limit window (account level).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RateLimitWindow {
    /// The source's window name ("five_hour", "seven_day", "300m", "Opus").
    pub window: String,
    /// The quota group the window meters: models metered together, with
    /// windows of their own (agy: "Gemini Models", "Claude and GPT models").
    /// A key stable for one agent kind; never shown. Absent: the account's
    /// one group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The group's name as the source gives it. Shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<Timestamp>,
    /// The window's period in seconds: the period ends at `resets_at` and
    /// began `period_s` before it. Absent: not known (no mark is drawn).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<Timestamp>,
}

/// A link the session records (a pull request).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLink {
    /// "pull_request" or the source's word.
    pub kind: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Session metadata: not timeline items, current values only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUsage>,
    /// Session totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rate_limits: Vec<RateLimitWindow>,
    /// The agent account the session belongs to, as an opaque key: the
    /// same for the same account on every machine, different for another
    /// one, never the account's own id, name or e-mail. Absent: the
    /// records do not say. Groups `rate_limits` by account (03.03 §7.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<SessionLink>,
}

impl SessionInfo {
    pub fn setting(&self, category: &SettingCategory) -> Option<&Setting> {
        self.settings.iter().find(|s| &s.category == category)
    }
}

/// Why an operation is unavailable (design P0-17). Yahui's vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReason {
    /// This device may only view.
    ViewOnly,
    /// The terminal shows a dialog Yahui cannot read.
    DialogUnreadable,
    /// The agent is working and does not take this now.
    AgentBusy,
    /// The agent waits at a terminal prompt Yahui does not handle.
    AtTerminalPrompt,
    /// The machine or source is not connected.
    Offline,
    /// The agent's own login has expired.
    SignedOut,
    /// The agent does not offer this.
    NotSupported,
    /// No agent process is bound to this conversation.
    NotBound,
    /// The agent's state is not known.
    StatusUnknown,
    /// A sub-agent's conversation is read-only.
    ReadOnlyChild,
    /// The conversation is no longer bound to the process the intent named
    /// (the agent restarted, or another session was bound).
    BindingChanged,
    /// The agent is not working: there is nothing to stop.
    NotWorking,
    /// The agent is still starting and does not take input yet.
    NotReady,
    /// Another send of Yahui's to this terminal is being delivered.
    InputBusy,
    /// An earlier send of Yahui's to this terminal has an unknown outcome;
    /// the user resolves it (`command.resolve`) before anything else is
    /// typed there.
    OutcomeUnknown,
    /// The agent's input box holds text the user typed and has not sent;
    /// typing a message would merge with it.
    DraftPresent,
    /// The agent asks (a dialog is open in its terminal); typing would go
    /// into the dialog. Answer the request instead.
    RequestPending,
    /// A menu or picker is open over the agent's input box (slash menu,
    /// model picker, history view).
    MenuOpen,
    /// The terminal's screen could not be read or shows something the
    /// agent's screen reader does not recognise, and the agent's status
    /// alone does not say it takes input.
    ScreenUnknown,
    /// This request is answered in the terminal (Yahui does not answer this
    /// kind of dialog by keys; `Request.unavailable_detail` says why).
    AnswerInTerminal,
    /// The agent moved to another session in its terminal (`/new`,
    /// `/clear`, `/resume`, a fork …) while the chat keeps showing the
    /// session it started with (00 "会话跟随", first version): nothing is
    /// sent to the launch session from here until the agent is restarted.
    SessionMoved,
    /// The agent process holds another main session besides the one it
    /// started with, and Yahui cannot tell which takes typed input (an
    /// older session resumed, or a new one not yet recorded): nothing is
    /// sent from here; use the terminal.
    SessionUnclear,
    /// The session was proved from what the agent wrote (its session file,
    /// without Herdr's integration), which cannot show an in-terminal
    /// switch (`/new`, `/resume`) before the new session is written: typed
    /// text could reach another session. Nothing is typed from here; Herdr's
    /// integration (then a restart of the agent) makes it sendable. The
    /// chat reads; Stop is still offered (it interrupts the process, not a
    /// session).
    SessionUnverified,
    /// `agent.steer`: the agent's screen shows no message it holds (nothing
    /// queued, or all of it already on its way); `agent.edit_queued`: it
    /// does not hold that message (any more).
    NothingHeld,
}

impl UnavailableReason {
    /// The snake_case word (as on the wire).
    pub fn word(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Whether a message (`prompt.submit`, `launch.send`) held back or
    /// refused for this reason may be sent anyway (`force`): Yahui could
    /// still paste the text and press the submit key, and held back only on
    /// its own reading of the screen or the agent's state, which may be
    /// wrong or out of date. The rest are not: sending is impossible or
    /// meaningless (no binding, offline, read-only, another send on its way
    /// or unresolved), it would reach another session than the chat shows,
    /// or the conversation already offers the way out (a dialog's request
    /// card, Unblock). Only for a message: a key gesture (stop, steer, take
    /// back) and an answer by keys are never forced.
    pub fn overridable(&self) -> bool {
        use UnavailableReason as R;
        match self {
            // The screen or state as Yahui reads it.
            R::DraftPresent | R::MenuOpen | R::ScreenUnknown | R::AtTerminalPrompt | R::StatusUnknown | R::DialogUnreadable | R::AgentBusy | R::SignedOut => true,
            R::ViewOnly
            | R::Offline
            | R::NotSupported
            | R::NotBound
            | R::ReadOnlyChild
            | R::BindingChanged
            | R::NotWorking
            | R::NotReady
            | R::InputBusy
            | R::OutcomeUnknown
            | R::RequestPending
            | R::AnswerInTerminal
            | R::SessionMoved
            | R::SessionUnclear
            | R::SessionUnverified
            | R::NothingHeld => false,
        }
    }
}

/// What can be done on a conversation now, and why not. The composer's
/// button is Stop only while `agent.interrupt` is in `available` (and the
/// draft is empty); otherwise it is Send, with `prompt.submit`'s
/// availability. `activity` never decides it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// Intent kinds that may be sent now ("prompt.submit", "request.answer"),
    /// and `agent.reread` when the source can read the record again (a
    /// request, not an intent: Retry on a `gap`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available: Vec<String>,
    /// Intent kinds that exist for this agent but are not available now.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unavailable: BTreeMap<String, UnavailableReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<AttachmentPolicy>,
    /// The command that holds the terminal's write gate, whichever device
    /// sent it: present exactly while the intents are unavailable for
    /// `input_busy` or `outcome_unknown`. With `outcome_unknown` a device
    /// that may write offers Unblock (`command.resolve` of this command)
    /// also for another device's send; with `input_busy` it tells its own
    /// send on its way from another's. Absent for a device that may only
    /// view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_command: Option<CommandId>,
    /// Intent kinds among `unavailable` the user may still send anyway
    /// (`force`): their reason is Yahui's own reading of the screen or
    /// state ([`UnavailableReason::overridable`]). Only `prompt.submit`
    /// (and only for a device that may write): while Send is off for such
    /// a reason, the client offers Send anyway beside the reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overridable: Vec<String>,
}

impl Capabilities {
    pub fn allows(&self, intent: &str) -> bool {
        self.available.iter().any(|a| a == intent)
    }

    /// Whether `intent`, unavailable now, may be sent anyway (`force`).
    pub fn may_force(&self, intent: &str) -> bool {
        self.overridable.iter().any(|a| a == intent)
    }

    /// The same capabilities as a device that may only view sees them:
    /// every intent this conversation has is unavailable with `view_only`
    /// (a read-only child keeps its own reason).
    pub fn view_only(&self) -> Capabilities {
        let mut unavailable = BTreeMap::new();
        // Reading the record again types nothing: it stays.
        let available = self.available.iter().filter(|k| *k == super::AGENT_REREAD).cloned().collect();
        for k in self.available.iter().filter(|k| *k != super::AGENT_REREAD) {
            unavailable.insert(k.clone(), UnavailableReason::ViewOnly);
        }
        for (k, r) in &self.unavailable {
            let r = if *r == UnavailableReason::ReadOnlyChild { *r } else { UnavailableReason::ViewOnly };
            unavailable.insert(k.clone(), r);
        }
        Capabilities {
            available,
            unavailable,
            attachments: None,
            gate_command: None,
            overridable: Vec::new(),
        }
    }

    /// The reason an intent is unavailable; `NotSupported` when unlisted.
    pub fn reason(&self, intent: &str) -> Option<UnavailableReason> {
        if self.allows(intent) {
            None
        } else {
            Some(
                self.unavailable
                    .get(intent)
                    .copied()
                    .unwrap_or(UnavailableReason::NotSupported),
            )
        }
    }
}

/// What the composer may attach. Absent on [`Capabilities`]: nothing can be
/// attached (an agent Yahui cannot type into, a sub-agent's conversation, a
/// device that may only view). `mime_types` lists the accepted types
/// (`*/*`: any file, `image/*`: images); attaching follows `prompt.submit`
/// (listed while a prompt may be sent at all, even when it is unavailable
/// right now). Limits: docs/01-overview/01.07-attachments.md.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentPolicy {
    pub mime_types: Vec<String>,
    pub max_bytes: u64,
    pub max_count: u32,
}

open_enum! {
    /// How a binding chooses its conversation. `launch_session`: the session
    /// the agent process started with (the only mode now). `follow`: reserved
    /// for following in-TUI session switches.
    pub enum FollowMode {
        LaunchSession => "launch_session",
        Follow => "follow",
    }
}

/// The chat binding of a terminal (carried by the catalog's
/// `Terminal.chat_binding`): which conversation its agent process is bound
/// to. A new agent process always gives a new binding token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ChatBinding {
    Bound {
        revision: Revision,
        token: BindingToken,
        conversation_id: ConversationId,
        agent: AgentOrigin,
        follow: FollowMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        observed_at: Option<Timestamp>,
        /// The agent's own session id (Claude's session, Codex's thread,
        /// ...) as the agent names it: shown and copied (Copy Session ID),
        /// never parsed by clients. Absent before it is known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
    },
    Unavailable {
        revision: Revision,
        /// Why there is no chat (03.03 §2.1), in three groups a client tells
        /// apart: no agent (`no_agent`, `resolving`); an agent Yahui does not
        /// read (`agent_unsupported`); an agent whose session cannot be
        /// proved (`awaiting_first_prompt`, `identity_ambiguous`,
        /// `identity_unproven`, `no_process_info`, …). Open vocabulary.
        reason: String,
        /// What would make it provable, in the order to try (empty: nothing
        /// the user can do but use the terminal).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remedies: Vec<BindingRemedy>,
    },
}

impl ChatBinding {
    /// An unavailable binding without remedies.
    pub fn unavailable(revision: Revision, reason: impl Into<String>) -> ChatBinding {
        ChatBinding::Unavailable { revision, reason: reason.into(), remedies: Vec::new() }
    }
}

/// One thing the user can do so that Yahui can prove the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingRemedy {
    /// `first_prompt` (send the first prompt in the terminal: the agent
    /// writes its session then), `install_integration` (install Herdr's
    /// integration for this agent, then restart the agent: `command` is
    /// Herdr's command), `restart_agent`. Open vocabulary.
    pub kind: String,
    /// A command for the user to run themselves (Yahui never runs it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{AGENT_INTERRUPT, PROMPT_SUBMIT};
    use serde_json::json;

    /// An earlier send's outcome is unknown: every typed intent is off for
    /// `outcome_unknown`, and the command holding the gate is named.
    fn gated() -> Capabilities {
        Capabilities {
            available: vec![crate::agent::AGENT_REREAD.into()],
            unavailable: [PROMPT_SUBMIT, AGENT_INTERRUPT]
                .into_iter()
                .map(|k| (k.to_owned(), UnavailableReason::OutcomeUnknown))
                .collect(),
            attachments: None,
            gate_command: Some(CommandId::new("cmd-from-another-device")),
            overridable: Vec::new(),
        }
    }

    #[test]
    fn the_gate_command_travels_with_its_reason() {
        let v = serde_json::to_value(gated()).unwrap();
        assert_eq!(v["gate_command"], json!("cmd-from-another-device"));
        assert_eq!(v["unavailable"][PROMPT_SUBMIT], json!("outcome_unknown"));
        assert_eq!(serde_json::from_value::<Capabilities>(v).unwrap(), gated());
        // No gate: no field.
        let free = Capabilities { gate_command: None, ..gated() };
        assert!(serde_json::to_value(&free).unwrap().get("gate_command").is_none());
        assert_eq!(serde_json::from_value::<Capabilities>(json!({})).unwrap().gate_command, None);
    }

    #[test]
    fn a_device_that_may_only_view_gets_no_gate_command() {
        let vo = gated().view_only();
        assert_eq!(vo.gate_command, None);
        assert_eq!(vo.reason(PROMPT_SUBMIT), Some(UnavailableReason::ViewOnly));
    }
}
