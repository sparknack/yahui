//! Network Debug at the backend boundary: [`MeteredBackend`] wraps the
//! source's backend and counts every call into Herdr (or herdr-core) on the
//! source's Herdr meter (docs/02-gateway/02.04). This traffic is local, not
//! network: it never crosses the hub, and the window shows it apart so the
//! user can see, for instance, that the agent service's idle screen
//! re-reads cost no network.
//!
//! What is counted, per [`Purpose`] (Out = towards Herdr, In = back):
//!
//! - every call is one message out and, when it returns, one message in,
//!   with its duration as a request ([`LatencyKind::Call`]);
//! - bytes only where the payload is at hand without encoding anything:
//!   the screen text of [`Backend::terminal_screen`], the typed text of
//!   [`Backend::agent_input`], and the output a view pushes into its
//!   [`ViewSender`] (frame bytes, appended bytes). Catalog reads, process
//!   probes, commands and view inputs count calls only.
//!
//! Purposes: runtimes/snapshots are `catalog`, screen reads and process
//! probes (the agent service's binder) `screen`, management commands and
//! worktree lists `management`, typed prompts and view inputs
//! `terminal_input`, view opens and their output `terminal_output`.

use crate::backend::{
    AgentInput, Backend, BackendError, BoxFuture, EventSink, NativeSnapshot, RuntimeInfo,
    ScreenText,
};
use crate::view::{InputRefused, ViewControl, ViewHandle, ViewInput, ViewRequest, ViewSender};
use std::sync::Arc;
use std::time::Instant;
use yahui_protocol::command::{ManagementCommand, ManagementResult, WorktreeEntry};
use yahui_protocol::network::{Direction, Meter, Purpose};
use yahui_protocol::ApiError;

/// A backend whose calls are counted on a meter.
pub struct MeteredBackend {
    inner: Arc<dyn Backend>,
    meter: Arc<Meter>,
}

impl MeteredBackend {
    pub fn new(inner: Arc<dyn Backend>, meter: Arc<Meter>) -> MeteredBackend {
        MeteredBackend { inner, meter }
    }
}

/// Counts one call: a message out now, a message in (`in_bytes`) and the
/// call's duration when it returns. A call made for a latency trace is
/// also its step `op` (`backend.<call>`, [`crate::trace`]).
async fn timed<T, E: Coded>(
    meter: &Meter,
    purpose: Purpose,
    op: Option<&'static str>,
    out_bytes: usize,
    in_bytes: impl Fn(&T) -> usize,
    call: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let start = Instant::now();
    let traced = op.and_then(|op| crate::trace::current().map(|c| (op, c.now(), c)));
    meter.record(Direction::Out, purpose, out_bytes);
    let r = call.await;
    let n = r.as_ref().map(&in_bytes).unwrap_or(0);
    meter.record(Direction::In, purpose, n);
    meter.request(purpose, start.elapsed(), r.is_err());
    if let Some((op, at, ctx)) = traced {
        ctx.step(op, at, r.as_ref().err().map(Coded::code).as_deref());
    }
    r
}

/// An error's code for a trace step.
trait Coded {
    fn code(&self) -> String;
}

impl Coded for ApiError {
    fn code(&self) -> String {
        self.code.as_str().to_owned()
    }
}

impl Coded for BackendError {
    fn code(&self) -> String {
        "backend_error".to_owned()
    }
}

impl Coded for () {
    fn code(&self) -> String {
        "error".to_owned()
    }
}

impl Coded for InputRefused {
    fn code(&self) -> String {
        "refused".to_owned()
    }
}

impl Backend for MeteredBackend {
    fn start(&self, sink: EventSink) {
        self.inner.start(sink)
    }

    fn session_key(&self, info: &RuntimeInfo) -> String {
        self.inner.session_key(info)
    }

    fn runtimes(&self) -> BoxFuture<'_, Result<Vec<RuntimeInfo>, BackendError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::Catalog,
            None,
            0,
            |_| 0,
            self.inner.runtimes(),
        ))
    }

    fn snapshot<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<NativeSnapshot, BackendError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::Catalog,
            Some("backend.snapshot"),
            0,
            |_| 0,
            self.inner.snapshot(session),
        ))
    }

    fn execute<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        command: ManagementCommand,
    ) -> BoxFuture<'a, Result<ManagementResult, ApiError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::Management,
            Some("backend.execute"),
            0,
            |_| 0,
            self.inner.execute(session, epoch, command),
        ))
    }

    fn worktree_list<'a>(
        &'a self,
        session: &'a str,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorktreeEntry>, ApiError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::Management,
            Some("backend.worktree_list"),
            0,
            |_| 0,
            self.inner.worktree_list(session, workspace),
        ))
    }

    fn open_view<'a>(
        &'a self,
        req: ViewRequest,
        events: ViewSender,
    ) -> BoxFuture<'a, Result<ViewHandle, ApiError>> {
        let events = events.metered(self.meter.clone());
        let meter = self.meter.clone();
        Box::pin(async move {
            let mut h = timed(
                &meter,
                Purpose::TerminalOutput,
                Some("backend.open_view"),
                0,
                |_| 0,
                self.inner.open_view(req, events),
            )
            .await?;
            h.control = Box::new(MeteredControl {
                inner: h.control,
                meter,
            });
            Ok(h)
        })
    }

    fn agent_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        let n = match &input {
            AgentInput::Prompt { text, .. } | AgentInput::Paste { text } | AgentInput::Text { text } => text.len(),
            AgentInput::Key { key } => key.len(),
        };
        Box::pin(timed(
            &self.meter,
            Purpose::TerminalInput,
            Some("backend.agent_input"),
            n,
            |_| 0,
            self.inner.agent_input(session, terminal, input),
        ))
    }

    fn terminal_screen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<ScreenText, ApiError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::Screen,
            Some("backend.terminal_screen"),
            0,
            |s: &ScreenText| s.text.len(),
            self.inner.terminal_screen(session, terminal),
        ))
    }

    fn terminal_process<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Option<yahui_agents::binding::ProcessFacts>> {
        Box::pin(async move {
            let r = timed(&self.meter, Purpose::Screen, Some("backend.terminal_process"), 0, |_| 0, async {
                Ok::<_, ()>(self.inner.terminal_process(session, terminal).await)
            })
            .await;
            r.ok().flatten()
        })
    }

    fn launch_agent<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        terminal: &'a str,
        line: &'a crate::backend::LaunchLine,
        deadline: Instant,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::TerminalInput,
            Some("backend.launch_agent"),
            line.command.len(),
            |_| 0,
            self.inner.launch_agent(session, epoch, terminal, line, deadline),
        ))
    }

    fn launch_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        let n = match &input {
            AgentInput::Prompt { text, .. } | AgentInput::Paste { text } | AgentInput::Text { text } => text.len(),
            AgentInput::Key { key } => key.len(),
        };
        Box::pin(timed(
            &self.meter,
            Purpose::TerminalInput,
            Some("backend.launch_input"),
            n,
            |_| 0,
            self.inner.launch_input(session, terminal, input),
        ))
    }
}

/// A view's input path, counted as `terminal_input` calls.
struct MeteredControl {
    inner: Box<dyn ViewControl>,
    meter: Arc<Meter>,
}

impl ViewControl for MeteredControl {
    fn input(&self, input: ViewInput) -> BoxFuture<'_, Result<(), InputRefused>> {
        let n = match &input {
            ViewInput::Bytes { data, .. } | ViewInput::Automatic { data, .. } => data.len(),
            _ => 0,
        };
        Box::pin(timed(
            &self.meter,
            Purpose::TerminalInput,
            None,
            n,
            |_| 0,
            self.inner.input(input),
        ))
    }

    fn read_selection(
        &self,
        read: crate::view::SelectionRead,
    ) -> BoxFuture<'_, Result<String, ApiError>> {
        Box::pin(timed(
            &self.meter,
            Purpose::TerminalOutput,
            Some("backend.read_selection"),
            0,
            |t: &String| t.len(),
            self.inner.read_selection(read),
        ))
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.inner.close()
    }
}
