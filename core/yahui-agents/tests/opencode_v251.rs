//! opencode 2.5.1's panels over the conversation and its question form at
//! 40 columns (observed in a test session at 119 and 40 columns).
//!
//! A panel (`/effort`'s "Select variant", Ctrl+P's "Search commands") is
//! drawn centred over the conversation, which stays drawn, dimmed, left and
//! right of it: on the panel's title row a message's bar, and text on both
//! sides of the panel. The input box under it is still drawn.
//!
//! At 40 columns the question form shows its tab line as at 120; the key
//! hints do not fit on one row and are drawn over two, each key over what
//! it does ("⇆    ↑↓       enter     esc" over "tab  select   confirm
//! dismiss"). The Submit tab's hints fit on one row.
//!
//! The screens `tests/fixtures/screens/opencode/v251-*` are those captures
//! with the conversation's letters masked (`x`), the folder and the
//! provider in our words; the `.txt` files are the same screens without
//! styles.

use std::path::Path;
use yahui_agents::launch::LaunchScreen;
use yahui_agents::screen::ask::{self, Place};
use yahui_agents::screen::{opencode, Dialog, MenuKind, Screen, ScreenState};
use yahui_protocol::agent::{OptionId, Question, QuestionId, QuestionOption};

fn raw(name: &str, ext: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/opencode").join(format!("{name}.{ext}"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn ansi(name: &str) -> Screen {
    Screen::from_ansi(&raw(name, "ansi"))
}

fn text(name: &str) -> Screen {
    Screen::from_text(&raw(name, "txt"))
}

fn dialog(s: ScreenState) -> Dialog {
    match s {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    }
}

const PICKER: ScreenState = ScreenState::Menu { menu: MenuKind::Picker, dismiss: None };

/// The panels: a message's bar left of the title row, and the
/// conversation's text on both sides of it. Before: the box under them,
/// `input_empty` (startup reader `ready`): the title row had to start well
/// away from the margin and end with `esc`.
#[test]
fn panels_over_the_conversation_are_pickers() {
    for name in ["v251-effort-picker", "v251-command-picker", "v251-effort-picker-between"] {
        for s in [ansi(name), text(name)] {
            assert_eq!(opencode::read(&s), PICKER, "{name}");
            assert_eq!(opencode::launch(&s), LaunchScreen::Ready { input: None }, "{name}");
        }
    }
    // The title row put in place of the observed one (CONSTRUCTED): only
    // the row is read.
    fn with_title(row: &str) -> ScreenState {
        let raw = raw("v251-effort-picker-between", "txt");
        let rows: Vec<&str> = raw.split('\n').map(|r| if r.contains("Select variant") { row } else { r }).collect();
        opencode::read(&Screen::from_text(&rows.join("\n")))
    }
    // No panel title: the box.
    assert_eq!(with_title("  ┃").word(), "input_empty");
    // A message ending in `esc`: its bar is no panel's padding.
    assert_eq!(with_title("  ┃  Cancel  esc").word(), "input_empty");
    // At 40 columns the panel would start at column 1, 38 wide (inferred:
    // centred, two columns narrower than the pane), a long title leaving a
    // short gap.
    assert_eq!(with_title("     Search sessions in demo    esc"), PICKER);
}

fn q(id: &str, text: &str, header: &str, labels: &[&str], multi: bool) -> Question {
    Question {
        id: QuestionId::from(id),
        text: text.into(),
        header: Some(header.into()),
        options: labels
            .iter()
            .enumerate()
            .map(|(j, l)| QuestionOption { id: OptionId::from(format!("{id}.{j}")), label: (*l).into(), description: None, preview: None })
            .collect(),
        multi_select: Some(multi),
        allows_text: Some(true),
        secret: None,
        value_type: None,
        required: None,
    }
}

/// The form's first tab at 40 columns, its hints on two rows: a question
/// dialog read as at 120 columns, offered for an answer from Yahui. Before:
/// unknown (no row was a hint row). The Submit tab at 40 columns.
#[test]
fn the_question_form_at_40_columns() {
    let d = dialog(opencode::read(&ansi("v251-form-tab1-40")));
    assert_eq!((d.title.as_str(), d.question.as_deref()), ("Questions", Some("Which colour?")));
    let labels: Vec<&str> = d.options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Red", "Blue", "Type your own answer"]);
    assert_eq!(d.options[0].description.as_deref(), Some("Red"));
    assert_eq!(d.options[2].description, None, "the hints are not the custom row's text");
    assert_eq!(d.selected, Some(0));
    let f = d.form.as_ref().expect("a form");
    assert_eq!((f.place, f.count, f.multi, f.write_in, f.sends), (Some(Place::Question(0)), 2, false, Some(2), false));
    assert_eq!((f.entry.as_ref(), f.texts.iter().all(Option::is_none)), (None, true));
    let qs = [q("colour", "Which colour?", "Colour", &["Red", "Blue"], false), q("sizes", "Which sizes?", "Sizes", &["Small", "Medium", "Large"], true)];
    assert_eq!(ask::offer(&d, &qs), Ok(()));
    // Without colours the tab shown and the cursor are not readable.
    let plain = dialog(opencode::read(&text("v251-form-tab1-40")));
    assert_eq!((plain.selected, plain.form.as_ref().and_then(|f| f.place)), (None, None));
    assert_eq!(ask::offer(&plain, &qs), Err("selection_unreadable"));

    let r = dialog(opencode::read(&ansi("v251-form-review-40")));
    let f = r.form.as_ref().expect("a form");
    assert_eq!((f.place, f.count, f.sends, r.answer_in_terminal), (Some(Place::Review), 2, true, Some("multiple_questions")));
    let rows: Vec<(&str, &str)> = f.review.iter().map(|x| (x.question.as_str(), x.answer.as_str())).collect();
    assert_eq!(rows, [("Colour", "(not answered)"), ("Sizes", "(not answered)")]);
}
