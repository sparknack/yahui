//! Starting an agent in a terminal's shell (docs/03-agents/03.03 §2.2,
//! protocol/agent-launch.md).
//!
//! `agent.launch` types the agent's own command into an idle shell, as the
//! user would. From the moment the source accepts it until the agent's
//! session is bound, the terminal carries a [`TerminalLaunch`] that every
//! client sees: starting, asking (a startup confirmation Yahui answers by
//! keys), ready (the input box is up, no session bound yet), or needing the
//! terminal. The commands themselves (`agent.launch`, `launch.answer`,
//! `launch.send`) are management commands in `crate::command`; this module
//! holds the launch and its words.

use super::request::Request;
use super::{LaunchId, ScreenDiagnosis};
use crate::error::ApiErrorCode;
use serde::{Deserialize, Serialize};

/// A launch on a terminal (`Terminal.launch`). Present from the accepted
/// `agent.launch` until the agent's session is bound (removed in the same
/// catalog change that binds it), the agent ends after the user declined an
/// ask, the terminal ends, or a new `agent.launch` replaces a final one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalLaunch {
    /// Assigned by the source when it accepts `agent.launch`;
    /// `launch.answer` and `launch.send` name it.
    pub id: LaunchId,
    /// The agent started: a launcher's `agent` (`Runtime.launchers`).
    pub agent: String,
    #[serde(flatten)]
    pub state: LaunchState,
}

/// Where a launch is, tagged by `state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LaunchState {
    /// The command line is typed; the agent shows nothing Yahui acts on yet.
    Starting,
    /// The agent shows a startup confirmation Yahui answers by keys
    /// (`launch.answer`). `ask` offers at least one option that grants
    /// nothing (kind decline, reject_once, reject_always, skip or cancel)
    /// and at most one of kind decline: that one ends the agent and leaves
    /// the terminal at its shell.
    Asking { ask: Request },
    /// The agent's input box is up and no session is bound yet: a message
    /// goes with `launch.send`.
    Ready,
    /// The user acts in the terminal, or the agent did not start.
    NeedsTerminal {
        reason: LaunchReason,
        /// The screen's most prominent line, as shown (one line, at most
        /// 200 characters).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        /// A waiting message may be sent anyway (`launch.send` with
        /// `force`): the agent runs and Yahui only does not recognise what
        /// it shows ([`LaunchReason::overridable`]). Left out when false.
        #[serde(default, skip_serializing_if = "is_false")]
        overridable: bool,
        /// `screen_unknown`: what the screen looked like, without its text,
        /// and the agent's version when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diagnosis: Option<ScreenDiagnosis>,
    },
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl LaunchState {
    /// The `state` word.
    pub fn word(&self) -> &'static str {
        match self {
            LaunchState::Starting => "starting",
            LaunchState::Asking { .. } => "asking",
            LaunchState::Ready => "ready",
            LaunchState::NeedsTerminal { .. } => "needs_terminal",
        }
    }

    /// The launch can no longer become ready; only a new `agent.launch`
    /// replaces it.
    pub fn is_final(&self) -> bool {
        matches!(self, LaunchState::NeedsTerminal { reason, .. } if reason.is_final())
    }
}

/// Why a launch needs the terminal (`needs_terminal`). Yahui's vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchReason {
    /// The agent shows its sign-in screen.
    SignedOut,
    /// The agent shows its first-run setup (theme, data choices, a wizard).
    FirstRunSetup,
    /// The screen stayed on something the source does not recognise.
    ScreenUnknown,
    /// The agent was not ready within the launch limit.
    LaunchTimeout,
    /// The shell did not find the agent's command. Final.
    CommandNotFound,
    /// The shell shows its prompt again: the agent ended (or the command
    /// did not run). Final.
    AgentExited,
}

impl LaunchReason {
    pub const ALL: [LaunchReason; 6] = [
        LaunchReason::SignedOut,
        LaunchReason::FirstRunSetup,
        LaunchReason::ScreenUnknown,
        LaunchReason::LaunchTimeout,
        LaunchReason::CommandNotFound,
        LaunchReason::AgentExited,
    ];

    /// The snake_case word (as on the wire).
    pub fn word(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// No agent runs any more: the launch cannot become ready.
    pub fn is_final(self) -> bool {
        matches!(self, LaunchReason::CommandNotFound | LaunchReason::AgentExited)
    }

    /// A message may be sent anyway (`launch.send` with `force`): the
    /// agent runs and Yahui does not recognise its screen (`screen_unknown`)
    /// or did not see its input box in time (`launch_timeout`). Not where
    /// the screen is known not to take a message (a sign-in, a first-run
    /// setup: keys would answer them) or the shell is back (the text would
    /// run as a shell command).
    pub fn overridable(self) -> bool {
        matches!(self, LaunchReason::ScreenUnknown | LaunchReason::LaunchTimeout)
    }
}

/// Why `agent.launch`, `launch.answer` or `launch.send` was refused, nothing
/// typed (`error.details.reason`). Beside these, `launch.answer` uses the
/// words of [`super::NotSentReason`] and `launch.send` those of
/// [`super::UnavailableReason`] and [`super::TextRefusal`]. Yahui's
/// vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchRefusal {
    /// `agent.launch`: the terminal does not show an idle shell (another
    /// program is in its foreground, or the shell did not reach its prompt
    /// before the dispatch deadline).
    TerminalBusy,
    /// `agent.launch`: the agent is not among the runtime's launchers.
    AgentUnknown,
    /// `agent.launch`: `yolo` for a launcher without `yolo_args`.
    YoloUnsupported,
    /// `agent.launch`: the terminal already has a launch that is not final.
    LaunchActive,
    /// `launch.answer`, `launch.send`: the terminal's launch is not this one
    /// (or there is none).
    LaunchEnded,
}

impl LaunchRefusal {
    pub const ALL: [LaunchRefusal; 5] = [
        LaunchRefusal::TerminalBusy,
        LaunchRefusal::AgentUnknown,
        LaunchRefusal::YoloUnsupported,
        LaunchRefusal::LaunchActive,
        LaunchRefusal::LaunchEnded,
    ];

    /// The snake_case word (as on the wire).
    pub fn word(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// The error code the refusal is sent with.
    pub fn code(self) -> ApiErrorCode {
        match self {
            LaunchRefusal::TerminalBusy | LaunchRefusal::LaunchActive => {
                ApiErrorCode::CapabilityUnavailable
            }
            LaunchRefusal::AgentUnknown | LaunchRefusal::YoloUnsupported => {
                ApiErrorCode::CommandNotSupported
            }
            LaunchRefusal::LaunchEnded => ApiErrorCode::TargetStale,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Launch wire shapes (docs/03-agents/03.03 §2.2, protocol/agent-launch.md).
    use super::*;
    use crate::agent::{AnswerResult, OptionKind, RequestKind};
    use crate::catalog::{Runtime, Terminal};
    use crate::command::*;
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};
    use std::fmt::Debug;

    fn fixture(key: &str) -> Value {
        let all: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/agent/launch.json")).unwrap();
        let v = all[key].clone();
        assert!(!v.is_null(), "no fixture {key}");
        v
    }

    /// Decodes, re-encodes to the same JSON.
    fn exact<T: DeserializeOwned + Serialize + PartialEq + Debug>(v: Value) -> T {
        let typed: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("decode {v}: {e}"));
        assert_eq!(serde_json::to_value(&typed).unwrap(), v, "re-encodes differently");
        typed
    }

    fn launch_of(key: &str) -> TerminalLaunch {
        let t: Terminal = exact(fixture(key));
        t.launch.unwrap_or_else(|| panic!("{key} has no launch"))
    }

    #[test]
    fn every_state_round_trips_on_a_terminal() {
        let s = launch_of("terminal_starting");
        assert_eq!((s.id.as_str(), s.agent.as_str(), &s.state), ("ln-1", "claude", &LaunchState::Starting));

        let a = launch_of("terminal_asking");
        let LaunchState::Asking { ask } = &a.state else { panic!("not asking: {a:?}") };
        assert_eq!(ask.kind, RequestKind::Trust);
        assert_eq!(ask.subject.as_ref().unwrap().paths, vec!["/Users/example/src/app".to_owned()]);

        let r = launch_of("terminal_ready");
        assert_eq!(r.state, LaunchState::Ready);

        let n = launch_of("terminal_needs_terminal");
        assert_eq!(
            n.state,
            LaunchState::NeedsTerminal { reason: LaunchReason::SignedOut, detail: Some("Select login method:".into()), overridable: false, diagnosis: None }
        );
        assert!(!n.state.is_final());

        let f = launch_of("terminal_not_found");
        assert_eq!(
            f.state,
            LaunchState::NeedsTerminal { reason: LaunchReason::CommandNotFound, detail: Some("zsh: command not found: claude".into()), overridable: false, diagnosis: None }
        );
        assert!(f.state.is_final());
    }

    /// A launch whose screen Yahui does not recognise: a waiting message
    /// may be sent anyway, and the card can say what the screen looked
    /// like and which version of the agent shows it.
    #[test]
    fn a_launch_on_an_unknown_screen_may_be_sent_to_anyway_and_says_what_it_saw() {
        let u = launch_of("terminal_needs_terminal_unknown");
        let LaunchState::NeedsTerminal { reason, detail, overridable, diagnosis } = &u.state else { panic!("{u:?}") };
        assert_eq!((*reason, detail, *overridable), (LaunchReason::ScreenUnknown, &None, true));
        let d = diagnosis.as_ref().unwrap();
        assert_eq!(d.agent_version.as_deref(), Some("0.174.0"));
        assert!(d.screen_shape.contains("prompt(›"), "{d:?}");
        // Sign-in: known not to take a message, nothing extra on the wire.
        let LaunchState::NeedsTerminal { overridable, diagnosis, .. } = launch_of("terminal_needs_terminal").state else { unreachable!() };
        assert_eq!((overridable, diagnosis), (false, None));

        let words: Vec<String> = LaunchReason::ALL.iter().filter(|r| r.overridable()).map(LaunchReason::word).collect();
        assert_eq!(words, ["screen_unknown", "launch_timeout"]);
    }

    #[test]
    fn a_terminal_without_a_launch_leaves_the_field_out() {
        let mut t: Terminal = exact(fixture("terminal_starting"));
        t.launch = None;
        let v = serde_json::to_value(&t).unwrap();
        assert!(v.get("launch").is_none(), "{v}");
        let back: Terminal = serde_json::from_value(v).unwrap();
        assert_eq!(back.launch, None);
        assert!(!back.extra.contains_key("launch"));
    }

    #[test]
    fn the_flattened_state_keeps_its_words_and_nothing_else() {
        let v = serde_json::to_value(TerminalLaunch {
            id: LaunchId::from("ln-9"),
            agent: "codex".into(),
            state: LaunchState::NeedsTerminal { reason: LaunchReason::LaunchTimeout, detail: None, overridable: false, diagnosis: None },
        })
        .unwrap();
        assert_eq!(v, json!({"id": "ln-9", "agent": "codex", "state": "needs_terminal", "reason": "launch_timeout"}));
        // A state word this build does not know is an error, not a guess
        // (Yahui's own vocabulary: source, hub and client are one build).
        assert!(serde_json::from_value::<TerminalLaunch>(json!({"id": "x", "agent": "pi", "state": "paused"})).is_err());
        // `needs_terminal` without a reason is malformed.
        assert!(serde_json::from_value::<TerminalLaunch>(json!({"id": "x", "agent": "pi", "state": "needs_terminal"})).is_err());
    }

    /// An ask always offers a way to grant nothing; at most one option ends
    /// the agent (`decline`). Codex's hook prompt has none: continuing
    /// without trusting is its refusal.
    #[test]
    fn every_ask_grants_nothing_on_one_option_and_ends_the_agent_on_at_most_one() {
        let grants_nothing =
            [OptionKind::Decline, OptionKind::RejectOnce, OptionKind::RejectAlways, OptionKind::Skip, OptionKind::Cancel];
        for key in ["terminal_asking", "terminal_asking_added_exit", "terminal_asking_yolo", "terminal_asking_hooks"] {
            let LaunchState::Asking { ask } = launch_of(key).state else { panic!("{key} not asking") };
            assert!(ask.options.iter().any(|o| grants_nothing.contains(&o.kind)), "{key}: nothing to refuse with");
            let declines = ask.options.iter().filter(|o| o.kind == OptionKind::Decline).count();
            assert!(declines <= 1, "{key}: {declines} declines");
            assert!(ask.unavailable.is_none(), "{key}: an ask is answerable by keys");
        }
        let LaunchState::Asking { ask } = launch_of("terminal_asking_yolo").state else { unreachable!() };
        assert_eq!(ask.kind, RequestKind::YoloConfirm);
    }

    /// One kind for every trust prompt; an option that only opens another
    /// view of the dialog is `open`.
    #[test]
    fn the_hook_prompt_is_a_trust_ask_whose_review_option_opens() {
        let h = launch_of("terminal_asking_hooks");
        let LaunchState::Asking { ask } = &h.state else { panic!("not asking: {h:?}") };
        assert_eq!((&ask.kind, ask.title.as_deref()), (&RequestKind::Trust, Some("Hooks need review")));
        let kinds: Vec<(&str, &OptionKind)> = ask.options.iter().map(|o| (o.id.as_str(), &o.kind)).collect();
        assert_eq!(kinds, [("o1", &OptionKind::Open), ("o2", &OptionKind::AllowAlways), ("o3", &OptionKind::Skip)]);
        assert_eq!((RequestKind::from("trust"), RequestKind::Trust.as_str()), (RequestKind::Trust, "trust"));
        assert_eq!((OptionKind::from("open"), OptionKind::Open.as_str()), (OptionKind::Open, "open"));
    }

    #[test]
    fn words_are_the_documented_ones() {
        let reasons: Vec<String> = LaunchReason::ALL.iter().map(LaunchReason::word).collect();
        assert_eq!(
            reasons,
            ["signed_out", "first_run_setup", "screen_unknown", "launch_timeout", "command_not_found", "agent_exited"]
        );
        let finals: Vec<String> = LaunchReason::ALL.iter().filter(|r| r.is_final()).map(LaunchReason::word).collect();
        assert_eq!(finals, ["command_not_found", "agent_exited"]);
        let refusals: Vec<String> = LaunchRefusal::ALL.iter().map(LaunchRefusal::word).collect();
        assert_eq!(refusals, ["terminal_busy", "agent_unknown", "yolo_unsupported", "launch_active", "launch_ended"]);
        assert_eq!(LaunchRefusal::LaunchEnded.code(), ApiErrorCode::TargetStale);
        assert_eq!(LaunchRefusal::AgentUnknown.code(), ApiErrorCode::CommandNotSupported);
        assert_eq!(LaunchRefusal::TerminalBusy.code(), ApiErrorCode::CapabilityUnavailable);
        assert_eq!(LaunchState::Ready.word(), "ready");
    }

    #[test]
    fn launchers_round_trip_and_are_left_out_when_none() {
        let r: Runtime = exact(fixture("runtime"));
        let names: Vec<(&str, &str, usize)> =
            r.launchers.iter().map(|l| (l.agent.as_str(), l.name.as_str(), l.yolo_args.len())).collect();
        assert_eq!(names, [("claude", "Claude Code", 1), ("pi", "pi", 0)]);
        assert!(r.capabilities.iter().any(|c| c == "agent.launch"));

        let mut bare = r.clone();
        bare.launchers.clear();
        let v = serde_json::to_value(&bare).unwrap();
        assert!(v.get("launchers").is_none(), "{v}");
        let pi = serde_json::to_value(&r.launchers[1]).unwrap();
        assert!(pi.get("yolo_args").is_none(), "no YOLO mode: left out, {pi}");
    }

    #[test]
    fn the_three_commands_parse_and_name_their_terminal() {
        let cases = fixture("commands");
        for case in cases.as_array().unwrap() {
            let kind = case["kind"].as_str().unwrap();
            let cmd = ManagementCommand::parse(kind, &case["input"]).unwrap().unwrap();
            assert_eq!(cmd.kind().as_str(), kind);
            assert_eq!(cmd.input(), case["input"], "{kind} input re-encodes exactly");
            assert_eq!(cmd.target().terminal_id.as_ref().map(|t| t.as_str()), Some("term-3"), "{kind}");
            assert_eq!(cmd.required_capabilities(), vec![kind.to_owned()]);
            let r = ManagementResult::parse(&CommandKind::from(kind), &case["result"]).unwrap();
            assert_eq!(r.to_value(), case["result"], "{kind} result re-encodes exactly");
        }

        let forced: Vec<bool> = cases
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "launch.send")
            .map(|c| match ManagementCommand::parse("launch.send", &c["input"]).unwrap().unwrap() {
                ManagementCommand::LaunchSend(s) => s.force,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(forced, [false, true], "force is left out when false");

        let launch = ManagementCommand::parse("agent.launch", &json!({"terminal_id": "t", "agent": "codex"})).unwrap().unwrap();
        let ManagementCommand::AgentLaunch(a) = &launch else { panic!("{launch:?}") };
        assert!(!a.yolo, "yolo defaults to false and is left out");
        assert_eq!(launch.input(), json!({"terminal_id": "t", "agent": "codex"}));
        assert!(launch.supported_by(&["agent.launch"]));
        assert!(!launch.supported_by(&["launch.send"]));

        let answered = ManagementResult::parse(&CommandKind::LaunchAnswer, &json!({"outcome": "sent", "confirmed": true})).unwrap();
        let ManagementResult::LaunchAnswered(AnswerResult { confirmed, .. }) = answered else { panic!() };
        assert_eq!(confirmed, Some(true));
    }

    #[test]
    fn a_refusal_carries_its_word_as_the_reason() {
        let c: crate::command::Command = exact(fixture("refused_launch"));
        let e = c.error.as_ref().unwrap();
        assert_eq!(e.code, LaunchRefusal::TerminalBusy.code());
        assert_eq!(
            crate::agent::Receipt::of(&c),
            crate::agent::Receipt::Refused { reason: "terminal_busy".into(), message: e.message.clone(), overridable: false, diagnosis: None }
        );
    }
}
