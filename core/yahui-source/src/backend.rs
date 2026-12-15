//! The backend abstraction: what a runtime provider (Herdr, herdr-core, the
//! fake) implements so that the source can publish its catalog and run
//! management commands on it.
//!
//! # IDs at the boundary: native
//!
//! Backends speak **native** IDs only. Snapshots, command inputs and command
//! results use the `yahui-protocol` types, but every ID field holds the
//! backend's own identifier (`w1`, `t7`, …). The engine ([`crate::idmap`])
//! derives public IDs from them, and translates public IDs in incoming
//! commands back to native ones through a reverse index rebuilt from each
//! snapshot. Reasons:
//!
//! - ID derivation (and the secret key) stays in one place; a backend cannot
//!   mint, mix up or leak public IDs, and every backend gets identical rules.
//! - Backends stay testable without a state store: their output is a pure
//!   function of the upstream state.
//! - The reverse index is not a "stored mapping" (§3.1): it is rebuilt in
//!   memory from the current snapshot and can always be thrown away.
//!
//! The cost is that the engine must know where IDs live in each type
//! (`idmap` does that, exhaustively per variant).
//!
//! # Contract
//!
//! - [`Backend::runtimes`] lists the runtimes (one per backend session)
//!   with their epoch, capabilities and liveness.
//! - [`Backend::snapshot`] returns the **complete** neutral catalog of one
//!   runtime with native IDs. `runtime_id` fields and all `revision` fields
//!   are ignored (the engine owns them); `chat_binding`, `write_gate` and
//!   `active_conversation_id` are passed through. A terminal's
//!   `parent_terminal_id` is a native terminal ID of the same runtime.
//! - Whenever anything may have changed, the backend calls the
//!   [`EventSink`] given to [`Backend::start`]: `invalidate(session)` (a hint;
//!   the engine re-reads the snapshot, coalescing bursts), optionally with a
//!   fresh snapshot, and `runtimes_changed()` when the runtime set, an
//!   epoch, capabilities, liveness or the backend's version changed. Hints
//!   may be spurious; missing one leaves the catalog stale until the next
//!   hint.
//! - [`Backend::execute`] runs one management command (native IDs) against a
//!   runtime and returns its typed result (native IDs) or an [`ApiError`]
//!   (`runtime_offline`, `target_stale`, `layout_conflict`, …). It must
//!   reject a command whose `epoch` is no longer current with
//!   `target_stale`. It must not report catalog changes in its result; they
//!   flow through snapshots.
//! - Calls may run concurrently; implementations serialize internally.
//! - Every `session` argument and hint names a runtime by its
//!   [`Backend::session_key`] (the session name, unless the backend serves
//!   several backend kinds).
//!
//! # Terminal views
//!
//! [`Backend::open_view`] serves `terminal.view.open` (architecture §11.2–11.4)
//! with native IDs; the types and the per-view channel are in
//! [`crate::view`], whose module docs give the full contract: the view's
//! mode is the backend's decision (Herdr: rendered, herdr-core: stream); one
//! native connection per view, opened only when a client asks and released
//! on close; output goes into the [`crate::view::ViewSender`] the source
//! passes in (its bounds are the source's slow-consumer policy); a native
//! disconnect is `reset` followed by `connected` and fresh `full` frames, or
//! `close` with a reason; input is never replayed. A runtime that serves
//! views lists the capability [`TERMINAL_VIEW_CAPABILITY`]. A backend without
//! terminal support keeps the default, which answers
//! `capability_unavailable`.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use yahui_protocol::catalog::{Backend as BackendKind, Pane, Tab, Terminal, Workspace};
use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

use crate::view::{ViewHandle, ViewRequest, ViewSender};

/// Runtime capability: the runtime serves terminal views (`terminal.view.*`).
pub const TERMINAL_VIEW_CAPABILITY: &str = "terminal.view";

/// Runtime capability: the runtime types into an agent's terminal
/// ([`Backend::agent_input`]).
pub const AGENT_INPUT_CAPABILITY: &str = "agent.input";

/// Runtime capability: the runtime can paste without submitting
/// ([`AgentInput::Paste`]); without it image attachments stay paths in the
/// prompt's text.
pub const AGENT_PASTE_CAPABILITY: &str = "agent.paste";

/// Runtime capability: the backend's own terminal input keeps a message
/// from merging with text a person is typing in the terminal (herdr-core's
/// `terminal.send` waits for the person's keys to stop and a draft to be
/// cleared before it writes). The source's screen check before a message
/// then lets an input box whose contents a read cannot classify (text a
/// read without styles cannot tell from the placeholder) through; dialogs,
/// menus and screens it does not recognise still refuse.
pub const AGENT_DRAFT_GUARD_CAPABILITY: &str = "agent.draft_guard";

/// Runtime capabilities of starting an agent in a terminal's shell (02.06
/// "Agent 启动"), listed together by a runtime whose backend implements
/// [`Backend::launch_agent`] (and types into terminals and reads their
/// screens: [`AGENT_INPUT_CAPABILITY`], [`Backend::terminal_screen`]).
pub const LAUNCH_CAPABILITIES: [&str; 3] = ["agent.launch", "launch.answer", "launch.send"];

/// What `agent.launch` starts in a terminal's shell (03.03 §2.2), from the
/// agent's launch definition (`yahui_agents::launch::LaunchDef`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchLine {
    /// The agent kind (`Runtime.launchers[].agent`): Herdr's `agent.start`
    /// `kind`.
    pub agent: String,
    /// The arguments after the executable (the fixed ones, then the YOLO
    /// ones when asked for): Herdr's `agent.start` `args`, which types the
    /// executable itself.
    pub args: Vec<String>,
    /// The whole command line as typed into the shell by a backend that
    /// types it itself (herdr-core): the executable bare (so the shell's
    /// alias or function of that name applies) and the arguments, quoted
    /// where a shell would treat a character specially. Never an
    /// environment variable.
    pub command: String,
}

/// What to type into an agent's terminal (see `yahui_agents::input`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentInput {
    /// Paste `text` (bracketed when the program asked for it), pause, then
    /// press `submit_key`. The text has passed
    /// `yahui_agents::input::prepare_prompt`.
    Prompt { text: String, submit_key: &'static str },
    /// Paste `text` (bracketed when the program asked for it) and press
    /// nothing: one image path a TUI turns into an image attachment
    /// (`yahui_agents::input::AttachmentDef::image_pastes`); the source
    /// sends the rest of the prompt after it. Only to a runtime that lists
    /// [`AGENT_PASTE_CAPABILITY`].
    Paste { text: String },
    /// Type `text` as literal characters, never bracketed as a paste, and
    /// press nothing: the search box of an agent's picker
    /// (`yahui_agents::screen::setting::SettingMove::Type`), which may
    /// ignore a paste (agy's does). A runtime that cannot write literal
    /// text refuses it with nothing written.
    Text { text: String },
    /// Press one key once.
    Key { key: &'static str },
}

/// A terminal's visible screen as the backend read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenText {
    pub text: String,
    /// `text` carries SGR escape sequences.
    pub ansi: bool,
}

/// A boxed, `Send` future (keeps the trait object-safe without extra crates).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Whether a runtime currently answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    Online,
    /// Unreachable or not confirmed; the last good catalog is kept and marked stale.
    Stale,
}

/// One runtime as the backend sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeInfo {
    pub backend: BackendKind,
    /// The backend session name (an ID input, together with `backend`).
    pub session_name: String,
    /// Opaque runtime epoch: changes when the backend cannot prove continuity.
    pub epoch: String,
    /// Supported command kinds with option suffixes (02.06), plus `worktree.list`.
    pub capabilities: Vec<String>,
    pub liveness: Liveness,
    /// The version the backend reports of itself (Herdr's `ping`,
    /// herdr-core's `hello`), the last one while the runtime is stale;
    /// `None` until it has reported one. A change is a runtime change
    /// ([`EventSink::runtimes_changed`]).
    pub backend_version: Option<String>,
}

/// A complete catalog of one runtime with native IDs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NativeSnapshot {
    pub workspaces: Vec<Workspace>,
    pub tabs: Vec<Tab>,
    pub panes: Vec<Pane>,
    pub terminals: Vec<Terminal>,
}

/// A failure to read from the backend (the runtime is then marked stale).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct BackendError(pub String);

/// Pending invalidations, drained by the engine.
#[derive(Debug, Default)]
pub struct Pending {
    pub runtimes: bool,
    /// Session key ([`Backend::session_key`]) → optional fresh snapshot
    /// supplied with the hint.
    pub sessions: BTreeMap<String, Option<NativeSnapshot>>,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        !self.runtimes && self.sessions.is_empty()
    }
}

#[derive(Debug, Default)]
struct SinkInner {
    pending: Mutex<Pending>,
    notify: Notify,
}

/// Where a backend reports "something changed". Cheap to clone. Hints are
/// merged until the engine takes them, so a burst costs one refresh.
///
/// A sink may be *scoped* ([`EventSink::scoped`]): it then prefixes every
/// session it is told about, so that a backend serving several child
/// backends (see [`crate::composite`]) can hand each child a sink whose
/// hints name the session keys the engine knows.
#[derive(Debug, Clone, Default)]
pub struct EventSink {
    inner: Arc<SinkInner>,
    scope: Option<Arc<str>>,
}

impl EventSink {
    pub fn new() -> Self {
        Self::default()
    }

    /// The same sink, with `prefix` put in front of every session named
    /// through it (after this sink's own prefix, if any).
    pub fn scoped(&self, prefix: &str) -> EventSink {
        let scope: Arc<str> = match &self.scope {
            Some(p) => format!("{p}{prefix}").into(),
            None => prefix.into(),
        };
        EventSink {
            inner: self.inner.clone(),
            scope: Some(scope),
        }
    }

    fn key(&self, session: &str) -> String {
        match &self.scope {
            Some(p) => format!("{p}{session}"),
            None => session.to_owned(),
        }
    }

    /// The catalog of `session` may have changed.
    pub fn invalidate(&self, session: &str) {
        self.inner
            .pending
            .lock()
            .unwrap()
            .sessions
            .entry(self.key(session))
            .or_insert(None);
        self.inner.notify.notify_one();
    }

    /// The catalog of `session` changed and this is the new state.
    pub fn invalidate_with(&self, session: &str, snapshot: NativeSnapshot) {
        self.inner
            .pending
            .lock()
            .unwrap()
            .sessions
            .insert(self.key(session), Some(snapshot));
        self.inner.notify.notify_one();
    }

    /// The runtime set, an epoch, capabilities, liveness or the backend's
    /// version changed.
    pub fn runtimes_changed(&self) {
        self.inner.pending.lock().unwrap().runtimes = true;
        self.inner.notify.notify_one();
    }

    /// Waits until something is pending (returns at once if it already is).
    pub async fn wait(&self) {
        loop {
            if !self.inner.pending.lock().unwrap().is_empty() {
                return;
            }
            self.inner.notify.notified().await;
        }
    }

    /// Takes everything pending.
    pub fn take(&self) -> Pending {
        std::mem::take(&mut *self.inner.pending.lock().unwrap())
    }
}

/// A runtime provider. See the module docs for the contract.
pub trait Backend: Send + Sync + 'static {
    /// Starts observing upstream; all change hints go to `sink`. Called once.
    fn start(&self, sink: EventSink);

    /// The name under which this backend's other methods (`session`
    /// arguments, [`ViewRequest::session`]) and its [`EventSink`] hints refer
    /// to the runtime `info`. Default: the session name. Session names are
    /// only unique within one backend kind; a backend serving several kinds
    /// ([`crate::composite::CompositeBackend`]) qualifies them. The engine
    /// keys runtimes by this; public ids still derive from
    /// `(info.backend, info.session_name)`.
    fn session_key(&self, info: &RuntimeInfo) -> String {
        info.session_name.clone()
    }

    /// The runtimes this backend serves right now.
    fn runtimes(&self) -> BoxFuture<'_, Result<Vec<RuntimeInfo>, BackendError>>;

    /// The complete catalog of one runtime, native IDs.
    fn snapshot<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<NativeSnapshot, BackendError>>;

    /// Runs a management command (native IDs) against the runtime `session`
    /// whose epoch the caller checked to be `epoch`.
    fn execute<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        command: ManagementCommand,
    ) -> BoxFuture<'a, Result<ManagementResult, ApiError>>;

    /// `worktree.list` for a workspace (native ID); entries carry native workspace IDs.
    fn worktree_list<'a>(
        &'a self,
        session: &'a str,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorktreeEntry>, ApiError>>;

    /// Opens a terminal view of the runtime `session` whose epoch the caller
    /// checked to be `req.epoch`: one native connection for this view,
    /// output into `events`. Errors: `target_stale` (epoch changed, target
    /// gone), `runtime_offline`, `capability_unavailable` (no terminal
    /// support: the default). See [`crate::view`].
    fn open_view<'a>(
        &'a self,
        req: ViewRequest,
        events: ViewSender,
    ) -> BoxFuture<'a, Result<ViewHandle, ApiError>> {
        let _ = (req, events);
        Box::pin(async {
            Err(ApiError::new(
                ApiErrorCode::CapabilityUnavailable,
                "this backend has no terminal views",
                Retry::Never,
            ))
        })
    }

    /// Types into the agent of one terminal (native ID) through the
    /// backend's own terminal input, the way a person would. Called once per
    /// intent; never retried. The result says what happened to the input:
    ///
    /// - `Ok(())`: written to the terminal;
    /// - an error with code `outcome_unknown`: it may or may not have been
    ///   written (the call was cut);
    /// - any other error: nothing was written (`details.reason` may carry a
    ///   capability reason such as `at_terminal_prompt` or `not_ready`).
    ///
    /// A runtime that implements this lists [`AGENT_INPUT_CAPABILITY`].
    /// Default: refused, nothing written.
    fn agent_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        let _ = (session, terminal, input);
        Box::pin(async {
            Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                "this backend cannot type into a terminal",
                Retry::Never,
            ))
        })
    }

    /// Reads the visible screen of one terminal (native ID) once, for the
    /// agent's screen reader: the rows top to bottom, with SGR styles when
    /// `ansi` (Herdr's `pane.read` visible/ansi), plain text otherwise
    /// (herdr-core's `terminal.read`). Never scrolls or changes the
    /// terminal. Default: not supported.
    fn terminal_screen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<ScreenText, ApiError>> {
        let _ = (session, terminal);
        Box::pin(async {
            Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                "this backend cannot read a terminal's screen",
                Retry::Never,
            ))
        })
    }

    /// What the backend knows about the processes of one terminal (native
    /// ID): the agent it detected, the root process, the foreground
    /// processes, the TTY and a session the agent reported through it. Used
    /// to bind the terminal's agent process to its session
    /// ([`crate::agent`]). Default: nothing known.
    fn terminal_process<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Option<yahui_agents::binding::ProcessFacts>> {
        let _ = (session, terminal);
        Box::pin(async { None })
    }

    /// Types an agent's command line into the idle shell of one terminal
    /// (native ID) of the runtime `session` whose epoch the caller checked
    /// to be `epoch` (`agent.launch`, 02.06 "Agent 启动"). Called once per
    /// accepted launch; never retried by the caller. Where the shell is
    /// not ready yet (it has not shown its first prompt) the backend may
    /// wait for it until `deadline`. The result says what happened:
    ///
    /// - `Ok(())`: the line was typed (whether the agent then starts is
    ///   read from the screen);
    /// - an error with code `outcome_unknown`: it may have been typed;
    /// - any other error: nothing was typed; `details.reason`
    ///   `terminal_busy` when the terminal does not show an idle shell.
    ///
    /// A runtime that implements this lists [`LAUNCH_CAPABILITIES`].
    /// Default: refused, nothing typed.
    fn launch_agent<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        terminal: &'a str,
        line: &'a LaunchLine,
        deadline: std::time::Instant,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        let _ = (session, epoch, terminal, line, deadline);
        Box::pin(async {
            Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                "this backend cannot start agents",
                Retry::Never,
            ))
        })
    }

    /// Types into an agent the source is starting (`launch.answer`,
    /// `launch.send`): as [`Backend::agent_input`], for a program the
    /// backend may not know as an agent yet (Herdr refuses its agent
    /// methods while its own launch tracking has not seen the agent ready;
    /// the source has read the agent's screen just before). Default: the
    /// agent input.
    fn launch_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        self.agent_input(session, terminal, input)
    }
}
