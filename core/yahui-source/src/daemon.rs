//! Process wiring of `yahui-gateway source` (architecture §9.1).
//!
//! - umask 077; state dir, cache dir and socket dir are private (0700).
//! - Single instance: an exclusive `flock` on `<state-dir>/lock` and on
//!   `<socket>.lock`. A second daemon for the same state or socket exits
//!   cleanly with [`DaemonError::AlreadyRunning`].
//! - The socket is bound only after the state store, the journal recovery and
//!   the first catalog refresh, so a successful connect means "ready".
//! - SIGTERM/SIGINT: stop accepting, remove the socket, give in-flight
//!   dispatches a bounded time to record their outcome, exit 0.

use crate::backend::Backend;
use crate::engine::{Engine, EngineConfig};
use crate::fake::FakeBackend;
use crate::ids::IdDeriver;
use crate::journal::Journal;
use crate::server::{ControlMethods, Source, SourceConfig};
use crate::store::{
    check_private_dir, ensure_private_dir, random_token, LockFile, StateStore, StoreError,
};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UnixListener;
use tokio::signal::unix::{signal, SignalKind};
use tracing::{error, info, warn};

#[derive(Debug, Clone)]
pub enum BackendChoice {
    Fake {
        world: Option<PathBuf>,
        /// Test Run: the test home a recording plays into (the world is
        /// Test Run's, in memory; see [`crate::fake::testrun`]).
        testrun: Option<PathBuf>,
    },
    Herdr,
    HerdrCore,
    /// A backend built by the caller. Backend crates depend on this crate
    /// (for the [`Backend`] trait), so it cannot construct them itself.
    Provided(ProvidedBackend),
}

/// A caller-built backend for [`BackendChoice::Provided`].
#[derive(Clone)]
pub struct ProvidedBackend(pub Arc<dyn Backend>);

impl std::fmt::Debug for ProvidedBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProvidedBackend(..)")
    }
}

/// The backend of a choice, and the test control channel (fake only).
type Chosen = (Arc<dyn Backend>, Option<Arc<dyn ControlMethods>>);

fn choose_backend(choice: &BackendChoice) -> Result<Chosen, DaemonError> {
    match choice {
        BackendChoice::Fake { world: None, testrun: Some(home) } => {
            let fb = FakeBackend::open_testrun(home).map_err(failed)?;
            Ok((fb.clone(), Some(fb)))
        }
        BackendChoice::Fake { testrun: Some(_), .. } => Err(failed("a Test Run world is not persisted (no --fake-world)")),
        BackendChoice::Fake { world, testrun: None } => {
            let fb = Arc::new(FakeBackend::open(world.as_deref()).map_err(failed)?);
            Ok((fb.clone(), Some(fb)))
        }
        BackendChoice::Provided(p) => Ok((p.0.clone(), None)),
        BackendChoice::Herdr | BackendChoice::HerdrCore => Err(failed(
            "this build has no built-in Herdr or herdr-core backend; pass one as BackendChoice::Provided",
        )),
    }
}

#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub socket: PathBuf,
    pub backend: BackendChoice,
    pub engine: EngineConfig,
    pub source: SourceConfig,
}

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("another source daemon is already running ({0})")]
    AlreadyRunning(String),
    #[error("{0}")]
    Failed(String),
}

impl From<StoreError> for DaemonError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Locked(p) => {
                DaemonError::AlreadyRunning(format!("{} is locked", p.display()))
            }
            other => DaemonError::Failed(other.to_string()),
        }
    }
}

fn failed(e: impl std::fmt::Display) -> DaemonError {
    DaemonError::Failed(e.to_string())
}

/// Runs the daemon until SIGTERM/SIGINT.
pub async fn run(cfg: DaemonConfig) -> Result<(), DaemonError> {
    // SAFETY: umask has no preconditions.
    unsafe { libc::umask(0o077) };
    if cfg.socket.as_os_str().len() > crate::config::MAX_SOCKET_PATH {
        return Err(failed(format!(
            "socket path {} is longer than {} bytes",
            cfg.socket.display(),
            crate::config::MAX_SOCKET_PATH
        )));
    }
    let store = StateStore::open(&cfg.state_dir)?;
    ensure_private_dir(&cfg.cache_dir)?;
    let sock_dir = cfg
        .socket
        .parent()
        .ok_or_else(|| failed("socket path has no directory"))?;
    if sock_dir.exists() {
        check_private_dir(sock_dir)?;
    } else {
        ensure_private_dir(sock_dir)?;
    }
    let mut lock_name = cfg.socket.as_os_str().to_owned();
    lock_name.push(".lock");
    let _sock_lock = LockFile::acquire(Path::new(&lock_name))?;

    info!(machine_id = %store.machine_id(), state_dir = %cfg.state_dir.display(), "source starting");
    let journal = Arc::new(Journal::open(&store.journal_dir()).map_err(failed)?);
    let deriver = Arc::new(IdDeriver::new(store.id_key(), store.machine_id().clone()));

    let (backend, control) = choose_backend(&cfg.backend)?;
    // Network Debug: every call into the backend is counted (local, not network).
    let herdr = Arc::new(yahui_protocol::network::Meter::new(
        yahui_protocol::network::LatencyKind::Call,
    ));
    let backend: Arc<dyn crate::backend::Backend> =
        Arc::new(crate::metered::MeteredBackend::new(backend, herdr.clone()));

    // The cache epoch names this process's in-memory catalog: revisions are
    // only comparable within one cache epoch.
    let cache_epoch = random_token("c");
    let engine = Engine::new(deriver, backend, cache_epoch, cfg.engine.clone());
    if tokio::time::timeout(Duration::from_secs(5), engine.refresh_all())
        .await
        .is_err()
    {
        warn!("initial catalog refresh timed out; serving what is known");
    }
    let engine_task = tokio::spawn(engine.clone().run());
    // The attachment store belongs to this source's home: beside its state
    // directory (`~/.yahui/attachments` for the user's source in `~/.yahui`,
    // inside a test or trial home for a source started with its own), never
    // derived from `$HOME` (docs/01-overview/01.07 "Store").
    let mut source_cfg = cfg.source.clone();
    if source_cfg.agent.attachments.dir.is_none() {
        source_cfg.agent.attachments.dir = Some(crate::attachment::dir_for_state(&cfg.state_dir));
    }
    // So do the chat bindings made by a session check on the agent's panel.
    if source_cfg.agent.unheld_file.is_none() {
        source_cfg.agent.unheld_file = Some(store.unheld_file());
    }
    // And the lapsed requests the user dismissed.
    if source_cfg.agent.dismissed_file.is_none() {
        source_cfg.agent.dismissed_file = Some(store.dismissed_file());
    }
    // Workspace Groups live in the state store, never in the cache.
    if source_cfg.groups_file.is_none() {
        source_cfg.groups_file = Some(store.groups_file());
    }
    // So do the tab and terminal mutes.
    if source_cfg.mutes_file.is_none() {
        source_cfg.mutes_file = Some(store.mutes_file());
    }
    // So do the seen marks.
    if source_cfg.seen_file.is_none() {
        source_cfg.seen_file = Some(store.seen_file());
    }
    // So do the times the workspaces were last shown.
    if source_cfg.shown_file.is_none() {
        source_cfg.shown_file = Some(store.shown_file());
    }
    // And the workspace hues.
    if source_cfg.hues_file.is_none() {
        source_cfg.hues_file = Some(store.hues_file());
    }
    // Account usage: its settings in the state store, tokscale beside them.
    if source_cfg.account_usage_file.is_none() {
        source_cfg.account_usage_file = Some(store.account_usage_file());
    }
    if source_cfg.tools_dir.is_none() {
        source_cfg.tools_dir = Some(store.tools_dir());
    }
    let source = Source::with_net(
        engine,
        journal,
        control.clone(),
        source_cfg,
        crate::server::SourceNet::new(herdr),
    );
    // Terminals whose last send has an unresolved unknown outcome stay held
    // (a message to an agent being started included).
    let unresolved = source
        .journal
        .unresolved(&[
            yahui_protocol::agent::PROMPT_SUBMIT,
            yahui_protocol::agent::AGENT_INTERRUPT,
            crate::backend::LAUNCH_CAPABILITIES[2],
        ])
        .await;
    source.agent.restore_gates(&unresolved);
    let agent_task = tokio::spawn(source.agent.clone().run());
    // Account usage reads on its own schedule, whether or not a client is
    // connected (tokscale is downloaded once an agent is assigned here).
    let usage_task = tokio::spawn(source.account_usage.clone().run());
    // What publishing prunes from the mutes is written by their own task.
    let mutes_task = tokio::spawn(source.mutes.clone().run());
    let seen_task = tokio::spawn(source.seen.clone().run());
    let shown_task = tokio::spawn(source.shown.clone().run());
    let hues_task = tokio::spawn(source.hues.clone().run());

    // Stale socket from a crashed daemon: we hold the lock, so it is ours to replace.
    match std::fs::remove_file(&cfg.socket) {
        Ok(()) => info!(socket = %cfg.socket.display(), "removed a stale socket"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(failed(format!("{}: {e}", cfg.socket.display()))),
    }
    let listener = UnixListener::bind(&cfg.socket)
        .map_err(|e| failed(format!("{}: {e}", cfg.socket.display())))?;
    std::fs::set_permissions(&cfg.socket, std::fs::Permissions::from_mode(0o600))
        .map_err(failed)?;
    let bound_ino = std::fs::metadata(&cfg.socket).map_err(failed)?.ino();
    info!(socket = %cfg.socket.display(), "source listening");

    let mut term = signal(SignalKind::terminate()).map_err(failed)?;
    let mut int = signal(SignalKind::interrupt()).map_err(failed)?;
    loop {
        tokio::select! {
            r = listener.accept() => match r {
                Ok((stream, _)) => { tokio::spawn(source.clone().serve(stream)); }
                Err(e) => { error!(error = %e, "accept failed"); tokio::time::sleep(Duration::from_millis(50)).await; }
            },
            _ = term.recv() => { info!("SIGTERM: shutting down"); break; }
            _ = int.recv() => { info!("SIGINT: shutting down"); break; }
        }
    }
    drop(listener);
    if std::fs::metadata(&cfg.socket).map(|m| m.ino()).ok() == Some(bound_ino) {
        let _ = std::fs::remove_file(&cfg.socket);
    }
    if !source.inflight.wait_idle(Duration::from_secs(5)).await {
        warn!(
            pending = ?source.journal.unfinished().await,
            "exiting with dispatches in flight; they will read as outcome_unknown"
        );
    }
    engine_task.abort();
    agent_task.abort();
    usage_task.abort();
    mutes_task.abort();
    seen_task.abort();
    shown_task.abort();
    hues_task.abort();
    let (mutes, seen, shown, hues) = (source.mutes.clone(), source.seen.clone(), source.shown.clone(), source.hues.clone());
    match tokio::task::spawn_blocking(move || mutes.flush().and_then(|()| seen.flush()).and_then(|()| shown.flush()).and_then(|()| hues.flush())).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => warn!(error = %e, "could not write the mutes or seen store on the way out"),
        Err(e) => warn!(error = %e, "could not write the mutes or seen store on the way out"),
    }
    if let Some(c) = &control {
        c.shutdown();
    }
    info!("source stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn provided_backend_is_used_as_is_without_control_methods() {
        let fb = Arc::new(FakeBackend::open(None).unwrap());
        let choice = BackendChoice::Provided(ProvidedBackend(fb.clone()));
        assert_eq!(format!("{choice:?}"), "Provided(ProvidedBackend(..))");
        let (b, control) = choose_backend(&choice).unwrap();
        assert!(
            control.is_none(),
            "control methods are the fake's own channel"
        );
        // It is the very backend that was passed in.
        let as_dyn: Arc<dyn Backend> = fb.clone();
        assert!(Arc::ptr_eq(&b, &as_dyn));
        assert_eq!(b.runtimes().await.unwrap(), fb.runtimes().await.unwrap());

        assert!(choose_backend(&BackendChoice::Herdr).is_err());
        let (_, control) = choose_backend(&BackendChoice::Fake { world: None, testrun: None }).unwrap();
        assert!(control.is_some());
    }
}
