//! A terminal screen built from `terminal.view.event` output, on the `vt100`
//! parser, plus the byte encoding of basic human input for stream views.
//!
//! - **Output.** A `full` frame is a complete repaint: the screen is reset
//!   (a fresh parser at the frame's size) and the bytes are applied. An
//!   `append` continues the stream in order.
//! - **Input encoding (stream mode).** In stream mode the client's emulator
//!   encodes input (arch §11.2). [`Screen::encode_key`] and friends produce
//!   the bytes a VT/xterm terminal sends for: text (UTF-8; `\n` becomes CR),
//!   Enter (CR), Escape, Tab, Backspace (DEL), arrows (`ESC [ A` or, in
//!   application-cursor mode DECCKM, `ESC O A`), Home/End (same rule),
//!   Insert/Delete/PageUp/PageDown (`ESC [ n ~`), Ctrl-<letter> (C0), and
//!   paste (wrapped in `ESC [200~ … ESC [201~` while the program enabled
//!   bracketed paste, mode 2004).
//!
//! Not encoded: function keys, Alt/Meta and Shift combinations, the kitty /
//! modifyOtherKeys keyboard protocols, keypad application mode, mouse
//! reports, focus reports, and the emulator's automatic replies (DA, DSR,
//! …: this helper never answers queries, so a program that waits for one
//! may stall). Modes are whatever the bytes since the last `full` frame set:
//! a `full` repaint that does not re-establish DECCKM or mode 2004 resets
//! them to off.

use yahui_protocol::terminal::{OutputFrame, OutputKind};

/// Rows kept above the screen (not part of [`Screen::text`]).
const SCROLLBACK: usize = 0;

/// A named key of [`Screen::encode_key`] / semantic input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Enter,
    Esc,
    Tab,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// Ctrl + an ASCII letter (or one of `@[\]^_ `).
    Ctrl(char),
    /// One character typed as a key.
    Char(char),
}

impl Key {
    /// Parses `enter`, `esc`/`escape`, `tab`, `backspace`/`bs`, `up`, `down`,
    /// `left`, `right`, `home`, `end`, `pageup`, `pagedown`, `insert`,
    /// `delete`/`del`, `ctrl-x` / `c-x`, or a single character.
    pub fn parse(s: &str) -> Option<Key> {
        let l = s.to_ascii_lowercase();
        Some(match l.as_str() {
            "enter" | "return" | "cr" => Key::Enter,
            "esc" | "escape" => Key::Esc,
            "tab" => Key::Tab,
            "backspace" | "bs" => Key::Backspace,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" | "pgup" => Key::PageUp,
            "pagedown" | "pgdn" => Key::PageDown,
            "insert" | "ins" => Key::Insert,
            "delete" | "del" => Key::Delete,
            _ => {
                if let Some(rest) = l.strip_prefix("ctrl-").or_else(|| l.strip_prefix("c-")) {
                    let mut cs = rest.chars();
                    match (cs.next(), cs.next()) {
                        (Some(c), None) if ctrl_byte(c).is_some() => return Some(Key::Ctrl(c)),
                        _ => return None,
                    }
                }
                let mut cs = s.chars();
                match (cs.next(), cs.next()) {
                    (Some(c), None) => Key::Char(c),
                    _ => return None,
                }
            }
        })
    }

    /// The key name of semantic input (Herdr's names) and its modifier bits.
    pub fn semantic(&self) -> (String, u8) {
        const CONTROL: u8 = 0b10;
        let n = |s: &str| (s.to_owned(), 0);
        match self {
            Key::Enter => n("Enter"),
            Key::Esc => n("Esc"),
            Key::Tab => n("Tab"),
            Key::Backspace => n("Backspace"),
            Key::Up => n("Up"),
            Key::Down => n("Down"),
            Key::Left => n("Left"),
            Key::Right => n("Right"),
            Key::Home => n("Home"),
            Key::End => n("End"),
            Key::PageUp => n("PageUp"),
            Key::PageDown => n("PageDown"),
            Key::Insert => n("Insert"),
            Key::Delete => n("Delete"),
            Key::Ctrl(c) => (c.to_ascii_lowercase().to_string(), CONTROL),
            Key::Char(c) => (c.to_string(), 0),
        }
    }
}

fn ctrl_byte(c: char) -> Option<u8> {
    let c = c.to_ascii_lowercase();
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | ' ' => Some(0),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        _ => None,
    }
}

/// One terminal's screen.
pub struct Screen {
    parser: vt100::Parser,
    /// A `full` frame was applied (the screen is a real baseline).
    has_full: bool,
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (rows, cols) = self.parser.screen().size();
        f.debug_struct("Screen")
            .field("cols", &cols)
            .field("rows", &rows)
            .field("has_full", &self.has_full)
            .finish()
    }
}

impl Screen {
    pub fn new(cols: u16, rows: u16) -> Screen {
        Screen {
            parser: vt100::Parser::new(rows.max(1), cols.max(1), SCROLLBACK),
            has_full: false,
        }
    }

    /// Applies one output event. `fallback` is the size to use for a `full`
    /// frame that does not say its own (the member's size).
    pub fn apply(&mut self, o: &OutputFrame, fallback: Option<(u16, u16)>) {
        match o.kind {
            OutputKind::Full => {
                let (cols, rows) = match (o.cols, o.rows) {
                    (Some(c), Some(r)) => (c, r),
                    _ => fallback.unwrap_or_else(|| self.size()),
                };
                self.parser = vt100::Parser::new(rows.max(1), cols.max(1), SCROLLBACK);
                self.parser.process(&o.data.0);
                self.has_full = true;
            }
            OutputKind::Append => self.parser.process(&o.data.0),
            // A kind this version does not know cannot be applied.
            OutputKind::Unknown(_) => {}
        }
    }

    /// Feeds raw bytes (tests).
    pub fn process(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    /// Whether a `full` frame has been applied.
    pub fn has_full(&self) -> bool {
        self.has_full
    }

    /// `(cols, rows)`.
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.parser.screen().size();
        (cols, rows)
    }

    /// Changes the size (a membership change), keeping the contents.
    pub fn set_size(&mut self, cols: u16, rows: u16) {
        if self.size() != (cols, rows) {
            self.parser.set_size(rows.max(1), cols.max(1));
        }
    }

    /// The visible text, one line per row, trailing blanks trimmed.
    pub fn text(&self) -> String {
        self.parser.screen().contents()
    }

    /// The visible rows (trailing blanks trimmed), all of them.
    pub fn lines(&self) -> Vec<String> {
        let (_, cols) = self.parser.screen().size();
        self.parser
            .screen()
            .rows(0, cols)
            .map(|r| r.trim_end().to_owned())
            .collect()
    }

    /// `(col, row)` of the cursor, 0-based.
    pub fn cursor(&self) -> (u16, u16) {
        let (row, col) = self.parser.screen().cursor_position();
        (col, row)
    }

    pub fn cursor_visible(&self) -> bool {
        !self.parser.screen().hide_cursor()
    }

    pub fn application_cursor(&self) -> bool {
        self.parser.screen().application_cursor()
    }

    pub fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    pub fn alternate_screen(&self) -> bool {
        self.parser.screen().alternate_screen()
    }

    /// Typed text as bytes: UTF-8, `\n` as CR (what Enter sends).
    pub fn encode_text(&self, text: &str) -> Vec<u8> {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }

    /// A key as bytes for the current modes; `None` for a key this helper
    /// does not encode.
    pub fn encode_key(&self, key: &Key) -> Option<Vec<u8>> {
        let app = self.application_cursor();
        let cursor = |c: char| {
            if app {
                format!("\x1bO{c}").into_bytes()
            } else {
                format!("\x1b[{c}").into_bytes()
            }
        };
        Some(match key {
            Key::Enter => b"\r".to_vec(),
            Key::Esc => b"\x1b".to_vec(),
            Key::Tab => b"\t".to_vec(),
            Key::Backspace => b"\x7f".to_vec(),
            Key::Up => cursor('A'),
            Key::Down => cursor('B'),
            Key::Right => cursor('C'),
            Key::Left => cursor('D'),
            Key::Home => cursor('H'),
            Key::End => cursor('F'),
            Key::Insert => b"\x1b[2~".to_vec(),
            Key::Delete => b"\x1b[3~".to_vec(),
            Key::PageUp => b"\x1b[5~".to_vec(),
            Key::PageDown => b"\x1b[6~".to_vec(),
            Key::Ctrl(c) => vec![ctrl_byte(*c)?],
            Key::Char(c) => c.to_string().into_bytes(),
        })
    }

    /// A paste as bytes: bracketed while the program enabled mode 2004
    /// (the end marker is removed from the text so it cannot end the paste
    /// early); otherwise like typed text.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        if self.bracketed_paste() {
            let mut out = b"\x1b[200~".to_vec();
            out.extend_from_slice(text.replace("\x1b[201~", "").as_bytes());
            out.extend_from_slice(b"\x1b[201~");
            out
        } else {
            self.encode_text(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::terminal::Base64Bytes;
    use yahui_protocol::TerminalId;

    fn out(kind: OutputKind, data: &[u8], size: Option<(u16, u16)>) -> OutputFrame {
        OutputFrame {
            terminal_id: TerminalId::from("t"),
            kind,
            data: Base64Bytes(data.to_vec()),
            cols: size.map(|s| s.0),
            rows: size.map(|s| s.1),
            cursor: None,
            focused: None,
            mouse: None,
            sgr_pixels: None,
            alternate_screen: None,
            boot_id: None,
            projection_revision: None,
            surface_revision: None,
            content_revision: None,
            top_row: None,
        }
    }

    #[test]
    fn full_resets_and_append_continues() {
        let mut s = Screen::new(10, 3);
        s.apply(&out(OutputKind::Full, b"hello", Some((20, 4))), None);
        assert_eq!(s.size(), (20, 4));
        s.apply(&out(OutputKind::Append, b" world\r\nnext", None), None);
        assert_eq!(s.text(), "hello world\nnext");
        assert_eq!(s.cursor(), (4, 1));
        s.apply(&out(OutputKind::Full, b"\x1b[2Jfresh", None), Some((8, 2)));
        assert_eq!(s.text(), "fresh");
        assert_eq!(s.size(), (8, 2));
        assert_eq!(s.lines(), vec!["fresh".to_owned(), String::new()]);
    }

    #[test]
    fn keys_follow_modes() {
        let mut s = Screen::new(10, 3);
        assert_eq!(s.encode_key(&Key::Up).unwrap(), b"\x1b[A");
        s.process(b"\x1b[?1h\x1b[?2004h");
        assert_eq!(s.encode_key(&Key::Up).unwrap(), b"\x1bOA");
        assert_eq!(s.encode_paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
        s.process(b"\x1b[?1l\x1b[?2004l");
        assert_eq!(s.encode_key(&Key::Left).unwrap(), b"\x1b[D");
        assert_eq!(s.encode_paste("a\nb"), b"a\rb");
        assert_eq!(s.encode_key(&Key::Ctrl('C')).unwrap(), vec![3]);
        assert_eq!(s.encode_key(&Key::Backspace).unwrap(), vec![0x7f]);
        assert_eq!(s.encode_text("ls\n"), b"ls\r");
    }

    #[test]
    fn key_names() {
        assert_eq!(Key::parse("Enter"), Some(Key::Enter));
        assert_eq!(Key::parse("escape"), Some(Key::Esc));
        assert_eq!(Key::parse("ctrl-w"), Some(Key::Ctrl('w')));
        assert_eq!(Key::parse("x"), Some(Key::Char('x')));
        assert_eq!(Key::parse("ctrl-1"), None);
        assert_eq!(Key::parse("nope"), None);
        assert_eq!(Key::Ctrl('W').semantic(), ("w".into(), 2));
        assert_eq!(Key::Up.semantic(), ("Up".into(), 0));
    }
}
