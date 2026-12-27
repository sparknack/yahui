//! Terminal views on herdr-core: **stream mode** (architecture §11.2–11.4,
//! 02.05 "终端是原始字节流"). The core sends each viewer the program's raw
//! output and never encodes keys, so a view hands the client's emulator the
//! bytes and forwards the bytes it encodes.
//!
//! # Members and geometry
//!
//! A view of a **tab** holds the tab's tiled panes whose terminal is live,
//! in the published layout's leaf order; each gets its own core attach
//! (`terminal.attach`, interactive). A view of a **terminal** (placed or
//! not) is one attach; its membership names the tab it is placed in, if
//! any. Nothing is attached before a client opens a view; closing it
//! detaches everything it attached. A member is announced (membership, then
//! its `full` frame) once its attach delivered the first paint.
//!
//! The view takes a size per terminal (`terminal_sizes`): a member is
//! attached at the size the client gave for it (the open's `terminals`, then
//! each `resize`'s), which it keeps until the client gives another; only a
//! terminal the client gave no size for (a new member, a pane it does not
//! draw) takes its share of herdr-core's layout at the view's `cols`/`rows`
//! ([`crate::geometry`]) and follows that layout. A layout change never
//! resizes a terminal the client sized ([`wanted`]).
//!
//! # Size changes reach the client in order
//!
//! herdr-core cuts its grid to a new size between two output bytes, and
//! tells a typing viewer nothing (resize notifications are for observers
//! only). The client's emulator must change its grid at
//! the same point of the byte stream, or the two screens part. So every
//! change of the client's grid is an item of the member's output, pushed by
//! the member's task in order with its bytes; the client never changes a
//! grid on its own.
//!
//! A member is attached once at the size it is shown at: an attach replays at the size it asked, and
//! later sizes are a RESIZE in place. A catalog can show a new member at one
//! place before another (a split first labels the terminal into the tab,
//! where it is shown right of the last pane, then writes the document that
//! puts it below). So:
//!
//! - The view's size for a member changes while its attach is on its way:
//!   the attach's paint is not pushed, and the member attaches again at the
//!   new size ([`Member::painted`]); the old attach is closed once the new
//!   one is in place.
//! - The view's new size for a member this view leads, the client's or its
//!   share of a new layout ([`resizes_in_place`]): RESIZE on the attach (the
//!   core takes the size at once: a RESIZE is activity), then a size change
//!   into the stream (`append` with `cols`/`rows`, [`ViewSender::resized`]).
//!   It follows every output already pushed for the member, a `full` frame
//!   still on its way to the client included, so that frame cannot set the
//!   old size after it. No new paint.
//! - Any other change is a fresh first paint, whose `full` frame carries the
//!   size: the view's size for a member this view does not lead, a RESIZE
//!   that failed: attach again at it, as activity; the core's size changed
//!   by itself (another viewer took it, or gave it back; seen in
//!   hc-backend's terminal record): attach again, without activity unless
//!   the core's size is the one this view asks for ([`member_step`]). The
//!   old attach is closed once the new one is in place.
//!
//! Membership sizes are the size of the client's grid. A `full` frame
//! carries the size its paint was drawn at ([`paint_size`]); while a new
//! attach is on its way, a record that moves asks for no further one, and
//! the record's values on its way to a size this view gave the core (the
//! value it showed before, the sizes of earlier attaches and RESIZEs of this
//! view, however late they come: [`Trail`]) are not read as the core's
//! change. Behind these edges a level check ([`settle_step`]): a record that
//! differs from the client's grid, with nothing on its way, for [`SETTLE`]
//! (longer than the record lags behind this view's own attach or RESIZE) is
//! the core's size, also when its moves were never seen. Bytes the core wrote
//! at the old size before it took the RESIZE can arrive after the size
//! change; the program redraws for its new size. Size is the core's rule ("the last
//! active viewer sets the size": it attached, typed, resized or gained
//! focus); the view follows it and does not fight
//! it.
//!
//! # Output
//!
//! Every attach asks for [`PAINT_HISTORY`] lines of history, so a view
//! opened later shows earlier output: its first paint is the terminal's history
//! (main screen only) followed by its screen; the client starts its emulator
//! afresh for it. The first paint is a `full` frame (at most one 16 KiB core
//! frame; a longer paint continues as `append`s, which the view channel
//! counts as the paint, not as backlog), the following bytes are `append`s
//! in order. A repaint the core puts into the stream itself (a viewer that
//! fell behind, a scrollback read) stays
//! bytes in the stream, fed to the client's emulator as they are.
//!
//! When the view channel overflows (the client is too slow), it drops the
//! terminal's backlog and wants a `full`: the member attaches again (and
//! only then detaches the old attach, so the terminal always has a viewer),
//! and the new attach's first paint is that `full`. That is the
//! core's documented way to get a paint on demand (an attach "queues the
//! first paint, then every live byte follows in order"); the
//! re-attach passes `resumed: true` unless this view was the size leader,
//! so it neither takes nor drops size ownership.
//!
//! Credit: hc-backend returns the core's credit for each DATA frame when it
//! is taken from the attach, and this module pushes it into the view channel
//! at once, which never blocks: it either queues the bytes within its bounds
//! or drops them (overflow), so the memory a slow client costs is the
//! channel's bound plus the core's 256 KiB window per attach.
//!
//! # Input
//!
//! `bytes` → DATA, `automatic` → AUTOMATIC_INPUT (DATA when the core did not
//! confirm it), each to that terminal's attach only; `focus` → FOCUS on every
//! member's attach; `resize` → the client's sizes: RESIZE in place for every
//! member whose wanted size changed and that this view leads, a new attach
//! for any other; `theme` → FACTS (`fg`/`bg`; the view has the open's theme
//! from its first attach on, and sends the latest with every later attach);
//! `semantic` → refused (wrong mode). Input waits while a member
//! re-attaches after an overflow; it is never replayed after a lost
//! connection.
//!
//! # Lost connection and core restarts
//!
//! When hc-backend's connection drops (or the core restarts), every attach
//! closes: `reset`, then once hc-backend is connected again (a new session
//! generation) `connected`, the membership and new `full` frames as the
//! members attach again, with `resumed: true`, so a viewer that stayed
//! active elsewhere keeps the size. The view closes with `target_gone` when its tab or
//! terminal no longer exists, with `runtime_offline` after
//! [`RECONNECT_WINDOW`].

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hc_backend::attach::{AttachItem, AttachOptions, Attachment, CloseReason, Display};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};
use yahui_protocol::catalog::{Lifecycle, PaneContent};
use yahui_protocol::terminal::{Theme, ViewMode};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};
use yahui_source::backend::{BoxFuture, NativeSnapshot};
use yahui_source::view::{
    invalid_theme, Appended, FrameFacts, FullFrame, InputRefused, Membership, RefusedReason,
    SizedTerminal, ViewControl, ViewHandle, ViewInput, ViewMember, ViewRequest, ViewSender,
    ViewTarget,
};

use crate::geometry::layout_rects;
use crate::session::Session;

/// Lines of history every attach asks for (open, reconnect, overflow, size),
/// so a view opened later shows earlier output.
pub const PAINT_HISTORY: u32 = 2000;
/// How long a view whose connection was lost waits for herdr-core.
pub const RECONNECT_WINDOW: Duration = Duration::from_secs(60);
/// How long opening a view waits for its members' first paints.
const OPEN_WAIT: Duration = Duration::from_secs(10);
/// Before attaching again to a terminal whose attach ended or failed.
const RETRY: Duration = Duration::from_millis(300);
/// How long a member's record may differ from the size of the client's grid,
/// with nothing on its way, before the view takes the record as the core's
/// size ([`settle_step`]). The record follows the core through hc-backend's
/// event subscription: the core sends each size change as it applies it,
/// hc-backend applies it to its snapshot and wakes the view, with no timer on
/// the way, so it lags behind this view's own attach or RESIZE only by socket
/// queueing and scheduling (milliseconds, also on a loaded machine). Too
/// short, a record still behind takes one more attach and `full` frame,
/// resumed (the old attach's leave can hand the size to another viewer once).
pub const SETTLE: Duration = Duration::from_millis(500);

fn stale(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::TargetStale, msg, Retry::AfterResync)
}

fn offline(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::RuntimeOffline, msg, Retry::Safe)
}

// ---------------------------------------------------------------------------
// What a view should show (pure)

/// What a view's target resolves to in a catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Desired {
    /// The tab or terminal is gone (or the terminal finished).
    Gone(String),
    Members {
        tab: Option<String>,
        /// Terminal address and its size, in view order.
        members: Vec<(String, (u16, u16))>,
    },
}

/// The members `target` has in `native` for a `cols` x `rows` view.
pub fn desired(native: &NativeSnapshot, target: &ViewTarget, cols: u16, rows: u16) -> Desired {
    let live = |t: &str| {
        native
            .terminals
            .iter()
            .find(|x| x.id.as_str() == t)
            .map(|x| x.lifecycle == Lifecycle::Live)
    };
    match target {
        ViewTarget::Tab(tab) => {
            let Some(t) = native.tabs.iter().find(|t| t.id.as_str() == tab) else {
                return Desired::Gone(format!("tab {tab} is closed"));
            };
            let mut members: Vec<(String, (u16, u16))> = Vec::new();
            if let Some(layout) = &t.layout {
                for (pane, rect) in layout_rects(layout, cols, rows) {
                    let Some(p) = native.panes.iter().find(|p| p.id.as_str() == pane) else {
                        continue;
                    };
                    let PaneContent::Terminal { terminal_id } = &p.content else {
                        continue;
                    };
                    let term = terminal_id.to_string();
                    if live(&term) == Some(true) && !members.iter().any(|(m, _)| *m == term) {
                        members.push((term, (rect.cols, rect.rows)));
                    }
                }
            }
            Desired::Members {
                tab: Some(tab.clone()),
                members,
            }
        }
        ViewTarget::Terminal(term) => match live(term) {
            None => Desired::Gone(format!("terminal {term} is gone")),
            Some(false) => Desired::Gone(format!("terminal {term} has finished")),
            Some(true) => Desired::Members {
                tab: native
                    .panes
                    .iter()
                    .find(|p| {
                        matches!(&p.content, PaneContent::Terminal { terminal_id }
                            if terminal_id.as_str() == term)
                    })
                    .map(|p| p.tab_id.to_string()),
                members: vec![(term.clone(), (cols.max(1), rows.max(1)))],
            },
        },
    }
}

/// Each member's wanted size, in view order: the size the client gave for
/// it, else its share of the layout (`desired`'s size). A layout change
/// therefore changes only the terminals the client has not sized.
pub fn wanted(
    members: &[(String, (u16, u16))],
    client: &HashMap<String, (u16, u16)>,
) -> Vec<(String, (u16, u16))> {
    members
        .iter()
        .map(|(t, layout)| (t.clone(), client.get(t).copied().unwrap_or(*layout)))
        .collect()
}

/// Most sizes a [`Trail`] keeps.
const TRAIL: usize = 8;

/// The values hc-backend's record of a member's terminal may show that are
/// not the core changing its size by itself: the record at the last look,
/// then each size this view gave the core since (an attach that is activity,
/// a RESIZE), in order. The record follows the core in order, so on its way
/// to the latest of these it shows only these, however late each event comes
/// (the size of an attach whose paint was never shown included). A value that
/// is none of them is another viewer's size (or a viewer's leave), and is the
/// only one kept: the sizes still expected may have been overtaken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trail(Vec<(u16, u16)>);

impl Trail {
    /// A trail that starts at `record` (none yet: the first look starts it).
    pub fn at(record: Option<(u16, u16)>) -> Trail {
        Trail(record.into_iter().collect())
    }

    /// One look at the record: whether it shows a value this view did not
    /// expect. The values it passed are dropped.
    pub fn look(&mut self, record: (u16, u16)) -> bool {
        match self.0.iter().position(|s| *s == record) {
            Some(i) => {
                self.0.drain(..i);
                false
            }
            None => {
                self.0 = vec![record];
                true
            }
        }
    }

    /// This view gave the core `size` (an attach that is activity, a RESIZE).
    pub fn gave(&mut self, size: (u16, u16)) {
        if self.0.last() == Some(&size) {
            return;
        }
        if self.0.len() == TRAIL {
            self.0.remove(0);
        }
        self.0.push(size);
    }

    /// Whether the record shows a value on its way to a size this view gave
    /// after it: it lags behind this view's own attach or RESIZE.
    pub fn lags(&self, record: (u16, u16)) -> bool {
        self.0
            .iter()
            .position(|s| *s == record)
            .is_some_and(|i| i + 1 < self.0.len())
    }
}

/// Whether an announced member's record shows the core changing the size by
/// itself: `None`, or a new attach (`Some(resumed)`) whose first paint brings
/// the client the core's size in order with the bytes.
///
/// `rect` is the size this view asks for, `actual` the size the client's grid
/// has (the member's last paint, or the size it was resized to in place,
/// [`resizes_in_place`]), `record` the size hc-backend's record shows now.
/// A value of the [`Trail`] is not a change by the core; any other that is
/// not `actual` is: a fresh paint, as activity only when the core now has
/// the size this view asks for (this view leads again, e.g. after typing;
/// resumed, the old attach's leave would give the size away). A change whose
/// moves are never seen (the record ends at a value of the trail) is left to
/// [`settle_step`].
pub fn member_step(
    rect: (u16, u16),
    actual: Option<(u16, u16)>,
    trail: &mut Trail,
    record: Option<(u16, u16)>,
) -> Option<bool> {
    let record = record?;
    (trail.look(record) && Some(record) != actual).then_some(record != rect)
}

/// A difference between a member's record and the size of the client's grid
/// waiting out [`SETTLE`] ([`settle_step`]): the values it was armed for, and
/// when it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settle {
    record: (u16, u16),
    actual: (u16, u16),
    at: Instant,
}

/// The level check behind [`member_step`]: the client's grid (`actual`) must
/// end at the core's size (`record`) however the difference arose, also when
/// the record's moves were never seen. A difference with no attach asked for
/// or on its way (`pending`) arms one deadline; a change of either value
/// arms it again, agreement or a pending attach cancels it. A difference that
/// lasted [`SETTLE`] asks for a new attach (`Some(resumed)`, as
/// [`member_step`]: activity only when the core has the size this view asks,
/// `rect`). A record lagging behind this view's own attach or RESIZE reaches
/// `actual` within that time and asks for nothing.
///
/// It cannot loop: the attach it asks for is painted at the core's size (a
/// resumed attach at the core's record; one that is activity only when the
/// core is already at `rect`, so it changes nothing), so the record agrees
/// with the new `actual` once it caught up, and asks for another only after
/// a real change of the core's size (a viewer's activity, or the old
/// attach's leave handing the size on, once).
pub fn settle_step(
    armed: &mut Option<Settle>,
    now: Instant,
    rect: (u16, u16),
    actual: Option<(u16, u16)>,
    record: Option<(u16, u16)>,
    pending: bool,
) -> Option<bool> {
    let (Some(actual), Some(record)) = (actual, record) else {
        *armed = None;
        return None;
    };
    if pending || record == actual {
        *armed = None;
        return None;
    }
    match armed {
        Some(s) if s.record == record && s.actual == actual => {
            if now < s.at {
                return None;
            }
            *armed = None;
            Some(record != rect)
        }
        _ => {
            *armed = Some(Settle {
                record,
                actual,
                at: now + SETTLE,
            });
            None
        }
    }
}

/// Whether the view's new size for an announced member (the client's, or
/// its share of a new layout) is a RESIZE on its attach (true) or a new
/// attach (false). In place only when this view leads the size as far as it can
/// tell: the client's grid is at the size this view asked (`actual ==
/// rect`), hc-backend's record agrees or still lags behind this view's own
/// sizes ([`Trail::lags`]: the core's change for an attach or RESIZE of this
/// view comes as its own event, after the layout that asked for the next
/// size may have), and no new attach is asked for or on its way (`pending`).
/// A RESIZE makes this view the most recently active viewer, so the core
/// takes the size at once, and the size change goes into the stream after
/// everything already pushed for the member (an earlier `full` included), so
/// the client's grid changes in the same order.
pub fn resizes_in_place(
    rect: (u16, u16),
    actual: Option<(u16, u16)>,
    record: Option<(u16, u16)>,
    trail: &Trail,
    pending: bool,
) -> bool {
    !pending
        && actual == Some(rect)
        && record.is_some_and(|r| Some(r) == actual || trail.lags(r))
}

/// The size an attach's first paint is drawn at, which the client's grid takes with it. herdr-core
/// applies the size and queues the paint under one lock, but reads the reply's
/// terminal record after releasing it, so another viewer's activity in
/// between can show there a size the paint was not drawn at. An attach that is activity makes this
/// view the most recently active viewer, which the core sizes the terminal for (`apply_size`): the
/// paint is at the size asked. A resumed attach gets the size the core had, and the reply's record
/// is the only word on it.
pub fn paint_size(asked: (u16, u16), resumed: bool, reply: Option<(u16, u16)>) -> (u16, u16) {
    if resumed {
        reply.unwrap_or(asked)
    } else {
        asked
    }
}

/// A theme as the core's display facts (validated as a whole).
pub fn display_of(t: &Theme) -> Result<Display, InputRefused> {
    let color = |s: &str| -> Result<String, InputRefused> {
        let hex = s
            .strip_prefix('#')
            .filter(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()));
        hex.map(|h| format!("#{}", h.to_ascii_lowercase()))
            .ok_or_else(|| {
                InputRefused::new(
                    RefusedReason::Invalid,
                    format!("color {s:?} is not #rrggbb"),
                )
            })
    };
    for c in &t.palette {
        color(c)?;
    }
    Ok(Display {
        fg: Some(color(&t.foreground)?),
        bg: Some(color(&t.background)?),
        cursor: None,
        cell: None,
    })
}

// ---------------------------------------------------------------------------
// Shared state

type Reply = oneshot::Sender<Result<(), InputRefused>>;

/// Work for a member's task (it owns the attach).
enum Cmd {
    Data {
        automatic: bool,
        data: Vec<u8>,
        reply: Reply,
    },
    Focus(bool, Reply),
    Facts(Display, Option<Reply>),
    /// Attach again for a fresh paint at the member's size (whether as
    /// activity is the member's `again`).
    Attach,
    /// The client's new size for a member this view leads: RESIZE on the
    /// attach, then the size change into the stream ([`ViewSender::resized`]).
    Resize((u16, u16)),
}

impl Cmd {
    fn refuse(self, r: InputRefused) {
        let reply = match self {
            Cmd::Data { reply, .. } | Cmd::Focus(_, reply) => Some(reply),
            Cmd::Facts(_, reply) => reply,
            Cmd::Attach | Cmd::Resize(_) => None,
        };
        if let Some(reply) = reply {
            let _ = reply.send(Err(r));
        }
    }

    fn apply(self, att: &Attachment) {
        let (r, reply) = match self {
            Cmd::Data {
                automatic: false,
                data,
                reply,
            } => (att.bytes(&data), Some(reply)),
            Cmd::Data {
                automatic: true,
                data,
                reply,
            } => (att.automatic(&data), Some(reply)),
            Cmd::Focus(f, reply) => (att.focus(f), Some(reply)),
            Cmd::Facts(d, reply) => (att.facts(&d), reply),
            Cmd::Attach | Cmd::Resize(_) => return,
        };
        let r = r.map_err(|e| {
            if e.code == ApiErrorCode::RuntimeOffline || e.code.as_str() == "stream_closed" {
                InputRefused::new(RefusedReason::NotReady, e.message)
            } else {
                InputRefused::new(RefusedReason::Invalid, e.message)
            }
        });
        if let Some(reply) = reply {
            let _ = reply.send(r);
        }
    }
}

/// Why a member's task ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    /// The view stopped it, or the view is closed.
    Stopped,
    /// The connection to the core is gone.
    Lost,
    /// The core closed the stream or refused the attach (the terminal
    /// finished, is gone, or is waiting for a new shell).
    Ended(String),
}

struct Exit {
    addr: String,
    id: u64,
    why: Why,
}

struct Member {
    id: u64,
    /// The size this view asks for ([`wanted`]).
    rect: (u16, u16),
    /// Its first paint was pushed in the current connection.
    announced: bool,
    /// The size the client's grid has: its last paint's ([`paint_size`]),
    /// or the size it was resized to in place since ([`resizes_in_place`]).
    actual: Option<(u16, u16)>,
    /// The values hc-backend's terminal record may show that are not the
    /// core's own change ([`member_step`]): from the record when the member
    /// joined, then every look and every size this view gave the core. Not
    /// looked at while an attach is on its way.
    trail: Trail,
    /// The record has differed from `actual` since this deadline was armed
    /// ([`settle_step`]).
    settle: Option<Settle>,
    /// Attach with `resumed: true` (back after a lost connection).
    resume: bool,
    /// A new attach is asked for (`Cmd::Attach` sent, not yet taken): with
    /// `resumed` as given (false wins when asked twice).
    again: Option<bool>,
    /// A new attach was asked for and has not painted yet. The record's size
    /// changes meanwhile are that attach's own (it sizes the terminal), not
    /// the core's: after its first paint the record is compared with the
    /// paint's size ([`Shared::announce`], [`settle_step`]).
    attaching: bool,
    cmds: mpsc::UnboundedSender<Cmd>,
    task: tokio::task::AbortHandle,
}

impl Member {
    /// The member's task takes the asked-for new attach: it is on its way
    /// from here until its first paint (an ask made while an earlier attach
    /// was on its way outlives that attach's announcement, which cleared
    /// `attaching`).
    fn take_again(&mut self) -> Option<bool> {
        let r = self.again.take();
        self.attaching |= r.is_some();
        r
    }

    /// The size the member's next attach asks for; an attach that is
    /// activity gives it to the core ([`Trail::gave`]).
    fn asking(&mut self, resumed: bool) -> (u16, u16) {
        if !resumed {
            self.trail.gave(self.rect);
        }
        self.rect
    }

    /// An attach asked at `asked` delivered its first paint, drawn at `size`;
    /// `record` is hc-backend's record now. False when the view no longer asks
    /// for `asked` (its size changed while the attach was on its way): the
    /// paint is not shown and the member attaches again at the new size, as
    /// activity: a paint is shown only at the size its attach asked. Else the client's grid takes `size`; the record may
    /// still lag behind the attach, so a difference is the core's only once it
    /// lasts ([`settle_step`]).
    fn painted(&mut self, asked: (u16, u16), size: (u16, u16), record: Option<(u16, u16)>) -> bool {
        if asked != self.rect {
            // The new attach covers any ask made meanwhile.
            self.again = None;
            return false;
        }
        self.announced = true;
        self.attaching = false;
        self.actual = Some(size);
        if let Some(r) = record {
            self.trail.look(r);
        }
        self.settle = None;
        true
    }

    /// The view's new size for an announced member with no attach asked for
    /// or on its way (the client's, or its share of a new layout): a RESIZE
    /// in place while this view leads the size ([`resizes_in_place`]), else
    /// a new attach at it, as activity.
    fn resize_to(&mut self, addr: &str, want: (u16, u16), record: Option<(u16, u16)>) {
        let pending = self.again.is_some() || self.attaching;
        if resizes_in_place(self.rect, self.actual, record, &self.trail, pending) {
            debug!(terminal = %addr, from = ?self.rect, to = ?want, "resizing in place");
            self.rect = want;
            self.actual = Some(want);
            if let Some(r) = record {
                self.trail.look(r);
            }
            self.trail.gave(want);
            let _ = self.cmds.send(Cmd::Resize(want));
        } else {
            self.rect = want;
            attach_again(addr, self, false);
        }
    }

    /// One look in [`Shared::sync`]: `want` is the member's wanted size in
    /// the catalog now, `record` hc-backend's record. A member not painted
    /// yet, or with an attach on its way, only takes the size (its paint is
    /// checked against it, [`Member::painted`]); any other follows a new size
    /// ([`Member::resize_to`]), then the core's own changes, by the edge
    /// ([`member_step`]) and the level ([`settle_step`]).
    fn follow(&mut self, addr: &str, want: (u16, u16), record: Option<(u16, u16)>, now: Instant) {
        if !self.announced || self.attaching {
            self.rect = want;
            self.settle = None;
            return;
        }
        if want != self.rect {
            self.resize_to(addr, want, record);
        } else if let Some(resumed) = member_step(self.rect, self.actual, &mut self.trail, record) {
            attach_again(addr, self, resumed);
        }
        let pending = self.again.is_some() || self.attaching;
        if let Some(resumed) = settle_step(&mut self.settle, now, self.rect, self.actual, record, pending) {
            debug!(terminal = %addr, actual = ?self.actual, ?record,
                "the record has differed from the client's grid for the settle time");
            attach_again(addr, self, resumed);
        }
    }
}

struct State {
    cols: u16,
    rows: u16,
    /// The client's size per terminal (native ids), kept until the terminal
    /// leaves the view.
    sizes: HashMap<String, (u16, u16)>,
    tab: Option<String>,
    /// Desired members in view order.
    order: Vec<String>,
    members: BTreeMap<String, Member>,
    /// Attaches are allowed (false between a reset and `connected`).
    connected: bool,
    /// hc-backend's session generation the members attach under.
    generation: u64,
    display: Option<Display>,
    /// Members spawned now come back after a lost connection.
    after_loss: bool,
    /// Membership last pushed in this connection.
    pushed: Option<Membership>,
    /// No attach to these before the instant.
    retry_at: HashMap<String, Instant>,
    /// Why each terminal's last attach ended (for `open` errors).
    last_exit: HashMap<String, Why>,
}

struct Shared {
    session: Arc<Session>,
    backend: hc_backend::Backend,
    target: ViewTarget,
    key: String,
    tx: ViewSender,
    st: Mutex<State>,
    stop: watch::Sender<bool>,
    /// Bumped whenever a member was announced or ended.
    progress: watch::Sender<u64>,
    exits: mpsc::UnboundedSender<Exit>,
    /// A member's `actual` changed outside [`Shared::sync`] (a first paint,
    /// the client's sizes): the view's loop compares the records again.
    look: tokio::sync::Notify,
    next_id: AtomicU64,
    repaints: AtomicU64,
}

/// What became of an attach's first paint ([`Shared::announce`]).
enum Paint {
    Shown,
    /// Drawn at a size the view no longer asks for: not shown.
    Stale,
    /// The member or the view is gone.
    Stopped,
}

enum Step {
    Ok,
    Lost,
    Gone(String),
}

fn membership(st: &State) -> Membership {
    Membership {
        tab: st.tab.clone(),
        members: st
            .order
            .iter()
            .filter_map(|t| {
                let m = st.members.get(t).filter(|m| m.announced)?;
                let (c, r) = m.actual.unwrap_or(m.rect);
                Some(ViewMember {
                    terminal: t.clone(),
                    cols: Some(c),
                    rows: Some(r),
                })
            })
            .collect(),
    }
}

fn size_of(v: &Value) -> Option<(u16, u16)> {
    Some((v["cols"].as_u64()? as u16, v["rows"].as_u64()? as u16))
}

/// Asks an announced member's task for a new attach (one at a time: a second
/// ask before it was taken only joins it).
fn attach_again(addr: &str, m: &mut Member, resumed: bool) {
    match &mut m.again {
        Some(r) => *r &= resumed,
        None => {
            debug!(terminal = %addr, rect = ?m.rect, resumed, "attaching again for a paint at the new size");
            m.again = Some(resumed);
            m.attaching = true;
            let _ = m.cmds.send(Cmd::Attach);
        }
    }
}

/// The client's sizes (`resize`). They are the view's from here, also while
/// it is reconnecting (refused then, but its members attach at them once
/// connected). A member whose wanted size changed takes it as
/// [`Member::resize_to`] says (in place, or a new attach); one not painted
/// yet or with an attach on its way only takes the size, which its paint is
/// checked against. Nothing waits for either: a RESIZE or an attach that
/// fails ends in a new attach, by the member itself.
fn take_sizes(
    st: &mut State,
    native: &NativeSnapshot,
    target: &ViewTarget,
    (cols, rows): (u16, u16),
    terminals: Vec<SizedTerminal>,
    record: impl Fn(&str) -> Option<(u16, u16)>,
) -> Result<(), InputRefused> {
    st.cols = cols;
    st.rows = rows;
    for t in terminals {
        st.sizes.insert(t.terminal, (t.cols, t.rows));
    }
    if !st.connected {
        return Err(InputRefused::new(RefusedReason::NotReady, "the view is reconnecting"));
    }
    let Desired::Members { members, .. } = desired(native, target, cols, rows) else {
        return Ok(());
    };
    for (t, want) in wanted(&members, &st.sizes) {
        let Some(m) = st.members.get_mut(&t) else {
            continue;
        };
        if !m.announced || m.attaching || m.rect == want {
            m.rect = want;
            continue;
        }
        m.resize_to(&t, want, record(&t));
    }
    Ok(())
}

/// Opens one view. See the module docs.
pub async fn open(
    session: Arc<Session>,
    req: ViewRequest,
    tx: ViewSender,
) -> Result<ViewHandle, ApiError> {
    let backend = session
        .backend()
        .ok_or_else(|| offline("herdr-core is not connected"))?;
    if backend.epoch().as_deref() != Some(req.epoch.as_str()) {
        return Err(stale("the herdr-core runtime epoch changed"));
    }
    let snap = backend.snapshot();
    if !snap.connected {
        return Err(offline("herdr-core is not connected"));
    }
    let display = display_of(&req.theme).map_err(invalid_theme)?;
    let (etx, erx) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared {
        session,
        backend,
        target: req.target.clone(),
        key: req.client_key.clone(),
        tx,
        st: Mutex::new(State {
            cols: req.cols,
            rows: req.rows,
            sizes: req
                .terminals
                .iter()
                .map(|t| (t.terminal.clone(), (t.cols, t.rows)))
                .collect(),
            tab: None,
            order: Vec::new(),
            members: BTreeMap::new(),
            connected: true,
            generation: snap.sessions,
            display: Some(display),
            after_loss: false,
            pushed: None,
            retry_at: HashMap::new(),
            last_exit: HashMap::new(),
        }),
        stop: watch::channel(false).0,
        progress: watch::channel(0).0,
        exits: etx,
        look: tokio::sync::Notify::new(),
        next_id: AtomicU64::new(1),
        repaints: AtomicU64::new(0),
    });
    match shared.sync() {
        Step::Ok => {}
        Step::Gone(msg) => {
            shared.release();
            return Err(stale(msg));
        }
        Step::Lost => {
            shared.release();
            return Err(offline("herdr-core is not connected"));
        }
    }
    let wanted: Vec<String> = shared.st.lock().unwrap().order.clone();
    tokio::spawn(shared.clone().run(erx));
    // Wait for every first member to show its first paint or to end.
    let mut progress = shared.progress.subscribe();
    let settled = |sh: &Shared| {
        let st = sh.st.lock().unwrap();
        wanted
            .iter()
            .all(|t| st.members.get(t).is_none_or(|m| m.announced) || st.last_exit.contains_key(t))
    };
    let deadline = Instant::now() + OPEN_WAIT;
    while !settled(&shared) && !shared.tx.is_closed() {
        if tokio::time::timeout_at(deadline, progress.changed())
            .await
            .is_err()
        {
            break;
        }
    }
    let (membership, failure) = {
        let st = shared.st.lock().unwrap();
        let m = membership(&st);
        let failure = match &shared.target {
            ViewTarget::Terminal(t) if !m.contains(t) => Some(match st.last_exit.get(t) {
                Some(Why::Ended(r)) => stale(format!("terminal {t} cannot be attached: {r}")),
                _ => offline(format!("terminal {t} did not paint in time")),
            }),
            _ => None,
        };
        (m, failure)
    };
    if let Some(e) = failure {
        shared.stop.send_replace(true);
        shared.release();
        return Err(e);
    }
    info!(session = %shared.session.name(), client = %shared.key, target = ?shared.target,
        members = membership.members.len(), "terminal view opened (stream)");
    Ok(ViewHandle {
        mode: ViewMode::Stream,
        membership,
        control: Box::new(CoreViewControl { shared }),
        // Hidden views are not offered (resizes and attaches here would
        // have to be silenced for one): the client closes them, as before.
        visibility: false,
        // Stream views: the client's emulator holds every line and its
        // wraps, and herdr-core has no selection read; the client copies.
        read_selection: false,
        terminal_sizes: true,
    })
}

impl Shared {
    fn bump(&self) {
        self.progress.send_modify(|n| *n += 1);
    }

    /// Pushes the membership when it changed.
    fn push_members(&self, st: &mut State) {
        let m = membership(st);
        if st.pushed.as_ref() != Some(&m) {
            debug!(members = ?m.members, "terminal view membership");
            let _ = self.tx.members(m.clone());
            st.pushed = Some(m);
        }
    }

    /// Aborts every member task (each attach is dropped, which detaches).
    fn release(&self) {
        let mut st = self.st.lock().unwrap();
        for (_, m) in std::mem::take(&mut st.members) {
            m.task.abort();
        }
    }

    fn native(&self, snap: &hc_backend::Snapshot) -> NativeSnapshot {
        self.session.native_of(snap)
    }

    /// Brings members in line with the catalog. Spawns attaches for new
    /// members, stops departed ones, follows a new wanted size (a terminal
    /// the client has not sized, on a layout change) and the core's own size
    /// changes ([`Member::follow`]).
    fn sync(self: &Arc<Self>) -> Step {
        let snap = self.backend.snapshot();
        let mut st = self.st.lock().unwrap();
        if !st.connected {
            return Step::Ok;
        }
        if !snap.connected || snap.sessions != st.generation {
            return Step::Lost;
        }
        let native = self.native(&snap);
        let (tab, list) = match desired(&native, &self.target, st.cols, st.rows) {
            Desired::Gone(msg) => return Step::Gone(msg),
            Desired::Members { tab, members } => (tab, wanted(&members, &st.sizes)),
        };
        st.tab = tab;
        st.order = list.iter().map(|(t, _)| t.clone()).collect();
        // A size is the view's only while its terminal is in the view: one
        // given for a terminal that is not (never joined, or left) is
        // forgotten; it takes its layout share if it joins later.
        let State { sizes, order, .. } = &mut *st;
        sizes.retain(|t, _| order.contains(t));
        let gone: Vec<String> = st
            .members
            .keys()
            .filter(|t| !st.order.contains(t))
            .cloned()
            .collect();
        for t in gone {
            if let Some(m) = st.members.remove(&t) {
                debug!(terminal = %t, "member left the view; detaching");
                m.task.abort();
            }
        }
        let now = Instant::now();
        for (t, want) in list {
            let record = snap.terminals.get(&t).map(|r| (r.cols, r.rows));
            match st.members.get_mut(&t) {
                Some(m) => m.follow(&t, want, record, now),
                None => {
                    if st.retry_at.get(&t).is_some_and(|at| *at > now) {
                        continue;
                    }
                    st.retry_at.remove(&t);
                    self.spawn_member(&mut st, &t, want, record);
                }
            }
        }
        self.push_members(&mut st);
        Step::Ok
    }

    /// A new member; `record` is hc-backend's record now, where its trail
    /// starts ([`Trail`]).
    fn spawn_member(
        self: &Arc<Self>,
        st: &mut State,
        addr: &str,
        rect: (u16, u16),
        record: Option<(u16, u16)>,
    ) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (ctx, crx) = mpsc::unbounded_channel();
        let task = tokio::spawn(self.clone().member(addr.to_owned(), id, crx));
        st.last_exit.remove(addr);
        st.members.insert(
            addr.to_owned(),
            Member {
                id,
                rect,
                announced: false,
                actual: None,
                trail: Trail::at(record),
                settle: None,
                cmds: ctx,
                resume: st.after_loss,
                again: None,
                attaching: false,
                task: task.abort_handle(),
            },
        );
    }

    /// A member's task ended on its own.
    fn exited(self: &Arc<Self>, e: Exit) -> Step {
        {
            let mut st = self.st.lock().unwrap();
            if st.members.get(&e.addr).is_none_or(|m| m.id != e.id) {
                return Step::Ok;
            }
            st.members.remove(&e.addr);
            st.last_exit.insert(e.addr.clone(), e.why.clone());
            if let Why::Ended(_) = &e.why {
                st.retry_at.insert(e.addr.clone(), Instant::now() + RETRY);
            }
            if st.connected {
                self.push_members(&mut st);
            }
        }
        self.bump();
        match e.why {
            Why::Lost => Step::Lost,
            Why::Ended(reason) => {
                debug!(terminal = %e.addr, %reason, "member stream ended");
                self.sync()
            }
            Why::Stopped => Step::Ok,
        }
    }

    async fn run(self: Arc<Self>, mut exits: mpsc::UnboundedReceiver<Exit>) {
        let mut changes = self.backend.changes();
        let mut stop = self.stop.subscribe();
        let far = || Instant::now() + Duration::from_secs(3600);
        loop {
            // The next retry, or the end of a member's settle time: nothing
            // is armed while every record agrees with its client's grid.
            let wake = {
                let st = self.st.lock().unwrap();
                let settles = st.members.values().filter_map(|m| m.settle.map(|s| s.at));
                st.retry_at.values().copied().chain(settles).min().unwrap_or_else(far)
            };
            let step = tokio::select! {
                _ = stop.changed() => break,
                _ = self.tx.closed() => break,
                r = changes.changed() => {
                    if r.is_err() { break; }
                    self.sync()
                }
                Some(e) = exits.recv() => self.exited(e),
                _ = self.look.notified() => self.sync(),
                _ = tokio::time::sleep_until(wake) => {
                    let now = Instant::now();
                    self.st.lock().unwrap().retry_at.retain(|_, at| *at > now);
                    self.sync()
                }
            };
            match step {
                Step::Ok => {}
                Step::Gone(msg) => {
                    info!(%msg, "terminal view target gone");
                    self.tx.close("target_gone", &msg);
                    break;
                }
                Step::Lost => match self.reconnect(&mut changes, &mut exits).await {
                    Ok(()) => {}
                    Err(Some((code, msg))) => {
                        info!(code, %msg, "terminal view closed after the connection was lost");
                        self.tx.close(code, &msg);
                        break;
                    }
                    Err(None) => break,
                },
            }
        }
        self.release();
        let s = self.tx.stats();
        info!(client = %self.key, target = ?self.target, fulls = s.fulls_pushed,
            stream_overflows = s.stream_overflows, appends_discarded = s.appends_discarded,
            repaints = self.repaints.load(Ordering::Relaxed),
            "terminal view released; every attach detached");
    }

    /// The connection is gone: `reset`, wait for a new hc-backend session,
    /// `connected`, attach the members again. `Err(None)`: the view was
    /// closed meanwhile.
    async fn reconnect(
        self: &Arc<Self>,
        changes: &mut watch::Receiver<u64>,
        exits: &mut mpsc::UnboundedReceiver<Exit>,
    ) -> Result<(), Option<(&'static str, String)>> {
        warn!(client = %self.key, target = ?self.target, "terminal view lost herdr-core; waiting for it");
        let mut lost = self.disconnect()?;
        let deadline = Instant::now() + RECONNECT_WINDOW;
        let mut stop = self.stop.subscribe();
        loop {
            while exits.try_recv().is_ok() {}
            let snap = self.backend.snapshot();
            if snap.connected && snap.sessions > lost && self.backend.client().is_ok() {
                {
                    let mut st = self.st.lock().unwrap();
                    st.generation = snap.sessions;
                    st.connected = true;
                    st.after_loss = true;
                }
                if self.tx.connected().is_err() {
                    return Err(None);
                }
                info!(client = %self.key, "terminal view: herdr-core is back; attaching again");
                let step = self.sync();
                self.st.lock().unwrap().after_loss = false;
                match step {
                    Step::Ok => return Ok(()),
                    Step::Gone(msg) => return Err(Some(("target_gone", msg))),
                    // Dropped again already: wait for the next session.
                    Step::Lost => lost = self.disconnect()?,
                }
                continue;
            }
            tokio::select! {
                r = changes.changed() => if r.is_err() { return Err(None) },
                _ = tokio::time::sleep_until(deadline) => {
                    return Err(Some(("runtime_offline", "herdr-core did not come back".into())));
                }
                _ = stop.changed() => return Err(None),
                _ = self.tx.closed() => return Err(None),
            }
        }
    }

    /// Detaches every member and pushes `reset`; returns the hc-backend
    /// session generation that was lost.
    fn disconnect(&self) -> Result<u64, Option<(&'static str, String)>> {
        let lost = {
            let mut st = self.st.lock().unwrap();
            st.connected = false;
            for (_, m) in std::mem::take(&mut st.members) {
                m.task.abort();
            }
            st.pushed = None;
            st.retry_at.clear();
            st.generation
        };
        self.bump();
        self.tx.reset("native_disconnected").map_err(|_| None)?;
        Ok(lost)
    }

    // -----------------------------------------------------------------------
    // Members

    async fn member(
        self: Arc<Self>,
        addr: String,
        id: u64,
        mut cmds: mpsc::UnboundedReceiver<Cmd>,
    ) {
        let why = self.member_run(&addr, id, &mut cmds).await;
        cmds.close();
        while let Ok(c) = cmds.try_recv() {
            c.refuse(InputRefused::new(
                RefusedReason::NotReady,
                "the terminal's stream ended",
            ));
        }
        let _ = self.exits.send(Exit { addr, id, why });
    }

    /// The member's task attaches again by itself (an overflow, a RESIZE that
    /// failed): record moves until its first paint are its own.
    fn reattaching(&self, addr: &str, id: u64) {
        let mut st = self.st.lock().unwrap();
        if let Some(m) = st.members.get_mut(addr).filter(|m| m.id == id) {
            m.attaching = true;
        }
    }

    /// Takes the member's asked-for new attach, if still asked for.
    fn take_again(&self, addr: &str, id: u64) -> Option<bool> {
        let mut st = self.st.lock().unwrap();
        st.members.get_mut(addr).filter(|m| m.id == id)?.take_again()
    }

    /// Whether this view asked for the size the terminal has: it is (as far
    /// as it can tell) the core's size leader for it.
    fn leads(&self, addr: &str, id: u64) -> bool {
        let st = self.st.lock().unwrap();
        st.members
            .get(addr)
            .filter(|m| m.id == id)
            .is_some_and(|m| m.actual == Some(m.rect))
    }

    async fn member_run(
        &self,
        addr: &str,
        id: u64,
        cmds: &mut mpsc::UnboundedReceiver<Cmd>,
    ) -> Why {
        let mut resumed = {
            let st = self.st.lock().unwrap();
            st.members
                .get(addr)
                .filter(|m| m.id == id)
                .is_some_and(|m| m.resume)
        };
        // The attach being replaced after an overflow: closed only once the
        // new one is in place, so the terminal never has no viewer in
        // between (the core would size it headless and back).
        let mut previous: Option<Attachment> = None;
        loop {
            let (rect, display) = {
                let mut st = self.st.lock().unwrap();
                let display = st.display.clone();
                match st.members.get_mut(addr).filter(|m| m.id == id) {
                    Some(m) => (m.asking(resumed), display),
                    None => return Why::Stopped,
                }
            };
            let opts = AttachOptions {
                resumed,
                display: display.clone(),
                history: PAINT_HISTORY,
                ..AttachOptions::new(rect.0, rect.1)
            };
            let mut att = match self.backend.attach(addr, opts).await {
                Ok(a) => a,
                Err(e) if e.code == ApiErrorCode::RuntimeOffline => return Why::Lost,
                Err(e) => {
                    let kind = hc_backend::error::backend_kind(&e).unwrap_or(e.code.as_str());
                    return Why::Ended(format!("{kind}: {}", e.message));
                }
            };
            if let Some(mut p) = previous.take() {
                p.close();
            }
            debug!(terminal = %addr, channel = att.channel, cols = rect.0, rows = rect.1, resumed,
                automatic_input = att.automatic_input, "attached");
            let size = paint_size(rect, resumed, size_of(&att.terminal));
            let paint = loop {
                match att.next().await {
                    Some(AttachItem::FirstPaint(p)) => break p,
                    Some(AttachItem::Closed(r)) => return why_closed(r),
                    None => return Why::Lost,
                    Some(_) => {}
                }
            };
            match self.announce(addr, id, size, paint, rect, display) {
                Paint::Shown => {}
                // Kept until the new attach is in place, as after an overflow.
                Paint::Stale => {
                    debug!(terminal = %addr, asked = ?rect,
                        "the size changed while attaching: attaching again at the new size");
                    previous = Some(att);
                    resumed = false;
                    continue;
                }
                Paint::Stopped => return Why::Stopped,
            }
            resumed = loop {
                tokio::select! {
                    item = att.next() => match item {
                        Some(AttachItem::Bytes(b)) => match forward(&self.tx, addr, &b) {
                            Fwd::Ok => {}
                            Fwd::Overflow => {
                                // The client fell behind and the channel dropped this
                                // terminal's backlog: attach again for a fresh paint.
                                let n = self.repaints.fetch_add(1, Ordering::Relaxed) + 1;
                                let resumed = !self.leads(addr, id);
                                info!(terminal = %addr, repaints = n,
                                    overflows = self.tx.stats().stream_overflows, resumed,
                                    "stream overflow: attaching again for a fresh paint");
                                self.reattaching(addr, id);
                                break resumed;
                            }
                            Fwd::Closed => return Why::Stopped,
                        },
                        Some(AttachItem::Closed(r)) => return why_closed(r),
                        None => return Why::Lost,
                        Some(_) => {}
                    },
                    c = cmds.recv() => match c {
                        // A new size, or the core's own: a paint at it (an ask
                        // an earlier attach already took is dropped).
                        Some(Cmd::Attach) => {
                            if let Some(r) = self.take_again(addr, id) {
                                break r;
                            }
                        }
                        // The client's size, in place: the core takes it with
                        // the RESIZE, the client's grid with the size change
                        // pushed after this member's earlier output.
                        Some(Cmd::Resize((c, r))) => match att.resize(c, r) {
                            Ok(()) => match self.tx.resized(addr, c, r) {
                                Ok(Appended::Queued) => {}
                                // Awaiting a fresh paint (which carries the size).
                                Ok(Appended::Overflow | Appended::Discarded) => {
                                    let resumed = !self.leads(addr, id);
                                    self.reattaching(addr, id);
                                    break resumed;
                                }
                                Err(_) => return Why::Stopped,
                            },
                            // A new attach at the size, as activity: its
                            // first paint brings the client the size.
                            Err(e) => {
                                debug!(terminal = %addr, error = %e.message,
                                    "resize failed; attaching again at the size");
                                self.reattaching(addr, id);
                                break false;
                            }
                        },
                        Some(c) => c.apply(&att),
                        None => return Why::Stopped,
                    },
                }
            };
            previous = Some(att);
        }
    }

    /// Records the attach's size and pushes membership, then the first paint
    /// (a `full` frame at that size: the client's grid changes here, in
    /// order with the bytes), unless the view's size for the member changed
    /// while the attach was being made (`asked` and `display` are what it
    /// was made with): then nothing is pushed ([`Member::painted`]). A theme
    /// that changed meanwhile follows right away. The view's loop compares
    /// the record again ([`settle_step`], woken here).
    fn announce(
        &self,
        addr: &str,
        id: u64,
        size: (u16, u16),
        paint: Vec<u8>,
        asked: (u16, u16),
        display: Option<Display>,
    ) -> Paint {
        let record = self
            .backend
            .snapshot()
            .terminals
            .get(addr)
            .map(|r| (r.cols, r.rows));
        let mut st = self.st.lock().unwrap();
        if !st.connected {
            return Paint::Stopped;
        }
        let Some(m) = st.members.get_mut(addr).filter(|m| m.id == id) else {
            return Paint::Stopped;
        };
        if !m.painted(asked, size, record) {
            return Paint::Stale;
        }
        self.look.notify_one();
        let cmds = m.cmds.clone();
        if let Some(d) = st.display.clone().filter(|d| Some(d) != display.as_ref()) {
            let _ = cmds.send(Cmd::Facts(d, None));
        }
        self.push_members(&mut st);
        let ok = self
            .tx
            .full(FullFrame {
                terminal: addr.to_owned(),
                data: paint,
                cols: Some(size.0),
                rows: Some(size.1),
                facts: FrameFacts::default(),
            })
            .is_ok();
        drop(st);
        self.bump();
        if ok {
            Paint::Shown
        } else {
            Paint::Stopped
        }
    }

    // -----------------------------------------------------------------------
    // Input

    async fn input(&self, input: ViewInput) -> Result<(), InputRefused> {
        let not_ready = || InputRefused::new(RefusedReason::NotReady, "the view is reconnecting");
        match input {
            ViewInput::Semantic { .. } => Err(InputRefused::new(
                RefusedReason::WrongMode,
                "herdr-core views are streams: send encoded bytes",
            )),
            // Not offered (the handle's `visibility` is false; the source
            // refuses it before it gets here): clients close hidden views.
            ViewInput::Visibility { .. } => Err(InputRefused::new(
                RefusedReason::Invalid,
                "herdr-core views do not stay connected while hidden",
            )),
            ViewInput::Bytes { terminal, data } => self.to_member(&terminal, false, data).await,
            ViewInput::Automatic { terminal, data } => self.to_member(&terminal, true, data).await,
            // The client's focused terminal needs nothing here: every member
            // is its own attachment with its own cursor.
            ViewInput::Focus { focused: f, .. } => {
                let senders = self.announced_senders().ok_or_else(not_ready)?;
                let mut waits = Vec::new();
                for s in senders {
                    let (tx, rx) = oneshot::channel();
                    if s.send(Cmd::Focus(f, tx)).is_ok() {
                        waits.push(rx);
                    }
                }
                gather(waits).await
            }
            // The client's sizes ([`take_sizes`]).
            ViewInput::Resize {
                cols,
                rows,
                terminals,
            } => {
                let snap = self.backend.snapshot();
                let native = self.native(&snap);
                let mut st = self.st.lock().unwrap();
                let record = |t: &str| snap.terminals.get(t).map(|r| (r.cols, r.rows));
                take_sizes(&mut st, &native, &self.target, (cols, rows), terminals, record)?;
                // Membership shows the sizes resized in place; the view's loop
                // compares their records again ([`settle_step`]).
                self.push_members(&mut st);
                self.look.notify_one();
                Ok(())
            }
            ViewInput::Theme(t) => {
                let d = display_of(&t)?;
                let senders = {
                    self.st.lock().unwrap().display = Some(d.clone());
                    self.announced_senders().ok_or_else(not_ready)?
                };
                let mut waits = Vec::new();
                for s in senders {
                    let (tx, rx) = oneshot::channel();
                    if s.send(Cmd::Facts(d.clone(), Some(tx))).is_ok() {
                        waits.push(rx);
                    }
                }
                gather(waits).await
            }
        }
    }

    fn announced_senders(&self) -> Option<Vec<mpsc::UnboundedSender<Cmd>>> {
        let st = self.st.lock().unwrap();
        if !st.connected {
            return None;
        }
        Some(
            st.members
                .values()
                .filter(|m| m.announced)
                .map(|m| m.cmds.clone())
                .collect(),
        )
    }

    async fn to_member(
        &self,
        terminal: &str,
        automatic: bool,
        data: Vec<u8>,
    ) -> Result<(), InputRefused> {
        let sender = {
            let st = self.st.lock().unwrap();
            if !st.connected {
                return Err(InputRefused::new(
                    RefusedReason::NotReady,
                    "the view is reconnecting",
                ));
            }
            match st.members.get(terminal) {
                None => {
                    return Err(InputRefused::new(
                        RefusedReason::TargetGone,
                        format!("terminal {terminal} is not in the view"),
                    ))
                }
                Some(m) if !m.announced => {
                    return Err(InputRefused::new(
                        RefusedReason::NotReady,
                        format!("terminal {terminal} is attaching"),
                    ))
                }
                Some(m) => m.cmds.clone(),
            }
        };
        let (tx, rx) = oneshot::channel();
        if sender
            .send(Cmd::Data {
                automatic,
                data,
                reply: tx,
            })
            .is_err()
        {
            return Err(InputRefused::new(
                RefusedReason::NotReady,
                "the terminal's stream ended",
            ));
        }
        gather(vec![rx]).await
    }
}

enum Fwd {
    Ok,
    Overflow,
    Closed,
}

/// Pushes a member's live bytes as `append`s, a repaint the core put into
/// the stream included (fed to the client's emulator as it is: it starts with CAN and redraws the whole screen).
fn forward(tx: &ViewSender, addr: &str, bytes: &[u8]) -> Fwd {
    match tx.append(addr, bytes) {
        Ok(Appended::Queued) => Fwd::Ok,
        Ok(Appended::Overflow | Appended::Discarded) => Fwd::Overflow,
        Err(_) => Fwd::Closed,
    }
}

fn why_closed(r: CloseReason) -> Why {
    match r {
        CloseReason::ConnectionLost => Why::Lost,
        CloseReason::Core { reason, .. } if reason.is_empty() => Why::Stopped,
        CloseReason::Core { reason, .. } => Why::Ended(reason),
    }
}

/// Waits for every reply; the first refusal wins. A dropped reply means the
/// member ended before writing anything.
async fn gather(
    waits: Vec<oneshot::Receiver<Result<(), InputRefused>>>,
) -> Result<(), InputRefused> {
    let mut out = Ok(());
    for w in waits {
        let r = w.await.unwrap_or_else(|_| {
            Err(InputRefused::new(
                RefusedReason::NotReady,
                "the terminal's stream ended",
            ))
        });
        if out.is_ok() {
            out = r;
        }
    }
    out
}

struct CoreViewControl {
    shared: Arc<Shared>,
}

impl ViewControl for CoreViewControl {
    fn input(&self, input: ViewInput) -> BoxFuture<'_, Result<(), InputRefused>> {
        Box::pin(self.shared.input(input))
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.shared.stop.send_replace(true);
            self.shared.tx.close("closed", "closed by the client");
            self.shared.release();
            info!(client = %self.shared.key, "terminal view closed");
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;
    use yahui_source::view::{view_channel, ViewItem, ViewLimits};
    use yahui_protocol::catalog::{
        Axis, Pane, PaneLayout, Tab, Terminal, TranscriptState, WriteGate,
    };

    fn term(id: &str, live: bool) -> Terminal {
        Terminal {
            id: id.into(),
            runtime_id: "".into(),
            lifecycle: if live {
                Lifecycle::Live
            } else {
                Lifecycle::Finished
            },
            parent_terminal_id: None,
            cwd: None,
            title: None,
            name: None,
            status: None,
            agent: None,
            active_conversation_id: None,
            chat_binding: yahui_protocol::agent::ChatBinding::unavailable(0.into(), "no_agent"),
            write_gate: WriteGate::Free,
            conversation_title: None,
            transcript_state: TranscriptState::Unsupported,
            capabilities: Vec::new(),
            busy: None,
            launch: None,
            muted: false,
            revision: 0.into(),
            extra: Map::new(),
        }
    }

    fn pane(id: &str, tab: &str, content: PaneContent) -> Pane {
        Pane {
            id: id.into(),
            runtime_id: "".into(),
            workspace_id: "w".into(),
            tab_id: tab.into(),
            title: None,
            content,
            revision: 0.into(),
            extra: Map::new(),
        }
    }

    fn tpane(id: &str, tab: &str, t: &str) -> Pane {
        pane(
            id,
            tab,
            PaneContent::Terminal {
                terminal_id: t.into(),
            },
        )
    }

    fn snapshot() -> NativeSnapshot {
        // Tab "a": p1 (t1) | (p2 (t2) / p3 (other)); p4 (t4, finished) floats
        // under p1 as a vertical split. Tab "b": empty. t5 unplaced.
        let layout = PaneLayout::split(
            Axis::Horizontal,
            0.5,
            PaneLayout::split(
                Axis::Vertical,
                0.5,
                PaneLayout::leaf("p1"),
                PaneLayout::leaf("p4"),
            ),
            PaneLayout::split(
                Axis::Vertical,
                0.5,
                PaneLayout::leaf("p2"),
                PaneLayout::leaf("p3"),
            ),
        );
        let tab = |id: &str, layout: Option<PaneLayout>, panes: &[&str]| Tab {
            id: id.into(),
            workspace_id: "w".into(),
            label: id.into(),
            order: 0,
            pane_ids: panes.iter().map(|p| (*p).into()).collect(),
            layout,
            zoomed_pane_id: None,
            muted: false,
            revision: 0.into(),
            extra: Map::new(),
        };
        NativeSnapshot {
            workspaces: vec![],
            tabs: vec![
                tab("a", Some(layout), &["p1", "p4", "p2", "p3"]),
                tab("b", None, &[]),
            ],
            panes: vec![
                tpane("p1", "a", "t1"),
                tpane("p4", "a", "t4"),
                tpane("p2", "a", "t2"),
                pane(
                    "p3",
                    "a",
                    PaneContent::Other {
                        r#type: "browser".into(),
                    },
                ),
            ],
            terminals: vec![
                term("t1", true),
                term("t2", true),
                term("t4", false),
                term("t5", true),
            ],
        }
    }

    #[test]
    fn tab_members_are_live_terminal_panes_in_layout_order() {
        let n = snapshot();
        let d = desired(&n, &ViewTarget::Tab("a".into()), 81, 25);
        assert_eq!(
            d,
            Desired::Members {
                tab: Some("a".into()),
                // 80 * 0.5 = 40 | 40; 24 * 0.5 = 12 / 12.
                members: vec![("t1".into(), (40, 12)), ("t2".into(), (40, 12))],
            }
        );
        assert_eq!(
            desired(&n, &ViewTarget::Tab("b".into()), 80, 24),
            Desired::Members {
                tab: Some("b".into()),
                members: vec![]
            },
            "an empty tab is a view without members"
        );
        assert!(matches!(
            desired(&n, &ViewTarget::Tab("zz".into()), 80, 24),
            Desired::Gone(_)
        ));
    }

    #[test]
    fn terminal_members_take_the_whole_size() {
        let n = snapshot();
        assert_eq!(
            desired(&n, &ViewTarget::Terminal("t2".into()), 100, 30),
            Desired::Members {
                tab: Some("a".into()),
                members: vec![("t2".into(), (100, 30))]
            }
        );
        assert_eq!(
            desired(&n, &ViewTarget::Terminal("t5".into()), 100, 30),
            Desired::Members {
                tab: None,
                members: vec![("t5".into(), (100, 30))]
            },
            "unplaced"
        );
        assert!(
            matches!(desired(&n, &ViewTarget::Terminal("t4".into()), 80, 24), Desired::Gone(m) if m.contains("finished"))
        );
        assert!(matches!(
            desired(&n, &ViewTarget::Terminal("t9".into()), 80, 24),
            Desired::Gone(_)
        ));
    }

    /// Tab "s": four columns from three "beside" splits (p1 | p2 | p3 | p4,
    /// halving each time), as a client may draw them stacked, one per row.
    fn columns(ratio: f64) -> NativeSnapshot {
        let layout = PaneLayout::split(
            Axis::Horizontal,
            ratio,
            PaneLayout::leaf("p1"),
            PaneLayout::split(
                Axis::Horizontal,
                0.5,
                PaneLayout::leaf("p2"),
                PaneLayout::split(Axis::Horizontal, 0.5, PaneLayout::leaf("p3"), PaneLayout::leaf("p4")),
            ),
        );
        let mut n = snapshot();
        n.tabs = vec![Tab {
            id: "s".into(),
            workspace_id: "w".into(),
            label: "s".into(),
            order: 0,
            pane_ids: ["p1", "p2", "p3", "p4"].into_iter().map(Into::into).collect(),
            layout: Some(layout),
            zoomed_pane_id: None,
            muted: false,
            revision: 0.into(),
            extra: Map::new(),
        }];
        n.panes = (1..=4).map(|i| tpane(&format!("p{i}"), "s", &format!("t{i}"))).collect();
        n.terminals = (1..=4).map(|i| term(&format!("t{i}"), true)).collect();
        n
    }

    fn members(n: &NativeSnapshot, cols: u16, rows: u16) -> Vec<(String, (u16, u16))> {
        match desired(n, &ViewTarget::Tab("s".into()), cols, rows) {
            Desired::Members { members, .. } => members,
            d => panic!("{d:?}"),
        }
    }

    fn sizes(list: &[(&str, (u16, u16))]) -> HashMap<String, (u16, u16)> {
        list.iter().map(|(t, s)| (t.to_string(), *s)).collect()
    }

    #[test]
    fn stacked_panes_get_their_plates_size() {
        let n = columns(0.5);
        // The layout at one tab size gives the last column a sliver.
        let layout = members(&n, 161, 11);
        assert_eq!(layout[3], ("t4".into(), (19, 11)), "{layout:?}");
        // Drawn one per row, each plate is 120 wide: the client's sizes win.
        let client = sizes(&[("t1", (120, 2)), ("t2", (120, 2)), ("t3", (120, 2)), ("t4", (120, 2))]);
        assert_eq!(
            wanted(&layout, &client),
            [("t1".into(), (120, 2)), ("t2".into(), (120, 2)), ("t3".into(), (120, 2)), ("t4".into(), (120, 2))]
        );
    }

    /// A layout change moves only the terminals the client did not size; one
    /// this view leads takes its new share in place (a size change in its
    /// stream), as the client's own new size would.
    #[tokio::test]
    async fn a_layout_change_moves_only_the_terminals_the_client_did_not_size() {
        let client = sizes(&[("t1", (120, 5)), ("t2", (120, 5))]);
        let before = wanted(&members(&columns(0.5), 161, 11), &client);
        let after = wanted(&members(&columns(0.3), 161, 11), &client);
        let now = Instant::now();
        for ((t, b), (_, a)) in before.iter().zip(&after) {
            let (mut m, mut cmds) = painted(*b);
            m.follow(t, *a, Some(*b), now);
            if client.contains_key(t) {
                assert_eq!(a, b, "{t} keeps the client's size");
                assert!(cmds.try_recv().is_err(), "{t}: the source sends no size of its own");
            } else {
                assert_ne!(a, b, "{t} follows the layout");
                assert!(
                    matches!(cmds.try_recv(), Ok(Cmd::Resize(s)) if s == *a),
                    "{t}: resized in place to its new share"
                );
            }
        }
    }

    #[test]
    fn a_new_member_takes_its_layout_share_until_the_client_sizes_it() {
        let n = columns(0.5);
        let client = sizes(&[("t1", (120, 2)), ("t2", (120, 2)), ("t3", (120, 2))]);
        let w = wanted(&members(&n, 161, 11), &client);
        assert_eq!(w[3], ("t4".into(), (19, 11)), "not sized yet: herdr-core's layout");
        let mut client = client;
        client.insert("t4".into(), (120, 2));
        let w2 = wanted(&members(&n, 161, 11), &client);
        assert_eq!(w2[3], ("t4".into(), (120, 2)));
    }

    /// The core's own size change (another viewer's) is a new attach, whose
    /// first paint (a `full` frame at the core's size) changes the client's
    /// grid in order with the bytes; never a size taken from the record alone.
    #[test]
    fn the_cores_own_size_change_comes_with_a_fresh_paint() {
        let (ours, theirs) = ((120, 5), (80, 24));
        let mut trail = Trail::at(Some(ours));
        // Nothing changed.
        assert_eq!(member_step(ours, Some(ours), &mut trail, Some(ours)), None);
        // Another viewer took the size: a paint at its size, without activity.
        assert_eq!(member_step(ours, Some(ours), &mut trail, Some(theirs)), Some(true));
        // That paint came (the client's grid and the record at its size): nothing more.
        assert_eq!(member_step(ours, Some(theirs), &mut trail, Some(theirs)), None);
        // The core gives the size back (this view typed, or the other left):
        // a paint at it, as activity, so closing the old attach keeps it.
        assert_eq!(member_step(ours, Some(theirs), &mut trail, Some(ours)), Some(false));
        // A record that has not caught up with the last paint yet.
        let mut trail = Trail::at(Some(theirs));
        assert_eq!(member_step(ours, Some(ours), &mut trail, Some(theirs)), None);
        assert_eq!(member_step(ours, Some(ours), &mut trail, Some(ours)), None);
        // No record: nothing to compare.
        assert_eq!(member_step(ours, Some(ours), &mut Trail::default(), None), None);
    }

    /// One look at an announced member's record, as [`Shared::sync`] makes
    /// it: the edge ([`member_step`]), then the level ([`settle_step`]).
    /// `pending`: an attach asked for or on its way before this look.
    fn look(
        rect: (u16, u16),
        actual: (u16, u16),
        trail: &mut Trail,
        armed: &mut Option<Settle>,
        record: (u16, u16),
        pending: bool,
        now: Instant,
    ) -> Option<bool> {
        if let Some(r) = member_step(rect, Some(actual), trail, Some(record)) {
            return Some(r);
        }
        settle_step(armed, now, rect, Some(actual), Some(record), pending)
    }

    /// The record before this view's attach is another viewer's size; the
    /// attach (activity) makes the core paint at ours, the other viewer types
    /// at once and the core goes back to its size; both moves reach the
    /// record before the view looks at it once. The record then shows what it
    /// showed before (a value of the trail), and only the level check sees
    /// the client's grid at ours while the core writes at theirs.
    #[test]
    fn a_size_change_whose_moves_were_never_seen_takes_an_attach() {
        let (ours, theirs) = ((120, 5), (80, 24));
        let t0 = Instant::now();
        // The first paint: at ours; the trail from the record before it.
        let (actual, mut trail, mut armed) = (ours, Trail(vec![theirs, ours]), None);
        // The edges alone never ask for an attach here.
        for _ in 0..3 {
            assert_eq!(member_step(ours, Some(actual), &mut trail, Some(theirs)), None);
        }
        assert_eq!(look(ours, actual, &mut trail, &mut armed, theirs, false, t0), None);
        let half = t0 + SETTLE / 2;
        assert_eq!(look(ours, actual, &mut trail, &mut armed, theirs, false, half), None);
        // After the settle time: a paint at the core's size, resumed (the
        // other viewer leads; this view does not take the size back).
        assert_eq!(look(ours, actual, &mut trail, &mut armed, theirs, false, t0 + SETTLE), Some(true));
        // A member the client gave no size for (`rect` is its layout share)
        // is the same. When the core is at `rect` (handed back to this view
        // before the first paint), the attach is activity.
        let (mut trail, mut armed) = (Trail::at(Some(ours)), None);
        assert_eq!(look(ours, theirs, &mut trail, &mut armed, ours, false, t0), None);
        assert_eq!(look(ours, theirs, &mut trail, &mut armed, ours, false, t0 + SETTLE), Some(false));
    }

    /// A record behind this view's own attach or RESIZE reaches the size of
    /// the client's grid within the settle time: no attach, and nothing stays
    /// armed. This includes a late value from before an attach, seen at its
    /// first paint, that would otherwise take a resumed attach whose old
    /// attach's leave hands the size to another viewer.
    #[test]
    fn a_record_that_catches_up_takes_no_attach() {
        let (old, new, theirs) = ((120, 5), (100, 5), (80, 24));
        let t0 = Instant::now();
        // After a resize in place: `actual` new, the record still old.
        let (mut trail, mut armed) = (Trail(vec![old, new]), None);
        assert_eq!(look(new, new, &mut trail, &mut armed, old, false, t0), None);
        assert!(armed.is_some());
        let soon = t0 + SETTLE / 5;
        assert_eq!(look(new, new, &mut trail, &mut armed, new, false, soon), None);
        assert_eq!(armed, None);
        assert_eq!(look(new, new, &mut trail, &mut armed, new, false, t0 + SETTLE * 3), None);
        // A first paint at ours with the record still at a value from before
        // the attach (another viewer's), which then reaches ours.
        let (mut trail, mut armed) = (Trail(vec![theirs, new]), None);
        assert_eq!(look(new, new, &mut trail, &mut armed, theirs, false, t0), None);
        assert_eq!(look(new, new, &mut trail, &mut armed, new, false, soon), None);
        assert_eq!(look(new, new, &mut trail, &mut armed, new, false, t0 + SETTLE * 3), None);
        assert_eq!(armed, None);
    }

    /// An attach asked for or on its way paints at the core's size: no
    /// deadline while it is, whatever the record shows, and a difference
    /// after its paint waits out a whole settle time again.
    #[test]
    fn no_settle_attach_while_an_attach_is_on_its_way() {
        let (ours, theirs) = ((120, 5), (80, 24));
        let t0 = Instant::now();
        let mut armed = None;
        assert_eq!(settle_step(&mut armed, t0, ours, Some(ours), Some(theirs), false), None);
        assert!(armed.is_some());
        assert_eq!(settle_step(&mut armed, t0 + SETTLE / 2, ours, Some(ours), Some(theirs), true), None);
        assert_eq!(armed, None);
        assert_eq!(settle_step(&mut armed, t0 + SETTLE * 2, ours, Some(ours), Some(theirs), true), None);
        let later = t0 + SETTLE * 2;
        assert_eq!(settle_step(&mut armed, later, ours, Some(ours), Some(theirs), false), None);
        assert_eq!(settle_step(&mut armed, later + SETTLE, ours, Some(ours), Some(theirs), false), Some(true));
        // Not painted yet, or no record: nothing to compare.
        assert_eq!(settle_step(&mut armed, later, ours, None, Some(theirs), false), None);
        assert_eq!(settle_step(&mut armed, later, ours, Some(ours), None, false), None);
        assert_eq!(armed, None);
    }

    /// A record that differs and stays takes one attach, not two: the
    /// deadline is spent when it asks, the attach is on its way from there,
    /// and its paint is at the record's size. A change of either value arms
    /// the deadline again.
    #[test]
    fn a_steady_difference_takes_one_attach() {
        let (ours, theirs, other) = ((120, 5), (80, 24), (90, 30));
        let t0 = Instant::now();
        let mut armed = None;
        assert_eq!(settle_step(&mut armed, t0, ours, Some(ours), Some(theirs), false), None);
        let at = t0 + SETTLE;
        assert_eq!(settle_step(&mut armed, at, ours, Some(ours), Some(theirs), false), Some(true));
        assert_eq!(armed, None);
        // The view asked (`attach_again`): pending until the paint.
        for n in 1..4 {
            assert_eq!(settle_step(&mut armed, at + SETTLE * n, ours, Some(ours), Some(theirs), true), None);
        }
        // Its paint is at the core's size: the record agrees.
        for n in 4..6 {
            assert_eq!(settle_step(&mut armed, at + SETTLE * n, ours, Some(theirs), Some(theirs), false), None);
        }
        assert_eq!(armed, None);
        // The record moves on while armed: armed again from that look.
        let mut armed = None;
        assert_eq!(settle_step(&mut armed, t0, ours, Some(ours), Some(theirs), false), None);
        let moved = t0 + SETTLE / 2;
        assert_eq!(settle_step(&mut armed, moved, ours, Some(ours), Some(other), false), None);
        assert_eq!(settle_step(&mut armed, t0 + SETTLE, ours, Some(ours), Some(other), false), None);
        assert_eq!(settle_step(&mut armed, moved + SETTLE, ours, Some(ours), Some(other), false), Some(true));
    }

    /// The view's new size is a RESIZE on the attach only while this view
    /// leads the size: its grid is at the size this view asked, the record
    /// agrees or lags behind this view's own sizes, and no new attach is
    /// asked for or on its way.
    #[test]
    fn a_resize_of_a_member_this_view_leads_is_in_place() {
        let (old, new, theirs) = ((120, 5), (100, 5), (80, 24));
        let at = |s| Trail::at(Some(s));
        assert!(resizes_in_place(old, Some(old), Some(old), &at(old), false));
        // Another viewer holds the size (its paint came): a new attach takes it back.
        assert!(!resizes_in_place(old, Some(theirs), Some(theirs), &at(theirs), false));
        // Another viewer took it and the paint at its size has not come yet.
        assert!(!resizes_in_place(old, Some(old), Some(theirs), &at(old), false));
        // An attach asked for or on its way (a size, an overflow, a failed RESIZE).
        assert!(!resizes_in_place(old, Some(old), Some(old), &at(old), true));
        // Not painted yet.
        assert!(!resizes_in_place(old, None, None, &Trail::default(), false));
        // A second resize before the record followed the first: the record
        // still shows the size before this view's RESIZE, in place again;
        // a size that is none of this view's is not.
        let mut trail = at(old);
        trail.gave(new);
        assert!(resizes_in_place(new, Some(new), Some(old), &trail, false));
        assert!(!resizes_in_place(new, Some(new), Some(theirs), &trail, false));
        // After the resize in place: the record still at the old size, then
        // at the new one, is not the core changing it; another viewer's size is.
        assert_eq!(member_step(new, Some(new), &mut trail.clone(), Some(old)), None);
        assert_eq!(member_step(new, Some(new), &mut trail.clone(), Some(theirs)), Some(true));
        assert_eq!(member_step(new, Some(new), &mut trail, Some(new)), None);
        // Once the record showed the new size, a size equal to the old one
        // (another viewer whose grid is that size) is a change too.
        assert_eq!(member_step(new, Some(new), &mut trail, Some(old)), Some(true));
    }

    /// A member that joined the view at `rect` and has not painted yet;
    /// hc-backend's record was `record` then.
    fn joining(rect: (u16, u16), record: Option<(u16, u16)>) -> (Member, mpsc::UnboundedReceiver<Cmd>) {
        let (mut m, rx) = painted(rect);
        m.announced = false;
        m.actual = None;
        m.trail = Trail::at(record);
        (m, rx)
    }

    /// A split as the view sees it in two steps: the catalog shows the new
    /// terminal right of the last pane (50 x 30 of a 101 x 30 view), then,
    /// once the document is written, below it (101 x 14); the core's size
    /// events for this view's attaches and RESIZEs come late. The new member
    /// is painted once, at the size it is shown at, and asks for no attach
    /// for a late size of its own; the member already in the view takes both
    /// moves in place.
    #[tokio::test]
    async fn a_member_placed_in_two_steps_is_painted_once() {
        let (headless, right, below) = ((200, 120), (50, 30), (101, 14));
        let now = Instant::now();
        let later = now + SETTLE * 3;
        let resizes = |cmds: &mut mpsc::UnboundedReceiver<Cmd>| {
            std::iter::from_fn(|| cmds.try_recv().ok())
                .map(|c| match c {
                    Cmd::Resize(s) => Ok(s),
                    _ => Err("not a RESIZE"),
                })
                .collect::<Vec<_>>()
        };

        // The document comes while the first attach is on its way.
        let (mut m, mut cmds) = joining(right, Some(headless));
        assert_eq!(m.asking(false), right);
        m.follow("t3", below, Some(headless), now);
        assert!(!m.painted(right, right, Some(headless)), "a paint at the old place is not shown");
        assert_eq!(m.asking(false), below);
        assert!(m.painted(below, below, Some(headless)));
        for record in [headless, right, below] {
            m.follow("t3", below, Some(record), now);
        }
        m.follow("t3", below, Some(below), later);
        assert!(resizes(&mut cmds).is_empty(), "no attach for the late sizes of its own attaches");
        assert_eq!(m.actual, Some(below));

        // The document comes after the first paint, before the core's size
        // event for the attach.
        let (mut m, mut cmds) = joining(right, Some(headless));
        assert_eq!(m.asking(false), right);
        assert!(m.painted(right, right, Some(headless)));
        for record in [headless, right, below] {
            m.follow("t3", below, Some(record), now);
        }
        m.follow("t3", below, Some(below), later);
        assert_eq!(resizes(&mut cmds), [Ok(below)], "a size change in its stream");
        assert_eq!(m.actual, Some(below));

        // The member already in the view: whole, left half, top half, its
        // record one step behind.
        let (whole, left, top) = ((101, 30), (50, 30), (101, 15));
        let (mut m, mut cmds) = painted(whole);
        m.follow("t1", left, Some(whole), now);
        m.follow("t1", top, Some(whole), now);
        for record in [left, top] {
            m.follow("t1", top, Some(record), now);
        }
        m.follow("t1", top, Some(top), later);
        assert_eq!(resizes(&mut cmds), [Ok(left), Ok(top)]);
        assert_eq!(m.actual, Some(top));
    }

    /// Both ends at the new size whatever was on its way to the client when
    /// it sent it: the client's grid is set only by the member's output, in
    /// the order the source pushed it (a `full` frame sets it to its size, a
    /// size change to its own), and the core takes the size with the RESIZE
    /// or with the new attach.
    #[test]
    fn a_full_frame_on_its_way_cannot_undo_a_resize() {
        let (old, new, theirs) = ((120, 5), (100, 5), (80, 24));
        let paint = |size: (u16, u16)| FullFrame {
            terminal: "t".into(),
            data: b"paint".to_vec(),
            cols: Some(size.0),
            rows: Some(size.1),
            facts: FrameFacts::default(),
        };
        let grid = |rx: &yahui_source::view::ViewEvents, mut g: (u16, u16)| {
            while let Some(i) = rx.pop() {
                match i {
                    ViewItem::Full(f) => g = (f.cols.unwrap(), f.rows.unwrap()),
                    ViewItem::Append { size: Some(s), .. } => g = s,
                    _ => {}
                }
            }
            g
        };
        // The client's resize, as the view handles it; the core's size after
        // it (a RESIZE and an attach that is activity both take the size).
        let resize = |tx: &ViewSender, rect, actual, record| {
            if resizes_in_place(rect, actual, record, &Trail::at(record), false) {
                assert_eq!(tx.resized("t", new.0, new.1).unwrap(), Appended::Queued);
            } else {
                // A new attach: its paint carries the size.
                tx.full(paint(new)).unwrap();
            }
            new
        };
        // A: an overflow's fresh paint at the old size is still on its way
        // when the client sends the new size; B: a joining member's first
        // paint is. Both: in place, the size change behind that paint.
        for _ in ["after an overflow", "a member that joined"] {
            let (tx, rx) = view_channel(ViewLimits::default(), Arc::new(tokio::sync::Notify::new()));
            tx.full(paint(old)).unwrap();
            let core = resize(&tx, old, Some(old), Some(old));
            assert_eq!((grid(&rx, (2, 2)), core), (new, new));
        }
        // Another viewer's size is on its way: a new attach, whose paint follows.
        let (tx, rx) = view_channel(ViewLimits::default(), Arc::new(tokio::sync::Notify::new()));
        tx.full(paint(theirs)).unwrap();
        let core = resize(&tx, old, Some(theirs), Some(theirs));
        assert_eq!((grid(&rx, (2, 2)), core), (new, new));
        // The core changes the size after a resize in place (another viewer):
        // the record moves to its size, a fresh paint at it follows.
        assert_eq!(member_step(new, Some(new), &mut Trail(vec![old, new]), Some(theirs)), Some(true));
    }

    fn state(connected: bool) -> State {
        State {
            cols: 161,
            rows: 11,
            sizes: HashMap::new(),
            tab: None,
            order: Vec::new(),
            members: BTreeMap::new(),
            connected,
            generation: 1,
            display: None,
            after_loss: false,
            pushed: None,
            retry_at: HashMap::new(),
            last_exit: HashMap::new(),
        }
    }

    /// An announced member painted at `size`; the receiver is what its task
    /// would take (the task is a stand-in).
    fn painted(size: (u16, u16)) -> (Member, mpsc::UnboundedReceiver<Cmd>) {
        let (cmds, rx) = mpsc::unbounded_channel();
        let m = Member {
            id: 1,
            rect: size,
            announced: true,
            actual: Some(size),
            trail: Trail::at(Some(size)),
            settle: None,
            resume: false,
            again: None,
            attaching: false,
            cmds,
            task: tokio::spawn(async {}).abort_handle(),
        };
        (m, rx)
    }

    fn sized(t: &str, (cols, rows): (u16, u16)) -> Vec<SizedTerminal> {
        vec![SizedTerminal { terminal: t.into(), cols, rows }]
    }

    /// A resize while the view is reconnecting is refused, but the sizes are
    /// the view's: the members attach at them once it is connected again.
    #[test]
    fn a_resize_while_reconnecting_is_kept_for_the_new_attaches() {
        let n = columns(0.5);
        let mut st = state(false);
        let tab = ViewTarget::Tab("s".into());
        let r = take_sizes(&mut st, &n, &tab, (100, 20), sized("t1", (120, 5)), |_| None);
        assert_eq!(r.unwrap_err().reason, RefusedReason::NotReady);
        assert_eq!((st.cols, st.rows), (100, 20));
        assert_eq!(st.sizes.get("t1"), Some(&(120, 5)));
        let w = wanted(&members(&n, st.cols, st.rows), &st.sizes);
        assert_eq!(w[0], ("t1".into(), (120, 5)));
    }

    /// A repaint the core puts into a stream (a viewer that fell behind, a
    /// scrollback read) reaches the client as the bytes it is, in order,
    /// never as a `full` frame: the client's emulator, like the official
    /// app's, takes it on top of what it has and keeps its history.
    #[tokio::test]
    async fn a_repaint_in_the_stream_stays_bytes() {
        let (tx, rx) = view_channel(ViewLimits::default(), Arc::new(tokio::sync::Notify::new()));
        let stream = b"tail\x18\x1b[!p\x1b[H\x1b[2Jscreen".to_vec();
        assert!(matches!(forward(&tx, "t1", &stream), Fwd::Ok));
        match rx.pop() {
            Some(ViewItem::Append { data, size: None, .. }) => assert_eq!(data, stream),
            i => panic!("{i:?}"),
        }
        assert!(rx.pop().is_none());
    }

    /// An ask made while an attach was on its way is taken after that
    /// attach's announcement cleared `attaching`: the attach it starts is on
    /// its way too, so the client's next size is no RESIZE on the attach
    /// about to be replaced. The size is the view's, and the paint on its way
    /// is checked against it: not shown, and the next attach asks for it.
    #[tokio::test]
    async fn a_queued_attach_is_on_its_way_once_taken() {
        let (ours, new) = ((120, 5), (100, 5));
        let (mut m, mut cmds) = painted(ours);
        m.again = Some(false);
        assert_eq!(m.take_again(), Some(false));
        assert!(m.attaching);
        let mut st = state(true);
        st.members.insert("t1".into(), m);
        let tab = ViewTarget::Tab("s".into());
        take_sizes(&mut st, &columns(0.5), &tab, (161, 11), sized("t1", new), |_| Some(ours)).unwrap();
        assert!(cmds.try_recv().is_err());
        let m = st.members.get_mut("t1").unwrap();
        assert!(!m.painted(ours, ours, Some(ours)));
        assert_eq!(m.asking(false), new);
        assert!(m.painted(new, new, Some(ours)));
        assert_eq!(m.actual, Some(new));
        // Nothing asked: nothing taken, nothing on its way.
        let (mut m, _cmds) = painted(ours);
        assert_eq!(m.take_again(), None);
        assert!(!m.attaching);
    }

    /// The full frame carries the size its paint was drawn at: an attach that is activity is
    /// painted at the size asked even when the reply's record, read after the paint, shows the
    /// size another viewer took in between; a resumed attach takes the core's record.
    #[test]
    fn a_first_paint_is_at_the_size_it_was_drawn_at() {
        let (asked, theirs) = ((120, 5), (80, 24));
        assert_eq!(paint_size(asked, false, Some(theirs)), asked);
        assert_eq!(paint_size(asked, false, None), asked);
        assert_eq!(paint_size(asked, true, Some(theirs)), theirs);
        assert_eq!(paint_size(asked, true, None), asked);
    }

    #[test]
    fn themes_become_display_facts() {
        let t = Theme {
            appearance: "dark".into(),
            foreground: "#FFFFFF".into(),
            background: "#101010".into(),
            palette: vec!["#000000".into()],
        };
        let d = display_of(&t).unwrap();
        assert_eq!(
            (d.fg.as_deref(), d.bg.as_deref()),
            (Some("#ffffff"), Some("#101010"))
        );
        assert_eq!((d.cursor, d.cell), (None, None));
        let mut bad = t.clone();
        bad.palette.push("red".into());
        assert_eq!(display_of(&bad).unwrap_err().reason, RefusedReason::Invalid);
        bad.palette.clear();
        bad.background = "#12345".into();
        assert!(display_of(&bad).is_err());
    }
}
