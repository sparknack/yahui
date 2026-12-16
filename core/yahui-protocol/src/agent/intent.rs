//! Client intents. They travel as `command.submit` (kind + input) so that
//! they get the source's command journal: dedupe by command id, a record
//! readable through `command.get`, and `outcome_unknown` that is never
//! resent. Fetching content and paging history are reads, not intents.

use super::live::Delivery;
use super::{AttachmentId, BindingToken, OptionId, QuestionId, RequestId};
use crate::command::{CommandSubmitParams, CommandTarget, Preconditions};
use crate::ids::{CommandId, ConversationId, MachineId, TerminalId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROMPT_SUBMIT: &str = "prompt.submit";
pub const AGENT_INTERRUPT: &str = "agent.interrupt";
/// Send the messages the agent holds before its turn ends (the agent's
/// own steer gesture: agy at the turn's next opening, Claude Code at once).
pub const AGENT_STEER: &str = "agent.steer";
/// Take a message the agent holds back out of its queue, to edit it (the
/// agent's own gesture; the terminal's input box is cleared after).
pub const AGENT_EDIT_QUEUED: &str = "agent.edit_queued";
pub const REQUEST_ANSWER: &str = "request.answer";
/// Ask the agent which session takes typed input now, and bind the chat to
/// it ([`VerifySession`]). Offered while the bound process holds another
/// session besides the bound one (`session_moved`, `session_unclear`), for
/// an agent that names its session on its screen (Codex: `/status`).
pub const AGENT_VERIFY_SESSION: &str = "agent.verify_session";
/// Change the conversation's model or effort (for as long as
/// `SettingChoices.scope` says).
pub const SETTING_SET: &str = "setting.set";

/// The largest prompt text the source delivers, in UTF-8 bytes (after line
/// endings are normalised). Larger text is refused (`text_too_large`), never
/// cut.
pub const PROMPT_MAX_BYTES: usize = 64 * 1024;

/// The key of a refused intent's reason in `Command.error.details`.
pub const REFUSAL_REASON: &str = "reason";

/// The key in an `outcome_unknown` command's `error.details` that says the
/// text was typed into the agent's input box and not submitted (`true`).
pub const TYPED: &str = "typed";

/// The key of a refusal's `error.details` that says the message may be sent
/// anyway (`true`; absent: it may not): Yahui held it back on its own
/// reading of the screen or the agent's state, and could still paste the
/// text and press the submit key. The client offers "Send anyway", which
/// sends the same message again with `force` ([`PromptSubmit::force`],
/// `LaunchSend.force`). Set only on refusals of a message (`prompt.submit`,
/// `launch.send`), for the reasons of [`super::UnavailableReason::overridable`].
pub const REFUSAL_OVERRIDABLE: &str = "overridable";

/// The key of a refusal's `error.details` that describes a screen the
/// agent's reader did not recognise ([`ScreenDiagnosis`]): present with
/// `screen_unknown`.
pub const REFUSAL_DIAGNOSIS: &str = "diagnosis";

/// What a screen the agent's reader did not recognise (or whose input box
/// it could not read) looked like, without any of its text, and the agent's
/// version: enough to tell what changed in a new version of the agent
/// ("Codex 0.174 isn't supported yet"). Carried by a `screen_unknown`
/// refusal (`error.details.diagnosis`) and by a launch that needs the
/// terminal for `screen_unknown`. Shown in the refusal's details; never
/// parsed by clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenDiagnosis {
    /// The bottom rows of the screen as structure, top to bottom, separated
    /// by ` / `: what each row is (`rule`, `prompt`, `text`, `status`,
    /// `hints`, `box`, `blank`) with the glyphs that mark structure (rule
    /// and border characters, the prompt mark) and its style (`bold`,
    /// `faint`, `inverse`, `coloured`), e.g. `rule(─,full) / prompt(›,bold,
    /// faint text) / rule(─,full) / status(coloured) / hints`. Never a
    /// letter, digit or word from the screen. At most 400 characters.
    pub screen_shape: String,
    /// The agent's version as the source knows it (from its record or its
    /// launch); absent when it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
}

/// Whether a command kind is an agent intent.
pub fn is_intent_kind(kind: &str) -> bool {
    matches!(kind, PROMPT_SUBMIT | AGENT_INTERRUPT | REQUEST_ANSWER | SETTING_SET | AGENT_STEER | AGENT_EDIT_QUEUED | AGENT_VERIFY_SESSION)
}

/// Why a prompt's text was refused before anything was typed (the reason
/// word of a refusal, next to the capability reasons of
/// [`super::UnavailableReason`]). Yahui's vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextRefusal {
    /// Nothing but white space.
    EmptyText,
    /// Over [`PROMPT_MAX_BYTES`].
    TextTooLarge,
    /// A control character other than line feed and tab (escape sequences,
    /// carriage returns inside a line, C1 controls, DEL): typing it would
    /// press keys the user did not type.
    ControlCharacters,
    /// The text runs one of the agent's own commands that ends the agent
    /// process (`/quit`, `/exit`): nothing in Yahui ends the agent (00).
    /// Every other command is typed as written.
    ExitsAgent,
    /// Line breaks for an agent whose input does not take a paste whole.
    MultilineUnsupported,

    /// `delivery` cannot be chosen: a message typed while the agent works
    /// goes where the agent itself puts typed input.
    DeliveryUnsupported,
}

impl TextRefusal {
    pub fn word(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// What the journal says about one intent, in the client's terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
    /// Not final yet (`accepted`, `dispatching`).
    Pending,
    /// Delivered to the agent's terminal (the text pasted and submitted, the
    /// stop key pressed). Whether the agent took it is learned from its
    /// record and state, never from this.
    Delivered,
    /// Nothing was typed. `reason` is a capability reason
    /// ([`super::UnavailableReason`]), a text reason ([`TextRefusal`]) or,
    /// when the source gave none, the error code. `overridable`: the
    /// message may be sent anyway with `force` (`error.details.overridable`,
    /// [`REFUSAL_OVERRIDABLE`]); `diagnosis`: what an unrecognised screen
    /// looked like (`error.details.diagnosis`).
    Refused { reason: String, message: String, overridable: bool, diagnosis: Option<ScreenDiagnosis> },
    /// It may or may not have been typed. Never resent; stays until the user
    /// resolves it (`command.resolve`). `typed`: the text was typed and the
    /// submit key not pressed (`error.details.typed`, 03.03 §7.3): it waits
    /// in the agent's input box.
    Unknown { resolved: bool, typed: bool },
}

impl Receipt {
    pub fn of(c: &crate::command::Command) -> Receipt {
        use crate::command::CommandState as S;
        match &c.state {
            S::Submitted => Receipt::Delivered,
            S::OutcomeUnknown => Receipt::Unknown {
                resolved: c.resolved_at.is_some(),
                typed: c
                    .error
                    .as_ref()
                    .and_then(|e| e.details.as_ref())
                    .and_then(|d| d.get(TYPED))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            S::Failed => match &c.error {
                Some(e) => {
                    let d = e.details.as_ref();
                    Receipt::Refused {
                        reason: d
                            .and_then(|d| d.get(REFUSAL_REASON))
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| e.code.to_string()),
                        message: e.message.clone(),
                        overridable: d.and_then(|d| d.get(REFUSAL_OVERRIDABLE)).and_then(Value::as_bool).unwrap_or(false),
                        diagnosis: d
                            .and_then(|d| d.get(REFUSAL_DIAGNOSIS))
                            .and_then(|v| ScreenDiagnosis::deserialize(v).ok()),
                    }
                }
                None => Receipt::Refused { reason: "failed".to_owned(), message: String::new(), overridable: false, diagnosis: None },
            },
            _ => Receipt::Pending,
        }
    }

    /// One word: `pending`, `delivered`, `refused`, `unknown`.
    pub fn word(&self) -> &'static str {
        match self {
            Receipt::Pending => "pending",
            Receipt::Delivered => "delivered",
            Receipt::Refused { .. } => "refused",
            Receipt::Unknown { .. } => "unknown",
        }
    }
}

/// Send a prompt: typed into the agent's input the way a person pastes text
/// and presses Enter. While the agent works, the agent does with it what it
/// does with typed input (its own queue, or the running turn); the record
/// says which (`user_message.delivery`). `delivery` is refused for terminal
/// agents (`delivery_unsupported`). `attachments` are ids from the
/// attachment protocol (bound to this target and the sending device): their
/// paths are written into the text the agent receives, in the agent's own
/// syntax (`yahui_agents::input`); `text` may then be empty. Refusals:
/// `attachment_unknown`, `attachment_expired`, `attachment_incomplete`,
/// `too_many`, `not_supported` (docs/01-overview/01.07-attachments.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptSubmit {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Delivery>,
    /// Send anyway, by the user's explicit choice: the source skips its own
    /// screen and state gates (the reasons of
    /// [`super::UnavailableReason::overridable`]) and does the plain write,
    /// the text pasted and the submit key pressed, under the same write
    /// gate, journal and receipt as any send. A draft in the agent's input
    /// box is not cleared: the text is added to it. Every other check
    /// stands (binding, permission, text, attachments, write gate). Left
    /// out when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub force: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Stop: the agent's own stop, sent once (a key for a terminal agent, a
/// cancel for a protocol agent). Never ends the process.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interrupt {}

/// Steer: the agent's own gesture that sends the messages it holds while
/// it works (queued until the turn ends) before the turn ends instead:
/// agy's alt+m at the turn's next opening (every held message, as one;
/// the agent decides when its turn takes input), Claude Code's ctrl+enter
/// at once (every held message into the running turn). Offered as the
/// capability `agent.steer` only for an agent with such a gesture, under
/// the same conditions as `prompt.submit` while the agent works; the
/// source presses the key only when the screen shows a held message
/// (`nothing_held` otherwise). The held messages' state is
/// `live.queue[].delivery` and, for Yahui's own prompts, the outbox's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Steer {}

/// Edit a held message: the agent's own take-back gesture (agy: Up, which
/// puts every held message back into its input box), pressed once by the
/// source only where the screen shows `text` held over an empty input box
/// (`nothing_held` / `draft_present` otherwise); the source then checks
/// that the message left the queue and clears the box with the agent's
/// clear keys, so the terminal ends with an empty box. The texts come back
/// in [`EditQueuedResult`]; the client puts its own prompts' texts (and
/// their attachments) into the composer. Offered as `agent.edit_queued`
/// under `agent.steer`'s conditions, for an agent with such a gesture.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditQueued {
    /// The held message's text as Yahui sent it (or as `live.queue` shows it).
    pub text: String,
}

/// `Command.result` of `agent.edit_queued`: what left the agent's queue, in
/// the agent's order, as its screen showed them (the agent may give back
/// more than the one asked for: agy gives back all).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditQueuedResult {
    pub taken: Vec<String>,
}

/// Check the session: the agent's own command that names the session it
/// runs (Codex: `/status`, its Session tab), typed only where the screen
/// shows the agent's empty input box (a draft would take the command as
/// text: `draft_present`; a dialog `request_pending`, a menu `menu_open`,
/// anything else `screen_unknown`; nothing typed). The source reads the id
/// on the panel the command opened in the same terminal, closes the panel
/// with the agent's own key only while it still shows, and binds the
/// terminal to that session when it is exactly one of the sessions the
/// bound process holds and has a record: the conversation and binding
/// token change when it is not the bound one. The check stands while the
/// process holds the same sessions and no menu or picker has been seen in
/// the terminal since; then the binding is checked again as before.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifySession {}

open_enum! {
    pub enum VerifyOutcome {
        /// The terminal is bound to the session the agent named: the
        /// result's `conversation_id` and `binding_token`.
        Verified => "verified",
        /// The binding did not change; `reason` says why.
        NotVerified => "not_verified",
    }
}

open_enum! {
    /// Why a session check (keys were typed) bound nothing.
    pub enum NotVerifiedReason {
        /// The agent's panel did not show after its command, or went away
        /// before the id was read: nothing more was pressed (the command
        /// may have reached the agent as text; the terminal shows it).
        PanelNotSeen => "panel_not_seen",
        /// The panel showed but no whole session id could be read on it
        /// (a narrow pane cuts it, another tab): the panel was closed.
        SessionUnreadable => "session_unreadable",
        /// The id the agent named is not exactly one of the sessions the
        /// bound process holds with a record, or a panel-only check cannot
        /// confirm its record and unchanged process (`session_id` names it).
        NoMatch => "no_match",
    }
}

/// `Command.result` of `agent.verify_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifySessionResult {
    pub outcome: VerifyOutcome,
    /// `not_verified` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<NotVerifiedReason>,
    /// The session id the agent's panel named (absent when none was read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// `verified` only: the conversation the terminal is bound to now (the
    /// one the intent named, or the named session's) and its token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<ConversationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_token: Option<BindingToken>,
}

/// One question's answer: the ids of the options chosen (one; several
/// where the question is `multi_select`) and `text` (free text, where the
/// question `allows_text`): a single-choice question takes one option or
/// the text, a `multi_select` one any of its options and the text, at
/// least one of them. Text is refused `text_unsupported` where the request
/// does not have `types_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerItem {
    pub question_id: QuestionId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub option_ids: Vec<OptionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Answer a pending request with one of its options. For a terminal agent the
/// source reads the screen first and presses keys only if the dialog there is
/// this request. A request with `answer_by: questions` is answered with
/// `option_id` its `submit` option and one `answers` entry for every one of
/// its questions, or with another of its options and no `answers`; anything
/// else in `answers` (a question missing, twice or unknown, an option that
/// is not that question's, several options for a question that takes one,
/// an entry with neither options nor text) is refused `option_gone` before
/// any key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestAnswer {
    pub request_id: RequestId,
    pub option_id: OptionId,
    /// Only for an option with `takes_text` (typed where the request
    /// `types_text`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Question and form requests: one entry per answered question.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<AnswerItem>,
}

/// Change one setting of the conversation (model or effort) to one of the
/// values `agent.commands` lists with `switch: command`. The source types
/// the agent's own command or drives the agent's own picker with its keys,
/// never in a way that lasts longer than the choices' `scope` says, and
/// confirms the change from the record or the screen. A value the list does
/// not have is refused before anything is typed (`setting_value_unknown`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingSet {
    pub category: super::SettingCategory,
    pub value: String,
}

open_enum! {
    /// Why a `setting.set` that reached the agent changed nothing: the
    /// setting is what it was. A picker that was opened was closed again
    /// with the agent's own cancel key.
    pub enum SettingNotApplied {
        /// The agent's picker does not offer the value now (the list was
        /// read earlier, or the agent's configuration changed since).
        ValueNotOffered => "value_not_offered",
        /// The picker did not open, could not be read, or its selection did
        /// not land on the value after the keys.
        PickerUnreadable => "picker_unreadable",
        /// The agent answered its own command with a refusal (for example a
        /// value fixed outside the conversation). `SettingResult.message`
        /// carries what the agent said.
        AgentRefused => "agent_refused",
    }
}

/// `Command.result` of `setting.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingResult {
    /// The agent shows or records the new value (true), or did not within
    /// the source's wait (false: "not confirmed"; the chip shows the
    /// agent's value as it is).
    pub confirmed: bool,
    /// What the agent showed or recorded at the end of the wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    /// Where the confirmation was read: `record` or `screen`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Present (with `confirmed: false`) when the source knows nothing was
    /// changed: the agent's picker was left without choosing, or the agent
    /// refused. Absent with `confirmed: false`: the change was applied, and
    /// the agent did not show it within the wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SettingNotApplied>,
    /// With `reason: agent_refused`: what the agent said, in its own words
    /// (one line, bounded). Absent when the source could not read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A typed intent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentIntent {
    Prompt(PromptSubmit),
    Interrupt(Interrupt),
    Answer(RequestAnswer),
    Setting(SettingSet),
    Steer(Steer),
    EditQueued(EditQueued),
    VerifySession(VerifySession),
}

impl AgentIntent {
    pub fn kind(&self) -> &'static str {
        match self {
            AgentIntent::Prompt(_) => PROMPT_SUBMIT,
            AgentIntent::Interrupt(_) => AGENT_INTERRUPT,
            AgentIntent::Answer(_) => REQUEST_ANSWER,
            AgentIntent::Setting(_) => SETTING_SET,
            AgentIntent::Steer(_) => AGENT_STEER,
            AgentIntent::EditQueued(_) => AGENT_EDIT_QUEUED,
            AgentIntent::VerifySession(_) => AGENT_VERIFY_SESSION,
        }
    }

    pub fn input(&self) -> Value {
        match self {
            AgentIntent::Prompt(p) => serde_json::to_value(p),
            AgentIntent::Interrupt(i) => serde_json::to_value(i),
            AgentIntent::Answer(a) => serde_json::to_value(a),
            AgentIntent::Setting(x) => serde_json::to_value(x),
            AgentIntent::Steer(x) => serde_json::to_value(x),
            AgentIntent::EditQueued(x) => serde_json::to_value(x),
            AgentIntent::VerifySession(x) => serde_json::to_value(x),
        }
        .expect("intents serialize")
    }

    /// Parses `kind` + `input`; `None` for a kind that is not an agent intent.
    pub fn parse(kind: &str, input: &Value) -> Option<Result<AgentIntent, serde_json::Error>> {
        Some(match kind {
            PROMPT_SUBMIT => PromptSubmit::deserialize(input).map(AgentIntent::Prompt),
            AGENT_INTERRUPT => Interrupt::deserialize(input).map(AgentIntent::Interrupt),
            REQUEST_ANSWER => RequestAnswer::deserialize(input).map(AgentIntent::Answer),
            SETTING_SET => SettingSet::deserialize(input).map(AgentIntent::Setting),
            AGENT_STEER => Steer::deserialize(input).map(AgentIntent::Steer),
            AGENT_EDIT_QUEUED => EditQueued::deserialize(input).map(AgentIntent::EditQueued),
            AGENT_VERIFY_SESSION => VerifySession::deserialize(input).map(AgentIntent::VerifySession),
            _ => return None,
        })
    }

    /// Builds the `command.submit` params. The binding token and conversation
    /// are preconditions: a new agent process or session makes the command
    /// fail with `binding_changed` instead of reaching the wrong session.
    pub fn to_submit(
        &self,
        machine_id: MachineId,
        command_id: CommandId,
        terminal_id: TerminalId,
        target: &AgentTarget,
    ) -> CommandSubmitParams {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "conversation_id".into(),
            Value::String(target.conversation_id.to_string()),
        );
        extra.insert(
            "binding_token".into(),
            Value::String(target.binding_token.to_string()),
        );
        CommandSubmitParams {
            machine_id,
            command_id,
            kind: self.kind().to_owned(),
            target: CommandTarget {
                terminal_id: Some(terminal_id),
                ..CommandTarget::default()
            },
            preconditions: Preconditions {
                runtime_epoch: target.runtime_epoch.clone(),
                extra,
            },
            input: self.input(),
        }
    }
}

/// The exact binding an intent is meant for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTarget {
    pub conversation_id: ConversationId,
    pub binding_token: BindingToken,
    pub runtime_epoch: Option<String>,
}

open_enum! {
    pub enum AnswerOutcome {
        /// Sent to the agent (keys pressed, or the protocol answer written).
        /// The request's disappearance and the record show the effect.
        Sent => "sent",
        /// Nothing was sent; `reason` says why.
        NotSent => "not_sent",
    }
}

open_enum! {
    /// Why an answer was not sent. The client shows
    /// the agent's current state; no explanation text is needed.
    pub enum NotSentReason {
        /// The agent no longer asks (answered elsewhere, moved on).
        RequestGone => "request_gone",
        /// The screen shows another request it can read: `current_request_id`.
        RequestChanged => "request_changed",
        /// The screen shows a dialog it cannot read: answer in the terminal.
        DialogUnreadable => "dialog_unreadable",
        /// The option no longer exists on the dialog.
        OptionGone => "option_gone",
        /// The request is answered in the terminal (Yahui does not answer
        /// this dialog by keys).
        AnswerInTerminal => "answer_in_terminal",
        /// Text was given for an option that takes none, or the dialog's
        /// text entry is not driven by Yahui (the request has no
        /// `types_text`), or the text cannot be typed there (a line break
        /// where the agent takes none).
        TextUnsupported => "text_unsupported",
        /// The selection was not where the answering key needs it: it did
        /// not land on the option after the arrow keys, or it moved before
        /// the key (nothing was confirmed; the dialog is still open).
        SelectionNotConfirmed => "selection_not_confirmed",
    }
}

/// `Command.result` of `request.answer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerResult {
    pub outcome: AnswerOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<NotSentReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_request_id: Option<RequestId>,
    /// `sent` only: the dialog was gone after the confirming key (true), or
    /// still shown when the source stopped looking (false: "not
    /// confirmed"; the request's presence in the live state tells the rest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
}
