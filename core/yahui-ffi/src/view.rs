//! A terminal view: events out (pulled), input in.

use crate::error::FfiError;
use crate::records::*;
use crate::rt::Rt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yahui_client::{View, ViewEvents, ViewInputs};
use yahui_protocol::terminal::{Base64Bytes, TerminalViewInput};
use yahui_protocol::TerminalId;

/// One open terminal view. Events are taken with `next_events`; input
/// methods may be called concurrently with it from any thread or actor.
///
/// The view heals itself: when the protocol view behind it ends for a
/// recoverable reason (a queue overflow, a route move, a lost connection),
/// the library reopens it and `next_events` yields `Reset { reopened: true }`,
/// the members and new `Full` frames (a repaint); `info().view_id` changes,
/// nothing else does. It ends (`Closed`) only for a final reason.
///
/// Input goes through one ordered queue per view, sent by one writer in
/// call order (pipelined). `enqueue_…` methods are synchronous and return
/// an item id at once (a failure later arrives as `InputFailed` naming that
/// id); the `async` methods use the same queue and return the outcome.
/// Releasing the object closes the view in the background.
#[derive(uniffi::Object)]
pub struct TerminalView {
    rt: Arc<Rt>,
    view: Mutex<Option<View>>,
    inputs: ViewInputs,
    events: ViewEvents,
    taking: tokio::sync::Mutex<()>,
    info: Mutex<ViewInfo>,
    /// The source epoch of the events handed to the caller so far: a
    /// selection is made on frames of this epoch, so its read names it
    /// (a read across a reset the caller has not taken yet is refused).
    taken_epoch: Mutex<String>,
}

impl TerminalView {
    pub(crate) fn new(rt: Arc<Rt>, view: View) -> Arc<TerminalView> {
        let info = ViewInfo {
            view_id: view.view_id(),
            machine_id: view.machine().to_string(),
            hub: view.hub() as u32,
            recoveries: 0,
            mode: (&view.mode()).into(),
            tab_id: view.tab_id().map(|t| t.to_string()),
            members: view.members().iter().map(ViewMember::from).collect(),
            closed: None,
            visibility: view.visibility_supported(),
            read_selection: view.read_selection_supported(),
            terminal_sizes: view.terminal_sizes_supported(),
        };
        let taken_epoch = Mutex::new(view.source_epoch());
        Arc::new(TerminalView {
            taken_epoch,
            rt,
            events: view.events(),
            inputs: view.inputs(),
            view: Mutex::new(Some(view)),
            taking: tokio::sync::Mutex::new(()),
            info: Mutex::new(info),
        })
    }

    fn take_now(&self) -> Vec<ViewEvent> {
        let raw = self.events.take_all();
        let mut info = self.info.lock().unwrap();
        raw.into_iter()
            .map(|e| {
                match &e {
                    yahui_client::ViewEvent::Members { tab_id, terminals } => {
                        info.tab_id = tab_id.as_ref().map(|t| t.to_string());
                        info.members = terminals.iter().map(ViewMember::from).collect();
                    }
                    yahui_client::ViewEvent::Reset {
                        source_epoch,
                        reopened,
                    } => {
                        *self.taken_epoch.lock().unwrap() = source_epoch.clone();
                        if *reopened {
                            if let Some(v) = self.view.lock().unwrap().as_ref() {
                                info.view_id = v.view_id();
                                info.hub = v.hub() as u32;
                                info.mode = (&v.mode()).into();
                                info.recoveries = v.recoveries().count;
                                info.visibility = v.visibility_supported();
                                info.read_selection = v.read_selection_supported();
                                info.terminal_sizes = v.terminal_sizes_supported();
                            }
                        }
                    }
                    yahui_client::ViewEvent::Closed { code, message } => {
                        info.closed = Some(ViewClosed {
                            code: code.clone(),
                            message: message.clone(),
                        });
                    }
                    _ => {}
                }
                ViewEvent::from(e)
            })
            .collect()
    }

    async fn send(
        self: Arc<Self>,
        terminal: Option<String>,
        input: TerminalViewInput,
    ) -> Result<(), FfiError> {
        let rt = self.rt.clone();
        let inputs = self.inputs.clone();
        rt.run(async move {
            let t = terminal.map(TerminalId::from);
            inputs.send(t.as_ref(), input).await.map_err(FfiError::from)
        })
        .await?
    }

    fn enqueue(&self, terminal: Option<String>, input: TerminalViewInput) -> Result<u64, FfiError> {
        let t = terminal.map(TerminalId::from);
        self.inputs
            .enqueue(t.as_ref(), input)
            .map_err(FfiError::from)
    }

    fn semantic_input(events: Vec<SemanticInput>) -> TerminalViewInput {
        TerminalViewInput::Semantic {
            events: events.into_iter().map(Into::into).collect(),
        }
    }

    async fn semantic_batch(
        self: Arc<Self>,
        terminal_id: String,
        events: Vec<SemanticInput>,
    ) -> Result<(), FfiError> {
        self.send(Some(terminal_id), Self::semantic_input(events))
            .await
    }
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        // The view's own drop closes it on the hub with a spawned request:
        // give it this runtime's context.
        let _g = self.rt.handle().enter();
        drop(self.view.get_mut().unwrap().take());
    }
}

#[uniffi::export]
impl TerminalView {
    /// Identity, mode and members (as of the events taken so far).
    pub fn info(&self) -> ViewInfo {
        self.info.lock().unwrap().clone()
    }

    /// Waits until the view has events and returns all of them, in order
    /// (`Closed` last). `None` once the view ended and everything was taken.
    /// Until this is called again, new events wait in the view's bounded
    /// queue (see the crate docs).
    pub async fn next_events(self: Arc<Self>) -> Option<Vec<ViewEvent>> {
        let rt = self.rt.clone();
        rt.run(async move {
            let _one = self.taking.lock().await;
            loop {
                let batch = self.take_now();
                if !batch.is_empty() {
                    return Some(batch);
                }
                if self.events.finished() {
                    return None;
                }
                self.events.wait(Duration::from_secs(3600)).await;
            }
        })
        .await
        .ok()
        .flatten()
    }

    /// Like `next_events`, but returns an empty list after `timeout_ms`
    /// without events.
    pub async fn next_events_timeout(self: Arc<Self>, timeout_ms: u32) -> Option<Vec<ViewEvent>> {
        let rt = self.rt.clone();
        rt.run(async move {
            let _one = self.taking.lock().await;
            let batch = self.take_now();
            if !batch.is_empty() {
                return Some(batch);
            }
            if self.events.finished() {
                return None;
            }
            self.events
                .wait(Duration::from_millis(u64::from(timeout_ms)))
                .await;
            let batch = self.take_now();
            if batch.is_empty() && self.events.finished() {
                return None;
            }
            Some(batch)
        })
        .await
        .ok()
        .flatten()
    }

    /// Bytes of output received and not taken yet.
    pub fn queued_output_bytes(&self) -> u64 {
        self.events.queued_output_bytes() as u64
    }

    // Ordered, non-blocking input: returns the item id at once.

    /// Rendered views: queues one semantic key event.
    pub fn enqueue_key(&self, terminal_id: String, key: KeyInput) -> Result<u64, FfiError> {
        self.enqueue(
            Some(terminal_id),
            Self::semantic_input(vec![SemanticInput::Key(key)]),
        )
    }

    /// Rendered views: queues committed text (an IME commit).
    pub fn enqueue_text(&self, terminal_id: String, text: String) -> Result<u64, FfiError> {
        self.enqueue(
            Some(terminal_id),
            Self::semantic_input(vec![SemanticInput::Text(text)]),
        )
    }

    /// Rendered views: queues a paste.
    pub fn enqueue_paste(&self, terminal_id: String, text: String) -> Result<u64, FfiError> {
        self.enqueue(
            Some(terminal_id),
            Self::semantic_input(vec![SemanticInput::Paste(text)]),
        )
    }

    /// Rendered views: queues one mouse event.
    pub fn enqueue_mouse(&self, terminal_id: String, mouse: MouseInput) -> Result<u64, FfiError> {
        self.enqueue(
            Some(terminal_id),
            Self::semantic_input(vec![SemanticInput::Mouse(mouse)]),
        )
    }

    /// Rendered views: queues a batch of 1–64 semantic events (one input).
    pub fn enqueue_semantic(
        &self,
        terminal_id: String,
        events: Vec<SemanticInput>,
    ) -> Result<u64, FfiError> {
        self.enqueue(Some(terminal_id), Self::semantic_input(events))
    }

    /// Stream views: queues bytes the emulator encoded from human input.
    pub fn enqueue_bytes(&self, terminal_id: String, data: Vec<u8>) -> Result<u64, FfiError> {
        self.enqueue(
            Some(terminal_id),
            TerminalViewInput::Bytes {
                data: Base64Bytes(data),
            },
        )
    }

    /// Stream views: queues the emulator's automatic replies.
    pub fn enqueue_automatic(&self, terminal_id: String, data: Vec<u8>) -> Result<u64, FfiError> {
        self.enqueue(
            Some(terminal_id),
            TerminalViewInput::Automatic {
                data: Base64Bytes(data),
            },
        )
    }

    /// Queues a focus change.
    pub fn enqueue_focus(&self, focused: bool) -> Result<u64, FfiError> {
        self.enqueue(None, TerminalViewInput::Focus { focused })
    }

    /// Queues a focus change that also names the member terminal with the
    /// client's focus (Herdr focuses its pane, and with it the tab's cursor).
    pub fn enqueue_focus_terminal(&self, focused: bool, terminal_id: String) -> Result<u64, FfiError> {
        self.enqueue(Some(terminal_id), TerminalViewInput::Focus { focused })
    }

    /// Queues a resize: the whole view's size and, only when
    /// `info().terminal_sizes`, each shown terminal's own size (a terminal
    /// not named keeps its last one). A resize not sent yet takes the newest
    /// size and the newest size of each terminal of both (the same item id
    /// is returned).
    pub fn enqueue_resize(
        &self,
        cols: u16,
        rows: u16,
        terminals: Vec<TerminalSize>,
    ) -> Result<u64, FfiError> {
        self.enqueue(
            None,
            TerminalViewInput::Resize {
                cols,
                rows,
                terminals: terminal_sizes(terminals),
            },
        )
    }

    /// Queues hiding (`false`) or showing (`true`) the view; only when
    /// `info().visibility`. A hidden view keeps its output coming, takes no
    /// terminal input and is never reopened by the library: an end that
    /// would reopen it closes it (the caller opens a new view when it shows
    /// the tab again). Shown again, it becomes the active client of its tab
    /// as opening does.
    pub fn enqueue_visibility(&self, visible: bool) -> Result<u64, FfiError> {
        self.enqueue(None, TerminalViewInput::Visibility { visible })
    }

    // Awaitable input (the same queue).

    /// Rendered views: one semantic key event.
    pub async fn key(self: Arc<Self>, terminal_id: String, key: KeyInput) -> Result<(), FfiError> {
        self.semantic_batch(terminal_id, vec![SemanticInput::Key(key)])
            .await
    }

    /// Rendered views: committed text (an IME commit; no key translation).
    pub async fn text(self: Arc<Self>, terminal_id: String, text: String) -> Result<(), FfiError> {
        self.semantic_batch(terminal_id, vec![SemanticInput::Text(text)])
            .await
    }

    /// Rendered views: a paste (bracketed by the backend when enabled).
    pub async fn paste(self: Arc<Self>, terminal_id: String, text: String) -> Result<(), FfiError> {
        self.semantic_batch(terminal_id, vec![SemanticInput::Paste(text)])
            .await
    }

    /// Rendered views: one mouse event.
    pub async fn mouse(
        self: Arc<Self>,
        terminal_id: String,
        mouse: MouseInput,
    ) -> Result<(), FfiError> {
        self.semantic_batch(terminal_id, vec![SemanticInput::Mouse(mouse)])
            .await
    }

    /// Rendered views: a batch of 1–64 semantic events, sent as one input.
    pub async fn semantic(
        self: Arc<Self>,
        terminal_id: String,
        events: Vec<SemanticInput>,
    ) -> Result<(), FfiError> {
        self.semantic_batch(terminal_id, events).await
    }

    /// Stream views: bytes the emulator encoded from human input (1–65536).
    pub async fn bytes(
        self: Arc<Self>,
        terminal_id: String,
        data: Vec<u8>,
    ) -> Result<(), FfiError> {
        self.send(
            Some(terminal_id),
            TerminalViewInput::Bytes {
                data: Base64Bytes(data),
            },
        )
        .await
    }

    /// Stream views: the emulator's automatic replies (DA, DSR, …).
    pub async fn automatic(
        self: Arc<Self>,
        terminal_id: String,
        data: Vec<u8>,
    ) -> Result<(), FfiError> {
        self.send(
            Some(terminal_id),
            TerminalViewInput::Automatic {
                data: Base64Bytes(data),
            },
        )
        .await
    }

    /// The client window gained or lost focus.
    pub async fn focus(self: Arc<Self>, focused: bool) -> Result<(), FfiError> {
        self.send(None, TerminalViewInput::Focus { focused }).await
    }

    /// The client surface size of the whole view (2..=500 × 2..=300), and
    /// as `enqueue_resize` each shown terminal's own size.
    pub async fn resize(
        self: Arc<Self>,
        cols: u16,
        rows: u16,
        terminals: Vec<TerminalSize>,
    ) -> Result<(), FfiError> {
        self.send(
            None,
            TerminalViewInput::Resize {
                cols,
                rows,
                terminals: terminal_sizes(terminals),
            },
        )
        .await
    }

    /// A change of the view's theme (the open gave the first one).
    pub async fn theme(self: Arc<Self>, theme: Theme) -> Result<(), FfiError> {
        self.send(None, TerminalViewInput::Theme(theme.into()))
            .await
    }

    /// Rendered views whose `info().read_selection` is true: the text from
    /// `anchor` to `cursor` (both included, either order) of a member
    /// terminal as the terminal holds it: lines it wrapped to fit its width
    /// joined, the program's own newlines kept, trailing blanks dropped.
    /// Rows are `top_row + y` of the `Output` frame the selection was made
    /// on; pass that frame's `content_revision`, and the read is refused
    /// (`Refused { code: "content_stale" }`) once the content moved on. Not
    /// an input: it bypasses the input queue. On any error, copy the drawn
    /// text instead (`Refused { code: "capability_unavailable" }` when the
    /// view does not offer it; `NotReady` while it cannot answer).
    pub async fn read_selection(
        self: Arc<Self>,
        terminal_id: String,
        anchor: TerminalCell,
        cursor: TerminalCell,
        content_revision: Option<u64>,
    ) -> Result<String, FfiError> {
        let rt = self.rt.clone();
        let read = yahui_client::SelectionRead {
            terminal: TerminalId::from(terminal_id),
            anchor: anchor.into(),
            cursor: cursor.into(),
            content_revision,
            source_epoch: Some(self.taken_epoch.lock().unwrap().clone()),
        };
        let inputs = self.inputs.clone();
        rt.run(async move { inputs.read_selection(read).await.map_err(FfiError::from) })
            .await?
    }

    /// Closes the view. A pending `next_events` returns the `Closed` event
    /// (code `closed`), then `None`. Idempotent.
    pub async fn close(self: Arc<Self>) -> Result<(), FfiError> {
        let rt = self.rt.clone();
        rt.run(async move {
            let v = self.view.lock().unwrap().take();
            match v {
                Some(v) => v.close().await.map(|_| ()).map_err(FfiError::from),
                None => Ok(()),
            }
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rendered frame's `top_row` and `content_revision` reach Swift with
    /// the output, so the surface keeps the facts of the frame it drew.
    #[test]
    fn an_output_carries_its_frames_facts() {
        let o: yahui_protocol::terminal::OutputFrame = serde_json::from_value(serde_json::json!({
            "terminal_id": "term-1", "kind": "full", "data": "eA==",
            "top_row": 118, "content_revision": 42,
        }))
        .unwrap();
        match ViewEvent::from(yahui_client::ViewEvent::Output(o)) {
            ViewEvent::Output {
                top_row,
                content_revision,
                ..
            } => assert_eq!((top_row, content_revision), (Some(118), Some(42))),
            e => panic!("{e:?}"),
        }
    }

    /// A view that does not offer the read refuses with the code the
    /// source would give, so Swift has one rule: any error, copy the drawn
    /// text.
    #[test]
    fn an_unoffered_read_is_refused_as_capability_unavailable() {
        let e = FfiError::from(yahui_client::ViewError::Unsupported("no".into()));
        assert!(
            matches!(&e, FfiError::Refused { code, .. } if code == "capability_unavailable"),
            "{e:?}"
        );
    }
}
