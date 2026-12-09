//! The Herdr backend of the Yahui source (docs/02-gateway/02.05 "Herdr",
//! 02.06 Herdr column; architecture §3.1, §6.4, §11.2).
//!
//! One runtime per configured Herdr session. The catalog comes from Herdr's
//! JSON API (`session.snapshot`, plus `layout.export` for multi-pane tabs
//! whose shape changed); Herdr's events are only invalidation hints. The
//! runtime epoch names one Herdr server process ([`epoch`]). Management
//! commands are translated to Herdr's API ([`commands`]). Everything is in
//! Herdr's native IDs; the engine derives public IDs.
//!
//! - [`mapping`]: pure Herdr ↔ catalog/command translations.
//! - [`epoch`]: server-instance evidence and the epoch.
//! - [`git`]: branch of a checkout (local read-only git, cached).
//! - [`session`]: one runtime: liveness, events, boot evidence, reads, commands.
//! - [`commands`]: management commands.
//! - [`view`]: terminal views (rendered mode), one ClientShell connection each.

pub mod commands;
pub mod epoch;
pub mod git;
pub mod mapping;
pub mod session;
pub mod view;

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use herdr_client::SessionSockets;
use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::ApiError;
use yahui_source::backend::{
    Backend, BackendError, BoxFuture, EventSink, NativeSnapshot, RuntimeInfo,
};
use yahui_source::view::{ViewHandle, ViewRequest, ViewSender};

pub use session::{Session, SessionConfig};

/// Name of Herdr's default session (upstream `session::DEFAULT_SESSION_NAME`).
pub const DEFAULT_SESSION: &str = herdr_client::session::DEFAULT_SESSION_NAME;

/// `yahui-gateway source` options of the Herdr backend.
#[derive(clap::Args, Clone, Debug)]
pub struct HerdrArgs {
    /// Herdr session to publish as a runtime (repeatable; `default` is
    /// Herdr's default session). Default: the default session only.
    #[arg(long = "herdr-session", value_name = "NAME")]
    pub herdr_sessions: Vec<String>,
    /// Safety-net interval of a full catalog re-read, in seconds.
    #[arg(long = "herdr-reconcile-secs", default_value_t = 30)]
    pub herdr_reconcile_secs: u64,
}

impl HerdrArgs {
    /// The same options as command-line arguments (for a daemon the bridge
    /// starts).
    pub fn to_argv(&self) -> Vec<OsString> {
        let mut v = Vec::new();
        for s in &self.herdr_sessions {
            v.push("--herdr-session".into());
            v.push(s.into());
        }
        v.push("--herdr-reconcile-secs".into());
        v.push(self.herdr_reconcile_secs.to_string().into());
        v
    }

    /// Session configurations: sockets resolved from this process's
    /// environment (`XDG_CONFIG_HOME`, `HOME`) as `herdr --session NAME`
    /// resolves them.
    pub fn sessions(&self) -> Result<Vec<SessionConfig>, String> {
        let mut names: Vec<String> = if self.herdr_sessions.is_empty() {
            vec![DEFAULT_SESSION.to_owned()]
        } else {
            self.herdr_sessions.clone()
        };
        let mut seen = std::collections::BTreeSet::new();
        names.retain(|n| seen.insert(n.clone()));
        let reconcile = Duration::from_secs(self.herdr_reconcile_secs.max(1));
        names
            .into_iter()
            .map(|name| {
                let sockets = SessionSockets::for_session(Some(&name))
                    .map_err(|e| format!("--herdr-session {name:?}: {e}"))?;
                Ok(SessionConfig {
                    name,
                    sockets,
                    reconcile,
                })
            })
            .collect()
    }

    /// The backend for these options.
    pub fn backend(&self) -> Result<Arc<dyn Backend>, String> {
        Ok(Arc::new(HerdrBackend::new(self.sessions()?)))
    }
}

/// The Herdr backend: one [`Session`] per configured Herdr session.
pub struct HerdrBackend {
    sessions: Vec<Arc<Session>>,
}

impl HerdrBackend {
    pub fn new(sessions: Vec<SessionConfig>) -> HerdrBackend {
        HerdrBackend {
            sessions: sessions.into_iter().map(Session::new).collect(),
        }
    }

    fn session(&self, name: &str) -> Option<&Arc<Session>> {
        self.sessions.iter().find(|s| s.name() == name)
    }
}

impl Backend for HerdrBackend {
    fn start(&self, sink: EventSink) {
        for s in &self.sessions {
            s.start(sink.clone());
        }
    }

    fn runtimes(&self) -> BoxFuture<'_, Result<Vec<RuntimeInfo>, BackendError>> {
        Box::pin(async move {
            let mut out = Vec::new();
            for s in &self.sessions {
                out.push(s.info().await);
            }
            Ok(out)
        })
    }

    fn snapshot<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<NativeSnapshot, BackendError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.snapshot().await,
                None => Err(BackendError(format!("no herdr session {session}"))),
            }
        })
    }

    fn execute<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        command: ManagementCommand,
    ) -> BoxFuture<'a, Result<ManagementResult, ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.execute(epoch, command).await,
                None => Err(mapping::target_stale(format!("no herdr session {session}"))),
            }
        })
    }

    fn worktree_list<'a>(
        &'a self,
        session: &'a str,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorktreeEntry>, ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.worktree_list(workspace).await,
                None => Err(mapping::target_stale(format!("no herdr session {session}"))),
            }
        })
    }

    fn open_view<'a>(
        &'a self,
        req: ViewRequest,
        events: ViewSender,
    ) -> BoxFuture<'a, Result<ViewHandle, ApiError>> {
        Box::pin(async move {
            match self.session(&req.session) {
                Some(s) => view::open(s.clone(), req, events).await,
                None => Err(mapping::target_stale(format!(
                    "no herdr session {}",
                    req.session
                ))),
            }
        })
    }

    /// Herdr's own facts about a terminal's pane: the agent it detected
    /// (`agent`), the session the agent reported (`agent_session`, fed by
    /// Herdr's agent integrations), and `pane.process_info` (the shell, the
    /// foreground processes, the TTY).
    fn agent_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: yahui_source::backend::AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.agent_input(terminal, input).await,
                None => Err(mapping::target_stale(format!("no herdr session {session}"))),
            }
        })
    }

    fn terminal_screen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<yahui_source::backend::ScreenText, ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.terminal_screen(terminal).await,
                None => Err(mapping::target_stale(format!("no herdr session {session}"))),
            }
        })
    }

    fn launch_agent<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        terminal: &'a str,
        line: &'a yahui_source::backend::LaunchLine,
        deadline: std::time::Instant,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.launch_agent(epoch, terminal, line, deadline).await,
                None => Err(mapping::target_stale(format!("no herdr session {session}"))),
            }
        })
    }

    fn launch_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: yahui_source::backend::AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => s.launch_input(terminal, input).await,
                None => Err(mapping::target_stale(format!("no herdr session {session}"))),
            }
        })
    }

    fn terminal_process<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Option<yahui_agents::binding::ProcessFacts>> {
        Box::pin(async move {
            let s = self.session(session)?;
            let snap = s.api().session_snapshot().await.ok()?;
            let pane = snap.panes.iter().find(|p| p.terminal_id == terminal)?;
            let info = s.api().pane_process_info(&pane.pane_id).await.ok()?;
            let reported = pane.agent_session.as_ref().map(|a| yahui_agents::binding::ReportedSession {
                agent: a.agent.clone(),
                kind: serde_json::to_value(&a.kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                value: a.value.clone(),
            });
            Some(yahui_agents::binding::ProcessFacts {
                agent: pane.agent.clone(),
                root_pid: info.shell_pid,
                candidates: info.foreground_processes.iter().map(|p| p.pid).collect(),
                tty: info.tty.clone(),
                reported,
                procs: info
                    .foreground_processes
                    .iter()
                    .map(|p| yahui_agents::binding::FgProc { pid: p.pid, name: Some(p.name.clone()), argv0: p.argv0.clone(), cwd: p.cwd.clone() })
                    .collect(),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        herdr: HerdrArgs,
    }

    #[test]
    fn args_round_trip_and_default_session() {
        let cli = Cli::parse_from(["x"]);
        let s = cli.herdr.sessions().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, "default");
        assert_eq!(s[0].reconcile, Duration::from_secs(30));

        let cli = Cli::parse_from([
            "x",
            "--herdr-session",
            "work",
            "--herdr-session",
            "default",
            "--herdr-session",
            "work",
            "--herdr-reconcile-secs",
            "5",
        ]);
        let names: Vec<_> = cli
            .herdr
            .sessions()
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["work", "default"]);
        let mut argv = vec![OsString::from("x")];
        argv.extend(cli.herdr.to_argv());
        let again = Cli::parse_from(argv);
        assert_eq!(again.herdr.herdr_sessions, cli.herdr.herdr_sessions);
        assert_eq!(again.herdr.herdr_reconcile_secs, 5);

        let bad = Cli::parse_from(["x", "--herdr-session", "../x"]);
        assert!(bad.herdr.sessions().is_err());
    }
}
