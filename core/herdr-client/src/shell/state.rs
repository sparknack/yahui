//! Synchronous ClientShell receive-side state: snapshot, surface baseline and
//! per-pane frames. The async connection feeds every server message through
//! [`ShellState::handle`]; tests feed synthetic messages directly.

use std::collections::HashMap;
use std::sync::Arc;

use herdr_wire::endpoint::{
    EndpointAgentCompletions, EndpointAgentViewProjection, AGENT_COMPLETIONS_KIND,
    AGENT_VIEW_PROJECTION_KIND, ENDPOINT_SNAPSHOT_KIND, HEALTH_PONG_KIND,
    PRESENTATION_EFFECTS_READY_KIND,
};
use herdr_wire::surface::{apply_patch, Decoder, PatchError};
use herdr_wire::{
    ClientShellSnapshot, NotifyKind, PaneSurfaceFrame, SemanticNotification, ServerMessage,
};

use super::frames::{render, render_input, PaneFrame, PaneRenderInput};

/// Why the surface baseline was dropped. After a reset no patch applies until
/// a full surface arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResetReason {
    /// A `PaneSurfacePatch` did not apply to the committed surface.
    PatchRejected(PatchError),
    /// A patch arrived with no committed surface.
    PatchWithoutBaseline,
    /// The optional surface codec could not decode a message against its
    /// baseline.
    Decoder(String),
    /// The snapshot's `boot_id` changed on the same connection.
    BootChanged { previous: String, current: String },
}

/// Ordered, one-shot effects and notices from the server. Delivered through
/// a bounded FIFO.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellEvent {
    /// The surface baseline was dropped (see [`ResetReason`]); frames resume
    /// with the next full surface.
    Reset(ResetReason),
    /// OSC 52 clipboard data forwarded from a pane (base64).
    Clipboard { data: String },
    /// Notification to render locally.
    Notify {
        kind: NotifyKind,
        message: String,
        body: Option<String>,
    },
    /// Foreground window title (None restores the default).
    WindowTitle { title: Option<String> },
    /// BEL from a pane.
    TerminalBell { count: u16 },
    /// Semantic notification over the control lane.
    SemanticNotification(SemanticNotification),
    /// Endpoint error the server wants shown.
    ShellError { message: String },
    /// Reply to an `endpoint.presentation.sync.v1` request.
    PresentationReady { token: String },
    /// Reply to [`super::ShellConnection::ping`].
    HealthPong { data: String },
    /// Server is shutting down; the connection ends after this.
    ServerShutdown { reason: Option<String> },
    /// A named control this crate does not interpret.
    UnknownControl { kind: String, data: String },
    /// Any other server message (graphics, terminal-attach messages, ...).
    Other(Box<ServerMessage>),
}

/// Latest-state values the server streams that are not frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShellModes {
    /// `MouseCapture { enabled, sgr_pixels }`.
    pub mouse_capture: Option<(bool, bool)>,
    /// `ClientShellKeyboardReportAll`.
    pub keyboard_report_all: Option<bool>,
    /// `endpoint.agent-completions.v1`.
    pub agent_completions: Option<EndpointAgentCompletions>,
    /// `endpoint.agent-view.v1`.
    pub agent_view: Option<EndpointAgentViewProjection>,
}

/// What one server message changed.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    pub(crate) snapshot: Option<Arc<ClientShellSnapshot>>,
    /// `Some(surface)` when the current surface changed (`Some(None)` when it
    /// was dropped by a reset).
    pub(crate) surface: Option<Option<Arc<PaneSurfaceFrame>>>,
    pub(crate) frames: Vec<PaneFrame>,
    pub(crate) removed_panes: Vec<String>,
    pub(crate) events: Vec<ShellEvent>,
    pub(crate) modes: Option<ShellModes>,
    pub(crate) endpoint_chunk: Option<EndpointChunk>,
    /// A reset happened: the caller may ask for a fresh full surface.
    pub(crate) needs_full_surface: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct EndpointChunk {
    pub(crate) request_id: String,
    pub(crate) final_chunk: bool,
    pub(crate) data: Vec<u8>,
}

pub(crate) struct ShellState {
    decoder: Option<Decoder>,
    snapshot: Option<Arc<ClientShellSnapshot>>,
    surface: Option<Arc<PaneSurfaceFrame>>,
    awaiting_full: bool,
    last_inputs: HashMap<String, PaneRenderInput>,
    modes: ShellModes,
}

impl ShellState {
    /// `reuse`/`delta`/`scroll`: the optional surface codecs the server
    /// advertised (and this client offered).
    pub(crate) fn new(reuse: bool, delta: bool, scroll: bool) -> Self {
        Self {
            decoder: (reuse || delta || scroll).then(|| Decoder::new(delta, scroll)),
            snapshot: None,
            surface: None,
            awaiting_full: false,
            last_inputs: HashMap::new(),
            modes: ShellModes::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Option<&Arc<ClientShellSnapshot>> {
        self.snapshot.as_ref()
    }

    pub(crate) fn surface(&self) -> Option<&Arc<PaneSurfaceFrame>> {
        self.surface.as_ref()
    }

    pub(crate) fn handle(&mut self, message: ServerMessage) -> Changes {
        let mut changes = Changes::default();
        let message = match self.decoder.as_mut() {
            Some(decoder) => match decoder.decode(message) {
                Ok(message) => message,
                Err(error) => {
                    self.reset(ResetReason::Decoder(error), &mut changes);
                    return changes;
                }
            },
            None => message,
        };
        match message {
            ServerMessage::EndpointControl { kind, data } => self.control(kind, data, &mut changes),
            ServerMessage::ClientShellSnapshot(snapshot) => {
                self.set_snapshot(*snapshot, &mut changes)
            }
            ServerMessage::PaneSurface(surface) => self.full_surface(surface, &mut changes),
            ServerMessage::PaneSurfacePatch(patch) => {
                let Some(current) = self.surface.as_mut() else {
                    if !self.awaiting_full {
                        self.reset(ResetReason::PatchWithoutBaseline, &mut changes);
                    }
                    return changes;
                };
                // Copy-on-write: readers holding the previous Arc keep it.
                let current = Arc::make_mut(current);
                match apply_patch(current, &patch) {
                    Ok(()) => {
                        changes.surface = Some(self.surface.clone());
                        self.rerender(&mut changes);
                    }
                    Err(error) => self.reset(ResetReason::PatchRejected(error), &mut changes),
                }
            }
            ServerMessage::ClientShellEndpointResponseChunk {
                request_id,
                final_chunk,
                data,
                ..
            } => {
                changes.endpoint_chunk = Some(EndpointChunk {
                    request_id,
                    final_chunk,
                    data,
                });
            }
            ServerMessage::ServerShutdown { reason } => {
                changes.events.push(ShellEvent::ServerShutdown { reason });
            }
            ServerMessage::Clipboard { data } => {
                changes.events.push(ShellEvent::Clipboard { data })
            }
            ServerMessage::Notify {
                kind,
                message,
                body,
            } => changes.events.push(ShellEvent::Notify {
                kind,
                message,
                body,
            }),
            ServerMessage::WindowTitle { title } => {
                changes.events.push(ShellEvent::WindowTitle { title })
            }
            ServerMessage::TerminalBell { count } => {
                changes.events.push(ShellEvent::TerminalBell { count })
            }
            ServerMessage::SemanticNotification(n) => {
                changes.events.push(ShellEvent::SemanticNotification(n))
            }
            ServerMessage::ClientShellError { message } => {
                changes.events.push(ShellEvent::ShellError { message })
            }
            ServerMessage::MouseCapture {
                enabled,
                sgr_pixels,
            } => {
                self.modes.mouse_capture = Some((enabled, sgr_pixels));
                changes.modes = Some(self.modes.clone());
            }
            ServerMessage::ClientShellKeyboardReportAll { enabled } => {
                self.modes.keyboard_report_all = Some(enabled);
                changes.modes = Some(self.modes.clone());
            }
            other => changes.events.push(ShellEvent::Other(Box::new(other))),
        }
        changes
    }

    fn control(&mut self, kind: String, data: String, changes: &mut Changes) {
        match kind.as_str() {
            ENDPOINT_SNAPSHOT_KIND => match serde_json::from_str::<ClientShellSnapshot>(&data) {
                Ok(snapshot) => self.set_snapshot(snapshot, changes),
                Err(e) => changes.events.push(ShellEvent::UnknownControl {
                    kind,
                    data: format!("undecodable snapshot: {e}"),
                }),
            },
            AGENT_COMPLETIONS_KIND => {
                if let Ok(c) = serde_json::from_str(&data) {
                    self.modes.agent_completions = Some(c);
                    changes.modes = Some(self.modes.clone());
                }
            }
            AGENT_VIEW_PROJECTION_KIND => {
                if let Ok(v) = serde_json::from_str(&data) {
                    self.modes.agent_view = Some(v);
                    changes.modes = Some(self.modes.clone());
                }
            }
            HEALTH_PONG_KIND => changes.events.push(ShellEvent::HealthPong { data }),
            PRESENTATION_EFFECTS_READY_KIND => changes
                .events
                .push(ShellEvent::PresentationReady { token: data }),
            _ => changes
                .events
                .push(ShellEvent::UnknownControl { kind, data }),
        }
    }

    fn set_snapshot(&mut self, snapshot: ClientShellSnapshot, changes: &mut Changes) {
        if let Some(previous) = &self.snapshot {
            if previous.boot_id != snapshot.boot_id {
                let reason = ResetReason::BootChanged {
                    previous: previous.boot_id.clone(),
                    current: snapshot.boot_id.clone(),
                };
                self.reset(reason, changes);
            }
        }
        let snapshot = Arc::new(snapshot);
        self.snapshot = Some(snapshot.clone());
        changes.snapshot = Some(snapshot);
    }

    fn full_surface(&mut self, surface: PaneSurfaceFrame, changes: &mut Changes) {
        // A surface from another boot than the snapshot's cannot be paired.
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.boot_id != surface.boot_id)
        {
            return;
        }
        // Monotonic within a boot (upstream `set_pane_surface`).
        if self.surface.as_ref().is_some_and(|current| {
            current.boot_id == surface.boot_id
                && (surface.projection_revision < current.projection_revision
                    || (surface.projection_revision == current.projection_revision
                        && surface.surface_revision < current.surface_revision))
        }) {
            return;
        }
        self.awaiting_full = false;
        self.surface = Some(Arc::new(surface));
        changes.surface = Some(self.surface.clone());
        self.rerender(changes);
    }

    fn reset(&mut self, reason: ResetReason, changes: &mut Changes) {
        self.awaiting_full = true;
        if self.surface.take().is_some() {
            changes.surface = Some(None);
        }
        // The next full surface re-renders every pane.
        self.last_inputs.clear();
        changes.needs_full_surface = true;
        changes.events.push(ShellEvent::Reset(reason));
    }

    /// Re-crops every pane; renders those whose input changed.
    fn rerender(&mut self, changes: &mut Changes) {
        let Some(surface) = self.surface.as_ref() else {
            return;
        };
        let mut seen = Vec::with_capacity(surface.panes.len());
        for pane in &surface.panes {
            seen.push(pane.pane_id.as_str());
            let Some(input) = render_input(surface, pane) else {
                continue;
            };
            if self.last_inputs.get(&pane.pane_id) == Some(&input) {
                continue;
            }
            changes.frames.push(render(surface, pane, &input));
            self.last_inputs.insert(pane.pane_id.clone(), input);
        }
        let removed: Vec<String> = self
            .last_inputs
            .keys()
            .filter(|id| !seen.contains(&id.as_str()))
            .cloned()
            .collect();
        for id in &removed {
            self.last_inputs.remove(id);
        }
        changes.removed_panes = removed;
    }
}
