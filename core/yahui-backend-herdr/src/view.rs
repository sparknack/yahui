//! Terminal views over Herdr's ClientShell (architecture §11.2–11.4):
//! rendered mode, one native connection per view.
//!
//! Open: a fresh `session.snapshot` resolves the target (a tab; or the tab
//! holding a terminal, filtered to it) and proves the server has a
//! workspace (a ClientShell connection to an empty server makes Herdr
//! create one, so it is never opened then). Then, as the official client:
//! connect with the viewport size and surface interest on, select the tab
//! with the endpoint `tab.focus`, and wait until this client's snapshot
//! focuses that tab and a surface of at least that projection revision
//! arrived. Opening a view therefore makes this connection the tab's
//! geometry controller and moves Herdr's active tab (Herdr's rule).
//!
//! Panes ↔ terminals: the surface is keyed by pane; the catalog's
//! terminals by Herdr `terminal_id`. The map comes from the JSON API and is
//! re-read whenever the surface shows a pane it does not know. Membership is
//! the surface's panes (in surface order) with their inner-rect size; a
//! change is pushed as a membership update. Frames are herdr-client's
//! per-pane latest frames (complete ANSI repaints cropped to each pane's
//! inner rect), pushed as `full` frames of the pane's terminal.
//!
//! A terminal view follows its terminal: if the terminal's pane moves to
//! another tab, the view selects that tab; if it is gone, the view closes
//! with `target_gone`. A tab view whose tab is gone closes the same way.
//!
//! Native connection lost (server stop/restart, I/O error): `reset`, then
//! reconnect with backoff for up to [`RECONNECT_WINDOW`]; once the server
//! answers and still has the target, a new connection, `connected`, the
//! membership and fresh full frames; if the target is gone (after
//! [`GONE_GRACE`], covering Herdr's restore) the view closes with
//! `target_gone`, and with `runtime_offline` when the window passes. No
//! input is replayed: input is refused (`native_not_ready`) while
//! disconnected. The theme is state, not input (below).
//!
//! Theme: Herdr keeps a host theme per connection and colours every pane
//! with the one of its foreground connection. A foreground connection
//! without one leaves the panes with the colours applied last, another
//! client's, and Herdr then draws them as explicit colours to every client
//! (a light view turns dark after a dark terminal attached and left). The
//! view has the client's theme from the open on (a `theme` input replaces
//! it) and sends it on every connection it makes, before `tab.focus` makes
//! that connection foreground.
//!
//! First member: Herdr's first surface of the tab often arrives after
//! `open` returned (the open result then has no tab and no member). The pump
//! watches the connection before its first sync, so a surface that arrived
//! in between is never missed. A (re)connected view with no member after
//! [`FIRST_MEMBER_NUDGE`] re-sends surface interest (Herdr answers with a
//! full surface); after [`FIRST_MEMBER_WAIT`] it closes with
//! `native_no_surface`. A view never stays open and silent.
//!
//! Hidden views (`visibility`): hidden, the view keeps its
//! connection, its surface interest and its place as Herdr's client of the
//! tab, and keeps pushing frames and membership (at whatever geometry the
//! tab's controller gives it), but sends Herdr nothing that claims or moves
//! anything: no input, resize, focus gained, surface request, `tab.focus`
//! or `pane.focus`; hiding sends only `ClientShellFocus {focused: false}`
//! (when it had said focused), as the official client does when its window
//! loses focus, and turns herdr-client's automatic resync off. So it stays
//! the tab's geometry controller at its size until another client takes the
//! tab, and then never takes it back while hidden. What would need a claim
//! ends a hidden view instead (`hidden_view_moved`: Herdr moved it off its
//! tab; `hidden_view_lost`: its connection dropped). Shown again, it becomes
//! the active client as opening does: a resize asked for while hidden,
//! surface interest re-sent (a full repaint; foreground), then
//! `tab.focus` (the tab's geometry, Herdr's active tab).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use herdr_client::wire::api::schema::{
    Method, PaneSelectionReadParams, PaneTextPoint, ResponseResult, SessionSnapshot,
};
use herdr_client::wire::{
    ClientHostAppearance, ClientHostColor, ClientHostDefaultColorKind, ClientHostThemeUpdate,
    ClientKeyCode, ClientKeyKind, ClientMessage, ClientMouseButton, ClientMouseKind,
    ClientMousePosition, ClientPaneInputEvent, NotifyKind,
};
use herdr_client::{CloseReason, PaneFrame, ShellConnection, ShellError, ShellEvent, ShellOptions};
use tokio::sync::watch;
use tracing::{debug, info, warn};
use yahui_protocol::terminal::{
    CellPoint, CursorFacts, InputEvent, KeyPhase, MouseAction, Theme, ViewMode,
};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};
use yahui_source::backend::BoxFuture;
use yahui_source::view::{
    invalid_theme, selection_unavailable, Effect, FrameFacts, FullFrame, InputRefused, Membership,
    RefusedReason, SelectionRead, ViewControl, ViewHandle, ViewInput, ViewMember, ViewRequest,
    ViewSender, ViewTarget,
};

use crate::session::Session;

/// How long a disconnected view keeps trying to reconnect.
pub const RECONNECT_WINDOW: Duration = Duration::from_secs(60);
/// How long a reachable server may lack the target before the view closes
/// (Herdr restores its session right after a restart).
pub const GONE_GRACE: Duration = Duration::from_secs(3);
const WAIT: Duration = Duration::from_secs(10);
/// A (re)connected view without a member re-sends surface interest after
/// this long, and ends with `native_no_surface` after [`FIRST_MEMBER_WAIT`].
#[cfg(not(test))]
const FIRST_MEMBER_NUDGE: Duration = Duration::from_secs(3);
#[cfg(not(test))]
pub const FIRST_MEMBER_WAIT: Duration = Duration::from_secs(10);
#[cfg(test)]
const FIRST_MEMBER_NUDGE: Duration = Duration::from_millis(300);
#[cfg(test)]
pub const FIRST_MEMBER_WAIT: Duration = Duration::from_millis(1500);

fn stale(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::TargetStale, msg, Retry::AfterResync)
}

fn offline(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::RuntimeOffline, msg, Retry::Safe)
}

/// Herdr's endpoint method that reads the text of a selection (soft wraps
/// joined), offered when the ClientShell welcome lists it.
pub const SELECTION_READ: &str = "pane.selection.read";

fn offers_selection_read(conn: &ShellConnection) -> bool {
    conn.welcome().methods.iter().any(|m| m == SELECTION_READ)
}

fn content_stale(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::ContentStale, msg, Retry::Never)
}

/// The tab that shows `target` in `snap`.
fn resolve(snap: &SessionSnapshot, target: &ViewTarget) -> Option<String> {
    match target {
        ViewTarget::Tab(t) => snap.tabs.iter().any(|x| &x.tab_id == t).then(|| t.clone()),
        ViewTarget::Terminal(term) => snap
            .panes
            .iter()
            .find(|p| &p.terminal_id == term)
            .map(|p| p.tab_id.clone()),
    }
}

fn terminals_of(snap: &SessionSnapshot) -> HashMap<String, String> {
    snap.panes
        .iter()
        .map(|p| (p.pane_id.clone(), p.terminal_id.clone()))
        .collect()
}

#[derive(Default)]
struct State {
    conn: Option<Arc<ShellConnection>>,
    /// The tab this view shows (native).
    tab: String,
    /// Frames count only from surfaces of at least this projection revision
    /// (the one at which this client's snapshot focused `tab`).
    min_projection: u64,
    /// Pane → terminal (from the JSON API).
    term_of: HashMap<String, String>,
    /// Terminal → pane, for the current members.
    pane_of: HashMap<String, String>,
    /// Membership last pushed (or reported at open).
    members: Option<Membership>,
    cols: u16,
    rows: u16,
    /// Terminal → whether its program reports the mouse, as last told to the
    /// client (an `InputMode` effect; again after every (re)connection).
    mouse: HashMap<String, bool>,
    /// The client hid the view (`visibility`): nothing is sent to Herdr.
    hidden: bool,
    /// `ClientShellFocus {focused: true}` was the last focus sent.
    focused: bool,
    /// A resize arrived while hidden: sent when shown.
    resize_pending: bool,
    /// The client's theme (the open's, then the latest `theme` input), as
    /// Herdr's host-theme updates: sent on every connection of the view
    /// (see [`Shared::connect`]).
    theme: Vec<ClientHostThemeUpdate>,
}

struct Shared {
    session: Arc<Session>,
    target: ViewTarget,
    key: String,
    tx: ViewSender,
    st: Mutex<State>,
    stop: watch::Sender<bool>,
}

/// A connected native connection and what it shows.
struct Connected {
    conn: Arc<ShellConnection>,
    tab: String,
    min_projection: u64,
    term_of: HashMap<String, String>,
}

/// Opens one view: a new ClientShell connection.
pub async fn open(
    session: Arc<Session>,
    req: ViewRequest,
    tx: ViewSender,
) -> Result<ViewHandle, ApiError> {
    let (epoch, online) = session.epoch_and_liveness();
    if epoch != req.epoch {
        return Err(stale("the runtime epoch changed"));
    }
    if !online {
        return Err(offline("herdr is not reachable"));
    }
    let theme = theme_updates(&req.theme).map_err(invalid_theme)?;
    let shared = Arc::new(Shared {
        session,
        target: req.target.clone(),
        key: req.client_key.clone(),
        tx,
        st: Mutex::new(State {
            cols: req.cols,
            rows: req.rows,
            theme,
            ..State::default()
        }),
        stop: watch::channel(false).0,
    });
    let c = shared.connect().await?;
    shared.install(c);
    let membership = match shared.sync().await {
        Sync::Ok => shared
            .st
            .lock()
            .unwrap()
            .members
            .clone()
            .unwrap_or_default(),
        Sync::Closed(code) => {
            shared.release().await;
            return Err(stale(format!("the view target is gone ({code})")));
        }
    };
    info!(session = %shared.session.name(), client = %shared.key, target = ?shared.target,
        tab = %shared.st.lock().unwrap().tab, "terminal view opened");
    let read_selection = shared.conn().is_some_and(|c| offers_selection_read(&c));
    tokio::spawn(shared.clone().pump());
    Ok(ViewHandle {
        mode: ViewMode::Rendered,
        membership,
        control: Box::new(HerdrViewControl { shared }),
        visibility: true,
        read_selection,
        terminal_sizes: false,
    })
}

enum Sync {
    Ok,
    Closed(&'static str),
}

/// Codes a hidden view closes with when staying would need a claim.
pub const HIDDEN_MOVED: &str = "hidden_view_moved";
pub const HIDDEN_LOST: &str = "hidden_view_lost";

fn close_message(code: &str) -> &'static str {
    match code {
        HIDDEN_MOVED => "herdr moved the hidden view off its tab; it is opened again when shown",
        _ => "the viewed tab or terminal is gone",
    }
}

impl Shared {
    fn conn(&self) -> Option<Arc<ShellConnection>> {
        self.st.lock().unwrap().conn.clone()
    }

    fn stopped(&self) -> bool {
        *self.stop.borrow() || self.tx.is_closed()
    }

    fn hidden(&self) -> bool {
        self.st.lock().unwrap().hidden
    }

    /// Resolves the target, connects and selects its tab.
    async fn connect(&self) -> Result<Connected, ApiError> {
        let api = self.session.api();
        let snap = api
            .session_snapshot()
            .await
            .map_err(|e| offline(format!("session.snapshot: {e}")))?;
        let tab = resolve(&snap, &self.target)
            .ok_or_else(|| stale("the view target is not in herdr's session"))?;
        if snap.workspaces.is_empty() {
            // Unreachable with a resolved target; never connect to an empty
            // server (Herdr would create a workspace).
            return Err(stale("herdr has no workspace"));
        }
        let (cols, rows) = {
            let st = self.st.lock().unwrap();
            (st.cols, st.rows)
        };
        let conn = ShellConnection::connect(
            &self.session.sockets().client,
            ShellOptions {
                cols,
                rows,
                surface_active: true,
                resync_on_reset: true,
                ..ShellOptions::default()
            },
        )
        .await
        .map_err(|e| offline(format!("client shell: {e}")))?;
        let conn = Arc::new(conn);
        // Herdr keeps a host theme per connection and gives every pane the
        // one of its foreground connection. A foreground connection without
        // one leaves the panes with the colours applied last (another
        // client's), and Herdr then draws those as explicit colours to every
        // client. So each connection of the view carries the view's theme,
        // sent before `tab.focus` makes it foreground.
        let theme = self.st.lock().unwrap().theme.clone();
        send_theme(&conn, &theme)
            .await
            .map_err(|e| offline(format!("host theme: {e}")))?;
        let (min_projection, tab) = self.select(&conn, &tab).await?;
        Ok(Connected {
            conn,
            tab,
            min_projection,
            term_of: terminals_of(&snap),
        })
    }

    /// `tab.focus` as this client; returns the projection revision at which
    /// this client's snapshot shows the tab.
    async fn select(&self, conn: &ShellConnection, tab: &str) -> Result<(u64, String), ApiError> {
        match conn.view_tab(tab).await {
            Ok(()) => {}
            Err(ShellError::Endpoint { code, message }) if code.contains("not_found") => {
                return Err(stale(format!("{code}: {message}")))
            }
            Err(e) => return Err(offline(format!("tab.focus: {e}"))),
        }
        let snap = conn
            .wait_snapshot_where(WAIT, |s| s.focused_tab_id.as_deref() == Some(tab))
            .await
            .map_err(|e| offline(format!("waiting for the tab: {e}")))?;
        Ok((snap.revision, tab.to_owned()))
    }

    fn install(&self, c: Connected) {
        let mut st = self.st.lock().unwrap();
        st.conn = Some(c.conn);
        st.tab = c.tab;
        st.min_projection = c.min_projection;
        st.term_of = c.term_of;
        st.pane_of.clear();
        // A new baseline: the modes are told again with the first frames.
        st.mouse.clear();
    }

    async fn refresh_terminals(&self) -> Option<SessionSnapshot> {
        match self.session.api().session_snapshot().await {
            Ok(s) => {
                self.st.lock().unwrap().term_of = terminals_of(&s);
                Some(s)
            }
            Err(e) => {
                debug!(error = %e, "session.snapshot for the view failed");
                None
            }
        }
    }

    /// The terminal view's terminal is not in the viewed tab any more:
    /// follow it to its new tab, or report it gone.
    async fn follow(&self, conn: &ShellConnection) -> Sync {
        let Some(snap) = self.refresh_terminals().await else {
            return Sync::Ok;
        };
        match resolve(&snap, &self.target) {
            None => Sync::Closed("target_gone"),
            Some(tab) => {
                if tab == self.st.lock().unwrap().tab {
                    return Sync::Ok;
                }
                if self.hidden() {
                    // Selecting the other tab would claim it (and move
                    // Herdr's active tab): a hidden view ends instead.
                    return Sync::Closed(HIDDEN_MOVED);
                }
                match self.select(conn, &tab).await {
                    Ok((rev, tab)) => {
                        info!(%tab, "terminal view follows its terminal to another tab");
                        let mut st = self.st.lock().unwrap();
                        st.tab = tab;
                        st.min_projection = rev;
                        Sync::Ok
                    }
                    Err(e) if e.code == ApiErrorCode::TargetStale => Sync::Closed("target_gone"),
                    Err(_) => Sync::Ok,
                }
            }
        }
    }

    /// Brings membership and frames up to date with the connection.
    async fn sync(&self) -> Sync {
        let Some(conn) = self.conn() else {
            return Sync::Ok;
        };
        let (tab, min) = {
            let st = self.st.lock().unwrap();
            (st.tab.clone(), st.min_projection)
        };
        let Some(snap) = conn.snapshot() else {
            return Sync::Ok;
        };
        if snap.focused_tab_id.as_deref() != Some(tab.as_str()) {
            // Herdr moved this client off the tab: the tab was closed (or a
            // terminal view's pane moved). Never show another tab.
            let api = self.refresh_terminals().await;
            let still = api.as_ref().and_then(|s| resolve(s, &self.target));
            return match still {
                None if api.is_some() => Sync::Closed("target_gone"),
                None => Sync::Ok,
                // Herdr moved every client (a public focus request, a tab
                // closed): a hidden view does not select its tab again,
                // which would claim it and move Herdr's active tab.
                Some(_) if self.hidden() => Sync::Closed(HIDDEN_MOVED),
                Some(t) => match self.select(&conn, &t).await {
                    Ok((rev, t)) => {
                        let mut st = self.st.lock().unwrap();
                        st.tab = t;
                        st.min_projection = rev;
                        Sync::Ok
                    }
                    Err(e) if e.code == ApiErrorCode::TargetStale => Sync::Closed("target_gone"),
                    Err(_) => Sync::Ok,
                },
            };
        }
        let Some(surface) = conn.surface() else {
            return Sync::Ok;
        };
        if surface.projection_revision < min {
            return Sync::Ok;
        }
        let visible: Vec<(String, u16, u16)> = surface
            .panes
            .iter()
            .map(|p| (p.pane_id.clone(), p.inner_rect.width, p.inner_rect.height))
            .collect();
        let unknown = {
            let st = self.st.lock().unwrap();
            visible.iter().any(|(p, _, _)| !st.term_of.contains_key(p))
        };
        if unknown {
            self.refresh_terminals().await;
        }
        let (m, pane_of) = {
            let st = self.st.lock().unwrap();
            let mut members = Vec::new();
            let mut pane_of = HashMap::new();
            for (pane, w, h) in &visible {
                let Some(term) = st.term_of.get(pane) else {
                    continue;
                };
                if let ViewTarget::Terminal(t) = &self.target {
                    if t != term {
                        continue;
                    }
                }
                pane_of.insert(term.clone(), pane.clone());
                members.push(ViewMember {
                    terminal: term.clone(),
                    cols: Some(*w),
                    rows: Some(*h),
                });
            }
            (
                Membership {
                    tab: Some(st.tab.clone()),
                    members,
                },
                pane_of,
            )
        };
        if let ViewTarget::Terminal(t) = &self.target {
            if !m.contains(t) {
                return self.follow(&conn).await;
            }
        }
        let changed = {
            let mut st = self.st.lock().unwrap();
            st.pane_of = pane_of.clone();
            let changed = st.members.as_ref() != Some(&m);
            if changed {
                st.members = Some(m.clone());
            }
            changed
        };
        if changed && self.tx.members(m).is_err() {
            return Sync::Ok;
        }
        let terminal_of_pane: HashMap<&String, &String> =
            pane_of.iter().map(|(t, p)| (p, t)).collect();
        for f in conn.take_pending_frames() {
            let Some(term) = terminal_of_pane.get(&f.pane_id) else {
                continue;
            };
            // The program's mouse reporting, per terminal, when it changes: the
            // client sends clicks, drags and moves to the program only while
            // it reports (else it selects locally). The frames carry the fact
            // too, but clients take modes from `input_mode` events.
            let changed = {
                let mut st = self.st.lock().unwrap();
                st.mouse.insert((*term).clone(), f.mouse_reporting) != Some(f.mouse_reporting)
            };
            if changed {
                let _ = self.tx.effect(Effect::InputMode {
                    terminal: Some((*term).clone()),
                    mouse: Some(f.mouse_reporting),
                    report_all: None,
                    sgr_pixels: Some(f.sgr_pixel_mouse),
                });
            }
            if self.tx.full(full_frame(term, &f)).is_err() {
                break;
            }
        }
        Sync::Ok
    }

    fn effect(&self, ev: ShellEvent) {
        let e = match ev {
            ShellEvent::Clipboard { data } => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data.as_bytes())
                    .unwrap_or_else(|_| data.into_bytes());
                Effect::Clipboard {
                    terminal: None,
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                }
            }
            ShellEvent::Notify {
                kind,
                message,
                body,
            } => Effect::Notification {
                message,
                body,
                level: Some(
                    match kind {
                        NotifyKind::Sound => "sound",
                        NotifyKind::Toast => "toast",
                        NotifyKind::SystemToast => "system_toast",
                    }
                    .to_owned(),
                ),
            },
            ShellEvent::WindowTitle { title } => Effect::Title { title },
            ShellEvent::TerminalBell { count } => Effect::Bell {
                terminal: None,
                count: u32::from(count),
            },
            ShellEvent::Reset(reason) => {
                // A baseline reset inside one connection: herdr-client asks for
                // a full surface and frames continue; not a reconnect.
                debug!(?reason, "surface baseline reset");
                return;
            }
            other => {
                debug!(event = ?other, "client shell event not forwarded");
                return;
            }
        };
        let _ = self.tx.effect(e);
    }

    /// Detaches and drops the native connection.
    async fn release(&self) {
        let conn = self.st.lock().unwrap().conn.take();
        if let Some(c) = conn {
            let r = c.detach().await;
            debug!(?r, refs = Arc::strong_count(&c), "detached the view's native connection");
        }
    }

    fn has_member(&self) -> bool {
        self.st
            .lock()
            .unwrap()
            .members
            .as_ref()
            .is_some_and(|m| !m.members.is_empty())
    }

    async fn pump(self: Arc<Self>) {
        let mut stop = self.stop.subscribe();
        loop {
            let Some(conn) = self.conn() else { return };
            // Watch first, then sync (below, before the first wait): what
            // arrived since the last sync (in `open`, or before a reconnect
            // was installed) is taken now, and anything later wakes the loop.
            // Watching only after that sync lost a surface that landed in
            // between, and an idle tab sends nothing more.
            let mut frames = conn.watch_frames();
            let mut snaps = conn.watch_snapshot();
            let mut modes = conn.watch_modes();
            let mut report_all = conn.watch_modes().borrow().keyboard_report_all;
            if report_all.is_some() {
                let _ = self.tx.effect(Effect::InputMode {
                    terminal: None,
                    mouse: None,
                    report_all,
                    sgr_pixels: None,
                });
            }
            // A connection whose view has no member yet: re-send surface
            // interest after FIRST_MEMBER_NUDGE, end the view after
            // FIRST_MEMBER_WAIT. A view never stays open and silent.
            // Only until the first member: later changes of membership are
            // the tab's own (and a gone target closes the view in sync).
            let connected_at = tokio::time::Instant::now();
            let mut nudged = false;
            let mut waiting = true;
            let mut sync = true;
            let lost = loop {
                if sync {
                    if let Sync::Closed(code) = self.sync().await {
                        info!(code, client = %self.key, "terminal view closed by its target");
                        self.tx.close(code, close_message(code));
                        self.release().await;
                        return;
                    }
                }
                waiting = waiting && !self.has_member();
                let wake = connected_at
                    + if nudged {
                        FIRST_MEMBER_WAIT
                    } else {
                        FIRST_MEMBER_NUDGE
                    };
                sync = tokio::select! {
                    _ = stop.changed() => { self.release().await; debug!("view pump stopped"); return; }
                    _ = self.tx.closed() => { self.release().await; return; }
                    r = frames.changed() => { if r.is_err() { break true; } true }
                    r = snaps.changed() => { if r.is_err() { break true; } true }
                    r = modes.changed() => {
                        if r.is_err() { break true; }
                        let now = modes.borrow_and_update().keyboard_report_all;
                        if now != report_all {
                            report_all = now;
                            let _ = self.tx.effect(Effect::InputMode {
                                terminal: None, mouse: None, report_all: now, sgr_pixels: None,
                            });
                        }
                        false
                    }
                    ev = conn.next_event() => match ev {
                        Some(e) => { self.effect(e); false }
                        None => break true,
                    },
                    _ = conn.closed() => break true,
                    _ = tokio::time::sleep_until(wake), if waiting => {
                        let tab = self.st.lock().unwrap().tab.clone();
                        // A hidden view never asks for a surface (it would
                        // claim the tab): it only waits.
                        if !nudged && self.hidden() {
                            nudged = true;
                            true
                        } else if !nudged {
                            nudged = true;
                            // What Herdr's own client sends to (re)activate
                            // its surface; Herdr answers with a full surface.
                            warn!(%tab, client = %self.key,
                                "terminal view has no member yet; asking herdr again for the tab's surface");
                            let left = FIRST_MEMBER_WAIT.saturating_sub(FIRST_MEMBER_NUDGE);
                            match tokio::time::timeout(left, conn.request_full_surface()).await {
                                Ok(Ok(rev)) => debug!(rev, "surface interest re-sent"),
                                Ok(Err(e)) => warn!(error = %e, "re-sending surface interest failed"),
                                Err(_) => warn!("re-sending surface interest timed out"),
                            }
                            true
                        } else {
                            let msg = format!(
                                "herdr sent no surface of tab {tab} within {} s (surface interest re-sent after {} s)",
                                FIRST_MEMBER_WAIT.as_secs_f32(),
                                FIRST_MEMBER_NUDGE.as_secs_f32()
                            );
                            warn!(client = %self.key, "terminal view closed: {msg}");
                            self.tx.close("native_no_surface", &msg);
                            self.release().await;
                            return;
                        }
                    }
                };
            };
            debug_assert!(lost);
            let reason = conn.close_reason();
            drop(conn);
            self.st.lock().unwrap().conn = None;
            if self.stopped() {
                return;
            }
            if matches!(reason, Some(CloseReason::EffectsOverflow)) {
                self.tx
                    .close("event_overflow", "herdr's effects queue overflowed");
                return;
            }
            if self.hidden() {
                // Reconnecting selects the tab (`tab.focus`), a claim a
                // hidden view never makes: it ends; shown again, the
                // client opens a new view.
                info!(?reason, client = %self.key, "hidden terminal view lost its native connection; closing it");
                self.tx.close(
                    HIDDEN_LOST,
                    "the hidden view's native connection was lost; it is opened again when shown",
                );
                return;
            }
            warn!(
                ?reason,
                "terminal view lost its native connection; reconnecting"
            );
            if self.tx.reset("native_disconnected").is_err() {
                return;
            }
            match self.reconnect().await {
                Ok(c) => {
                    self.install(c);
                    self.st.lock().unwrap().members = None;
                    if self.tx.connected().is_err() {
                        self.release().await;
                        return;
                    }
                    // Membership and frames: the sync at the top of the loop.
                    info!("terminal view reconnected");
                }
                Err(Some((code, msg))) => {
                    info!(code, %msg, "terminal view closed after the native connection was lost");
                    self.tx.close(code, &msg);
                    return;
                }
                Err(None) => return,
            }
        }
    }

    /// Reconnects with backoff. `Err(None)`: the view was closed meanwhile.
    async fn reconnect(&self) -> Result<Connected, Option<(&'static str, String)>> {
        let deadline = Instant::now() + RECONNECT_WINDOW;
        let mut backoff = Duration::from_millis(100);
        let mut missing_since: Option<Instant> = None;
        let mut stop = self.stop.subscribe();
        loop {
            if self.stopped() {
                return Err(None);
            }
            match self.session.api().session_snapshot().await {
                Ok(snap) if resolve(&snap, &self.target).is_some() => match self.connect().await {
                    Ok(c) => return Ok(c),
                    Err(e) => debug!(error = %e, "reconnect attempt failed"),
                },
                Ok(_) => {
                    let since = *missing_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= GONE_GRACE {
                        return Err(Some((
                            "target_gone",
                            "the viewed tab or terminal did not come back".into(),
                        )));
                    }
                }
                Err(_) => missing_since = None,
            }
            if Instant::now() >= deadline {
                return Err(Some(("runtime_offline", "herdr did not come back".into())));
            }
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = stop.changed() => return Err(None),
                _ = self.tx.closed() => return Err(None),
            }
            backoff = (backoff * 2).min(Duration::from_secs(1));
        }
    }

    async fn input(&self, input: ViewInput) -> Result<(), InputRefused> {
        let not_ready = || InputRefused::new(RefusedReason::NotReady, "the view is reconnecting");
        let conn = self.conn().ok_or_else(not_ready)?;
        if let ViewInput::Visibility { visible } = input {
            return self.set_visible(&conn, visible).await;
        }
        if self.hidden() {
            return self.input_hidden(&conn, input).await;
        }
        let sent = match input {
            ViewInput::Visibility { .. } => unreachable!("handled above"),
            ViewInput::Focus { focused, terminal } => {
                send_or_refuse(conn.focus(focused).await)?;
                self.st.lock().unwrap().focused = focused;
                // The client's focused terminal becomes Herdr's focused pane of
                // the tab (`pane.focus` as this client, what Herdr's own client
                // does on a click): Herdr draws the tab's one cursor in its
                // focused pane only, so without it the pane the user works in
                // shows no cursor. A terminal outside the viewed tab is skipped.
                let pane = terminal.and_then(|t| self.st.lock().unwrap().pane_of.get(&t).cloned());
                match pane {
                    Some(pane) if focused => match conn.focus_pane(&pane).await {
                        // Herdr refused (the pane closed meanwhile): the window
                        // focus above still applies.
                        Err(ShellError::Endpoint { code, message }) => {
                            debug!(%pane, %code, %message, "pane.focus refused");
                            Ok(())
                        }
                        r => r,
                    },
                    _ => Ok(()),
                }
            }
            // One size for the whole tab: Herdr sizes its panes itself.
            ViewInput::Resize { cols, rows, .. } => {
                {
                    let mut st = self.st.lock().unwrap();
                    st.cols = cols;
                    st.rows = rows;
                }
                conn.resize(cols, rows).await
            }
            ViewInput::Theme(t) => return self.set_theme(&conn, &t).await,
            ViewInput::Semantic { terminal, events } => {
                let pane = self
                    .st
                    .lock()
                    .unwrap()
                    .pane_of
                    .get(&terminal)
                    .cloned()
                    .ok_or_else(|| {
                        InputRefused::new(
                            RefusedReason::TargetGone,
                            format!("terminal {terminal} is not in the viewed tab"),
                        )
                    })?;
                let events = events
                    .iter()
                    .map(semantic_event)
                    .collect::<Result<Vec<_>, _>>()?;
                conn.send_input(&pane, events).await
            }
            ViewInput::Bytes { .. } | ViewInput::Automatic { .. } => {
                return Err(InputRefused::new(
                    RefusedReason::WrongMode,
                    "herdr views are rendered: input is semantic",
                ))
            }
        };
        send_or_refuse(sent)
    }

    /// `pane.selection.read` on this view's own connection (Herdr's
    /// endpoint request, as its own client copies a selection). A read
    /// claims nothing, so a hidden view reads too. The connection is checked
    /// again: a reconnect may have reached a Herdr without the method.
    async fn read_selection(&self, read: SelectionRead) -> Result<String, ApiError> {
        let conn = self.conn().ok_or_else(|| {
            ApiError::new(ApiErrorCode::NativeNotReady, "the view is reconnecting", Retry::Safe)
        })?;
        if !offers_selection_read(&conn) {
            return Err(selection_unavailable());
        }
        let pane = self
            .st
            .lock()
            .unwrap()
            .pane_of
            .get(&read.terminal)
            .cloned()
            .ok_or_else(|| stale(format!("terminal {} is not in the viewed tab", read.terminal)))?;
        // Herdr's rows are u32: a larger row is not in its buffer.
        let point = |p: CellPoint| {
            u32::try_from(p.row)
                .map(|row| PaneTextPoint { row, col: p.col })
                .map_err(|_| content_stale(format!("row {} is not in the terminal", p.row)))
        };
        let params = PaneSelectionReadParams {
            pane_id: pane,
            anchor: point(read.anchor)?,
            cursor: point(read.cursor)?,
            content_revision: read.content_revision,
        };
        match conn.request(Method::PaneSelectionRead(params)).await {
            Ok(ResponseResult::PaneSelection { text, .. }) => Ok(text),
            Ok(other) => Err(ApiError::new(
                ApiErrorCode::NativeNotReady,
                format!("pane.selection.read answered {other:?}"),
                Retry::Safe,
            )),
            Err(ShellError::Endpoint { code, message }) => Err(match code.as_str() {
                // The content moved past the revision, or the cells are no
                // longer in the buffer.
                "stale_content" | "selection_unavailable" => content_stale(message),
                "pane_not_found" => stale(message),
                "unsupported_method" => selection_unavailable(),
                _ => ApiError::new(
                    ApiErrorCode::NativeNotReady,
                    format!("{code}: {message}"),
                    Retry::Safe,
                ),
            }),
            Err(e) => Err(ApiError::new(
                ApiErrorCode::NativeNotReady,
                format!("pane.selection.read: {e}"),
                Retry::Safe,
            )),
        }
    }

    /// Validates the theme as a whole, keeps it for the view's later
    /// connections and sends it on this one.
    async fn set_theme(&self, conn: &ShellConnection, t: &Theme) -> Result<(), InputRefused> {
        let updates = theme_updates(t)?;
        self.st.lock().unwrap().theme = updates.clone();
        send_or_refuse(send_theme(conn, &updates).await)
    }

    /// Input while hidden: nothing that claims or moves anything in Herdr.
    async fn input_hidden(
        &self,
        conn: &ShellConnection,
        input: ViewInput,
    ) -> Result<(), InputRefused> {
        let hidden = || InputRefused::new(RefusedReason::NotReady, "the view is hidden");
        match input {
            // Losing the focus claims nothing; gaining it would (Herdr makes
            // a focused client foreground and its tab's controller).
            ViewInput::Focus { focused: false, .. } => {
                let was = std::mem::replace(&mut self.st.lock().unwrap().focused, false);
                if was {
                    send_or_refuse(conn.focus(false).await)?;
                }
                Ok(())
            }
            ViewInput::Focus { focused: true, .. } => Err(hidden()),
            // A resize would claim nothing for a non-controller but applies
            // at once for the controller: kept for when the view is shown.
            ViewInput::Resize { cols, rows, .. } => {
                let mut st = self.st.lock().unwrap();
                st.cols = cols;
                st.rows = rows;
                st.resize_pending = true;
                Ok(())
            }
            // Herdr stores a client's theme and applies it only for its
            // foreground client: no claim.
            ViewInput::Theme(t) => self.set_theme(conn, &t).await,
            ViewInput::Semantic { .. } => Err(hidden()),
            ViewInput::Bytes { .. } | ViewInput::Automatic { .. } => Err(InputRefused::new(
                RefusedReason::WrongMode,
                "herdr views are rendered: input is semantic",
            )),
            ViewInput::Visibility { .. } => unreachable!("handled by the caller"),
        }
    }

    /// Hides (stays connected, yields) or shows (becomes the tab's active
    /// client as opening does) the view.
    async fn set_visible(&self, conn: &ShellConnection, visible: bool) -> Result<(), InputRefused> {
        if !visible {
            let was_focused = {
                let mut st = self.st.lock().unwrap();
                if st.hidden {
                    return Ok(());
                }
                st.hidden = true;
                std::mem::replace(&mut st.focused, false)
            };
            // A baseline reset must not re-request a surface while hidden.
            conn.set_resync_on_reset(false);
            info!(client = %self.key, tab = %self.st.lock().unwrap().tab, "terminal view hidden");
            if was_focused {
                // What the official client sends when its window loses focus:
                // Herdr tells the pane's program (focus out) and claims nothing.
                send_or_refuse(conn.focus(false).await)?;
            }
            return Ok(());
        }
        let (tab, resize) = {
            let mut st = self.st.lock().unwrap();
            if !st.hidden {
                return Ok(());
            }
            st.hidden = false;
            let resize = std::mem::replace(&mut st.resize_pending, false).then_some((st.cols, st.rows));
            (st.tab.clone(), resize)
        };
        conn.set_resync_on_reset(true);
        info!(client = %self.key, %tab, ?resize, "terminal view shown");
        if let Some((cols, rows)) = resize {
            send_or_refuse(conn.resize(cols, rows).await)?;
        }
        // Surface interest again: Herdr repaints this client in full (a
        // hidden, non-foreground client can be left with a stale row),
        // makes it foreground and, unless a focused client
        // views the tab, its geometry controller.
        match conn.request_full_surface().await {
            Ok(rev) => debug!(rev, "surface interest re-sent on show"),
            Err(ShellError::Endpoint { code, message }) => {
                return Err(InputRefused::new(
                    RefusedReason::OutcomeUnknown,
                    format!("client_shell.surface.set: {code}: {message}"),
                ))
            }
            Err(e) => send_or_refuse(Err(e))?,
        }
        // As opening: `tab.focus` makes this client the tab's controller (a
        // no-op while it still is, at the same size) and moves Herdr's
        // active tab to it.
        match self.select(conn, &tab).await {
            Ok(_) => Ok(()),
            Err(e) if e.code == ApiErrorCode::TargetStale => Err(InputRefused::new(
                RefusedReason::TargetGone,
                e.message,
            )),
            Err(e) => Err(InputRefused::new(RefusedReason::OutcomeUnknown, e.message)),
        }
    }
}

async fn send_theme(
    conn: &ShellConnection,
    updates: &[ClientHostThemeUpdate],
) -> Result<(), ShellError> {
    for update in updates {
        conn.send(&ClientMessage::ClientShellHostTheme {
            update: update.clone(),
        })
        .await?;
    }
    Ok(())
}

fn send_or_refuse(r: Result<(), ShellError>) -> Result<(), InputRefused> {
    match r {
        Ok(()) => Ok(()),
        // The writer was already gone: nothing was written.
        Err(ShellError::Closed(_)) => Err(InputRefused::new(
            RefusedReason::NotReady,
            "the native connection is closed",
        )),
        Err(ShellError::InvalidSize) => Err(InputRefused::new(
            RefusedReason::Invalid,
            "size outside herdr's limits",
        )),
        Err(e) => Err(InputRefused::new(
            RefusedReason::OutcomeUnknown,
            format!("writing to herdr failed: {e}"),
        )),
    }
}

fn full_frame(terminal: &str, f: &PaneFrame) -> FullFrame {
    FullFrame {
        terminal: terminal.to_owned(),
        data: f.ansi.clone(),
        cols: Some(f.cols),
        rows: Some(f.rows),
        facts: FrameFacts {
            cursor: f.cursor.as_ref().map(|c| CursorFacts {
                x: c.x,
                y: c.y,
                visible: c.visible,
            }),
            focused: Some(f.focused),
            mouse: Some(f.mouse_reporting),
            sgr_pixels: Some(f.sgr_pixel_mouse),
            alternate_screen: Some(f.alternate_screen_active),
            boot_id: Some(f.boot_id.clone()),
            projection_revision: Some(f.projection_revision),
            surface_revision: Some(f.surface_revision),
            content_revision: Some(f.content_revision),
            // Herdr's absolute rows: the viewport's top is the scrollback
            // above it (no metrics: no scrollback, row 0).
            top_row: Some(
                f.scroll
                    .map(|s| s.max_offset_from_bottom.saturating_sub(s.offset_from_bottom))
                    .unwrap_or(0),
            ),
        },
    }
}

fn invalid(msg: impl Into<String>) -> InputRefused {
    InputRefused::new(RefusedReason::Invalid, msg)
}

/// A Yahui key name as Herdr's key code.
pub fn key_code(key: &str) -> Result<ClientKeyCode, InputRefused> {
    Ok(match key {
        "Backspace" => ClientKeyCode::Backspace,
        "Enter" => ClientKeyCode::Enter,
        "Left" => ClientKeyCode::Left,
        "Right" => ClientKeyCode::Right,
        "Up" => ClientKeyCode::Up,
        "Down" => ClientKeyCode::Down,
        "Home" => ClientKeyCode::Home,
        "End" => ClientKeyCode::End,
        "PageUp" => ClientKeyCode::PageUp,
        "PageDown" => ClientKeyCode::PageDown,
        "Tab" => ClientKeyCode::Tab,
        "BackTab" => ClientKeyCode::BackTab,
        "Delete" => ClientKeyCode::Delete,
        "Insert" => ClientKeyCode::Insert,
        "Esc" => ClientKeyCode::Esc,
        "Null" => ClientKeyCode::Null,
        k => {
            let mut chars = k.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => ClientKeyCode::Char(c),
                _ => match k.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
                    Some(n) if (1..=35).contains(&n) && k == format!("F{n}") => ClientKeyCode::F(n),
                    _ => return Err(invalid(format!("unknown key {k:?}"))),
                },
            }
        }
    })
}

/// One semantic event as Herdr's `ClientPaneInputEvent`.
pub fn semantic_event(e: &InputEvent) -> Result<ClientPaneInputEvent, InputRefused> {
    Ok(match e {
        InputEvent::Key(k) => ClientPaneInputEvent::Key {
            code: key_code(&k.key)?,
            modifiers: k.modifiers,
            kind: match &k.phase {
                Some(KeyPhase::Release) => ClientKeyKind::Release,
                _ if k.repeat => ClientKeyKind::Repeat,
                _ => ClientKeyKind::Press,
            },
            repeat_count: k.repeat_count.unwrap_or(1).max(1),
            shifted_codepoint: k.shifted_codepoint,
            generated_text: k.generated_text.clone(),
            tracks_release: k.tracks_release,
            physical_key_id: k.physical_key_id,
            windows_record: None,
        },
        InputEvent::Text { text } => ClientPaneInputEvent::TextCommit(text.clone()),
        InputEvent::Paste { text } => ClientPaneInputEvent::Paste(text.clone()),
        InputEvent::Mouse(m) => {
            let button = || match m.button.unwrap_or(0) {
                // The protocol's numbering (xterm's, as herdr-core's): 0 left,
                // 1 middle, 2 right.
                0 => Ok(ClientMouseButton::Left),
                1 => Ok(ClientMouseButton::Middle),
                2 => Ok(ClientMouseButton::Right),
                b => Err(invalid(format!("mouse button {b}"))),
            };
            let kind = match &m.action {
                MouseAction::Down => ClientMouseKind::Down(button()?),
                MouseAction::Up => ClientMouseKind::Up(button()?),
                MouseAction::Drag => ClientMouseKind::Drag(button()?),
                MouseAction::Move => ClientMouseKind::Moved,
                MouseAction::WheelUp => ClientMouseKind::ScrollUp,
                MouseAction::WheelDown => ClientMouseKind::ScrollDown,
                MouseAction::WheelLeft => ClientMouseKind::ScrollLeft,
                MouseAction::WheelRight => ClientMouseKind::ScrollRight,
                MouseAction::Unknown(a) => return Err(invalid(format!("mouse action {a}"))),
            };
            ClientPaneInputEvent::Mouse {
                kind,
                position: ClientMousePosition::Cell {
                    column: m.column,
                    row: m.row,
                },
                geometry: None,
                modifiers: m.modifiers,
                lines: m.lines.unwrap_or(1).max(1),
            }
        }
        InputEvent::Unknown(_) => return Err(invalid("unsupported event kind")),
    })
}

fn color(s: &str) -> Result<ClientHostColor, InputRefused> {
    let hex = s
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .ok_or_else(|| invalid(format!("color {s:?} is not #rrggbb")))?;
    let v = u32::from_str_radix(hex, 16).map_err(|_| invalid(format!("color {s:?}")))?;
    Ok(ClientHostColor {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    })
}

/// A theme as Herdr's host-theme updates (all validated before any is sent).
pub fn theme_updates(t: &Theme) -> Result<Vec<ClientHostThemeUpdate>, InputRefused> {
    let mut out = Vec::new();
    match t.appearance.as_str() {
        "dark" => out.push(ClientHostThemeUpdate::Appearance(
            ClientHostAppearance::Dark,
        )),
        "light" => out.push(ClientHostThemeUpdate::Appearance(
            ClientHostAppearance::Light,
        )),
        _ => {}
    }
    out.push(ClientHostThemeUpdate::DefaultColor {
        kind: ClientHostDefaultColorKind::Foreground,
        color: color(&t.foreground)?,
    });
    out.push(ClientHostThemeUpdate::DefaultColor {
        kind: ClientHostDefaultColorKind::Background,
        color: color(&t.background)?,
    });
    if !t.palette.is_empty() {
        let palette = t
            .palette
            .iter()
            .take(256)
            .enumerate()
            .map(|(i, c)| Ok((i as u8, color(c)?)))
            .collect::<Result<Vec<_>, InputRefused>>()?;
        out.push(ClientHostThemeUpdate::PaletteColors(palette));
    }
    Ok(out)
}

struct HerdrViewControl {
    shared: Arc<Shared>,
}

impl ViewControl for HerdrViewControl {
    fn input(&self, input: ViewInput) -> BoxFuture<'_, Result<(), InputRefused>> {
        Box::pin(self.shared.input(input))
    }

    fn read_selection(&self, read: SelectionRead) -> BoxFuture<'_, Result<String, ApiError>> {
        Box::pin(self.shared.read_selection(read))
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.shared.stop.send_replace(true);
            self.shared.tx.close("closed", "closed by the client");
            self.shared.release().await;
            info!(client = %self.shared.key, "terminal view closed");
        })
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod fake_herdr_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::terminal::{KeyEvent, MouseEvent};

    fn key(k: &str) -> KeyEvent {
        KeyEvent {
            key: k.into(),
            modifiers: 0,
            phase: None,
            repeat: false,
            repeat_count: None,
            shifted_codepoint: None,
            generated_text: None,
            tracks_release: false,
            physical_key_id: None,
        }
    }

    #[test]
    fn keys_and_events_map_to_herdr() {
        assert_eq!(key_code("Enter").unwrap(), ClientKeyCode::Enter);
        assert_eq!(key_code("F12").unwrap(), ClientKeyCode::F(12));
        assert_eq!(key_code("x").unwrap(), ClientKeyCode::Char('x'));
        assert_eq!(key_code("你").unwrap(), ClientKeyCode::Char('你'));
        for bad in ["F0", "F36", "F01", "Hyper", ""] {
            assert!(key_code(bad).is_err(), "{bad}");
        }
        let mut k = key("c");
        k.modifiers = 2;
        k.phase = Some(KeyPhase::Release);
        let ClientPaneInputEvent::Key {
            kind,
            repeat_count,
            modifiers,
            ..
        } = semantic_event(&InputEvent::Key(k)).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (kind, repeat_count, modifiers),
            (ClientKeyKind::Release, 1, 2)
        );
        let mut k = key("a");
        k.repeat = true;
        assert!(matches!(
            semantic_event(&InputEvent::Key(k)).unwrap(),
            ClientPaneInputEvent::Key {
                kind: ClientKeyKind::Repeat,
                ..
            }
        ));
        let m = MouseEvent {
            action: MouseAction::Down,
            button: Some(2),
            column: 3,
            row: 4,
            modifiers: 0,
            lines: None,
        };
        assert!(matches!(
            semantic_event(&InputEvent::Mouse(m)).unwrap(),
            ClientPaneInputEvent::Mouse {
                kind: ClientMouseKind::Down(ClientMouseButton::Right),
                position: ClientMousePosition::Cell { column: 3, row: 4 },
                lines: 1,
                ..
            }
        ));
        assert_eq!(
            semantic_event(&InputEvent::Paste { text: "p".into() }).unwrap(),
            ClientPaneInputEvent::Paste("p".into())
        );
    }

    #[test]
    fn theme_is_validated_as_a_whole() {
        let t = Theme {
            appearance: "dark".into(),
            foreground: "#ffffff".into(),
            background: "#101010".into(),
            palette: vec!["#000000".into(), "#cd3131".into()],
        };
        let u = theme_updates(&t).unwrap();
        assert_eq!(u.len(), 4);
        assert_eq!(
            u[2],
            ClientHostThemeUpdate::DefaultColor {
                kind: ClientHostDefaultColorKind::Background,
                color: ClientHostColor {
                    r: 0x10,
                    g: 0x10,
                    b: 0x10
                }
            }
        );
        let mut bad = t.clone();
        bad.palette.push("red".into());
        assert!(theme_updates(&bad).is_err());
    }
}
