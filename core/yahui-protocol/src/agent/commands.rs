//! `agent.commands`: what the composer can offer for one conversation — the
//! agent's slash commands (a built-in table pinned to the agent version it
//! was taken from, plus the user's and the project's own command and skill
//! files found on the source machine) and the model and effort choices the
//! source can read without the screen, with how Yahui switches each.
//!
//! Nothing here is sent to the agent: a command chosen in the composer is
//! typed as a prompt (`prompt.submit`), a model or effort is applied with
//! `setting.set`.

use super::session::SettingCategory;
use crate::ids::{ConversationId, MachineId};
use serde::{Deserialize, Serialize};

pub const AGENT_COMMANDS: &str = "agent.commands";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCommandsParams {
    pub machine_id: MachineId,
    pub conversation_id: ConversationId,
}

/// What a command does in the agent's TUI, as far as the composer needs to
/// know. Commands that end the agent process are never listed (00: nothing
/// in Yahui ends the agent process).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandBehavior {
    /// Runs and returns (prints, toggles, sends a prompt of its own).
    Plain,
    /// Opens a picker, menu or view in the TUI that is answered there.
    Picker,
    /// Runs and answers only in the agent's terminal; the answer is never
    /// recorded (a side question, `/btw`). The composer says so and offers
    /// the terminal, with or without arguments; once delivered there is
    /// nothing in the chat to wait for.
    TerminalAnswer,
    /// Moves the agent to another session (new, clear, resume, fork …). The
    /// chat keeps showing the session the agent started with until the
    /// agent is restarted (00 "会话跟随", first version).
    SessionChange,
}

/// Where a command row comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandOrigin {
    /// The agent's own built-in command (the version-pinned table).
    Builtin,
    /// A command or prompt file in the user's agent configuration.
    User,
    /// A command or prompt file in the project (working directory or its
    /// repository).
    Project,
    /// A skill (user or project), invoked the way the agent invokes skills.
    Skill,
}

/// One command the composer can insert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCommand {
    /// The command as typed, without arguments (`/model`, `/skill:pdf`,
    /// `$pdf`). Inserting it and sending goes the normal prompt path.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The arguments it takes, in the agent's words (`[name]`, `<level>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    pub behavior: CommandBehavior,
    pub origin: CommandOrigin,
    /// Provenance in words: the table it was taken from, or the file's
    /// folder (`~/.pi/agent/prompts`).
    pub provenance: String,
    /// The row was seen in the real agent's slash menu of the table's
    /// version, and the running agent is known to be that version.
    #[serde(default)]
    pub verified: bool,
}

/// One choice of a setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingOption {
    /// The value as the agent records it (`gpt-6-luna`, `medium`).
    pub value: String,
    /// The agent's display name, when the source can read one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A model option only: the efforts this model takes, as `value`s of
    /// the effort choices, in the agent's order. Absent: not known (every
    /// effort choice may apply); empty: this model's effort cannot be
    /// changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
}

/// How a setting of this agent is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchMethod {
    /// Yahui applies it (`setting.set`): the source types the agent's own
    /// command, or drives the agent's own picker with its keys, and
    /// confirms the change from the record or the screen. How long the
    /// change lasts is `SettingChoices.scope`.
    Command,
    /// Yahui does not switch it: the chip opens the terminal on the agent's
    /// own picker (`terminal_command`).
    Terminal,
}

/// How long a change Yahui applies lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingScope {
    /// This session only; new sessions keep the agent's default.
    Session,
    /// This session, and the agent saves it as its default for new
    /// sessions too (an agent whose own picker saves what it applies).
    Default,
}

/// The choices of one setting (model or effort) for this conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingChoices {
    pub category: SettingCategory,
    /// In the order the source read them; empty when unknowable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<SettingOption>,
    /// Where the list was read from, in words (the agent's own model
    /// listing or catalog query, its configuration, a built-in table).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Why the list is incomplete or unknown, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
    pub switch: SwitchMethod,
    /// With `switch: command`: how long a change lasts. Absent: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<SettingScope>,
    /// The agent's own command that opens its picker (`/model`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCommandsResult {
    pub conversation_id: ConversationId,
    /// The agent kind.
    pub agent: String,
    /// The agent version the built-in table was taken from.
    pub table_version: String,
    /// The running agent's version when the source can read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_version: Option<String>,
    #[serde(default)]
    pub commands: Vec<AgentCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<SettingChoices>,
    /// What the list leaves out, in words (extension commands the source
    /// cannot see, a folder scan cut at its bound).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{CommandBehavior, SettingChoices, SettingOption, SettingScope, SwitchMethod};
    use crate::agent::{SettingCategory, SettingNotApplied, SettingResult};
    use serde_json::json;

    /// A model option says which efforts it takes: absent (not known) is
    /// left out, an empty list (not adjustable) is sent as `[]`.
    #[test]
    fn a_model_option_says_which_efforts_it_takes() {
        let wire = json!({
            "category": "model",
            "options": [
                {"value": "opus", "label": "router/gpt-6-luna", "description": "Custom Opus model", "efforts": ["low", "medium", "high", "xhigh", "max"]},
                {"value": "router/codex/gpt-6-luna", "efforts": []},
                {"value": "big"}
            ],
            "source": "the agent's own catalog query",
            "switch": "command",
            "scope": "session",
            "terminal_command": "/model"
        });
        let c: SettingChoices = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(c.options[0].efforts.as_deref(), Some(&["low", "medium", "high", "xhigh", "max"].map(String::from)[..]));
        assert_eq!(c.options[1].efforts, Some(vec![]));
        assert_eq!(c.options[2].efforts, None);
        assert_eq!(serde_json::to_value(&c).unwrap(), wire, "re-encodes exactly");

        let o = SettingOption { value: "low".into(), label: None, description: None, efforts: None };
        assert_eq!(serde_json::to_value(&o).unwrap(), json!({"value": "low"}));
    }

    /// How long a change Yahui applies lasts: `session` or `default`;
    /// absent when not known.
    #[test]
    fn setting_choices_say_how_long_a_change_lasts() {
        for (s, w) in [(SettingScope::Session, "session"), (SettingScope::Default, "default")] {
            assert_eq!(serde_json::to_value(s).unwrap(), json!(w));
            assert_eq!(serde_json::from_value::<SettingScope>(json!(w)).unwrap(), s);
        }
        let c = SettingChoices {
            category: SettingCategory::Effort,
            options: vec![],
            source: None,
            unknown: None,
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/effort".into()),
        };
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v, json!({"category": "effort", "switch": "terminal", "terminal_command": "/effort"}));
        assert_eq!(serde_json::from_value::<SettingChoices>(v).unwrap(), c);
        let agy: SettingChoices = serde_json::from_value(json!({"category": "model", "switch": "command", "scope": "default"})).unwrap();
        assert_eq!(agy.scope, Some(SettingScope::Default));
    }

    /// A setting change that reached the agent's picker and changed nothing
    /// says why; an unconfirmed change that was applied carries no reason.
    #[test]
    fn a_setting_result_says_why_nothing_was_changed() {
        for (r, w) in [(SettingNotApplied::ValueNotOffered, "value_not_offered"), (SettingNotApplied::PickerUnreadable, "picker_unreadable"), (SettingNotApplied::AgentRefused, "agent_refused")] {
            let res = SettingResult { confirmed: false, observed: Some("opus".into()), from: Some("screen".into()), reason: Some(r.clone()), message: None };
            let v = serde_json::to_value(&res).unwrap();
            assert_eq!(v, json!({"confirmed": false, "observed": "opus", "from": "screen", "reason": w}));
            assert_eq!(serde_json::from_value::<SettingResult>(v).unwrap(), res);
        }
        let late: SettingResult = serde_json::from_value(json!({"confirmed": false, "from": "record"})).unwrap();
        assert_eq!((late.reason.clone(), late.message.clone()), (None, None));
        let late = serde_json::to_value(&late).unwrap();
        assert!(late.get("reason").is_none() && late.get("message").is_none());
        // A refusal carries the agent's own line.
        let refused = json!({"confirmed": false, "observed": "high", "from": "screen", "reason": "agent_refused", "message": "The effort is fixed by the environment"});
        let r: SettingResult = serde_json::from_value(refused.clone()).unwrap();
        assert_eq!((r.reason.clone(), r.message.as_deref()), (Some(SettingNotApplied::AgentRefused), Some("The effort is fixed by the environment")));
        assert_eq!(serde_json::to_value(&r).unwrap(), refused);
        let newer: SettingResult = serde_json::from_value(json!({"confirmed": false, "reason": "agent_busy"})).unwrap();
        assert_eq!(newer.reason, Some(SettingNotApplied::Unknown("agent_busy".into())));
        assert_eq!(serde_json::to_value(&newer).unwrap()["reason"], json!("agent_busy"));
    }

    #[test]
    fn behavior_words() {
        for (b, w) in [
            (CommandBehavior::Plain, "plain"),
            (CommandBehavior::Picker, "picker"),
            (CommandBehavior::TerminalAnswer, "terminal_answer"),
            (CommandBehavior::SessionChange, "session_change"),
        ] {
            assert_eq!(serde_json::to_value(b).unwrap(), serde_json::json!(w));
            assert_eq!(
                serde_json::from_value::<CommandBehavior>(serde_json::json!(w)).unwrap(),
                b
            );
        }
    }
}
