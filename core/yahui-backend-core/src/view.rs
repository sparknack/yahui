//! Terminal views on herdr-core: **stream mode** (architecture §11.2–11.4,
//! 02.05 "终端是原始字节流"). The core sends each viewer the program's raw
//! output and never encodes keys, so a view hands the client's emulator the
//! bytes and forwards the bytes it encodes.
//!
//! # Members and geometry
//!
//! A view of a **tab** holds the tab's tiled panes whose terminal is live,
//! in the published layout's leaf order; each gets its own core attach
//! (`terminal.attach`, interactive) sized by [`crate::geometry`] from the
//! published layout and the view's `cols`/`rows`. A view of a **terminal**
//! (placed or not) is one attach at the view's size; its membership names
//! the tab it is placed in, if any. Nothing is attached before a client
//! opens a view; closing it detaches everything it attached.
//!
//! A member is announced (membership, then its `full` frame) once its attach
//! delivered the first paint. Membership sizes are the terminal's actual
//! size as the core reports it: the attach reply, then the core's `size`
//! events. Size is the core's rule ("the last active viewer sets the size":
//! it attached, typed, resized or gained focus; viewers.rs `apply_size`), so
//! a second viewer elsewhere can change it; the view then publishes the new
//! size and does not fight it.
//!
//! # Output
//!
//! The first paint is a `full` frame (at most one 16 KiB core frame; a
//! longer paint continues as `append`), the following bytes are `append`s in
//! order. A repaint the core puts into the stream (it starts with
//! [`crate::paint::REPAINT_MARK`]) is cut out as a new `full`.
//!
//! When the view channel overflows (the client is too slow), it drops the
//! terminal's backlog and wants a `full`: the member attaches again (and
//! only then detaches the old attach, so the terminal always has a viewer),
//! and the new attach's first paint is that `full`. That is the
//! core's documented way to get a paint on demand (an attach "queues the
//! first paint, then every live byte follows in order", viewers.rs:69); the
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
//! member's attach; `resize` → new geometry and RESIZE on every attach whose
//! size changed; `theme` → FACTS (`fg`/`bg`; also sent with every later
//! attach); `semantic` → refused (wrong mode). Input waits while a member
//! re-attaches after an overflow; it is never replayed after a lost
//! connection.
//!
//! # Lost connection and core restarts
//!
//! When hc-backend's connection drops (or the core restarts), every attach
//! closes: `reset`, then once hc-backend is connected again (a new session
//! generation) `connected`, the membership and new `full` frames as the
//! members attach again, with `resumed: true` as the core's own relay does
//! after a dropped line (remote/viewers.rs:37), so a viewer that stayed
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
    Appended, FrameFacts, FullFrame, InputRefused, Membership, RefusedReason, ViewControl,
    ViewHandle, ViewInput, ViewMember, ViewRequest, ViewSender, ViewTarget,
};

use crate::geometry::layout_rects;
use crate::paint::{PaintScanner, Piece};
use crate::session::Session;

/// How long a view whose connection was lost waits for herdr-core.
pub const RECONNECT_WINDOW: Duration = Duration::from_secs(60);
/// How long opening a view waits for its members' first paints.
const OPEN_WAIT: Duration = Duration::from_secs(10);
/// Before attaching again to a terminal whose attach ended or failed.
const RETRY: Duration = Duration::from_millis(300);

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
    Resize(u16, u16, Option<Reply>),
    Facts(Display, Option<Reply>),
}

impl Cmd {
    fn refuse(self, r: InputRefused) {
        let reply = match self {
            Cmd::Data { reply, .. } | Cmd::Focus(_, reply) => Some(reply),
            Cmd::Facts(_, reply) => reply,
            Cmd::Resize(_, _, reply) => reply,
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
            Cmd::Resize(c, r, reply) => (att.resize(c, r), reply),
            Cmd::Facts(d, reply) => (att.facts(&d), reply),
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
    /// The size this view asks for.
    rect: (u16, u16),
    /// Its first paint was pushed in the current connection.
    announced: bool,
    /// The terminal's actual size as last reported by the core.
    actual: Option<(u16, u16)>,
    /// The size hc-backend's terminal record showed when `actual` was last
    /// set; a later different record size is a change by the core.
    seen: Option<(u16, u16)>,
    /// Attach with `resumed: true` (back after a lost connection).
    resume: bool,
    /// The size last asked of the core for this member (attach or RESIZE).
    sent: Option<(u16, u16)>,
    cmds: mpsc::UnboundedSender<Cmd>,
    task: tokio::task::AbortHandle,
}

struct State {
    cols: u16,
    rows: u16,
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
    next_id: AtomicU64,
    repaints: AtomicU64,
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
            tab: None,
            order: Vec::new(),
            members: BTreeMap::new(),
            connected: true,
            generation: snap.sessions,
            display: None,
            after_loss: false,
            pushed: None,
            retry_at: HashMap::new(),
            last_exit: HashMap::new(),
        }),
        stop: watch::channel(false).0,
        progress: watch::channel(0).0,
        exits: etx,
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
    /// members, stops departed ones, resizes on layout changes, takes size
    /// changes from the core.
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
            Desired::Members { tab, members } => (tab, members),
        };
        st.tab = tab;
        st.order = list.iter().map(|(t, _)| t.clone()).collect();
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
        for (t, rect) in list {
            let record = snap.terminals.get(&t).map(|r| (r.cols, r.rows));
            match st.members.get_mut(&t) {
                Some(m) => {
                    m.rect = rect;
                    if m.announced && m.sent != Some(rect) {
                        m.sent = Some(rect);
                        let _ = m.cmds.send(Cmd::Resize(rect.0, rect.1, None));
                    }
                    if m.announced && record.is_some() && record != m.seen {
                        m.seen = record;
                        m.actual = record;
                    }
                }
                None => {
                    if st.retry_at.get(&t).is_some_and(|at| *at > now) {
                        continue;
                    }
                    st.retry_at.remove(&t);
                    self.spawn_member(&mut st, &t, rect);
                }
            }
        }
        self.push_members(&mut st);
        Step::Ok
    }

    fn spawn_member(self: &Arc<Self>, st: &mut State, addr: &str, rect: (u16, u16)) {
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
                seen: None,
                cmds: ctx,
                resume: st.after_loss,
                sent: None,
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
            let retry = {
                let st = self.st.lock().unwrap();
                st.retry_at.values().min().copied().unwrap_or_else(far)
            };
            let step = tokio::select! {
                _ = stop.changed() => break,
                _ = self.tx.closed() => break,
                r = changes.changed() => {
                    if r.is_err() { break; }
                    self.sync()
                }
                Some(e) = exits.recv() => self.exited(e),
                _ = tokio::time::sleep_until(retry) => {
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
                let st = self.st.lock().unwrap();
                match st.members.get(addr).filter(|m| m.id == id) {
                    Some(m) => (m.rect, st.display.clone()),
                    None => return Why::Stopped,
                }
            };
            let opts = AttachOptions {
                resumed,
                display: display.clone(),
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
            let size = size_of(&att.terminal).unwrap_or(rect);
            let paint = loop {
                match att.next().await {
                    Some(AttachItem::FirstPaint(p)) => break p,
                    Some(AttachItem::Closed(r)) => return why_closed(r),
                    None => return Why::Lost,
                    Some(_) => {}
                }
            };
            if !self.announce(addr, id, size, paint, rect, display) {
                return Why::Stopped;
            }
            let mut scan = PaintScanner::default();
            loop {
                tokio::select! {
                    item = att.next() => match item {
                        Some(AttachItem::Bytes(b)) => match self.forward(addr, id, &mut scan, &b) {
                            Fwd::Ok => {}
                            Fwd::Overflow => break,
                            Fwd::Closed => return Why::Stopped,
                        },
                        Some(AttachItem::Closed(r)) => return why_closed(r),
                        None => return Why::Lost,
                        Some(_) => {}
                    },
                    c = cmds.recv() => match c {
                        Some(c) => c.apply(&att),
                        None => return Why::Stopped,
                    },
                }
            }
            // The client fell behind and the channel dropped this terminal's
            // backlog: attach again for a fresh first paint.
            let n = self.repaints.fetch_add(1, Ordering::Relaxed) + 1;
            resumed = !self.leads(addr, id);
            info!(terminal = %addr, repaints = n, overflows = self.tx.stats().stream_overflows,
                resumed, "stream overflow: attaching again for a fresh paint");
            previous = Some(att);
        }
    }

    /// Records the attach's size and pushes membership, then the first paint.
    /// A size or theme that changed while the attach was being made (`asked`
    /// and `display` are what it was made with) follows right away.
    fn announce(
        &self,
        addr: &str,
        id: u64,
        size: (u16, u16),
        paint: Vec<u8>,
        asked: (u16, u16),
        display: Option<Display>,
    ) -> bool {
        let seen = self
            .backend
            .snapshot()
            .terminals
            .get(addr)
            .map(|r| (r.cols, r.rows));
        let mut st = self.st.lock().unwrap();
        if !st.connected {
            return false;
        }
        let Some(m) = st.members.get_mut(addr).filter(|m| m.id == id) else {
            return false;
        };
        m.announced = true;
        m.actual = Some(size);
        m.seen = seen;
        m.sent = Some(asked);
        if m.rect != asked {
            m.sent = Some(m.rect);
            let _ = m.cmds.send(Cmd::Resize(m.rect.0, m.rect.1, None));
        }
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
        ok
    }

    fn forward(&self, addr: &str, id: u64, scan: &mut PaintScanner, bytes: &[u8]) -> Fwd {
        for piece in scan.split(bytes) {
            match piece {
                Piece::Append(d) => match self.tx.append(addr, &d) {
                    Ok(Appended::Queued) => {}
                    Ok(Appended::Overflow | Appended::Discarded) => return Fwd::Overflow,
                    Err(_) => return Fwd::Closed,
                },
                Piece::Full(d) => {
                    let size = {
                        let st = self.st.lock().unwrap();
                        st.members
                            .get(addr)
                            .filter(|m| m.id == id)
                            .and_then(|m| m.actual.or(Some(m.rect)))
                    };
                    debug!(terminal = %addr, bytes = d.len(), "repaint in the stream");
                    let frame = FullFrame {
                        terminal: addr.to_owned(),
                        data: d,
                        cols: size.map(|s| s.0),
                        rows: size.map(|s| s.1),
                        facts: FrameFacts::default(),
                    };
                    if self.tx.full(frame).is_err() {
                        return Fwd::Closed;
                    }
                }
            }
        }
        Fwd::Ok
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
            ViewInput::Resize { cols, rows } => {
                let snap = self.backend.snapshot();
                let native = self.native(&snap);
                let mut waits = Vec::new();
                {
                    let mut st = self.st.lock().unwrap();
                    if !st.connected {
                        return Err(not_ready());
                    }
                    st.cols = cols;
                    st.rows = rows;
                    if let Desired::Members { members, .. } =
                        desired(&native, &self.target, cols, rows)
                    {
                        for (t, rect) in members {
                            if let Some(m) = st.members.get_mut(&t) {
                                m.rect = rect;
                                if m.announced {
                                    m.sent = Some(rect);
                                    let (tx, rx) = oneshot::channel();
                                    if m.cmds.send(Cmd::Resize(rect.0, rect.1, Some(tx))).is_ok() {
                                        waits.push(rx);
                                    }
                                }
                            }
                        }
                    }
                }
                gather(waits).await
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
            status: None,
            agent: None,
            active_conversation_id: None,
            chat_binding: yahui_protocol::agent::ChatBinding::unavailable(0.into(), "no_agent"),
            write_gate: WriteGate::Free,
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
