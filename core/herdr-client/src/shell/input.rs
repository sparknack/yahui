//! Builders for semantic pane input (`ClientPaneInputEvent`). Keys are sent
//! as semantic key events; Herdr encodes them for the pane's negotiated
//! keyboard protocol and terminal modes.

use herdr_wire::{
    ClientKeyCode, ClientKeyKind, ClientMouseGeometry, ClientMouseKind, ClientMousePosition,
    ClientPaneInputEvent,
};

/// Modifier bits (crossterm `KeyModifiers`, which Herdr decodes with
/// `from_bits_truncate`).
pub mod modifiers {
    pub const NONE: u8 = 0;
    pub const SHIFT: u8 = 0b0000_0001;
    pub const CONTROL: u8 = 0b0000_0010;
    pub const ALT: u8 = 0b0000_0100;
    pub const SUPER: u8 = 0b0000_1000;
    pub const HYPER: u8 = 0b0001_0000;
    pub const META: u8 = 0b0010_0000;
}

/// A key press with explicit code, modifiers and generated text.
pub fn key_event(
    code: ClientKeyCode,
    modifiers: u8,
    generated_text: Option<String>,
) -> ClientPaneInputEvent {
    ClientPaneInputEvent::Key {
        code,
        modifiers,
        kind: ClientKeyKind::Press,
        repeat_count: 1,
        shifted_codepoint: None,
        generated_text,
        tracks_release: false,
        physical_key_id: None,
        windows_record: None,
    }
}

/// A key without text (Enter, Esc, arrows, F-keys, ...).
pub fn key(code: ClientKeyCode) -> ClientPaneInputEvent {
    key_event(code, modifiers::NONE, None)
}

/// A printable character typed as a key (generates its own text).
pub fn char_key(c: char) -> ClientPaneInputEvent {
    let shift = if c.is_uppercase() {
        modifiers::SHIFT
    } else {
        0
    };
    key_event(ClientKeyCode::Char(c), shift, Some(c.to_string()))
}

/// Ctrl+`c` (e.g. `ctrl('c')` for interrupt).
pub fn ctrl(c: char) -> ClientPaneInputEvent {
    key_event(ClientKeyCode::Char(c), modifiers::CONTROL, None)
}

/// Every character of `text` as a key press (`\n` becomes Enter, `\t` Tab).
pub fn type_text(text: &str) -> Vec<ClientPaneInputEvent> {
    text.chars()
        .map(|c| match c {
            '\n' | '\r' => key(ClientKeyCode::Enter),
            '\t' => key(ClientKeyCode::Tab),
            '\u{1b}' => key(ClientKeyCode::Esc),
            c => char_key(c),
        })
        .collect()
}

/// Committed text (IME commit or plain text insertion).
pub fn text_commit(text: impl Into<String>) -> ClientPaneInputEvent {
    ClientPaneInputEvent::TextCommit(text.into())
}

/// A paste; Herdr applies bracketed paste when the pane enabled it.
pub fn paste(text: impl Into<String>) -> ClientPaneInputEvent {
    ClientPaneInputEvent::Paste(text.into())
}

/// A mouse event at a pane-relative cell.
pub fn mouse(kind: ClientMouseKind, column: u16, row: u16, modifiers: u8) -> ClientPaneInputEvent {
    ClientPaneInputEvent::Mouse {
        kind,
        position: ClientMousePosition::Cell { column, row },
        geometry: None::<ClientMouseGeometry>,
        modifiers,
        lines: 1,
    }
}
