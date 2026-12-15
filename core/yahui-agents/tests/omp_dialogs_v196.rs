//! omp 19.6.1's boxes over the input box (observed in a test session at
//! 119 columns): the confirmation `/plan` asks for in plan mode, and the
//! `/model` selector.
//!
//! What 19.6.1 draws, as observed. "Exit plan mode?" takes the input box's
//! place at the bottom of the screen: a blank row, the line "This exits
//! plan mode without approving a plan.", a blank row, the choices `❯ Yes`
//! and `No` (indented one column more than Plan Review's: the cursor `❯`
//! in the box's third column, each label two columns after it), a blank
//! row, the key hint row "↑/↓ navigate  ⏎ select  ⎋ cancel" and one more
//! blank row above the bottom border. No `├` separators, and the hint is
//! not the box's last row. `/model` opens "Models" over the whole screen: a
//! box of two panes (providers with the `❯` cursor on the left, their
//! models on the right) whose key hint row is "⏎/→ models · ↑/↓ providers
//! · type to search · ⌥←/⌥→ kind · ⎋ close". Yahui leaves the model list
//! to this selector.
//!
//! The screens `tests/fixtures/screens/omp/exit-plan-mode` and
//! `model-picker` are those captures with the transcript's words, the
//! model provider and the provider list in our words (cell widths kept);
//! the `.txt` files are the same screens without styles.
//!
//! Before: "Exit plan mode?" read as a picker (`menu`, the startup reader
//! `menu_open`): the hint was looked for only in the row right above the
//! bottom border, so the box read as one without a hint row, and its
//! choices only in a section between `├` separators, at Plan Review's
//! indent. "Models" read as a dialog Yahui does not know (`dialog`
//! `other`, answered in the terminal).

use std::path::Path;
use yahui_agents::launch::LaunchScreen;
use yahui_agents::screen::{answer_steps, pi, AnswerStep, Confirm, Dialog, DialogKind, EscMeaning, MenuKind, Screen, ScreenState};

fn raw(name: &str, ext: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/omp").join(format!("{name}.{ext}"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The styled read and the text read of a capture.
fn both(name: &str) -> [(&'static str, Screen); 2] {
    [("ansi", Screen::from_ansi(&raw(name, "ansi"))), ("text", Screen::from_text(&raw(name, "txt")))]
}

fn dialog(s: ScreenState, name: &str) -> Dialog {
    match s {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("{name}: not a dialog: {other:?}"),
    }
}

fn labels(d: &Dialog) -> Vec<&str> {
    d.options.iter().map(|o| o.label.as_str()).collect()
}

const PICKER: ScreenState = ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };

#[test]
fn exit_plan_mode_is_a_mode_exit_with_yes_and_no() {
    for (name, s) in both("exit-plan-mode") {
        let d = dialog(pi::read_omp(&s), name);
        assert_eq!((d.kind, d.title.as_str()), (DialogKind::ModeExit, "Exit plan mode?"), "{name}");
        assert_eq!(d.question.as_deref(), Some("This exits plan mode without approving a plan."), "{name}");
        assert_eq!(labels(&d), ["Yes", "No"], "{name}");
        assert_eq!(d.selected, Some(0), "{name}");
        assert_eq!((d.confirm, d.esc), (Confirm::Enter, EscMeaning::Cancel), "{name}");
        assert_eq!(d.answer_in_terminal, None, "{name}");
        assert!(d.answerable(), "{name}");
        assert_eq!(answer_steps(&d, 1), vec![AnswerStep::MoveTo(1), AnswerStep::Submit], "{name}");
        assert!(matches!(pi::launch_omp(&s), LaunchScreen::Unknown { why: "unknown_dialog", .. }), "{name}");
    }
}

#[test]
fn exit_plan_mode_with_the_cursor_on_no_is_the_same_dialog() {
    let text = raw("exit-plan-mode", "txt");
    let base = dialog(pi::read_omp(&Screen::from_text(&text)), "base");
    let on_no = text.replace("│  ❯ Yes ", "│    Yes ").replace("│    No   ", "│  ❯ No   ");
    let d = dialog(pi::read_omp(&Screen::from_text(&on_no)), "on no");
    assert_eq!((labels(&d), d.selected), (vec!["Yes", "No"], Some(1)));
    assert_eq!(d.fingerprint(), base.fingerprint());
}

#[test]
fn a_question_over_two_rows_is_read_whole() {
    // As a narrower box would wrap it (constructed from the capture).
    let text = raw("exit-plan-mode", "txt");
    let line = "│ This exits plan mode without approving a plan.";
    let row = text.split('\n').find(|r| r.starts_with(line)).unwrap();
    let width = row.chars().count();
    let pad = |t: &str| format!("{t}{}│", " ".repeat(width - t.chars().count() - 1));
    let wrapped = text.replace(row, &format!("{}\n{}", pad("│ This exits plan mode without"), pad("│ approving a plan.")));
    let d = dialog(pi::read_omp(&Screen::from_text(&wrapped)), "wrapped");
    assert_eq!(d.question.as_deref(), Some("This exits plan mode without approving a plan."));
    assert_eq!(labels(&d), ["Yes", "No"]);
}

#[test]
fn the_model_selector_is_a_picker() {
    for (name, s) in both("model-picker") {
        assert_eq!(pi::read_omp(&s), PICKER, "{name}");
        assert_eq!(pi::launch_omp(&s), LaunchScreen::Ready { input: None }, "{name}");
    }
}

#[test]
fn a_box_that_esc_cancels_is_a_dialog_one_that_esc_closes_a_picker() {
    // Another title over the same confirmation: a dialog Yahui does not
    // know, answered in the terminal (before: a picker).
    let other = raw("exit-plan-mode", "txt").replace("╭─ Exit plan mode? ───", "╭─ Delete session? ───");
    let d = dialog(pi::read_omp(&Screen::from_text(&other)), "other");
    assert_eq!((d.kind, d.answer_in_terminal), (DialogKind::Other, Some("unknown_dialog")));
    // The selector's hint with Esc cancelling: a dialog.
    let cancel = raw("model-picker", "txt").replace("⎋ close", "⎋ cancel");
    assert_eq!(pi::read_omp(&Screen::from_text(&cancel)).word(), "dialog");
}

#[test]
fn rows_drawn_under_the_box_are_not_read() {
    let extra = "\n\n  Background jobs\n    • job-1   running 1m\n    • job-2   running 2m\n";
    for name in ["exit-plan-mode", "model-picker"] {
        for ext in ["ansi", "txt"] {
            let r = raw(name, ext);
            let read = |t: &str| if ext == "ansi" { pi::read_omp(&Screen::from_ansi(t)) } else { pi::read_omp(&Screen::from_text(t)) };
            let base = read(&r);
            assert_ne!(base.word(), "unknown", "{name}.{ext}");
            assert_eq!(read(&format!("{}{extra}", r.trim_end_matches('\n'))), base, "{name}.{ext}");
        }
    }
}
