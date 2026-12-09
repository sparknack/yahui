//! Turns: a source-derived grouping of items from what started the agent to
//! where it stopped. Few agents store turn ids; the source derives turns from
//! the records and states only what they prove.

use super::content::Body;
use super::session::Usage;
use super::{ItemId, TaskId, Timestamp, TurnId};
use crate::ids::{Position, Revision};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

open_enum! {
    /// What started a turn.
    pub enum TurnOriginKind {
        /// A prompt the user typed (here, in the terminal, or elsewhere).
        Prompt => "prompt",
        /// A queued message delivered when the previous turn ended.
        Queued => "queued",
        BackgroundTask => "background_task",
        Schedule => "schedule",
        /// A message from another session.
        Peer => "peer",
        Hook => "hook",
        Goal => "goal",
        /// The agent continued by itself after a usage limit reset.
        LimitReset => "limit_reset",
        /// A shell command the user ran in the agent (`!`): the turn holds
        /// that command and no model call.
        Shell => "shell",
        Indeterminate => "unknown",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnOrigin {
    pub kind: TurnOriginKind,
    /// The prompt (or peer message, task notice) item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// The source's words ("nightly-review").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnState {
    Running,
    Ended,
    /// The records do not show whether it ended.
    Unknown,
}

open_enum! {
    pub enum TurnOutcome {
        Completed => "completed",
        /// Stopped by the user.
        Interrupted => "interrupted",
        Failed => "failed",
        /// Cut off at the output limit.
        Truncated => "truncated",
        /// The model declined.
        Refused => "refused",
        /// Replaced by a new prompt.
        Replaced => "replaced",
        BudgetLimited => "budget_limited",
    }
}

open_enum! {
    /// The error category of a failed turn (the client owns the wording).
    pub enum ErrorCategory {
        Transient => "transient",
        RateLimit => "rate_limit",
        UsageLimit => "usage_limit",
        ContextTooLong => "context_too_long",
        CompactionFailed => "compaction_failed",
        Auth => "auth",
        Policy => "policy",
        InvalidRequest => "invalid_request",
        Provider => "provider",
        Indeterminate => "unknown",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnError {
    pub category: ErrorCategory,
    /// The source's code ("overloaded", "usage_limit_exceeded").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The raw message, bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Body>,
    /// Only when the source says whether retrying can help.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<Timestamp>,
}

/// Counts over the turn's records, computed by the source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_changed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_lines: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_lines: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub id: TurnId,
    /// Position of its first item.
    pub position: Position,
    pub revision: Revision,
    pub state: TurnState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<TurnOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TurnOutcome>,
    /// The source's raw end word ("end_turn", "aborted"), for the tooltip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<TurnError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    /// The agent's own duration, only when it records one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<TurnSummary>,
}
