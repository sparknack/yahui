//! Requests to the user: one family with a kind. A request exists in the live
//! state exactly while the agent asks; its ending is read from the record
//! (a tool call's `decision`, a question's answers, or a `request_record`
//! item). Options come from the source, in its order; nothing is added.

use super::content::Body;
use super::session::{AgentRef, UnavailableReason};
use super::{ItemId, OptionId, QuestionId, RequestId, Timestamp};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

open_enum! {
    /// What the agent asks for.
    pub enum RequestKind {
        /// Run a tool or action.
        Permission => "permission",
        /// One or more structured questions.
        Question => "question",
        /// Approve a written plan before acting.
        PlanApproval => "plan_approval",
        /// A typed form (MCP elicitation, host dialog).
        Form => "form",
        /// Finish something in a browser.
        Url => "url",
        /// An automatic reviewer blocked an action.
        AutoReview => "auto_review",
        /// A message from another session held for approval.
        PeerMessage => "peer_message",
        /// Choose a sign-in method (ACP `authMethods`).
        SignIn => "sign_in",
        /// Leave a mode the agent is in (omp "Exit plan mode?").
        ModeExit => "mode_exit",
        /// The agent asks to trust what it would otherwise not load or run:
        /// the folder it started in (its files and settings), or hooks
        /// (commands it runs outside its sandbox). A launch's ask
        /// (`Terminal.launch`) or a conversation's request.
        Trust => "trust",
        /// Accept the mode `agent.launch`'s `yolo` started the agent in,
        /// where the agent asks first (a launch's ask).
        YoloConfirm => "yolo_confirm",
        /// A dialog the source shows but does not know (answered in the
        /// terminal).
        Other => "other",
    }
}

open_enum! {
    /// What choosing an option means. ACP's four permission kinds plus the
    /// form and question answers. Unknown kinds are drawn as neutral buttons.
    pub enum OptionKind {
        AllowOnce => "allow_once",
        AllowAlways => "allow_always",
        RejectOnce => "reject_once",
        RejectAlways => "reject_always",
        Submit => "submit",
        Skip => "skip",
        Decline => "decline",
        Cancel => "cancel",
        Other => "other",
        /// Choosing it shows another view of the same dialog (Codex's
        /// "Review hooks", a row of its hooks list, another hook of an
        /// event). It grants and refuses nothing.
        Open => "open",
    }
}

open_enum! {
    /// What an answer to a request names (`Request.answer_by`).
    pub enum AnswerBy {
        /// One of `options`: `RequestAnswer.option_id` (with `text` for an
        /// option that takes text). A single question's choices are among
        /// `options`.
        Option => "option",
        /// Every question of `questions` in one action:
        /// `RequestAnswer.answers` holds one entry per question (its
        /// `question_id`, the ids of the options chosen: one, or several
        /// where the question is `multi_select`; and `text` where the
        /// question `allows_text` and the request `types_text`), and
        /// `option_id` is the request's `submit` option. Another option of
        /// the request (kind `decline`: Claude Code's "Chat about this")
        /// is answered alone, with no `answers`.
        Questions => "questions",
    }
}

/// One option exactly as the source's dialog offers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestOption {
    pub id: OptionId,
    pub label: String,
    pub kind: OptionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The option takes text (a reason, feedback, a typed answer). Absent:
    /// it does not. The answer carries the text where the request
    /// `types_text`; otherwise the option is answered in the terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes_text: Option<bool>,
    /// Scope of an "always" option in the source's words ("This project").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The rule text the option saves, when the source shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

open_enum! {
    /// Value type of a question that takes typed input.
    pub enum ValueType {
        Text => "text",
        Number => "number",
        Integer => "integer",
        Boolean => "boolean",
    }
}

/// One choice of a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub id: OptionId,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Code or markdown shown beside the list when selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Body>,
}

/// One question of a question or form request (also used in the record).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: QuestionId,
    pub text: String,
    /// Short tab label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<QuestionOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_select: Option<bool>,
    /// Free text is accepted ("Other", or a text field). With
    /// `multi_select` the text is one more choice beside the options chosen
    /// (Claude Code's write-in row is ticked when it holds text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_text: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_type: Option<ValueType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
}

/// What the request is about, as far as the source shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestSubject {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// Unified diff of the proposed change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Body>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The plan document of a plan approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Body>,
    /// Risk level in the source's words (auto-review).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
    /// A device code to type in the browser (sign-in, URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// A pending request. Present in `LiveState.requests` only while the agent
/// asks; it never carries a resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: RequestId,
    pub kind: RequestKind,
    /// Kicker line in the source's words ("Bash", "Plan").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The agent's explanation or question text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Body>,
    /// The tool call this request is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call: Option<ItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<RequestSubject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<RequestOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
    /// How an answer names its choice. Absent: `option`. `questions`: the
    /// dialog asks every question of `questions` at once and takes them
    /// together (the question forms of Claude Code, agy, Codex, opencode and
    /// omp); `options` then holds the `submit` option and the form's option
    /// that ends it without the answers, if it has one (`decline`, `cancel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_by: Option<AnswerBy>,
    /// `true`: the source types an answer's free text into the agent's
    /// dialog (`RequestAnswer.text` for an option that `takes_text`,
    /// `AnswerItem.text` for a question that `allows_text`). Absent: such an
    /// answer is given in the terminal (refused `text_unsupported`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types_text: Option<bool>,
    /// Set when a sub-agent or task raised it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester: Option<AgentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<Timestamp>,
    /// Only when the source gives one; then `default_option` is what happens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_option: Option<OptionId>,
    /// `false`: the agent keeps working while it waits (async question).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking: Option<bool>,
    /// Why this request cannot be answered from Yahui (e.g. the dialog on the
    /// terminal screen cannot be read). Absent: answerable when the binding's
    /// capabilities include `request.answer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<UnavailableReason>,
    /// With `unavailable: answer_in_terminal`: why, in Yahui's words
    /// (`multiple_questions`, `multi_select`, `question_not_in_record`,
    /// `unknown_dialog`, `selection_unreadable`, `no_options`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_detail: Option<String>,
}

impl Request {
    pub fn option(&self, id: &str) -> Option<&RequestOption> {
        self.options.iter().find(|o| o.id.as_str() == id)
    }
}

open_enum! {
    /// How a request ended, as read from the record. Who answered and where
    /// is never part of it.
    pub enum RequestOutcome {
        Allowed => "allowed",
        Denied => "denied",
        Answered => "answered",
        Skipped => "skipped",
        Declined => "declined",
        Cancelled => "cancelled",
        Replaced => "replaced",
        TimedOut => "timed_out",
        AutoSelected => "auto_selected",
        /// Answered by the next message (async question).
        AnsweredWithMessage => "answered_with_message",
        /// Finished in the browser (URL request).
        Completed => "completed",
        Expired => "expired",
    }
}

/// A recorded decision with the chosen option's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub outcome: RequestOutcome,
    /// The option as the record names it ("Allowed once", "accept edits").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Text the user gave with the answer (reason, feedback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One answer as the record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedAnswer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<QuestionId>,
    /// The question text, when the record keys answers by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// Chosen labels and free text, in order. A secret answer is never sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
}
