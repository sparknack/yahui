//! The ClientShell terminal connection (Herdr endpoint protocol generation 1)
//! on the client socket (`herdr-client.sock`).
//!
//! One connection is one official Herdr client: it has its own viewed tab,
//! its own surface baseline and its own size. Herdr arbitrates focus,
//! foreground and PTY geometry between clients; this crate only reports what
//! the caller asks for and never decides on its own.
//!
//! Receive side: the reader decodes every server message (optional surface
//! codecs through `herdr_wire::surface::Decoder`), tracks the latest
//! `ClientShellSnapshot`, applies full surfaces and patches with baseline
//! validation, and renders per-pane ANSI frames into a single latest-state
//! slot per pane. One-shot effects go through a bounded FIFO; if the consumer
//! lets it fill up, the connection is closed with
//! [`CloseReason::EffectsOverflow`] rather than dropping an effect.

pub mod frames;
pub mod input;
mod state;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use herdr_wire::api::schema::{
    ClientShellSurfaceSetParams, Method, PaneTarget, Request, ResponseResult, TabTarget,
    WorkspaceTarget,
};
use herdr_wire::endpoint::{
    EndpointClientHello, EndpointServerWelcome, BLOB_CODEC_V1, ENDPOINT_HELLO_KIND,
    ENDPOINT_PROTOCOL_GENERATION, ENDPOINT_WELCOME_KIND, HEALTH_PING_KIND, INPUT_CODEC_V1,
    PRESENTATION_EFFECTS_SYNC_KIND, SNAPSHOT_CODEC_V1, SURFACE_CODEC_V1,
};
use herdr_wire::{
    ClientMessage, ClientPaneInputEvent, ClientShellSnapshot, ClientSurfaceSize, PaneSurfaceFrame,
    ServerMessage, MAX_GRAPHICS_FRAME_SIZE,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

pub use frames::{crop_pane, pane_frames, PaneFrame};
pub use state::{ResetReason, ShellEvent, ShellModes};

use crate::api::{parse_response_value, typed_result, ApiError};

/// Connection options. `Default` is an 80x24 viewport, surface active, all
/// optional surface codecs offered.
#[derive(Debug, Clone)]
pub struct ShellOptions {
    /// Whole-tab viewport in cells.
    pub cols: u16,
    pub rows: u16,
    /// Cell size in pixels, 0 when unknown.
    pub cell_width_px: u32,
    pub cell_height_px: u32,
    /// Start with surface interest on (`surface_active` in the hello). An
    /// inactive connection receives snapshots but no surfaces, cannot send
    /// input and is never foreground or a geometry controller.
    pub surface_active: bool,
    /// Ask for shell mouse capture even without pane demand.
    pub mouse_capture: bool,
    /// Offer the optional surface codecs (`surface_reuse`, `surface_delta`,
    /// `surface_scroll`); each is used only if the server advertises it.
    pub surface_reuse: bool,
    pub surface_delta: bool,
    pub surface_scroll: bool,
    /// Capacity of the ordered effects FIFO.
    pub effects_capacity: usize,
    /// After a baseline reset, ask Herdr for a fresh full surface by
    /// re-sending `client_shell.surface.set {active:true}` (the request
    /// Herdr's own client uses to (re)activate a surface; it drops the
    /// server-side baseline). Note Herdr also promotes the connection to
    /// foreground and may claim the tab's geometry on that request
    /// (upstream `surface_interest.rs`). When false, the caller decides
    /// with [`ShellConnection::request_full_surface`].
    pub resync_on_reset: bool,
    /// Handshake and first-snapshot timeout.
    pub handshake_timeout: Duration,
    /// Endpoint request timeout.
    pub request_timeout: Duration,
}

impl Default for ShellOptions {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            cell_width_px: 0,
            cell_height_px: 0,
            surface_active: true,
            mouse_capture: false,
            surface_reuse: true,
            surface_delta: true,
            surface_scroll: true,
            effects_capacity: 1024,
            resync_on_reset: true,
            handshake_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(30),
        }
    }
}

/// Why a connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseReason {
    /// Herdr sent `ServerShutdown`.
    ServerShutdown(Option<String>),
    /// The server closed the socket.
    Eof,
    /// Reading or writing failed.
    Io(String),
    /// A frame could not be decoded.
    Protocol(String),
    /// The effects FIFO was full.
    EffectsOverflow,
    /// [`ShellConnection::detach`] was called.
    Detached,
}

/// ClientShell error.
#[derive(Debug)]
pub enum ShellError {
    Io(std::io::Error),
    /// The server rejected the hello (`code` from `EndpointHandshakeError`).
    Handshake {
        code: String,
        message: String,
    },
    Protocol(String),
    Timeout,
    /// The connection is closed.
    Closed(CloseReason),
    /// An endpoint request failed with Herdr's error code (e.g.
    /// `stale_boot`, `endpoint_busy`, `surface_inactive`, `not_found`).
    Endpoint {
        code: String,
        message: String,
    },
    /// The size is outside Herdr's limits (0, >4096 per side, >1M cells).
    InvalidSize,
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "client shell i/o: {e}"),
            Self::Handshake { code, message } => {
                write!(f, "handshake rejected ({code}): {message}")
            }
            Self::Protocol(m) => write!(f, "client shell protocol: {m}"),
            Self::Timeout => f.write_str("client shell timed out"),
            Self::Closed(r) => write!(f, "client shell closed: {r:?}"),
            Self::Endpoint { code, message } => write!(f, "endpoint error {code}: {message}"),
            Self::InvalidSize => f.write_str("invalid client shell size"),
        }
    }
}

impl std::error::Error for ShellError {}

impl From<std::io::Error> for ShellError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

fn valid_size(cols: u16, rows: u16) -> bool {
    cols > 0
        && rows > 0
        && cols <= 4096
        && rows <= 4096
        && u32::from(cols) * u32::from(rows) <= 1_000_000
}

fn encode(message: &ClientMessage) -> Result<Vec<u8>, ShellError> {
    let mut bytes = Vec::new();
    herdr_wire::write_message(&mut bytes, message)
        .map_err(|e| ShellError::Protocol(e.to_string()))?;
    Ok(bytes)
}

/// Reads one length-prefixed frame (prefix included). `None` on EOF at a
/// frame boundary.
async fn read_frame(read: &mut OwnedReadHalf) -> std::io::Result<Option<Vec<u8>>> {
    let mut prefix = [0u8; 4];
    match read.read_exact(&mut prefix).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(prefix) as usize;
    if len > MAX_GRAPHICS_FRAME_SIZE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("frame size {len} exceeds maximum"),
        ));
    }
    let mut frame = Vec::with_capacity(4 + len);
    frame.extend_from_slice(&prefix);
    frame.resize(4 + len, 0);
    read.read_exact(&mut frame[4..]).await?;
    Ok(Some(frame))
}

fn decode_server(frame: &[u8]) -> Result<ServerMessage, String> {
    herdr_wire::read_message(&mut std::io::Cursor::new(frame), MAX_GRAPHICS_FRAME_SIZE)
        .map_err(|e| e.to_string())
}

struct Slot {
    frame: Arc<PaneFrame>,
    pending: bool,
}

#[derive(Default)]
struct FrameSlots {
    slots: HashMap<String, Slot>,
    /// Panes in the current surface, in surface order.
    visible: Vec<String>,
}

/// Counters of what this connection received, for diagnostics and tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellStats {
    pub messages: u64,
    pub snapshots: u64,
    /// `PaneSurface` messages and full surfaces from the optional codecs.
    pub full_surfaces: u64,
    pub patches: u64,
    pub resets: u64,
    /// Wire kinds of the first 32 messages after the welcome, in order.
    pub first_kinds: Vec<String>,
}

fn wire_kind(message: &ServerMessage) -> String {
    match message {
        ServerMessage::EndpointControl { kind, .. } => kind.clone(),
        ServerMessage::PaneSurface(_) => "PaneSurface".into(),
        ServerMessage::PaneSurfacePatch(_) => "PaneSurfacePatch".into(),
        ServerMessage::ClientShellEndpointResponseChunk { .. } => "EndpointResponseChunk".into(),
        other => format!("{other:?}")
            .split([' ', '(', '{'])
            .next()
            .unwrap_or("?")
            .to_owned(),
    }
}

struct Inner {
    stats: Mutex<ShellStats>,
    writer: tokio::sync::Mutex<Option<OwnedWriteHalf>>,
    welcome: EndpointServerWelcome,
    options: ShellOptions,
    snapshot_tx: watch::Sender<Option<Arc<ClientShellSnapshot>>>,
    surface_tx: watch::Sender<Option<Arc<PaneSurfaceFrame>>>,
    modes_tx: watch::Sender<ShellModes>,
    frames: Mutex<FrameSlots>,
    frames_tx: watch::Sender<u64>,
    events_rx: tokio::sync::Mutex<mpsc::Receiver<ShellEvent>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Vec<u8>>>>,
    chunks: Mutex<HashMap<String, Vec<u8>>>,
    request_lock: tokio::sync::Mutex<()>,
    next_request: AtomicU64,
    closed_tx: watch::Sender<Option<CloseReason>>,
    surface_active: AtomicBool,
    /// [`ShellOptions::resync_on_reset`], changeable while connected.
    resync_on_reset: AtomicBool,
    resync_in_flight: AtomicBool,
}

/// A live ClientShell connection. Dropping it closes the socket.
pub struct ShellConnection {
    inner: Arc<Inner>,
    reader: JoinHandle<()>,
}

impl Drop for ShellConnection {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl ShellConnection {
    /// Connects to the client socket, performs the `endpoint.hello.v1`
    /// handshake and waits for the first snapshot.
    pub async fn connect(
        socket: impl AsRef<Path>,
        options: ShellOptions,
    ) -> Result<Self, ShellError> {
        if !valid_size(options.cols, options.rows) {
            return Err(ShellError::InvalidSize);
        }
        let stream = UnixStream::connect(socket.as_ref()).await?;
        let (mut read, mut write) = stream.into_split();
        let hello = EndpointClientHello {
            generation: ENDPOINT_PROTOCOL_GENERATION,
            cell_width_px: options.cell_width_px,
            cell_height_px: options.cell_height_px,
            surface_size: ClientSurfaceSize {
                cols: options.cols,
                rows: options.rows,
            },
            pixel_mouse: false,
            direct_graphics: false,
            endpoint_keybindings: false,
            mouse_capture: options.mouse_capture,
            surface_active: options.surface_active,
            surface_reuse: options.surface_reuse,
            surface_delta: options.surface_delta,
            surface_scroll: options.surface_scroll,
            snapshot_codecs: vec![SNAPSHOT_CODEC_V1.into()],
            surface_codecs: vec![SURFACE_CODEC_V1.into()],
            input_codecs: vec![INPUT_CODEC_V1.into()],
            blob_codecs: vec![BLOB_CODEC_V1.into()],
        };
        let hello = ClientMessage::EndpointControl {
            kind: ENDPOINT_HELLO_KIND.into(),
            data: serde_json::to_string(&hello).map_err(|e| ShellError::Protocol(e.to_string()))?,
        };
        write.write_all(&encode(&hello)?).await?;
        write.flush().await?;

        let first = tokio::time::timeout(options.handshake_timeout, read_frame(&mut read))
            .await
            .map_err(|_| ShellError::Timeout)??
            .ok_or_else(|| ShellError::Protocol("server closed before welcome".into()))?;
        let welcome = match decode_server(&first).map_err(ShellError::Protocol)? {
            ServerMessage::EndpointControl { kind, data } if kind == ENDPOINT_WELCOME_KIND => {
                serde_json::from_str::<EndpointServerWelcome>(&data)
                    .map_err(|e| ShellError::Protocol(format!("invalid welcome: {e}")))?
            }
            ServerMessage::Welcome { error, .. } => {
                return Err(ShellError::Handshake {
                    code: "not_endpoint".into(),
                    message: error
                        .unwrap_or_else(|| "server does not speak the endpoint protocol".into()),
                })
            }
            other => {
                return Err(ShellError::Protocol(format!(
                    "expected endpoint welcome, got {other:?}"
                )))
            }
        };
        if let Some(error) = welcome.error.clone() {
            return Err(ShellError::Handshake {
                code: error.code,
                message: error.message,
            });
        }
        if welcome.generation != ENDPOINT_PROTOCOL_GENERATION
            || welcome.snapshot_codec != SNAPSHOT_CODEC_V1
            || welcome.surface_codec != SURFACE_CODEC_V1
            || welcome.input_codec != INPUT_CODEC_V1
            || welcome.blob_codec != BLOB_CODEC_V1
        {
            return Err(ShellError::Handshake {
                code: "no_common_core".into(),
                message: "server has no compatible endpoint core".into(),
            });
        }
        let has = |cap: &str| welcome.capabilities.iter().any(|c| c == cap);
        let reuse = options.surface_reuse && has(herdr_wire::surface::REUSE_CAPABILITY);
        let delta = options.surface_delta && has(herdr_wire::surface::DELTA_CAPABILITY);
        let scroll = options.surface_scroll && has(herdr_wire::surface::SCROLL_CAPABILITY);
        let shell_state = state::ShellState::new(reuse, delta, scroll);

        let (events_tx, events_rx) = mpsc::channel(options.effects_capacity.max(1));
        let inner = Arc::new(Inner {
            stats: Mutex::new(ShellStats::default()),
            writer: tokio::sync::Mutex::new(Some(write)),
            welcome,
            surface_active: AtomicBool::new(options.surface_active),
            resync_on_reset: AtomicBool::new(options.resync_on_reset),
            options: options.clone(),
            snapshot_tx: watch::channel(None).0,
            surface_tx: watch::channel(None).0,
            modes_tx: watch::channel(ShellModes::default()).0,
            frames: Mutex::new(FrameSlots::default()),
            frames_tx: watch::channel(0).0,
            events_rx: tokio::sync::Mutex::new(events_rx),
            pending: Mutex::new(HashMap::new()),
            chunks: Mutex::new(HashMap::new()),
            request_lock: tokio::sync::Mutex::new(()),
            next_request: AtomicU64::new(1),
            closed_tx: watch::channel(None).0,
            resync_in_flight: AtomicBool::new(false),
        });
        let reader = tokio::spawn(reader_loop(inner.clone(), read, shell_state, events_tx));
        let connection = Self { inner, reader };
        connection.wait_snapshot(options.handshake_timeout).await?;
        Ok(connection)
    }

    /// The server's welcome (methods and capabilities).
    pub fn welcome(&self) -> &EndpointServerWelcome {
        &self.inner.welcome
    }

    /// What this connection has received so far.
    pub fn stats(&self) -> ShellStats {
        self.inner.stats.lock().unwrap().clone()
    }

    /// Latest `ClientShellSnapshot` (boot_id, revision, focus, topology).
    pub fn snapshot(&self) -> Option<Arc<ClientShellSnapshot>> {
        self.inner.snapshot_tx.borrow().clone()
    }

    /// Watch the latest snapshot.
    pub fn watch_snapshot(&self) -> watch::Receiver<Option<Arc<ClientShellSnapshot>>> {
        self.inner.snapshot_tx.subscribe()
    }

    /// Current committed surface (None before the first full surface or after
    /// a reset).
    pub fn surface(&self) -> Option<Arc<PaneSurfaceFrame>> {
        self.inner.surface_tx.borrow().clone()
    }

    /// Watch the committed surface.
    pub fn watch_surface(&self) -> watch::Receiver<Option<Arc<PaneSurfaceFrame>>> {
        self.inner.surface_tx.subscribe()
    }

    /// Mouse capture, keyboard-report-all, agent completions and view.
    pub fn watch_modes(&self) -> watch::Receiver<ShellModes> {
        self.inner.modes_tx.subscribe()
    }

    /// Bumped whenever any pane slot gets a new frame or a pane disappears.
    pub fn watch_frames(&self) -> watch::Receiver<u64> {
        self.inner.frames_tx.subscribe()
    }

    /// Latest frame of a pane without consuming it.
    pub fn latest_frame(&self, pane_id: &str) -> Option<Arc<PaneFrame>> {
        let frames = self.inner.frames.lock().unwrap();
        frames.slots.get(pane_id).map(|s| s.frame.clone())
    }

    /// Takes a pane's frame if it changed since it was last taken.
    pub fn take_frame(&self, pane_id: &str) -> Option<Arc<PaneFrame>> {
        let mut frames = self.inner.frames.lock().unwrap();
        let slot = frames.slots.get_mut(pane_id)?;
        if !slot.pending {
            return None;
        }
        slot.pending = false;
        Some(slot.frame.clone())
    }

    /// Takes every pane frame that changed since it was last taken (one per
    /// pane: the latest).
    pub fn take_pending_frames(&self) -> Vec<Arc<PaneFrame>> {
        let mut frames = self.inner.frames.lock().unwrap();
        let FrameSlots { slots, visible } = &mut *frames;
        visible
            .iter()
            .filter_map(|id| {
                let slot = slots.get_mut(id)?;
                slot.pending.then(|| {
                    slot.pending = false;
                    slot.frame.clone()
                })
            })
            .collect()
    }

    /// Pane ids in the current surface.
    pub fn visible_panes(&self) -> Vec<String> {
        self.inner.frames.lock().unwrap().visible.clone()
    }

    /// Next ordered effect. Returns `None` once the connection is closed and
    /// the FIFO is drained.
    pub async fn next_event(&self) -> Option<ShellEvent> {
        self.inner.events_rx.lock().await.recv().await
    }

    /// Effect if one is queued.
    pub fn try_next_event(&self) -> Option<ShellEvent> {
        self.inner.events_rx.try_lock().ok()?.try_recv().ok()
    }

    /// Why the connection closed, if it has.
    pub fn close_reason(&self) -> Option<CloseReason> {
        self.inner.closed_tx.borrow().clone()
    }

    /// Waits until the connection closes.
    pub async fn closed(&self) -> CloseReason {
        let mut rx = self.inner.closed_tx.subscribe();
        loop {
            if let Some(reason) = rx.borrow_and_update().clone() {
                return reason;
            }
            if rx.changed().await.is_err() {
                return CloseReason::Eof;
            }
        }
    }

    async fn wait_snapshot(
        &self,
        timeout: Duration,
    ) -> Result<Arc<ClientShellSnapshot>, ShellError> {
        let mut snapshots = self.watch_snapshot();
        let mut closed = self.inner.closed_tx.subscribe();
        let work = async {
            loop {
                if let Some(s) = snapshots.borrow_and_update().clone() {
                    return Ok(s);
                }
                if let Some(reason) = closed.borrow_and_update().clone() {
                    return Err(ShellError::Closed(reason));
                }
                tokio::select! {
                    _ = snapshots.changed() => {}
                    _ = closed.changed() => {}
                }
            }
        };
        tokio::time::timeout(timeout, work)
            .await
            .map_err(|_| ShellError::Timeout)?
    }

    // ------------------------------------------------------------------
    // Writer side.
    // ------------------------------------------------------------------

    /// Sends one client message.
    pub async fn send(&self, message: &ClientMessage) -> Result<(), ShellError> {
        send_on(&self.inner, message).await
    }

    /// `ClientShellFocus`: whether this client's window has focus. Herdr makes
    /// a focused client foreground and geometry controller of its tab.
    pub async fn focus(&self, focused: bool) -> Result<(), ShellError> {
        self.send(&ClientMessage::ClientShellFocus { focused })
            .await
    }

    /// `ClientShellResize` with the whole-tab viewport. Herdr resizes PTYs
    /// only when this client controls the tab's geometry.
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<(), ShellError> {
        if !valid_size(cols, rows) {
            return Err(ShellError::InvalidSize);
        }
        self.send(&ClientMessage::ClientShellResize {
            cell_width_px: self.inner.options.cell_width_px,
            cell_height_px: self.inner.options.cell_height_px,
            surface_size: ClientSurfaceSize { cols, rows },
            pixel_mouse: false,
        })
        .await
    }

    /// `ClientShellPaneInput`: semantic input for one pane. Herdr drops input
    /// (except key releases) for a pane outside the tab this client views,
    /// and all input from an inactive connection.
    pub async fn send_input(
        &self,
        pane_id: &str,
        events: Vec<ClientPaneInputEvent>,
    ) -> Result<(), ShellError> {
        self.send(&ClientMessage::ClientShellPaneInput {
            pane_id: pane_id.into(),
            events,
        })
        .await
    }

    /// `endpoint.health.ping.v1`; the reply arrives as
    /// [`ShellEvent::HealthPong`]. Herdr never pings the client.
    pub async fn ping(&self, data: &str) -> Result<(), ShellError> {
        self.send(&ClientMessage::EndpointControl {
            kind: HEALTH_PING_KIND.into(),
            data: data.into(),
        })
        .await
    }

    /// `endpoint.presentation.sync.v1`: asks Herdr to replay presentation
    /// effects; answered by [`ShellEvent::PresentationReady`].
    pub async fn presentation_sync(&self, token: &str) -> Result<(), ShellError> {
        self.send(&ClientMessage::EndpointControl {
            kind: PRESENTATION_EFFECTS_SYNC_KIND.into(),
            data: token.into(),
        })
        .await
    }

    /// `Detach` and close the write side.
    pub async fn detach(&self) -> Result<(), ShellError> {
        let result = self.send(&ClientMessage::Detach).await;
        if let Some(mut w) = self.inner.writer.lock().await.take() {
            let _ = w.shutdown().await;
        }
        let _ = self.inner.closed_tx.send_if_modified(|r| {
            if r.is_none() {
                *r = Some(CloseReason::Detached);
                true
            } else {
                false
            }
        });
        result
    }

    /// An endpoint request (`ClientShellEndpointRequest`) through this
    /// connection: Herdr runs the JSON API method as this client (navigation
    /// methods change only this client's view). Returns the raw result.
    /// Requests are serialized: Herdr allows one in flight per connection.
    pub async fn request_raw(&self, method: Method) -> Result<Value, ShellError> {
        request_on(&self.inner, method).await
    }

    /// [`Self::request_raw`] typed.
    pub async fn request(&self, method: Method) -> Result<ResponseResult, ShellError> {
        let value = self.request_raw(method).await?;
        typed_result(value).map_err(|e| ShellError::Protocol(e.to_string()))
    }

    /// `tab.focus` as this client: selects the tab this connection views.
    pub async fn view_tab(&self, tab_id: &str) -> Result<(), ShellError> {
        self.request_raw(Method::TabFocus(TabTarget {
            tab_id: tab_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `pane.focus` as this client: views the pane's tab and focuses the pane
    /// in it (the tab's focused pane is shared server state).
    pub async fn focus_pane(&self, pane_id: &str) -> Result<(), ShellError> {
        self.request_raw(Method::PaneFocus(PaneTarget {
            pane_id: pane_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `workspace.focus` as this client: views the workspace's active tab.
    pub async fn view_workspace(&self, workspace_id: &str) -> Result<(), ShellError> {
        self.request_raw(Method::WorkspaceFocus(WorkspaceTarget {
            workspace_id: workspace_id.into(),
        }))
        .await
        .map(|_| ())
    }

    /// `client_shell.surface.set`: surface interest on/off. Returns the
    /// projection revision floor Herdr acknowledged.
    pub async fn set_surface_active(&self, active: bool) -> Result<u64, ShellError> {
        set_surface_active_on(&self.inner, active).await
    }

    /// Asks Herdr for a fresh full surface (re-sends surface interest on).
    pub async fn request_full_surface(&self) -> Result<u64, ShellError> {
        set_surface_active_on(&self.inner, true).await
    }

    /// Turns [`ShellOptions::resync_on_reset`] on or off from now on. Off,
    /// a baseline reset only drops the baseline (frames resume with the
    /// next full surface Herdr sends): the request would make this
    /// connection foreground and possibly claim its tab's geometry.
    pub fn set_resync_on_reset(&self, on: bool) {
        self.inner.resync_on_reset.store(on, Ordering::Release);
    }

    /// Waits until `pred` holds for a pane's latest frame.
    pub async fn wait_frame(
        &self,
        pane_id: &str,
        timeout: Duration,
        mut pred: impl FnMut(&PaneFrame) -> bool,
    ) -> Result<Arc<PaneFrame>, ShellError> {
        let mut rx = self.watch_frames();
        let mut closed = self.inner.closed_tx.subscribe();
        let work = async {
            loop {
                rx.borrow_and_update();
                if let Some(frame) = self.latest_frame(pane_id) {
                    if pred(&frame) {
                        return Ok(frame);
                    }
                }
                if let Some(reason) = closed.borrow_and_update().clone() {
                    return Err(ShellError::Closed(reason));
                }
                tokio::select! {
                    _ = rx.changed() => {}
                    _ = closed.changed() => {}
                }
            }
        };
        tokio::time::timeout(timeout, work)
            .await
            .map_err(|_| ShellError::Timeout)?
    }

    /// Waits until `pred` holds for the latest snapshot.
    pub async fn wait_snapshot_where(
        &self,
        timeout: Duration,
        mut pred: impl FnMut(&ClientShellSnapshot) -> bool,
    ) -> Result<Arc<ClientShellSnapshot>, ShellError> {
        let mut rx = self.watch_snapshot();
        let work = async {
            loop {
                if let Some(s) = rx.borrow_and_update().clone() {
                    if pred(&s) {
                        return Ok(s);
                    }
                }
                if rx.changed().await.is_err() {
                    return Err(ShellError::Closed(
                        self.close_reason().unwrap_or(CloseReason::Eof),
                    ));
                }
            }
        };
        tokio::time::timeout(timeout, work)
            .await
            .map_err(|_| ShellError::Timeout)?
    }
}

async fn send_on(inner: &Inner, message: &ClientMessage) -> Result<(), ShellError> {
    let bytes = encode(message)?;
    let mut writer = inner.writer.lock().await;
    let Some(w) = writer.as_mut() else {
        return Err(ShellError::Closed(
            inner
                .closed_tx
                .borrow()
                .clone()
                .unwrap_or(CloseReason::Detached),
        ));
    };
    if let Err(e) = async {
        w.write_all(&bytes).await?;
        w.flush().await
    }
    .await
    {
        return Err(ShellError::Io(e));
    }
    Ok(())
}

async fn set_surface_active_on(inner: &Arc<Inner>, active: bool) -> Result<u64, ShellError> {
    inner.surface_active.store(active, Ordering::Release);
    let value = request_on(
        inner,
        Method::ClientShellSurfaceSet(ClientShellSurfaceSetParams { active }),
    )
    .await?;
    match typed_result(value).map_err(|e| ShellError::Protocol(e.to_string()))? {
        ResponseResult::ClientShellSurfaceSet {
            projection_revision,
            ..
        } => Ok(projection_revision),
        other => Err(ShellError::Protocol(format!(
            "unexpected surface.set result {other:?}"
        ))),
    }
}

async fn request_on(inner: &Arc<Inner>, method: Method) -> Result<Value, ShellError> {
    let _guard = inner.request_lock.lock().await;
    if let Some(reason) = inner.closed_tx.borrow().clone() {
        return Err(ShellError::Closed(reason));
    }
    let boot_id = inner
        .snapshot_tx
        .borrow()
        .as_ref()
        .map(|s| s.boot_id.clone())
        .ok_or_else(|| ShellError::Protocol("no snapshot yet".into()))?;
    let id = format!("hc-{}", inner.next_request.fetch_add(1, Ordering::Relaxed));
    let request = serde_json::to_string(&Request {
        id: id.clone(),
        method,
    })
    .map_err(|e| ShellError::Protocol(e.to_string()))?;
    let (tx, rx) = oneshot::channel();
    inner.pending.lock().unwrap().insert(id.clone(), tx);
    if let Err(e) = send_on(
        inner,
        &ClientMessage::ClientShellEndpointRequest { boot_id, request },
    )
    .await
    {
        inner.pending.lock().unwrap().remove(&id);
        return Err(e);
    }
    let response = match tokio::time::timeout(inner.options.request_timeout, rx).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return Err(ShellError::Closed(
                inner.closed_tx.borrow().clone().unwrap_or(CloseReason::Eof),
            ))
        }
        Err(_) => {
            inner.pending.lock().unwrap().remove(&id);
            return Err(ShellError::Timeout);
        }
    };
    let text = String::from_utf8(response).map_err(|e| ShellError::Protocol(e.to_string()))?;
    parse_response_value(&text).map_err(|e| match e {
        ApiError::Herdr { code, message } => ShellError::Endpoint { code, message },
        other => ShellError::Protocol(other.to_string()),
    })
}

fn close(inner: &Inner, reason: CloseReason) {
    inner.closed_tx.send_if_modified(|r| {
        if r.is_none() {
            *r = Some(reason);
            true
        } else {
            false
        }
    });
    // Fail every waiting request.
    inner.pending.lock().unwrap().clear();
}

async fn reader_loop(
    inner: Arc<Inner>,
    mut read: OwnedReadHalf,
    mut state: state::ShellState,
    events_tx: mpsc::Sender<ShellEvent>,
) {
    let mut shutdown: Option<Option<String>> = None;
    let reason = loop {
        let frame = match read_frame(&mut read).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break CloseReason::Eof,
            Err(e) => break CloseReason::Io(e.to_string()),
        };
        let message = match decode_server(&frame) {
            Ok(m) => m,
            Err(e) => break CloseReason::Protocol(e),
        };
        if let ServerMessage::ServerShutdown { reason } = &message {
            // Herdr closes the socket right after; keep reading until it does.
            shutdown = Some(reason.clone());
        }
        let kind = wire_kind(&message);
        let changes = state.handle(message);
        {
            let mut stats = inner.stats.lock().unwrap();
            stats.messages += 1;
            if stats.first_kinds.len() < 32 {
                stats.first_kinds.push(kind.clone());
            }
            if changes.snapshot.is_some() {
                stats.snapshots += 1;
            }
            match kind.as_str() {
                "PaneSurfacePatch" | herdr_wire::surface::SCROLL_KIND => stats.patches += 1,
                "PaneSurface"
                | herdr_wire::surface::DELTA_KIND
                | herdr_wire::surface::REUSE_KIND => stats.full_surfaces += 1,
                _ => {}
            }
            if changes.needs_full_surface {
                stats.resets += 1;
            }
        }
        if let Some(snapshot) = changes.snapshot {
            inner.snapshot_tx.send_replace(Some(snapshot));
        }
        if let Some(modes) = changes.modes {
            inner.modes_tx.send_replace(modes);
        }
        if let Some(chunk) = changes.endpoint_chunk {
            let done = {
                let mut chunks = inner.chunks.lock().unwrap();
                let buf = chunks.entry(chunk.request_id.clone()).or_default();
                buf.extend_from_slice(&chunk.data);
                if chunk.final_chunk {
                    chunks.remove(&chunk.request_id)
                } else {
                    None
                }
            };
            if let Some(bytes) = done {
                if let Some(tx) = inner.pending.lock().unwrap().remove(&chunk.request_id) {
                    let _ = tx.send(bytes);
                }
            }
        }
        let frames_changed = !changes.frames.is_empty()
            || !changes.removed_panes.is_empty()
            || changes.surface.is_some();
        if frames_changed {
            let mut slots = inner.frames.lock().unwrap();
            for frame in changes.frames {
                slots.slots.insert(
                    frame.pane_id.clone(),
                    Slot {
                        frame: Arc::new(frame),
                        pending: true,
                    },
                );
            }
            for id in &changes.removed_panes {
                slots.slots.remove(id);
            }
            slots.visible = state
                .surface()
                .map(|s| s.panes.iter().map(|p| p.pane_id.clone()).collect())
                .unwrap_or_default();
        }
        if let Some(surface) = changes.surface {
            inner.surface_tx.send_replace(surface);
        }
        if frames_changed {
            inner.frames_tx.send_modify(|n| *n = n.wrapping_add(1));
        }
        let mut overflow = false;
        for event in changes.events {
            if events_tx.try_send(event).is_err() {
                overflow = true;
                break;
            }
        }
        if overflow {
            break CloseReason::EffectsOverflow;
        }
        if changes.needs_full_surface
            && inner.resync_on_reset.load(Ordering::Acquire)
            && inner.surface_active.load(Ordering::Acquire)
            && !inner.resync_in_flight.swap(true, Ordering::AcqRel)
        {
            let inner = inner.clone();
            tokio::spawn(async move {
                let _ = set_surface_active_on(&inner, true).await;
                inner.resync_in_flight.store(false, Ordering::Release);
            });
        }
    };
    let reason = match (reason, shutdown) {
        (CloseReason::Eof | CloseReason::Io(_), Some(why)) => CloseReason::ServerShutdown(why),
        (reason, _) => reason,
    };
    close(&inner, reason);
    // Wake frame waiters so they notice the close.
    inner.frames_tx.send_modify(|n| *n = n.wrapping_add(1));
}
