//! Terminal views of the fake backend, in both modes, under test control.
//!
//! Each session has a view mode (`main`: stream like herdr-core, `lite`:
//! rendered like Herdr; `fake.view_mode` changes it). Every terminal has a
//! screen model: the tail of everything written to it. A view's members
//! follow the world: a view of a tab holds the terminals of the tab's panes
//! (geometry from the layout ratios, one cell per split border); a view of a
//! placed terminal is its tab's view filtered to it; an unplaced terminal is
//! shown alone. World changes update membership (with fresh `full` frames
//! for new members) or close the view with `target_gone`.
//!
//! Output: rendered views get a `full` frame (the screen's tail) whenever a
//! terminal's screen changes; stream views get the written bytes as
//! `append` (and a `full` repaint after an overflow). The open's theme is
//! kept as the view's (`theme` in `fake.views`); a `theme` input replaces
//! it. Inputs are recorded (`fake.view_inputs`) and echoed: semantic text/keys and `bytes` are
//! written to the terminal's screen like a tty echo; `automatic` is only
//! recorded.
//!
//! Selections (rendered views): the screen model's text, escape sequences
//! left out, is the terminal's buffer: each line the program wrote is
//! wrapped at the member's width into rows, and a rendered frame shows the
//! last `rows` rows (`top_row`). Every write or repaint advances the
//! terminal's `content_revision`. `read_selection` joins wrapped rows and
//! keeps written newlines, as a real terminal does.

use super::{FLayout, FakeWorld, SessionWorld};
use crate::backend::BoxFuture;
use crate::view::{
    Appended, Effect, FrameFacts, FullFrame, InputRefused, Membership, RefusedReason,
    SelectionRead, ViewControl, ViewHandle, ViewInput, ViewMember, ViewRequest, ViewSender,
    ViewTarget,
};
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use yahui_protocol::terminal::{InputEvent, Theme, ViewMode};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

/// Bytes of a terminal's screen model that a repaint shows.
const SCREEN_TAIL: usize = 32 * 1024;
const CLEAR: &[u8] = b"\x1b[0m\x1b[H\x1b[2J";

struct FView {
    session: String,
    target: ViewTarget,
    mode: ViewMode,
    client_key: String,
    tx: ViewSender,
    cols: u16,
    rows: u16,
    connected: bool,
    membership: Membership,
    /// The view's theme: the open's, then the latest `theme` input.
    theme: Theme,
    inputs: Vec<Value>,
    fail_next: Option<RefusedReason>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    views: BTreeMap<String, FView>,
    modes: HashMap<String, ViewMode>,
    screens: HashMap<(String, String), Vec<u8>>,
    /// Content revision per terminal: advanced by every write and repaint.
    revisions: HashMap<(String, String), u64>,
    /// Views ever opened (diagnostics).
    opened: u64,
    /// Paced floods: id → (writes done, outcome counts, finished).
    floods: HashMap<u64, Flood>,
}

#[derive(Default, Clone)]
struct Flood {
    written: u64,
    results: BTreeMap<&'static str, u64>,
    done: bool,
}

/// All fake views. Shared with each view's control.
pub struct FakeViews {
    inner: Mutex<Inner>,
    me: Weak<FakeViews>,
}

fn stale(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::TargetStale, msg, Retry::AfterResync)
}

fn invalid(msg: impl Into<String>) -> ApiError {
    super::invalid(msg)
}

fn default_mode(session: &str) -> ViewMode {
    if session == "lite" {
        ViewMode::Rendered
    } else {
        ViewMode::Stream
    }
}

/// Members of a layout with geometry: a split gives one cell to its border.
fn walk(l: &FLayout, cols: u16, rows: u16, out: &mut Vec<ViewMember>) {
    match l {
        FLayout::Pane(p) => {
            if let Some(t) = &p.terminal {
                out.push(ViewMember {
                    terminal: t.clone(),
                    cols: Some(cols.max(1)),
                    rows: Some(rows.max(1)),
                });
            }
        }
        FLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let split = |n: u16| {
                let avail = n.saturating_sub(1);
                let a = ((f64::from(avail)) * ratio).round() as u16;
                (a.max(1), avail.saturating_sub(a).max(1))
            };
            if axis == "horizontal" {
                let (a, b) = split(cols);
                walk(first, a, rows, out);
                walk(second, b, rows, out);
            } else {
                let (a, b) = split(rows);
                walk(first, cols, a, out);
                walk(second, cols, b, out);
            }
        }
    }
}

/// The membership of `target` in `sw`, or `None` when it is gone.
fn membership(sw: &SessionWorld, target: &ViewTarget, cols: u16, rows: u16) -> Option<Membership> {
    let tab_members = |tab: &super::FTab| {
        let mut out = Vec::new();
        if let Some(l) = &tab.layout {
            walk(l, cols, rows, &mut out);
        }
        out
    };
    match target {
        ViewTarget::Tab(t) => {
            let tab = sw
                .workspaces
                .iter()
                .flat_map(|w| &w.tabs)
                .find(|x| &x.id == t)?;
            Some(Membership {
                tab: Some(t.clone()),
                members: tab_members(tab),
            })
        }
        ViewTarget::Terminal(term) => {
            for tab in sw.workspaces.iter().flat_map(|w| &w.tabs) {
                let ms = tab_members(tab);
                if let Some(m) = ms.into_iter().find(|m| &m.terminal == term) {
                    return Some(Membership {
                        tab: Some(tab.id.clone()),
                        members: vec![m],
                    });
                }
            }
            let t = sw.terminals.iter().find(|t| &t.id == term)?;
            (!t.finished).then(|| Membership {
                tab: None,
                members: vec![ViewMember {
                    terminal: term.clone(),
                    cols: Some(cols),
                    rows: Some(rows),
                }],
            })
        }
    }
}

fn input_json(i: &ViewInput) -> Value {
    let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
    match i {
        ViewInput::Focus { focused, terminal } => match terminal {
            Some(t) => json!({"type": "focus", "focused": focused, "terminal": t}),
            None => json!({"type": "focus", "focused": focused}),
        },
        ViewInput::Resize {
            cols,
            rows,
            terminals,
        } if terminals.is_empty() => json!({"type": "resize", "cols": cols, "rows": rows}),
        ViewInput::Resize {
            cols,
            rows,
            terminals,
        } => json!({"type": "resize", "cols": cols, "rows": rows, "terminals": terminals
            .iter()
            .map(|t| json!({"terminal": t.terminal, "cols": t.cols, "rows": t.rows}))
            .collect::<Vec<_>>()}),
        ViewInput::Theme(t) => json!({"type": "theme", "theme": t}),
        ViewInput::Visibility { visible } => json!({"type": "visibility", "visible": visible}),
        ViewInput::Semantic { terminal, events } => {
            json!({"type": "semantic", "terminal": terminal, "events": events})
        }
        ViewInput::Bytes { terminal, data } => {
            json!({"type": "bytes", "terminal": terminal, "data": b64(data), "text": String::from_utf8_lossy(data)})
        }
        ViewInput::Automatic { terminal, data } => {
            json!({"type": "automatic", "terminal": terminal, "data": b64(data), "text": String::from_utf8_lossy(data)})
        }
    }
}

/// What a semantic batch would echo on a terminal.
fn semantic_echo(events: &[InputEvent]) -> Vec<u8> {
    let mut out = Vec::new();
    for e in events {
        match e {
            InputEvent::Text { text } | InputEvent::Paste { text } => {
                out.extend_from_slice(text.as_bytes())
            }
            InputEvent::Key(k) => {
                if matches!(&k.phase, Some(yahui_protocol::terminal::KeyPhase::Release)) {
                    continue;
                }
                match k.key.as_str() {
                    "Enter" => out.extend_from_slice(b"\r\n"),
                    "Tab" => out.push(b'\t'),
                    _ => {
                        if let Some(t) = &k.generated_text {
                            out.extend_from_slice(t.as_bytes());
                        } else if k.key.chars().count() == 1 && k.modifiers == 0 {
                            out.extend_from_slice(k.key.as_bytes());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn tail(screen: &[u8]) -> &[u8] {
    &screen[screen.len().saturating_sub(SCREEN_TAIL)..]
}

/// The screen model as buffer rows `cols` wide: escape sequences and
/// carriage returns left out, each written line wrapped into rows. The flag
/// says the row continues on the next one (the terminal wrapped it).
fn buffer_rows(screen: &[u8], cols: u16) -> Vec<(Vec<char>, bool)> {
    let mut text = Vec::with_capacity(screen.len());
    let mut i = 0;
    while i < screen.len() {
        match screen[i] {
            0x1b if screen.get(i + 1) == Some(&b'[') => {
                i += 2;
                while i < screen.len() && !(0x40..=0x7e).contains(&screen[i]) {
                    i += 1;
                }
                i += 1;
            }
            0x1b => i += 2,
            b'\r' => i += 1,
            b => {
                text.push(b);
                i += 1;
            }
        }
    }
    let cols = usize::from(cols.max(1));
    let mut rows = Vec::new();
    for line in String::from_utf8_lossy(&text).split('\n') {
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            rows.push((Vec::new(), false));
            continue;
        }
        let n = chars.len().div_ceil(cols);
        for (k, row) in chars.chunks(cols).enumerate() {
            rows.push((row.to_vec(), k + 1 < n));
        }
    }
    rows
}

/// The text from `a` to `b` (both included, either order) of `rows`, as
/// `terminal.view.read_selection` returns it; `None` when a cell's row is
/// not in the buffer.
fn selection_text(rows: &[(Vec<char>, bool)], a: (u64, u16), b: (u64, u16)) -> Option<String> {
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let last = usize::try_from(end.0).ok()?;
    if last >= rows.len() {
        return None;
    }
    let first = usize::try_from(start.0).ok()?;
    let mut out = String::new();
    let mut line = String::new();
    for (r, (cells, wraps)) in rows.iter().enumerate().take(last + 1).skip(first) {
        let from = if r == first { usize::from(start.1) } else { 0 };
        let to = if r == last {
            usize::from(end.1) + 1
        } else {
            cells.len()
        };
        line.extend(cells.iter().take(to.min(cells.len())).skip(from));
        if r < last && !wraps {
            out.push_str(line.trim_end());
            out.push('\n');
            line.clear();
        }
    }
    out.push_str(line.trim_end());
    Some(out)
}

impl Inner {
    fn screen(&self, session: &str, terminal: &str) -> &[u8] {
        self.screens
            .get(&(session.to_owned(), terminal.to_owned()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn revision(&self, session: &str, terminal: &str) -> u64 {
        self.revisions
            .get(&(session.to_owned(), terminal.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    fn bump(&mut self, session: &str, terminal: &str) {
        *self
            .revisions
            .entry((session.to_owned(), terminal.to_owned()))
            .or_default() += 1;
    }

    fn full_for(&self, v: &FView, m: &ViewMember) -> FullFrame {
        let screen = self.screen(&v.session, &m.terminal);
        let mut data = CLEAR.to_vec();
        data.extend_from_slice(tail(screen));
        let facts = if v.mode == ViewMode::Rendered {
            let rows = buffer_rows(screen, m.cols.unwrap_or(v.cols)).len();
            FrameFacts {
                content_revision: Some(self.revision(&v.session, &m.terminal)),
                top_row: Some(rows.saturating_sub(usize::from(m.rows.unwrap_or(v.rows))) as u64),
                ..FrameFacts::default()
            }
        } else {
            FrameFacts::default()
        };
        FullFrame {
            terminal: m.terminal.clone(),
            data,
            cols: m.cols,
            rows: m.rows,
            facts,
        }
    }

    /// `full` frames of every member of one view.
    fn paint_all(&self, id: &str) {
        let Some(v) = self.views.get(id) else { return };
        for m in &v.membership.members {
            let _ = v.tx.full(self.full_for(v, m));
        }
    }

    /// Writes `data` to a terminal's screen and to every view showing it.
    fn write(&mut self, session: &str, terminal: &str, data: &[u8]) -> Vec<(String, &'static str)> {
        let screen = self
            .screens
            .entry((session.to_owned(), terminal.to_owned()))
            .or_default();
        screen.extend_from_slice(data);
        if screen.len() > 4 * SCREEN_TAIL {
            let cut = screen.len() - SCREEN_TAIL;
            screen.drain(..cut);
        }
        self.bump(session, terminal);
        self.push(session, terminal, data)
    }

    /// Sends `data` (already in the screen model) to every view showing
    /// the terminal.
    fn push(&self, session: &str, terminal: &str, data: &[u8]) -> Vec<(String, &'static str)> {
        let mut outcomes = Vec::new();
        for (id, v) in &self.views {
            if v.session != session || !v.connected {
                continue;
            }
            let Some(m) = v.membership.members.iter().find(|m| m.terminal == terminal) else {
                continue;
            };
            let what = match v.mode {
                ViewMode::Stream => match v.tx.append(terminal, data) {
                    Ok(Appended::Queued) => "queued",
                    Ok(Appended::Discarded) => "discarded",
                    Ok(Appended::Overflow) => {
                        // Discarded backlog: repaint from the screen model.
                        let _ = v.tx.full(self.full_for(v, m));
                        "overflow"
                    }
                    Err(_) => "closed",
                },
                _ => match v.tx.full(self.full_for(v, m)) {
                    Ok(()) => "full",
                    Err(_) => "closed",
                },
            };
            outcomes.push((id.clone(), what));
        }
        outcomes
    }

    fn prune(&mut self) {
        self.views.retain(|_, v| !v.tx.is_closed());
    }
}

impl FakeViews {
    pub fn new_shared() -> Arc<FakeViews> {
        Arc::new_cyclic(|me| FakeViews {
            inner: Mutex::new(Inner::default()),
            me: me.clone(),
        })
    }

    /// Replaces a terminal's whole screen with `frame` (a program that
    /// repaints): stream views get a clear and the frame, rendered views a
    /// `full` frame.
    pub(super) fn repaint(&self, session: &str, terminal: &str, frame: &[u8]) {
        let mut inner = self.inner.lock().unwrap();
        inner.prune();
        inner
            .screens
            .insert((session.to_owned(), terminal.to_owned()), frame.to_vec());
        inner.bump(session, terminal);
        let mut data = CLEAR.to_vec();
        data.extend_from_slice(frame);
        inner.push(session, terminal, &data);
    }

    /// A terminal's screen model (tests).
    #[cfg(test)]
    pub(super) fn screen_of(&self, session: &str, terminal: &str) -> Vec<u8> {
        self.inner.lock().unwrap().screen(session, terminal).to_vec()
    }

    /// Number of open views.
    pub fn open_count(&self) -> usize {
        let mut inner = self.inner.lock().unwrap();
        inner.prune();
        inner.views.len()
    }

    /// Opens a view (`Backend::open_view` of the fake).
    pub(super) fn open(
        self: &Arc<Self>,
        world: &FakeWorld,
        req: ViewRequest,
        tx: ViewSender,
    ) -> Result<ViewHandle, ApiError> {
        let sw = world
            .sessions
            .get(&req.session)
            .ok_or_else(|| stale(format!("no session {}", req.session)))?;
        if sw.stale {
            return Err(ApiError::new(
                ApiErrorCode::RuntimeOffline,
                "runtime is not reachable",
                Retry::Safe,
            ));
        }
        if super::epoch_str(sw) != req.epoch {
            return Err(stale("runtime epoch changed"));
        }
        if !sw
            .capabilities
            .iter()
            .any(|c| c == crate::backend::TERMINAL_VIEW_CAPABILITY)
        {
            return Err(ApiError::new(
                ApiErrorCode::CapabilityUnavailable,
                "terminal views are switched off for this session",
                Retry::Never,
            ));
        }
        let m = membership(sw, &req.target, req.cols, req.rows)
            .ok_or_else(|| stale("the view target is not in the current catalog"))?;
        let mut inner = self.inner.lock().unwrap();
        inner.prune();
        inner.next += 1;
        inner.opened += 1;
        let id = format!("v{}", inner.next);
        let mode = inner
            .modes
            .get(&req.session)
            .cloned()
            .unwrap_or_else(|| default_mode(&req.session));
        let view = FView {
            session: req.session.clone(),
            target: req.target.clone(),
            mode: mode.clone(),
            client_key: req.client_key.clone(),
            tx,
            cols: req.cols,
            rows: req.rows,
            connected: true,
            membership: m.clone(),
            theme: req.theme.clone(),
            inputs: Vec::new(),
            fail_next: None,
        };
        inner.views.insert(id.clone(), view);
        inner.paint_all(&id);
        Ok(ViewHandle {
            // Rendered views read selections from the screen model; a stream
            // view's client emulator holds the lines itself.
            read_selection: mode == ViewMode::Rendered,
            // Stream views take a size per terminal (recorded only).
            terminal_sizes: mode == ViewMode::Stream,
            mode,
            membership: m,
            control: Box::new(FakeViewControl {
                views: self.clone(),
                id,
            }),
            // Recorded only (`fake.view_inputs`): the fake has no native
            // size or focus to keep.
            visibility: true,
        })
    }

    /// Re-derives every view's membership after a world change.
    pub(super) fn refresh(&self, world: &FakeWorld) {
        let mut inner = self.inner.lock().unwrap();
        inner.prune();
        let ids: Vec<String> = inner.views.keys().cloned().collect();
        for id in ids {
            let v = &inner.views[&id];
            let Some(sw) = world.sessions.get(&v.session) else {
                continue;
            };
            match membership(sw, &v.target, v.cols, v.rows) {
                None => {
                    v.tx.close("target_gone", "the viewed tab or terminal is gone");
                    inner.views.remove(&id);
                }
                Some(m) if m != v.membership => {
                    let new: Vec<ViewMember> = m
                        .members
                        .iter()
                        .filter(|x| {
                            v.membership
                                .members
                                .iter()
                                .all(|o| o.terminal != x.terminal || o != *x)
                        })
                        .cloned()
                        .collect();
                    let _ = v.tx.members(m.clone());
                    for x in &new {
                        let _ = v.tx.full(inner.full_for(v, x));
                    }
                    inner.views.get_mut(&id).unwrap().membership = m;
                }
                Some(_) => {}
            }
        }
    }

    /// Native reconnect of every view of `session` (runtime restart).
    pub(super) fn restart(&self, session: &str) {
        let ids: Vec<String> = {
            let inner = self.inner.lock().unwrap();
            inner
                .views
                .iter()
                .filter(|(_, v)| v.session == session)
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.reset(&id, "native_disconnected", false);
        }
    }

    fn reset(&self, id: &str, code: &str, hold: bool) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().unwrap();
        let v = inner
            .views
            .get_mut(id)
            .ok_or_else(|| invalid(format!("no view {id}")))?;
        let _ = v.tx.reset(code);
        v.connected = false;
        drop(inner);
        if !hold {
            self.reconnect(id)?;
        }
        Ok(())
    }

    fn reconnect(&self, id: &str) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().unwrap();
        let v = inner
            .views
            .get_mut(id)
            .ok_or_else(|| invalid(format!("no view {id}")))?;
        v.connected = true;
        let _ = v.tx.connected();
        let _ = v.tx.members(v.membership.clone());
        inner.paint_all(id);
        Ok(())
    }

    fn input(&self, id: &str, input: ViewInput) -> Result<(), InputRefused> {
        let mut inner = self.inner.lock().unwrap();
        let v = inner
            .views
            .get_mut(id)
            .ok_or_else(|| InputRefused::new(RefusedReason::Closed, "the view is closed"))?;
        if let Some(r) = v.fail_next.take() {
            return Err(InputRefused::new(r, "scripted refusal"));
        }
        if !v.connected {
            return Err(InputRefused::new(
                RefusedReason::NotReady,
                "the native connection is down",
            ));
        }
        let terminal = match &input {
            ViewInput::Semantic { terminal, .. }
            | ViewInput::Bytes { terminal, .. }
            | ViewInput::Automatic { terminal, .. } => Some(terminal.clone()),
            _ => None,
        };
        if let Some(t) = &terminal {
            if !v.membership.contains(t) {
                return Err(InputRefused::new(
                    RefusedReason::TargetGone,
                    format!("terminal {t} is not in this view"),
                ));
            }
        }
        let fits = match &input {
            ViewInput::Semantic { .. } => v.mode == ViewMode::Rendered,
            ViewInput::Bytes { .. } | ViewInput::Automatic { .. } => v.mode == ViewMode::Stream,
            _ => true,
        };
        if !fits {
            return Err(InputRefused::new(
                RefusedReason::WrongMode,
                "input type does not fit the view mode",
            ));
        }
        v.inputs.push(input_json(&input));
        let session = v.session.clone();
        match input {
            ViewInput::Resize { cols, rows, .. } => {
                v.cols = cols;
                v.rows = rows;
            }
            ViewInput::Theme(ref t) => v.theme = t.clone(),
            ViewInput::Semantic { terminal, events } => {
                let echo = semantic_echo(&events);
                if !echo.is_empty() {
                    inner.write(&session, &terminal, &echo);
                }
            }
            ViewInput::Bytes { terminal, data } => {
                let echo: Vec<u8> = data
                    .iter()
                    .flat_map(|&b| {
                        if b == b'\r' {
                            vec![b'\r', b'\n']
                        } else {
                            vec![b]
                        }
                    })
                    .collect();
                inner.write(&session, &terminal, &echo);
            }
            _ => {}
        }
        Ok(())
    }

    fn read_selection(&self, id: &str, read: &SelectionRead) -> Result<String, ApiError> {
        let inner = self.inner.lock().unwrap();
        let v = inner
            .views
            .get(id)
            .ok_or_else(|| stale("the view is closed"))?;
        if v.mode != ViewMode::Rendered {
            return Err(crate::view::selection_unavailable());
        }
        if !v.connected {
            return Err(ApiError::new(
                ApiErrorCode::NativeNotReady,
                "the native connection is down",
                Retry::Safe,
            ));
        }
        let m = v
            .membership
            .members
            .iter()
            .find(|m| m.terminal == read.terminal)
            .ok_or_else(|| stale(format!("terminal {} is not in this view", read.terminal)))?;
        let content_stale =
            || ApiError::new(ApiErrorCode::ContentStale, "the terminal's content changed", Retry::Never);
        if read
            .content_revision
            .is_some_and(|r| r != inner.revision(&v.session, &m.terminal))
        {
            return Err(content_stale());
        }
        let rows = buffer_rows(inner.screen(&v.session, &m.terminal), m.cols.unwrap_or(v.cols));
        selection_text(
            &rows,
            (read.anchor.row, read.anchor.col),
            (read.cursor.row, read.cursor.col),
        )
        .ok_or_else(content_stale)
    }

    fn close(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(v) = inner.views.remove(id) {
            v.tx.close("closed", "closed by the client");
        }
    }

    // -----------------------------------------------------------------
    // Test control (`fake.*`)

    /// The view control methods; `None` for other methods.
    pub(super) fn control(&self, method: &str, p: &Value) -> Option<Result<Value, ApiError>> {
        let s = |k: &str| -> Result<String, ApiError> {
            p.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| invalid(format!("missing {k}")))
        };
        let bytes = || -> Result<Vec<u8>, ApiError> {
            if let Some(t) = p.get("text").and_then(Value::as_str) {
                return Ok(t.as_bytes().to_vec());
            }
            let d = p
                .get("data")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("missing text or data"))?;
            base64::engine::general_purpose::STANDARD
                .decode(d)
                .map_err(|e| invalid(e.to_string()))
        };
        let res = (|| -> Result<Value, ApiError> {
            match method {
                "fake.views" => {
                    let mut inner = self.inner.lock().unwrap();
                    inner.prune();
                    let views: Vec<Value> = inner
                        .views
                        .iter()
                        .map(|(id, v)| {
                            json!({
                                "view_id": id,
                                "session": v.session,
                                "target": match &v.target {
                                    ViewTarget::Tab(t) => json!({"tab_id": t}),
                                    ViewTarget::Terminal(t) => json!({"terminal_id": t}),
                                },
                                "tab_id": v.membership.tab,
                                "mode": v.mode.as_str(),
                                "client_key": v.client_key,
                                "cols": v.cols,
                                "rows": v.rows,
                                "connected": v.connected,
                                "members": v.membership.members.iter().map(|m| json!({
                                    "terminal_id": m.terminal, "cols": m.cols, "rows": m.rows
                                })).collect::<Vec<_>>(),
                                "theme": v.theme,
                                "inputs": v.inputs.len(),
                                "stats": {
                                    "fulls_pushed": v.tx.stats().fulls_pushed,
                                    "fulls_replaced": v.tx.stats().fulls_replaced,
                                    "stream_overflows": v.tx.stats().stream_overflows,
                                },
                            })
                        })
                        .collect();
                    Ok(json!({"open": views.len(), "opened": inner.opened, "views": views}))
                }
                "fake.view_inputs" => {
                    let id = s("view_id")?;
                    let inner = self.inner.lock().unwrap();
                    let v = inner
                        .views
                        .get(&id)
                        .ok_or_else(|| invalid(format!("no view {id}")))?;
                    Ok(json!(v.inputs))
                }
                "fake.view_mode" => {
                    let session = s("session")?;
                    let mode = ViewMode::from(s("mode")?);
                    self.inner.lock().unwrap().modes.insert(session, mode);
                    Ok(json!({}))
                }
                "fake.output" => {
                    let (session, terminal) = (s("session")?, s("terminal_id")?);
                    let data = bytes()?;
                    let out = self.inner.lock().unwrap().write(&session, &terminal, &data);
                    Ok(
                        json!({"views": out.into_iter().map(|(id, w)| json!({"view_id": id, "result": w})).collect::<Vec<_>>()}),
                    )
                }
                "fake.flood" => {
                    // `count` writes of `size` bytes, each ending in a marker
                    // `<marker>-<i>`; synchronous unless `every_ms` > 0.
                    let (session, terminal) = (s("session")?, s("terminal_id")?);
                    let count = p.get("count").and_then(Value::as_u64).unwrap_or(1);
                    let size = p.get("size").and_then(Value::as_u64).unwrap_or(1024) as usize;
                    let marker = p
                        .get("marker")
                        .and_then(Value::as_str)
                        .unwrap_or("frame")
                        .to_owned();
                    let every = p.get("every_ms").and_then(Value::as_u64).unwrap_or(0);
                    let chunk = move |i: u64| {
                        let tag = format!("{marker}-{i}\r\n");
                        let mut d = vec![b'.'; size.saturating_sub(tag.len())];
                        d.extend_from_slice(tag.as_bytes());
                        d
                    };
                    if every == 0 {
                        let mut results = BTreeMap::<&'static str, u64>::new();
                        for i in 0..count {
                            let data = chunk(i);
                            let out = self.inner.lock().unwrap().write(&session, &terminal, &data);
                            for (_, w) in out {
                                *results.entry(w).or_default() += 1;
                            }
                        }
                        return Ok(json!({"done": true, "results": results}));
                    }
                    // Paced: runs in the background; `fake.flood_status` reports it.
                    let me = self.self_arc()?;
                    let id = {
                        let mut inner = self.inner.lock().unwrap();
                        inner.next += 1;
                        let id = inner.next;
                        inner.floods.insert(id, Flood::default());
                        id
                    };
                    tokio::spawn(async move {
                        let mut tick = tokio::time::interval(Duration::from_millis(every));
                        for i in 0..count {
                            tick.tick().await;
                            let data = chunk(i);
                            let mut inner = me.inner.lock().unwrap();
                            let out = inner.write(&session, &terminal, &data);
                            let watched = inner.views.values().any(|v| v.session == session);
                            let f = inner.floods.entry(id).or_default();
                            f.written += 1;
                            for (_, w) in out {
                                *f.results.entry(w).or_default() += 1;
                            }
                            if !watched {
                                // Nobody watches any more.
                                break;
                            }
                        }
                        me.inner.lock().unwrap().floods.entry(id).or_default().done = true;
                    });
                    Ok(json!({"done": false, "flood_id": id}))
                }
                "fake.flood_status" => {
                    let id = p
                        .get("flood_id")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| invalid("missing flood_id"))?;
                    let inner = self.inner.lock().unwrap();
                    let f = inner
                        .floods
                        .get(&id)
                        .ok_or_else(|| invalid(format!("no flood {id}")))?;
                    Ok(json!({"written": f.written, "done": f.done, "results": f.results}))
                }
                "fake.view_frame" => {
                    let (id, terminal) = (s("view_id")?, s("terminal_id")?);
                    let data = bytes()?;
                    let inner = self.inner.lock().unwrap();
                    let v = inner
                        .views
                        .get(&id)
                        .ok_or_else(|| invalid(format!("no view {id}")))?;
                    let m = v.membership.members.iter().find(|m| m.terminal == terminal);
                    let cols = p.get("cols").and_then(Value::as_u64).map(|c| c as u16);
                    let rows = p.get("rows").and_then(Value::as_u64).map(|c| c as u16);
                    let r = v.tx.full(FullFrame {
                        terminal,
                        data,
                        cols: cols.or(m.and_then(|m| m.cols)),
                        rows: rows.or(m.and_then(|m| m.rows)),
                        facts: FrameFacts::default(),
                    });
                    Ok(json!({"ok": r.is_ok()}))
                }
                "fake.effect" => {
                    let id = s("view_id")?;
                    let count = p.get("count").and_then(Value::as_u64).unwrap_or(1);
                    let kind = s("kind")?;
                    let terminal = p
                        .get("terminal_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let text = p
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let effect = |i: u64| match kind.as_str() {
                        "clipboard" => Ok(Effect::Clipboard {
                            terminal: terminal.clone(),
                            text: if count > 1 {
                                format!("{text}{i}")
                            } else {
                                text.clone()
                            },
                        }),
                        "bell" => Ok(Effect::Bell {
                            terminal: terminal.clone(),
                            count: i as u32 + 1,
                        }),
                        "title" => Ok(Effect::Title {
                            title: (!text.is_empty()).then(|| text.clone()),
                        }),
                        "notification" => Ok(Effect::Notification {
                            message: text.clone(),
                            body: None,
                            level: None,
                        }),
                        other => Err(invalid(format!("unknown effect {other}"))),
                    };
                    let inner = self.inner.lock().unwrap();
                    let v = inner
                        .views
                        .get(&id)
                        .ok_or_else(|| invalid(format!("no view {id}")))?;
                    let mut pushed = 0u64;
                    for i in 0..count {
                        if v.tx.effect(effect(i)?).is_err() {
                            break;
                        }
                        pushed += 1;
                    }
                    Ok(json!({"pushed": pushed, "closed": v.tx.is_closed()}))
                }
                "fake.view_reset" => {
                    let id = s("view_id")?;
                    let code = p
                        .get("code")
                        .and_then(Value::as_str)
                        .unwrap_or("native_disconnected")
                        .to_owned();
                    let hold = p.get("hold").and_then(Value::as_bool).unwrap_or(false);
                    self.reset(&id, &code, hold)?;
                    Ok(json!({}))
                }
                "fake.view_reconnect" => {
                    self.reconnect(&s("view_id")?)?;
                    Ok(json!({}))
                }
                "fake.view_close" => {
                    let id = s("view_id")?;
                    let code = p
                        .get("code")
                        .and_then(Value::as_str)
                        .unwrap_or("native_closed");
                    let mut inner = self.inner.lock().unwrap();
                    let v = inner
                        .views
                        .remove(&id)
                        .ok_or_else(|| invalid(format!("no view {id}")))?;
                    v.tx.close(code, "closed by the fake backend");
                    Ok(json!({}))
                }
                "fake.view_input_fail" => {
                    let id = s("view_id")?;
                    let reason = match s("reason")?.as_str() {
                        "not_ready" => RefusedReason::NotReady,
                        "target_gone" => RefusedReason::TargetGone,
                        "outcome_unknown" => RefusedReason::OutcomeUnknown,
                        "invalid" => RefusedReason::Invalid,
                        other => return Err(invalid(format!("unknown reason {other}"))),
                    };
                    let mut inner = self.inner.lock().unwrap();
                    inner
                        .views
                        .get_mut(&id)
                        .ok_or_else(|| invalid(format!("no view {id}")))?
                        .fail_next = Some(reason);
                    Ok(json!({}))
                }
                "fake.view_members" => {
                    // Overrides a view's membership (e.g. a geometry change).
                    let id = s("view_id")?;
                    let members: Vec<ViewMember> = p
                        .get("members")
                        .and_then(Value::as_array)
                        .ok_or_else(|| invalid("missing members"))?
                        .iter()
                        .map(|m| ViewMember {
                            terminal: m["terminal_id"].as_str().unwrap_or_default().to_owned(),
                            cols: m["cols"].as_u64().map(|c| c as u16),
                            rows: m["rows"].as_u64().map(|c| c as u16),
                        })
                        .collect();
                    let mut inner = self.inner.lock().unwrap();
                    let v = inner
                        .views
                        .get_mut(&id)
                        .ok_or_else(|| invalid(format!("no view {id}")))?;
                    let m = Membership {
                        tab: v.membership.tab.clone(),
                        members,
                    };
                    v.membership = m.clone();
                    let _ = v.tx.members(m);
                    inner.paint_all(&id);
                    Ok(json!({}))
                }
                _ => Err(invalid(format!("unknown method {method}"))),
            }
        })();
        Self::is_control_method(method).then_some(res)
    }

    pub(super) fn is_control_method(method: &str) -> bool {
        matches!(
            method,
            "fake.views"
                | "fake.view_inputs"
                | "fake.view_mode"
                | "fake.output"
                | "fake.flood"
                | "fake.flood_status"
                | "fake.view_frame"
                | "fake.effect"
                | "fake.view_reset"
                | "fake.view_reconnect"
                | "fake.view_close"
                | "fake.view_input_fail"
                | "fake.view_members"
        )
    }

    fn self_arc(&self) -> Result<Arc<FakeViews>, ApiError> {
        self.me
            .upgrade()
            .ok_or_else(|| invalid("views are not shared"))
    }
}

struct FakeViewControl {
    views: Arc<FakeViews>,
    id: String,
}

impl ViewControl for FakeViewControl {
    fn input(&self, input: ViewInput) -> BoxFuture<'_, Result<(), InputRefused>> {
        let r = self.views.input(&self.id, input);
        Box::pin(async move { r })
    }

    fn read_selection(&self, read: SelectionRead) -> BoxFuture<'_, Result<String, ApiError>> {
        let r = self.views.read_selection(&self.id, &read);
        Box::pin(async move { r })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.views.close(&self.id);
        Box::pin(async {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{view_channel, ViewItem, ViewLimits};
    use tokio::sync::Notify;
    use yahui_protocol::terminal::CellPoint;

    fn light() -> Theme {
        Theme {
            appearance: "light".into(),
            foreground: "#24292f".into(),
            background: "#ffffff".into(),
            palette: Vec::new(),
        }
    }

    fn open(
        fv: &Arc<FakeViews>,
        w: &FakeWorld,
        session: &str,
        target: ViewTarget,
    ) -> (ViewHandle, crate::view::ViewEvents) {
        let (tx, rx) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
        let epoch = super::super::epoch_str(&w.sessions[session]);
        let h = fv
            .open(
                w,
                ViewRequest {
                    session: session.into(),
                    epoch,
                    target,
                    cols: 81,
                    rows: 24,
                    terminals: Vec::new(),
                    theme: light(),
                    client_key: "c".into(),
                },
                tx,
            )
            .unwrap();
        (h, rx)
    }

    #[test]
    fn tab_view_members_follow_the_layout() {
        let fv = FakeViews::new_shared();
        let w = FakeWorld::seed();
        let (h, rx) = open(&fv, &w, "main", ViewTarget::Tab("tab-1".into()));
        assert_eq!(h.mode, ViewMode::Stream);
        let ms: Vec<_> = h
            .membership
            .members
            .iter()
            .map(|m| (m.terminal.as_str(), m.cols, m.rows))
            .collect();
        assert_eq!(
            ms,
            [
                ("term-1", Some(40), Some(24)),
                ("term-2", Some(40), Some(24))
            ]
        );
        // Initial full frames.
        assert!(matches!(rx.pop(), Some(ViewItem::Full(f)) if f.terminal == "term-1"));
        assert!(matches!(rx.pop(), Some(ViewItem::Full(f)) if f.terminal == "term-2"));
        // A terminal inside a tab is that tab's view, filtered.
        let (h, _) = open(&fv, &w, "lite", ViewTarget::Terminal("term-1".into()));
        assert_eq!(h.mode, ViewMode::Rendered);
        assert_eq!(h.membership.tab.as_deref(), Some("tab-1"));
        // Unplaced terminal alone; finished terminal is gone.
        let (h, _) = open(&fv, &w, "main", ViewTarget::Terminal("term-5".into()));
        assert_eq!(h.membership.tab, None);
        let (tx, _rx) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
        let e = fv
            .open(
                &w,
                ViewRequest {
                    session: "main".into(),
                    epoch: "e1".into(),
                    target: ViewTarget::Terminal("term-7".into()),
                    cols: 80,
                    rows: 24,
                    terminals: Vec::new(),
                    theme: light(),
                    client_key: "c".into(),
                },
                tx,
            )
            .err()
            .unwrap();
        assert_eq!(e.code, ApiErrorCode::TargetStale);
    }

    #[test]
    fn output_is_appended_in_stream_mode_and_repainted_in_rendered_mode() {
        let fv = FakeViews::new_shared();
        let w = FakeWorld::seed();
        let (_h, rx) = open(&fv, &w, "main", ViewTarget::Terminal("term-1".into()));
        let (_h2, rx2) = open(&fv, &w, "lite", ViewTarget::Terminal("term-1".into()));
        while rx.pop().is_some() {}
        while rx2.pop().is_some() {}
        fv.inner.lock().unwrap().write("main", "term-1", b"hello");
        assert!(matches!(rx.pop(), Some(ViewItem::Append { data, .. }) if data == b"hello"));
        assert!(rx2.pop().is_none(), "other session");
        fv.inner.lock().unwrap().write("lite", "term-1", b"hi");
        assert!(
            matches!(rx2.pop(), Some(ViewItem::Full(f)) if f.data.ends_with(b"hi") && f.data.starts_with(CLEAR))
        );
    }

    /// A rendered view reads the text between two cells as the terminal
    /// holds it: a line wrapped at the view's width comes back as one line,
    /// written newlines and empty lines stay, a selection inside a wrapped
    /// line returns only its cells; the frame says which buffer row its
    /// first row is and which content revision it shows.
    #[tokio::test]
    async fn rendered_views_read_selections_with_wrapped_lines_joined() {
        let fv = FakeViews::new_shared();
        let w = FakeWorld::seed();
        let (tx, rx) = view_channel(ViewLimits::default(), Arc::new(Notify::new()));
        let h = fv
            .open(
                &w,
                ViewRequest {
                    session: "lite".into(),
                    epoch: super::super::epoch_str(&w.sessions["lite"]),
                    target: ViewTarget::Terminal("term-1".into()),
                    cols: 10,
                    rows: 3,
                    terminals: Vec::new(),
                    theme: light(),
                    client_key: "c".into(),
                },
                tx,
            )
            .unwrap();
        assert!(h.read_selection);
        while rx.pop().is_some() {}
        // Rows at 10 columns: "$ echo abc" "defghijklm" "nop" (one line,
        // wrapped twice), "", "  next", "$ ".
        fv.repaint("lite", "term-1", b"$ echo abcdefghijklmnop\r\n\r\n  next   \r\n$ ");
        let Some(ViewItem::Full(f)) = rx.pop() else { panic!("a frame") };
        assert_eq!(f.facts.top_row, Some(3), "6 rows, the last 3 on screen");
        let rev = f.facts.content_revision.expect("a content revision");
        let read = |a: (u64, u16), b: (u64, u16), content_revision| SelectionRead {
            terminal: "term-1".into(),
            anchor: CellPoint { row: a.0, col: a.1 },
            cursor: CellPoint { row: b.0, col: b.1 },
            content_revision,
        };
        let all = h.control.read_selection(read((0, 0), (5, 1), Some(rev))).await;
        assert_eq!(all.unwrap(), "$ echo abcdefghijklmnop\n\n  next\n$");
        // From inside the wrapped line, cells given end first.
        let part = h.control.read_selection(read((1, 3), (0, 7), None)).await;
        assert_eq!(part.unwrap(), "abcdefg");
        let stale = h.control.read_selection(read((0, 0), (1, 0), Some(rev + 1))).await;
        assert_eq!(stale.unwrap_err().code, ApiErrorCode::ContentStale);
        let gone = h.control.read_selection(read((0, 0), (9, 0), None)).await;
        assert_eq!(gone.unwrap_err().code, ApiErrorCode::ContentStale);
        let other = h.control.read_selection(SelectionRead {
            terminal: "term-9".into(),
            ..read((0, 0), (0, 1), None)
        });
        assert_eq!(other.await.unwrap_err().code, ApiErrorCode::TargetStale);
        // A stream view's client copies from its own emulator.
        let (s, _) = open(&fv, &w, "main", ViewTarget::Terminal("term-1".into()));
        assert!(!s.read_selection);
        let r = s.control.read_selection(read((0, 0), (0, 1), None)).await;
        assert_eq!(r.unwrap_err().code, ApiErrorCode::CapabilityUnavailable);
    }
}
