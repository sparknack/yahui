//! The timeline item: the atomic unit of a conversation. One logical thing
//! the agent recorded (a message, a tool call with its result, a compaction,
//! a notice ...), with a stable id, an ordering position and a revision.
//! Updates replace the whole item (light projection: large bodies are
//! references); streaming text may arrive as appends (see transport).

use super::content::{Block, Body};
use super::live::{Delivery, TaskState};
use super::request::{Decision, RequestKind};
use super::session::{AgentRef, SettingCategory};
use super::tool::ToolCall;
use super::{HistoryCursor, ItemId, TaskId, Timestamp, TurnId};
use crate::ids::{CommandId, Position, Revision};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

/// A timeline item. The envelope is common; `kind` selects the body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: ItemId,
    /// Ordering key within the conversation generation; never changes when the
    /// item is revised.
    pub position: Position,
    /// Per item, increases on every change.
    pub revision: Revision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<Timestamp>,
    /// The item without its bodies ([`Item::to_head`]): a row can be drawn,
    /// its details cannot; `agent.items` reads the whole item.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub head: bool,
    #[serde(flatten)]
    pub body: ItemBody,
}

impl Item {
    pub fn kind(&self) -> &'static str {
        self.body.kind()
    }

    /// Work in a surface view (docs/03-agents/03.03 §8): a tool call,
    /// thinking, or a message between agents inside a turn. Consecutive
    /// work items of one turn form one run, sent as a `work` item.
    pub fn is_work(&self) -> bool {
        match &self.body {
            ItemBody::ToolCall(_) | ItemBody::Reasoning(_) => true,
            ItemBody::PeerMessage(_) => self.turn_id.is_some(),
            _ => false,
        }
    }

    /// The head of a work item: its bodies left out (a tool call's input,
    /// output, images and the bodies of its display: a diff's text, search
    /// hits, a plan document, question option previews; the body of
    /// thinking and of a message between agents), every other field kept,
    /// `head` set. Any other item has no head: it is returned whole.
    pub fn to_head(&self) -> Item {
        let mut it = self.clone();
        if !self.is_work() {
            return it;
        }
        it.head = true;
        match &mut it.body {
            ItemBody::Reasoning(r) => r.body = None,
            ItemBody::ToolCall(t) => t.strip_bodies(),
            ItemBody::PeerMessage(p) => p.body = None,
            _ => {}
        }
        it
    }
}

/// Item kinds. Yahui's own vocabulary (closed); agent content the source
/// cannot map arrives as [`ItemBody::Unsupported`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemBody {
    UserMessage(UserMessage),
    AssistantMessage(AssistantMessage),
    Reasoning(Reasoning),
    ToolCall(Box<ToolCall>),
    Compaction(Compaction),
    /// A local command or shell escape the user ran in the agent.
    Command(CommandEcho),
    Hook(HookRun),
    ConfigChange(ConfigChange),
    Notice(Notice),
    Recap(Recap),
    SideQuestion(SideQuestion),
    PeerMessage(PeerMessage),
    TaskNotice(TaskNotice),
    /// The ending of a request that has no tool call of its own.
    RequestRecord(RequestRecord),
    Boundary(Boundary),
    Gap(Gap),
    Unsupported(Unsupported),
    /// A run of work a surface view does not carry (docs/03-agents/03.03
    /// §8): derived by the source, never in a full view.
    Work(WorkRun),
}

impl ItemBody {
    pub fn kind(&self) -> &'static str {
        match self {
            ItemBody::UserMessage(_) => "user_message",
            ItemBody::AssistantMessage(_) => "assistant_message",
            ItemBody::Reasoning(_) => "reasoning",
            ItemBody::ToolCall(_) => "tool_call",
            ItemBody::Compaction(_) => "compaction",
            ItemBody::Command(_) => "command",
            ItemBody::Hook(_) => "hook",
            ItemBody::ConfigChange(_) => "config_change",
            ItemBody::Notice(_) => "notice",
            ItemBody::Recap(_) => "recap",
            ItemBody::SideQuestion(_) => "side_question",
            ItemBody::PeerMessage(_) => "peer_message",
            ItemBody::TaskNotice(_) => "task_notice",
            ItemBody::RequestRecord(_) => "request_record",
            ItemBody::Boundary(_) => "boundary",
            ItemBody::Gap(_) => "gap",
            ItemBody::Unsupported(_) => "unsupported",
            ItemBody::Work(_) => "work",
        }
    }

    /// The content blocks of a message item.
    pub fn blocks(&self) -> Option<&Vec<Block>> {
        match self {
            ItemBody::UserMessage(m) => Some(&m.blocks),
            ItemBody::AssistantMessage(m) => Some(&m.blocks),
            _ => None,
        }
    }

    pub(crate) fn blocks_mut(&mut self) -> Option<&mut Vec<Block>> {
        match self {
            ItemBody::UserMessage(m) => Some(&mut m.blocks),
            ItemBody::AssistantMessage(m) => Some(&mut m.blocks),
            _ => None,
        }
    }
}

/// What the user (or something on the user's behalf) put into the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserMessage {
    pub blocks: Vec<Block>,
    /// How it reached the agent, when the record says (queued, steered).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Delivery>,
    /// The Yahui command that sent it, only when the source can prove it
    /// (never from matching text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<CommandId>,
}

open_enum! {
    pub enum MessagePhase {
        /// Work-in-progress text between tool calls.
        Commentary => "commentary",
        Answer => "answer",
    }
}

open_enum! {
    /// How an answer ended when it did not end normally.
    pub enum MessageEnding {
        Stopped => "stopped",
        MaxTokens => "max_tokens",
        Refusal => "refusal",
        /// A later answer replaced it.
        Superseded => "superseded",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub blocks: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<MessagePhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending: Option<MessageEnding>,
    /// Still arriving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
    /// A sub-agent wrote it (shown inline in the parent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<AgentRef>,
    /// The agent's own record marks it as the turn's final answer (Codex
    /// `final_answer`, Claude Code `end_turn`, opencode and pi `stop`), not
    /// inferred from what follows it: the turn's reply even when later
    /// records of the turn (a background command ending) come after it.
    #[serde(default, rename = "final", skip_serializing_if = "Option::is_none")]
    pub final_answer: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningVisibility {
    /// The text as written.
    Full,
    /// The source's own summary.
    Summary,
    /// Present but withheld by the provider; no text.
    Redacted,
    /// Present but encrypted; no text ever sent.
    Encrypted,
    /// Only a token count is known.
    CountOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reasoning {
    pub visibility: ReasoningVisibility,
    /// Absent unless `full` or `summary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
}

open_enum! {
    pub enum CompactionState {
        Running => "running",
        Completed => "completed",
        Failed => "failed",
    }
}

/// One compaction boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    pub state: CompactionState,
    /// "auto", "manual" or the source's word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_after: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub while_idle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Body>,
    /// History before the boundary (a different file or page), when separate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<HistoryCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEcho {
    /// "/model", "!" for a shell escape.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Body>,
}

open_enum! {
    pub enum HookOutcome {
        Running => "running",
        Passed => "passed",
        /// Blocked a tool or the end of the turn.
        Blocked => "blocked",
        Failed => "failed",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRun {
    pub outcome: HookOutcome,
    /// The hook event ("PreToolUse", "Stop").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Body>,
    /// The tool call it ran for or blocked; for a Stop hook that sent the
    /// agent back to work, the answer it stopped after (no longer `final`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<ItemId>,
}

open_enum! {
    pub enum ChangedBy {
        User => "user",
        Agent => "agent",
        /// The agent fell back (overload, refusal, policy).
        Fallback => "fallback",
    }
}

/// A recorded change of model, effort, mode or another setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigChange {
    pub category: SettingCategory,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<ChangedBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

open_enum! {
    /// Notice severity as the source gives it.
    pub enum NoticeLevel {
        Info => "info",
        Warning => "warning",
        Error => "error",
    }
}

/// A system notice: harness information, warnings, errors that did not end a
/// turn, retries and limits recorded in history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<NoticeLevel>,
    /// Where it came from, in the source's words ("Scheduled · nightly").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
    /// Retry counters, only when the source gives them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<Timestamp>,
    /// Live only: the record will not have it; gone after a reload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ephemeral: Option<bool>,
}

/// The agent's own "while you were away" summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recap {
    pub body: Body,
}

open_enum! {
    pub enum SideQuestionState {
        /// Asked, the answer still being written.
        Running => "running",
        Completed => "completed",
        Failed => "failed",
        /// The source cannot tell how it ended.
        Indeterminate => "unknown",
    }
}

/// A side question: one the user asked beside the conversation (`/btw`, an
/// aside typed while a form waits) and its answer. It is in no turn: it does
/// not start, end or change one, is never a turn's reply, and a request
/// waiting when it was asked stays waiting. Its `position` places it after
/// the item that was last when it was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideQuestion {
    pub state: SideQuestionState,
    /// The user's words; absent when the source does not have them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Body>,
    /// Absent until it is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Body>,
    /// When it was asked, when the source says (`created_at` is when it was
    /// recorded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<Timestamp>,
}

open_enum! {
    pub enum PeerState {
        Held => "held",
        Released => "released",
        Delivered => "delivered",
        Expired => "expired",
    }
}

/// A message from another session (never drawn as the user's own).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerMessage {
    pub state: PeerState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Whom it was sent to, in the agent's words (an agent path, a name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The agent's word for the kind of message ("MESSAGE", "NEW_TASK",
    /// "FINAL_ANSWER"), kept as given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_type: Option<String>,
    /// The payload is recorded encrypted: `body` holds only what is
    /// readable (or nothing), never a guess of the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<bool>,
    /// The sub-agent task the message is from or to (a child handing its
    /// result to its parent, a parent's message to a child), when the
    /// source can tell: the message opens that task's child conversation
    /// like its launch call does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
}

/// A background task or sub-agent finished (or was launched) as the record
/// tells it; links to the launching call. A sub-agent's interim report (its
/// turn ended, it waits on its own background work) is a notice with
/// `state: waiting_background`, not `completed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskNotice {
    pub task_id: TaskId,
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_by: Option<ItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Body>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestRecord {
    pub request_kind: RequestKind,
    pub decision: Decision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

open_enum! {
    pub enum BoundaryReason {
        /// The view starts a new binding (agent restarted).
        SessionChanged => "session_changed",
        /// `/clear` recorded in the same file.
        Cleared => "cleared",
        /// Turns rolled back in the terminal.
        RolledBack => "rolled_back",
        /// The source re-read the history from scratch.
        HistoryReloaded => "history_reloaded",
        Resumed => "resumed",
        Forked => "forked",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Boundary {
    pub reason: BoundaryReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns_hidden: Option<u32>,
}

open_enum! {
    pub enum GapReason {
        /// Records that cannot be parsed.
        Unreadable => "unreadable",
        /// A file range or file is missing.
        Missing => "missing",
        /// Still being written or synced.
        Syncing => "syncing",
    }
}

/// Records that exist but cannot be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub reason: GapReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
}

/// A run of work in a surface view: consecutive tool calls, thinking and
/// messages between agents of one turn, with nothing else of the
/// conversation between them, which the view does not carry one by one
/// (docs/03-agents/03.03 §8). The item's `id` is derived from its first
/// member, `position` and `created_at` are the first member's, `turn_id`
/// the turn's, `revision` the highest of its members' (it moves whenever a
/// member changes). `agent.items` reads the members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkRun {
    /// The position of the run's last member.
    pub last_position: Position,
    /// Tool calls in the run.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tool_calls: u32,
    /// Thinking items in the run.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reasoning: u32,
    /// Messages between agents in the run.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub messages: u32,
    /// Over the run's edits, counted as `TurnSummary` counts a turn's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_changed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_lines: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_lines: Option<u32>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// An agent record of a kind the source does not map (a newer agent version,
/// an extension message). Rendered as the generic fallback: label, size, and
/// a bounded, masked, read-only preview. Encrypted or signed content never
/// has a preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsupported {
    /// The record's own type name, opaque ("custom:deploy-status").
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// At most 6 lines and 2 KiB; see [`super::content::fallback_preview`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<bool>,
}
