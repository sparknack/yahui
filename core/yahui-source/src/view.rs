//! Terminal views at the backend boundary (architecture §11.2–11.4): the
//! types a backend uses to serve `terminal.view.*`, and the bounded per-view
//! channel that carries a view's output from the backend to the connection
//! that owns the view.
//!
//! # Shape
//!
//! The source opens a view with [`crate::backend::Backend::open_view`],
//! passing a [`ViewRequest`] (native IDs) and the producer half
//! ([`ViewSender`]) of a fresh [`view_channel`]. The backend returns a
//! [`ViewHandle`]: the view's [`ViewMode`], its current [`Membership`] and a
//! [`ViewControl`] for input and close. The consumer half ([`ViewEvents`])
//! is drained by the connection writer, one item at a time.
//!
//! # Slow-consumer policy (who owns what)
//!
//! - **Native side (backend).** A backend reads its native connection
//!   promptly and never blocks on the consumer. Herdr's own ClientShell
//!   client keeps one latest frame per pane and an effects FIFO
//!   (`herdr-client`); the backend moves those into this channel.
//! - **This channel (source).** It enforces the per-view rules of §11.4 at
//!   push time, so it never holds more than its [`ViewLimits`]:
//!   - a `full` frame replaces the unsent `full` frame (and, in stream mode,
//!     the unsent appended bytes) of the same terminal within the current
//!     segment; segments are separated by ordered items, so replacement never
//!     crosses an effect barrier (except under the total frame-bytes bound,
//!     see [`ViewLimits::max_frame_bytes`]);
//!   - appended bytes queue in order per terminal. A terminal's paint is its
//!     `full` frame and the bytes appended after it up to
//!     [`ViewLimits::max_paint_bytes`] in all (a paint may continue past its
//!     first frame); the bytes past it are bounded by
//!     [`ViewLimits::max_stream_bytes`], so one paint is always deliverable,
//!     however slowly the consumer takes it. On overflow the terminal's
//!     backlog is discarded, [`ViewSender::append`] returns
//!     [`Appended::Overflow`] (the backend must then push a new `full` repaint
//!     of that terminal) and further appends are dropped until that `full`
//!     arrives;
//!   - ordered items (effects, reset, connected) are a FIFO bounded by
//!     [`ViewLimits::max_ordered`] and [`ViewLimits::max_effect_bytes`];
//!     overflow closes the view with `event_overflow` (an effect is never
//!     dropped silently);
//!   - membership is a latest-value slot delivered before any frame still
//!     queued; frames of terminals that left the view are purged.
//! - **Connection (source server).** The writer takes at most one item per
//!   view between two looks at the control and catalog queues, so terminal
//!   traffic delays catalog and command traffic by at most one frame
//!   ([`ViewLimits::max_full_bytes`], [`ViewLimits::max_chunk`] bound it).
//!
//! # Ordering and reset
//!
//! Items come out in push order except for the documented replacements and
//! the membership slot. [`ViewSender::reset`] means "the native connection
//! is gone": every queued frame is dropped (it belongs to the old
//! connection), and everything the backend pushes afterwards belongs to the
//! next native connection, which must start with [`ViewSender::connected`]
//! followed by a `full` frame of every member (in stream mode, before any
//! append). The source turns each reset into a new `source_epoch` with
//! `reset: true` and accepts input for a terminal again only after that
//! terminal's new `full` frame was written to the client.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::sync::{watch, Notify};
use yahui_protocol::terminal::{CellPoint, CursorFacts, InputEvent, Theme, ViewMode};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

use crate::backend::BoxFuture;

/// What a view shows (native IDs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewTarget {
    Tab(String),
    /// A terminal: a terminal inside a tab is shown through its tab's view,
    /// filtered to it; an unplaced terminal alone.
    Terminal(String),
}

/// `terminal.view.open` as the backend sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRequest {
    /// Runtime (backend session name).
    pub session: String,
    /// The runtime epoch the caller checked.
    pub epoch: String,
    pub target: ViewTarget,
    pub cols: u16,
    pub rows: u16,
    /// Each terminal's own size as the client draws it (native IDs; only
    /// terminals of this runtime). A backend that sizes terminals one by one
    /// ([`ViewHandle::terminal_sizes`]) attaches them at these sizes.
    pub terminals: Vec<SizedTerminal>,
    /// The client's theme: the view has it from its first native connection
    /// on, before anything brings that connection to the front.
    pub theme: Theme,
    /// Stable per client (the hub's `caller.client_id`, or the local
    /// connection). Backends may use it to name or group native clients.
    pub client_key: String,
}

/// The open's error for a theme the backend cannot take (its refusal as an
/// input, `invalid_input`).
pub fn invalid_theme(r: InputRefused) -> ApiError {
    ApiError::new(
        ApiErrorCode::Unknown("invalid_input".into()),
        format!("theme: {}", r.message),
        Retry::Never,
    )
}

/// A terminal's own size (native ID) asked for by the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizedTerminal {
    pub terminal: String,
    pub cols: u16,
    pub rows: u16,
}

/// One terminal of a view (native ID) and its content-area size if known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewMember {
    pub terminal: String,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

/// The complete membership of a view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Membership {
    /// The viewed tab (native), if any.
    pub tab: Option<String>,
    pub members: Vec<ViewMember>,
}

impl Membership {
    pub fn contains(&self, terminal: &str) -> bool {
        self.members.iter().any(|m| m.terminal == terminal)
    }
}

/// Facts a rendered frame carries besides its bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameFacts {
    pub cursor: Option<CursorFacts>,
    pub focused: Option<bool>,
    pub mouse: Option<bool>,
    pub sgr_pixels: Option<bool>,
    pub alternate_screen: Option<bool>,
    pub boot_id: Option<String>,
    pub projection_revision: Option<u64>,
    pub surface_revision: Option<u64>,
    /// The terminal's content revision the frame shows
    /// ([`ViewControl::read_selection`] may name it).
    pub content_revision: Option<u64>,
    /// The screen-buffer row (scrollback included, oldest kept row 0) the
    /// frame's first row shows.
    pub top_row: Option<u64>,
}

/// A complete, independently decodable repaint of one terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullFrame {
    pub terminal: String,
    pub data: Vec<u8>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub facts: FrameFacts,
}

/// An ordered one-shot effect (never dropped; overflow closes the view).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Clipboard {
        terminal: Option<String>,
        text: String,
    },
    Bell {
        terminal: Option<String>,
        count: u32,
    },
    /// Window title; `None` restores the default.
    Title { title: Option<String> },
    Notification {
        message: String,
        body: Option<String>,
        level: Option<String>,
    },
    /// Latest input-mode facts (carried in order with the effects).
    InputMode {
        terminal: Option<String>,
        mouse: Option<bool>,
        report_all: Option<bool>,
        sgr_pixels: Option<bool>,
    },
}

impl Effect {
    fn size(&self) -> usize {
        64 + match self {
            Effect::Clipboard { text, .. } => text.len(),
            Effect::Title { title } => title.as_ref().map_or(0, String::len),
            Effect::Notification { message, body, .. } => {
                message.len() + body.as_ref().map_or(0, String::len)
            }
            _ => 0,
        }
    }
}

/// What the consumer takes out of a view channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewItem {
    Full(FullFrame),
    Append {
        terminal: String,
        data: Vec<u8>,
        /// The terminal's new size, taking effect before `data` (`cols`,
        /// `rows`): set by [`ViewSender::resized`], `None` for plain bytes.
        size: Option<(u16, u16)>,
    },
    Effect(Effect),
    Members(Membership),
    /// The native connection is gone (finite reason code).
    Reset {
        code: String,
    },
    /// A new native connection is up; full frames follow.
    Connected,
    /// The view ended; nothing follows.
    Closed {
        code: String,
        message: String,
    },
}

/// Bounds of one view channel. See the module docs.
#[derive(Debug, Clone)]
pub struct ViewLimits {
    /// Ordered items (effects, reset, connected) waiting at once.
    pub max_ordered: usize,
    /// Bytes of queued effects.
    pub max_effect_bytes: usize,
    /// Pending stream bytes per terminal past its paint.
    pub max_stream_bytes: usize,
    /// A terminal's paint: its `full` frame and the bytes appended after it
    /// up to this many in all, not counted in `max_stream_bytes`. herdr-core
    /// keeps at most 4 MiB for a viewer (wire.rs `MAX_PENDING`; a larger
    /// paint it drops), so its paint, history included, fits.
    pub max_paint_bytes: usize,
    /// Largest `append` item; longer appends are split.
    pub max_chunk: usize,
    /// Largest `full` frame; a larger one closes the view (`resource_limit`).
    pub max_full_bytes: usize,
    /// Total bytes of queued frames; beyond it, the oldest unsent `full` of
    /// the terminal being pushed is dropped even across an effect barrier.
    pub max_frame_bytes: usize,
}

impl Default for ViewLimits {
    fn default() -> Self {
        ViewLimits {
            max_ordered: 256,
            max_effect_bytes: 2 * 1024 * 1024,
            max_stream_bytes: 1024 * 1024,
            max_paint_bytes: 4 * 1024 * 1024,
            max_chunk: 128 * 1024,
            // Base64 of this plus the envelope stays under the 4 MiB frame.
            max_full_bytes: 2_621_440,
            max_frame_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Why a push was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// The view is closed (by the consumer, an overflow or the backend).
    #[error("the view is closed")]
    Closed,
    /// The ordered FIFO overflowed; the view is now closed (`event_overflow`).
    #[error("too many effects queued; the view was closed")]
    Overflow,
    /// A full frame exceeded the frame bound; the view is now closed.
    #[error("frame too large; the view was closed")]
    TooLarge,
}

/// Result of [`ViewSender::append`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appended {
    Queued,
    /// Dropped: the terminal overflowed earlier and awaits a `full` repaint.
    Discarded,
    /// The terminal's backlog was discarded; push a `full` repaint now.
    Overflow,
}

/// Appended bytes, after a size change when `size` is set.
#[derive(Debug)]
struct Chunk {
    size: Option<(u16, u16)>,
    data: Vec<u8>,
    /// Bytes of `data` past the terminal's paint (counted in `stream_bytes`).
    counted: usize,
}

#[derive(Debug, Default)]
struct Entry {
    full: Option<FullFrame>,
    appends: VecDeque<Chunk>,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.full.as_ref().map_or(0, |f| f.data.len())
            + self.appends.iter().map(|c| c.data.len()).sum::<usize>()
    }
    fn is_empty(&self) -> bool {
        self.full.is_none() && self.appends.is_empty()
    }
}

#[derive(Debug, Default)]
struct FrameSet {
    order: VecDeque<String>,
    entries: HashMap<String, Entry>,
}

#[derive(Debug)]
enum Segment {
    Frames(FrameSet),
    Ordered(ViewItem),
}

#[derive(Debug, Default)]
struct Inner {
    segments: VecDeque<Segment>,
    members: Option<Membership>,
    ordered: usize,
    effect_bytes: usize,
    /// Pending appended bytes per terminal past its paint.
    stream_bytes: HashMap<String, usize>,
    /// Bytes still to come of each terminal's paint (since its last `full`).
    paint_left: HashMap<String, usize>,
    frame_bytes: usize,
    awaiting_full: HashSet<String>,
    /// No more pushes are accepted (a `Closed` item may still be queued).
    closed: bool,
    /// The final `Closed` item was taken (or the consumer cancelled).
    finished: bool,
    /// Counters, for tests and diagnostics.
    stats: ViewStats,
}

/// What a channel did, for diagnostics and tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewStats {
    pub fulls_pushed: u64,
    pub fulls_replaced: u64,
    pub appends_discarded: u64,
    pub stream_overflows: u64,
}

struct Shared {
    limits: ViewLimits,
    inner: Mutex<Inner>,
    /// Wakes the consumer (the connection writer).
    waker: Arc<Notify>,
    closed_tx: watch::Sender<bool>,
}

/// Producer half: the backend pushes a view's output here. Cheap to clone.
#[derive(Clone)]
pub struct ViewSender {
    shared: Arc<Shared>,
    /// Network Debug: counts what the backend pushes (`terminal_output`,
    /// in) on the source's Herdr meter ([`crate::metered`]).
    meter: Option<Arc<yahui_protocol::network::Meter>>,
}

/// Consumer half, drained by the connection writer.
pub struct ViewEvents {
    shared: Arc<Shared>,
}

/// A new view channel. `waker` is notified whenever an item becomes available.
pub fn view_channel(limits: ViewLimits, waker: Arc<Notify>) -> (ViewSender, ViewEvents) {
    let shared = Arc::new(Shared {
        limits,
        inner: Mutex::new(Inner::default()),
        waker,
        closed_tx: watch::channel(false).0,
    });
    (
        ViewSender {
            shared: shared.clone(),
            meter: None,
        },
        ViewEvents { shared },
    )
}

impl Shared {
    fn wake(&self) {
        self.waker.notify_one();
    }

    fn mark_closed(&self, inner: &mut Inner) {
        inner.closed = true;
        self.closed_tx.send_replace(true);
    }

    /// Drops every queued frame (all terminals).
    fn drop_frames(inner: &mut Inner) {
        inner.segments.retain(|s| matches!(s, Segment::Ordered(_)));
        inner.stream_bytes.clear();
        inner.paint_left.clear();
        inner.frame_bytes = 0;
    }

    /// Drops the queued frames of one terminal (all segments).
    fn drop_terminal(inner: &mut Inner, terminal: &str) {
        for s in inner.segments.iter_mut() {
            if let Segment::Frames(set) = s {
                if let Some(e) = set.entries.remove(terminal) {
                    inner.frame_bytes -= e.bytes();
                    set.order.retain(|t| t != terminal);
                }
            }
        }
        inner
            .segments
            .retain(|s| !matches!(s, Segment::Frames(f) if f.entries.is_empty()));
        inner.stream_bytes.remove(terminal);
        inner.paint_left.remove(terminal);
    }

    /// Queues the final `Closed` item and stops accepting pushes.
    fn close_with(&self, inner: &mut Inner, code: &str, message: &str, drop_frames: bool) {
        if inner.closed {
            return;
        }
        if drop_frames {
            Self::drop_frames(inner);
        }
        inner.segments.push_back(Segment::Ordered(ViewItem::Closed {
            code: code.to_owned(),
            message: message.to_owned(),
        }));
        self.mark_closed(inner);
        self.wake();
    }

    fn last_frames(inner: &mut Inner) -> &mut FrameSet {
        if !matches!(inner.segments.back(), Some(Segment::Frames(_))) {
            inner
                .segments
                .push_back(Segment::Frames(FrameSet::default()));
        }
        match inner.segments.back_mut() {
            Some(Segment::Frames(f)) => f,
            _ => unreachable!(),
        }
    }

    fn push_ordered(&self, item: ViewItem, effect_bytes: usize) -> Result<(), SendError> {
        let mut inner = self.inner.lock().unwrap();
        if inner.closed {
            return Err(SendError::Closed);
        }
        if inner.ordered + 1 > self.limits.max_ordered
            || inner.effect_bytes + effect_bytes > self.limits.max_effect_bytes
        {
            self.close_with(
                &mut inner,
                "event_overflow",
                "too many effects queued for this view",
                true,
            );
            return Err(SendError::Overflow);
        }
        if matches!(item, ViewItem::Reset { .. }) {
            Self::drop_frames(&mut inner);
            inner.awaiting_full.clear();
        }
        inner.ordered += 1;
        inner.effect_bytes += effect_bytes;
        inner.segments.push_back(Segment::Ordered(item));
        drop(inner);
        self.wake();
        Ok(())
    }
}

impl ViewSender {
    /// This sender, counting every frame and append it is given on `meter`.
    pub fn metered(mut self, meter: Arc<yahui_protocol::network::Meter>) -> ViewSender {
        self.meter = Some(meter);
        self
    }

    fn count(&self, bytes: usize) {
        if let Some(m) = &self.meter {
            use yahui_protocol::network::{Direction, Purpose};
            m.record(Direction::In, Purpose::TerminalOutput, bytes);
        }
    }

    /// A `full` frame: replaces the terminal's unsent output in the current
    /// segment, and starts its paint (see [`ViewLimits::max_paint_bytes`]).
    pub fn full(&self, frame: FullFrame) -> Result<(), SendError> {
        self.count(frame.data.len());
        let s = &*self.shared;
        let mut inner = s.inner.lock().unwrap();
        if inner.closed {
            return Err(SendError::Closed);
        }
        if frame.data.len() > s.limits.max_full_bytes {
            let msg = format!(
                "a frame of {} bytes exceeds the {} byte limit",
                frame.data.len(),
                s.limits.max_full_bytes
            );
            s.close_with(&mut inner, "resource_limit", &msg, true);
            return Err(SendError::TooLarge);
        }
        let t = frame.terminal.clone();
        let size = frame.data.len();
        inner.awaiting_full.remove(&t);
        inner.stats.fulls_pushed += 1;
        // Bound the total: drop this terminal's older unsent frames first.
        if inner.frame_bytes + size > s.limits.max_frame_bytes {
            Shared::drop_terminal(&mut inner, &t);
        }
        let inner = &mut *inner;
        let (old, counted, replaced) = {
            let set = Shared::last_frames(inner);
            let entry = set.entries.entry(t.clone()).or_default();
            let old = entry.bytes();
            let counted: usize = entry.appends.iter().map(|c| c.counted).sum();
            let replaced = entry.full.is_some();
            entry.full = Some(frame);
            entry.appends.clear();
            if !set.order.contains(&t) {
                set.order.push_back(t.clone());
            }
            (old, counted, replaced)
        };
        if replaced {
            inner.stats.fulls_replaced += 1;
        }
        inner.frame_bytes = inner.frame_bytes + size - old;
        if counted > 0 {
            let sb = inner.stream_bytes.get_mut(&t).expect("counted bytes are pending");
            *sb -= counted;
            if *sb == 0 {
                inner.stream_bytes.remove(&t);
            }
        }
        inner
            .paint_left
            .insert(t, s.limits.max_paint_bytes.saturating_sub(size));
        s.wake();
        Ok(())
    }

    /// Stream mode: bytes that follow the terminal's previous output (the
    /// rest of its paint first, then backlog).
    pub fn append(&self, terminal: &str, data: &[u8]) -> Result<Appended, SendError> {
        self.count(data.len());
        let s = &*self.shared;
        let mut inner = s.inner.lock().unwrap();
        if inner.closed {
            return Err(SendError::Closed);
        }
        if data.is_empty() {
            return Ok(Appended::Queued);
        }
        if inner.awaiting_full.contains(terminal) {
            inner.stats.appends_discarded += 1;
            return Ok(Appended::Discarded);
        }
        // The first bytes continue the terminal's paint; the rest is backlog.
        let paint_left = inner.paint_left.get(terminal).copied().unwrap_or(0);
        let paint = data.len().min(paint_left);
        let pending = inner.stream_bytes.get(terminal).copied().unwrap_or(0);
        if pending + (data.len() - paint) > s.limits.max_stream_bytes {
            Shared::drop_terminal(&mut inner, terminal);
            inner.awaiting_full.insert(terminal.to_owned());
            inner.stats.stream_overflows += 1;
            return Ok(Appended::Overflow);
        }
        if paint > 0 {
            inner
                .paint_left
                .insert(terminal.to_owned(), paint_left - paint);
        }
        // Bytes of `data[at..at + n]` past the paint.
        let past = |at: usize, n: usize| (at + n).max(paint) - at.max(paint);
        let chunk = s.limits.max_chunk.max(1);
        let inner = &mut *inner;
        {
            let set = Shared::last_frames(inner);
            let entry = set.entries.entry(terminal.to_owned()).or_default();
            let mut at = 0;
            // Coalesce into the last chunk while it has room (bytes after a
            // size change stay after it).
            if let Some(last) = entry.appends.back_mut() {
                let room = chunk.saturating_sub(last.data.len()).min(data.len());
                last.data.extend_from_slice(&data[..room]);
                last.counted += past(0, room);
                at = room;
            }
            while at < data.len() {
                let n = (data.len() - at).min(chunk);
                entry.appends.push_back(Chunk {
                    size: None,
                    data: data[at..at + n].to_vec(),
                    counted: past(at, n),
                });
                at += n;
            }
            if !set.order.iter().any(|t| t == terminal) {
                set.order.push_back(terminal.to_owned());
            }
        }
        inner.frame_bytes += data.len();
        if data.len() > paint {
            *inner.stream_bytes.entry(terminal.to_owned()).or_default() += data.len() - paint;
        }
        s.wake();
        Ok(Appended::Queued)
    }

    /// Stream mode: the terminal's size changed here, between its previous
    /// bytes and the next (an `append` with `cols`/`rows` and no bytes). A
    /// `full` pushed later replaces it with the rest of the backlog; one
    /// pushed earlier stays before it. `Discarded` while the terminal awaits
    /// a `full` after an overflow (that `full` carries its size).
    pub fn resized(&self, terminal: &str, cols: u16, rows: u16) -> Result<Appended, SendError> {
        let s = &*self.shared;
        let mut inner = s.inner.lock().unwrap();
        if inner.closed {
            return Err(SendError::Closed);
        }
        if inner.awaiting_full.contains(terminal) {
            return Ok(Appended::Discarded);
        }
        let set = Shared::last_frames(&mut inner);
        let entry = set.entries.entry(terminal.to_owned()).or_default();
        entry.appends.push_back(Chunk {
            size: Some((cols, rows)),
            data: Vec::new(),
            counted: 0,
        });
        if !set.order.iter().any(|t| t == terminal) {
            set.order.push_back(terminal.to_owned());
        }
        drop(inner);
        s.wake();
        Ok(Appended::Queued)
    }

    /// An ordered effect. Overflow closes the view (`event_overflow`).
    pub fn effect(&self, e: Effect) -> Result<(), SendError> {
        let size = e.size();
        self.shared.push_ordered(ViewItem::Effect(e), size)
    }

    /// The complete membership (latest value; delivered before queued frames).
    pub fn members(&self, m: Membership) -> Result<(), SendError> {
        let s = &*self.shared;
        let mut inner = s.inner.lock().unwrap();
        if inner.closed {
            return Err(SendError::Closed);
        }
        // Every terminal with queued frames, also one whose only item is a
        // size change (no bytes, so not in `stream_bytes`).
        let gone: HashSet<String> = inner
            .segments
            .iter()
            .filter_map(|s| match s {
                Segment::Frames(set) => Some(set.entries.keys()),
                Segment::Ordered(_) => None,
            })
            .flatten()
            .chain(inner.stream_bytes.keys())
            .chain(inner.paint_left.keys())
            .filter(|t| !m.contains(t))
            .cloned()
            .collect();
        for t in gone {
            Shared::drop_terminal(&mut inner, &t);
        }
        inner.awaiting_full.retain(|t| m.contains(t));
        inner.members = Some(m);
        drop(inner);
        s.wake();
        Ok(())
    }

    /// The native connection is gone. Queued frames are dropped.
    pub fn reset(&self, code: &str) -> Result<(), SendError> {
        self.shared.push_ordered(
            ViewItem::Reset {
                code: code.to_owned(),
            },
            0,
        )
    }

    /// A new native connection is up; `full` frames of every member follow.
    pub fn connected(&self) -> Result<(), SendError> {
        self.shared.push_ordered(ViewItem::Connected, 0)
    }

    /// Ends the view with a reason; queued items before it are still delivered.
    pub fn close(&self, code: &str, message: &str) {
        let s = &*self.shared;
        let mut inner = s.inner.lock().unwrap();
        s.close_with(&mut inner, code, message, false);
    }

    /// Whether pushes are refused (the view is closed or closing).
    pub fn is_closed(&self) -> bool {
        self.shared.inner.lock().unwrap().closed
    }

    /// Resolves once the view is closed or closing (from either side).
    pub async fn closed(&self) {
        let mut rx = self.shared.closed_tx.subscribe();
        let _ = rx.wait_for(|c| *c).await;
    }

    /// Whether `terminal` overflowed and awaits a `full` repaint.
    pub fn awaiting_full(&self, terminal: &str) -> bool {
        self.shared
            .inner
            .lock()
            .unwrap()
            .awaiting_full
            .contains(terminal)
    }

    pub fn stats(&self) -> ViewStats {
        self.shared.inner.lock().unwrap().stats.clone()
    }
}

impl ViewEvents {
    /// Takes the next deliverable item, if any.
    pub fn pop(&self) -> Option<ViewItem> {
        let mut inner = self.shared.inner.lock().unwrap();
        if inner.finished {
            return None;
        }
        if let Some(m) = inner.members.take() {
            return Some(ViewItem::Members(m));
        }
        loop {
            match inner.segments.front_mut()? {
                Segment::Ordered(_) => {
                    let Some(Segment::Ordered(item)) = inner.segments.pop_front() else {
                        unreachable!()
                    };
                    match &item {
                        ViewItem::Closed { .. } => inner.finished = true,
                        ViewItem::Effect(e) => {
                            inner.ordered -= 1;
                            inner.effect_bytes -= e.size();
                        }
                        _ => inner.ordered -= 1,
                    }
                    return Some(item);
                }
                Segment::Frames(set) => {
                    let Some(t) = set.order.pop_front() else {
                        inner.segments.pop_front();
                        continue;
                    };
                    let Some(entry) = set.entries.get_mut(&t) else {
                        continue;
                    };
                    let mut counted = 0;
                    let item = if let Some(f) = entry.full.take() {
                        ViewItem::Full(f)
                    } else if let Some(c) = entry.appends.pop_front() {
                        counted = c.counted;
                        ViewItem::Append {
                            terminal: t.clone(),
                            data: c.data,
                            size: c.size,
                        }
                    } else {
                        set.entries.remove(&t);
                        continue;
                    };
                    if entry.is_empty() {
                        set.entries.remove(&t);
                    } else {
                        // Round robin between terminals.
                        set.order.push_back(t.clone());
                    }
                    let n = match &item {
                        ViewItem::Full(f) => f.data.len(),
                        ViewItem::Append { data, .. } => data.len(),
                        _ => 0,
                    };
                    inner.frame_bytes -= n;
                    if counted > 0 {
                        let b = inner.stream_bytes.get_mut(&t).expect("counted bytes are pending");
                        *b -= counted;
                        if *b == 0 {
                            inner.stream_bytes.remove(&t);
                        }
                    }
                    return Some(item);
                }
            }
        }
    }

    /// Whether the final `Closed` item was taken (or the view was cancelled).
    pub fn is_finished(&self) -> bool {
        self.shared.inner.lock().unwrap().finished
    }

    /// The consumer goes away: nothing more is delivered; the producer sees
    /// the view closed.
    pub fn cancel(&self) {
        let s = &*self.shared;
        let mut inner = s.inner.lock().unwrap();
        inner.segments.clear();
        inner.members = None;
        inner.finished = true;
        s.mark_closed(&mut inner);
    }

    pub fn stats(&self) -> ViewStats {
        self.shared.inner.lock().unwrap().stats.clone()
    }
}

impl Drop for ViewEvents {
    fn drop(&mut self) {
        self.cancel();
    }
}

// ---------------------------------------------------------------------------
// Handle and control

/// An input for a view (native terminal IDs).
#[derive(Debug, Clone, PartialEq)]
pub enum ViewInput {
    /// The client window's focus; `terminal`: the member terminal that has
    /// the client's focus (native id), when the client named one.
    Focus {
        focused: bool,
        terminal: Option<String>,
    },
    /// The whole view's size, and for a view with
    /// [`ViewHandle::terminal_sizes`] each shown terminal's own size (only
    /// terminals in the view; empty for other views).
    Resize {
        cols: u16,
        rows: u16,
        terminals: Vec<SizedTerminal>,
    },
    Theme(Theme),
    /// The client shows or hides the view (only sent to a view whose
    /// handle says [`ViewHandle::visibility`]). Hidden, the view keeps its
    /// native connection and keeps pushing output and membership, but acts
    /// on nothing native (size, focus, foreground) until shown again.
    Visibility {
        visible: bool,
    },
    /// Rendered mode; already validated as a whole batch.
    Semantic {
        terminal: String,
        events: Vec<InputEvent>,
    },
    /// Stream mode: human input bytes.
    Bytes {
        terminal: String,
        data: Vec<u8>,
    },
    /// Stream mode: the emulator's automatic replies.
    Automatic {
        terminal: String,
        data: Vec<u8>,
    },
}

/// Why a backend did not forward an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedReason {
    /// Not connected or no current frame; nothing was written (`native_not_ready`).
    NotReady,
    /// The terminal is not in the view (any more) (`target_stale`).
    TargetGone,
    /// The input type does not fit the view's mode (`invalid_input`).
    WrongMode,
    /// The backend cannot express this input (`invalid_input`).
    Invalid,
    /// Writing started and failed; it may have been applied (`outcome_unknown`).
    OutcomeUnknown,
    /// The view is closed (`target_stale`).
    Closed,
}

/// A refused input with its reason. Nothing is retried or replayed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason:?}: {message}")]
pub struct InputRefused {
    pub reason: RefusedReason,
    pub message: String,
}

impl InputRefused {
    pub fn new(reason: RefusedReason, message: impl Into<String>) -> Self {
        InputRefused {
            reason,
            message: message.into(),
        }
    }
}

/// `terminal.view.read_selection` as the backend sees it (native terminal
/// ID): the text from `anchor` to `cursor`, both included, in either order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionRead {
    pub terminal: String,
    pub anchor: CellPoint,
    pub cursor: CellPoint,
    /// Refuse with `content_stale` unless the content is still at this
    /// revision ([`FrameFacts::content_revision`]).
    pub content_revision: Option<u64>,
}

/// The refusal of a view that cannot read selections.
pub fn selection_unavailable() -> ApiError {
    ApiError::new(
        ApiErrorCode::CapabilityUnavailable,
        "this view does not read selections",
        Retry::Never,
    )
}

/// Input and close for one open view. Inputs for one view are made one at a
/// time, in input order (the source serializes them); a selection read may
/// run beside them.
pub trait ViewControl: Send + Sync {
    /// Forwards one input to the native connection (or refuses it before
    /// writing anything, except for [`RefusedReason::OutcomeUnknown`]).
    fn input(&self, input: ViewInput) -> BoxFuture<'_, Result<(), InputRefused>>;

    /// The text between two cells of a member terminal, read from the
    /// terminal itself: lines it wrapped joined, the program's newlines
    /// kept, trailing blanks dropped. Only for a view whose handle says
    /// [`ViewHandle::read_selection`]. Errors: `capability_unavailable`,
    /// `content_stale`, `target_stale`, `native_not_ready`. Default: the
    /// view cannot.
    fn read_selection(&self, read: SelectionRead) -> BoxFuture<'_, Result<String, ApiError>> {
        let _ = read;
        Box::pin(async { Err(selection_unavailable()) })
    }

    /// Closes the view and releases its native connection. Idempotent. The
    /// backend must also release it on its own once [`ViewSender::closed`]
    /// resolves.
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// What [`crate::backend::Backend::open_view`] returns.
pub struct ViewHandle {
    pub mode: ViewMode,
    pub membership: Membership,
    pub control: Box<dyn ViewControl>,
    /// The backend handles [`ViewInput::Visibility`] (reported to the client
    /// as the open result's `visibility`). False: the source refuses that
    /// input and clients close the views they hide, as before.
    pub visibility: bool,
    /// The view answers [`ViewControl::read_selection`] (reported to the
    /// client as the open result's `read_selection`).
    pub read_selection: bool,
    /// The view sizes each terminal by the client's size for it
    /// ([`ViewRequest::terminals`], [`ViewInput::Resize`]); reported to the
    /// client as the open result's `terminal_sizes`.
    pub terminal_sizes: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chan(limits: ViewLimits) -> (ViewSender, ViewEvents) {
        view_channel(limits, Arc::new(Notify::new()))
    }

    fn full(t: &str, text: &str) -> FullFrame {
        FullFrame {
            terminal: t.into(),
            data: text.as_bytes().to_vec(),
            cols: Some(80),
            rows: Some(24),
            facts: FrameFacts::default(),
        }
    }

    fn drain(rx: &ViewEvents) -> Vec<ViewItem> {
        std::iter::from_fn(|| rx.pop()).collect()
    }

    fn text(i: &ViewItem) -> String {
        match i {
            ViewItem::Full(f) => format!("F:{}:{}", f.terminal, String::from_utf8_lossy(&f.data)),
            ViewItem::Append {
                terminal,
                data,
                size: None,
            } => format!("A:{terminal}:{}", String::from_utf8_lossy(data)),
            ViewItem::Append {
                terminal,
                data,
                size: Some((c, r)),
            } => format!("A:{terminal}:{c}x{r}:{}", String::from_utf8_lossy(data)),
            ViewItem::Effect(Effect::Bell { count, .. }) => format!("bell{count}"),
            ViewItem::Effect(_) => "effect".into(),
            ViewItem::Members(m) => format!("M{}", m.members.len()),
            ViewItem::Reset { code } => format!("reset:{code}"),
            ViewItem::Connected => "connected".into(),
            ViewItem::Closed { code, .. } => format!("closed:{code}"),
        }
    }

    fn bell(n: u32) -> Effect {
        Effect::Bell {
            terminal: None,
            count: n,
        }
    }

    #[test]
    fn full_frames_replace_within_a_segment_but_not_across_effects() {
        let (tx, rx) = chan(ViewLimits::default());
        tx.full(full("a", "1")).unwrap();
        tx.full(full("b", "1")).unwrap();
        tx.full(full("a", "2")).unwrap();
        tx.effect(bell(1)).unwrap();
        tx.full(full("a", "3")).unwrap();
        tx.full(full("a", "4")).unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["F:a:2", "F:b:1", "bell1", "F:a:4"]);
        assert_eq!(tx.stats().fulls_replaced, 2);
    }

    #[test]
    fn appends_keep_order_split_and_coalesce() {
        let (tx, rx) = chan(ViewLimits {
            max_chunk: 4,
            ..ViewLimits::default()
        });
        tx.full(full("a", "F")).unwrap();
        assert_eq!(tx.append("a", b"ab").unwrap(), Appended::Queued);
        assert_eq!(tx.append("a", b"cdefgh").unwrap(), Appended::Queued);
        tx.effect(bell(1)).unwrap();
        tx.append("a", b"ij").unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["F:a:F", "A:a:abcd", "A:a:efgh", "bell1", "A:a:ij"]);
        // A full replaces the pending bytes of its segment.
        tx.append("a", b"xx").unwrap();
        tx.full(full("a", "G")).unwrap();
        tx.append("a", b"yy").unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["F:a:G", "A:a:yy"]);
    }

    /// A size change keeps its place among the terminal's output: after a
    /// `full` pushed before it and the bytes before it, before the bytes
    /// after it; a `full` pushed later replaces it.
    #[test]
    fn a_size_change_stays_in_order_with_the_output() {
        let (tx, rx) = chan(ViewLimits {
            max_chunk: 4,
            ..ViewLimits::default()
        });
        tx.full(full("a", "F")).unwrap();
        tx.append("a", b"ab").unwrap();
        assert_eq!(tx.resized("a", 100, 28).unwrap(), Appended::Queued);
        tx.append("a", b"cd").unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["F:a:F", "A:a:ab", "A:a:100x28:cd"]);
        tx.append("a", b"x").unwrap();
        tx.resized("a", 90, 28).unwrap();
        tx.full(full("a", "G")).unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["F:a:G"]);
    }

    /// A size change is output of its terminal: once the terminal is no
    /// longer a member it goes with the rest of its output, also when it is
    /// the only item left (no bytes).
    #[test]
    fn a_size_change_leaves_with_its_terminal() {
        let only_b = || Membership {
            tab: None,
            members: vec![ViewMember {
                terminal: "b".into(),
                cols: None,
                rows: None,
            }],
        };
        let (tx, rx) = chan(ViewLimits::default());
        tx.resized("a", 100, 28).unwrap();
        tx.members(only_b()).unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["M1"]);
        // Its bytes were taken already; the size change after them is left.
        let (tx, rx) = chan(ViewLimits::default());
        tx.append("a", b"ab").unwrap();
        tx.resized("a", 100, 28).unwrap();
        assert_eq!(rx.pop().map(|i| text(&i)).as_deref(), Some("A:a:ab"));
        tx.members(only_b()).unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["M1"]);
    }

    #[test]
    fn stream_overflow_discards_backlog_until_a_full() {
        let (tx, rx) = chan(ViewLimits {
            max_stream_bytes: 10,
            ..ViewLimits::default()
        });
        tx.append("a", b"12345").unwrap();
        tx.append("b", b"b").unwrap();
        assert_eq!(tx.append("a", b"123456").unwrap(), Appended::Overflow);
        assert!(tx.awaiting_full("a"));
        assert_eq!(tx.append("a", b"x").unwrap(), Appended::Discarded);
        assert_eq!(tx.resized("a", 90, 28).unwrap(), Appended::Discarded);
        tx.full(full("a", "repaint")).unwrap();
        tx.append("a", b"z").unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["A:b:b", "F:a:repaint", "A:a:z"]);
        assert_eq!(tx.stats().stream_overflows, 1);
    }

    /// A paint longer than the stream bound (the core's paint with history
    /// continues past its first frame as appended bytes) is queued whole,
    /// however slowly the consumer takes it; only the bytes past it count
    /// against the bound, until the consumer takes them.
    #[test]
    fn a_paint_longer_than_the_stream_bound_is_delivered() {
        let (tx, rx) = chan(ViewLimits {
            max_stream_bytes: 10,
            max_paint_bytes: 100,
            max_chunk: 16,
            ..ViewLimits::default()
        });
        tx.full(full("a", "F")).unwrap();
        assert_eq!(tx.append("a", &[b'p'; 98]).unwrap(), Appended::Queued);
        // One byte ends the paint, nine are backlog.
        assert_eq!(tx.append("a", &[b'q'; 10]).unwrap(), Appended::Queued);
        assert_eq!(tx.append("a", b"rr").unwrap(), Appended::Overflow);
        assert_eq!(tx.stats().stream_overflows, 1);
        // The repaint: its whole paint, then the backlog taken frees the bound.
        tx.full(full("a", "G")).unwrap();
        assert_eq!(tx.append("a", &[b'p'; 99]).unwrap(), Appended::Queued);
        assert_eq!(tx.append("a", &[b'q'; 10]).unwrap(), Appended::Queued);
        let got: Vec<u8> = drain(&rx)
            .into_iter()
            .flat_map(|i| match i {
                ViewItem::Full(f) => f.data,
                ViewItem::Append { data, .. } => data,
                i => panic!("{i:?}"),
            })
            .collect();
        assert_eq!(got, [&b"G"[..], &[b'p'; 99], &[b'q'; 10]].concat());
        assert_eq!(tx.append("a", &[b'r'; 10]).unwrap(), Appended::Queued);
        assert_eq!(tx.stats().stream_overflows, 1);
    }

    #[test]
    fn effect_overflow_closes_the_view() {
        let (tx, rx) = chan(ViewLimits {
            max_ordered: 3,
            ..ViewLimits::default()
        });
        tx.full(full("a", "1")).unwrap();
        for i in 0..3 {
            tx.effect(bell(i)).unwrap();
        }
        assert_eq!(tx.effect(bell(9)), Err(SendError::Overflow));
        assert!(tx.is_closed());
        assert_eq!(tx.full(full("a", "2")), Err(SendError::Closed));
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        // Frames are dropped, effects already queued are kept, then the close.
        assert_eq!(got, ["bell0", "bell1", "bell2", "closed:event_overflow"]);
        assert!(rx.is_finished());
        assert!(rx.pop().is_none());
    }

    #[test]
    fn reset_drops_old_frames_and_members_come_first() {
        let (tx, rx) = chan(ViewLimits::default());
        tx.full(full("a", "old")).unwrap();
        tx.effect(bell(1)).unwrap();
        tx.reset("native_disconnected").unwrap();
        tx.connected().unwrap();
        tx.full(full("a", "new")).unwrap();
        tx.full(full("b", "new")).unwrap();
        tx.members(Membership {
            tab: None,
            members: vec![ViewMember {
                terminal: "a".into(),
                cols: None,
                rows: None,
            }],
        })
        .unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(
            got,
            [
                "M1",
                "bell1",
                "reset:native_disconnected",
                "connected",
                "F:a:new"
            ]
        );
    }

    #[test]
    fn oversized_full_closes_and_cancel_closes_the_producer() {
        let (tx, rx) = chan(ViewLimits {
            max_full_bytes: 3,
            ..ViewLimits::default()
        });
        assert_eq!(tx.full(full("a", "toolong")), Err(SendError::TooLarge));
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["closed:resource_limit"]);

        let (tx, rx) = chan(ViewLimits::default());
        let waiter = {
            let tx = tx.clone();
            std::thread::spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .build()
                    .unwrap()
                    .block_on(tx.closed())
            })
        };
        drop(rx);
        waiter.join().unwrap();
        assert_eq!(tx.full(full("a", "x")), Err(SendError::Closed));
    }

    #[test]
    fn total_frame_bytes_bound_drops_older_frames_of_the_same_terminal() {
        let (tx, rx) = chan(ViewLimits {
            max_frame_bytes: 10,
            ..ViewLimits::default()
        });
        tx.full(full("a", "aaaa")).unwrap();
        tx.effect(bell(1)).unwrap();
        tx.full(full("b", "bbbb")).unwrap();
        tx.effect(bell(2)).unwrap();
        tx.full(full("a", "AAAA")).unwrap();
        let got: Vec<String> = drain(&rx).iter().map(text).collect();
        assert_eq!(got, ["bell1", "F:b:bbbb", "bell2", "F:a:AAAA"]);
    }
}
