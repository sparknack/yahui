//! Terminal views (`terminal.view.*`, arch §11.2–11.4) over a machine's
//! selected route.
//!
//! [`crate::Client::open_view`] opens a view of a tab or terminal through the
//! hub currently selected for the machine and returns a [`View`]:
//!
//! - **State.** The open result (view id, mode, members, epoch), then every
//!   `terminal.view.event` of the view in order (`sequence` strictly
//!   increasing; a hop may skip numbers when it replaced a frame). A
//!   `reset: true` notification (or a changed `source_epoch`) clears every
//!   terminal baseline. Per terminal a [`Screen`] is kept from the output.
//! - **Events.** [`View::next_event`] returns [`ViewEvent`]s: membership,
//!   output, input modes, effects, reset / connection state, input failures
//!   and, last, [`ViewEvent::Closed`] with a reason code.
//! - **Self-healing** (00 网络 "队列有界，但溢出不是错误"). A view is a
//!   handle that outlives the protocol view behind it. When that protocol
//!   view ends for a recoverable reason — a queue overflow on the hub or in
//!   this library (`event_overflow`), the route moving to another hub
//!   (`route_changed`), the hub connection or the hub's link to the machine
//!   dropping (`hub_disconnected`, `runtime_offline`), a native reconnect the
//!   source gave up on — the library opens the same target again on the
//!   machine's current route with the current size, sends it the view's
//!   latest theme as its first input, and the caller gets
//!   [`ViewEvent::Reset`] (`reopened: true`), the new membership and new
//!   `full` frames: at most a repaint. The view id changes
//!   ([`View::view_id`] is the current one); nothing else does. Input while
//!   the view is being reopened is refused at once ([`NotReady::Recovering`]),
//!   never queued for later; a size and a theme are the view's state and
//!   only set what the reopen uses. The view ends for the caller only for a
//!   final reason: closed by the caller, target gone or stale, forbidden, client
//!   shutdown, or recovery failing ([`RecoveryOptions`] bounds it).
//! - **Input.** Typed methods valid for the view's mode: rendered views take
//!   semantic batches (keys, committed text, paste, mouse), stream views
//!   take `bytes` (encoded by the terminal's [`Screen`] for the high-level
//!   [`View::type_text`] / [`View::key`] / [`View::paste`]) and `automatic`;
//!   both take focus, resize and theme. Every input goes through one ordered
//!   queue per view and one writer that pipelines the sends in call order
//!   ([`View::enqueue`] returns at once; [`View::send`] waits for the
//!   outcome). See [`ViewInputs`] for the queue's rules and bounds.
//! - **No resend.** An input whose outcome is unknown (`outcome_unknown`, or
//!   the connection ended before the answer) is reported and never sent
//!   again. The one retry is after an `invalid_input` that names
//!   `expected_seq` for an input sent alone after an uncertain outcome: the
//!   source rejected it before dispatch, so the same input goes once more
//!   with the expected seq.
//! - **Slow consumer.** Received events wait in the view's own queue until
//!   the caller takes them, with the protocol's rule (arch §11.4): a `full`
//!   frame replaces the untaken output of its terminal back to the nearest
//!   ordered event. Appended bytes are bounded ([`ViewOptions::max_queued_bytes`]);
//!   past the bound the untaken output is dropped and the view is reopened
//!   once the caller has taken what is left (a repaint, not an error).
//! - **Screens are optional.** [`ViewOptions::screens`] off: events are not
//!   parsed into [`Screen`]s (a consumer with its own emulator, such as the
//!   Apple client through `yahui-ffi`, does not pay for vt100). Events can
//!   also be taken through a detached [`ViewEvents`] handle while input is
//!   sent through [`ViewInputs`], from different tasks.

use crate::conn::{CallError, Connection, PendingResponse};
use crate::screen::{Key, Screen};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, Notify};
use yahui_protocol::terminal::{
    Base64Bytes, ClipboardEvent, InputError, InputEvent, InputModeEvent, KeyEvent, MouseEvent,
    CellPoint, OptionalEvent, OutputFrame, OutputKind, TerminalViewEvent, TerminalViewEventParams,
    TerminalSize, TerminalViewInput, TerminalViewOpenResult, TerminalViewReadSelectionParams,
    TerminalViewReadSelectionResult, Theme, ViewMode, ViewTerminal, MAX_TERMINAL_SIZES,
};
use yahui_protocol::{MachineId, TabId, TerminalId};

/// What a view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Tab(TabId),
    Terminal(TerminalId),
}

/// One thing that happened to a view.
#[derive(Debug, Clone)]
pub enum ViewEvent {
    /// The complete membership (first, and on every change).
    Members {
        tab_id: Option<TabId>,
        terminals: Vec<ViewTerminal>,
    },
    Output(OutputFrame),
    InputMode(InputModeEvent),
    Clipboard(ClipboardEvent),
    Optional(OptionalEvent),
    /// Every terminal baseline was cleared: a new `source_epoch`, or
    /// (`reopened`) the library reopened the view after a recoverable end.
    /// New members and `full` frames follow.
    Reset {
        source_epoch: String,
        reopened: bool,
    },
    /// The native connection behind the view went down or came back.
    State {
        connected: bool,
        code: Option<String>,
    },
    /// An input queued with [`View::enqueue`] (item id `item`) was not
    /// applied, or its outcome is unknown. Inputs sent with [`View::send`]
    /// report to their caller instead.
    InputFailed {
        item: u64,
        error: ViewError,
    },
    /// The view ended for a final reason; nothing follows.
    Closed {
        code: String,
        message: String,
    },
    /// An event type this version does not know.
    Unknown(Value),
}

/// Why an input was refused before it was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReady {
    /// The view is being reopened (after an overflow, a route move, a lost
    /// connection).
    Recovering,
    /// The native connection behind the view is down (`state: connected:
    /// false`, or the source answered `native_not_ready`).
    Reconnecting,
    /// No `full` frame of the terminal arrived in the current epoch yet.
    NoFrame,
    /// The view's input queue is full, or the input waited too long to be
    /// sent (the link is too slow): typing must not pile up and fire later.
    Backlog,
    /// An earlier input of this view failed; inputs queued behind it are
    /// not sent (a keystroke stream must not continue with a gap).
    AfterFailure,
}

impl NotReady {
    pub fn as_str(&self) -> &'static str {
        match self {
            NotReady::Recovering => "recovering",
            NotReady::Reconnecting => "reconnecting",
            NotReady::NoFrame => "no_frame",
            NotReady::Backlog => "backlog",
            NotReady::AfterFailure => "after_failure",
        }
    }
}

/// Why a view operation failed.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ViewError {
    #[error("no route to machine {0}")]
    NoRoute(MachineId),
    #[error("{0}")]
    Other(String),
    /// The hub or source refused the request.
    #[error("refused: {0}")]
    Refused(CallError),
    /// The input does not fit the view's mode or is malformed.
    #[error("invalid input: {0}")]
    Invalid(String),
    /// The input was not sent (see [`NotReady`]).
    #[error("not ready ({}): {message}", reason.as_str())]
    NotReady { reason: NotReady, message: String },
    /// The input may or may not have been applied; it is not resent.
    #[error("outcome unknown: {0}")]
    OutcomeUnknown(String),
    #[error("view closed ({code}): {message}")]
    Closed { code: String, message: String },
    #[error("timed out: {0}")]
    Timeout(String),
    /// The view does not offer this (its open result does not list it);
    /// code `capability_unavailable`, as the source would answer.
    #[error("unsupported: {0}")]
    Unsupported(String),
}

impl ViewError {
    /// The business error code of a refusal, if any.
    pub fn code(&self) -> Option<String> {
        match self {
            ViewError::Refused(e) => e.code(),
            ViewError::Closed { code, .. } => Some(code.clone()),
            ViewError::Unsupported(_) => Some("capability_unavailable".to_owned()),
            _ => None,
        }
    }

    fn not_ready(reason: NotReady, message: impl Into<String>) -> ViewError {
        ViewError::NotReady {
            reason,
            message: message.into(),
        }
    }
}

impl From<InputError> for ViewError {
    fn from(e: InputError) -> Self {
        ViewError::Invalid(e.to_string())
    }
}

/// Bytes of untaken appended output a view queue holds before it drops
/// them and reopens the view, by default.
pub const MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;

/// Inputs sent and not answered yet, per view.
pub const MAX_INPUTS_IN_FLIGHT: usize = 16;
/// Inputs queued and not sent yet, per view.
pub const MAX_INPUTS_WAITING: usize = 64;
/// How long a queued input may wait to be sent before it is refused
/// ([`NotReady::Backlog`]).
pub const MAX_INPUT_WAIT: Duration = Duration::from_secs(2);

pub(crate) const OVERFLOW: &str = "event_overflow";

/// Close codes after which the library reopens the view by itself. Every
/// other code (an open vocabulary) is final.
pub const RECOVERABLE_CODES: &[&str] = &[
    OVERFLOW,
    "route_changed",
    "hub_disconnected",
    "runtime_offline",
    "native_disconnected",
    "resync_required",
];

/// Refusals of a reopen that are retried (bounded); every other code ends
/// the view with that code.
const RETRYABLE_OPEN_CODES: &[&str] = &[
    "runtime_offline",
    "outcome_unknown",
    "native_not_ready",
    "resource_limit",
    "target_stale",
    "rpc_error",
];

pub(crate) fn retryable_open_code(code: &str) -> bool {
    RETRYABLE_OPEN_CODES.contains(&code)
}

/// Bounds of the automatic reopen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryOptions {
    /// Refused reopen requests in a row before the view ends (with the last
    /// refusal's code).
    pub max_attempts: u32,
    /// Delay before the n-th retry of a refused reopen: `retry_base · 2^(n-1)`,
    /// at most `retry_max`.
    pub retry_base: Duration,
    pub retry_max: Duration,
    /// How long to wait for a route (and a fresh catalog naming the target)
    /// before the view ends with the original reason.
    pub route_wait: Duration,
    /// Recoveries within this window are paced: the k-th (k ≥ 2) waits
    /// `retry_base · 2^(k-2)` (at most `retry_max`) before reopening, so a
    /// view that keeps overflowing never spins.
    pub repeat_window: Duration,
}

impl Default for RecoveryOptions {
    fn default() -> Self {
        RecoveryOptions {
            max_attempts: 5,
            retry_base: Duration::from_millis(250),
            retry_max: Duration::from_secs(4),
            route_wait: Duration::from_secs(30),
            repeat_window: Duration::from_secs(30),
        }
    }
}

/// How a view is kept on this side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewOptions {
    /// Keep a [`Screen`] per terminal, fed when events are taken through
    /// the [`View`] (default). Off: no VT parsing at all; the stream-mode
    /// helpers that encode from the screen's modes ([`View::type_text`],
    /// [`View::key`], [`View::paste`] on a stream view) are then refused.
    pub screens: bool,
    /// Bytes of untaken appended output before they are dropped and the
    /// view is reopened ([`MAX_QUEUED_BYTES`] by default). The newest `full`
    /// frame of each terminal is always kept.
    pub max_queued_bytes: usize,
    pub recovery: RecoveryOptions,
}

impl Default for ViewOptions {
    fn default() -> Self {
        ViewOptions {
            screens: true,
            max_queued_bytes: MAX_QUEUED_BYTES,
            recovery: RecoveryOptions::default(),
        }
    }
}

/// What a rendered frame says about where it stands in its terminal
/// ([`OutputFrame::top_row`], [`OutputFrame::content_revision`]): the
/// screen-buffer row of its first row and the content revision it shows.
/// A selection made on that frame names its cells as `top_row + y` and
/// sends `content_revision` with [`View::read_selection`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameFacts {
    pub top_row: Option<u64>,
    pub content_revision: Option<u64>,
}

impl FrameFacts {
    /// The facts a frame carries; `None` when it carries neither (stream
    /// views, older sources).
    pub fn of(o: &OutputFrame) -> Option<FrameFacts> {
        (o.top_row.is_some() || o.content_revision.is_some()).then_some(FrameFacts {
            top_row: o.top_row,
            content_revision: o.content_revision,
        })
    }
}

/// How often and why a view was reopened (diagnostics; a UI need not look).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryStats {
    pub count: u64,
    pub last_reason: Option<String>,
}

// ---------------------------------------------------------------------------
// The event queue (stable across reopens)

#[derive(Default)]
struct QInner {
    items: VecDeque<ViewEvent>,
    output_bytes: usize,
    /// Bytes of queued output that is not a `full` frame (the bounded part).
    append_bytes: usize,
    /// `Closed` is queued: nothing more is accepted.
    done: bool,
}

/// Events received and not taken yet, with the replacement rule.
pub(crate) struct EventQueue {
    inner: Mutex<QInner>,
    notify: Notify,
    limit: usize,
}

fn output_len(e: &ViewEvent) -> usize {
    match e {
        ViewEvent::Output(o) => o.data.0.len(),
        _ => 0,
    }
}

fn append_len(e: &ViewEvent) -> usize {
    match e {
        ViewEvent::Output(o) if o.kind != OutputKind::Full => o.data.0.len(),
        _ => 0,
    }
}

impl EventQueue {
    /// Queues one event. False when appended output passed the bound: every
    /// untaken output was dropped (and `e` with it).
    fn push(&self, e: ViewEvent) -> bool {
        let mut q = self.inner.lock().unwrap();
        if q.done {
            return true;
        }
        if let ViewEvent::Output(o) = &e {
            if o.kind == OutputKind::Full {
                // Replace untaken output of this terminal back to a barrier.
                let mut i = q.items.len();
                while i > 0 {
                    i -= 1;
                    match &q.items[i] {
                        ViewEvent::Output(x) if x.terminal_id == o.terminal_id => {
                            let (n, a) = (output_len(&q.items[i]), append_len(&q.items[i]));
                            q.items.remove(i);
                            q.output_bytes -= n;
                            q.append_bytes -= a;
                        }
                        ViewEvent::Output(_) | ViewEvent::InputMode(_) => {}
                        _ => break,
                    }
                }
            } else if q.append_bytes + append_len(&e) > self.limit {
                q.items.retain(|x| !matches!(x, ViewEvent::Output(_)));
                q.output_bytes = 0;
                q.append_bytes = 0;
                drop(q);
                self.notify.notify_one();
                return false;
            }
        }
        if matches!(e, ViewEvent::Closed { .. }) {
            q.done = true;
        }
        q.output_bytes += output_len(&e);
        q.append_bytes += append_len(&e);
        q.items.push_back(e);
        drop(q);
        self.notify.notify_one();
        true
    }

    /// Everything queued right now, in order.
    fn take_all(&self) -> Vec<ViewEvent> {
        let mut q = self.inner.lock().unwrap();
        q.output_bytes = 0;
        q.append_bytes = 0;
        q.items.drain(..).collect()
    }

    fn try_pop(&self) -> Option<ViewEvent> {
        let mut q = self.inner.lock().unwrap();
        let e = q.items.pop_front()?;
        q.output_bytes -= output_len(&e);
        q.append_bytes -= append_len(&e);
        Some(e)
    }

    fn is_done(&self) -> bool {
        self.inner.lock().unwrap().done
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.inner.lock().unwrap().items.is_empty()
    }
}

/// A detached handle on a view's received events, for a consumer that
/// takes events on one task and sends input from another. Events taken
/// here are not applied to the view (no screens, and [`View::members`] /
/// [`View::closed`] stay as opened): such a consumer keeps its own state.
/// Take events either here or through the [`View`], not both.
#[derive(Clone)]
pub struct ViewEvents {
    q: Arc<EventQueue>,
}

impl ViewEvents {
    /// Everything queued right now, in order (with the replacement rule
    /// already applied to what was not taken in time).
    pub fn take_all(&self) -> Vec<ViewEvent> {
        self.q.take_all()
    }

    /// Waits until something is queued or the view ended, at most
    /// `timeout`. Returns whether that is the case.
    pub async fn wait(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let n = self.q.notify.notified();
            if !self.q.is_empty() || self.q.is_done() {
                return true;
            }
            if tokio::time::timeout_at(deadline, n).await.is_err() {
                return !self.q.is_empty() || self.q.is_done();
            }
        }
    }

    /// The view ended and its last event ([`ViewEvent::Closed`]) was taken.
    pub fn finished(&self) -> bool {
        self.q.is_done() && self.q.is_empty()
    }

    /// Bytes of output queued and not taken.
    pub fn queued_output_bytes(&self) -> usize {
        self.q.inner.lock().unwrap().output_bytes
    }
}

/// The receiving half of a view's events.
struct EventRx {
    q: Arc<EventQueue>,
}

impl EventRx {
    fn take_all(&self) -> Vec<ViewEvent> {
        self.q.take_all()
    }

    async fn recv(&self, timeout: Duration) -> Option<ViewEvent> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let n = self.q.notify.notified();
            if let Some(e) = self.q.try_pop() {
                return Some(e);
            }
            if self.q.is_done() {
                return None;
            }
            if tokio::time::timeout_at(deadline, n).await.is_err() {
                return self.q.try_pop();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The view core: sessions (protocol views), recovery and the input writer

/// One protocol view behind the handle.
struct Session {
    sid: u64,
    open: TerminalViewOpenResult,
    hub: usize,
    conn: Arc<Connection>,
    epoch: String,
    last_sequence: u64,
    connected: bool,
    /// Terminals with a `full` frame in the current epoch.
    full_seen: HashSet<String>,
    /// Per terminal, the facts of its latest frame that carried them, in
    /// the current epoch (as received, not as taken by the caller).
    frames: HashMap<String, FrameFacts>,
    /// Seq of the next input to send (optimistic while inputs are in flight).
    next_seq: u64,
    /// Seq after the last answered input.
    confirmed: u64,
    /// The last answer did not tell whether the seq was consumed: the next
    /// input is sent alone (a probe) and realigned once if needed.
    uncertain: bool,
    /// An input failed: nothing new is sent until the inputs in flight are
    /// answered (then `next_seq` = `confirmed`).
    draining: bool,
}

enum Phase {
    Open(Box<Session>),
    Recovering,
    Closed(String, String),
}

struct InputItem {
    id: u64,
    terminal: Option<TerminalId>,
    input: TerminalViewInput,
    waiters: Vec<oneshot::Sender<Result<(), ViewError>>>,
    /// Report a failure as [`ViewEvent::InputFailed`] (enqueued without a waiter).
    report: bool,
    at: Instant,
    retried: bool,
}

/// The size a view asks for: the whole view's, and each terminal's own for
/// a view whose open result says `terminal_sizes`
/// (protocol/terminal-sizes.md).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewSize {
    pub cols: u16,
    pub rows: u16,
    pub terminals: Vec<TerminalSize>,
}

impl ViewSize {
    /// One size for the whole view, none per terminal.
    pub fn new(cols: u16, rows: u16) -> ViewSize {
        ViewSize {
            cols,
            rows,
            terminals: Vec::new(),
        }
    }
}

/// The sizes a view holds after `older` and then `newer` were given: a
/// terminal keeps the last size given for it, so `newer`'s entries first,
/// then `older`'s for terminals `newer` does not name, the oldest dropped
/// beyond [`MAX_TERMINAL_SIZES`]. Sending the result is the same as sending
/// both in order.
pub(crate) fn merge_sizes(older: &[TerminalSize], newer: &[TerminalSize]) -> Vec<TerminalSize> {
    let mut out = newer.to_vec();
    for t in older {
        if out.len() >= MAX_TERMINAL_SIZES {
            break;
        }
        if !out.iter().any(|n| n.terminal_id == t.terminal_id) {
            out.push(t.clone());
        }
    }
    out
}

/// Keeps the sizes of the view's members only. The source forgets a
/// terminal's size when the terminal leaves the view, and the caller gives it
/// again when it joins (protocol/terminal-sizes.md), so a reopen sends no
/// size the view no longer holds and departed terminals never crowd out a
/// member's size.
pub(crate) fn keep_members<'a>(sizes: &mut Vec<TerminalSize>, members: impl IntoIterator<Item = &'a str>) {
    let members: HashSet<&str> = members.into_iter().collect();
    sizes.retain(|t| members.contains(t.terminal_id.as_str()));
}

struct CoreState {
    phase: Phase,
    mode: ViewMode,
    /// The latest size of the whole view, and each member's last own size
    /// (merged over all resizes, kept for the current members only: what the
    /// view holds; a reopen sends it).
    size: ViewSize,
    /// The latest theme given, state like the size: a new protocol view
    /// knows none, so a reopen sends it as the view's first input.
    theme: Option<Theme>,
    next_sid: u64,
    queue: VecDeque<InputItem>,
    next_item: u64,
    recent: VecDeque<Instant>,
    stats: RecoveryStats,
    /// The caller hid the view (`visibility`): an end is final, never a
    /// reopen (reopening would make the view the active client again).
    hidden: bool,
}

pub(crate) struct ViewCore {
    pub(crate) machine: MachineId,
    pub(crate) target: Target,
    pub(crate) opts: ViewOptions,
    pub(crate) client: Weak<crate::client::Inner>,
    pub(crate) q: Arc<EventQueue>,
    st: Mutex<CoreState>,
    wake: Notify,
}

/// The dispatcher's side of one protocol view (registered in the client).
pub(crate) struct ViewSink {
    pub view_id: String,
    pub machine: MachineId,
    pub hub: usize,
    pub gen: u64,
    pub core: Arc<ViewCore>,
    sid: u64,
}

/// What an event did to the session.
pub(crate) enum Handled {
    Continue,
    /// The session ended; `close_on_hub` when it is still open there (a
    /// local overflow).
    Ended {
        close_on_hub: bool,
    },
}

impl ViewSink {
    pub(crate) fn is_closed(&self) -> bool {
        !self.core.session_is(self.sid)
    }

    /// Ends this protocol view on the client side (hub lost, route moved,
    /// client shut down); the core decides whether to reopen.
    pub(crate) fn end(&self, code: &str, message: &str) {
        self.core.session_ended(self.sid, code, message);
    }

    pub(crate) fn on_event(&self, p: TerminalViewEventParams) -> Handled {
        self.core.on_event(self.sid, p)
    }
}

fn fail_item(q: &EventQueue, item: InputItem, err: ViewError) {
    for w in item.waiters {
        let _ = w.send(Err(err.clone()));
    }
    if item.report {
        q.push(ViewEvent::InputFailed {
            item: item.id,
            error: err,
        });
    }
}

fn ok_item(item: InputItem) {
    for w in item.waiters {
        let _ = w.send(Ok(()));
    }
}

#[cfg(test)]
impl CoreState {
    fn phase_next_seq(&self) -> u64 {
        match &self.phase {
            Phase::Open(s) => s.next_seq,
            _ => 0,
        }
    }
}

impl ViewCore {
    pub(crate) fn new(
        machine: MachineId,
        target: Target,
        opts: ViewOptions,
        client: Weak<crate::client::Inner>,
        mode: ViewMode,
        size: ViewSize,
    ) -> Arc<ViewCore> {
        let q = Arc::new(EventQueue {
            inner: Mutex::new(QInner::default()),
            notify: Notify::new(),
            limit: opts.max_queued_bytes,
        });
        let core = Arc::new(ViewCore {
            machine,
            target,
            opts,
            client,
            q,
            st: Mutex::new(CoreState {
                phase: Phase::Recovering,
                mode,
                size,
                theme: None,
                next_sid: 1,
                queue: VecDeque::new(),
                next_item: 1,
                recent: VecDeque::new(),
                stats: RecoveryStats::default(),
                hidden: false,
            }),
            wake: Notify::new(),
        });
        tokio::spawn(writer(core.clone()));
        core
    }

    /// Installs a freshly opened protocol view. `reopened`: the caller gets
    /// `Reset { reopened: true }` and the membership first.
    pub(crate) fn install(
        self: &Arc<Self>,
        open: TerminalViewOpenResult,
        hub: usize,
        gen: u64,
        conn: Arc<Connection>,
        reopened: bool,
    ) -> Option<Arc<ViewSink>> {
        let mut st = self.st.lock().unwrap();
        if matches!(st.phase, Phase::Closed(..)) {
            return None;
        }
        let sid = st.next_sid;
        st.next_sid += 1;
        st.mode = open.mode.clone();
        keep_members(&mut st.size.terminals, open.terminals.iter().map(|t| t.terminal_id.as_str()));
        if reopened {
            self.q.push(ViewEvent::Reset {
                source_epoch: open.source_epoch.clone(),
                reopened: true,
            });
            self.q.push(ViewEvent::Members {
                tab_id: open.tab_id.clone(),
                terminals: open.terminals.clone(),
            });
        }
        let view_id = open.view_id.0.clone();
        st.phase = Phase::Open(Box::new(Session {
            sid,
            epoch: open.source_epoch.clone(),
            open,
            hub,
            conn,
            last_sequence: 0,
            connected: true,
            full_seen: HashSet::new(),
            frames: HashMap::new(),
            next_seq: 1,
            confirmed: 1,
            uncertain: false,
            draining: false,
        }));
        if reopened {
            // The new protocol view knows no theme: the view's one goes
            // first, ahead of anything the caller sends once it sees the
            // reset (a focus that brings the view to the front).
            if let Some(t) = st.theme.clone() {
                let id = st.next_item;
                st.next_item += 1;
                st.queue.push_front(InputItem {
                    id,
                    terminal: None,
                    input: TerminalViewInput::Theme(t),
                    waiters: Vec::new(),
                    report: false,
                    at: Instant::now(),
                    retried: false,
                });
            }
        }
        drop(st);
        self.wake.notify_one();
        Some(Arc::new(ViewSink {
            view_id,
            machine: self.machine.clone(),
            hub,
            gen,
            core: self.clone(),
            sid,
        }))
    }

    fn frame_facts(&self, terminal: &str) -> Option<FrameFacts> {
        match &self.st.lock().unwrap().phase {
            Phase::Open(s) => s.frames.get(terminal).copied(),
            _ => None,
        }
    }

    fn read_selection_supported(&self) -> bool {
        matches!(&self.st.lock().unwrap().phase, Phase::Open(s) if s.open.read_selection)
    }

    fn terminal_sizes_supported(&self) -> bool {
        matches!(&self.st.lock().unwrap().phase, Phase::Open(s) if s.open.terminal_sizes)
    }

    fn session_is(&self, sid: u64) -> bool {
        matches!(&self.st.lock().unwrap().phase, Phase::Open(s) if s.sid == sid)
    }

    pub(crate) fn is_recovering(&self) -> bool {
        matches!(self.st.lock().unwrap().phase, Phase::Recovering)
    }

    pub(crate) fn is_final(&self) -> bool {
        matches!(self.st.lock().unwrap().phase, Phase::Closed(..))
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        let st = self.st.lock().unwrap();
        (st.size.cols, st.size.rows)
    }

    /// The whole size a reopen asks for (every terminal's last own size).
    pub(crate) fn view_size(&self) -> ViewSize {
        self.st.lock().unwrap().size.clone()
    }

    /// How long a recovery that starts now waits first (pacing of repeated
    /// recoveries).
    pub(crate) fn pacing_delay(&self) -> Duration {
        let st = self.st.lock().unwrap();
        let k = st.recent.len() as u32;
        let r = &self.opts.recovery;
        if k <= 1 {
            Duration::ZERO
        } else {
            r.retry_base
                .saturating_mul(1u32 << (k - 2).min(16))
                .min(r.retry_max)
        }
    }

    fn session_ended(self: &Arc<Self>, sid: u64, code: &str, message: &str) {
        let mut st = self.st.lock().unwrap();
        if !matches!(&st.phase, Phase::Open(s) if s.sid == sid) {
            return;
        }
        self.end_locked(&mut st, code, message);
    }

    /// The current protocol view ended with `code`: reopen or end.
    fn end_locked(self: &Arc<Self>, st: &mut CoreState, code: &str, message: &str) {
        let recoverable = RECOVERABLE_CODES.contains(&code)
            && !st.hidden
            && tokio::runtime::Handle::try_current().is_ok()
            && self.client.strong_count() > 0;
        if !recoverable {
            self.final_locked(st, code, message);
            return;
        }
        tracing::info!(machine = %self.machine, code, %message, "terminal view ended; reopening");
        st.phase = Phase::Recovering;
        let now = Instant::now();
        let window = self.opts.recovery.repeat_window;
        st.recent.retain(|t| now.duration_since(*t) < window);
        st.recent.push_back(now);
        st.stats.count += 1;
        st.stats.last_reason = Some(code.to_owned());
        for item in st.queue.drain(..) {
            fail_item(
                &self.q,
                item,
                ViewError::not_ready(NotReady::Recovering, "the view is being reopened"),
            );
        }
        self.wake.notify_one();
        tokio::spawn(crate::client::recover_view(
            self.clone(),
            code.to_owned(),
            message.to_owned(),
        ));
    }

    fn final_locked(&self, st: &mut CoreState, code: &str, message: &str) {
        if matches!(st.phase, Phase::Closed(..)) {
            return;
        }
        st.phase = Phase::Closed(code.to_owned(), message.to_owned());
        let err = ViewError::Closed {
            code: code.to_owned(),
            message: message.to_owned(),
        };
        for item in st.queue.drain(..) {
            fail_item(&self.q, item, err.clone());
        }
        self.q.push(ViewEvent::Closed {
            code: code.to_owned(),
            message: message.to_owned(),
        });
        self.wake.notify_one();
    }

    /// Ends the view for good (a final reason, or recovery failed).
    pub(crate) fn finish(&self, code: &str, message: &str) {
        let mut st = self.st.lock().unwrap();
        self.final_locked(&mut st, code, message);
    }

    /// Closed by the caller: ends the view and returns the protocol view to
    /// close on its hub, if one is open.
    fn close_by_caller(&self, message: &str) -> Option<(Arc<Connection>, String)> {
        let mut st = self.st.lock().unwrap();
        let open = match &st.phase {
            Phase::Open(s) => Some((s.conn.clone(), s.open.view_id.0.clone())),
            _ => None,
        };
        self.final_locked(&mut st, "closed", message);
        open
    }

    fn on_event(self: &Arc<Self>, sid: u64, p: TerminalViewEventParams) -> Handled {
        let mut st = self.st.lock().unwrap();
        let Phase::Open(s) = &mut st.phase else {
            return Handled::Ended {
                close_on_hub: false,
            };
        };
        if s.sid != sid {
            return Handled::Ended {
                close_on_hub: false,
            };
        }
        let seq = p.sequence.to_u64().unwrap_or(0);
        if seq <= s.last_sequence {
            tracing::warn!(view = %s.open.view_id, seq, last = s.last_sequence, "ignoring an out-of-order terminal event");
            return Handled::Continue;
        }
        let mut overflow = false;
        let first = s.last_sequence == 0;
        s.last_sequence = seq;
        // The first notification of a protocol view has nothing to clear
        // unless its epoch differs from the open result's.
        if (p.reset && !first) || p.source_epoch != s.epoch {
            s.epoch = p.source_epoch.clone();
            s.full_seen.clear();
            s.frames.clear();
            self.q.push(ViewEvent::Reset {
                source_epoch: p.source_epoch.clone(),
                reopened: false,
            });
        }
        let mut closed: Option<(String, String)> = None;
        // The latest membership in these events.
        let mut members: Option<Vec<String>> = None;
        for e in p.events {
            let ev = match e {
                TerminalViewEvent::Output(o) => {
                    if o.kind == OutputKind::Full {
                        s.full_seen.insert(o.terminal_id.0.clone());
                    }
                    if let Some(f) = FrameFacts::of(&o) {
                        s.frames.insert(o.terminal_id.0.clone(), f);
                    }
                    ViewEvent::Output(o)
                }
                TerminalViewEvent::View(v) => {
                    s.full_seen
                        .retain(|t| v.terminals.iter().any(|x| x.terminal_id.as_str() == t));
                    s.frames
                        .retain(|t, _| v.terminals.iter().any(|x| x.terminal_id.as_str() == t));
                    members = Some(v.terminals.iter().map(|x| x.terminal_id.as_str().to_owned()).collect());
                    ViewEvent::Members {
                        tab_id: v.tab_id,
                        terminals: v.terminals,
                    }
                }
                TerminalViewEvent::State(x) => {
                    s.connected = x.connected;
                    s.full_seen.clear();
                    s.frames.clear();
                    ViewEvent::State {
                        connected: x.connected,
                        code: x.code,
                    }
                }
                TerminalViewEvent::InputMode(m) => ViewEvent::InputMode(m),
                TerminalViewEvent::Clipboard(c) => ViewEvent::Clipboard(c),
                TerminalViewEvent::Optional(o) => ViewEvent::Optional(o),
                TerminalViewEvent::Error(e) => {
                    closed = Some((e.code.unwrap_or_else(|| "error".to_owned()), e.message));
                    continue;
                }
                TerminalViewEvent::Unknown(v) => ViewEvent::Unknown(v),
            };
            if !self.q.push(ev) {
                overflow = true;
                break;
            }
        }
        if let Some(m) = &members {
            keep_members(&mut st.size.terminals, m.iter().map(String::as_str));
        }
        if overflow {
            self.end_locked(
                &mut st,
                OVERFLOW,
                "this client did not take the view's output in time",
            );
            return Handled::Ended { close_on_hub: true };
        }
        if p.closed == Some(true) || closed.is_some() {
            let (code, message) =
                closed.unwrap_or_else(|| ("closed".to_owned(), "the view was closed".to_owned()));
            self.end_locked(&mut st, &code, &message);
            return Handled::Ended {
                close_on_hub: false,
            };
        }
        Handled::Continue
    }

    // -----------------------------------------------------------------
    // Input queue

    fn enqueue(
        &self,
        terminal: Option<&TerminalId>,
        input: TerminalViewInput,
        waiter: Option<oneshot::Sender<Result<(), ViewError>>>,
    ) -> Result<u64, ViewError> {
        let mut st = self.st.lock().unwrap();
        let st = &mut *st;
        input.validate_for(&st.mode)?;
        if input.targets_terminal() && terminal.is_none() {
            return Err(ViewError::Invalid("this input needs a terminal_id".into()));
        }
        let resize = match &input {
            TerminalViewInput::Resize {
                cols,
                rows,
                terminals,
            } => Some(ViewSize {
                cols: *cols,
                rows: *rows,
                terminals: terminals.clone(),
            }),
            _ => None,
        };
        let theme = match &input {
            TerminalViewInput::Theme(t) => Some(t.clone()),
            _ => None,
        };
        match &st.phase {
            Phase::Closed(code, message) => {
                return Err(ViewError::Closed {
                    code: code.clone(),
                    message: message.clone(),
                })
            }
            Phase::Recovering => {
                if resize.is_none() && theme.is_none() {
                    return Err(ViewError::not_ready(
                        NotReady::Recovering,
                        "the view is being reopened",
                    ));
                }
                // A size and a theme are state: the reopen uses them.
                if let Some(size) = resize {
                    st.size = ViewSize {
                        terminals: merge_sizes(&st.size.terminals, &size.terminals),
                        ..size
                    };
                }
                if theme.is_some() {
                    st.theme = theme;
                }
                let id = st.next_item;
                st.next_item += 1;
                if let Some(w) = waiter {
                    let _ = w.send(Ok(()));
                }
                return Ok(id);
            }
            Phase::Open(s) => {
                if let Some(t) = terminal.filter(|_| input.targets_terminal()) {
                    if !s.connected {
                        return Err(ViewError::not_ready(
                            NotReady::Reconnecting,
                            "the view is reconnecting",
                        ));
                    }
                    if !s.full_seen.contains(t.as_str()) {
                        return Err(ViewError::not_ready(
                            NotReady::NoFrame,
                            format!("no frame of terminal {t} in this epoch yet"),
                        ));
                    }
                }
            }
        }
        if let TerminalViewInput::Visibility { visible } = &input {
            // From now on (in input order): a hidden view is never reopened.
            st.hidden = !visible;
        }
        if theme.is_some() {
            st.theme = theme;
        }
        if let Some(size) = resize {
            st.size = ViewSize {
                terminals: merge_sizes(&st.size.terminals, &size.terminals),
                ..size.clone()
            };
            // Coalescing: a resize not sent yet takes the newest size, and
            // the terminal sizes of both (the newest for each terminal).
            if let Some(it) = st
                .queue
                .iter_mut()
                .find(|i| matches!(i.input, TerminalViewInput::Resize { .. }))
            {
                let TerminalViewInput::Resize { terminals: older, .. } = &it.input else {
                    unreachable!()
                };
                it.input = TerminalViewInput::Resize {
                    cols: size.cols,
                    rows: size.rows,
                    terminals: merge_sizes(older, &size.terminals),
                };
                it.report |= waiter.is_none();
                it.waiters.extend(waiter);
                return Ok(it.id);
            }
        }
        if st.queue.len() >= MAX_INPUTS_WAITING {
            return Err(ViewError::not_ready(
                NotReady::Backlog,
                format!("{MAX_INPUTS_WAITING} inputs of this view are waiting to be sent"),
            ));
        }
        let id = st.next_item;
        st.next_item += 1;
        st.queue.push_back(InputItem {
            id,
            terminal: terminal.cloned(),
            input,
            report: waiter.is_none(),
            waiters: waiter.into_iter().collect(),
            at: Instant::now(),
            retried: false,
        });
        self.wake.notify_one();
        Ok(id)
    }

    async fn send(
        &self,
        terminal: Option<&TerminalId>,
        input: TerminalViewInput,
    ) -> Result<(), ViewError> {
        let (tx, rx) = oneshot::channel();
        self.enqueue(terminal, input, Some(tx))?;
        rx.await.unwrap_or_else(|_| {
            Err(ViewError::Closed {
                code: "closed".into(),
                message: "the view was closed".into(),
            })
        })
    }

    /// `terminal.view.read_selection` on the current protocol view. Not an
    /// input: it bypasses the input queue and takes no seq. Refused here,
    /// without a request, when the view does not offer it or cannot answer
    /// for the terminal right now.
    async fn read_selection(&self, read: SelectionRead) -> Result<String, ViewError> {
        let (conn, params) = {
            let st = self.st.lock().unwrap();
            let s = match &st.phase {
                Phase::Closed(code, message) => {
                    return Err(ViewError::Closed {
                        code: code.clone(),
                        message: message.clone(),
                    })
                }
                Phase::Recovering => {
                    return Err(ViewError::not_ready(
                        NotReady::Recovering,
                        "the view is being reopened",
                    ))
                }
                Phase::Open(s) => s,
            };
            if !s.open.read_selection {
                return Err(ViewError::Unsupported(
                    "this view does not read selections".into(),
                ));
            }
            if !s.connected {
                return Err(ViewError::not_ready(
                    NotReady::Reconnecting,
                    "the view is reconnecting",
                ));
            }
            let t = &read.terminal;
            if !s.full_seen.contains(t.as_str()) {
                return Err(ViewError::not_ready(
                    NotReady::NoFrame,
                    format!("no frame of terminal {t} in this epoch yet"),
                ));
            }
            let params = TerminalViewReadSelectionParams {
                view_id: s.open.view_id.clone(),
                terminal_id: read.terminal,
                source_epoch: read.source_epoch.unwrap_or_else(|| s.epoch.clone()),
                anchor: read.anchor,
                cursor: read.cursor,
                content_revision: read.content_revision,
            };
            (s.conn.clone(), params)
        };
        let p = serde_json::to_value(&params).map_err(|e| ViewError::Invalid(e.to_string()))?;
        let r = conn
            .request(yahui_protocol::methods::TERMINAL_VIEW_READ_SELECTION, p)
            .await
            .map_err(ViewError::Refused)?;
        serde_json::from_value::<TerminalViewReadSelectionResult>(r)
            .map(|r| r.text)
            .map_err(|e| ViewError::Other(format!("bad terminal.view.read_selection result: {e}")))
    }
}

/// One `terminal.view.read_selection` ([`View::read_selection`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionRead {
    pub terminal: TerminalId,
    /// Both cells are included, in either order (rows as
    /// [`CellPoint`]: `top_row + y` of the frame the selection was made on).
    pub anchor: CellPoint,
    pub cursor: CellPoint,
    /// The frame's content revision: the read is refused with
    /// `content_stale` once the content moved on. `None`: rows as they are now.
    pub content_revision: Option<u64>,
    /// The epoch of the frame the cells came from; `None`: the view's
    /// current epoch. A caller that may lag the view names it, so a read
    /// across a reset is refused (`target_stale`) instead of reading other
    /// rows.
    pub source_epoch: Option<String>,
}

/// One input sent and not answered.
struct InFlight {
    item: InputItem,
    sid: u64,
    seq: u64,
    probe: bool,
    resp: PendingResponse,
}

/// The view's one input writer: sends queued inputs in order, at most
/// [`MAX_INPUTS_IN_FLIGHT`] at a time, and settles their outcomes in the
/// same order.
async fn writer(core: Arc<ViewCore>) {
    let mut inflight: VecDeque<InFlight> = VecDeque::new();
    loop {
        let mut next_deadline: Option<Instant> = None;
        {
            let mut st = core.st.lock().unwrap();
            let st = &mut *st;
            if let Phase::Closed(..) = st.phase {
                // Answers of what is in flight no longer matter to anyone
                // but their waiters, who get "closed" when dropped.
                return;
            }
            // Inputs that waited too long are refused, never sent late.
            let now = Instant::now();
            while st
                .queue
                .front()
                .is_some_and(|i| now.duration_since(i.at) > MAX_INPUT_WAIT)
            {
                let item = st.queue.pop_front().unwrap();
                fail_item(
                    &core.q,
                    item,
                    ViewError::not_ready(NotReady::Backlog, "the input waited too long to be sent"),
                );
            }
            while let Phase::Open(s) = &mut st.phase {
                let mine = inflight.iter().filter(|f| f.sid == s.sid).count();
                if st.queue.is_empty()
                    || s.draining
                    || (s.uncertain && mine > 0)
                    || inflight.len() >= MAX_INPUTS_IN_FLIGHT
                {
                    break;
                }
                let item = st.queue.pop_front().unwrap();
                if let Some(t) = item
                    .terminal
                    .as_ref()
                    .filter(|_| item.input.targets_terminal())
                {
                    let why = if !s.connected {
                        Some(ViewError::not_ready(
                            NotReady::Reconnecting,
                            "the view is reconnecting",
                        ))
                    } else if !s.full_seen.contains(t.as_str()) {
                        Some(ViewError::not_ready(
                            NotReady::NoFrame,
                            format!("no frame of terminal {t} in this epoch yet"),
                        ))
                    } else {
                        None
                    };
                    if let Some(e) = why {
                        fail_item(&core.q, item, e);
                        continue;
                    }
                }
                let seq = s.next_seq;
                s.next_seq += 1;
                let mut p = json!({
                    "view_id": s.open.view_id,
                    "seq": seq.to_string(),
                    "source_epoch": s.epoch,
                    "input": item.input,
                });
                if let Some(t) = &item.terminal {
                    p["terminal_id"] = json!(t);
                }
                let resp = s.conn.start_request("terminal.view.send", p);
                inflight.push_back(InFlight {
                    item,
                    sid: s.sid,
                    seq,
                    probe: s.uncertain,
                    resp,
                });
            }
            if let Some(i) = st.queue.front() {
                next_deadline = Some(i.at + MAX_INPUT_WAIT);
            }
        }
        let wake = core.wake.notified();
        let deadline = async {
            match next_deadline {
                Some(d) => tokio::time::sleep_until(d.into()).await,
                None => std::future::pending().await,
            }
        };
        match inflight.front_mut() {
            Some(f) => {
                tokio::select! {
                    r = &mut f.resp => {
                        let f = inflight.pop_front().unwrap();
                        settle(&core, &inflight, f, r);
                    }
                    _ = wake => {}
                    _ = deadline => {}
                }
            }
            None => {
                tokio::select! {
                    _ = wake => {}
                    _ = deadline => {}
                }
            }
        }
    }
}

/// The outcome of one sent input.
fn settle(
    core: &ViewCore,
    inflight: &VecDeque<InFlight>,
    f: InFlight,
    r: Result<Value, CallError>,
) {
    let mut st = core.st.lock().unwrap();
    let st = &mut *st;
    let InFlight {
        mut item,
        sid,
        seq,
        probe,
        ..
    } = f;
    let session = match &mut st.phase {
        Phase::Open(s) if s.sid == sid => Some(s),
        _ => None,
    };
    let failure: ViewError = match r {
        Ok(_) => {
            if let Some(s) = session {
                s.confirmed = seq + 1;
                s.uncertain = false;
                finish_drain(s, inflight);
            }
            ok_item(item);
            return;
        }
        Err(CallError::Closed) => {
            if let Some(s) = session {
                // It may have been written; never resend.
                s.confirmed = seq + 1;
                s.uncertain = true;
                s.draining = true;
            }
            ViewError::OutcomeUnknown("the hub connection ended before the answer".into())
        }
        Err(e) => {
            let api = e.api();
            match api.as_ref().map(|a| a.code.as_str()) {
                Some("outcome_unknown") => {
                    if let Some(s) = session {
                        s.confirmed = seq + 1;
                        s.uncertain = true;
                        s.draining = true;
                    }
                    ViewError::OutcomeUnknown(api.map(|a| a.message).unwrap_or_default())
                }
                Some("invalid_input")
                    if api
                        .as_ref()
                        .and_then(|a| a.details.as_ref())
                        .and_then(|d| d.get("expected_seq"))
                        .is_some() =>
                {
                    let expected = api
                        .as_ref()
                        .and_then(|a| a.details.as_ref())
                        .and_then(|d| d.get("expected_seq"))
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok());
                    match (session, expected) {
                        // Sent alone after an uncertain outcome and rejected
                        // before dispatch: realign and send it once more.
                        (Some(s), Some(n)) if probe && !s.draining && !item.retried => {
                            s.next_seq = n;
                            s.confirmed = n;
                            s.uncertain = false;
                            item.retried = true;
                            st.queue.push_front(item);
                            core.wake.notify_one();
                            return;
                        }
                        (Some(s), Some(n)) => {
                            // Behind an earlier failure: not applied.
                            s.confirmed = n;
                            s.uncertain = false;
                            let was_draining = s.draining;
                            s.draining = true;
                            if was_draining {
                                finish_drain(s, inflight);
                                fail_item(
                                    &core.q,
                                    item,
                                    ViewError::not_ready(
                                        NotReady::AfterFailure,
                                        "not applied: an earlier input of this view failed",
                                    ),
                                );
                                return;
                            }
                            ViewError::Refused(e)
                        }
                        _ => ViewError::Refused(e),
                    }
                }
                Some("native_not_ready") => {
                    if let Some(s) = session {
                        s.confirmed = seq;
                        s.uncertain = true;
                        s.draining = true;
                    }
                    ViewError::not_ready(
                        NotReady::Reconnecting,
                        api.map(|a| a.message).unwrap_or_default(),
                    )
                }
                _ => {
                    if let Some(s) = session {
                        s.confirmed = seq;
                        s.uncertain = true;
                        s.draining = true;
                    }
                    ViewError::Refused(e)
                }
            }
        }
    };
    // A failure: inputs queued behind it are not sent.
    if let Phase::Open(s) = &mut st.phase {
        if s.sid == sid {
            for later in st.queue.drain(..) {
                fail_item(
                    &core.q,
                    later,
                    ViewError::not_ready(
                        NotReady::AfterFailure,
                        format!("not sent: input {} of this view failed", item.id),
                    ),
                );
            }
            finish_drain(s, inflight);
        }
    }
    fail_item(&core.q, item, failure);
    core.wake.notify_one();
}

/// Ends the drain once nothing of the session is in flight.
fn finish_drain(s: &mut Session, inflight: &VecDeque<InFlight>) {
    if s.draining && !inflight.iter().any(|f| f.sid == s.sid) {
        s.next_seq = s.confirmed;
        s.draining = false;
    }
}

/// The input side of a view, cheap to clone: usable from any task while
/// events are taken elsewhere.
///
/// - **Order.** One FIFO per view; one writer sends in that order and
///   pipelines: up to [`MAX_INPUTS_IN_FLIGHT`] inputs in flight. Inputs from
///   several tasks are ordered by the moment their call returned.
/// - **Bounded, never late.** At most [`MAX_INPUTS_WAITING`] inputs wait to
///   be sent, and none longer than [`MAX_INPUT_WAIT`]; past either the input
///   is refused ([`NotReady::Backlog`]). While the view is being reopened, or
///   a terminal has no frame in the current epoch, or the native connection
///   is down, input is refused at once ([`NotReady`]); nothing is replayed.
/// - **Failures.** When one input fails, the inputs queued behind it at that
///   moment are not sent ([`NotReady::AfterFailure`]); an input that was
///   already sent behind it gets its own outcome. A failed [`Self::enqueue`]d
///   input is reported as [`ViewEvent::InputFailed`] naming its item id.
/// - **Resize coalesces**: a resize not sent yet takes the newest size, and
///   for each terminal its newest own size (the same item id is returned).
///   During a reopen a resize only sets the size the reopen uses. A reopen
///   asks for every terminal's last own size, as the view held them.
/// - **The theme is state** like the size: the latest one given is the
///   first input of a reopened view, before anything queued after the
///   reset; during a reopen a theme only sets it.
#[derive(Clone)]
pub struct ViewInputs {
    core: Arc<ViewCore>,
}

impl ViewInputs {
    /// Queues one input (validated for the mode first) and returns its item
    /// id at once. A failure later is reported as [`ViewEvent::InputFailed`].
    pub fn enqueue(
        &self,
        terminal: Option<&TerminalId>,
        input: TerminalViewInput,
    ) -> Result<u64, ViewError> {
        self.core.enqueue(terminal, input, None)
    }

    /// Queues one input and waits for its outcome (the same queue as
    /// [`Self::enqueue`]).
    pub async fn send(
        &self,
        terminal: Option<&TerminalId>,
        input: TerminalViewInput,
    ) -> Result<(), ViewError> {
        self.core.send(terminal, input).await
    }

    /// The view's current mode.
    pub fn mode(&self) -> ViewMode {
        self.core.st.lock().unwrap().mode.clone()
    }

    /// [`View::read_selection`], from any task.
    pub async fn read_selection(&self, read: SelectionRead) -> Result<String, ViewError> {
        self.core.read_selection(read).await
    }

    /// [`View::frame_facts`], from any task.
    pub fn frame_facts(&self, terminal: &str) -> Option<FrameFacts> {
        self.core.frame_facts(terminal)
    }

    /// [`View::read_selection_supported`], from any task.
    pub fn read_selection_supported(&self) -> bool {
        self.core.read_selection_supported()
    }

    /// [`View::terminal_sizes_supported`], from any task.
    pub fn terminal_sizes_supported(&self) -> bool {
        self.core.terminal_sizes_supported()
    }
}

// ---------------------------------------------------------------------------
// The handle

/// An open terminal view. Dropping it closes the view (in the background).
pub struct View {
    core: Arc<ViewCore>,
    rx: EventRx,
    members: Vec<ViewTerminal>,
    tab_id: Option<TabId>,
    screens: HashMap<String, Screen>,
    keep_screens: bool,
    closed: Option<(String, String)>,
    released: bool,
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View")
            .field("view_id", &self.view_id())
            .field("machine", &self.core.machine)
            .field("hub", &self.hub())
            .field("mode", &self.mode())
            .field("closed", &self.closed)
            .finish()
    }
}

impl View {
    pub(crate) fn new(core: Arc<ViewCore>, open: &TerminalViewOpenResult) -> View {
        View {
            rx: EventRx { q: core.q.clone() },
            keep_screens: core.opts.screens,
            core,
            members: open.terminals.clone(),
            tab_id: open.tab_id.clone(),
            screens: HashMap::new(),
            closed: None,
            released: false,
        }
    }

    fn with_session<T>(&self, f: impl FnOnce(&Session) -> T) -> Option<T> {
        match &self.core.st.lock().unwrap().phase {
            Phase::Open(s) => Some(f(s)),
            _ => None,
        }
    }

    /// The id of the protocol view behind this handle now. It changes when
    /// the library reopens the view; nothing else depends on it.
    pub fn view_id(&self) -> String {
        self.with_session(|s| s.open.view_id.0.clone())
            .unwrap_or_default()
    }

    pub fn machine(&self) -> &MachineId {
        &self.core.machine
    }

    pub fn target(&self) -> &Target {
        &self.core.target
    }

    /// The hub the view goes through now (the last one while reopening).
    pub fn hub(&self) -> usize {
        self.with_session(|s| s.hub).unwrap_or(usize::MAX)
    }

    pub fn mode(&self) -> ViewMode {
        self.core.st.lock().unwrap().mode.clone()
    }

    /// The current protocol view's open result as the source sent it.
    pub fn open_result(&self) -> Option<TerminalViewOpenResult> {
        self.with_session(|s| s.open.clone())
    }

    /// The viewed tab and current members (as of the events taken so far).
    pub fn tab_id(&self) -> Option<&TabId> {
        self.tab_id.as_ref()
    }

    pub fn members(&self) -> &[ViewTerminal] {
        &self.members
    }

    /// The latest `source_epoch` received.
    pub fn source_epoch(&self) -> String {
        self.with_session(|s| s.epoch.clone()).unwrap_or_default()
    }

    /// The next input seq of the current protocol view.
    pub fn next_input_seq(&self) -> u64 {
        self.with_session(|s| s.next_seq).unwrap_or(1)
    }

    /// How often the view was reopened, and why the last time.
    pub fn recoveries(&self) -> RecoveryStats {
        self.core.st.lock().unwrap().stats.clone()
    }

    /// The view is being reopened right now.
    pub fn recovering(&self) -> bool {
        self.core.is_recovering()
    }

    /// The size the view asks for (the latest resize).
    pub fn size(&self) -> (u16, u16) {
        self.core.size()
    }

    /// The reason, once [`ViewEvent::Closed`] was taken.
    pub fn closed(&self) -> Option<(&str, &str)> {
        self.closed.as_ref().map(|(c, m)| (c.as_str(), m.as_str()))
    }

    pub fn screen(&self, terminal: &str) -> Option<&Screen> {
        self.screens.get(terminal)
    }

    /// Screens by terminal id (always empty without [`ViewOptions::screens`]).
    pub fn screens(&self) -> &HashMap<String, Screen> {
        &self.screens
    }

    /// A detached handle on the received events (see [`ViewEvents`]).
    pub fn events(&self) -> ViewEvents {
        ViewEvents {
            q: self.core.q.clone(),
        }
    }

    /// A handle on the input queue (see [`ViewInputs`]).
    pub fn inputs(&self) -> ViewInputs {
        ViewInputs {
            core: self.core.clone(),
        }
    }

    fn member_size(&self, t: &str) -> Option<(u16, u16)> {
        let m = self.members.iter().find(|m| m.terminal_id.as_str() == t)?;
        Some((m.cols?, m.rows?))
    }

    fn apply(&mut self, e: &ViewEvent) {
        match e {
            ViewEvent::Members { tab_id, terminals } => {
                self.tab_id = tab_id.clone();
                self.members = terminals.clone();
                if !self.keep_screens {
                    return;
                }
                self.screens
                    .retain(|t, _| terminals.iter().any(|m| m.terminal_id.as_str() == t));
                for m in terminals {
                    if let (Some(c), Some(r), Some(s)) =
                        (m.cols, m.rows, self.screens.get_mut(m.terminal_id.as_str()))
                    {
                        s.set_size(c, r);
                    }
                }
            }
            ViewEvent::Output(o) if self.keep_screens => {
                let fallback = self
                    .member_size(o.terminal_id.as_str())
                    .unwrap_or_else(|| self.core.size());
                let s = self
                    .screens
                    .entry(o.terminal_id.0.clone())
                    .or_insert_with(|| Screen::new(fallback.0, fallback.1));
                s.apply(o, Some(fallback));
            }
            ViewEvent::Reset { .. } => self.screens.clear(),
            ViewEvent::Closed { code, message } => {
                self.closed = Some((code.clone(), message.clone()));
                self.released = true;
            }
            _ => {}
        }
    }

    /// The next event (applied to the screens first), or `None` on timeout
    /// or after the view ended and every event was taken.
    pub async fn next_event(&mut self, timeout: Duration) -> Option<ViewEvent> {
        let e = self.rx.recv(timeout).await?;
        self.apply(&e);
        Some(e)
    }

    /// Takes and applies the events queued at the time of the call. Events
    /// that arrive while these are applied wait for the next call, so a
    /// producer faster than the consumer cannot keep this from returning.
    pub fn drain(&mut self) -> Vec<ViewEvent> {
        let out = self.rx.take_all();
        for e in &out {
            self.apply(e);
        }
        out
    }

    /// Takes events until `f` holds. Fails when the view ends first or on
    /// timeout.
    pub async fn wait_until(
        &mut self,
        timeout: Duration,
        what: &str,
        mut f: impl FnMut(&View) -> bool,
    ) -> Result<(), ViewError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            self.drain();
            if f(self) {
                return Ok(());
            }
            if let Some((code, message)) = &self.closed {
                return Err(ViewError::Closed {
                    code: code.clone(),
                    message: message.clone(),
                });
            }
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return Err(ViewError::Timeout(what.to_owned()));
            }
            if let Some(e) = self.next_event(left).await {
                let _ = e;
            }
        }
    }

    /// Waits until some screen (or `terminal`'s) contains `text`.
    pub async fn wait_text(
        &mut self,
        terminal: Option<&str>,
        text: &str,
        timeout: Duration,
    ) -> Result<(), ViewError> {
        let what = format!("text {text:?}");
        self.wait_until(timeout, &what, |v| match terminal {
            Some(t) => v.screen(t).is_some_and(|s| s.text().contains(text)),
            None => v.screens.values().any(|s| s.text().contains(text)),
        })
        .await
    }

    /// Waits until a `full` frame of `terminal` arrived in the current epoch
    /// (input to it is accepted then).
    pub async fn wait_ready(&mut self, terminal: &str, timeout: Duration) -> Result<(), ViewError> {
        let what = format!("a frame of {terminal}");
        self.wait_until(timeout, &what, |v| {
            v.with_session(|s| s.connected && s.full_seen.contains(terminal))
                .unwrap_or(false)
                && (!v.keep_screens || v.screens.get(terminal).is_some_and(Screen::has_full))
        })
        .await
    }

    // ---------------------------------------------------------------
    // Input

    /// Queues one input and returns its item id at once ([`ViewInputs::enqueue`]).
    pub fn enqueue(
        &self,
        terminal: Option<&TerminalId>,
        input: TerminalViewInput,
    ) -> Result<u64, ViewError> {
        self.core.enqueue(terminal, input, None)
    }

    /// Sends one input (`terminal` for per-terminal inputs) and waits for
    /// its outcome. Validated for the mode first; see the module docs for
    /// seq and resend rules.
    pub async fn send(
        &self,
        terminal: Option<&TerminalId>,
        input: TerminalViewInput,
    ) -> Result<(), ViewError> {
        self.core.send(terminal, input).await
    }

    /// Rendered mode: a batch of semantic events for one terminal.
    pub async fn semantic(
        &self,
        terminal: &TerminalId,
        events: Vec<InputEvent>,
    ) -> Result<(), ViewError> {
        self.send(Some(terminal), TerminalViewInput::Semantic { events })
            .await
    }

    /// Stream mode: human input bytes.
    pub async fn bytes(&self, terminal: &TerminalId, data: Vec<u8>) -> Result<(), ViewError> {
        self.send(
            Some(terminal),
            TerminalViewInput::Bytes {
                data: Base64Bytes(data),
            },
        )
        .await
    }

    /// Stream mode: the emulator's automatic replies.
    pub async fn automatic(&self, terminal: &TerminalId, data: Vec<u8>) -> Result<(), ViewError> {
        self.send(
            Some(terminal),
            TerminalViewInput::Automatic {
                data: Base64Bytes(data),
            },
        )
        .await
    }

    pub async fn focus(&self, focused: bool) -> Result<(), ViewError> {
        self.send(None, TerminalViewInput::Focus { focused }).await
    }

    /// Whether the view takes [`Self::set_visible`] (its open result says
    /// `visibility`; false for older sources and for backends that close
    /// hidden views).
    pub fn visibility_supported(&self) -> bool {
        self.with_session(|s| s.open.visibility).unwrap_or(false)
    }

    /// Whether the view answers [`Self::read_selection`] (its open result
    /// says `read_selection`; rendered views of sources that can read the
    /// terminal's own text). Without it a client copies the text it draws.
    pub fn read_selection_supported(&self) -> bool {
        self.core.read_selection_supported()
    }

    /// Whether the view sizes each terminal by the size given for it
    /// ([`Self::resize`]'s `terminals`; its open result says
    /// `terminal_sizes`). Without it one size is for the whole view and a
    /// caller sends no terminal sizes.
    pub fn terminal_sizes_supported(&self) -> bool {
        self.core.terminal_sizes_supported()
    }

    /// The facts of `terminal`'s latest frame that carried them, in the
    /// current epoch, as received (events not taken yet included): a
    /// caller that draws frames itself keeps the facts of the frame it drew
    /// instead ([`FrameFacts::of`]).
    pub fn frame_facts(&self, terminal: &str) -> Option<FrameFacts> {
        self.core.frame_facts(terminal)
    }

    /// The text from `anchor` to `cursor` of a member terminal as the
    /// terminal holds it (`terminal.view.read_selection`): lines it wrapped
    /// to fit its width come back joined, the program's own newlines stay.
    /// Refused without a request when the view does not offer it
    /// ([`ViewError::Unsupported`]), is being reopened or reconnecting, or
    /// has no frame of the terminal in this epoch ([`ViewError::NotReady`]);
    /// the source's refusals (`content_stale`, `target_stale`,
    /// `native_not_ready`, `capability_unavailable`) come back as
    /// [`ViewError::Refused`]. The caller then copies the drawn text.
    pub async fn read_selection(&self, read: SelectionRead) -> Result<String, ViewError> {
        self.core.read_selection(read).await
    }

    /// Hides or shows the view (`visibility`). A hidden view keeps its
    /// output coming but is never reopened by the library: an end that
    /// would reopen it ends it for good (the caller opens a new view when
    /// it shows the target again).
    pub async fn set_visible(&self, visible: bool) -> Result<(), ViewError> {
        self.send(None, TerminalViewInput::Visibility { visible })
            .await
    }

    /// The client surface size of the whole view, and for a view that
    /// takes them ([`Self::terminal_sizes_supported`]) each shown terminal's
    /// own size (empty otherwise; a terminal not named keeps its last one).
    pub async fn resize(
        &self,
        cols: u16,
        rows: u16,
        terminals: Vec<TerminalSize>,
    ) -> Result<(), ViewError> {
        self.send(
            None,
            TerminalViewInput::Resize {
                cols,
                rows,
                terminals,
            },
        )
        .await
    }

    /// The view's terminal theme; kept, like the size, for a reopened
    /// view, which gets it first (see [`ViewInputs`]).
    pub async fn theme(&self, theme: Theme) -> Result<(), ViewError> {
        self.send(None, TerminalViewInput::Theme(theme)).await
    }

    fn stream_screen(&mut self, terminal: &TerminalId) -> Result<&Screen, ViewError> {
        if !self.keep_screens {
            return Err(ViewError::Invalid(
                "this view keeps no screens: send stream input as bytes".into(),
            ));
        }
        // The modes are those of everything received so far.
        self.drain();
        self.screens.get(terminal.as_str()).ok_or_else(|| {
            ViewError::not_ready(
                NotReady::NoFrame,
                format!("no screen of terminal {terminal} yet"),
            )
        })
    }

    /// Types text: committed text (rendered; `\n` as Enter) or its bytes
    /// (stream).
    pub async fn type_text(&mut self, terminal: &TerminalId, text: &str) -> Result<(), ViewError> {
        if self.mode() == ViewMode::Stream {
            let data = self.stream_screen(terminal)?.encode_text(text);
            return self.bytes(terminal, data).await;
        }
        let mut events = Vec::new();
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                events.push(key_event(&Key::Enter));
            }
            if !part.is_empty() {
                events.push(InputEvent::Text {
                    text: part.to_owned(),
                });
            }
        }
        for chunk in events.chunks(yahui_protocol::terminal::MAX_SEMANTIC_EVENTS) {
            self.semantic(terminal, chunk.to_vec()).await?;
        }
        Ok(())
    }

    /// Presses a key (semantic key event, or its bytes for the current modes).
    pub async fn key(&mut self, terminal: &TerminalId, key: &Key) -> Result<(), ViewError> {
        if self.mode() == ViewMode::Stream {
            let data = self
                .stream_screen(terminal)?
                .encode_key(key)
                .ok_or_else(|| ViewError::Invalid(format!("cannot encode key {key:?}")))?;
            return self.bytes(terminal, data).await;
        }
        self.semantic(terminal, vec![key_event(key)]).await
    }

    /// Pastes text (semantic paste, or bracketed bytes when mode 2004 is on).
    pub async fn paste(&mut self, terminal: &TerminalId, text: &str) -> Result<(), ViewError> {
        if self.mode() == ViewMode::Stream {
            let data = self.stream_screen(terminal)?.encode_paste(text);
            return self.bytes(terminal, data).await;
        }
        self.semantic(
            terminal,
            vec![InputEvent::Paste {
                text: text.to_owned(),
            }],
        )
        .await
    }

    /// Rendered mode: one mouse event.
    pub async fn mouse(&self, terminal: &TerminalId, m: MouseEvent) -> Result<(), ViewError> {
        self.semantic(terminal, vec![InputEvent::Mouse(m)]).await
    }

    /// Closes the view (`terminal.view.close`). Returns the source's
    /// `closed` (false while the view was being reopened).
    pub async fn close(mut self) -> Result<bool, ViewError> {
        self.released = true;
        let Some((conn, view_id)) = self.core.close_by_caller("closed by this client") else {
            return Ok(false);
        };
        let r = conn
            .request("terminal.view.close", json!({"view_id": view_id}))
            .await
            .map_err(ViewError::Refused)?;
        Ok(r.get("closed").and_then(Value::as_bool).unwrap_or(false))
    }
}

impl Drop for View {
    fn drop(&mut self) {
        if self.released && self.core.is_final() {
            return;
        }
        let Some((conn, view_id)) = self.core.close_by_caller("the view handle was dropped") else {
            return;
        };
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(async move {
                let _ = conn
                    .request("terminal.view.close", json!({"view_id": view_id}))
                    .await;
            });
        }
    }
}

/// A key as a semantic key event (Herdr key names).
pub fn key_event(key: &Key) -> InputEvent {
    let (name, modifiers) = key.semantic();
    let generated_text = match key {
        Key::Char(c) => Some(c.to_string()),
        _ => None,
    };
    InputEvent::Key(KeyEvent {
        key: name,
        modifiers,
        phase: None,
        repeat: false,
        repeat_count: None,
        shifted_codepoint: None,
        generated_text,
        tracks_release: false,
        physical_key_id: None,
    })
}

/// A JSON summary of a view's screens: `{terminal_id: {text, lines, cols,
/// rows, cursor: {x, y, visible}}}` (for tools and tests).
pub fn screens_json(v: &View) -> Value {
    let mut m = serde_json::Map::new();
    for t in v.members() {
        let Some(s) = v.screen(t.terminal_id.as_str()) else {
            continue;
        };
        let (cols, rows) = s.size();
        let (x, y) = s.cursor();
        m.insert(
            t.terminal_id.0.clone(),
            json!({"text": s.text(), "lines": s.lines(), "cols": cols, "rows": rows,
                   "cursor": {"x": x, "y": y, "visible": s.cursor_visible()}}),
        );
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::terminal::OutputFrame;

    fn out(t: &str, kind: &str, n: usize) -> ViewEvent {
        ViewEvent::Output(
            serde_json::from_value::<OutputFrame>(json!({
                "terminal_id": t, "kind": kind,
                "data": base64_of(&vec![b'x'; n]),
            }))
            .unwrap(),
        )
    }

    fn base64_of(b: &[u8]) -> String {
        serde_json::to_value(Base64Bytes(b.to_vec()))
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn queue(limit: usize) -> EventQueue {
        EventQueue {
            inner: Mutex::new(QInner::default()),
            notify: Notify::new(),
            limit,
        }
    }

    #[test]
    fn appends_past_the_bound_drop_untaken_output_but_a_full_frame_always_fits() {
        let q = queue(100);
        assert!(
            q.push(out("a", "full", 500)),
            "a full frame is kept over the bound"
        );
        assert!(q.push(ViewEvent::State {
            connected: true,
            code: None
        }));
        assert!(q.push(out("a", "append", 60)));
        assert!(!q.push(out("a", "append", 60)), "overflow");
        let left = q.take_all();
        assert_eq!(left.len(), 1, "only the ordered event is left: {left:?}");
        assert!(matches!(left[0], ViewEvent::State { .. }));
        // A newer full frame replaces older output of its terminal.
        assert!(q.push(out("a", "full", 10)));
        assert!(q.push(out("a", "append", 10)));
        assert!(q.push(out("a", "full", 20)));
        let left = q.take_all();
        assert_eq!(left.len(), 1);
        assert_eq!(output_len(&left[0]), 20);
    }

    async fn read_json(r: &mut (impl tokio::io::AsyncRead + Unpin)) -> Value {
        use tokio::io::AsyncReadExt;
        let mut h = [0u8; 4];
        r.read_exact(&mut h).await.unwrap();
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        r.read_exact(&mut b).await.unwrap();
        serde_json::from_slice(&b).unwrap()
    }

    async fn write_json(w: &mut (impl tokio::io::AsyncWrite + Unpin), v: Value) {
        use tokio::io::AsyncWriteExt;
        let b = serde_json::to_vec(&v).unwrap();
        w.write_all(&(b.len() as u32).to_be_bytes()).await.unwrap();
        w.write_all(&b).await.unwrap();
    }

    /// A hub (played here) that answers the hello, then every request with
    /// `answer(request)`, and reports each request it read.
    async fn hub_conn(
        answer: fn(&Value) -> Value,
    ) -> (Arc<Connection>, tokio::sync::mpsc::UnboundedReceiver<Value>) {
        let (client, hub) = tokio::io::duplex(64 * 1024);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let (mut rd, mut wr) = tokio::io::split(hub);
            let hello = read_json(&mut rd).await;
            assert_eq!(hello["method"], "session.hello");
            write_json(&mut wr, json!({"jsonrpc": "2.0", "id": "hello", "result": {"gateway_id": "gw"}})).await;
            loop {
                let req = read_json(&mut rd).await;
                let mut a = answer(&req);
                a["jsonrpc"] = json!("2.0");
                a["id"] = req["id"].clone();
                let _ = tx.send(req);
                write_json(&mut wr, a).await;
            }
        });
        let invite = crate::Invite::local("gw", std::path::Path::new("/nonexistent/hub.sock"));
        let meter = Arc::new(yahui_protocol::network::Meter::new(
            yahui_protocol::network::LatencyKind::RoundTrip,
        ));
        let (conn, _notes) = Connection::handshake(
            &invite,
            client,
            &crate::ConnectOptions::default(),
            meter,
            "tls",
            "192.0.2.4:7443",
            crate::wire::WireCount::new(),
            None,
        )
        .await
        .unwrap();
        (conn, rx)
    }

    fn opened(read_selection: bool) -> TerminalViewOpenResult {
        serde_json::from_value(json!({
            "view_id": "tv_1", "input_seq": "1", "source_epoch": "se_1", "mode": "rendered",
            "terminals": [{"terminal_id": "term-1", "cols": 20, "rows": 4}],
            "read_selection": read_selection,
        }))
        .unwrap()
    }

    fn rendered_frame(top_row: u64, revision: u64) -> TerminalViewEventParams {
        serde_json::from_value(json!({
            "view_id": "tv_1", "sequence": "1", "source_epoch": "se_1", "reset": true,
            "events": [{"type": "output", "terminal_id": "term-1", "kind": "full",
                        "cols": 20, "rows": 4, "data": base64_of(b"x"),
                        "top_row": top_row, "content_revision": revision}],
        }))
        .unwrap()
    }

    fn read(content_revision: Option<u64>) -> SelectionRead {
        SelectionRead {
            terminal: TerminalId::from("term-1"),
            anchor: CellPoint { row: 120, col: 4 },
            cursor: CellPoint { row: 122, col: 17 },
            content_revision,
            source_epoch: None,
        }
    }

    fn sizes(list: &[(&str, u16, u16)]) -> Vec<TerminalSize> {
        list.iter()
            .map(|(t, cols, rows)| TerminalSize {
                terminal_id: TerminalId::from(*t),
                cols: *cols,
                rows: *rows,
            })
            .collect()
    }

    /// A terminal keeps the last size given for it: the newest list first,
    /// then the older sizes of terminals it does not name, at most 64 (the
    /// oldest dropped).
    #[test]
    fn terminal_sizes_merge_newest_first_and_bounded() {
        let older = sizes(&[("a", 10, 5), ("b", 20, 5)]);
        let newer = sizes(&[("b", 30, 6), ("c", 40, 7)]);
        assert_eq!(
            merge_sizes(&older, &newer),
            sizes(&[("b", 30, 6), ("c", 40, 7), ("a", 10, 5)])
        );
        let many = |p: &str| -> Vec<TerminalSize> {
            (0..64)
                .map(|i| TerminalSize {
                    terminal_id: TerminalId::from(format!("{p}{i}")),
                    cols: 10,
                    rows: 5,
                })
                .collect()
        };
        let merged = merge_sizes(&many("old"), &many("new"));
        assert_eq!(merged, many("new"));
    }

    /// Sizes are state: a resize during a reopen keeps each terminal's
    /// earlier size where it names none, and the reopen asks for all.
    #[tokio::test]
    async fn a_reopen_asks_for_every_terminals_last_size() {
        let core = ViewCore::new(
            MachineId::from("m_1"),
            Target::Tab(TabId::from("tab-1")),
            ViewOptions::default(),
            Weak::new(),
            ViewMode::Stream,
            ViewSize {
                cols: 80,
                rows: 24,
                terminals: sizes(&[("t1", 40, 24), ("t2", 39, 24)]),
            },
        );
        let resize = |cols, rows, t: &[(&str, u16, u16)]| TerminalViewInput::Resize {
            cols,
            rows,
            terminals: sizes(t),
        };
        core.enqueue(None, resize(120, 30, &[("t1", 120, 14)]), None)
            .unwrap();
        assert_eq!(
            core.view_size(),
            ViewSize {
                cols: 120,
                rows: 30,
                terminals: sizes(&[("t1", 120, 14), ("t2", 39, 24)]),
            }
        );
        assert_eq!(core.size(), (120, 30));
    }

    /// The view holds sizes of its members only, as the source does: one
    /// for a terminal that never joined, or that left, is forgotten (the
    /// caller gives it again when the terminal joins), so a reopen does not
    /// send it.
    #[tokio::test]
    async fn sizes_are_kept_for_the_members_only() {
        let (conn, _seen) = hub_conn(|_| json!({"result": {}})).await;
        let core = ViewCore::new(
            MachineId::from("m_1"),
            Target::Tab(TabId::from("tab-1")),
            ViewOptions::default(),
            Weak::new(),
            ViewMode::Stream,
            ViewSize {
                cols: 80,
                rows: 24,
                terminals: sizes(&[("t1", 40, 24), ("t2", 39, 24), ("t3", 30, 10)]),
            },
        );
        let open: TerminalViewOpenResult = serde_json::from_value(json!({
            "view_id": "tv_1", "input_seq": "1", "source_epoch": "se_1", "mode": "stream",
            "tab_id": "tab-1", "terminal_sizes": true,
            "terminals": [{"terminal_id": "t1", "cols": 40, "rows": 24},
                          {"terminal_id": "t2", "cols": 39, "rows": 24}],
        }))
        .unwrap();
        let sink = core.install(open, 0, 1, conn, false).unwrap();
        assert_eq!(core.view_size().terminals, sizes(&[("t1", 40, 24), ("t2", 39, 24)]));
        let left: TerminalViewEventParams = serde_json::from_value(json!({
            "view_id": "tv_1", "sequence": "1", "source_epoch": "se_1", "reset": false,
            "events": [{"type": "view", "tab_id": "tab-1",
                        "terminals": [{"terminal_id": "t1", "cols": 40, "rows": 24}]}],
        }))
        .unwrap();
        assert!(matches!(sink.on_event(left), Handled::Continue));
        assert_eq!(core.view_size().terminals, sizes(&[("t1", 40, 24)]));
    }

    /// A rendered view keeps each terminal's latest frame facts and reads a
    /// selection with `terminal.view.read_selection` on the view's own
    /// connection: view id, terminal, the epoch, both cells and the
    /// revision as given; the answer's text comes back as is.
    #[tokio::test]
    async fn a_selection_is_read_from_the_source_with_the_frames_facts() {
        let (conn, mut seen) = hub_conn(|_| json!({"result": {"text": "one long line\nnext"}})).await;
        let core = ViewCore::new(
            MachineId::from("m_1"),
            Target::Terminal(TerminalId::from("term-1")),
            ViewOptions::default(),
            Weak::new(),
            ViewMode::Rendered,
            ViewSize::new(20, 4),
        );
        let sink = core.install(opened(true), 0, 1, conn, false).unwrap();
        let inputs = ViewInputs { core: core.clone() };
        assert!(inputs.read_selection_supported());
        // No frame yet: refused here.
        let e = inputs.read_selection(read(Some(42))).await.unwrap_err();
        assert!(matches!(e, ViewError::NotReady { reason: NotReady::NoFrame, .. }), "{e:?}");
        assert!(matches!(sink.on_event(rendered_frame(118, 42)), Handled::Continue));
        assert_eq!(
            inputs.frame_facts("term-1"),
            Some(FrameFacts { top_row: Some(118), content_revision: Some(42) })
        );
        let text = inputs.read_selection(read(Some(42))).await.unwrap();
        assert_eq!(text, "one long line\nnext");
        let req = seen.recv().await.unwrap();
        assert_eq!(req["method"], "terminal.view.read_selection");
        assert_eq!(
            req["params"],
            json!({"view_id": "tv_1", "terminal_id": "term-1", "source_epoch": "se_1",
                   "anchor": {"row": 120, "col": 4}, "cursor": {"row": 122, "col": 17},
                   "content_revision": 42})
        );
        // Not an input: the input seq did not move.
        assert_eq!(core.st.lock().unwrap().phase_next_seq(), 1);
        // A named epoch goes as named (the source refuses a stale one).
        let mut r = read(None);
        r.source_epoch = Some("se_0".into());
        inputs.read_selection(r).await.unwrap();
        let req = seen.recv().await.unwrap();
        assert_eq!(req["params"]["source_epoch"], "se_0");
        assert!(req["params"].get("content_revision").is_none());
        // A connection drop clears the facts.
        let mut down = rendered_frame(0, 0);
        down.sequence = serde_json::from_value(json!("2")).unwrap();
        down.events = vec![serde_json::from_value(json!({"type": "state", "connected": false})).unwrap()];
        sink.on_event(down);
        assert_eq!(inputs.frame_facts("term-1"), None);
    }

    /// The source's refusal comes back with its code, so the caller falls
    /// back to the drawn text.
    #[tokio::test]
    async fn a_stale_read_comes_back_as_the_sources_refusal() {
        let (conn, _seen) = hub_conn(|_| {
            json!({"error": {"code": -32000, "message": "content changed",
                             "data": {"code": "content_stale", "message": "content changed", "retry": "never"}}})
        })
        .await;
        let core = ViewCore::new(
            MachineId::from("m_1"),
            Target::Terminal(TerminalId::from("term-1")),
            ViewOptions::default(),
            Weak::new(),
            ViewMode::Rendered,
            ViewSize::new(20, 4),
        );
        let sink = core.install(opened(true), 0, 1, conn, false).unwrap();
        sink.on_event(rendered_frame(0, 7));
        let e = ViewInputs { core: core.clone() }
            .read_selection(read(Some(7)))
            .await
            .unwrap_err();
        assert!(matches!(e, ViewError::Refused(_)), "{e:?}");
        assert_eq!(e.code().as_deref(), Some("content_stale"));
    }

    /// A view whose open result does not offer the read refuses it without
    /// a request, with the code the source would give.
    #[tokio::test]
    async fn a_view_without_read_selection_refuses_without_asking() {
        let (conn, mut seen) = hub_conn(|_| json!({"result": {"text": "never"}})).await;
        let core = ViewCore::new(
            MachineId::from("m_1"),
            Target::Terminal(TerminalId::from("term-1")),
            ViewOptions::default(),
            Weak::new(),
            ViewMode::Rendered,
            ViewSize::new(20, 4),
        );
        let sink = core.install(opened(false), 0, 1, conn, false).unwrap();
        sink.on_event(rendered_frame(0, 1));
        let inputs = ViewInputs { core: core.clone() };
        assert!(!inputs.read_selection_supported());
        let e = inputs.read_selection(read(None)).await.unwrap_err();
        assert!(matches!(e, ViewError::Unsupported(_)), "{e:?}");
        assert_eq!(e.code().as_deref(), Some("capability_unavailable"));
        assert!(seen.try_recv().is_err(), "nothing was sent");
    }
}
