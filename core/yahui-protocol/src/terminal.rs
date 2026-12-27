//! Terminal protocol (`terminal.view.*`, architecture §11.2–11.4).
//!
//! A **view** is one tab (or one terminal) of one runtime. Opening it gives a
//! `view_id`; every `terminal.view.event` notification of that view carries
//! the view, a strictly increasing `sequence` and the `source_epoch` of
//! the native connection behind it. Each output event names the
//! `terminal_id` it belongs to.
//!
//! Two view modes, chosen by the backend and reported by `terminal.view.open`:
//!
//! - **rendered** (Herdr): every output is a `full` frame, a complete,
//!   independently decodable repaint of one terminal that a newer `full`
//!   frame of the same terminal may replace. Input is `semantic`; the
//!   backend encodes it for the real terminal modes.
//! - **stream** (herdr-core): one `full` frame per terminal (the start of
//!   the backend's paint, history above the screen first; the client's
//!   emulator starts afresh for it), then `append` events whose bytes follow
//!   the previous event of that terminal in order
//!   (they must never be dropped or reordered; a hop that cannot keep up
//!   discards its backlog and continues with a new `full`). The client's
//!   emulator encodes input and sends `bytes`; its automatic replies
//!   (DA/DSR, ...) go as `automatic`.
//!
//! The open gives the view's size and its theme; `focus`, `resize` and
//! `theme` inputs apply to the whole view in both modes. A
//! `focus` that names a `terminal_id` also says which member terminal has
//! the client's focus (Herdr: `pane.focus`, so its focused pane, and with
//! it the one cursor of a rendered tab, follows the client).
//!
//! A view whose open result says `terminal_sizes: true` sizes each terminal
//! by the size the client gives for it (`terminals` of the open and of
//! `resize`: the terminal's content area as the client draws it), not by a
//! share of the whole view's size; the view's `cols`/`rows` then only size
//! the terminals the client gave no size for (protocol/terminal-sizes.md).
//! Inner event and input shapes follow the earlier implemented wire
//! (protocol/pane-shell.md) with the target changed from `pane_id` to
//! `terminal_id`.
//!
//! `terminal.view.read_selection` (optional, a view whose open result says
//! `read_selection: true`) returns the text between two cells of a member
//! terminal as the terminal itself holds it, so a copy joins the lines the
//! terminal wrapped to fit its width: a rendered frame is only the cells on
//! screen and cannot tell a wrapped line from two lines.

use crate::ids::{MachineId, Seq, TabId, TerminalId, ViewId};
use crate::macros::open_enum;
use base64::Engine as _;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Maximum semantic events in one batch.
pub const MAX_SEMANTIC_EVENTS: usize = 64;
/// Maximum bytes of one `bytes` / `automatic` input.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// Maximum views (open terminal views) per client connection. A client
/// that keeps hidden views connected (`visibility`) holds one per recently
/// shown tab; 8 before hidden views (an older hub or source refuses the
/// ninth with `resource_limit`, `details.max_views`).
pub const MAX_VIEWS_PER_CONNECTION: usize = 32;
/// View geometry bounds for `terminal.view.open` and `resize` (inclusive).
pub const MIN_COLS: u16 = 2;
pub const MAX_COLS: u16 = 500;
pub const MIN_ROWS: u16 = 2;
pub const MAX_ROWS: u16 = 300;

/// Maximum entries of `terminals` in an open or a `resize`.
pub const MAX_TERMINAL_SIZES: usize = 64;

/// Whether `cols` x `rows` is inside the view geometry bounds.
pub fn geometry_valid(cols: u16, rows: u16) -> bool {
    (MIN_COLS..=MAX_COLS).contains(&cols) && (MIN_ROWS..=MAX_ROWS).contains(&rows)
}

/// One terminal's own size (its content area in cells, as the client draws
/// it) for a view that takes a size per terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSize {
    pub terminal_id: TerminalId,
    pub cols: u16,
    pub rows: u16,
}

/// Checks the whole view's size and each terminal's: inside the bounds, at
/// most [`MAX_TERMINAL_SIZES`] terminals, each named once.
pub fn sizes_valid(cols: u16, rows: u16, terminals: &[TerminalSize]) -> Result<(), InputError> {
    if !geometry_valid(cols, rows) || terminals.iter().any(|t| !geometry_valid(t.cols, t.rows)) {
        return Err(InputError::Geometry);
    }
    if terminals.len() > MAX_TERMINAL_SIZES {
        return Err(InputError::TerminalSizes("too many terminals"));
    }
    for (i, t) in terminals.iter().enumerate() {
        if terminals[..i].iter().any(|o| o.terminal_id == t.terminal_id) {
            return Err(InputError::TerminalSizes("a terminal is named twice"));
        }
    }
    Ok(())
}

open_enum! {
    /// How a view's output and input work (decided by the backend).
    pub enum ViewMode {
        /// Replaceable full frames; semantic input encoded by the backend.
        Rendered => "rendered",
        /// One full frame, then ordered appended bytes; input bytes encoded
        /// by the client's emulator.
        Stream => "stream",
    }
}

/// `terminal.view.open` params: exactly one of `tab_id` / `terminal_id`.
///
/// With `tab_id`, `cols`/`rows` are the whole tab area and each terminal's
/// size follows the layout; with `terminal_id`, they are that terminal's
/// size (a terminal inside a tab is shown through its tab's view, filtered
/// to that terminal; the backend documents the exact geometry rule).
/// `terminals`: each terminal's own size as the client draws it; a view that
/// takes sizes per terminal (`terminal_sizes` in the result) attaches those
/// terminals at those sizes, other views ignore it.
/// `theme`: the client's theme, state of the view like its size: the view
/// has it from its first native connection on (a later change goes as the
/// `theme` input).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewOpenParams {
    /// Routing key for the hub.
    pub machine_id: MachineId,
    /// Precondition: the runtime that holds the target must still have this epoch.
    pub runtime_epoch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<TabId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    pub cols: u16,
    pub rows: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terminals: Vec<TerminalSize>,
    pub theme: Theme,
}

/// What a view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalViewTarget<'a> {
    Tab(&'a TabId),
    Terminal(&'a TerminalId),
}

impl TerminalViewOpenParams {
    /// The view's size and every terminal's ([`sizes_valid`]).
    pub fn geometry_valid(&self) -> bool {
        sizes_valid(self.cols, self.rows, &self.terminals).is_ok()
    }

    /// The target, when exactly one of `tab_id` / `terminal_id` is given.
    pub fn target(&self) -> Option<TerminalViewTarget<'_>> {
        match (&self.tab_id, &self.terminal_id) {
            (Some(t), None) => Some(TerminalViewTarget::Tab(t)),
            (None, Some(t)) => Some(TerminalViewTarget::Terminal(t)),
            _ => None,
        }
    }
}

/// One terminal of a view and the size of its content area, when known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTerminal {
    pub terminal_id: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

/// `terminal.view.open` result. `input_seq` starts at `"0"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewOpenResult {
    /// Globally unique and unguessable; a hub routes follow-ups by it.
    pub view_id: ViewId,
    pub input_seq: Seq,
    pub source_epoch: String,
    pub mode: ViewMode,
    /// The viewed tab (also for a terminal opened inside a tab).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<TabId>,
    /// The terminals currently in the view.
    #[serde(default)]
    pub terminals: Vec<ViewTerminal>,
    /// The view accepts `visibility` input: hidden, it stays connected and
    /// keeps receiving output without acting on the native terminal (see
    /// [`TerminalViewInput::Visibility`]). Absent (false) from sources and
    /// backends that do not know it; a client then closes a view it hides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub visibility: bool,
    /// The view answers `terminal.view.read_selection` (the text between two
    /// cells as the terminal holds it, soft wraps joined). Absent (false)
    /// from sources and backends that cannot; a client then copies the text
    /// it draws itself. Rendered views only: a stream view's own emulator
    /// already holds the lines and their wraps.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_selection: bool,
    /// The view sizes each terminal by the client's size for it
    /// (`terminals` of the open and of `resize`); the view's `cols`/`rows`
    /// size only the terminals the client gave no size for. Absent (false):
    /// one size for the whole view, `terminals` is ignored and the client
    /// does not send it in `resize`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub terminal_sizes: bool,
}

/// One cell for `terminal.view.read_selection`: `row` counts the rows of the
/// terminal's screen buffer from the oldest one it keeps (scrollback
/// included), so a frame's row `y` is `top_row + y` of that frame
/// ([`OutputFrame::top_row`]); `col` counts from the left edge of the
/// terminal's content area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellPoint {
    pub row: u64,
    pub col: u16,
}

/// `terminal.view.read_selection` params: the text from `anchor` to
/// `cursor` (both cells included, in either order) of one member terminal,
/// read from the terminal itself: lines the terminal wrapped to fit its
/// width come back as one line, line ends the program wrote stay newlines,
/// and trailing blanks of a line are dropped.
///
/// `content_revision`, when given, is the one of the frame the selection
/// was made on ([`OutputFrame::content_revision`]): the read is refused with
/// `content_stale` if the terminal's content changed since. Without it the
/// rows are read as they are now (rows keep their numbers while output
/// arrives; only lines dropped from the oldest end of the scrollback move
/// them).
///
/// Answered `{text}`. Refusals (business errors): `capability_unavailable`
/// (the view has no `read_selection`, or the native terminal stopped
/// offering it), `content_stale` (the content changed, or the cells are no
/// longer there), `target_stale` (the view is closed, its `source_epoch`
/// changed, or the terminal left the view), `native_not_ready` (the view is
/// reconnecting or has not drawn this terminal yet in this epoch). The
/// read is not an input: it has no `seq` and changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewReadSelectionParams {
    pub view_id: ViewId,
    pub terminal_id: TerminalId,
    /// The epoch of the frames the cells were taken from.
    pub source_epoch: String,
    pub anchor: CellPoint,
    pub cursor: CellPoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_revision: Option<u64>,
}

/// `terminal.view.read_selection` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewReadSelectionResult {
    pub text: String,
}

/// `terminal.view.send` params. `seq` increases by exactly one per send.
///
/// `terminal_id` is required for `semantic`, `bytes` and `automatic`,
/// optional for `focus` (the member terminal that has the client's focus)
/// and ignored by `resize` (whose `terminals` name their own) and `theme`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalViewSendParams {
    pub view_id: ViewId,
    pub seq: Seq,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    pub source_epoch: String,
    pub input: TerminalViewInput,
}

open_enum! {
    pub enum SendState {
        Forwarded => "forwarded",
    }
}

/// `terminal.view.send` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewSendResult {
    pub input_seq: Seq,
    pub state: SendState,
}

/// `terminal.view.close` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewCloseParams {
    pub view_id: ViewId,
}

/// `terminal.view.close` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalViewCloseResult {
    pub closed: bool,
}

// ---------------------------------------------------------------------------
// Inputs

/// Client theme (`terminal.view.open`, and the `theme` input for a change):
/// `appearance` `light` or `dark`, colours `#rrggbb`, `palette` the ANSI
/// colours from index 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    pub appearance: String,
    pub foreground: String,
    pub background: String,
    #[serde(default)]
    pub palette: Vec<String>,
}

/// One `terminal.view.send` input. Unknown input types decode as `Unknown` and
/// must be rejected by the receiver (see [`TerminalViewInput::validate`]).
#[derive(Debug, Clone, PartialEq)]
pub enum TerminalViewInput {
    /// Official ClientShell focus intent (the client window has focus).
    Focus {
        focused: bool,
    },
    /// Client surface size of the whole view (not a layout operation), and
    /// for a view with `terminal_sizes`, each shown terminal's own size
    /// (`terminals`; empty otherwise).
    Resize {
        cols: u16,
        rows: u16,
        terminals: Vec<TerminalSize>,
    },
    Theme(Theme),
    /// The client shows (`visible: true`) or hides the view (optional;
    /// only for a view whose open result has `visibility: true`). A hidden
    /// view stays connected and keeps receiving output and membership, but
    /// acts on nothing: it does not take or give up the native terminal's
    /// size, focus or foreground, and refuses terminal input. Shown again,
    /// it becomes the active client of its target as opening does. Views
    /// start visible.
    Visibility {
        visible: bool,
    },
    /// Rendered mode: a batch of 1–64 semantic events for one terminal.
    Semantic {
        events: Vec<InputEvent>,
    },
    /// Stream mode: bytes the client's emulator encoded from human input.
    Bytes {
        data: Base64Bytes,
    },
    /// Stream mode: the emulator's automatic replies (DA, DSR, ...),
    /// distinguished from human input.
    Automatic {
        data: Base64Bytes,
    },
    Unknown(Value),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum TerminalViewInputWire {
    Focus { focused: bool },
    Resize {
        cols: u16,
        rows: u16,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        terminals: Vec<TerminalSize>,
    },
    Theme(Theme),
    Visibility { visible: bool },
    Semantic { events: Vec<InputEvent> },
    Bytes { data: Base64Bytes },
    Automatic { data: Base64Bytes },
}

impl Serialize for TerminalViewInput {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let w = match self {
            TerminalViewInput::Focus { focused } => {
                TerminalViewInputWire::Focus { focused: *focused }
            }
            TerminalViewInput::Resize {
                cols,
                rows,
                terminals,
            } => TerminalViewInputWire::Resize {
                cols: *cols,
                rows: *rows,
                terminals: terminals.clone(),
            },
            TerminalViewInput::Theme(t) => TerminalViewInputWire::Theme(t.clone()),
            TerminalViewInput::Visibility { visible } => TerminalViewInputWire::Visibility {
                visible: *visible,
            },
            TerminalViewInput::Semantic { events } => TerminalViewInputWire::Semantic {
                events: events.clone(),
            },
            TerminalViewInput::Bytes { data } => {
                TerminalViewInputWire::Bytes { data: data.clone() }
            }
            TerminalViewInput::Automatic { data } => {
                TerminalViewInputWire::Automatic { data: data.clone() }
            }
            TerminalViewInput::Unknown(v) => return v.serialize(s),
        };
        w.serialize(s)
    }
}

impl<'de> Deserialize<'de> for TerminalViewInput {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let t = v
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| D::Error::custom("input needs a string type"))?;
        if !matches!(
            t,
            "focus" | "resize" | "theme" | "visibility" | "semantic" | "bytes" | "automatic"
        ) {
            return Ok(TerminalViewInput::Unknown(v));
        }
        Ok(
            match TerminalViewInputWire::deserialize(v).map_err(D::Error::custom)? {
                TerminalViewInputWire::Focus { focused } => TerminalViewInput::Focus { focused },
                TerminalViewInputWire::Resize {
                    cols,
                    rows,
                    terminals,
                } => TerminalViewInput::Resize {
                    cols,
                    rows,
                    terminals,
                },
                TerminalViewInputWire::Theme(t) => TerminalViewInput::Theme(t),
                TerminalViewInputWire::Visibility { visible } => {
                    TerminalViewInput::Visibility { visible }
                }
                TerminalViewInputWire::Semantic { events } => {
                    TerminalViewInput::Semantic { events }
                }
                TerminalViewInputWire::Bytes { data } => TerminalViewInput::Bytes { data },
                TerminalViewInputWire::Automatic { data } => TerminalViewInput::Automatic { data },
            },
        )
    }
}

/// Why an input must not be dispatched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    #[error("unsupported input type")]
    UnsupportedInput,
    #[error("semantic batch must have 1..=64 events, got {0}")]
    BatchSize(usize),
    #[error("event {index}: {reason}")]
    Event { index: usize, reason: &'static str },
    #[error("input bytes must be 1..=65536, got {0}")]
    ByteCount(usize),
    #[error("resize outside 2..=500 x 2..=300")]
    Geometry,
    #[error("terminal sizes: {0}")]
    TerminalSizes(&'static str),
    #[error("{input} input is not accepted by a {mode} view")]
    WrongMode {
        input: &'static str,
        mode: &'static str,
    },
}

impl TerminalViewInput {
    /// The wire `type`.
    pub fn type_name(&self) -> &'static str {
        match self {
            TerminalViewInput::Focus { .. } => "focus",
            TerminalViewInput::Resize { .. } => "resize",
            TerminalViewInput::Theme(_) => "theme",
            TerminalViewInput::Visibility { .. } => "visibility",
            TerminalViewInput::Semantic { .. } => "semantic",
            TerminalViewInput::Bytes { .. } => "bytes",
            TerminalViewInput::Automatic { .. } => "automatic",
            TerminalViewInput::Unknown(_) => "unknown",
        }
    }

    /// Whether the input goes to one terminal (needs `terminal_id`).
    pub fn targets_terminal(&self) -> bool {
        matches!(
            self,
            TerminalViewInput::Semantic { .. }
                | TerminalViewInput::Bytes { .. }
                | TerminalViewInput::Automatic { .. }
        )
    }

    /// Whether a view of `mode` accepts this input type. Unknown modes accept
    /// only the view-wide inputs.
    pub fn allowed_in(&self, mode: &ViewMode) -> bool {
        match self {
            TerminalViewInput::Focus { .. }
            | TerminalViewInput::Resize { .. }
            | TerminalViewInput::Theme(_)
            | TerminalViewInput::Visibility { .. } => true,
            TerminalViewInput::Semantic { .. } => *mode == ViewMode::Rendered,
            TerminalViewInput::Bytes { .. } | TerminalViewInput::Automatic { .. } => {
                *mode == ViewMode::Stream
            }
            TerminalViewInput::Unknown(_) => false,
        }
    }

    /// Validates every event before anything may be dispatched; a malformed
    /// tail rejects the whole batch.
    pub fn validate(&self) -> Result<(), InputError> {
        match self {
            TerminalViewInput::Unknown(_) => Err(InputError::UnsupportedInput),
            TerminalViewInput::Semantic { events } => {
                if events.is_empty() || events.len() > MAX_SEMANTIC_EVENTS {
                    return Err(InputError::BatchSize(events.len()));
                }
                for (index, e) in events.iter().enumerate() {
                    e.validate()
                        .map_err(|reason| InputError::Event { index, reason })?;
                }
                Ok(())
            }
            TerminalViewInput::Bytes { data } | TerminalViewInput::Automatic { data } => {
                if data.0.is_empty() || data.0.len() > MAX_INPUT_BYTES {
                    return Err(InputError::ByteCount(data.0.len()));
                }
                Ok(())
            }
            TerminalViewInput::Resize {
                cols,
                rows,
                terminals,
            } => sizes_valid(*cols, *rows, terminals),
            TerminalViewInput::Focus { .. }
            | TerminalViewInput::Theme(_)
            | TerminalViewInput::Visibility { .. } => Ok(()),
        }
    }

    /// [`Self::validate`] plus the mode rule.
    pub fn validate_for(&self, mode: &ViewMode) -> Result<(), InputError> {
        self.validate()?;
        if !self.allowed_in(mode) {
            return Err(InputError::WrongMode {
                input: self.type_name(),
                mode: match mode {
                    ViewMode::Rendered => "rendered",
                    ViewMode::Stream => "stream",
                    ViewMode::Unknown(_) => "unknown",
                },
            });
        }
        Ok(())
    }
}

/// Modifier bits; the top two bits must be zero.
pub const MODIFIER_MASK: u8 = 0x3f;

open_enum! {
    /// Key phase. A repeat is `press` with `repeat: true`.
    pub enum KeyPhase {
        Press => "press",
        Release => "release",
    }
}

/// A key event (`kind: "key"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEvent {
    /// Named key (`Enter`, `Esc`, `F5`, ...) or a single character.
    pub key: String,
    #[serde(default)]
    pub modifiers: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<KeyPhase>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeat: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_count: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shifted_codepoint: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_text: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tracks_release: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_key_id: Option<u32>,
}

open_enum! {
    pub enum MouseAction {
        Down => "down",
        Up => "up",
        Drag => "drag",
        Move => "move",
        WheelUp => "wheel_up",
        WheelDown => "wheel_down",
        WheelLeft => "wheel_left",
        WheelRight => "wheel_right",
    }
}

/// A cell mouse event (`kind: "mouse"`), relative to the terminal's inner rect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MouseEvent {
    pub action: MouseAction,
    /// 0..=2 for down/up/drag: 0 left, 1 middle, 2 right (xterm's order).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<u8>,
    pub column: u16,
    pub row: u16,
    #[serde(default)]
    pub modifiers: u8,
    /// Wheel line count; omitted means 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u16>,
}

/// One semantic input event (`ClientShellPaneInput` element).
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    Key(KeyEvent),
    /// Committed text (IME commits only).
    Text {
        text: String,
    },
    /// Paste; encoded upstream per the real bracketed-paste mode.
    Paste {
        text: String,
    },
    Mouse(MouseEvent),
    /// An event kind this version does not know; never dispatched.
    Unknown(Value),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum InputEventWire {
    Key(KeyEvent),
    Text { text: String },
    Paste { text: String },
    Mouse(MouseEvent),
}

impl Serialize for InputEvent {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            InputEvent::Key(k) => InputEventWire::Key(k.clone()).serialize(s),
            InputEvent::Text { text } => InputEventWire::Text { text: text.clone() }.serialize(s),
            InputEvent::Paste { text } => InputEventWire::Paste { text: text.clone() }.serialize(s),
            InputEvent::Mouse(m) => InputEventWire::Mouse(m.clone()).serialize(s),
            InputEvent::Unknown(v) => v.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for InputEvent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let k = v
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| D::Error::custom("event needs a string kind"))?;
        if !matches!(k, "key" | "text" | "paste" | "mouse") {
            return Ok(InputEvent::Unknown(v));
        }
        Ok(
            match InputEventWire::deserialize(v).map_err(D::Error::custom)? {
                InputEventWire::Key(k) => InputEvent::Key(k),
                InputEventWire::Text { text } => InputEvent::Text { text },
                InputEventWire::Paste { text } => InputEvent::Paste { text },
                InputEventWire::Mouse(m) => InputEvent::Mouse(m),
            },
        )
    }
}

impl InputEvent {
    /// Structural checks that do not need the live surface.
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            InputEvent::Unknown(_) => Err("unsupported event kind"),
            InputEvent::Text { .. } | InputEvent::Paste { .. } => Ok(()),
            InputEvent::Key(k) => {
                if k.modifiers & !MODIFIER_MASK != 0 {
                    return Err("invalid modifiers");
                }
                if k.key.is_empty() {
                    return Err("empty key");
                }
                // The implemented wire treats an empty phase as `press`.
                if matches!(&k.phase, Some(KeyPhase::Unknown(p)) if !p.is_empty()) {
                    return Err("invalid key phase");
                }
                Ok(())
            }
            InputEvent::Mouse(m) => {
                if m.modifiers & !MODIFIER_MASK != 0 {
                    return Err("invalid modifiers");
                }
                if !m.action.is_known() {
                    return Err("invalid mouse action");
                }
                if matches!(
                    m.action,
                    MouseAction::Down | MouseAction::Up | MouseAction::Drag
                ) && m.button.unwrap_or(0) > 2
                {
                    return Err("invalid mouse button");
                }
                Ok(())
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Events

/// Bytes carried as standard base64 in JSON.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Base64Bytes(pub Vec<u8>);

impl Serialize for Base64Bytes {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Base64Bytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(s.as_bytes())
            .map(Base64Bytes)
            .map_err(D::Error::custom)
    }
}

open_enum! {
    /// What an `output` event's bytes are.
    pub enum OutputKind {
        /// A complete, independently decodable repaint of the terminal; it
        /// replaces everything earlier for that terminal.
        Full => "full",
        /// Stream mode only: bytes that follow the previous event of the same
        /// terminal, in order.
        Append => "append",
    }
}

fn full_kind() -> OutputKind {
    OutputKind::Full
}

/// Cursor of a rendered frame, relative to the terminal's content area.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorFacts {
    pub x: u16,
    pub y: u16,
    pub visible: bool,
}

/// Terminal output for one terminal. Missing facts mean "unknown", never `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputFrame {
    pub terminal_id: TerminalId,
    /// `full` when absent (the earlier wire only had full frames).
    #[serde(default = "full_kind")]
    pub kind: OutputKind,
    /// ANSI bytes, base64 on the wire. Hyperlinks travel inside them as OSC 8:
    /// rendered frames keep the program's hyperlinks per cell, with control
    /// characters removed from the URI by the encoder; appended stream bytes
    /// carry them as the program wrote them, while a full stream frame is the
    /// backend's repaint and can lack them (herdr-core's has none). A client
    /// treats every URI as untrusted.
    pub data: Base64Bytes,
    /// Size of the terminal's content area the frame was drawn for. On a
    /// stream `append`: the terminal's grid changes to this size before the
    /// frame's bytes (which may be empty: a size change alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    /// Rendered mode: the cursor, when it is in this terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<CursorFacts>,
    /// Rendered mode: whether the backend reports this terminal as the tab's
    /// focused one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<bool>,
    /// Rendered mode: the program's mouse reporting and SGR-pixel modes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouse: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sgr_pixels: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate_screen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_revision: Option<u64>,
    /// Rendered mode: the terminal's content revision this frame shows (it
    /// changes whenever the terminal's content does; scrolling the view
    /// does not). A `terminal.view.read_selection` that names it is refused
    /// once the content moved on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_revision: Option<u64>,
    /// Rendered mode: the screen-buffer row (see [`CellPoint`]) the frame's
    /// first row shows: the scrollback rows above the frame (scrolled to the
    /// bottom, all of them). Row `y` of the frame is row `top_row + y` of
    /// the terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_row: Option<u64>,
}

/// Connection state of the view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateEvent {
    pub connected: bool,
    /// Finite reason code when disconnected (e.g. `native_disconnected`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// Input-mode snapshot. Missing fields mean "unchanged/unknown", never `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputModeEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouse: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_all: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sgr_pixels: Option<bool>,
}

/// View membership: the complete list of terminals in the view and their
/// geometry. Sent first and whenever a terminal enters or leaves the viewed
/// tab or a terminal's size changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<TabId>,
    pub terminals: Vec<ViewTerminal>,
}

/// An ordered one-shot clipboard effect (OSC 52 from the program).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardEvent {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
}

/// Other ordered one-shot effects: `kind` is `bell` (with `count`), `title`
/// (with `title`, absent = restore the default), `notification` (with
/// `message`, `body`, `level`) or a kind a newer source sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionalEvent {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

impl OptionalEvent {
    pub fn new(kind: impl Into<String>) -> Self {
        OptionalEvent {
            kind: kind.into(),
            terminal_id: None,
            title: None,
            message: None,
            body: None,
            level: None,
            count: None,
        }
    }
}

/// Fatal view error; accompanies `closed: true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorEvent {
    pub message: String,
    /// Finite reason (`event_overflow`, `target_gone`, `runtime_offline`,
    /// `native_closed`, `resource_limit`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// One element of `terminal.view.event.events`. Unknown types (for example a
/// future incremental frame kind) decode as `Unknown` with the raw JSON.
#[derive(Debug, Clone, PartialEq)]
pub enum TerminalViewEvent {
    Output(OutputFrame),
    State(StateEvent),
    InputMode(InputModeEvent),
    View(ViewEvent),
    Clipboard(ClipboardEvent),
    Optional(OptionalEvent),
    Error(ErrorEvent),
    Unknown(Value),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum TerminalViewEventWire {
    Output(OutputFrame),
    State(StateEvent),
    InputMode(InputModeEvent),
    View(ViewEvent),
    Clipboard(ClipboardEvent),
    Optional(OptionalEvent),
    Error(ErrorEvent),
}

impl TerminalViewEvent {
    /// Whether a newer `full` frame of the same terminal may replace this
    /// event while it is still unsent (only `full` output is replaceable).
    pub fn is_replaceable(&self) -> bool {
        matches!(self, TerminalViewEvent::Output(o) if o.kind == OutputKind::Full)
    }

    /// Whether this is an ordered barrier that frame replacement must not
    /// cross: effects, membership, connection state, errors, appended bytes
    /// and anything unknown.
    pub fn is_barrier(&self) -> bool {
        !self.is_replaceable() && !matches!(self, TerminalViewEvent::InputMode(_))
    }
}

impl Serialize for TerminalViewEvent {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let w = match self {
            TerminalViewEvent::Output(e) => TerminalViewEventWire::Output(e.clone()),
            TerminalViewEvent::State(e) => TerminalViewEventWire::State(e.clone()),
            TerminalViewEvent::InputMode(e) => TerminalViewEventWire::InputMode(e.clone()),
            TerminalViewEvent::View(e) => TerminalViewEventWire::View(e.clone()),
            TerminalViewEvent::Clipboard(e) => TerminalViewEventWire::Clipboard(e.clone()),
            TerminalViewEvent::Optional(e) => TerminalViewEventWire::Optional(e.clone()),
            TerminalViewEvent::Error(e) => TerminalViewEventWire::Error(e.clone()),
            TerminalViewEvent::Unknown(v) => return v.serialize(s),
        };
        w.serialize(s)
    }
}

impl<'de> Deserialize<'de> for TerminalViewEvent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let t = v
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| D::Error::custom("event needs a string type"))?;
        if !matches!(
            t,
            "output" | "state" | "input_mode" | "view" | "clipboard" | "optional" | "error"
        ) {
            return Ok(TerminalViewEvent::Unknown(v));
        }
        Ok(
            match TerminalViewEventWire::deserialize(v).map_err(D::Error::custom)? {
                TerminalViewEventWire::Output(e) => TerminalViewEvent::Output(e),
                TerminalViewEventWire::State(e) => TerminalViewEvent::State(e),
                TerminalViewEventWire::InputMode(e) => TerminalViewEvent::InputMode(e),
                TerminalViewEventWire::View(e) => TerminalViewEvent::View(e),
                TerminalViewEventWire::Clipboard(e) => TerminalViewEvent::Clipboard(e),
                TerminalViewEventWire::Optional(e) => TerminalViewEvent::Optional(e),
                TerminalViewEventWire::Error(e) => TerminalViewEvent::Error(e),
            },
        )
    }
}

/// `terminal.view.event` notification params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalViewEventParams {
    pub view_id: ViewId,
    /// Starts at `"1"`, strictly increasing per view.
    pub sequence: Seq,
    pub source_epoch: String,
    /// `true` on the first notification of a view and whenever
    /// `source_epoch` changed: clear every terminal baseline first.
    pub reset: bool,
    pub events: Vec<TerminalViewEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
}
