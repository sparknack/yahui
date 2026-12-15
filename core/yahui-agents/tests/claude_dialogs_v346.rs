//! Claude Code's other dialogs as 2.1.341 on draws them (observed on
//! 2.1.346): tool permissions, the plan approval, the folder trust and the
//! Bypass Permissions warning at launch, the `/model` and `/effort`
//! pickers with their cached-context confirmations, and the `/status` and
//! `/config` panels. Read by the same rules as 2.1.332's
//! (`tests/screens.rs`, `tests/launch.rs`, `tests/setting_pickers.rs`) and
//! answered with the same keys.
//!
//! The screens `tests/fixtures/screens/claude/{permission,plan,trust,
//! bypass,setting,panel}346*` are written by hand in the layout and
//! styles a 2.1.346 test session showed (Herdr's styled read, 120 columns
//! unless the name gives the width): titles, questions, option labels, key
//! hints, and the folder trust's and the confirmations' explanations (as in
//! the older `folder-trust` and `setting-*-confirm` screens) as observed;
//! the rest in our words.
//!
//! What changed from 2.1.332, as observed: every key hint row is in lower
//! case with `esc to …` last (`tab to amend · esc to cancel`, `enter to
//! confirm · esc to cancel`, `… · enter to save · esc to cancel`, `←/→ to
//! switch · esc to close`); the plan approval's hint row ends with `esc to
//! cancel`. A WebFetch permission ends with the folder trust's hint row
//! (`enter to confirm · esc to cancel`) under its "Do you want …" question.
//! The keys are the same: arrows and Enter on a dialog's options; ↓, ↑/↓,
//! ←/→, `s` and Enter in the pickers.

use std::path::Path;
use yahui_agents::agents;
use yahui_agents::launch::{LaunchAsk, LaunchScreen};
use yahui_agents::screen::setting::*;
use yahui_agents::screen::{answer_steps, claude, AnswerStep, Confirm, Dialog, DialogKind, EscMeaning, MenuKind, Screen, ScreenState};
use yahui_protocol::agent::{OptionKind, RequestKind};

fn raw(name: &str, ext: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/claude").join(format!("{name}.{ext}"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn text(name: &str) -> Screen {
    Screen::from_text(&raw(name, "txt"))
}

fn ansi(name: &str) -> Screen {
    Screen::from_ansi(&raw(name, "ansi"))
}

/// Both reads of one written screen: styled, and text only.
fn both(name: &str) -> [(String, Screen); 2] {
    [(format!("{name} (ansi)"), ansi(name)), (format!("{name} (text)"), text(name))]
}

fn dialog(s: ScreenState) -> Dialog {
    match s {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    }
}

fn labels(d: &Dialog) -> Vec<&str> {
    d.options.iter().map(|o| o.label.as_str()).collect()
}

fn launch(s: &Screen) -> LaunchScreen {
    (agents::find("claude").and_then(|d| d.launch).expect("claude has a launch").screen)(s)
}

fn ask(l: LaunchScreen) -> LaunchAsk {
    match l {
        LaunchScreen::Ask(a) => a,
        other => panic!("not an ask: {other:?}"),
    }
}

fn offered(a: &LaunchAsk) -> Vec<(&str, &str, OptionKind)> {
    a.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.kind.clone())).collect()
}

const ACCEPT_EDITS: &str = "Yes, and switch to accept edits (auto-approve file edits and common file commands) for this session (shift+tab)";

// ---------------------------------------------------------------------------
// Tool permissions. Before: unknown (`no_input_box`: `tab to amend · esc to
// cancel` is not 2.1.332's `Esc to cancel · Tab to amend`), so a permission
// never reached the page.

#[test]
fn bash_permission() {
    for (name, s) in both("permission346-bash") {
        let d = dialog(claude::read(&s));
        assert_eq!((d.kind, d.title.as_str(), d.question.as_deref()), (DialogKind::Permission, "Bash command", Some("Do you want to proceed?")), "{name}");
        assert_eq!(d.subject, ["$ echo second line >> notes.txt"], "{name}");
        assert_eq!(d.options.len(), 4, "{name}");
        assert_eq!(d.options[0].label, "Yes", "{name}");
        assert_eq!(d.options[1].label, "Yes, and always allow access to /Users/example/projects/sample-workspace/checks/agents/claude/permission-demo-folder from this project", "{name}");
        assert_eq!(d.options[2].label, "Yes, and switch to auto mode · auto mode handles these prompts for you", "{name}");
        assert_eq!(d.options[3].label, "No", "{name}");
        assert_eq!((d.selected, d.esc, d.confirm), (Some(0), EscMeaning::AbortTurn, Confirm::Enter), "{name}");
        assert!(d.answerable(), "{name}");
    }
    // The cursor on No: the same dialog (the selection is not part of its
    // identity), and the keys from there.
    let first = dialog(claude::read(&ansi("permission346-bash")));
    let moved = dialog(claude::read(&ansi("permission346-bash-on-no")));
    assert_eq!((moved.selected, moved.fingerprint()), (Some(3), first.fingerprint()));
    assert_eq!(dialog(claude::read(&text("permission346-bash"))).fingerprint(), first.fingerprint());
    assert_eq!(answer_steps(&first, 3), [AnswerStep::MoveTo(3), AnswerStep::Submit]);
    assert_eq!(answer_steps(&moved, 0), [AnswerStep::MoveTo(0), AnswerStep::Submit]);
}

/// At 28 columns the hint row wraps (`tab to amend · esc to ` / `cancel`),
/// with the input box's named rule under it.
#[test]
fn bash_permission_in_a_narrow_pane() {
    for (name, s) in both("permission346-bash-w28") {
        let d = dialog(claude::read(&s));
        assert_eq!((d.kind, d.title.as_str(), d.question.as_deref()), (DialogKind::Permission, "Bash command", Some("Do you want to proceed?")), "{name}");
        assert_eq!(d.options.len(), 4, "{name}");
        assert_eq!((d.options[0].label.as_str(), d.options[3].label.as_str()), ("Yes", "No"), "{name}");
        assert!(d.options[1].label.starts_with("Yes, and always allow access to") && d.options[1].label.ends_with("from this project"), "{name}: {:?}", d.options[1].label);
        assert_eq!(d.options[2].label, "Yes, and switch to auto mode · auto mode handles these prompts for you", "{name}");
        assert_eq!(d.selected, Some(0), "{name}");
        assert!(d.answerable(), "{name}");
    }
}

#[test]
fn file_permissions() {
    for (name, s) in both("permission346-edit") {
        let d = dialog(claude::read(&s));
        assert_eq!((d.kind, d.title.as_str(), d.question.as_deref()), (DialogKind::Permission, "Edit file", Some("Do you want to make this edit to notes.txt?")), "{name}");
        assert_eq!(labels(&d), ["Yes", ACCEPT_EDITS, "No"], "{name}");
        assert_eq!((d.selected, d.esc), (Some(0), EscMeaning::AbortTurn), "{name}");
        assert!(d.answerable(), "{name}");
    }
    // Write, with the input box's named rule drawn under the hint row.
    for (name, s) in both("permission346-write-rule-below") {
        let d = dialog(claude::read(&s));
        assert_eq!((d.kind, d.title.as_str(), d.question.as_deref()), (DialogKind::Permission, "Create file", Some("Do you want to create summary.md?")), "{name}");
        assert_eq!(labels(&d), ["Yes", ACCEPT_EDITS, "No"], "{name}");
        assert!(d.answerable(), "{name}");
    }
    let d = dialog(claude::read(&text("permission346-edit")));
    assert_eq!(answer_steps(&d, 2), [AnswerStep::MoveTo(2), AnswerStep::Submit]);
}

/// WebFetch ends with the folder trust's hint row: a permission because a
/// "Do you want …" question is under the dialog's top rule. Before: unknown
/// (`no_input_box`).
#[test]
fn fetch_permission_has_the_trust_hint_row() {
    for (name, s) in both("permission346-fetch") {
        let d = dialog(claude::read(&s));
        assert_eq!((d.kind, d.title.as_str(), d.question.as_deref()), (DialogKind::Permission, "Fetch", Some("Do you want to allow Claude to fetch this content?")), "{name}");
        assert_eq!(labels(&d), ["Yes", "Yes, and don't ask again for example.org", "No, and tell Claude what to do differently"], "{name}");
        assert_eq!((d.selected, d.esc), (Some(0), EscMeaning::AbortTurn), "{name}");
        assert!(d.options.iter().all(|o| !o.ends_agent), "{name}");
        assert!(d.answerable(), "{name}");
    }
    // Without its question it is no permission.
    let no_question = raw("permission346-fetch", "txt").replace(" Do you want to allow Claude to fetch this content?\n", "");
    assert_ne!(claude::read(&Screen::from_text(&no_question)).word(), "dialog");
}

// ---------------------------------------------------------------------------
// The plan approval: its hint row starts as 2.1.332's did (`ctrl+g to edit
// in …`, lower case in both) and now ends with ` · esc to cancel`. Read the
// same before the change; kept so the change does not lose it.

#[test]
fn plan_approval() {
    for (name, s) in both("plan346").into_iter().chain(both("plan346-w40")) {
        let d = dialog(claude::read(&s));
        assert_eq!((d.kind, d.title.as_str()), (DialogKind::PlanApproval, "Ready to code?"), "{name}");
        assert_eq!(labels(&d), ["Yes, and use auto mode", "Yes, manually approve edits", "Tell Claude what to change"], "{name}");
        // The feedback row takes text (the source refuses it: `TextUnsupported`).
        assert!(d.options[2].takes_text && !d.options[0].takes_text, "{name}");
        assert_eq!(d.options[2].description.as_deref(), Some("shift+tab to approve with this feedback"), "{name}");
        assert_eq!((d.selected, d.esc), (Some(0), EscMeaning::Back), "{name}");
        assert!(d.answerable(), "{name}");
    }
    let d = dialog(claude::read(&ansi("plan346")));
    assert_eq!(answer_steps(&d, 1), [AnswerStep::MoveTo(1), AnswerStep::Submit]);
}

// ---------------------------------------------------------------------------
// The folder trust and the Bypass Permissions warning. Before: unknown on
// screen and at launch (`no_input_box`: `enter to confirm` is not 2.1.332's
// `Enter to confirm`), so a launch in a new folder waited for the terminal.

#[test]
fn folder_trust_on_screen_never_offers_exit() {
    let first = dialog(claude::read(&text("trust346")));
    assert_eq!(first.kind, DialogKind::Trust);
    assert_eq!(labels(&first), ["No, exit", "Yes, I trust this folder"]);
    assert!(first.options[0].ends_agent && !first.options[1].ends_agent);
    assert_eq!((first.selected, first.esc), (Some(0), EscMeaning::Unknown));
    let moved = dialog(claude::read(&ansi("trust346-yes-selected")));
    assert_eq!((moved.selected, moved.fingerprint()), (Some(1), first.fingerprint()));
}

#[test]
fn folder_trust_at_launch() {
    let a = ask(launch(&text("trust346")));
    assert_eq!((&a.kind, a.title.as_str()), (&RequestKind::Trust, "Accessing workspace"));
    assert_eq!(a.subject.paths, ["/Users/example/work/demo"]);
    assert!(a.message.as_deref().unwrap().starts_with("Quick safety check:"), "{:?}", a.message);
    assert_eq!(offered(&a), [("o1", "No, exit", OptionKind::Decline), ("o2", "Yes, I trust this folder", OptionKind::AllowAlways)]);
    assert_eq!(a.keys("o2").unwrap(), ["down", "enter"]);
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    let moved = ask(launch(&ansi("trust346-yes-selected")));
    assert_eq!(moved.dialog.fingerprint(), a.dialog.fingerprint());
    assert_eq!(moved.keys("o1").unwrap(), ["up", "enter"]);
    assert_eq!(moved.keys("o2").unwrap(), ["enter"]);
}

#[test]
fn bypass_warning_at_launch() {
    for (name, s) in both("bypass346") {
        let a = ask(launch(&s));
        assert_eq!((&a.kind, a.title.as_str()), (&RequestKind::YoloConfirm, "WARNING: Claude Code running in Bypass Permissions mode"), "{name}");
        assert!(a.subject.paths.is_empty(), "{name}");
        assert!(a.message.as_deref().unwrap().starts_with("In this mode the agent runs commands"), "{name}: {:?}", a.message);
        assert_eq!(offered(&a), [("o1", "No, exit", OptionKind::Decline), ("o2", "Yes, I accept", OptionKind::AllowAlways)], "{name}");
        assert_eq!(a.keys("o2").unwrap(), ["down", "enter"], "{name}");
    }
    // Not a session's dialog: never a folder trust or a permission.
    assert_ne!(claude::read(&text("bypass346")).word(), "dialog");
}

// ---------------------------------------------------------------------------
// The pickers, their confirmations and the panels. Before: the pickers
// read as no picker (the footer's `esc to cancel` is lower case), so every
// `setting.set` waited without pressing anything; the pickers, the
// confirmations and the panels read as unknown (`no_input_box`).

#[test]
fn pickers_and_panels_are_pickers() {
    for name in ["setting346-model-first", "setting346-model", "setting346-effort", "setting346-effort-medium", "panel346-status", "panel346-config"] {
        for (name, s) in both(name) {
            assert_eq!(claude::read(&s), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None }, "{name}");
        }
    }
}

const MODELS: [&str; 10] = [
    "Default (recommended)",
    "router/gpt-6-luna",
    "Fable",
    "router/gpt-6-luna",
    "router/gpt-6-luna",
    "Router model 6",
    "Router model 7",
    "Router model 8",
    "Router model 9",
    "Router model 10",
];

#[test]
fn model_picker_search_field_then_list() {
    for (name, s) in both("setting346-model-first") {
        let p = claude_model_picker(&s).unwrap_or_else(|| panic!("{name}: no picker"));
        assert!(p.search_focused && !p.applies, "{name}: {p:?}");
        assert_eq!(p.rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), MODELS, "{name}");
        assert_eq!(p.rows.iter().map(|r| r.number).collect::<Vec<_>>(), (1..=10).map(Some).collect::<Vec<_>>(), "{name}");
        assert_eq!(p.rows[3].description.as_deref(), Some("Custom Sonnet model"), "{name}");
        assert_eq!((p.cursor, p.rows[1].current, p.effort.as_deref()), (Some(1), true, Some("low")), "{name}");
        assert!(claude_effort_picker(&s).is_none(), "{name}");
    }
    for (name, s) in both("setting346-model") {
        let p = claude_model_picker(&s).unwrap_or_else(|| panic!("{name}: no picker"));
        assert!(p.applies && !p.search_focused, "{name}: {p:?}");
        assert_eq!((p.cursor, p.rows.len()), (Some(1), 10), "{name}");
    }
}

#[test]
fn effort_slider() {
    for (name, s, at) in [("setting346-effort", 0), ("setting346-effort-medium", 1)].into_iter().flat_map(|(n, at)| both(n).into_iter().map(move |(name, s)| (name, s, at))) {
        let e = claude_effort_picker(&s).unwrap_or_else(|| panic!("{name}: no slider"));
        assert_eq!(e.levels, ["low", "medium", "high", "xhigh", "max"], "{name}");
        assert_eq!((e.at, e.applies), (Some(at), true), "{name}");
        assert!(claude_model_picker(&s).is_none(), "{name}");
    }
}

#[test]
fn switch_confirmations() {
    for (file, title, to) in [("setting346-model-confirm", "Switch model?", "Router model 6"), ("setting346-effort-confirm", "Change effort level?", "low")] {
        for (name, s) in both(file) {
            let d = dialog(claude::read(&s));
            assert_eq!(d.title, title, "{name}");
            assert_eq!(labels(&d), [format!("Yes, switch to {to}").as_str(), "No, go back"], "{name}");
            assert!(d.options.iter().all(|o| !o.ends_agent), "{name}");
            assert_eq!(claude_switch_confirm(&s), Some(SwitchConfirm { to: to.into(), on_yes: true }), "{name}");
        }
    }
}

/// `setting-model-applied` (2.1.332): the input box once a picker closed.
fn closed() -> Screen {
    text("setting-model-applied")
}

fn keys(k: &[&'static str]) -> SettingMove {
    SettingMove::Keys(k.to_vec())
}

/// The list focused with the cursor on row `n`.
fn model_at(n: usize) -> Screen {
    let t = raw("setting346-model", "txt").replace("  ❯ 2.  ", "    2.  ").replace(&format!("    {n}.  "), &format!("  ❯ {n}.  "));
    Screen::from_text(&t)
}

/// From the first frame: ↓ to the list, ↓ row by row to row 6 (the effort
/// row already shows the current low), `s`, Enter on the confirmation's
/// Yes, closed.
#[test]
fn model_walk() {
    let t = Target {
        value: "router-model-6".into(),
        index: Some(5),
        label: Some("Router model 6".into()),
        description: Some("via provider".into()),
        efforts: Some(["low", "medium", "high"].map(String::from).to_vec()),
    };
    let mut w = claude_model_walk(&t);
    assert_eq!(w.next(&closed()), SettingMove::Again);
    assert_eq!(w.next(&text("setting346-model-first")), keys(&["down"]));
    assert_eq!(w.next(&text("setting346-model-first")), SettingMove::Again);
    assert_eq!(w.next(&ansi("setting346-model")), keys(&["down"]));
    for n in 3..6 {
        assert_eq!(w.next(&model_at(n)), keys(&["down"]), "row {n}");
    }
    assert_eq!(w.next(&model_at(6)), keys(&["s"]));
    assert_eq!(w.next(&ansi("setting346-model-confirm")), keys(&["enter"]));
    assert_eq!(w.next(&ansi("setting346-model-confirm")), SettingMove::Again);
    assert_eq!(w.next(&closed()), SettingMove::Applied);
}

#[test]
fn effort_walk() {
    let mut w = claude_effort_walk(&Target { value: "low".into(), ..Default::default() });
    assert_eq!(w.next(&ansi("setting346-effort-medium")), keys(&["left"]));
    assert_eq!(w.next(&ansi("setting346-effort-medium")), SettingMove::Again);
    assert_eq!(w.next(&ansi("setting346-effort")), keys(&["s"]));
    assert_eq!(w.next(&text("setting346-effort-confirm")), keys(&["enter"]));
    assert_eq!(w.next(&closed()), SettingMove::Applied);
}
