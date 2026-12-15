//! One runtime: one herdr-core session (core socket).
//!
//! A supervisor task per session:
//!
//! 1. connects an [`hc_backend::Backend`] (retrying with a short backoff
//!    while the core is down: the runtime is published `stale` meanwhile);
//! 2. then follows hc-backend's change channel. Every change is an
//!    invalidation hint for the engine; a change of epoch, capabilities,
//!    liveness or the core's version is also a runtime change. hc-backend
//!    itself reconnects when the line drops and tells a restarted core by
//!    its pid (new epoch), so there is no polling here.
//!
//! Reading never writes to the core: the snapshot is a pure function of
//! what hc-backend observed ([`crate::mapping`]).

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use hc_backend::document::DocKind;
use tokio::sync::watch;
use tracing::{debug, info};
use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::ApiError;
use yahui_source::backend::{
    BackendError, EventSink, LaunchLine, Liveness, NativeSnapshot, RuntimeInfo, AGENT_DRAFT_GUARD_CAPABILITY, AGENT_INPUT_CAPABILITY, LAUNCH_CAPABILITIES,
    TERMINAL_VIEW_CAPABILITY,
};

use crate::mapping::{self, Statuses};

/// Epoch reported before any core was reached.
pub const NO_EPOCH: &str = "none";

const BACKOFF_MIN: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_millis(1000);

/// The runtime of session `name` from what hc-backend observed: `None`
/// before the first connection, else the epoch and the snapshot. The
/// backend version is the one the core said in its `hello`; hc-backend
/// keeps it while the line is down.
fn runtime_info(name: &str, observed: Option<(Option<String>, hc_backend::Snapshot)>) -> RuntimeInfo {
    let (epoch, doc, liveness, backend_version) = match observed {
        None => (NO_EPOCH.to_owned(), DocKind::Missing, Liveness::Stale, None),
        Some((epoch, s)) => (
            epoch.unwrap_or_else(|| NO_EPOCH.to_owned()),
            s.document.state.kind(),
            if s.connected {
                Liveness::Online
            } else {
                Liveness::Stale
            },
            s.core.map(|c| c.version).filter(|v| !v.is_empty()),
        ),
    };
    RuntimeInfo {
        backend: yahui_protocol::catalog::Backend::HerdrCore,
        session_name: name.to_owned(),
        epoch,
        capabilities: {
            let mut c = hc_backend::capabilities(&doc);
            c.push(TERMINAL_VIEW_CAPABILITY.to_owned());
            c.push(AGENT_INPUT_CAPABILITY.to_owned());
            // `terminal.send` holds a message while a person types
            // and until a draft is cleared (its input gate).
            c.push(AGENT_DRAFT_GUARD_CAPABILITY.to_owned());
            c.extend(LAUNCH_CAPABILITIES.iter().map(|k| (*k).to_owned()));
            c
        },
        liveness,
        backend_version,
    }
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Runtime session name (the herdr-core session, `HC_SESSION`).
    pub name: String,
    pub backend: hc_backend::Config,
}

pub struct Session {
    cfg: SessionConfig,
    backend: Mutex<Option<hc_backend::Backend>>,
    sink: OnceLock<EventSink>,
    /// The runtime as last reported to the engine.
    last: Mutex<Option<RuntimeInfo>>,
    statuses: Mutex<Statuses>,
    /// The first connection attempt has finished (either way).
    tried: watch::Sender<bool>,
}

impl Session {
    pub fn new(cfg: SessionConfig) -> Arc<Session> {
        Arc::new(Session {
            cfg,
            backend: Mutex::new(None),
            sink: OnceLock::new(),
            last: Mutex::new(None),
            statuses: Mutex::new(Statuses::new()),
            tried: watch::channel(false).0,
        })
    }

    pub fn name(&self) -> &str {
        &self.cfg.name
    }

    pub fn start(self: &Arc<Self>, sink: EventSink) {
        let _ = self.sink.set(sink);
        tokio::spawn(self.clone().supervise());
    }

    fn home(&self) -> String {
        self.cfg.backend.home.to_string_lossy().into_owned()
    }

    fn current(&self) -> Option<hc_backend::Backend> {
        self.backend.lock().unwrap().clone()
    }

    /// The hc-backend session, once the first connection succeeded (it
    /// reconnects by itself afterwards).
    pub fn backend(&self) -> Option<hc_backend::Backend> {
        self.current()
    }

    /// The catalog (native IDs) of an hc-backend snapshot, as published
    /// (statuses aside).
    pub fn native_of(&self, snap: &hc_backend::Snapshot) -> NativeSnapshot {
        let a = mapping::view(snap, &self.home());
        mapping::map_arrangement(&a, &a.document, &Statuses::new())
    }

    fn compute(&self) -> RuntimeInfo {
        runtime_info(&self.cfg.name, self.current().map(|b| (b.epoch(), b.snapshot())))
    }

    /// Something changed: hint the engine, and report the runtime itself
    /// when its epoch, capabilities, liveness or the core's version moved.
    fn changed(&self) {
        let info = self.compute();
        let moved = {
            let mut last = self.last.lock().unwrap();
            let moved = last.as_ref() != Some(&info);
            if moved {
                info!(session = %self.cfg.name, epoch = %info.epoch, liveness = ?info.liveness,
                    capabilities = info.capabilities.len(), "herdr-core runtime");
                *last = Some(info);
            }
            moved
        };
        if let Some(s) = self.sink.get() {
            if moved {
                s.runtimes_changed();
            }
            s.invalidate(&self.cfg.name);
        }
    }

    async fn supervise(self: Arc<Self>) {
        let mut delay = BACKOFF_MIN;
        let b = loop {
            match hc_backend::Backend::connect(self.cfg.backend.clone()).await {
                Ok(b) => break b,
                Err(e) => {
                    debug!(session = %self.cfg.name, error = %e, "herdr-core not reachable");
                    self.changed();
                    let _ = self.tried.send(true);
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(BACKOFF_MAX);
                }
            }
        };
        let mut rx = b.changes();
        *self.backend.lock().unwrap() = Some(b);
        self.changed();
        let _ = self.tried.send(true);
        while rx.changed().await.is_ok() {
            rx.borrow_and_update();
            self.changed();
        }
    }

    /// The runtime as the engine sees it. Waits (bounded) for the first
    /// connection attempt so a starting daemon does not publish a spurious
    /// stale runtime.
    pub async fn info(&self) -> RuntimeInfo {
        let mut rx = self.tried.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|t| *t)).await;
        self.compute()
    }

    pub async fn snapshot(&self) -> Result<NativeSnapshot, BackendError> {
        let b = self
            .current()
            .ok_or_else(|| BackendError("herdr-core not connected yet".into()))?;
        let snap = b.snapshot();
        let a = mapping::view(&snap, &self.home());
        let mut st = self.statuses.lock().unwrap();
        mapping::observe_statuses(&mut st, &a, &yahui_source::time::now_rfc3339());
        Ok(mapping::map_arrangement(&a, &a.document, &st))
    }

    fn connected(&self, epoch: &str) -> Result<hc_backend::Backend, ApiError> {
        let b = self
            .current()
            .ok_or_else(|| mapping::offline("herdr-core is not connected"))?;
        if b.epoch().as_deref() != Some(epoch) {
            return Err(mapping::target_stale(
                "the herdr-core runtime epoch changed",
            ));
        }
        Ok(b)
    }

    pub async fn execute(
        &self,
        epoch: &str,
        command: ManagementCommand,
    ) -> Result<ManagementResult, ApiError> {
        let b = self.connected(epoch)?;
        b.execute(&command).await.map_err(mapping::map_error)
    }

    /// Starts an agent in the shell of the terminal `address` at `epoch`
    /// (`agent.launch`, see [`crate::input::launch`]).
    pub async fn launch_agent(
        &self,
        epoch: &str,
        address: &str,
        line: &LaunchLine,
        deadline: std::time::Instant,
    ) -> Result<(), ApiError> {
        let b = self.connected(epoch)?;
        crate::input::launch(&b, address, line, deadline).await
    }

    pub async fn worktree_list(&self, workspace: &str) -> Result<Vec<WorktreeEntry>, ApiError> {
        let b = self
            .current()
            .ok_or_else(|| mapping::offline("herdr-core is not connected"))?;
        b.worktree_list(workspace)
            .await
            .map(|r| r.worktrees)
            .map_err(mapping::map_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runtime names the version herdr-core said in its `hello`: none
    /// before the first connection, the core's while connected, the last
    /// one while the line is down (hc-backend keeps `Snapshot.core`), and
    /// none for an empty one.
    #[test]
    fn the_runtime_reports_the_cores_version() {
        let observed = |connected: bool, version: &str| {
            let core = hc_backend::CoreIdentity {
                id: "core-1".into(),
                name: "default".into(),
                version: version.into(),
                pid: 7,
            };
            let s = hc_backend::Snapshot { connected, core: Some(core), ..Default::default() };
            Some((Some("core-1-7".to_owned()), s))
        };
        let rt = runtime_info("default", None);
        assert_eq!((rt.liveness, rt.backend_version), (Liveness::Stale, None));
        let rt = runtime_info("default", observed(true, "0.1.21"));
        assert_eq!((rt.liveness, rt.backend_version.as_deref()), (Liveness::Online, Some("0.1.21")));
        assert_eq!(rt.epoch, "core-1-7");
        let rt = runtime_info("default", observed(false, "0.1.21"));
        assert_eq!((rt.liveness, rt.backend_version.as_deref()), (Liveness::Stale, Some("0.1.21")));
        assert_eq!(runtime_info("default", observed(true, "")).backend_version, None);
    }
}
