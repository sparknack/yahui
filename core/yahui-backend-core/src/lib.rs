//! The herdr-core backend of the Yahui source (docs/02-gateway/02.05
//! "herdr-core", 02.06 herdr-core column).
//!
//! An adapter over `hc-backend`, which already behaves as a peer herdr-app
//! instance (document, labels, reconcile, commands, worktrees): one runtime
//! per configured core session, its catalog mapped from hc-backend's
//! arrangement ([`mapping`]), its changes taken from hc-backend's change
//! channel, its commands delegated with native IDs ([`session`]).
//!
//! Terminal views are stream mode ([`view`]): one core attach per viewed
//! terminal, sized by the published layout ([`geometry`]), repaints told
//! apart by their mark ([`paint`]).

pub mod geometry;
pub mod input;
pub mod mapping;
pub mod paint;
pub mod session;
pub mod view;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::ApiError;
use yahui_source::backend::{
    Backend, BackendError, BoxFuture, EventSink, NativeSnapshot, RuntimeInfo,
};
use yahui_source::view::{ViewHandle, ViewRequest, ViewSender};

pub use session::{Session, SessionConfig};

/// `yahui-gateway source` options of the herdr-core backend.
#[derive(clap::Args, Clone, Debug)]
pub struct CoreArgs {
    /// herdr-core session to publish as a runtime (repeatable). Default:
    /// the session `hc` itself would use (`HC_SESSION`, else `default`).
    /// The socket is found as `hc` finds it (`HC_SOCKET`, herdr-core's
    /// config.toml, the runtime directory).
    #[arg(long = "core-session", value_name = "NAME")]
    pub core_sessions: Vec<String>,
}

/// The process environment with `HC_SESSION` replaced.
struct SessionEnv(String);

impl hc_backend::paths::Env for SessionEnv {
    fn var(&self, key: &str) -> Option<String> {
        if key == "HC_SESSION" {
            return Some(self.0.clone());
        }
        std::env::var(key).ok()
    }
}

impl CoreArgs {
    /// The same options as command-line arguments (for a daemon the bridge
    /// starts).
    pub fn to_argv(&self) -> Vec<OsString> {
        let mut v = Vec::new();
        for s in &self.core_sessions {
            v.push("--core-session".into());
            v.push(s.into());
        }
        v
    }

    /// Session configurations, sockets resolved from this process's
    /// environment.
    pub fn sessions(&self) -> Result<Vec<SessionConfig>, String> {
        let mut names: Vec<String> = if self.core_sessions.is_empty() {
            vec![hc_backend::paths::session_name(
                &hc_backend::paths::ProcessEnv,
            )?]
        } else {
            self.core_sessions
                .iter()
                .map(|s| s.trim().to_owned())
                .collect()
        };
        let mut seen = std::collections::BTreeSet::new();
        names.retain(|n| seen.insert(n.clone()));
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/".into());
        names
            .into_iter()
            .map(|name| {
                let env = SessionEnv(name.clone());
                hc_backend::paths::session_name(&env)
                    .map_err(|e| format!("--core-session {name:?}: {e}"))?;
                let socket = hc_backend::paths::socket_path(&env)
                    .map_err(|e| format!("--core-session {name:?}: {e}"))?;
                Ok(SessionConfig {
                    name,
                    backend: hc_backend::Config {
                        socket: Some(socket),
                        home: home.clone(),
                        ..hc_backend::Config::default()
                    },
                })
            })
            .collect()
    }

    /// The backend for these options.
    pub fn backend(&self) -> Result<Arc<dyn Backend>, String> {
        Ok(Arc::new(CoreBackend::new(self.sessions()?)))
    }
}

/// The herdr-core backend: one [`Session`] per configured core session.
pub struct CoreBackend {
    sessions: Vec<Arc<Session>>,
}

impl CoreBackend {
    pub fn new(sessions: Vec<SessionConfig>) -> CoreBackend {
        CoreBackend {
            sessions: sessions.into_iter().map(Session::new).collect(),
        }
    }

    fn session(&self, name: &str) -> Option<&Arc<Session>> {
        self.sessions.iter().find(|s| s.name() == name)
    }
}

impl Backend for CoreBackend {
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
                None => Err(BackendError(format!("no herdr-core session {session}"))),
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
                None => Err(mapping::target_stale(format!(
                    "no herdr-core session {session}"
                ))),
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
                None => Err(mapping::target_stale(format!(
                    "no herdr-core session {session}"
                ))),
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
                    "no herdr-core session {}",
                    req.session
                ))),
            }
        })
    }

    /// Types into a terminal's program through herdr-core's agent input
    /// (`terminal.send` / `terminal.keys`, see [`input`]).
    fn agent_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: yahui_source::backend::AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            match self.session(session) {
                Some(s) => input::deliver(s.backend(), terminal, input).await,
                None => Err(mapping::target_stale(format!("no herdr-core session {session}"))),
            }
        })
    }

    /// Types the agent's command line into the terminal's shell
    /// (`terminal.send`, see [`input::launch`]); launch input is the agent
    /// input.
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
                None => Err(mapping::target_stale(format!("no herdr-core session {session}"))),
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
                Some(s) => input::read_screen(s.backend(), terminal).await,
                None => Err(mapping::target_stale(format!("no herdr-core session {session}"))),
            }
        })
    }

    /// herdr-core's facts about a terminal: its program (`pid`), the
    /// foreground group's leader, and the agent kind the program reported
    /// through its status (`status.app`). herdr-core detects no agents and
    /// relays no agent session reports, and has no TTY path in its records.
    fn terminal_process<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Option<yahui_agents::binding::ProcessFacts>> {
        Box::pin(async move {
            let b = self.session(session)?.backend()?;
            let snap = b.snapshot();
            let t = snap.terminals.get(terminal)?;
            Some(yahui_agents::binding::ProcessFacts {
                agent: t.status.as_ref().and_then(|s| s.app.clone()).filter(|a| !a.is_empty()),
                root_pid: t.pid.map(|p| p as u32),
                candidates: t
                    .foreground
                    .as_ref()
                    .map(|f| f.pid as u32)
                    .into_iter()
                    .filter(|p| *p > 0)
                    .collect(),
                tty: None,
                reported: None,
                procs: Vec::new(),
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
        core: CoreArgs,
    }

    #[test]
    fn args_round_trip() {
        let cli = Cli::parse_from([
            "x",
            "--core-session",
            "work",
            "--core-session",
            "dev",
            "--core-session",
            "work",
        ]);
        let names: Vec<_> = cli
            .core
            .sessions()
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["work", "dev"]);
        let mut argv = vec![OsString::from("x")];
        argv.extend(cli.core.to_argv());
        assert_eq!(
            Cli::parse_from(argv).core.core_sessions,
            cli.core.core_sessions
        );
        assert_eq!(Cli::parse_from(["x"]).core.sessions().unwrap().len(), 1);
        assert!(Cli::parse_from(["x", "--core-session", "a/b"])
            .core
            .sessions()
            .is_err());
    }
}
