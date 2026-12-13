//! pi 1.10.0's input box (observed in a test session at 120 and 40
//! columns): idle under the changelog pi shows on its first start after an
//! update, working, after a turn, and drafts.
//!
//! What changed from 1.6.1, as observed: the changelog ends with a
//! full-width rule in the transcript, drawn in the same colour as the
//! editor's rules, and nothing but blank rows (or the conversation that
//! follows it) between that rule and the input box. In a text read, and in
//! a styled read by colour, the rows between it and the box's upper rule
//! look like a box of their own: two pairs of rules share the box's upper
//! rule, as they do when an extension's widget under the editor draws a
//! rule. The input area itself is drawn as on 1.6.1: a rule (labelled
//! `── ⠴ Working ──` while a turn runs), the editor's rows with its cursor
//! (one cell in reverse video, after the text), a rule, then the footer
//! (the folder row, then the usage and model row).
//!
//! The screens `tests/fixtures/screens/pi/v110-*` are written by hand in
//! the layout and styles of those captures (Herdr's styled read; the
//! `.txt` files are the same screens without styles): the changelog, the
//! messages, the drafts, the folder and the model are in our words. The
//! multi-line draft's layout (each line a row, the cursor after the last)
//! is written, not captured.

use std::path::Path;
use yahui_agents::launch::LaunchScreen;
use yahui_agents::screen::{pi, InputBox, Known, Screen, ScreenState, SettingCategory};

fn raw(name: &str, ext: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/pi").join(format!("{name}.{ext}"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn ansi(name: &str) -> Screen {
    Screen::from_ansi(&raw(name, "ansi"))
}

fn text(name: &str) -> Screen {
    Screen::from_text(&raw(name, "txt"))
}

const EMPTY: ScreenState = ScreenState::Input { input: InputBox::Empty };
const DRAFT: ScreenState = ScreenState::Input { input: InputBox::Draft };
const UNREADABLE: ScreenState = ScreenState::Input { input: InputBox::Unreadable };

/// The editor's cursor as pi draws it at the end of a row.
const CURSOR: &str = "\x1b[0m\x1b[7m \x1b[0m";

/// The observed screens without a draft: idle at 120 and 40 columns,
/// working, after a turn.
const IDLE: [&str; 4] = ["v110-idle-120", "v110-working-120", "v110-after-turn-120", "v110-idle-40"];
const DRAFTS: [&str; 3] = ["v110-draft-120", "v110-draft-multi-120", "v110-draft-40"];

// Before: every one read `input_unreadable` (the transcript's rule above the
// box made the box uncertain), and the launch reader `ready_unreadable`.

#[test]
fn an_empty_box_under_the_changelogs_rule_reads_empty() {
    for name in IDLE {
        assert_eq!(pi::read_pi(&ansi(name)), EMPTY, "{name}");
    }
}

#[test]
fn the_launch_reader_is_ready_under_the_changelogs_rule() {
    for name in IDLE {
        assert_eq!(pi::launch_pi(&ansi(name)), LaunchScreen::Ready { input: Some(InputBox::Empty) }, "{name}");
    }
}

/// An extension's widget under the editor drawing its rule in the editor's
/// colour (1.6.1's `widget-with-rule` capture, its widget's rule coloured
/// so). Before: the widget's rows read as the box (`draft`; with the
/// widget's text blank, `input_unreadable`). The cursor is in the box above.
#[test]
fn a_widget_rule_in_the_editors_colour_under_the_box_is_told_by_the_cursor() {
    let plain = format!("\n{}\n", "─".repeat(119));
    let raw = raw("widget-with-rule", "ansi").replace("\r\n", "\n");
    assert_eq!(raw.matches(&plain).count(), 1);
    let coloured = raw.replace(&plain, &format!("\n\x1b[0m\x1b[38;5;4m{}\x1b[0m\n", "─".repeat(119)));
    assert_eq!(pi::read_pi(&Screen::from_ansi(&coloured)), EMPTY);
    assert_eq!(pi::read_pi(&Screen::from_ansi(&coloured.replace("Widget line one", ""))), EMPTY);
    assert_eq!(raw.matches(CURSOR).count(), 1);
    assert_eq!(pi::read_pi(&Screen::from_ansi(&coloured.replace(CURSOR, &format!("fix it{CURSOR}")))), DRAFT);
}

// Guards: these read the same before.

#[test]
fn drafts_read_as_drafts() {
    for name in DRAFTS {
        assert_eq!(pi::read_pi(&ansi(name)), DRAFT, "{name}");
        assert_eq!(pi::read_pi(&text(name)), DRAFT, "{name} (text)");
        assert_eq!(pi::launch_pi(&ansi(name)), LaunchScreen::Ready { input: Some(InputBox::Draft) }, "{name}");
    }
    // The cursor moved back into the text: drawn on a letter, not after it.
    let raw = raw("v110-draft-120", "ansi");
    let moved = raw.replace(&format!("again{CURSOR}"), "agai\x1b[0m\x1b[7mn\x1b[0m ");
    assert_ne!(moved, raw);
    assert_eq!(pi::read_pi(&Screen::from_ansi(&moved)), DRAFT);
}

/// Without styles nothing tells the box from the rows between the
/// transcript's rule and the box's upper rule (or between its lower rule
/// and a widget's): the box is not read as empty.
#[test]
fn a_text_read_cannot_tell_which_pair_is_the_box() {
    for name in IDLE {
        assert_eq!(pi::read_pi(&text(name)), UNREADABLE, "{name}");
    }
}

/// A styled read where the cursor does not tell the box: none drawn (as
/// with a terminal cursor instead of pi's), or a reverse-video cell between
/// the transcript's rule and the box too.
#[test]
fn without_one_cursor_the_box_is_not_read_as_empty() {
    for name in IDLE {
        let raw = raw(name, "ansi");
        assert_eq!(raw.matches(CURSOR).count(), 1, "{name}");
        assert_eq!(pi::read_pi(&Screen::from_ansi(&raw.replace(CURSOR, " "))), UNREADABLE, "{name}");
    }
    let raw = raw("v110-after-turn-120", "ansi");
    let marked = raw.replacen("\n ready ", "\n \x1b[7mready\x1b[0m ", 1);
    assert_ne!(marked, raw);
    assert_eq!(pi::read_pi(&Screen::from_ansi(&marked)), UNREADABLE);
}

#[test]
fn the_footer_names_the_model_and_level() {
    let k = Known::default();
    let want = vec![(SettingCategory::Model, "provider/model".to_owned()), (SettingCategory::Effort, "low".to_owned())];
    for name in ["v110-idle-120", "v110-working-120", "v110-after-turn-120", "v110-draft-120"] {
        assert_eq!(pi::status_line_pi(&ansi(name), &k), want, "{name}");
    }
    // At 40 columns the model is cut ("provide") and no level is shown.
    assert_eq!(pi::status_line_pi(&ansi("v110-idle-40"), &k), Vec::new());
}
