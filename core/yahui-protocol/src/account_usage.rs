//! The account usage protocol: the subscription quota of the agents' accounts
//! (Claude Code, Codex, Antigravity CLI, Grok Build), read on one chosen
//! machine per agent by the third-party CLI tokscale, which the source
//! downloads and runs (protocol/account-usage.md).
//!
//! The settings ([`UsageSettings`]: which machine reads each agent, how
//! often, which tokscale version) are one small document that every source
//! keeps a copy of; the newest copy (highest `revision`) is the one in force.
//! A client writes the document to every machine it reaches and brings an
//! older copy up to date when it sees one. Each source acts only on the
//! assignments that name its own machine. `account_usage.watch` answers a
//! machine's whole [`AccountUsageState`] (its copy of the settings, its
//! tokscale, the readings it took) and sends the whole state again
//! (`account_usage.changed` in `watch.event`) after every change.
//!
//! Errors are [`crate::ApiError`]s: `invalid_settings`, `forbidden`,
//! `runtime_offline`, `protocol_unavailable`.

use crate::agent::{RateLimitWindow, Timestamp};
use crate::error::{ApiError, ApiErrorCode, Retry};
use crate::ids::{MachineId, Revision, Seq, WatchId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};

pub const ACCOUNT_USAGE_WATCH: &str = "account_usage.watch";
pub const ACCOUNT_USAGE_CONFIGURE: &str = "account_usage.configure";
pub const ACCOUNT_USAGE_CHECK: &str = "account_usage.check";
/// `watch.event` type of a machine's new state (data: [`AccountUsageState`]).
pub const ACCOUNT_USAGE_CHANGED: &str = "account_usage.changed";

/// Every request method of the protocol.
pub const ACCOUNT_USAGE_METHODS: [&str; 3] = [
    ACCOUNT_USAGE_WATCH,
    ACCOUNT_USAGE_CONFIGURE,
    ACCOUNT_USAGE_CHECK,
];

/// The methods that change what a source keeps or does: control devices only.
pub const ACCOUNT_USAGE_WRITE_METHODS: [&str; 2] = [ACCOUNT_USAGE_CONFIGURE, ACCOUNT_USAGE_CHECK];

/// Grok Build's agent kind. Yahui has no adapter for it; account usage is
/// the only place that names it.
pub const GROK: &str = "grok";

/// The interval a new assignment gets (10 minutes).
pub const DEFAULT_INTERVAL_S: u32 = 600;
/// Shortest interval a source accepts.
pub const MIN_INTERVAL_S: u32 = 60;
/// Longest interval a source accepts (a day).
pub const MAX_INTERVAL_S: u32 = 86_400;
/// Assignments one settings document holds at most.
pub const MAX_ASSIGNMENTS: usize = 16;
/// A tokscale run also answers for every assigned agent that comes due
/// within this many seconds after it (one run returns every provider).
pub const COALESCE_S: u32 = 60;

/// Which machine reads one agent's account usage, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageAssignment {
    /// The agent kind (`claude`, `codex`, `agy`, [`GROK`]).
    pub agent: String,
    /// The one machine that reads it. No other machine reads it, also not
    /// while this one is offline.
    pub machine_id: MachineId,
    /// Seconds between two readings, [`MIN_INTERVAL_S`] to [`MAX_INTERVAL_S`].
    pub interval_s: u32,
}

/// The settings: one document, a copy on every source. An agent without an
/// assignment is not read anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSettings {
    /// Made by the writing client: its clock's Unix time in milliseconds,
    /// at least one more than the highest revision it has seen. `"0"`: never
    /// written (a source's copy before the first write). The copy with the
    /// highest revision is the one in force.
    pub revision: Revision,
    /// The tokscale version every source installs and runs (`4.25.0`).
    /// Absent: the version the source was built with
    /// ([`ACCOUNT_USAGE_DEFAULT_TOOL_VERSION`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_version: Option<String>,
    /// At most one per agent, at most [`MAX_ASSIGNMENTS`].
    #[serde(default)]
    pub agents: Vec<UsageAssignment>,
}

/// The tokscale version a source runs while the settings name none.
pub const ACCOUNT_USAGE_DEFAULT_TOOL_VERSION: &str = "4.25.0";

impl Default for UsageSettings {
    fn default() -> Self {
        UsageSettings {
            revision: Revision::from(0),
            tool_version: None,
            agents: Vec::new(),
        }
    }
}

impl UsageSettings {
    /// Whether this copy replaces `other` (a higher revision).
    pub fn newer_than(&self, other: &UsageSettings) -> bool {
        self.revision.numeric_cmp(&other.revision).is_gt()
    }

    /// The assignment of an agent kind.
    pub fn assignment(&self, agent: &str) -> Option<&UsageAssignment> {
        self.agents.iter().find(|a| a.agent == agent)
    }

    /// The assignments a machine carries out.
    pub fn assigned_to<'a>(
        &'a self,
        machine: &'a MachineId,
    ) -> impl Iterator<Item = &'a UsageAssignment> + 'a {
        self.agents.iter().filter(move |a| &a.machine_id == machine)
    }

    /// The tokscale version in force.
    pub fn tool_version(&self) -> &str {
        self.tool_version
            .as_deref()
            .unwrap_or(ACCOUNT_USAGE_DEFAULT_TOOL_VERSION)
    }

    /// Checks a document a client writes: a revision above zero, at most
    /// one assignment per agent and [`MAX_ASSIGNMENTS`] in all, agent kinds
    /// of 1 to 32 lowercase ASCII letters, digits, `-` or `_`, intervals in
    /// range, a version of the form `1.2.3` (with an optional `-pre` or
    /// `+build` part, at most 64 bytes). Fails with `invalid_settings`.
    pub fn validate(&self) -> Result<(), ApiError> {
        let invalid = |why: String| ApiError::new(ApiErrorCode::InvalidSettings, why, Retry::Never);
        if self.revision.to_u64().is_none_or(|r| r == 0) {
            return Err(invalid("the settings carry no revision".into()));
        }
        if self.agents.len() > MAX_ASSIGNMENTS {
            return Err(invalid(format!("more than {MAX_ASSIGNMENTS} assignments")));
        }
        for (i, a) in self.agents.iter().enumerate() {
            let kind_ok = (1..=32).contains(&a.agent.len())
                && a.agent.bytes().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_'
                });
            if !kind_ok {
                return Err(invalid(format!("not an agent kind: {:?}", a.agent)));
            }
            if self.agents[..i].iter().any(|b| b.agent == a.agent) {
                return Err(invalid(format!("{} is assigned twice", a.agent)));
            }
            if !(MIN_INTERVAL_S..=MAX_INTERVAL_S).contains(&a.interval_s) {
                return Err(invalid(format!(
                    "the interval of {} is not {MIN_INTERVAL_S} to {MAX_INTERVAL_S} seconds",
                    a.agent
                )));
            }
        }
        if let Some(v) = &self.tool_version {
            if !is_version(v) {
                return Err(invalid(format!("not a tokscale version: {v:?}")));
            }
        }
        Ok(())
    }
}

/// `1.2.3`, optionally followed by `-` or `+` and ASCII letters, digits,
/// `.` and `-`; at most 64 bytes. Nothing a shell or a URL path would treat
/// specially. A source checks the registry's versions with it too.
pub fn is_version(v: &str) -> bool {
    if v.is_empty() || v.len() > 64 {
        return false;
    }
    let (core, rest) = match v.find(['-', '+']) {
        Some(i) => (&v[..i], Some(&v[i + 1..])),
        None => (v, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        && rest.is_none_or(|r| {
            !r.is_empty()
                && r.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-' || c == b'+')
        })
}

/// The newest of several copies of the settings (highest revision; the
/// first of equal ones).
pub fn newest<'a>(
    copies: impl IntoIterator<Item = &'a UsageSettings>,
) -> Option<&'a UsageSettings> {
    copies.into_iter().fold(None, |best, s| match best {
        Some(b) if !s.newer_than(b) => Some(b),
        _ => Some(s),
    })
}

/// An agent a source can read the account usage of, with its display name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageAgent {
    pub kind: String,
    pub name: String,
}

open_enum! {
    /// Where a machine's tokscale stands.
    pub enum ToolState {
        /// Not installed (no agent was ever assigned to the machine).
        Absent => "absent",
        /// Downloading or checking the settings' version. A version already
        /// installed keeps running meanwhile.
        Installing => "installing",
        /// The settings' version is installed.
        Ready => "ready",
        /// The last install or run failed (`error` says why).
        Failed => "failed",
    }
}

open_enum! {
    /// Why tokscale could not be installed or run.
    pub enum ToolErrorCode {
        /// No tokscale package for this operating system and processor.
        UnsupportedPlatform => "unsupported_platform",
        /// The system proxy is set and failed, or is set in a way the
        /// source cannot follow (an automatic configuration script). Never
        /// followed by a direct connection.
        ProxyFailed => "proxy_failed",
        /// The registry or the download failed (network, HTTP status, no
        /// such version).
        DownloadFailed => "download_failed",
        /// The download does not have the registry's SHA-512 (`integrity`).
        IntegrityMismatch => "integrity_mismatch",
        /// The file could not be written or replaced.
        InstallFailed => "install_failed",
        /// tokscale did not start, ended with an error or ran too long.
        RunFailed => "run_failed",
        /// tokscale's output is not the JSON the source reads.
        OutputUnreadable => "output_unreadable",
    }
}

/// A tool error: the code, and the message in plain words (shown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolError {
    pub code: ToolErrorCode,
    pub message: String,
}

/// A machine's tokscale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTool {
    pub state: ToolState,
    /// The version installed now (it may differ from the settings' version
    /// while `installing` or `failed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The newest version the registry offers, as last read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// When `latest` was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    /// With `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolError>,
}

open_enum! {
    /// Where one agent's reading stands.
    pub enum ReadingStatus {
        /// Assigned, not read yet.
        Waiting => "waiting",
        /// Waiting for tokscale to be installed.
        Installing => "installing",
        /// The last attempt read the agent's accounts.
        Ok => "ok",
        /// tokscale found no account of this agent on the machine (the agent
        /// is not signed in there).
        SignedOut => "signed_out",
        /// tokscale ran and reported an error for this agent (`message`).
        ProviderError => "provider_error",
        /// tokscale could not be installed or run (the tool's `error`).
        ToolFailed => "tool_failed",
        /// No route reaches the assigned machine. Never sent by a source:
        /// the client library sets it.
        Offline => "offline",
    }
}

/// One account of an agent as tokscale read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageAccount {
    /// The account as the agent's login names it (an e-mail address), when
    /// tokscale gives one. Shown to the user; never a key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The subscription ("Max 5x", "Pro").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// The quota windows in tokscale's order. `window` uses the session
    /// readings' names where it is one of theirs (`five_hour`, `seven_day`),
    /// else tokscale's label; `observed_at` is the reading's time.
    #[serde(default)]
    pub windows: Vec<RateLimitWindow>,
}

/// One assigned agent's reading on the machine that reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentUsageReading {
    pub agent: String,
    pub status: ReadingStatus,
    /// When the last attempt ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempted_at: Option<Timestamp>,
    /// When `accounts` were read: the last attempt that read them, which
    /// may be older than `attempted_at` when the last attempt failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<Timestamp>,
    /// The tokscale error of `provider_error`, in its words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The accounts of the last attempt that read any (one, or several when
    /// the agent is signed in to several, as Codex can be; agy's quota
    /// groups are one account's windows). Empty before the first and after
    /// `signed_out`.
    #[serde(default)]
    pub accounts: Vec<UsageAccount>,
}

/// What one machine holds and does: its copy of the settings, the agents it
/// can read, its tokscale, and a reading for each agent assigned to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUsageState {
    pub settings: UsageSettings,
    pub agents: Vec<UsageAgent>,
    pub tool: UsageTool,
    /// One per assignment that names this machine, in the settings' order.
    #[serde(default)]
    pub readings: Vec<AgentUsageReading>,
}

/// `account_usage.watch` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountUsageWatchParams {
    pub machine_id: MachineId,
}

/// `account_usage.watch` result: the machine's state at `seq = "0"`; then
/// `account_usage.changed` with the whole state after every change until
/// `watch.close` or `watch.closed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountUsageWatchResult {
    pub watch_id: WatchId,
    pub cache_epoch: String,
    pub seq: Seq,
    pub state: AccountUsageState,
}

/// `account_usage.configure` params: the whole document. The source keeps
/// it when it is newer than its copy, else keeps its copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountUsageConfigureParams {
    pub machine_id: MachineId,
    pub settings: UsageSettings,
}

/// `account_usage.configure` result: the copy the source holds after the
/// write (the one written, or its own newer one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountUsageConfigureResult {
    pub settings: UsageSettings,
}

/// `account_usage.check` params: read the registry's latest version, retry
/// a failed install, and read every agent assigned to the machine now (one
/// run). The result is `{}`; what changed arrives in the watch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountUsageCheckParams {
    pub machine_id: MachineId,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::WatchEvent;
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/account_usage.json")).unwrap()
    }

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: &Value) -> T {
        let t: T = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(&serde_json::to_value(&t).unwrap(), v);
        t
    }

    #[test]
    fn configure_params_round_trip() {
        let p: AccountUsageConfigureParams = round_trip(&fixture()["configure_params"]);
        assert_eq!(p.machine_id.as_str(), "mach_a");
        let s = &p.settings;
        assert_eq!(s.revision.to_u64(), Some(1_796_811_000_000));
        assert_eq!(s.tool_version(), "4.25.0");
        assert_eq!(s.assignment(GROK).unwrap().machine_id.as_str(), "mach_c");
        assert_eq!(s.assignment("codex").unwrap().interval_s, 300);
        assert!(s.assignment("pi").is_none());
        let b = MachineId::from("mach_b");
        let on_b: Vec<&str> = s.assigned_to(&b).map(|a| a.agent.as_str()).collect();
        assert_eq!(on_b, ["claude", "codex", "agy"]);
        s.validate().unwrap();
        let r: AccountUsageConfigureResult =
            round_trip(&json!({"settings": fixture()["configure_params"]["settings"]}));
        assert_eq!(&r.settings, s);
    }

    #[test]
    fn watch_result_round_trips_with_every_kind_of_reading() {
        let w: AccountUsageWatchResult = round_trip(&fixture()["watch_result"]);
        assert_eq!(w.seq.as_str(), "0");
        let st = &w.state;
        assert_eq!(
            st.agents.iter().find(|a| a.kind == GROK).unwrap().name,
            "Grok Build"
        );
        assert_eq!(st.tool.state, ToolState::Ready);
        assert_eq!(st.tool.latest.as_deref(), Some("4.26.1"));
        let claude = &st.readings[0];
        assert_eq!(claude.status, ReadingStatus::Ok);
        assert_eq!(claude.accounts[0].plan.as_deref(), Some("Max 5x"));
        assert_eq!(claude.accounts[0].windows[0].window, "five_hour");
        assert_eq!(claude.accounts[0].windows[2].window, "Opus");
        // Each window's period; one pool, so no group.
        assert_eq!(
            claude.accounts[0]
                .windows
                .iter()
                .map(|w| w.period_s)
                .collect::<Vec<_>>(),
            [Some(18_000), Some(604_800), Some(604_800)]
        );
        assert!(claude.accounts[0]
            .windows
            .iter()
            .all(|w| w.group.is_none() && w.group_name.is_none()));
        // One account with two quota groups, the windows of each together.
        let agy = &st.readings[1];
        assert_eq!(agy.accounts.len(), 1);
        assert!(agy.accounts[0].label.is_none());
        assert_eq!(
            agy.accounts[0]
                .windows
                .iter()
                .map(|w| (
                    w.window.as_str(),
                    w.group.as_deref(),
                    w.group_name.as_deref()
                ))
                .collect::<Vec<_>>(),
            [
                ("seven_day", Some("gemini-models"), Some("Gemini Models")),
                ("five_hour", Some("gemini-models"), Some("Gemini Models")),
                (
                    "seven_day",
                    Some("claude-and-gpt-models"),
                    Some("Claude and GPT models")
                ),
                (
                    "five_hour",
                    Some("claude-and-gpt-models"),
                    Some("Claude and GPT models")
                )
            ]
        );
        // An unused window has no reset time.
        assert!(agy.accounts[0].windows[1].resets_at.is_none());
        // A failed attempt keeps the accounts of the last one that read them.
        let codex = &st.readings[2];
        assert_eq!(codex.status, ReadingStatus::ProviderError);
        assert_ne!(codex.read_at, codex.attempted_at);
        assert_eq!(
            codex.message.as_deref(),
            Some("usage endpoint answered 503")
        );
        // Several accounts of one agent.
        assert_eq!(codex.accounts.len(), 2);
        assert!(codex.accounts[0].label.is_none());
        assert_eq!(codex.accounts[0].windows[0].period_s, Some(604_800));
        assert_eq!(
            codex.accounts[1].label.as_deref(),
            Some("second@example.com")
        );
        assert!(codex.accounts[1].plan.is_none());
    }

    /// A window's quota group and period cross the wire; a window without
    /// them is written without them.
    #[test]
    fn windows_keep_their_group_and_period() {
        let a: UsageAccount = round_trip(&json!({"windows": [
            {"window": "seven_day", "group": "group-a", "group_name": "Group A", "period_s": 604_800,
             "used_percent": 58.5, "resets_at": "2026-12-12T03:58:44Z", "observed_at": "2026-12-09T08:10:00Z"},
            {"window": "five_hour", "group": "group-a", "group_name": "Group A", "period_s": 18_000,
             "used_percent": 0.0, "observed_at": "2026-12-09T08:10:00Z"},
            {"window": "seven_day", "group": "group-b", "group_name": "Group B", "period_s": 604_800,
             "used_percent": 10.1, "resets_at": "2026-12-14T00:00:00Z", "observed_at": "2026-12-09T08:10:00Z"},
            {"window": "Monthly", "used_percent": 4.0, "observed_at": "2026-12-09T08:10:00Z"}
        ]}));
        let w = &a.windows;
        assert_eq!(
            w.iter()
                .map(|w| (w.group.as_deref(), w.group_name.as_deref(), w.period_s))
                .collect::<Vec<_>>(),
            [
                (Some("group-a"), Some("Group A"), Some(604_800)),
                (Some("group-a"), Some("Group A"), Some(18_000)),
                (Some("group-b"), Some("Group B"), Some(604_800)),
                (None, None, None)
            ]
        );
        assert!(w[1].resets_at.is_none());
        let bare = RateLimitWindow {
            window: "Monthly".into(),
            ..RateLimitWindow::default()
        };
        assert_eq!(
            serde_json::to_value(&bare).unwrap(),
            json!({"window": "Monthly"})
        );
        assert_eq!(
            serde_json::from_value::<RateLimitWindow>(json!({"window": "Monthly"})).unwrap(),
            bare
        );
    }

    #[test]
    fn changed_event_round_trips() {
        let v = fixture()["changed_event"].clone();
        let ev: WatchEvent<AccountUsageState> = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&ev).unwrap(), v);
        assert_eq!(ev.r#type, ACCOUNT_USAGE_CHANGED);
        let t = &ev.data.tool;
        assert_eq!(t.state, ToolState::Failed);
        assert!(t.version.is_none());
        assert_eq!(t.error.as_ref().unwrap().code, ToolErrorCode::ProxyFailed);
        let r = &ev.data.readings[0];
        assert_eq!(r.status, ReadingStatus::ToolFailed);
        assert!(r.accounts.is_empty());
    }

    #[test]
    fn missing_lists_read_as_empty_and_unknown_words_are_kept() {
        let st: AccountUsageState = serde_json::from_value(json!({
            "settings": {"revision": "0"},
            "agents": [],
            "tool": {"state": "paused", "error": {"code": "disk_full", "message": "m"}},
            "extra": 1
        }))
        .unwrap();
        assert_eq!(st.settings, UsageSettings::default());
        assert!(st.readings.is_empty());
        assert_eq!(st.tool.state, ToolState::Unknown("paused".into()));
        assert_eq!(st.tool.error.unwrap().code.as_str(), "disk_full");
        let r: AgentUsageReading =
            serde_json::from_value(json!({"agent": "claude", "status": "throttled"})).unwrap();
        assert_eq!(r.status.as_str(), "throttled");
        assert!(r.accounts.is_empty());
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({"agent": "claude", "status": "throttled", "accounts": []})
        );
    }

    #[test]
    fn vocabularies() {
        for (s, w) in [
            (ReadingStatus::Waiting, "waiting"),
            (ReadingStatus::Installing, "installing"),
            (ReadingStatus::Ok, "ok"),
            (ReadingStatus::SignedOut, "signed_out"),
            (ReadingStatus::ProviderError, "provider_error"),
            (ReadingStatus::ToolFailed, "tool_failed"),
            (ReadingStatus::Offline, "offline"),
        ] {
            assert_eq!(serde_json::to_value(&s).unwrap(), json!(w));
        }
        assert_eq!(
            ToolState::KNOWN
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>(),
            ["absent", "installing", "ready", "failed"]
        );
        assert_eq!(
            ToolErrorCode::KNOWN
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>(),
            [
                "unsupported_platform",
                "proxy_failed",
                "download_failed",
                "integrity_mismatch",
                "install_failed",
                "run_failed",
                "output_unreadable"
            ]
        );
        assert_eq!(
            serde_json::to_value(ApiErrorCode::InvalidSettings).unwrap(),
            json!("invalid_settings")
        );
    }

    #[test]
    fn method_lists() {
        assert_eq!(
            ACCOUNT_USAGE_METHODS,
            [
                "account_usage.watch",
                "account_usage.configure",
                "account_usage.check"
            ]
        );
        assert!(!ACCOUNT_USAGE_WRITE_METHODS.contains(&ACCOUNT_USAGE_WATCH));
        for m in ACCOUNT_USAGE_WRITE_METHODS {
            assert!(ACCOUNT_USAGE_METHODS.contains(&m));
        }
        assert_eq!(ACCOUNT_USAGE_CHANGED, "account_usage.changed");
        assert_eq!(crate::version::ACCOUNT_USAGE, "account_usage");
        assert_eq!(crate::version::ACCOUNT_USAGE_VERSION, 1);
        assert_eq!(
            crate::version::supported_ranges()[crate::version::ACCOUNT_USAGE],
            crate::version::VersionRange::new(1, 1)
        );
        let _: AccountUsageWatchParams = round_trip(&json!({"machine_id": "mach_b"}));
        let _: AccountUsageCheckParams = round_trip(&json!({"machine_id": "mach_b"}));
    }

    #[test]
    fn the_highest_revision_is_in_force() {
        let at = |r: u64| UsageSettings {
            revision: Revision::from(r),
            ..UsageSettings::default()
        };
        let (a, b, c) = (at(1_796_811_000_000), at(1_796_811_000_001), at(999));
        assert!(b.newer_than(&a));
        assert!(!a.newer_than(&b));
        assert!(!a.newer_than(&a));
        // Compared as numbers, not as text.
        assert!(a.newer_than(&c));
        assert_eq!(newest([&a, &c, &b]), Some(&b));
        assert_eq!(newest([&c]), Some(&c));
        assert_eq!(newest(std::iter::empty()), None);
        // Of equal ones the first.
        let a2 = UsageSettings {
            tool_version: Some("9.9.9".into()),
            ..a.clone()
        };
        assert_eq!(newest([&a, &a2]), Some(&a));
        // The default is older than any written copy.
        assert!(c.newer_than(&UsageSettings::default()));
        assert_eq!(
            UsageSettings::default().tool_version(),
            ACCOUNT_USAGE_DEFAULT_TOOL_VERSION
        );
    }

    #[test]
    fn validation() {
        let ok = || {
            let v = fixture()["configure_params"]["settings"].clone();
            serde_json::from_value::<UsageSettings>(v).unwrap()
        };
        let bad = |s: UsageSettings| {
            let e = s.validate().unwrap_err();
            assert_eq!(e.code, ApiErrorCode::InvalidSettings, "{s:?}");
            assert_eq!(e.retry, Retry::Never);
        };
        ok().validate().unwrap();
        // No revision.
        bad(UsageSettings::default());
        // An agent twice.
        let mut s = ok();
        s.agents.push(UsageAssignment {
            agent: "claude".into(),
            machine_id: "mach_c".into(),
            interval_s: 600,
        });
        bad(s);
        // Intervals out of range; the bounds pass.
        for (i, pass) in [(59, false), (60, true), (86_400, true), (86_401, false)] {
            let mut s = ok();
            s.agents[0].interval_s = i;
            if pass {
                s.validate().unwrap();
            } else {
                bad(s);
            }
        }
        // Agent kinds.
        for k in ["", "Claude", "a b", "../x", &"x".repeat(33)] {
            let mut s = ok();
            s.agents[0].agent = k.into();
            bad(s);
        }
        // Too many assignments.
        let mut s = ok();
        s.agents = (0..=MAX_ASSIGNMENTS)
            .map(|i| UsageAssignment {
                agent: format!("a{i}"),
                machine_id: "mach_a".into(),
                interval_s: 600,
            })
            .collect();
        bad(s);
        // Versions.
        for (v, pass) in [
            ("4.25.0", true),
            ("10.0.12", true),
            ("4.26.0-beta.1", true),
            ("4.26.0+build.7", true),
            ("4.25", false),
            ("4.25.0.1", false),
            ("v4.25.0", false),
            ("4.25.0-", false),
            ("4.25.0-a/b", false),
            ("4.25.0 ", false),
            ("latest", false),
            ("", false),
        ] {
            let mut s = ok();
            s.tool_version = Some(v.into());
            assert_eq!(s.validate().is_ok(), pass, "{v:?}");
        }
        let mut s = ok();
        s.tool_version = Some(format!("1.2.3-{}", "x".repeat(59)));
        bad(s);
    }
}
