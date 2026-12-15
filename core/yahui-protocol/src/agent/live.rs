//! What the agent is doing now. The live state is a complete replacement on
//! every change: it is the agent's current state as the source reads it
//! (records, terminal status, screen), never what Yahui remembers.

use super::content::{Body, ContentRef};
use super::request::Request;
use super::session::AgentRef;
use super::{ItemId, TaskId, Timestamp, TurnId};
use crate::catalog::{Freshness, StatusSource};
use crate::ids::{CommandId, ConversationId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

open_enum! {
    pub enum ActivityState {
        Idle => "idle",
        Working => "working",
        /// Waiting for the user (a request is pending).
        Waiting => "waiting",
        Compacting => "compacting",
        Starting => "starting",
        /// The agent process has ended.
        Exited => "exited",
        Indeterminate => "unknown",
    }
}

/// What the agent's main session is doing. It never describes its tasks:
/// `working` only while the main session runs a turn, whatever sub-agents
/// or background work still run (those are `LiveState::tasks`). Clients
/// decide Stop by the `agent.interrupt` capability, not by this state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub state: ActivityState,
    /// The source's own label ("Bash go test", "Thinking").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// When the current state began, when the source knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    pub observed_at: Timestamp,
    pub freshness: Freshness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<StatusSource>,
}

open_enum! {
    pub enum Delivery {
        /// Waits for the current turn to end.
        Queued => "queued",
        /// Inserted into the running turn.
        Steer => "steer",
    }
}

/// One message in the agent's own queue, as observed now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub id: String,
    pub text: Body,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Delivery>,
    /// The Yahui command that put it there, when the source can prove it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<CommandId>,
}

open_enum! {
    pub enum PlanStatus {
        Pending => "pending",
        InProgress => "in_progress",
        Completed => "completed",
        Blocked => "blocked",
        Cancelled => "cancelled",
        Skipped => "skipped",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEntry {
    pub content: String,
    pub status: PlanStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// "high", "medium", "low" or the source's word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// The in-progress wording ("Editing pages.go").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

open_enum! {
    pub enum PlanKind {
        /// A full list replaced on every update (todo tools, ACP plan).
        Todo => "todo",
        /// Items created and updated one at a time (task tools).
        Tasks => "tasks",
    }
}

/// The agent's current step list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub kind: PlanKind,
    pub entries: Vec<PlanEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
    /// The tool call that last changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_item: Option<ItemId>,
}

open_enum! {
    pub enum TaskKind {
        Subagent => "subagent",
        BackgroundAgent => "background_agent",
        BackgroundShell => "background_shell",
        Monitor => "monitor",
        Workflow => "workflow",
    }
}

open_enum! {
    /// A task's state. Three groups (03.03 §7.1): final (`is_final`:
    /// `ended` included), waiting on background work (`waiting_background`:
    /// neither running nor final), and running (every other word, `unknown`
    /// and words this version does not know included).
    pub enum TaskState {
        Pending => "pending",
        Running => "running",
        /// Waiting for the user (one of its requests is pending).
        Waiting => "waiting",
        /// A sub-agent's own turn has ended, and it said it waits on
        /// background work it started (Claude Code's interim report). Not
        /// counted as running: the work it waits on is listed as tasks of
        /// its own. It stays so until it runs again, reports its end, or
        /// ends with its process; no clock ends it.
        WaitingBackground => "waiting_background",
        Completed => "completed",
        Failed => "failed",
        Stopped => "stopped",
        Interrupted => "interrupted",
        /// The run is over, and the record does not say how it ended (03.03
        /// §7.1): a record only an end writes shows the end, and no outcome
        /// is stated. Final, in the finished group.
        Ended => "ended",
        Indeterminate => "unknown",
    }
}

impl TaskState {
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            TaskState::Completed
                | TaskState::Failed
                | TaskState::Stopped
                | TaskState::Interrupted
                | TaskState::Ended
        )
    }

    /// Whether it counts as running ("M running"): neither final nor
    /// `waiting_background`. An unknown word counts as running.
    pub fn is_running(&self) -> bool {
        !self.is_final() && *self != TaskState::WaitingBackground
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskProgress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// What it is doing now, in the source's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

/// A sub-agent, background agent, background shell, monitor or workflow.
/// One representation for all: a launch item in the parent timeline
/// (`launched_by`) and, for agents, a read-only child conversation. Which
/// kinds an agent lists is the agent's (03.04). A task with no recorded
/// end ends with its owner (`parent_task_id`), with the agent's process,
/// or, a background shell, when the agent says none runs (03.03 §7.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub kind: TaskKind,
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The tool call in the parent timeline that started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launched_by: Option<ItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<TaskId>,
    /// Its own timeline, read with `agent.watch`; always read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_conversation: Option<ConversationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<TaskProgress>,
    /// What it handed back, when finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Body>,
    /// Its output file (background shells), fetched on demand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<ContentRef>,
    /// The last event of a monitor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event: Option<String>,
}

open_enum! {
    pub enum GoalStatus {
        Active => "active",
        Paused => "paused",
        Blocked => "blocked",
        Met => "met",
        Failed => "failed",
        /// The goal's token budget ran out (Codex `budget_limited`): stopped, not met.
        BudgetLimited => "budget_limited",
        /// The account's usage limit stopped it (Codex `usage_limited`): stopped, not met.
        UsageLimited => "usage_limited",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub status: GoalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_used_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_at: Option<Timestamp>,
}

open_enum! {
    pub enum ScheduleKind {
        Wakeup => "wakeup",
        Cron => "cron",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub kind: ScheduleKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<bool>,
    /// The raw schedule ("0 3 * * *").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
}

open_enum! {
    /// Whether an agent that can go on by itself after a usage limit will.
    pub enum AutoContinue {
        /// The agent said it will continue by itself (at `continues_at`).
        /// It stays so past `continues_at` until the agent goes on or says
        /// otherwise: "about to continue" is this state once `continues_at`
        /// has passed, not a value of its own.
        Scheduled => "scheduled",
        /// The agent said it will no longer continue by itself.
        Cancelled => "cancelled",
        /// The limit has reset, and the agent continues only when the user
        /// tells it to.
        AwaitingUser => "awaiting_user",
        /// The agent can continue by itself, but has said nothing about
        /// whether it will this time.
        Indeterminate => "unknown",
    }
}

/// A usage limit the agent is blocked on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitState {
    /// The source's window name ("five_hour").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// When the limit resets. With `auto_continue: awaiting_user` it has
    /// passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<Timestamp>,
    /// The agent will continue by itself at this time. Present only with
    /// `auto_continue: scheduled` (and then only when the agent names the
    /// time). Once it has passed, the agent is about to continue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continues_at: Option<Timestamp>,
    /// Whether the agent will go on by itself once the limit allows.
    /// Absent: the agent never does (the user sends the next message once
    /// it resets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_continue: Option<AutoContinue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The source's word for the kind of limit, verbatim (Codex
    /// `rate_limit_reached_type`). Not drawn: for logs and later use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_type: Option<String>,
}

/// The agent is retrying a failed model request by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

open_enum! {
    /// Where the agent's own sign-in stands, when it needs the user.
    pub enum AuthStatus {
        /// The agent says it is signed out or its login expired: it takes
        /// no message until the user signs in, in its terminal.
        SignedOut => "signed_out",
        /// The agent's own sign-in flow is running in its terminal.
        SigningIn => "signing_in",
    }
}

/// The agent needs the user to sign in to its own account (not Yahui's
/// pairing). Yahui never handles credentials, accounts or plans: the user
/// signs in in the agent's terminal, with the agent's own flow. While it is
/// present, the typed intents are unavailable with `signed_out` (03.03
/// §7.3). Absent from the live state: nothing to do (signed in, or not
/// known).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthState {
    pub state: AuthStatus,
    /// The agent's own words, one line, bounded ("Login expired · Please
    /// run /login").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Reserved (not filled, not shown yet): a sign-in page the agent's
    /// flow shows, for an "Open link" action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Reserved (not filled, not shown yet): a one-time code the agent's
    /// flow shows, for a "Copy code" action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// The current state of a bound agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveState {
    pub activity: Activity,
    /// Pending requests, oldest first, including those raised by children.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Request>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<QueueEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    /// Tasks still running, and finished ones until the agent drops them.
    /// They never make `activity` working.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<Task>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<Goal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<Schedule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<LimitState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<RetryState>,
    /// Settings as the agent shows them now (its status line), for an agent
    /// whose record writes a change only later (Codex writes a new effort at
    /// the next turn). Absent: the record's `info.settings` is current.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<super::Setting>,
    /// The agent needs the user to sign in (its own account). Absent:
    /// nothing to do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthState>,
}

impl LiveState {
    pub fn request(&self, id: &str) -> Option<&Request> {
        self.requests.iter().find(|r| r.id.as_str() == id)
    }

    pub fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id.as_str() == id)
    }

    /// The pending request about a tool call ("Needs approval" on its row).
    pub fn request_for_tool(&self, item: &str) -> Option<&Request> {
        self.requests
            .iter()
            .find(|r| r.tool_call.as_ref().map(|i| i.as_str()) == Some(item))
    }

    /// Pending requests raised by one task (its row turns amber).
    pub fn requests_of_task<'a>(&'a self, task: &'a str) -> impl Iterator<Item = &'a Request> {
        self.requests.iter().filter(move |r| {
            r.requester
                .as_ref()
                .and_then(|a| a.task_id.as_ref())
                .map(|t| t.as_str())
                == Some(task)
        })
    }
}
