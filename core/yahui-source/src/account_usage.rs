//! Account usage on this machine (`account_usage.*`,
//! protocol/account-usage.md): this source's copy of the settings, its
//! tokscale, and the readings of the agents assigned to it.
//!
//! - **Settings.** `<state-dir>/account-usage.json` (`{"settings": …}`,
//!   0600, written atomically). A write is kept only when its revision is
//!   higher than the copy's; repeating one changes nothing. A file that
//!   cannot be read is set aside as `account-usage.json.bad`.
//! - **Readings** live in memory only. After a start every assigned agent is
//!   `waiting` until its first run, which is due at once.
//! - **Schedule.** Each assigned agent is due at its own interval. One
//!   loop ([`AccountUsage::run`]) does everything, so at most one tokscale
//!   runs at a time on the machine. A run that is due for one agent also
//!   answers for every assigned agent due within `COALESCE_S`; each of them
//!   is next due one interval after that run. `check` makes every assigned
//!   agent due now.
//! - **Install** only while an agent is assigned here: the settings'
//!   version, when it is not the one installed. A failed install is retried
//!   after [`INSTALL_RETRY`], at once on `check` or a new version. While a
//!   newer version is not in place, the installed one keeps running.
//! - **Latest version** when installing, on `check`, and at most once a day
//!   while an agent is assigned here ([`LATEST_EVERY`]).
//! - **State.** After every change the whole [`AccountUsageState`] goes to
//!   every watcher (`account_usage.changed`); a change that leaves the state
//!   as it was sends nothing.

use crate::backend::BoxFuture;
use crate::engine::WatchQueue;
use crate::store::write_atomic;
use crate::tokscale::{parse_usage, ProviderReading, Tokscale};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;
use tracing::{info, warn};
use yahui_protocol::account_usage::{
    AccountUsageState, AccountUsageWatchResult, AgentUsageReading, ReadingStatus, ToolError,
    ToolErrorCode, ToolState, UsageAgent, UsageSettings, UsageTool, ACCOUNT_USAGE_CHANGED,
    COALESCE_S, GROK,
};
use yahui_protocol::{ApiError, ApiErrorCode, MachineId, Retry, WatchId};

/// The settings file's name in the state directory.
pub const FILE_NAME: &str = "account-usage.json";
/// The tools directory's name in the state directory.
pub const TOOLS_DIR: &str = "tools";
/// A failed install is tried again after this long (sooner on `check` or a
/// new version).
pub const INSTALL_RETRY: Duration = Duration::from_secs(15 * 60);
/// The registry's latest version is read at most this often by itself.
pub const LATEST_EVERY: Duration = Duration::from_secs(24 * 3600);

/// The agents a source can read the account usage of, with their names.
pub fn agents() -> Vec<UsageAgent> {
    [
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("agy", "Antigravity CLI"),
        (GROK, "Grok Build"),
    ]
    .into_iter()
    .map(|(kind, name)| UsageAgent {
        kind: kind.into(),
        name: name.into(),
    })
    .collect()
}

/// What the service needs of tokscale: install, latest version, run.
pub trait Tool: Send + Sync {
    /// The version installed now.
    fn installed(&self) -> Option<String>;
    /// Installs `version`; answers the version installed after it.
    fn install<'a>(&'a self, version: &'a str) -> BoxFuture<'a, Result<String, ToolError>>;
    /// The registry's latest version.
    fn latest(&self) -> BoxFuture<'_, Result<String, ToolError>>;
    /// One `usage --json` run: its output.
    fn run(&self) -> BoxFuture<'_, Result<Vec<u8>, ToolError>>;
}

impl Tool for Tokscale {
    fn installed(&self) -> Option<String> {
        crate::tokscale::read_installed(&self.dir).map(|i| i.version)
    }

    fn install<'a>(&'a self, version: &'a str) -> BoxFuture<'a, Result<String, ToolError>> {
        Box::pin(async move {
            let package = crate::tokscale::platform_package(std::env::consts::OS, std::env::consts::ARCH)
                .ok_or_else(|| ToolError {
                    code: ToolErrorCode::UnsupportedPlatform,
                    message: format!(
                        "tokscale has no package for {} on {}",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ),
                })?;
            info!(%package, version, "installing tokscale");
            let i = self.registry.install(&self.dir, &package, version).await?;
            info!(version = %i.version, "tokscale installed");
            Ok(i.version)
        })
    }

    fn latest(&self) -> BoxFuture<'_, Result<String, ToolError>> {
        Box::pin(self.registry.latest())
    }

    fn run(&self) -> BoxFuture<'_, Result<Vec<u8>, ToolError>> {
        Box::pin(async move {
            let proxy = self
                .registry
                .proxy
                .clone()
                .unwrap_or_else(crate::proxy::system_proxy);
            // tokscale would go direct where the source cannot say which
            // proxy to use: it does not run.
            if let crate::proxy::SystemProxy::Unusable(why) = &proxy {
                return Err(ToolError {
                    code: ToolErrorCode::ProxyFailed,
                    message: why.clone(),
                });
            }
            crate::tokscale::run(&self.dir.join(crate::tokscale::BIN_NAME), &proxy.child_env()).await
        })
    }
}

/// No tokscale (a source without a tools directory: tests).
#[derive(Debug, Default)]
pub struct NoTool;

impl Tool for NoTool {
    fn installed(&self) -> Option<String> {
        None
    }
    fn install<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String, ToolError>> {
        Box::pin(async {
            Err(ToolError {
                code: ToolErrorCode::InstallFailed,
                message: "this source has no tools directory".into(),
            })
        })
    }
    fn latest(&self) -> BoxFuture<'_, Result<String, ToolError>> {
        Box::pin(async {
            Err(ToolError {
                code: ToolErrorCode::DownloadFailed,
                message: "this source does not reach the registry".into(),
            })
        })
    }
    fn run(&self) -> BoxFuture<'_, Result<Vec<u8>, ToolError>> {
        Box::pin(async {
            Err(ToolError {
                code: ToolErrorCode::RunFailed,
                message: "this source has no tokscale".into(),
            })
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    settings: UsageSettings,
}

struct Inner {
    settings: UsageSettings,
    installed: Option<String>,
    installing: bool,
    install_error: Option<ToolError>,
    /// When the last install failed, and for which version.
    install_failed: Option<(Instant, String)>,
    run_error: Option<ToolError>,
    latest: Option<String>,
    checked_at: Option<String>,
    latest_read: Option<Instant>,
    /// `check` asked: everything now.
    check: bool,
    readings: HashMap<String, AgentUsageReading>,
    due: HashMap<String, Instant>,
    watchers: Vec<Arc<WatchQueue>>,
    /// The state the watchers last got.
    sent: Option<AccountUsageState>,
}

/// This machine's account usage. `path: None` keeps the settings in memory
/// only (tests).
pub struct AccountUsage {
    machine: MachineId,
    path: Option<PathBuf>,
    epoch: String,
    queue_bytes: usize,
    tool: Arc<dyn Tool>,
    inner: Mutex<Inner>,
    wake: Notify,
}

impl std::fmt::Debug for AccountUsage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountUsage").field("path", &self.path).finish()
    }
}

fn now_text() -> String {
    crate::time::now_rfc3339()
}

/// Reads the settings file. Missing: the default (never written). Not
/// readable or not valid: set aside as `.bad`, and the default.
fn load(path: &Path) -> UsageSettings {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return UsageSettings::default(),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "account usage settings unreadable");
            set_aside(path);
            return UsageSettings::default();
        }
    };
    match serde_json::from_slice::<Stored>(&bytes) {
        Ok(s) if s.settings.validate().is_ok() => s.settings,
        _ => {
            warn!(path = %path.display(), "account usage settings are not valid; starting without");
            set_aside(path);
            UsageSettings::default()
        }
    }
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    if let Err(e) = std::fs::rename(path, &bad) {
        warn!(path = %path.display(), error = %e, "could not set the account usage settings aside");
    }
}

/// The reading of one agent after a run that returned `entries` (every
/// provider object of the output).
fn apply(prev: Option<&AgentUsageReading>, agent: &str, entries: &[ProviderReading], at: &str) -> AgentUsageReading {
    let mine: Vec<&ProviderReading> = entries.iter().filter(|e| e.agent == agent).collect();
    let mut r = prev.cloned().unwrap_or_else(|| AgentUsageReading {
        agent: agent.into(),
        status: ReadingStatus::Waiting,
        attempted_at: None,
        read_at: None,
        message: None,
        accounts: Vec::new(),
    });
    r.attempted_at = Some(at.into());
    r.message = None;
    let accounts: Vec<_> = mine.iter().filter_map(|e| e.account.as_ref().ok().cloned()).collect();
    if mine.is_empty() {
        r.status = ReadingStatus::SignedOut;
        r.accounts.clear();
        r.read_at = Some(at.into());
    } else if !accounts.is_empty() {
        r.status = ReadingStatus::Ok;
        r.accounts = accounts;
        r.read_at = Some(at.into());
    } else {
        r.status = ReadingStatus::ProviderError;
        r.message = mine.iter().find_map(|e| e.account.as_ref().err().cloned());
    }
    r
}

impl AccountUsage {
    /// Opens the service. `epoch` is the source's cache epoch; `queue_bytes`
    /// bounds each watch's queue.
    pub fn open(
        machine: MachineId,
        path: Option<PathBuf>,
        epoch: String,
        queue_bytes: usize,
        tool: Arc<dyn Tool>,
    ) -> AccountUsage {
        let settings = path.as_deref().map(load).unwrap_or_default();
        let now = Instant::now();
        let due = settings
            .assigned_to(&machine)
            .map(|a| (a.agent.clone(), now))
            .collect();
        let installed = tool.installed();
        if path.is_some() {
            info!(
                revision = %settings.revision,
                assigned = settings.assigned_to(&machine).count(),
                installed = installed.as_deref().unwrap_or("none"),
                "account usage opened"
            );
        }
        AccountUsage {
            machine,
            path,
            epoch,
            queue_bytes,
            tool,
            inner: Mutex::new(Inner {
                settings,
                installed,
                installing: false,
                install_error: None,
                install_failed: None,
                run_error: None,
                latest: None,
                checked_at: None,
                latest_read: None,
                check: false,
                readings: HashMap::new(),
                due,
                watchers: Vec::new(),
                sent: None,
            }),
            wake: Notify::new(),
        }
    }

    fn state_of(&self, st: &Inner) -> AccountUsageState {
        let error = st.install_error.clone().or_else(|| st.run_error.clone());
        let state = if st.installing {
            ToolState::Installing
        } else if error.is_some() {
            ToolState::Failed
        } else if st.installed.is_some() {
            ToolState::Ready
        } else {
            ToolState::Absent
        };
        let readings = st
            .settings
            .assigned_to(&self.machine)
            .map(|a| {
                st.readings.get(&a.agent).cloned().unwrap_or_else(|| AgentUsageReading {
                    agent: a.agent.clone(),
                    status: if st.installing {
                        ReadingStatus::Installing
                    } else {
                        ReadingStatus::Waiting
                    },
                    attempted_at: None,
                    read_at: None,
                    message: None,
                    accounts: Vec::new(),
                })
            })
            .collect();
        AccountUsageState {
            settings: st.settings.clone(),
            agents: agents(),
            tool: UsageTool {
                state,
                version: st.installed.clone(),
                latest: st.latest.clone(),
                checked_at: st.checked_at.clone(),
                error,
            },
            readings,
        }
    }

    /// The state now.
    pub fn state(&self) -> AccountUsageState {
        self.state_of(&self.inner.lock().unwrap())
    }

    /// The settings copy this source holds.
    pub fn settings(&self) -> UsageSettings {
        self.inner.lock().unwrap().settings.clone()
    }

    /// Sends the state to every watcher when it changed.
    fn publish(&self, st: &mut Inner) {
        let state = self.state_of(st);
        if st.sent.as_ref() == Some(&state) {
            return;
        }
        let data: Arc<RawValue> =
            Arc::from(serde_json::value::to_raw_value(&state).expect("account usage serializes"));
        st.watchers.retain(|q| q.push(ACCOUNT_USAGE_CHANGED, &data));
        st.sent = Some(state);
    }

    /// `account_usage.watch`: the state now (`seq` 0) and the queue its
    /// `account_usage.changed` events go through.
    pub fn watch(&self, watch_id: WatchId, conn: Arc<Notify>) -> (AccountUsageWatchResult, Arc<WatchQueue>) {
        let mut st = self.inner.lock().unwrap();
        let q = Arc::new(WatchQueue::new(
            watch_id.clone(),
            self.epoch.clone(),
            self.queue_bytes,
            conn,
        ));
        st.watchers.retain(|w| !w.is_closed());
        st.watchers.push(q.clone());
        let state = self.state_of(&st);
        st.sent = Some(state.clone());
        (
            AccountUsageWatchResult {
                watch_id,
                cache_epoch: self.epoch.clone(),
                seq: 0.into(),
                state,
            },
            q,
        )
    }

    /// `account_usage.configure`: keeps `settings` when it is newer than the
    /// copy; answers the copy held after it. Blocking (file I/O): call it
    /// off the async workers.
    pub fn configure(&self, settings: UsageSettings) -> Result<UsageSettings, ApiError> {
        settings.validate()?;
        let mut st = self.inner.lock().unwrap();
        if !settings.newer_than(&st.settings) {
            return Ok(st.settings.clone());
        }
        if let Some(p) = &self.path {
            let bytes = serde_json::to_vec(&Stored {
                settings: settings.clone(),
            })
            .expect("settings serialize");
            if let Err(e) = write_atomic(p, &bytes) {
                warn!(error = %e, "account usage settings write failed");
                return Err(ApiError::new(
                    ApiErrorCode::Unknown("io_error".into()),
                    "the account usage settings could not be written",
                    Retry::Safe,
                ));
            }
        }
        let old = std::mem::replace(&mut st.settings, settings);
        let now = Instant::now();
        let mine: Vec<(String, u32)> = st
            .settings
            .assigned_to(&self.machine)
            .map(|a| (a.agent.clone(), a.interval_s))
            .collect();
        st.due.retain(|agent, _| mine.iter().any(|(a, _)| a == agent));
        st.readings.retain(|agent, _| mine.iter().any(|(a, _)| a == agent));
        for (agent, interval) in &mine {
            let was = old.assigned_to(&self.machine).find(|a| &a.agent == agent);
            match was {
                // Newly assigned here: read it now.
                None => {
                    st.due.insert(agent.clone(), now);
                }
                // A shorter interval brings the next reading closer.
                Some(w) if w.interval_s != *interval => {
                    let sooner = now + Duration::from_secs(u64::from(*interval));
                    let d = st.due.entry(agent.clone()).or_insert(sooner);
                    if sooner < *d {
                        *d = sooner;
                    }
                }
                Some(_) => {}
            }
        }
        if old.tool_version() != st.settings.tool_version() {
            st.install_failed = None;
        }
        info!(revision = %st.settings.revision, assigned = mine.len(), "account usage settings changed");
        self.publish(&mut st);
        let held = st.settings.clone();
        drop(st);
        self.wake.notify_one();
        Ok(held)
    }

    /// `account_usage.check`: the latest version, a failed install again,
    /// and every agent assigned here, now.
    pub fn check(&self) {
        let mut st = self.inner.lock().unwrap();
        st.check = true;
        st.install_failed = None;
        let now = Instant::now();
        let mine: Vec<String> = st.settings.assigned_to(&self.machine).map(|a| a.agent.clone()).collect();
        for a in mine {
            st.due.insert(a, now);
        }
        drop(st);
        self.wake.notify_one();
    }

    /// When the loop has something to do next; `None`: nothing until a
    /// change or a `check`.
    fn next_wake(&self) -> Option<Instant> {
        let st = self.inner.lock().unwrap();
        let now = Instant::now();
        if st.check {
            return Some(now);
        }
        let mine: Vec<&str> = st.settings.assigned_to(&self.machine).map(|a| a.agent.as_str()).collect();
        if mine.is_empty() {
            return None;
        }
        let mut next = mine.iter().filter_map(|a| st.due.get(*a).copied()).min();
        let mut at = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if st.installed.as_deref() != Some(st.settings.tool_version()) {
            at(match &st.install_failed {
                Some((when, v)) if v == st.settings.tool_version() => *when + INSTALL_RETRY,
                _ => now,
            });
        }
        at(st.latest_read.map_or(now, |t| t + LATEST_EVERY));
        next
    }

    /// Runs the schedule until the task is dropped.
    pub async fn run(self: Arc<Self>) {
        loop {
            let notified = self.wake.notified();
            match self.next_wake() {
                Some(t) if t <= Instant::now() => {}
                Some(t) => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(t) => {}
                        _ = notified => {}
                    }
                    continue;
                }
                None => {
                    notified.await;
                    continue;
                }
            }
            self.tick().await;
        }
    }

    /// One pass: latest version, install, and a run for the agents due.
    pub async fn tick(&self) {
        let (assigned, check, wanted, need_install, need_latest) = {
            let mut st = self.inner.lock().unwrap();
            let now = Instant::now();
            let check = std::mem::take(&mut st.check);
            let assigned = st.settings.assigned_to(&self.machine).count() > 0;
            let wanted = st.settings.tool_version().to_owned();
            let need_install = assigned
                && st.installed.as_deref() != Some(wanted.as_str())
                && match &st.install_failed {
                    Some((when, v)) if *v == wanted => now >= *when + INSTALL_RETRY,
                    _ => true,
                };
            let need_latest = check
                || need_install
                || (assigned && st.latest_read.is_none_or(|t| now >= t + LATEST_EVERY));
            (assigned, check, wanted, need_install, need_latest)
        };
        if !assigned && !check {
            return;
        }
        if need_latest {
            let r = self.tool.latest().await;
            let mut st = self.inner.lock().unwrap();
            st.latest_read = Some(Instant::now());
            match r {
                Ok(v) => {
                    st.latest = Some(v);
                    st.checked_at = Some(now_text());
                }
                Err(e) => warn!(code = %e.code.as_str(), message = %e.message, "tokscale's latest version not read"),
            }
            self.publish(&mut st);
        }
        if need_install {
            {
                let mut st = self.inner.lock().unwrap();
                st.installing = true;
                self.publish(&mut st);
            }
            let r = self.tool.install(&wanted).await;
            let mut st = self.inner.lock().unwrap();
            st.installing = false;
            match r {
                Ok(v) => {
                    st.installed = Some(v);
                    st.install_error = None;
                    st.install_failed = None;
                }
                Err(e) => {
                    warn!(code = %e.code.as_str(), message = %e.message, version = %wanted, "tokscale install failed");
                    st.install_error = Some(e);
                    st.install_failed = Some((Instant::now(), wanted.clone()));
                }
            }
            self.publish(&mut st);
        }
        // The agents due now or within the coalescing window.
        let due: Vec<String> = {
            let st = self.inner.lock().unwrap();
            let horizon = Instant::now() + Duration::from_secs(u64::from(COALESCE_S));
            st.settings
                .assigned_to(&self.machine)
                .filter(|a| check || st.due.get(&a.agent).is_none_or(|d| *d <= horizon))
                .map(|a| a.agent.clone())
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let installed = self.inner.lock().unwrap().installed.is_some();
        let outcome = if installed {
            self.tool.run().await
        } else {
            Err(self.inner.lock().unwrap().install_error.clone().unwrap_or(ToolError {
                code: ToolErrorCode::InstallFailed,
                message: "tokscale is not installed".into(),
            }))
        };
        let at = now_text();
        let parsed = outcome.and_then(|out| parse_usage(&out, &at));
        let mut st = self.inner.lock().unwrap();
        let now = Instant::now();
        match &parsed {
            Ok(_) => st.run_error = None,
            // Without a binary the install's error is the one to show.
            Err(e) if installed => {
                warn!(code = %e.code.as_str(), message = %e.message, "tokscale run failed");
                st.run_error = Some(e.clone());
            }
            Err(_) => {}
        }
        // Settings may have changed during the run: only agents still
        // assigned here get the result.
        let still: Vec<(String, u32)> = st
            .settings
            .assigned_to(&self.machine)
            .filter(|a| due.contains(&a.agent))
            .map(|a| (a.agent.clone(), a.interval_s))
            .collect();
        for (agent, interval) in still {
            let reading = match &parsed {
                Ok(entries) => apply(st.readings.get(&agent), &agent, entries, &at),
                Err(_) => {
                    let mut r = st.readings.get(&agent).cloned().unwrap_or_else(|| AgentUsageReading {
                        agent: agent.clone(),
                        status: ReadingStatus::Waiting,
                        attempted_at: None,
                        read_at: None,
                        message: None,
                        accounts: Vec::new(),
                    });
                    r.status = ReadingStatus::ToolFailed;
                    r.attempted_at = Some(at.clone());
                    r.message = None;
                    r
                }
            };
            st.readings.insert(agent.clone(), reading);
            st.due.insert(agent, now + Duration::from_secs(u64::from(interval)));
        }
        self.publish(&mut st);
    }

    /// Watchers still open (tests).
    pub fn watcher_count(&self) -> usize {
        let mut st = self.inner.lock().unwrap();
        st.watchers.retain(|w| !w.is_closed());
        st.watchers.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use yahui_protocol::account_usage::UsageAssignment;
    use yahui_protocol::Revision;

    /// A tokscale whose answers the test sets; counts what it was asked.
    #[derive(Default)]
    struct FakeTool {
        installed: Mutex<Option<String>>,
        install_result: Mutex<Option<ToolError>>,
        output: Mutex<Option<Result<Vec<u8>, ToolError>>>,
        installs: Mutex<Vec<String>>,
        runs: AtomicUsize,
        latests: AtomicUsize,
    }

    impl FakeTool {
        fn with_output(name: &str) -> Arc<FakeTool> {
            let t = FakeTool::default();
            *t.output.lock().unwrap() = Some(Ok(fixture(name)));
            Arc::new(t)
        }
        fn runs(&self) -> usize {
            self.runs.load(Ordering::SeqCst)
        }
    }

    impl Tool for FakeTool {
        fn installed(&self) -> Option<String> {
            self.installed.lock().unwrap().clone()
        }
        fn install<'a>(&'a self, version: &'a str) -> BoxFuture<'a, Result<String, ToolError>> {
            Box::pin(async move {
                self.installs.lock().unwrap().push(version.into());
                if let Some(e) = self.install_result.lock().unwrap().clone() {
                    return Err(e);
                }
                *self.installed.lock().unwrap() = Some(version.into());
                Ok(version.into())
            })
        }
        fn latest(&self) -> BoxFuture<'_, Result<String, ToolError>> {
            self.latests.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok("4.26.1".into()) })
        }
        fn run(&self) -> BoxFuture<'_, Result<Vec<u8>, ToolError>> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            let out = self.output.lock().unwrap().clone().unwrap_or(Ok(b"[]".to_vec()));
            Box::pin(async move { out })
        }
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tokscale").join(name)).unwrap()
    }

    const ME: &str = "m_me";

    fn settings(rev: u64, agents: &[(&str, &str, u32)]) -> UsageSettings {
        UsageSettings {
            revision: Revision::from(rev),
            tool_version: None,
            agents: agents
                .iter()
                .map(|(a, m, i)| UsageAssignment {
                    agent: (*a).into(),
                    machine_id: (*m).into(),
                    interval_s: *i,
                })
                .collect(),
        }
    }

    fn service(tool: Arc<FakeTool>) -> AccountUsage {
        AccountUsage::open(ME.into(), None, "c_test".into(), 1 << 20, tool)
    }

    fn reading<'a>(s: &'a AccountUsageState, agent: &str) -> &'a AgentUsageReading {
        s.readings.iter().find(|r| r.agent == agent).unwrap()
    }

    #[test]
    fn a_newer_copy_replaces_an_older_one_and_an_older_write_changes_nothing() {
        let u = service(Arc::new(FakeTool::default()));
        assert_eq!(u.settings(), UsageSettings::default());
        let s2 = settings(1_796_811_000_002, &[("claude", ME, 600)]);
        assert_eq!(u.configure(s2.clone()).unwrap(), s2);
        // An older or equal copy: the answer is the newer one held.
        let s1 = settings(1_796_811_000_001, &[("claude", "m_other", 600)]);
        assert_eq!(u.configure(s1).unwrap(), s2);
        let same_rev = settings(1_796_811_000_002, &[]);
        assert_eq!(u.configure(same_rev).unwrap(), s2);
        // Repeating the write changes nothing.
        assert_eq!(u.configure(s2.clone()).unwrap(), s2);
        // Invalid: refused.
        let e = u.configure(settings(0, &[])).unwrap_err();
        assert_eq!(e.code, ApiErrorCode::InvalidSettings);
        let e = u.configure(settings(1_796_811_000_009, &[("claude", ME, 10)])).unwrap_err();
        assert_eq!(e.code, ApiErrorCode::InvalidSettings);
        assert_eq!(u.settings(), s2);
    }

    #[test]
    fn the_settings_survive_a_restart_and_a_damaged_file_is_set_aside() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(FILE_NAME);
        let s = settings(1_796_811_000_000, &[("claude", ME, 600), ("grok", "m_other", 1800)]);
        {
            let u = AccountUsage::open(ME.into(), Some(path.clone()), "c".into(), 1 << 20, Arc::new(FakeTool::default()));
            assert!(!path.exists());
            u.configure(s.clone()).unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let u = AccountUsage::open(ME.into(), Some(path.clone()), "c".into(), 1 << 20, Arc::new(FakeTool::default()));
        assert_eq!(u.settings(), s);
        // After a restart the assigned agent waits for its first run.
        assert_eq!(reading(&u.state(), "claude").status, ReadingStatus::Waiting);
        std::fs::write(&path, b"{\"settings\": 7}").unwrap();
        let u = AccountUsage::open(ME.into(), Some(path.clone()), "c".into(), 1 << 20, Arc::new(FakeTool::default()));
        assert_eq!(u.settings(), UsageSettings::default());
        assert_eq!(std::fs::read(tmp.path().join("account-usage.json.bad")).unwrap(), b"{\"settings\": 7}");
    }

    #[test]
    fn the_state_lists_readings_of_this_machine_only_in_settings_order() {
        let u = service(Arc::new(FakeTool::default()));
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Absent);
        assert!(st.readings.is_empty());
        assert_eq!(st.agents.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(), ["claude", "codex", "agy", "grok"]);
        assert_eq!(st.agents[3].name, "Grok Build");
        u.configure(settings(1_796_811_000_000, &[("grok", ME, 600), ("claude", "m_other", 600), ("agy", ME, 600)])).unwrap();
        let st = u.state();
        assert_eq!(st.readings.iter().map(|r| r.agent.as_str()).collect::<Vec<_>>(), ["grok", "agy"]);
        assert!(st.readings.iter().all(|r| r.status == ReadingStatus::Waiting));
    }

    #[tokio::test(start_paused = true)]
    async fn a_first_tick_installs_reads_the_latest_and_reads_every_assigned_agent() {
        let tool = FakeTool::with_output("usage-all.json");
        let u = service(tool.clone());
        // Nothing assigned: nothing done, nothing downloaded.
        u.tick().await;
        assert!(tool.installs.lock().unwrap().is_empty());
        assert_eq!(tool.runs(), 0);
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600), ("agy", ME, 600), ("codex", "m_other", 300)])).unwrap();
        u.tick().await;
        assert_eq!(tool.installs.lock().unwrap().as_slice(), ["4.25.0"]);
        assert_eq!(tool.runs(), 1);
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Ready);
        assert_eq!(st.tool.version.as_deref(), Some("4.25.0"));
        assert_eq!(st.tool.latest.as_deref(), Some("4.26.1"));
        assert!(st.tool.checked_at.is_some());
        let claude = reading(&st, "claude");
        assert_eq!(claude.status, ReadingStatus::Ok);
        assert_eq!(claude.read_at, claude.attempted_at);
        assert_eq!(claude.accounts[0].plan.as_deref(), Some("Max 5x"));
        let agy = reading(&st, "agy");
        assert_eq!(agy.status, ReadingStatus::Ok);
        assert_eq!(agy.accounts.len(), 1, "one account, its quota groups in its windows");
        let groups: Vec<Option<&str>> = agy.accounts[0].windows.iter().map(|w| w.group.as_deref()).collect();
        assert_eq!(groups, [Some("gemini-models"), Some("gemini-models"), Some("claude-and-gpt-models"), Some("claude-and-gpt-models")]);
        assert_eq!(st.readings.len(), 2, "codex is read elsewhere");
    }

    #[tokio::test(start_paused = true)]
    async fn each_agent_keeps_its_interval_and_runs_within_a_minute_are_shared() {
        let tool = FakeTool::with_output("usage-all.json");
        let u = service(tool.clone());
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600), ("agy", ME, 630), ("grok", ME, 1200)])).unwrap();
        u.tick().await;
        assert_eq!(tool.runs(), 1);
        // Nothing due yet.
        tokio::time::advance(Duration::from_secs(300)).await;
        u.tick().await;
        assert_eq!(tool.runs(), 1);
        // At 600 s claude is due; agy (630 s) comes due within 60 s: one run
        // for both. grok (1200 s) is not read.
        tokio::time::advance(Duration::from_secs(300)).await;
        *tool.output.lock().unwrap() = Some(Ok(fixture("usage-errors.json")));
        u.tick().await;
        assert_eq!(tool.runs(), 2);
        let st = u.state();
        assert_eq!(reading(&st, "claude").status, ReadingStatus::ProviderError);
        assert_eq!(reading(&st, "agy").status, ReadingStatus::SignedOut, "read in the same run");
        assert_eq!(reading(&st, "grok").status, ReadingStatus::Ok, "not read: still the first run's");
        // Both are next due one interval after that run: at 1200 claude,
        // agy (1230) and grok (1200) share one run.
        assert_eq!(u.next_wake().unwrap() - Instant::now(), Duration::from_secs(600));
        tokio::time::advance(Duration::from_secs(600)).await;
        u.tick().await;
        assert_eq!(tool.runs(), 3);
        assert_eq!(u.next_wake().unwrap() - Instant::now(), Duration::from_secs(600));
        // check: everyone now.
        u.check();
        assert!(u.next_wake().unwrap() <= Instant::now());
        u.tick().await;
        assert_eq!(tool.runs(), 4);
        assert_eq!(tool.latests.load(Ordering::SeqCst), 2, "first install and the check");
    }

    #[tokio::test(start_paused = true)]
    async fn the_loop_runs_once_per_interval_and_wakes_on_a_new_assignment() {
        let tool = FakeTool::with_output("usage-all.json");
        let u = Arc::new(service(tool.clone()));
        let task = tokio::spawn(u.clone().run());
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(tool.runs(), 0, "nothing assigned");
        u.configure(settings(1_796_811_000_000, &[("codex", ME, 60)])).unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(tool.runs(), 1);
        tokio::time::sleep(Duration::from_secs(60 * 5 + 30)).await;
        assert_eq!(tool.runs(), 6, "every 60 s");
        // Moved to another machine: no more runs here.
        u.configure(settings(1_796_811_000_001, &[("codex", "m_other", 60)])).unwrap();
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert_eq!(tool.runs(), 6);
        assert!(u.state().readings.is_empty());
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn provider_errors_signed_out_and_kept_accounts() {
        let tool = FakeTool::with_output("usage-all.json");
        let u = service(tool.clone());
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600), ("codex", ME, 600), ("grok", ME, 600)])).unwrap();
        u.tick().await;
        let first = u.state();
        // Next run: Claude and Codex report errors; Grok is not in the output.
        *tool.output.lock().unwrap() = Some(Ok(br#"[{"provider":"Claude","error":"usage endpoint answered 503"},{"provider":"Codex","error":{"message":"token expired"}}]"#.to_vec()));
        tokio::time::advance(Duration::from_secs(600)).await;
        u.tick().await;
        let st = u.state();
        let claude = reading(&st, "claude");
        assert_eq!(claude.status, ReadingStatus::ProviderError);
        assert_eq!(claude.message.as_deref(), Some("usage endpoint answered 503"));
        // The last accounts read stay, with their time.
        assert_eq!(claude.accounts, reading(&first, "claude").accounts);
        assert_eq!(claude.read_at, reading(&first, "claude").read_at);
        assert!(claude.attempted_at.is_some());
        assert_eq!(reading(&st, "codex").message.as_deref(), Some("token expired"));
        let grok = reading(&st, "grok");
        assert_eq!(grok.status, ReadingStatus::SignedOut);
        assert!(grok.accounts.is_empty());
        assert_eq!(st.tool.state, ToolState::Ready);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_run_is_tool_failed_and_a_good_one_clears_it() {
        let tool = FakeTool::with_output("usage-all.json");
        let u = service(tool.clone());
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600)])).unwrap();
        u.tick().await;
        let ok = reading(&u.state(), "claude").clone();
        *tool.output.lock().unwrap() = Some(Ok(b"Error: something".to_vec()));
        u.check();
        u.tick().await;
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Failed);
        assert_eq!(st.tool.error.as_ref().unwrap().code, ToolErrorCode::OutputUnreadable);
        let r = reading(&st, "claude");
        assert_eq!(r.status, ReadingStatus::ToolFailed);
        assert_eq!(r.accounts, ok.accounts, "kept");
        *tool.output.lock().unwrap() = Some(Err(ToolError { code: ToolErrorCode::RunFailed, message: "ran too long".into() }));
        u.check();
        u.tick().await;
        assert_eq!(u.state().tool.error.unwrap().code, ToolErrorCode::RunFailed);
        *tool.output.lock().unwrap() = Some(Ok(fixture("usage-all.json")));
        u.check();
        u.tick().await;
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Ready);
        assert!(st.tool.error.is_none());
        assert_eq!(reading(&st, "claude").status, ReadingStatus::Ok);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_install_is_retried_later_or_on_check_and_an_older_install_keeps_running() {
        let tool = FakeTool::with_output("usage-all.json");
        *tool.install_result.lock().unwrap() = Some(ToolError { code: ToolErrorCode::ProxyFailed, message: "the system proxy refused".into() });
        let u = service(tool.clone());
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600)])).unwrap();
        u.tick().await;
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Failed);
        assert_eq!(st.tool.error.as_ref().unwrap().code, ToolErrorCode::ProxyFailed);
        assert_eq!(reading(&st, "claude").status, ReadingStatus::ToolFailed);
        assert_eq!(tool.runs(), 0, "nothing to run");
        // Due again at 600 s, but the retry waits for INSTALL_RETRY.
        tokio::time::advance(Duration::from_secs(600)).await;
        u.tick().await;
        assert_eq!(tool.installs.lock().unwrap().len(), 1);
        // check retries at once.
        *tool.install_result.lock().unwrap() = None;
        u.check();
        u.tick().await;
        assert_eq!(tool.installs.lock().unwrap().len(), 2);
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Ready);
        assert_eq!(reading(&st, "claude").status, ReadingStatus::Ok);
        // A new version that fails to install: the installed one keeps running.
        *tool.install_result.lock().unwrap() = Some(ToolError { code: ToolErrorCode::IntegrityMismatch, message: "mismatch".into() });
        let mut s = settings(1_796_811_000_001, &[("claude", ME, 600)]);
        s.tool_version = Some("4.26.1".into());
        u.configure(s).unwrap();
        u.check();
        u.tick().await;
        assert_eq!(tool.installs.lock().unwrap().as_slice(), ["4.25.0", "4.25.0", "4.26.1"]);
        let st = u.state();
        assert_eq!(st.tool.state, ToolState::Failed);
        assert_eq!(st.tool.version.as_deref(), Some("4.25.0"));
        assert_eq!(reading(&st, "claude").status, ReadingStatus::Ok, "read with the installed version");
    }

    #[tokio::test(start_paused = true)]
    async fn watchers_get_the_whole_state_after_each_change_and_nothing_for_no_change() {
        let tool = FakeTool::with_output("usage-all.json");
        let u = service(tool.clone());
        let (r, q) = u.watch("au1".into(), Arc::new(Notify::new()));
        assert_eq!(r.seq.as_str(), "0");
        assert_eq!(r.cache_epoch, "c_test");
        q.activate();
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600)])).unwrap();
        // The same write again: no event.
        u.configure(settings(1_796_811_000_000, &[("claude", ME, 600)])).unwrap();
        u.tick().await;
        let mut seen = Vec::new();
        while let (Some(ev), _) = q.pop() {
            assert_eq!(ev.r#type, ACCOUNT_USAGE_CHANGED);
            let s: AccountUsageState = serde_json::from_str(ev.data.get()).unwrap();
            seen.push((s.tool.state.as_str().to_owned(), s.readings.first().map(|r| r.status.as_str().to_owned())));
        }
        let w = |t: &str, r: &str| (t.to_owned(), Some(r.to_owned()));
        assert_eq!(
            seen,
            [
                w("absent", "waiting"),     // the settings
                w("absent", "waiting"),     // the latest version read
                w("installing", "installing"),
                w("ready", "waiting"),
                w("ready", "ok"),
            ]
        );
    }
}
