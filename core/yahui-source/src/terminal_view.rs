//! `terminal.view.*` views of one connection (architecture §11.2–11.4).
//!
//! A [`TerminalView`] is one open view: the backend's [`ViewControl`], the
//! consumer half of its bounded channel ([`ViewEvents`]) and the public
//! state of the view:
//!
//! - **IDs.** Backends speak native IDs. Output is translated by pure
//!   derivation (`IdDeriver::terminal_id(runtime, native)`), so an event
//!   names exactly the public terminal ID the catalog publishes or will
//!   publish for that native terminal: a terminal that appears while a view
//!   is open (a split) may be named in `view`/`output` events before the
//!   coalesced catalog refresh publishes it (clients keep such frames until
//!   their catalog catches up). Input is translated back through the view's
//!   own membership (public → native as announced in the last `view` event
//!   written to the client), not through the catalog, so a client can type
//!   into a terminal as soon as it has seen it in the view.
//! - **Sequence and epoch.** `sequence` is assigned when the writer claims a
//!   notification (replaced frames never consume one) and starts at 1. The
//!   `source_epoch` is `<random>_<generation>`; each backend `reset` starts a
//!   new generation and the first notification of it has `reset: true` (so
//!   does the very first notification of a view).
//! - **Input gate.** Input for a terminal is accepted only while connected
//!   and after a `full` frame of that terminal was written in the current
//!   epoch (`native_not_ready` otherwise). View-wide inputs need only the
//!   connection.
//! - **Input order.** Sends are checked in the connection's read order
//!   (view, `seq` = previous + 1, epoch, mode, membership, gate) and the
//!   ones that pass are dispatched by one task per view, in order. A send
//!   rejected by these checks does not consume its `seq`; a send that passed
//!   them consumes it even if the backend then refuses it.

use crate::ids::IdDeriver;
use crate::view::{
    Effect, FullFrame, InputRefused, Membership, RefusedReason, ViewControl, ViewEvents,
    ViewHandle, ViewInput, ViewItem,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use yahui_protocol::jsonrpc::{Notification, RequestId, RpcError};
use yahui_protocol::methods::TERMINAL_VIEW_EVENT;
use yahui_protocol::terminal::{
    Base64Bytes, ClipboardEvent, ErrorEvent, InputModeEvent, OptionalEvent, OutputFrame,
    OutputKind, StateEvent, TerminalViewEvent, TerminalViewEventParams, TerminalViewInput,
    ViewEvent, ViewMode, ViewTerminal,
};
use yahui_protocol::{ApiError, ApiErrorCode, Retry, RuntimeId, TerminalId, ViewId};

/// One input waiting for dispatch.
pub(crate) struct InputJob {
    pub id: RequestId,
    pub seq: u64,
    pub epoch: String,
    pub input: ViewInput,
    /// The latency trace the `terminal.view.send` belongs to.
    pub trace: Option<crate::trace::TraceCtx>,
}

struct State {
    /// The open response was written; notifications may follow.
    active: bool,
    /// The first notification (reset + membership) is still to be written.
    initial: bool,
    /// The next notification carries `reset: true`.
    reset_pending: bool,
    sequence: u64,
    generation: u64,
    connected: bool,
    /// Native terminals with a `full` frame written in this epoch.
    full_seen: HashSet<String>,
    /// Membership as last written to the client.
    membership: Membership,
    /// Public → native, from `membership`.
    by_public: HashMap<String, String>,
    /// Next expected input seq.
    next_seq: u64,
    /// No more notifications (closed by the client, or `closed: true` written).
    done: bool,
}

/// One open view of a connection.
pub struct TerminalView {
    pub view_id: ViewId,
    pub runtime_id: RuntimeId,
    pub mode: ViewMode,
    /// The backend takes `visibility` input (the open result says so).
    pub visibility: bool,
    /// The backend reads selections (`terminal.view.read_selection`).
    pub read_selection: bool,
    epoch_base: String,
    deriver: Arc<IdDeriver>,
    events: ViewEvents,
    pub(crate) control: Arc<dyn ViewControl>,
    st: Mutex<State>,
    inputs: Mutex<Option<mpsc::Sender<InputJob>>>,
    /// The backend's `close` was called (or scheduled).
    released: AtomicBool,
}

/// What a claimed notification means for the writer.
pub(crate) struct Claimed {
    pub bytes: Vec<u8>,
    /// The view ended with this notification (`closed: true`).
    pub finished: bool,
}

fn biz(code: ApiErrorCode, msg: impl Into<String>, retry: Retry) -> RpcError {
    RpcError::business(&ApiError::new(code, msg, retry))
}

pub(crate) fn invalid_input(msg: impl Into<String>) -> RpcError {
    biz(
        ApiErrorCode::Unknown("invalid_input".into()),
        msg,
        Retry::Never,
    )
}

/// The business error for a refused input.
pub(crate) fn refused_error(r: &InputRefused) -> RpcError {
    let (code, retry) = match r.reason {
        RefusedReason::NotReady => (ApiErrorCode::NativeNotReady, Retry::Safe),
        RefusedReason::TargetGone | RefusedReason::Closed => {
            (ApiErrorCode::TargetStale, Retry::AfterResync)
        }
        RefusedReason::WrongMode | RefusedReason::Invalid => {
            (ApiErrorCode::Unknown("invalid_input".into()), Retry::Never)
        }
        RefusedReason::OutcomeUnknown => (ApiErrorCode::OutcomeUnknown, Retry::Never),
    };
    biz(code, r.message.clone(), retry)
}

impl TerminalView {
    pub(crate) fn new(
        view_id: ViewId,
        runtime_id: RuntimeId,
        deriver: Arc<IdDeriver>,
        handle: ViewHandle,
        events: ViewEvents,
        inputs: mpsc::Sender<InputJob>,
    ) -> TerminalView {
        let ViewHandle {
            mode,
            membership,
            control,
            visibility,
            read_selection,
        } = handle;
        let control: Arc<dyn ViewControl> = Arc::from(control);
        let mut v = TerminalView {
            view_id,
            runtime_id,
            mode,
            visibility,
            read_selection,
            epoch_base: crate::store::random_token("se"),
            deriver,
            events,
            control,
            st: Mutex::new(State {
                active: false,
                initial: true,
                reset_pending: true,
                sequence: 0,
                generation: 1,
                connected: true,
                full_seen: HashSet::new(),
                membership: Membership::default(),
                by_public: HashMap::new(),
                next_seq: 1,
                done: false,
            }),
            inputs: Mutex::new(Some(inputs)),
            released: AtomicBool::new(false),
        };
        let by_public = v.index(&membership);
        let st = v.st.get_mut().unwrap();
        st.membership = membership;
        st.by_public = by_public;
        v
    }

    fn term(&self, native: &str) -> TerminalId {
        self.deriver.terminal_id(&self.runtime_id, native)
    }

    fn index(&self, m: &Membership) -> HashMap<String, String> {
        m.members
            .iter()
            .map(|x| (self.term(&x.terminal).0, x.terminal.clone()))
            .collect()
    }

    fn epoch_of(&self, generation: u64) -> String {
        format!("{}_{generation}", self.epoch_base)
    }

    /// The current `source_epoch`.
    pub fn source_epoch(&self) -> String {
        self.epoch_of(self.st.lock().unwrap().generation)
    }

    /// Public view of a membership.
    pub fn public_members(
        &self,
        m: &Membership,
    ) -> (Option<yahui_protocol::TabId>, Vec<ViewTerminal>) {
        (
            m.tab
                .as_deref()
                .map(|t| self.deriver.tab_id(&self.runtime_id, t)),
            m.members
                .iter()
                .map(|x| ViewTerminal {
                    terminal_id: self.term(&x.terminal),
                    cols: x.cols,
                    rows: x.rows,
                })
                .collect(),
        )
    }

    /// The membership given at open (for the open result).
    pub fn initial_members(&self) -> (Option<yahui_protocol::TabId>, Vec<ViewTerminal>) {
        let m = self.st.lock().unwrap().membership.clone();
        self.public_members(&m)
    }

    /// Lets notifications flow (after the open response was written).
    pub(crate) fn activate(&self) {
        self.st.lock().unwrap().active = true;
    }

    /// Stops all delivery and input. Returns true the first time, when the
    /// caller must release the backend view (`control.close()`).
    pub(crate) fn stop(&self) -> bool {
        self.st.lock().unwrap().done = true;
        self.inputs.lock().unwrap().take();
        self.events.cancel();
        !self.released.swap(true, Ordering::SeqCst)
    }

    pub fn is_done(&self) -> bool {
        self.st.lock().unwrap().done
    }

    fn output(&self, f: FullFrame) -> TerminalViewEvent {
        TerminalViewEvent::Output(OutputFrame {
            terminal_id: self.term(&f.terminal),
            kind: OutputKind::Full,
            data: Base64Bytes(f.data),
            cols: f.cols,
            rows: f.rows,
            cursor: f.facts.cursor,
            focused: f.facts.focused,
            mouse: f.facts.mouse,
            sgr_pixels: f.facts.sgr_pixels,
            alternate_screen: f.facts.alternate_screen,
            boot_id: f.facts.boot_id,
            projection_revision: f.facts.projection_revision,
            surface_revision: f.facts.surface_revision,
            content_revision: f.facts.content_revision,
            top_row: f.facts.top_row,
        })
    }

    fn effect(&self, e: Effect) -> TerminalViewEvent {
        let t = |n: Option<String>| n.map(|n| self.term(&n));
        match e {
            Effect::Clipboard { terminal, text } => TerminalViewEvent::Clipboard(ClipboardEvent {
                text,
                terminal_id: t(terminal),
            }),
            Effect::Bell { terminal, count } => TerminalViewEvent::Optional(OptionalEvent {
                terminal_id: t(terminal),
                count: Some(count),
                ..OptionalEvent::new("bell")
            }),
            Effect::Title { title } => TerminalViewEvent::Optional(OptionalEvent {
                title,
                ..OptionalEvent::new("title")
            }),
            Effect::Notification {
                message,
                body,
                level,
            } => TerminalViewEvent::Optional(OptionalEvent {
                message: Some(message),
                body,
                level,
                ..OptionalEvent::new("notification")
            }),
            Effect::InputMode {
                terminal,
                mouse,
                report_all,
                sgr_pixels,
            } => TerminalViewEvent::InputMode(InputModeEvent {
                terminal_id: t(terminal),
                mouse,
                report_all,
                sgr_pixels,
            }),
        }
    }

    /// Takes the next notification of this view, if one is ready.
    pub(crate) fn claim(&self) -> Option<Claimed> {
        let mut st = self.st.lock().unwrap();
        if !st.active || st.done {
            return None;
        }
        let mut closed = false;
        let events = if st.initial {
            st.initial = false;
            let (tab_id, terminals) = self.public_members(&st.membership);
            vec![
                TerminalViewEvent::View(ViewEvent { tab_id, terminals }),
                TerminalViewEvent::State(StateEvent {
                    connected: true,
                    code: None,
                }),
            ]
        } else {
            loop {
                let item = self.events.pop()?;
                match item {
                    ViewItem::Members(m) => {
                        st.by_public = self.index(&m);
                        st.full_seen.retain(|t| m.contains(t));
                        let (tab_id, terminals) = self.public_members(&m);
                        st.membership = m;
                        break vec![TerminalViewEvent::View(ViewEvent { tab_id, terminals })];
                    }
                    ViewItem::Full(f) => {
                        if st.connected {
                            st.full_seen.insert(f.terminal.clone());
                        }
                        break vec![self.output(f)];
                    }
                    ViewItem::Append { terminal, data } => {
                        if self.mode != ViewMode::Stream {
                            tracing::warn!(view = %self.view_id, "dropping appended bytes of a rendered view");
                            continue;
                        }
                        break vec![TerminalViewEvent::Output(OutputFrame {
                            terminal_id: self.term(&terminal),
                            kind: OutputKind::Append,
                            data: Base64Bytes(data),
                            cols: None,
                            rows: None,
                            cursor: None,
                            focused: None,
                            mouse: None,
                            sgr_pixels: None,
                            alternate_screen: None,
                            boot_id: None,
                            projection_revision: None,
                            surface_revision: None,
                            content_revision: None,
                            top_row: None,
                        })];
                    }
                    ViewItem::Effect(e) => break vec![self.effect(e)],
                    ViewItem::Reset { code } => {
                        st.generation += 1;
                        st.connected = false;
                        st.full_seen.clear();
                        st.reset_pending = true;
                        break vec![TerminalViewEvent::State(StateEvent {
                            connected: false,
                            code: Some(code),
                        })];
                    }
                    ViewItem::Connected => {
                        st.connected = true;
                        st.full_seen.clear();
                        break vec![TerminalViewEvent::State(StateEvent {
                            connected: true,
                            code: None,
                        })];
                    }
                    ViewItem::Closed { code, message } => {
                        closed = true;
                        st.done = true;
                        break vec![TerminalViewEvent::Error(ErrorEvent {
                            message,
                            code: Some(code),
                        })];
                    }
                }
            }
        };
        st.sequence += 1;
        let params = TerminalViewEventParams {
            view_id: self.view_id.clone(),
            sequence: st.sequence.into(),
            source_epoch: self.epoch_of(st.generation),
            reset: std::mem::take(&mut st.reset_pending),
            events,
            closed: closed.then_some(true),
        };
        let bytes = serde_json::to_vec(&Notification::new(TERMINAL_VIEW_EVENT, params))
            .expect("protocol types serialize");
        if closed {
            self.inputs.lock().unwrap().take();
        }
        Some(Claimed {
            bytes,
            finished: closed,
        })
    }

    /// A replacement for a notification that does not fit in a frame: the
    /// view ends with `resource_limit`.
    pub(crate) fn oversize(&self) -> Vec<u8> {
        let mut st = self.st.lock().unwrap();
        st.done = true;
        let params = json!({
            "view_id": self.view_id,
            "sequence": st.sequence.to_string(),
            "source_epoch": self.epoch_of(st.generation),
            "reset": false,
            "events": [{"type": "error", "message": "an event exceeded the frame limit", "code": "resource_limit"}],
            "closed": true,
        });
        serde_json::to_vec(&Notification::new(TERMINAL_VIEW_EVENT, params)).expect("serializes")
    }

    /// The checks of `terminal.view.send` that run in read order. On success
    /// the seq is consumed and the job is queued for dispatch.
    pub(crate) fn admit(
        &self,
        id: RequestId,
        seq: u64,
        terminal: Option<&TerminalId>,
        source_epoch: &str,
        input: TerminalViewInput,
    ) -> Result<(mpsc::Sender<InputJob>, InputJob), RpcError> {
        let mut st = self.st.lock().unwrap();
        if st.done {
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            ));
        }
        if seq != st.next_seq {
            let mut d = serde_json::Map::new();
            d.insert("expected_seq".into(), json!(st.next_seq.to_string()));
            return Err(RpcError::business(
                &ApiError::new(
                    ApiErrorCode::Unknown("invalid_input".into()),
                    format!("input seq must be {}, got {seq}", st.next_seq),
                    Retry::Never,
                )
                .with_details(d),
            ));
        }
        let current = self.epoch_of(st.generation);
        if source_epoch != current {
            let mut d = serde_json::Map::new();
            d.insert("source_epoch".into(), json!(current));
            return Err(RpcError::business(
                &ApiError::new(
                    ApiErrorCode::TargetStale,
                    "the view's source epoch changed",
                    Retry::AfterResync,
                )
                .with_details(d),
            ));
        }
        input
            .validate_for(&self.mode)
            .map_err(|e| invalid_input(e.to_string()))?;
        let native = if input.targets_terminal() {
            let t = terminal.ok_or_else(|| invalid_input("this input needs a terminal_id"))?;
            let n = st.by_public.get(t.as_str()).cloned().ok_or_else(|| {
                biz(
                    ApiErrorCode::TargetStale,
                    format!("terminal {t} is not in this view"),
                    Retry::AfterResync,
                )
            })?;
            Some(n)
        } else {
            None
        };
        if !st.connected {
            return Err(biz(
                ApiErrorCode::NativeNotReady,
                "the view is reconnecting",
                Retry::Safe,
            ));
        }
        if let Some(n) = &native {
            if !st.full_seen.contains(n) {
                return Err(biz(
                    ApiErrorCode::NativeNotReady,
                    "no current frame of this terminal yet",
                    Retry::Safe,
                ));
            }
        }
        let view_input = match input {
            // A focused terminal that left the view (a pane just closed) is
            // not an error: the focus still applies to the view.
            TerminalViewInput::Focus { focused } => ViewInput::Focus {
                focused,
                terminal: terminal.and_then(|t| st.by_public.get(t.as_str()).cloned()),
            },
            TerminalViewInput::Resize { cols, rows } => ViewInput::Resize { cols, rows },
            TerminalViewInput::Theme(t) => ViewInput::Theme(t),
            TerminalViewInput::Visibility { .. } if !self.visibility => {
                return Err(invalid_input(
                    "this view does not take visibility (its open result has no visibility)",
                ))
            }
            TerminalViewInput::Visibility { visible } => ViewInput::Visibility { visible },
            TerminalViewInput::Semantic { events } => ViewInput::Semantic {
                terminal: native.expect("checked"),
                events,
            },
            TerminalViewInput::Bytes { data } => ViewInput::Bytes {
                terminal: native.expect("checked"),
                data: data.0,
            },
            TerminalViewInput::Automatic { data } => ViewInput::Automatic {
                terminal: native.expect("checked"),
                data: data.0,
            },
            TerminalViewInput::Unknown(_) => return Err(invalid_input("unsupported input type")),
        };
        let tx = self.inputs.lock().unwrap().clone().ok_or_else(|| {
            biz(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            )
        })?;
        st.next_seq += 1;
        Ok((
            tx,
            InputJob {
                id,
                seq,
                epoch: current,
                input: view_input,
                trace: None,
            },
        ))
    }

    /// The checks of `terminal.view.read_selection`: the view offers it,
    /// is open and connected, `source_epoch` is current, and the terminal
    /// is a member drawn in this epoch (so the client's cells came from a
    /// frame of the current native connection). Returns the native
    /// terminal.
    pub(crate) fn selection_target(
        &self,
        terminal: &TerminalId,
        source_epoch: &str,
    ) -> Result<String, RpcError> {
        if !self.read_selection {
            return Err(RpcError::business(&crate::view::selection_unavailable()));
        }
        let st = self.st.lock().unwrap();
        if st.done {
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            ));
        }
        let current = self.epoch_of(st.generation);
        if source_epoch != current {
            let mut d = serde_json::Map::new();
            d.insert("source_epoch".into(), json!(current));
            return Err(RpcError::business(
                &ApiError::new(
                    ApiErrorCode::TargetStale,
                    "the view's source epoch changed",
                    Retry::AfterResync,
                )
                .with_details(d),
            ));
        }
        let native = st.by_public.get(terminal.as_str()).cloned().ok_or_else(|| {
            biz(
                ApiErrorCode::TargetStale,
                format!("terminal {terminal} is not in this view"),
                Retry::AfterResync,
            )
        })?;
        if !st.connected {
            return Err(biz(
                ApiErrorCode::NativeNotReady,
                "the view is reconnecting",
                Retry::Safe,
            ));
        }
        if !st.full_seen.contains(&native) {
            return Err(biz(
                ApiErrorCode::NativeNotReady,
                "no current frame of this terminal yet",
                Retry::Safe,
            ));
        }
        Ok(native)
    }

    /// The recheck right before native dispatch.
    pub(crate) fn recheck(&self, job: &InputJob) -> Result<(), RpcError> {
        let st = self.st.lock().unwrap();
        if st.done {
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the view is closed",
                Retry::AfterResync,
            ));
        }
        if self.epoch_of(st.generation) != job.epoch {
            return Err(biz(
                ApiErrorCode::TargetStale,
                "the view's source epoch changed before dispatch",
                Retry::AfterResync,
            ));
        }
        if !st.connected {
            return Err(biz(
                ApiErrorCode::NativeNotReady,
                "the view is reconnecting",
                Retry::Safe,
            ));
        }
        Ok(())
    }
}

/// The result of a forwarded input.
pub(crate) fn forwarded(seq: u64) -> Value {
    json!({"input_seq": seq.to_string(), "state": "forwarded"})
}
