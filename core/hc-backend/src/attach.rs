//! A viewer on one terminal: `terminal.attach` on the backend's framed
//! connection (herdr-core `schema/README.md` "Attach streams").
//!
//! What the core offers, and what this wrapper does with it:
//!
//! - Output: first paint (screen, optional history, modes, latest 7501
//!   report and title, `CSI ?9001h|l`), then the program's raw output minus
//!   queries the core answered. Delivered as [`AttachItem::FirstPaint`] (the
//!   first DATA frame; the core sends at most 16 KiB per frame, so a longer
//!   paint continues in the following `Bytes`) then [`AttachItem::Bytes`].
//!   A viewer that falls more than 4 MiB behind gets a fresh paint in the
//!   byte stream (it starts with CAN, `0x18`), not a separate item.
//! - Attaching at a size other than the terminal's resizes it at once
//!   (viewers.rs `attach` → `apply_size`, before the first paint): the
//!   core's grid is cut to the new size and the program gets SIGWINCH. What
//!   the screen then shows is the program's redraw, which can leave out
//!   transient text it drew before (vim's `"file" [New]` message is gone
//!   after a resize). Nothing is lost on the stream and no repaint request
//!   is needed; a viewer just keeps reading.
//! - Flow control: 256 KiB of credit to start; this wrapper returns credit
//!   for each DATA frame when the caller takes it from [`Attachment::next`],
//!   so a caller that stops reading stops the stream (and only it).
//! - Keys: the attach channel takes raw bytes only ("The core never encodes
//!   keys"). Semantic keys go through `terminal.keys` ([`Attachment::keys`]),
//!   which encodes them with the program's current modes (Ghostty's key
//!   encoder: cursor-key mode, kitty keyboard, modifyOtherKeys) but waits for
//!   ~3 s without human typing on that terminal (`HC_QUIET_MS`) and does not
//!   count as activity.
//! - Text and paste: raw bytes on the channel. The core brackets pastes only
//!   in `terminal.send`; here [`Attachment::paste`] brackets when the program
//!   turned mode 2004 on, tracked from the stream by [`Modes`].
//! - Resize, focus: RESIZE and FOCUS frames. The last active viewer (attached,
//!   typed, resized, gained focus) sets the size; FOCUS reaches the program
//!   as `CSI I`/`CSI O` only when it turned mode 1004 on.
//! - Mouse: no core API. [`Attachment::mouse`] encodes SGR (1006) or X10
//!   reports from the tracked mouse modes and sends them as bytes.
//! - Observers (`observe: true`) never type or resize: the core ignores
//!   their DATA/RESIZE/FOCUS; this wrapper refuses them up front.
//! - Automatic replies (an emulator's answers to DA/DSR/XTGETTCAP/kitty
//!   queries): [`Attachment::automatic`] sends AUTOMATIC_INPUT when both the
//!   core's `hello.features` and the attach reply confirm `automatic_input`,
//!   else DATA (the README's legacy fallback). They reach the program
//!   unchanged but are not activity: they do not take size or display
//!   ownership (viewers.rs `viewer_input`).
//! - Display facts (default colors, cursor color, cell size): the attach's
//!   `display` and later [`Attachment::facts`] (FACTS). The most recently
//!   active typing viewer's facts answer the program's color queries
//!   (OSC 10/11/12) and cell-size queries (viewers.rs `apply_size`).
//! - `resumed: true` attaches without counting as activity: the viewer sets
//!   the size only once it is active again (api/types.rs `AttachParams`;
//!   used by the core's own relay when it reattaches after a dropped line).

use std::sync::Arc;

use hc_client::client::Client;
use hc_client::{Stream, wire};
use serde_json::{Value, json};
use yahui_protocol::{ApiError, Retry};

use crate::backend::Backend;
use crate::error;

#[derive(Clone, Debug)]
pub struct AttachOptions {
    pub cols: u16,
    pub rows: u16,
    /// Watch only: never type or resize.
    pub observe: bool,
    /// Scrollback lines to show first (main screen only).
    pub history: u32,
    /// Back after a drop: not activity; sets the size only once active again.
    pub resumed: bool,
    /// This viewer's display facts, used to answer color and cell-size queries.
    pub display: Option<Display>,
}

impl AttachOptions {
    /// A typing viewer at this size (not resumed, no display facts, no history).
    pub fn new(cols: u16, rows: u16) -> AttachOptions {
        AttachOptions { cols, rows, observe: false, history: 0, resumed: false, display: None }
    }
}

/// What a viewer's own terminal looks like (herdr-core viewers.rs `Display`):
/// sent with the attach and in FACTS frames.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Display {
    /// Default foreground as `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<String>,
    /// Default background as `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    /// Cursor color as `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Cell size in pixels: `[width, height]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<[u32; 2]>,
}

/// One item of the stream, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttachItem {
    FirstPaint(Vec<u8>),
    Bytes(Vec<u8>),
    /// The terminal's grid changed (observers that asked for resize notifications).
    Resized { cols: u16, rows: u16 },
    Closed(CloseReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// The core ended the stream: `reason` as in the terminal record
    /// (`exited`, `killed`, `server_stop`, `signaled`, ...); empty when it
    /// answered our own detach.
    Core { reason: String, exit_code: Option<i64>, signal: Option<i64> },
    /// The connection to the core dropped (the program most likely runs on:
    /// attach again).
    ConnectionLost,
}

/// Modifier keys of a semantic key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_: bool,
}

/// A named key, as `terminal.keys` knows them (herdr-core `keys.rs` `key_code`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyName {
    /// `a`-`z`, `0`-`9`, and `` ` \ [ ] , = - . ' ; / `` and space.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// F1..F12.
    F(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: KeyName,
    pub mods: Mods,
}

impl Key {
    pub fn plain(name: KeyName) -> Key {
        Key { name, mods: Mods::default() }
    }

    pub fn ctrl(c: char) -> Key {
        Key { name: KeyName::Char(c), mods: Mods { ctrl: true, ..Default::default() } }
    }

    /// The `terminal.keys` spelling (`ctrl+shift+tab`); `None` for a key the
    /// core cannot name (send it as text instead).
    pub fn core_name(&self) -> Option<String> {
        let base = match &self.name {
            KeyName::Char(' ') => "space".to_owned(),
            KeyName::Char('\\') => "backslash".to_owned(),
            KeyName::Char(c) if c.is_ascii_lowercase() || c.is_ascii_digit() || "`[],=-.';/".contains(*c) => c.to_string(),
            KeyName::Char(c) if c.is_ascii_uppercase() => {
                // Upper case is shift + the letter, as the core encodes it.
                let mut k = self.clone();
                k.name = KeyName::Char(c.to_ascii_lowercase());
                k.mods.shift = true;
                return k.core_name();
            }
            KeyName::Char(_) => return None,
            KeyName::Enter => "enter".into(),
            KeyName::Tab => "tab".into(),
            KeyName::Backspace => "backspace".into(),
            KeyName::Escape => "esc".into(),
            KeyName::Delete => "delete".into(),
            KeyName::Insert => "insert".into(),
            KeyName::Home => "home".into(),
            KeyName::End => "end".into(),
            KeyName::PageUp => "pageup".into(),
            KeyName::PageDown => "pagedown".into(),
            KeyName::Up => "up".into(),
            KeyName::Down => "down".into(),
            KeyName::Left => "left".into(),
            KeyName::Right => "right".into(),
            KeyName::F(n) if (1..=12).contains(n) => format!("f{n}"),
            KeyName::F(_) => return None,
        };
        let mut s = String::new();
        for (on, m) in [(self.mods.shift, "shift+"), (self.mods.ctrl, "ctrl+"), (self.mods.alt, "alt+"), (self.mods.super_, "super+")] {
            if on {
                s.push_str(m);
            }
        }
        s.push_str(&base);
        Some(s)
    }
}

/// Input-relevant terminal modes, tracked from the output stream (the first
/// paint replays the program's modes after resetting them, herdr-core
/// `ghostty-vt` `Terminal::paint`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    /// DECCKM (`?1`): arrows send `ESC O x`.
    pub app_cursor: bool,
    /// `?2004`.
    pub bracketed_paste: bool,
    /// `?1004`.
    pub focus_reports: bool,
    /// `?1000`/`?1002`/`?1003` (0 when off, else the highest on).
    pub mouse: u16,
    /// `?1006`.
    pub mouse_sgr: bool,
    /// Kitty keyboard flags of the active screen.
    pub kitty_flags: u32,
    /// `?1049`/`?1047`/`?47`.
    pub alt_screen: bool,
    /// `?9001` (ConPTY's win32-input-mode).
    pub win32_input: bool,
}

/// A small VT scanner for the modes above, robust to sequences split across
/// frames; strings (OSC, DCS, APC, PM, SOS) are skipped whole.
#[derive(Clone, Debug, Default)]
pub struct ModeTracker {
    pub modes: Modes,
    state: Scan,
    seq: Vec<u8>,
    kitty_main: Vec<u32>,
    kitty_alt: Vec<u32>,
    main_flags: u32,
    mouse_on: [bool; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Scan {
    #[default]
    Ground,
    Esc,
    Csi,
    Str,
    StrEsc,
}

impl ModeTracker {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match self.state {
                Scan::Ground => {
                    if b == 0x1b {
                        self.state = Scan::Esc;
                    } else if b == 0x9b {
                        self.state = Scan::Csi;
                        self.seq.clear();
                    }
                }
                Scan::Esc => match b {
                    b'[' => {
                        self.state = Scan::Csi;
                        self.seq.clear();
                    }
                    b']' | b'P' | b'_' | b'^' | b'X' => self.state = Scan::Str,
                    b'c' => {
                        *self = ModeTracker::default();
                    }
                    0x1b => {}
                    _ => self.state = Scan::Ground,
                },
                Scan::Csi => {
                    if b == 0x18 || b == 0x1a {
                        self.state = Scan::Ground;
                    } else if b == 0x1b {
                        self.state = Scan::Esc;
                    } else if (0x40..=0x7e).contains(&b) {
                        self.state = Scan::Ground;
                        let params = std::mem::take(&mut self.seq);
                        self.csi(&params, b);
                    } else if self.seq.len() < 256 {
                        self.seq.push(b);
                    }
                }
                Scan::Str => match b {
                    0x07 | 0x18 | 0x1a => self.state = Scan::Ground,
                    0x1b => self.state = Scan::StrEsc,
                    _ => {}
                },
                Scan::StrEsc => self.state = if b == b'\\' { Scan::Ground } else { Scan::Str },
            }
        }
    }

    fn kitty_stack(&mut self) -> &mut Vec<u32> {
        if self.modes.alt_screen { &mut self.kitty_alt } else { &mut self.kitty_main }
    }

    fn csi(&mut self, params: &[u8], fin: u8) {
        let Ok(text) = std::str::from_utf8(params) else { return };
        let (prefix, body) = match text.chars().next() {
            Some(p @ ('?' | '>' | '<' | '=')) => (Some(p), &text[1..]),
            _ => (None, text),
        };
        let nums: Vec<u32> = body.split(';').map(|n| n.parse().unwrap_or(0)).collect();
        match (prefix, fin) {
            (Some('?'), b'h' | b'l') => {
                let on = fin == b'h';
                for n in nums {
                    self.dec(n, on);
                }
            }
            (Some('>'), b'u') => {
                let flags = nums.first().copied().unwrap_or(0);
                let cur = self.modes.kitty_flags;
                self.kitty_stack().push(cur);
                self.modes.kitty_flags = flags;
            }
            (Some('<'), b'u') => {
                let n = nums.first().copied().filter(|n| *n > 0).unwrap_or(1);
                let mut flags = self.modes.kitty_flags;
                for _ in 0..n {
                    flags = self.kitty_stack().pop().unwrap_or(0);
                }
                self.modes.kitty_flags = flags;
            }
            (Some('='), b'u') => {
                let flags = nums.first().copied().unwrap_or(0);
                let mode = nums.get(1).copied().unwrap_or(1);
                self.modes.kitty_flags = match mode {
                    2 => self.modes.kitty_flags | flags,
                    3 => self.modes.kitty_flags & !flags,
                    _ => flags,
                };
            }
            _ => {}
        }
        // `CSI ! p` (soft reset) leaves the modes tracked here alone except
        // cursor keys; the first paint sets every one of them explicitly.
        if text == "!" && fin == b'p' {
            self.modes.app_cursor = false;
        }
    }

    fn dec(&mut self, n: u32, on: bool) {
        match n {
            1 => self.modes.app_cursor = on,
            2004 => self.modes.bracketed_paste = on,
            1004 => self.modes.focus_reports = on,
            1006 => self.modes.mouse_sgr = on,
            9001 => self.modes.win32_input = on,
            1000 | 1002 | 1003 => {
                let i = match n {
                    1000 => 0,
                    1002 => 1,
                    _ => 2,
                };
                self.mouse_on[i] = on;
                self.modes.mouse = if self.mouse_on[2] {
                    1003
                } else if self.mouse_on[1] {
                    1002
                } else if self.mouse_on[0] {
                    1000
                } else {
                    0
                };
            }
            // Each screen keeps its own kitty flags; the alternate one starts fresh.
            1049 | 1047 | 47 if self.modes.alt_screen != on => {
                self.modes.alt_screen = on;
                if on {
                    self.main_flags = self.modes.kitty_flags;
                    self.modes.kitty_flags = 0;
                    self.kitty_alt.clear();
                } else {
                    self.modes.kitty_flags = self.main_flags;
                }
            }
            _ => {}
        }
    }
}

/// A mouse event in cells (0-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    /// 0 left, 1 middle, 2 right.
    pub button: u8,
    pub column: u16,
    pub row: u16,
    pub mods: Mods,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Press,
    Release,
    /// Motion with `button` held (reported with mode 1002 or 1003).
    Drag,
    /// Motion without a button (mode 1003 only).
    Move,
    WheelUp,
    WheelDown,
}

/// The bytes a terminal sends for a mouse event under `modes` (xterm
/// encodings, SGR when 1006 is on); `None` when the program did not ask for it.
pub fn encode_mouse(modes: &Modes, e: &MouseEvent) -> Option<Vec<u8>> {
    let wanted = match e.kind {
        MouseKind::Press | MouseKind::Release | MouseKind::WheelUp | MouseKind::WheelDown => modes.mouse >= 1000,
        MouseKind::Drag => modes.mouse >= 1002,
        MouseKind::Move => modes.mouse >= 1003,
    };
    if !wanted {
        return None;
    }
    let mut code: u32 = match e.kind {
        MouseKind::WheelUp => 64,
        MouseKind::WheelDown => 65,
        MouseKind::Move => 3 + 32,
        MouseKind::Drag => u32::from(e.button.min(2)) + 32,
        MouseKind::Release if !modes.mouse_sgr => 3,
        _ => u32::from(e.button.min(2)),
    };
    if e.mods.shift {
        code += 4;
    }
    if e.mods.alt {
        code += 8;
    }
    if e.mods.ctrl {
        code += 16;
    }
    let (x, y) = (u32::from(e.column) + 1, u32::from(e.row) + 1);
    if modes.mouse_sgr {
        let fin = if e.kind == MouseKind::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{x};{y}{fin}").into_bytes());
    }
    if x > 223 || y > 223 {
        return None;
    }
    Some(vec![0x1b, b'[', b'M', (32 + code) as u8, (32 + x) as u8, (32 + y) as u8])
}

/// A paste as a terminal sends it (herdr-core `input.rs` `paste`): bracketed
/// when the program asked, with any end marker inside removed.
pub fn encode_paste(bracketed: bool, text: &str) -> Vec<u8> {
    let text = text.replace("\x1b[201~", "");
    if bracketed { format!("\x1b[200~{text}\x1b[201~").into_bytes() } else { text.into_bytes() }
}

/// A viewer on one terminal.
pub struct Attachment {
    client: Arc<Client>,
    backend: Backend,
    stream: Stream,
    pub address: String,
    pub observe: bool,
    pub channel: u32,
    /// The record as the attach reply gave it.
    pub terminal: Value,
    pub automatic_input: bool,
    pub resize_notifications: bool,
    tracker: ModeTracker,
    painted: bool,
    closed: bool,
}

impl Backend {
    /// Opens a viewer on a terminal of this machine.
    pub async fn attach(&self, address: &str, options: AttachOptions) -> Result<Attachment, ApiError> {
        let client = self.client()?;
        let mut params = json!({
            "terminal": address,
            "cols": options.cols,
            "rows": options.rows,
            "observe": options.observe,
            "history": options.history,
            "resize_notifications": options.observe,
            "resumed": options.resumed,
        });
        if let Some(d) = &options.display {
            params["display"] = serde_json::to_value(d).unwrap_or(Value::Null);
        }
        let r = client.call_raw("terminal.attach", params).await.map_err(|e| error::from_core("terminal.attach", e))?;
        let channel = r["channel"].as_u64().ok_or_else(|| ApiError::new("backend_error", "attach returned no channel", Retry::Never))? as u32;
        let stream = client.stream(channel);
        let features = self.snapshot().hello_features;
        Ok(Attachment {
            client,
            backend: self.clone(),
            stream,
            address: address.to_owned(),
            observe: options.observe,
            channel,
            automatic_input: features.iter().any(|f| f == "automatic_input") && r["automatic_input"] == true,
            resize_notifications: r["resize_notifications"] == true,
            terminal: r["terminal"].clone(),
            tracker: ModeTracker::default(),
            painted: false,
            closed: false,
        })
    }
}

impl Attachment {
    /// The next item; `None` after `Closed`.
    pub async fn next(&mut self) -> Option<AttachItem> {
        if self.closed {
            return None;
        }
        loop {
            let Some(frame) = self.stream.recv().await else {
                self.closed = true;
                return Some(AttachItem::Closed(CloseReason::ConnectionLost));
            };
            match frame.kind {
                wire::DATA => {
                    let _ = self.stream.credit(frame.payload.len() as u32);
                    self.tracker.feed(&frame.payload);
                    if !self.painted {
                        self.painted = true;
                        return Some(AttachItem::FirstPaint(frame.payload));
                    }
                    return Some(AttachItem::Bytes(frame.payload));
                }
                wire::RESIZE if frame.payload.len() >= 4 => {
                    let p = &frame.payload;
                    return Some(AttachItem::Resized {
                        cols: u16::from_le_bytes([p[0], p[1]]),
                        rows: u16::from_le_bytes([p[2], p[3]]),
                    });
                }
                wire::CLOSE => {
                    self.closed = true;
                    let v: Value = serde_json::from_slice(&frame.payload).unwrap_or(Value::Null);
                    return Some(AttachItem::Closed(CloseReason::Core {
                        reason: v["reason"].as_str().unwrap_or_default().to_owned(),
                        exit_code: v["exit_code"].as_i64(),
                        signal: v["signal"].as_i64(),
                    }));
                }
                _ => {}
            }
        }
    }

    /// The input modes the program has set, as far as the stream showed them.
    pub fn modes(&self) -> &Modes {
        &self.tracker.modes
    }

    fn typing(&self) -> Result<(), ApiError> {
        if self.observe {
            return Err(error::invalid("an observing viewer cannot type, resize or take focus"));
        }
        if self.closed {
            return Err(ApiError::new("stream_closed", "the stream is closed", Retry::Never));
        }
        Ok(())
    }

    fn send(&self, kind: u8, payload: &[u8]) -> Result<(), ApiError> {
        self.stream.send(kind, payload).map_err(|_| error::offline())
    }

    /// UTF-8 text, as typed.
    pub fn text(&self, text: &str) -> Result<(), ApiError> {
        self.typing()?;
        self.send(wire::DATA, text.as_bytes())
    }

    /// Raw bytes as a person's input (already encoded by the caller).
    pub fn bytes(&self, bytes: &[u8]) -> Result<(), ApiError> {
        self.typing()?;
        self.send(wire::DATA, bytes)
    }

    /// The emulator's automatic replies (not human input): AUTOMATIC_INPUT
    /// when the path confirmed it, else DATA (which then counts as activity).
    pub fn automatic(&self, bytes: &[u8]) -> Result<(), ApiError> {
        self.typing()?;
        let kind = if self.automatic_input { wire::AUTOMATIC_INPUT } else { wire::DATA };
        self.send(kind, bytes)
    }

    /// New display facts (FACTS). Fields left `None` keep their last value.
    pub fn facts(&self, display: &Display) -> Result<(), ApiError> {
        if self.closed {
            return Err(ApiError::new("stream_closed", "the stream is closed", Retry::Never));
        }
        let body = serde_json::to_vec(display).map_err(|e| error::invalid(e.to_string()))?;
        self.send(wire::FACTS, &body)
    }

    /// A paste, bracketed when the program asked for it.
    pub fn paste(&self, text: &str) -> Result<(), ApiError> {
        self.typing()?;
        self.send(wire::DATA, &encode_paste(self.tracker.modes.bracketed_paste, text))
    }

    /// Semantic keys through the core's own encoder (`terminal.keys`). Keys
    /// the core cannot name fail with `invalid_input` before anything is sent.
    /// The core waits for ~3 s without human typing on this terminal first.
    pub async fn keys(&self, keys: &[Key]) -> Result<(), ApiError> {
        self.typing()?;
        let mut names = Vec::new();
        for k in keys {
            names.push(k.core_name().ok_or_else(|| error::invalid(format!("herdr-core has no name for key {k:?}")))?);
        }
        self.backend.call("terminal.keys", json!({"terminal": self.address, "keys": names})).await.map(|_| ())
    }

    /// A mouse event, encoded for the program's mouse modes; `Ok(false)`
    /// when the program does not take that event.
    pub fn mouse(&self, e: &MouseEvent) -> Result<bool, ApiError> {
        self.typing()?;
        match encode_mouse(&self.tracker.modes, e) {
            Some(bytes) => self.send(wire::DATA, &bytes).map(|_| true),
            None => Ok(false),
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), ApiError> {
        self.typing()?;
        let mut p = cols.to_le_bytes().to_vec();
        p.extend(rows.to_le_bytes());
        self.send(wire::RESIZE, &p)
    }

    pub fn focus(&self, focused: bool) -> Result<(), ApiError> {
        self.typing()?;
        self.send(wire::FOCUS, &[focused as u8])
    }

    /// Sends a frame without this wrapper's checks (to observe what the core
    /// itself does with it, e.g. an observer's input).
    #[doc(hidden)]
    pub fn send_unchecked(&self, kind: u8, payload: &[u8]) -> Result<(), ApiError> {
        self.send(kind, payload)
    }

    /// Detaches (the core answers with an empty CLOSE).
    pub fn close(&mut self) {
        if !self.closed {
            let _ = self.send(wire::CLOSE, &[]);
        }
    }

    pub fn connection(&self) -> &Arc<Client> {
        &self.client
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.stream.send(wire::CLOSE, &[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_follow_the_core() {
        assert_eq!(Key::plain(KeyName::Escape).core_name().as_deref(), Some("esc"));
        assert_eq!(Key::ctrl('c').core_name().as_deref(), Some("ctrl+c"));
        assert_eq!(Key::plain(KeyName::Char('A')).core_name().as_deref(), Some("shift+a"));
        assert_eq!(Key::plain(KeyName::Char(':')).core_name(), None, "shifted punctuation has no core name");
        assert_eq!(Key::plain(KeyName::F(13)).core_name(), None);
        let k = Key { name: KeyName::Tab, mods: Mods { shift: true, ctrl: true, ..Default::default() } };
        assert_eq!(k.core_name().as_deref(), Some("shift+ctrl+tab"));
    }

    #[test]
    fn modes_follow_the_stream_across_splits() {
        let mut t = ModeTracker::default();
        t.feed(b"\x1b[?20");
        t.feed(b"04h\x1b]2;title with \x1b[?1h inside\x07");
        assert!(t.modes.bracketed_paste);
        assert!(!t.modes.app_cursor, "inside an OSC string");
        t.feed(b"\x1b[?1h\x1b[?1000;1006h");
        assert!(t.modes.app_cursor && t.modes.mouse_sgr);
        assert_eq!(t.modes.mouse, 1000);
        t.feed(b"\x1b[?1003h");
        assert_eq!(t.modes.mouse, 1003);
        t.feed(b"\x1b[?1003l\x1b[?1000l");
        assert_eq!(t.modes.mouse, 0);
        t.feed(b"\x1b[>1u");
        assert_eq!(t.modes.kitty_flags, 1);
        t.feed(b"\x1b[?1049h");
        assert_eq!(t.modes.kitty_flags, 0, "the alternate screen has its own flags");
        t.feed(b"\x1b[>3u\x1b[?1049l");
        assert_eq!(t.modes.kitty_flags, 1);
        t.feed(b"\x1b[<u");
        assert_eq!(t.modes.kitty_flags, 0);
        t.feed(b"\x1bc");
        assert_eq!(t.modes, Modes::default());
    }

    #[test]
    fn mouse_and_paste_encodings() {
        let mut m = Modes { mouse: 1000, mouse_sgr: true, ..Default::default() };
        let press = MouseEvent { kind: MouseKind::Press, button: 0, column: 4, row: 2, mods: Mods::default() };
        assert_eq!(encode_mouse(&m, &press).unwrap(), b"\x1b[<0;5;3M");
        let release = MouseEvent { kind: MouseKind::Release, ..press };
        assert_eq!(encode_mouse(&m, &release).unwrap(), b"\x1b[<0;5;3m");
        assert_eq!(encode_mouse(&m, &MouseEvent { kind: MouseKind::Drag, ..press }), None, "1000 does not report drags");
        m.mouse_sgr = false;
        assert_eq!(encode_mouse(&m, &release).unwrap(), vec![0x1b, b'[', b'M', 35, 37, 35]);
        assert_eq!(encode_mouse(&Modes::default(), &press), None);
        assert_eq!(encode_paste(true, "a\x1b[201~b"), b"\x1b[200~ab\x1b[201~");
        assert_eq!(encode_paste(false, "ab"), b"ab");
    }
}
