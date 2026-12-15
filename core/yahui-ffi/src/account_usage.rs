//! Account usage (protocol/account-usage.md): the agents' subscription
//! quota read by tokscale on one chosen machine per agent. The projection
//! (`account_usage`), each machine's tokscale, and the writes (`assign`,
//! `set_tool_version`, `check`). Changes come as
//! `ClientEvent::AccountUsageChanged`.

use crate::client::YahuiClient;
use crate::error::FfiError;
use crate::records::RateLimitWindowRecord;
use std::sync::Arc;
use yahui_client::account_usage::{AccountUsageSnapshot, AgentUsageView, MachineUsageView};
use yahui_protocol::account_usage::{AgentUsageReading, UsageAccount, UsageAssignment};
use yahui_protocol::{ApiError, MachineId};

/// Which machine reads an agent, and how often.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsageAssignmentRecord {
    pub agent: String,
    pub machine_id: String,
    pub interval_s: u32,
}

impl From<&UsageAssignment> for UsageAssignmentRecord {
    fn from(a: &UsageAssignment) -> Self {
        UsageAssignmentRecord {
            agent: a.agent.clone(),
            machine_id: a.machine_id.to_string(),
            interval_s: a.interval_s,
        }
    }
}

/// One account of an agent as tokscale read it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct UsageAccountRecord {
    /// The account as the login names it (an e-mail address). Shown only.
    pub label: Option<String>,
    /// The subscription ("Max 5x", "Pro").
    pub plan: Option<String>,
    /// In tokscale's order; `window` is `five_hour`, `seven_day` or
    /// tokscale's own label; `group` and `group_name` say which quota group
    /// a window meters (agy's groups).
    pub windows: Vec<RateLimitWindowRecord>,
}

impl From<&UsageAccount> for UsageAccountRecord {
    fn from(a: &UsageAccount) -> Self {
        UsageAccountRecord {
            label: a.label.clone(),
            plan: a.plan.clone(),
            windows: a.windows.iter().map(Into::into).collect(),
        }
    }
}

/// The assigned machine's reading of an agent.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AgentUsageReadingRecord {
    /// `waiting`, `installing`, `ok`, `signed_out`, `provider_error`,
    /// `tool_failed`, `offline` (an open vocabulary).
    pub status: String,
    /// RFC 3339: when the last attempt ended.
    pub attempted_at: Option<String>,
    /// RFC 3339: when `accounts` were read.
    pub read_at: Option<String>,
    /// `provider_error`: tokscale's words.
    pub message: Option<String>,
    pub accounts: Vec<UsageAccountRecord>,
}

impl From<&AgentUsageReading> for AgentUsageReadingRecord {
    fn from(r: &AgentUsageReading) -> Self {
        AgentUsageReadingRecord {
            status: r.status.as_str().to_owned(),
            attempted_at: r.attempted_at.clone(),
            read_at: r.read_at.clone(),
            message: r.message.clone(),
            accounts: r.accounts.iter().map(Into::into).collect(),
        }
    }
}

/// One agent kind a source can read.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AgentAccountUsageRecord {
    pub kind: String,
    pub name: String,
    /// `None`: not read anywhere (Off).
    pub assignment: Option<UsageAssignmentRecord>,
    /// With an assignment: the assigned machine's reading only.
    pub reading: Option<AgentUsageReadingRecord>,
}

impl From<&AgentUsageView> for AgentAccountUsageRecord {
    fn from(a: &AgentUsageView) -> Self {
        AgentAccountUsageRecord {
            kind: a.kind.clone(),
            name: a.name.clone(),
            assignment: a.assignment.as_ref().map(Into::into),
            reading: a.reading.as_ref().map(Into::into),
        }
    }
}

/// A machine's tokscale.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsageToolRecord {
    /// `absent`, `installing`, `ready`, `failed` (an open vocabulary).
    pub state: String,
    /// Installed now.
    pub version: Option<String>,
    /// The registry's newest, as last read.
    pub latest: Option<String>,
    /// RFC 3339: when `latest` was read.
    pub checked_at: Option<String>,
    /// With `failed`: `unsupported_platform`, `proxy_failed`,
    /// `download_failed`, `integrity_mismatch`, `install_failed`,
    /// `run_failed`, `output_unreadable` (open).
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

/// One machine that speaks `account_usage`, as last heard.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MachineUsageRecord {
    pub machine_id: String,
    /// A route reaches it now (else its last state).
    pub reachable: bool,
    /// The revision of its copy of the settings.
    pub revision: String,
    pub tool: UsageToolRecord,
}

impl From<&MachineUsageView> for MachineUsageRecord {
    fn from(m: &MachineUsageView) -> Self {
        let t = &m.tool;
        MachineUsageRecord {
            machine_id: m.machine_id.to_string(),
            reachable: m.reachable,
            revision: m.revision.to_string(),
            tool: UsageToolRecord {
                state: t.state.as_str().to_owned(),
                version: t.version.clone(),
                latest: t.latest.clone(),
                checked_at: t.checked_at.clone(),
                error_code: t.error.as_ref().map(|e| e.code.as_str().to_owned()),
                error_message: t.error.as_ref().map(|e| e.message.clone()),
            },
        }
    }
}

/// Account usage as the client shows it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AccountUsageRecord {
    /// The revision of the settings in force (the newest copy).
    pub revision: String,
    /// The tokscale version every source runs.
    pub tool_version: String,
    /// Per agent kind the sources can read (their order).
    pub agents: Vec<AgentAccountUsageRecord>,
    /// Every machine heard from, by id.
    pub machines: Vec<MachineUsageRecord>,
    /// The newest tokscale version any machine's registry check gave.
    pub latest_tool_version: Option<String>,
    /// A connected hub takes this device's writes (a control device).
    pub writable: bool,
}

impl From<&AccountUsageSnapshot> for AccountUsageRecord {
    fn from(s: &AccountUsageSnapshot) -> Self {
        AccountUsageRecord {
            revision: s.settings.revision.to_string(),
            tool_version: s.settings.tool_version().to_owned(),
            agents: s.agents.iter().map(Into::into).collect(),
            machines: s.machines.iter().map(Into::into).collect(),
            latest_tool_version: s.latest_tool_version.clone(),
            writable: s.writable,
        }
    }
}

/// A refused account usage write or check.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum AccountUsageWriteError {
    /// `code`: `invalid_settings`, `forbidden`, `runtime_offline`,
    /// `protocol_unavailable`, the library's `no_route`, or `internal` /
    /// `shutdown` (open; compare as strings).
    #[error("{code}: {message}")]
    Failed {
        code: String,
        message: String,
        retry: Option<String>,
    },
}

impl From<ApiError> for AccountUsageWriteError {
    fn from(e: ApiError) -> Self {
        AccountUsageWriteError::Failed {
            code: e.code.as_str().to_owned(),
            message: e.message,
            retry: Some(e.retry.as_str().to_owned()),
        }
    }
}

impl From<FfiError> for AccountUsageWriteError {
    fn from(e: FfiError) -> Self {
        let code = match e {
            FfiError::Shutdown => "shutdown",
            _ => "internal",
        };
        AccountUsageWriteError::Failed {
            code: code.into(),
            message: e.to_string(),
            retry: None,
        }
    }
}

#[uniffi::export]
impl YahuiClient {
    /// Watches account usage on every machine that speaks it (idempotent).
    pub fn watch_account_usage(&self) {
        let _g = self.rt().handle().enter();
        self.inner_client().watch_account_usage();
    }

    /// Account usage now: the settings in force, per agent its assignment
    /// and the assigned machine's reading, per machine its tokscale.
    pub fn account_usage(&self) -> AccountUsageRecord {
        AccountUsageRecord::from(&self.inner_client().account_usage())
    }

    /// Assigns `agent` to `machine_id` (`None`: Off) at `interval_s`
    /// (`None`: the assignment's own, or 600 s for a new one). Written to
    /// every machine; what the sources do arrives as
    /// `AccountUsageChanged`.
    pub fn account_usage_assign(
        &self,
        agent: String,
        machine_id: Option<String>,
        interval_s: Option<u32>,
    ) -> Result<(), AccountUsageWriteError> {
        let _g = self.rt().handle().enter();
        let m = machine_id.map(MachineId::from);
        self.inner_client()
            .account_usage_assign(&agent, m.as_ref(), interval_s)?;
        Ok(())
    }

    /// Sets the tokscale version every source runs (Update).
    pub fn account_usage_set_tool_version(&self, version: String) -> Result<(), AccountUsageWriteError> {
        let _g = self.rt().handle().enter();
        self.inner_client()
            .account_usage_set_tool_version(&version)?;
        Ok(())
    }

    /// Check Now: every assigned machine checks the registry, retries a
    /// failed install and reads its agents now. Returns how many machines
    /// were asked.
    pub async fn account_usage_check(self: Arc<Self>) -> Result<u32, AccountUsageWriteError> {
        let c = self.inner_client().clone();
        Ok(self
            .rt()
            .run(async move { c.account_usage_check().await })
            .await??)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use yahui_client::account_usage::AccountUsageBook;
    use yahui_protocol::account_usage::AccountUsageState;
    use yahui_protocol::agent::RateLimitWindow;

    /// An account's windows cross with their quota group and period; a
    /// window without them crosses without them.
    #[test]
    fn groups_and_periods_cross_the_boundary() {
        let w = |window: &str, group: Option<(&str, &str)>, period_s: Option<u64>| RateLimitWindow {
            window: window.into(),
            group: group.map(|g| g.0.into()),
            group_name: group.map(|g| g.1.into()),
            used_percent: Some(10.0),
            resets_at: Some("2030-01-01T15:00:00Z".into()),
            period_s,
            observed_at: Some("2030-01-01T10:00:00Z".into()),
        };
        let a = UsageAccount {
            label: None,
            plan: None,
            windows: vec![
                w("seven_day", Some(("group-a", "Group A")), Some(604_800)),
                w("five_hour", Some(("group-b", "Group B")), Some(18_000)),
                w("Monthly", None, None),
            ],
        };
        let r = UsageAccountRecord::from(&a);
        let seen: Vec<_> = r
            .windows
            .iter()
            .map(|w| (w.window.as_str(), w.group.as_deref(), w.group_name.as_deref(), w.period_s))
            .collect();
        assert_eq!(
            seen,
            [
                ("seven_day", Some("group-a"), Some("Group A"), Some(604_800)),
                ("five_hour", Some("group-b"), Some("Group B"), Some(18_000)),
                ("Monthly", None, None, None),
            ]
        );
        assert_eq!(r.windows[0].resets_at.as_deref(), Some("2030-01-01T15:00:00Z"));
    }

    /// The fixture's machine B crosses the boundary: names, assignments,
    /// readings with several accounts, plans and labels, the tool.
    #[test]
    fn the_projection_crosses_the_boundary() {
        let v: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../yahui-protocol/tests/fixtures/account_usage.json"
        )))
        .unwrap();
        let st: AccountUsageState = serde_json::from_value(v["watch_result"]["state"].clone()).unwrap();
        let mut b = AccountUsageBook::default();
        b.install(&"mach_b".into(), st, true);
        let snap = AccountUsageSnapshot {
            settings: b.newest(),
            agents: b.agents(),
            machines: b.machines(),
            latest_tool_version: b.latest_tool_version(),
            writable: true,
        };
        let r = AccountUsageRecord::from(&snap);
        assert_eq!(r.revision, "1796811000000");
        assert_eq!(r.tool_version, "4.25.0");
        assert_eq!(r.latest_tool_version.as_deref(), Some("4.26.1"));
        let claude = &r.agents[0];
        assert_eq!((claude.kind.as_str(), claude.name.as_str()), ("claude", "Claude Code"));
        assert_eq!(
            claude.assignment,
            Some(UsageAssignmentRecord {
                agent: "claude".into(),
                machine_id: "mach_b".into(),
                interval_s: 600
            })
        );
        let reading = claude.reading.as_ref().unwrap();
        assert_eq!(reading.status, "ok");
        assert_eq!(reading.accounts[0].plan.as_deref(), Some("Max 5x"));
        assert_eq!(reading.accounts[0].label.as_deref(), Some("user@example.com"));
        assert_eq!(reading.accounts[0].windows[2].window, "Opus");
        let agy = r.agents.iter().find(|a| a.kind == "agy").unwrap();
        let agy = agy.reading.as_ref().unwrap();
        assert_eq!(agy.accounts.len(), 1, "one account, its quota groups in its windows");
        assert_eq!(agy.accounts[0].windows.len(), 4);
        let codex = r.agents.iter().find(|a| a.kind == "codex").unwrap();
        assert_eq!(codex.reading.as_ref().unwrap().accounts.len(), 2);
        assert_eq!(
            codex.reading.as_ref().unwrap().message.as_deref(),
            Some("usage endpoint answered 503")
        );
        let grok = r.agents.iter().find(|a| a.kind == "grok").unwrap();
        assert_eq!(grok.reading.as_ref().unwrap().status, "waiting");
        assert_eq!(r.machines.len(), 1);
        assert_eq!(r.machines[0].tool.state, "ready");
        assert_eq!(r.machines[0].tool.version.as_deref(), Some("4.25.0"));
        assert!(r.machines[0].reachable);
        let e = AccountUsageWriteError::from(ApiError::new(
            yahui_protocol::error::ApiErrorCode::InvalidSettings,
            "bad",
            yahui_protocol::error::Retry::Never,
        ));
        assert_eq!(
            e,
            AccountUsageWriteError::Failed {
                code: "invalid_settings".into(),
                message: "bad".into(),
                retry: Some("never".into())
            }
        );
    }
}
