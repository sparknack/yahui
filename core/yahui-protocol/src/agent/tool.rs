//! Tool calls: one item per call, revised in place from preparing to its
//! ending. Typed display data exists for the families the design gives a
//! view of their own; every other tool is the generic row (name as given,
//! one-line summary, input and output by reference).

use super::content::{Body, ContentRef, MediaBlock};
use super::live::PlanEntry;
use super::request::{Decision, Question, RecordedAnswer};
use super::session::AgentRef;
use super::{TaskId, Timestamp};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

open_enum! {
    /// The kind mark of a tool row (ACP `ToolKind` plus agent, plan, mcp).
    pub enum ToolKind {
        Read => "read",
        Edit => "edit",
        Delete => "delete",
        Move => "move",
        Search => "search",
        Execute => "execute",
        Fetch => "fetch",
        Think => "think",
        Agent => "agent",
        Plan => "plan",
        Mcp => "mcp",
        Other => "other",
    }
}

open_enum! {
    /// Where a call is in its life. Agent words that do not map are kept and
    /// shown as given.
    pub enum ToolState {
        /// Arguments still arriving.
        Preparing => "preparing",
        Running => "running",
        Succeeded => "succeeded",
        Failed => "failed",
        /// The user denied it.
        Rejected => "rejected",
        /// The turn was stopped while it ran.
        Interrupted => "interrupted",
        /// The agent cancelled it itself.
        Cancelled => "cancelled",
        /// The record does not say how it ended.
        Indeterminate => "unknown",
    }
}

impl ToolState {
    pub fn is_final(&self) -> bool {
        !matches!(
            self,
            ToolState::Preparing
                | ToolState::Running
                | ToolState::Indeterminate
                | ToolState::Unknown(_)
        )
    }
}

/// A place the call touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

open_enum! {
    pub enum FileOp {
        Add => "add",
        Modify => "modify",
        Delete => "delete",
        Move => "move",
    }
}

/// One file of an edit, write or patch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub op: FileOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// Unified diff of this file, when the source gives one or it was computed
    /// by the source from the record's old and new text. A hunk header without
    /// line numbers (`@@`, `@@ <context>`) says the record does not give where
    /// the hunk is in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Body>,
}

open_enum! {
    pub enum ReadMedia {
        Text => "text",
        Image => "image",
        Pdf => "pdf",
        Notebook => "notebook",
        Directory => "directory",
    }
}

open_enum! {
    pub enum SearchMode {
        /// Matching lines.
        Content => "content",
        /// Matching file names (glob, list).
        Files => "files",
        Count => "count",
        Semantic => "semantic",
    }
}

/// One search hit; `hits` of [`ToolDisplay::Search`] is a JSON array of these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

open_enum! {
    pub enum WebOp {
        Fetch => "fetch",
        Search => "search",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebResult {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Typed display data of the tool families with their own view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolDisplay {
    /// A command run as a tool (tool terminal).
    Shell {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i64>,
        /// Launched in the background; the task is in `LiveState.tasks`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<TaskId>,
    },
    /// File edits, writes and patches.
    Diff { files: Vec<FileChange> },
    Read {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_line: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_line: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_lines: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<ReadMedia>,
        /// Directory reads: number of entries.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entries: Option<u32>,
    },
    /// Content search, glob, list, semantic search.
    Search {
        mode: SearchMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matches: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<u64>,
        /// The source's own limit cut the results.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        truncated: Option<bool>,
        /// JSON array of [`SearchHit`], fetched on expand.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hits: Option<ContentRef>,
    },
    /// Web fetch and web search.
    Web {
        op: WebOp,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status_code: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
        /// Bounded (at most 20) result links.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        results: Vec<WebResult>,
    },
    /// A todo or plan-list tool; the list it wrote (the live plan is in
    /// `LiveState.plan`).
    Todo {
        entries: Vec<PlanEntry>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explanation: Option<String>,
    },
    /// A sub-agent or background agent launch; the task is in
    /// `LiveState.tasks` and its transcript is a child conversation.
    Task {
        task_id: TaskId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background: Option<bool>,
    },
    /// A question tool: the questions and, once recorded, the answers.
    Question {
        questions: Vec<Question>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        answers: Vec<RecordedAnswer>,
    },
    /// A plan document (plan item, plan-mode exit) and its approval.
    Plan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Body>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edited_by_user: Option<bool>,
    },
    /// An MCP tool or resource call.
    Mcp {
        server: String,
        tool: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource_uri: Option<String>,
    },
    /// A skill the agent loaded (its instructions taken into the
    /// conversation): the skill's name and the arguments it was given.
    Skill {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<String>,
    },
}

/// One tool call: the call and its result merged by `call_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// The source's call id.
    pub call_id: String,
    /// The tool name exactly as the agent gives it.
    pub name: String,
    /// `tool_kind` on the wire (`kind` is the item's discriminator).
    #[serde(rename = "tool_kind")]
    pub kind: ToolKind,
    pub state: ToolState,
    /// Human title from the source (ACP `title`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The most useful argument on one line (path, pattern, command).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The recorded answer to a permission request about this call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// Raw input (JSON text), fetched on expand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Body>,
    /// Result text, fetched on expand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Body>,
    /// Images the result returned, in record order (`output` keeps the
    /// text; the order of text and images inside one result is not kept).
    /// Each is read like a message's image block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<MediaBlock>,
    /// First line of the error of a failed call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The agent pruned the output from its context; it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_cleared: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<ToolDisplay>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<Location>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// A sub-agent ran this call (it appears in the parent view).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester: Option<AgentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
}

impl ToolCall {
    /// Leaves out every body of the call (its head, `Item::to_head`):
    /// input, output, images, and in the display a diff's text, search
    /// hits, a plan document and question option previews.
    pub fn strip_bodies(&mut self) {
        self.input = None;
        self.output = None;
        self.images.clear();
        match &mut self.display {
            Some(ToolDisplay::Diff { files }) => files.iter_mut().for_each(|f| f.diff = None),
            Some(ToolDisplay::Search { hits, .. }) => *hits = None,
            Some(ToolDisplay::Plan { body, .. }) => *body = None,
            Some(ToolDisplay::Question { questions, .. }) => {
                questions.iter_mut().flat_map(|q| q.options.iter_mut()).for_each(|o| o.preview = None)
            }
            _ => {}
        }
    }
}
