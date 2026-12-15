//! Model and effort pickers (`screen::setting`): the readers against screens
//! captured in test sessions (Claude Code 2.1.332, agy 1.5.26; a gateway's
//! model names normalised), and the walks that drive them, step by step,
//! over captured and constructed screens. Plus the record side: what
//! Claude Code writes when a picker applies a choice.

use serde_json::json;
use std::io::Write;
use std::path::Path;
use yahui_agents::screen::setting::*;
use yahui_agents::screen::Screen;
use yahui_agents::{claude, Follower};
use yahui_protocol::agent::{SettingCategory, SettingNotApplied};

fn text(agent: &str, name: &str) -> Screen {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.txt"));
    Screen::from_text(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
}

fn ansi(agent: &str, name: &str) -> Screen {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.ansi"));
    Screen::from_ansi(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
}

/// Both captures of one screen.
fn both(agent: &str, name: &str) -> [Screen; 2] {
    [text(agent, name), ansi(agent, name)]
}

fn labels(p: &ModelPicker) -> Vec<&str> {
    p.rows.iter().map(|r| r.label.as_str()).collect()
}

// ---------------------------------------------------------------------------
// Claude Code 2.1.332: readers

#[test]
fn claude_model_picker_rows_cursor_current_and_effort() {
    for s in both("claude", "setting-model-current") {
        let p = claude_model_picker(&s).expect("the model picker");
        assert_eq!(labels(&p), ["Default (recommended)", "router/gpt-6-luna", "Fable", "router/gpt-6-luna", "router/gpt-6-luna"]);
        assert_eq!(p.rows.iter().map(|r| r.number).collect::<Vec<_>>(), [Some(1), Some(2), Some(3), Some(4), Some(5)]);
        // Repeated names are told apart by their descriptions.
        assert_eq!(p.rows[1].description.as_deref(), Some("Custom Opus model"));
        assert_eq!(p.rows[3].description.as_deref(), Some("Custom Sonnet model"));
        assert_eq!(p.rows[0].description.as_deref(), Some("Use the default model (currently router/gpt-6-luna[1m])"));
        assert_eq!((p.cursor, p.rows[1].current, p.rows[0].current), (Some(1), true, false));
        assert_eq!(p.effort.as_deref(), Some("low"));
        assert!(p.applies, "s: this session only");
        assert!(claude_effort_picker(&s).is_none());
    }
    // The effort row follows the cursor's model.
    let p = claude_model_picker(&text("claude", "setting-model-fable-row")).unwrap();
    assert_eq!((p.cursor, p.effort.as_deref()), (Some(2), Some("medium")));
    assert_eq!(p.rows[2].description.as_deref(), Some("Fable 5.2 · Most capable for your hardest and longest-running tasks · $8/$40 per Mtok"));
    let p = claude_model_picker(&text("claude", "setting-model-high")).unwrap();
    assert_eq!((p.cursor, p.effort.as_deref()), (Some(0), Some("high")));
    let p = claude_model_picker(&text("claude", "setting-model-terra")).unwrap();
    assert_eq!(p.rows[3].label, "router/gpt-6-terra");
    // After `s`: the input box, no picker.
    for s in both("claude", "setting-model-applied") {
        assert!(claude_model_picker(&s).is_none() && claude_effort_picker(&s).is_none());
    }
}

#[test]
fn claude_effort_slider_reads_the_level_under_the_mark() {
    for s in both("claude", "setting-effort-medium") {
        let e = claude_effort_picker(&s).expect("the effort slider");
        assert_eq!(e.levels, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!((e.at, e.applies), (Some(1), true));
        assert!(claude_model_picker(&s).is_none());
    }
    assert_eq!(claude_effort_picker(&text("claude", "setting-effort-high")).unwrap().at, Some(2));
    // The older capture (Claude Code 2.1.332, structure only): the mark at low.
    assert_eq!(claude_effort_picker(&text("claude", "effort-picker")).unwrap().at, Some(0));
}

#[test]
fn effort_words_as_the_agents_write_them() {
    assert_eq!(effort_word("Low"), "low");
    assert_eq!(effort_word("XHigh"), "xhigh");
    assert_eq!(effort_word("Extra high"), "xhigh");
    assert_eq!(effort_word("Max"), "max");
}

// ---------------------------------------------------------------------------
// agy 1.5.26: readers

#[test]
fn agy_model_picker_search_rows_and_current() {
    // (The two captures were read moments apart: the list had scrolled.)
    for s in both("agy", "setting-model-open") {
        let p = agy_model_picker(&s).expect("Switch Model");
        assert_eq!(p.rows.len(), 22, "the [a-b of 98 items] row is not a model");
        assert_eq!(p.search.as_deref(), Some(""));
        assert!(p.applies && !p.searching && p.cursor.is_some());
        assert_eq!(p.rows.iter().filter(|r| r.current).map(|r| r.label.as_str()).collect::<Vec<_>>(), ["router/codex/gpt-6-luna:low"]);
    }
    let p = agy_model_picker(&text("agy", "setting-model-open")).unwrap();
    let c = p.cursor.unwrap();
    assert_eq!((p.rows[c].label.as_str(), p.rows[c].current), ("router/codex/gpt-6-luna:low", true));
    assert_eq!(p.rows[c].description.as_deref(), Some("router/gpt-6-luna (images, toolCalls, thinking)"));
    for s in both("agy", "setting-model-search") {
        let p = agy_model_picker(&s).unwrap();
        assert_eq!(p.search.as_deref(), Some("gpt-6-luna"));
        assert!(p.searching, "Esc clears the search first");
        assert_eq!(&labels(&p)[..4], ["router/codex/gpt-6-luna", "router/codex/gpt-6-luna:low", "router/codex/gpt-6-luna:high", "router/codex/gpt-6-luna:medium"]);
        assert_eq!((p.cursor, p.rows[1].current), (Some(0), true));
    }
    // A built-in model: its name, and the effort slider under it is not a row.
    for s in both("agy", "setting-model-native") {
        let p = agy_model_picker(&s).unwrap();
        assert_eq!((labels(&p), p.cursor), (vec!["Gemini 4 Neon"], Some(0)));
    }
    for s in both("agy", "setting-model-set") {
        assert!(agy_model_picker(&s).is_none());
    }
}

#[test]
fn agy_effort_picker_and_a_model_without_effort() {
    for s in both("agy", "setting-effort-open") {
        let e = agy_effort_picker(&s).expect("Set Effort");
        assert_eq!(e.levels, ["low", "medium", "high", "xhigh"]);
        assert_eq!((e.at, e.applies), (Some(1), true));
        assert!(!agy_effort_not_adjustable(&s));
    }
    assert_eq!(agy_effort_picker(&text("agy", "setting-effort-high")).unwrap().at, Some(2));
    for s in both("agy", "setting-effort-not-adjustable") {
        assert!(agy_effort_picker(&s).is_none());
        assert!(agy_effort_not_adjustable(&s), "the last line under `> /effort`");
    }
    // An earlier "isn't adjustable" line under another command does not count.
    for s in both("agy", "setting-model-set") {
        assert!(!agy_effort_not_adjustable(&s));
    }
}

// ---------------------------------------------------------------------------
// Constructed screens for the walks (the captured layouts)

const CATALOG: [(&str, &str); 5] = [
    ("Default (recommended)", "Use the default model (currently router/gpt-6-luna[1m])"),
    ("router/gpt-6-luna", "Custom Opus model"),
    ("Fable", "Fable 5.2 · Most capable for your hardest and longest-running tasks · $8/$40 per Mtok"),
    ("router/gpt-6-luna", "Custom Sonnet model"),
    ("router/gpt-6-luna", "Custom Haiku model"),
];

/// Claude Code's `/model` picker: `cursor` and `current` are row numbers.
fn claude_picker(rows: &[(&str, &str)], cursor: usize, current: usize, effort: &str, session_key: bool) -> Screen {
    let mut s = String::from(" ▐▛███▛█   Claude Code v2.1.332\n\n");
    s.push_str(&"▔".repeat(119));
    s.push_str("\n  Select model\n  Your pick is the default for new sessions. For other models, use --model.\n\n");
    for (i, (l, d)) in rows.iter().enumerate() {
        let n = i + 1;
        let name = if n == current { format!("{l} ✔") } else { l.to_string() };
        let lead = if n == cursor { "  ❯ " } else { "    " };
        s.push_str(&format!("{lead}{n}. {name:<22}  {d}\n"));
    }
    s.push_str(&format!("\n  {effort} ←/→ to adjust\n\n"));
    s.push_str(if session_key { "  s to use this session only · Enter to save · Esc to cancel\n" } else { "  Enter to save · Esc to cancel\n" });
    Screen::from_text(&s)
}

/// Claude Code's `/effort` slider with the mark under level `at`.
fn claude_slider(at: usize) -> Screen {
    let words = "                             low     medium     high     xhigh      max      Tab to toggle";
    let starts = [29usize, 37, 48, 57, 67];
    let lens = [3usize, 6, 4, 5, 3];
    let col = starts[at] + lens[at] / 2;
    let mut rule: Vec<char> = format!("{}{}", " ".repeat(29), "─".repeat(42)).chars().collect();
    rule[col] = '▲';
    let rule: String = rule.into_iter().collect();
    Screen::from_text(&format!(
        "{}\n  Effort\n\n                             Faster                             Smarter\n{rule}      Ultracode  off\n{words}\n\n\n  ←/→ to adjust · s to use this session only · Enter to save · Esc to cancel\n",
        "▔".repeat(119)
    ))
}

fn claude_input() -> Screen {
    text("claude", "setting-model-applied")
}

/// agy's Switch Model picker.
fn agy_picker(search: &str, rows: &[&str], cursor: usize) -> Screen {
    let mut s = String::from("───────────\n>\n───────────\nSwitch Model\n");
    s.push_str(&format!("  Search: {search}\n          ────────────────────\n"));
    for (i, r) in rows.iter().enumerate() {
        let lead = if i == cursor { "> " } else { "  " };
        s.push_str(&format!("{lead}{r:<34}  router/gpt-6-luna (images, toolCalls, thinking)\n"));
    }
    let esc = if search.is_empty() { "esc Go Back" } else { "esc Clear search" };
    s.push_str(&format!("Keyboard: ↑/↓ Navigate  enter Select  {esc}\n"));
    Screen::from_text(&s)
}

/// agy's Set Effort slider with level `at` of low…xhigh selected.
fn agy_slider(at: usize) -> Screen {
    let marks: String = (0..4).map(|i| if i < at { "●━━━━━━━━━━" } else if i == at { "◉──────────" } else { "○──────────" }).collect();
    Screen::from_text(&format!(
        "───────────\n>\n───────────\nSet Effort\n  ◂      {}      ▸\n        low      medium      high       xhigh\n    Balanced speed\nKeyboard: ←/→ Effort  enter Select  esc Go Back\n",
        marks.trim_end_matches(['─', '━'])
    ))
}

fn agy_input() -> Screen {
    text("agy", "setting-model-set")
}

fn keys(k: &[&'static str]) -> SettingMove {
    SettingMove::Keys(k.to_vec())
}

fn target(index: usize, efforts: &[&str]) -> Target {
    let (l, d) = CATALOG[index];
    Target {
        value: ["default", "opus", "fable", "sonnet", "haiku"][index].into(),
        index: Some(index),
        label: Some(l.into()),
        description: Some(d.into()),
        efforts: Some(efforts.iter().map(|e| (*e).to_owned()).collect()),
    }
}

const ALL: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

// ---------------------------------------------------------------------------
// Claude Code: walks

/// A repeated display name: the walk goes by the catalog's place and checks
/// name and description there; the current effort is kept; then `s`.
#[test]
fn claude_model_walk_to_a_repeated_name_keeps_the_effort_and_applies_for_the_session() {
    let mut w = claude_model_walk(&target(3, &ALL));
    // Typed /model: the picker is not drawn yet.
    assert_eq!(w.next(&claude_input()), SettingMove::Again);
    assert_eq!(w.next(&text("claude", "setting-model-current")), keys(&["down"]));
    // Not redrawn yet: read again.
    assert_eq!(w.next(&claude_picker(&CATALOG, 2, 2, "○ Low effort", true)), SettingMove::Again);
    assert_eq!(w.next(&claude_picker(&CATALOG, 3, 2, "◐ Medium effort (default)", true)), keys(&["down"]));
    // On row 4 (Sonnet's alias) the effort row shows low already.
    assert_eq!(w.next(&claude_picker(&CATALOG, 4, 2, "○ Low effort", true)), keys(&["s"]));
    assert_eq!(w.next(&claude_picker(&CATALOG, 4, 2, "○ Low effort", true)), SettingMove::Again);
    assert_eq!(w.next(&claude_input()), SettingMove::Applied);
}

#[test]
fn claude_model_walk_moves_the_effort_back_to_the_current_one() {
    let mut w = claude_model_walk(&target(2, &ALL));
    assert_eq!(w.next(&text("claude", "setting-model-current")), keys(&["down"]));
    // Fable's row shows its own default effort: left to low, checked, then s.
    assert_eq!(w.next(&text("claude", "setting-model-fable-row")), keys(&["left"]));
    assert_eq!(w.next(&text("claude", "setting-model-fable-row")), SettingMove::Again);
    assert_eq!(w.next(&claude_picker(&CATALOG, 3, 2, "○ Low effort", true)), keys(&["s"]));
    assert_eq!(w.next(&claude_input()), SettingMove::Applied);

    // A model that does not take the current effort keeps its own.
    let mut w = claude_model_walk(&target(2, &["medium", "high"]));
    assert_eq!(w.next(&text("claude", "setting-model-current")), keys(&["down"]));
    assert_eq!(w.next(&text("claude", "setting-model-fable-row")), keys(&["s"]));
}

#[test]
fn claude_model_walk_leaves_when_the_row_is_another_model() {
    // The catalog was read before the gateway mapped Sonnet's alias elsewhere.
    let mut w = claude_model_walk(&target(3, &ALL));
    assert_eq!(w.next(&text("claude", "setting-model-terra")), keys(&["esc"]));
    assert_eq!(w.next(&text("claude", "setting-model-terra")), SettingMove::Again);
    assert_eq!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, "the picker's model at the catalog's place is another one"));
}

#[test]
fn claude_model_walk_leaves_when_the_picker_has_fewer_rows() {
    let mut t = target(1, &ALL);
    t.index = Some(6);
    let mut w = claude_model_walk(&t);
    assert_eq!(w.next(&claude_picker(&CATALOG, 4, 2, "○ Low effort", true)), keys(&["down"]));
    assert_eq!(w.next(&claude_picker(&CATALOG, 5, 2, "○ Low effort", true)), keys(&["down"]));
    // Down from the last row wraps to the first: row 7 is not there.
    assert_eq!(w.next(&claude_picker(&CATALOG, 1, 2, "○ Low effort", true)), keys(&["esc"]));
    assert!(matches!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, _)));
}

#[test]
fn claude_model_walk_never_presses_what_saves_the_default() {
    // No session-only key in the footer: Esc, nothing applied.
    let mut w = claude_model_walk(&target(0, &ALL));
    assert_eq!(w.next(&claude_picker(&CATALOG, 2, 2, "○ Low effort", false)), keys(&["esc"]));
    assert!(matches!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::PickerUnreadable, _)));

    // The selection lands elsewhere than one row on: Esc.
    let mut w = claude_model_walk(&target(4, &ALL));
    assert_eq!(w.next(&claude_picker(&CATALOG, 2, 2, "○ Low effort", true)), keys(&["down"]));
    assert_eq!(w.next(&claude_picker(&CATALOG, 5, 2, "○ Low effort", true)), keys(&["esc"]));

    // Every key a walk presses is an arrow, `s` or Esc.
    for i in 0..5 {
        let mut w = claude_model_walk(&target(i, &ALL));
        let mut cursor = 2;
        for _ in 0..12 {
            match w.next(&claude_picker(&CATALOG, cursor, 2, "○ Low effort", true)) {
                SettingMove::Keys(k) => {
                    assert!(k.iter().all(|k| ["up", "down", "left", "right", "s", "esc"].contains(k)), "{k:?}");
                    match k[0] {
                        "down" => cursor += 1,
                        "up" => cursor -= 1,
                        _ => break,
                    }
                }
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn claude_model_walk_stalls() {
    // The picker never opened: nothing is pressed (Esc would stop a turn).
    let mut w = claude_model_walk(&target(1, &ALL));
    assert_eq!(w.next(&claude_input()), SettingMove::Again);
    assert_eq!(w.stalled(&claude_input()), SettingMove::Stop(SettingNotApplied::PickerUnreadable, "the picker did not open"));
    // The cursor does not move: Esc, then the reason once it is closed.
    let mut w = claude_model_walk(&target(3, &ALL));
    let still = claude_picker(&CATALOG, 2, 2, "○ Low effort", true);
    assert_eq!(w.next(&still), keys(&["down"]));
    assert_eq!(w.next(&still), SettingMove::Again);
    assert_eq!(w.stalled(&still), keys(&["esc"]));
    assert!(matches!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::PickerUnreadable, _)));
}

// ---------------------------------------------------------------------------
// Claude Code 2.1.337: a catalog too long for the pane

/// The rows of the 32-model catalog in `setting-model-wide-first`.
fn wide_row(n: usize) -> (String, String) {
    match n {
        1 => ("Default (recommended)".into(), "Use the default model (currently router/gpt-6-luna[1m])".into()),
        6 => ("DeepSeek V4 Flash".into(), "Router model · fast".into()),
        32 => ("Opus (1M context)".into(), "Opus with 1M context · Best for everyday, complex tasks".into()),
        n => (format!("Router model {n}"), "Router model · via gateway".into()),
    }
}

/// The scrolling picker with rows `top..top + 10` shown, the cursor on row
/// `cursor`, row 32 current, the list focused (the footer offers `s`).
fn claude_wide(top: usize, cursor: usize) -> Screen {
    let mut s = String::from(" ▐▛███▛█   Claude Code v2.1.337\n\n");
    s.push_str(&"▔".repeat(120));
    s.push_str("\n  Select model\n  Your pick is the default for new sessions. For other models, use --model.\n\n  ⌕ Search models…\n\n");
    if top > 1 {
        s.push_str(&format!("    ↑ {} more\n", top - 1));
    }
    for n in top..top + 10 {
        let (l, d) = wide_row(n);
        let l = if n == 32 { format!("{l} ✔") } else { l };
        let lead = if n == cursor { "  ❯ " } else { "    " };
        s.push_str(&format!("{lead}{n}. {l:<36}{d}\n"));
    }
    if top + 9 < 32 {
        s.push_str(&format!("    ↓ {} more\n", 32 - (top + 9)));
    }
    s.push_str("\n  ○ Low effort ←/→ to adjust\n\n  ↑/↓ to navigate · s to use this session only · / to search · Enter to save · Esc to cancel\n");
    Screen::from_text(&s)
}

fn wide_target() -> Target {
    let (l, d) = wide_row(6);
    Target { value: "deepseek-v4-flash".into(), index: Some(5), label: Some(l), description: Some(d), efforts: Some(ALL.iter().map(|e| (*e).to_owned()).collect()) }
}

/// The scrolling picker's first frame has its search field focused (no
/// `s`, `↓ to navigate`; a hand-written frame after the live run's
/// description): one ↓ before anything else, then up to row 6 with the
/// list scrolling, the effort kept, `s`, and Yes on the confirmation.
/// Before: the first frame read as a picker without the session-only key
/// and the walk left with Esc.
#[test]
fn claude_model_walk_focuses_a_scrolling_list_first_and_scrolls_to_the_row() {
    let first = text("claude", "setting-model-wide-first");
    let p = claude_model_picker(&first).expect("the scrolling picker");
    assert!(p.search_focused && !p.applies, "{p:?}");
    assert_eq!(p.rows.iter().map(|r| r.number).collect::<Vec<_>>(), (23..=32).map(Some).collect::<Vec<_>>());
    assert_eq!((p.cursor, p.rows[9].current, p.effort.as_deref()), (Some(9), true, Some("low")));
    let p = claude_model_picker(&claude_wide(23, 32)).unwrap();
    assert!(p.applies && !p.search_focused);

    let mut w = claude_model_walk(&wide_target());
    assert_eq!(w.next(&first), keys(&["down"]));
    // ↓ not shown yet: read again, nothing else pressed.
    assert_eq!(w.next(&first), SettingMove::Again);
    // The list has the focus; the cursor stayed on row 32.
    let mut cursor = 32;
    let mut top = 23;
    loop {
        let step = w.next(&claude_wide(top, cursor));
        if cursor == 6 {
            assert_eq!(step, keys(&["s"]));
            break;
        }
        assert_eq!(step, keys(&["up"]), "at row {cursor}");
        cursor -= 1;
        top = top.min(cursor);
    }
    let confirm = Screen::from_text(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/claude/setting-model-confirm.txt")).unwrap().replace("router/gpt-6-terra", "DeepSeek V4 Flash"));
    assert_eq!(w.next(&confirm), keys(&["enter"]));
    assert_eq!(w.next(&claude_input()), SettingMove::Applied);
}

#[test]
fn claude_model_walk_leaves_a_scrolling_picker_that_never_offers_s() {
    // ↓ moved the focus but the footer still has no `s`: Esc.
    let mut w = claude_model_walk(&wide_target());
    assert_eq!(w.next(&text("claude", "setting-model-wide-first")), keys(&["down"]));
    let no_s = claude_picker(&CATALOG, 2, 2, "○ Low effort", false);
    assert_eq!(w.next(&no_s), keys(&["esc"]));
    assert_eq!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::PickerUnreadable, "the picker offers no key for this session only"));
    // ↓ changed nothing within the wait: Esc, never a second ↓, `s` or Enter.
    let mut w = claude_model_walk(&wide_target());
    let first = text("claude", "setting-model-wide-first");
    assert_eq!(w.next(&first), keys(&["down"]));
    assert_eq!(w.next(&first), SettingMove::Again);
    assert_eq!(w.stalled(&first), keys(&["esc"]));
    assert!(matches!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::PickerUnreadable, _)));
}

#[test]
fn claude_effort_walk_moves_one_level_at_a_time() {
    let mut w = claude_effort_walk(&Target { value: "high".into(), ..Default::default() });
    assert_eq!(w.next(&claude_input()), SettingMove::Again);
    assert_eq!(w.next(&text("claude", "setting-effort-medium")), keys(&["right"]));
    assert_eq!(w.next(&text("claude", "setting-effort-medium")), SettingMove::Again);
    assert_eq!(w.next(&text("claude", "setting-effort-high")), keys(&["s"]));
    assert_eq!(w.next(&claude_input()), SettingMove::Applied);

    let mut w = claude_effort_walk(&Target { value: "low".into(), ..Default::default() });
    assert_eq!(w.next(&claude_slider(3)), keys(&["left"]));
    assert_eq!(w.next(&claude_slider(2)), keys(&["left"]));
    assert_eq!(w.next(&claude_slider(1)), keys(&["left"]));
    assert_eq!(w.next(&claude_slider(0)), keys(&["s"]));

    // A level the slider does not have.
    let mut w = claude_effort_walk(&Target { value: "ultra".into(), ..Default::default() });
    assert_eq!(w.next(&claude_slider(1)), keys(&["esc"]));
    assert!(matches!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, _)));
}

// ---------------------------------------------------------------------------
// Claude Code 2.1.337: the cached-context confirmation after `s`

#[test]
fn claude_switch_confirmations_read_as_dialogs_naming_the_value() {
    use yahui_agents::screen::{claude as cs, ScreenState};
    for (name, title, to, on_yes) in [
        ("setting-model-confirm", "Switch model?", "router/gpt-6-terra", true),
        ("setting-model-confirm-no", "Switch model?", "router/gpt-6-terra", false),
        ("setting-effort-confirm", "Change effort level?", "high", true),
        ("setting-effort-confirm-no", "Change effort level?", "high", false),
    ] {
        for s in both("claude", name) {
            let ScreenState::Dialog { dialog } = cs::read(&s) else { panic!("{name}: {:?}", cs::read(&s)) };
            assert_eq!(dialog.title, title, "{name}");
            assert_eq!(dialog.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), [format!("Yes, switch to {to}").as_str(), "No, go back"], "{name}");
            assert_eq!(dialog.selected, Some(if on_yes { 0 } else { 1 }), "{name}");
            assert!(dialog.options.iter().all(|o| !o.ends_agent), "{name}");
            assert_eq!(claude_switch_confirm(&s), Some(SwitchConfirm { to: to.into(), on_yes }), "{name}");
            assert!(claude_model_picker(&s).is_none() && claude_effort_picker(&s).is_none(), "{name}");
        }
    }
    // The pickers themselves are no confirmation.
    assert_eq!(claude_switch_confirm(&text("claude", "setting-model-current")), None);
    assert_eq!(claude_switch_confirm(&text("claude", "setting-effort-high")), None);
}

/// The catalog of the captured confirmation: row 5 routes to Terra.
const TERRA: [(&str, &str); 5] = [CATALOG[0], CATALOG[1], CATALOG[2], CATALOG[3], ("router/gpt-6-terra", "Custom Haiku model")];

fn terra_target() -> Target {
    Target { value: "haiku".into(), index: Some(4), label: Some(TERRA[4].0.into()), description: Some(TERRA[4].1.into()), efforts: Some(ALL.iter().map(|e| (*e).to_owned()).collect()) }
}

/// After `s` the confirmation names the target: Enter on Yes, then the
/// input box. Before: the confirmation was taken for the closed picker
/// (`Applied`), the walk went on to the record and the switch never applied.
#[test]
fn claude_model_walk_confirms_the_switch_it_asked_for() {
    let mut w = claude_model_walk(&terra_target());
    assert_eq!(w.next(&claude_picker(&TERRA, 5, 2, "○ Low effort", true)), keys(&["s"]));
    assert_eq!(w.next(&text("claude", "setting-model-confirm")), keys(&["enter"]));
    // Not closed yet: Enter is not pressed twice.
    assert_eq!(w.next(&ansi("claude", "setting-model-confirm")), SettingMove::Again);
    assert_eq!(w.next(&claude_input()), SettingMove::Applied);
}

#[test]
fn claude_model_walk_leaves_a_confirmation_for_another_model_or_on_no() {
    // The walk applied Sonnet's row; the agent asks to switch to Terra.
    let mut w = claude_model_walk(&target(3, &ALL));
    assert_eq!(w.next(&claude_picker(&CATALOG, 4, 2, "○ Low effort", true)), keys(&["s"]));
    assert_eq!(w.next(&text("claude", "setting-model-confirm")), keys(&["esc"]));
    // Esc goes back to the picker: Esc again closes it.
    assert_eq!(w.next(&claude_picker(&CATALOG, 4, 2, "○ Low effort", true)), keys(&["esc"]));
    assert_eq!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, "the agent asks to switch to another value than the walk's"));

    // The cursor is on No: nothing is confirmed.
    let mut w = claude_model_walk(&terra_target());
    assert_eq!(w.next(&claude_picker(&TERRA, 5, 2, "○ Low effort", true)), keys(&["s"]));
    assert_eq!(w.next(&text("claude", "setting-model-confirm-no")), keys(&["esc"]));
    assert_eq!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::PickerUnreadable, "the confirmation's selection is not on Yes"));

    // Enter pressed and the confirmation stays: Esc after the wait.
    let mut w = claude_model_walk(&terra_target());
    let _ = w.next(&claude_picker(&TERRA, 5, 2, "○ Low effort", true));
    let confirm = text("claude", "setting-model-confirm");
    assert_eq!(w.next(&confirm), keys(&["enter"]));
    assert_eq!(w.next(&confirm), SettingMove::Again);
    assert_eq!(w.stalled(&confirm), keys(&["esc"]));
}

#[test]
fn claude_effort_walk_confirms_the_level_it_asked_for() {
    let mut w = claude_effort_walk(&Target { value: "high".into(), ..Default::default() });
    assert_eq!(w.next(&text("claude", "setting-effort-high")), keys(&["s"]));
    assert_eq!(w.next(&text("claude", "setting-effort-confirm")), keys(&["enter"]));
    assert_eq!(w.next(&text("claude", "setting-effort-confirm")), SettingMove::Again);
    assert_eq!(w.next(&claude_input()), SettingMove::Applied);

    // A confirmation for another level than the walk's: Esc, Esc.
    let mut w = claude_effort_walk(&Target { value: "medium".into(), ..Default::default() });
    assert_eq!(w.next(&text("claude", "setting-effort-medium")), keys(&["s"]));
    assert_eq!(w.next(&text("claude", "setting-effort-confirm")), keys(&["esc"]));
    assert_eq!(w.next(&text("claude", "setting-effort-high")), keys(&["esc"]));
    assert!(matches!(w.next(&claude_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, _)));
}

// ---------------------------------------------------------------------------
// agy: walks

const LUNA: [&str; 4] = ["router/codex/gpt-6-luna", "router/codex/gpt-6-luna:low", "router/codex/gpt-6-luna:high", "router/codex/gpt-6-luna:medium"];

#[test]
fn agy_model_walk_searches_moves_by_what_rows_show_and_selects() {
    let id = "router/codex/gpt-6-luna:medium";
    let mut w = agy_model_walk(&Target { value: id.into(), efforts: Some(vec![]), ..Default::default() });
    assert_eq!(w.next(&agy_input()), SettingMove::Again);
    assert_eq!(w.next(&text("agy", "setting-model-open")), SettingMove::Type(id.into()));
    // The search box has not taken it yet.
    assert_eq!(w.next(&agy_picker("", &LUNA, 0)), SettingMove::Again);
    // Several rows match: the cursor goes to the one that shows the id.
    assert_eq!(w.next(&agy_picker(id, &LUNA, 0)), keys(&["down"]));
    assert_eq!(w.next(&agy_picker(id, &LUNA, 1)), keys(&["down"]));
    assert_eq!(w.next(&agy_picker(id, &LUNA, 2)), keys(&["down"]));
    assert_eq!(w.next(&agy_picker(id, &LUNA, 3)), keys(&["enter"]));
    assert_eq!(w.next(&agy_picker(id, &LUNA, 3)), SettingMove::Again);
    assert_eq!(w.next(&agy_input()), SettingMove::Applied);

    // The captured search box shows the id's end and the cursor is on the
    // row that shows the id: Enter.
    let mut w = agy_model_walk(&Target { value: id.into(), ..Default::default() });
    let _ = w.next(&agy_picker("", &LUNA, 0));
    assert_eq!(w.next(&text("agy", "setting-model-search-medium")), keys(&["enter"]));
    // A box that shows other text than an end of the typed one: wait.
    let mut w = agy_model_walk(&Target { value: id.into(), ..Default::default() });
    let _ = w.next(&agy_picker("", &LUNA, 0));
    assert_eq!(w.next(&text("agy", "setting-model-search")), SettingMove::Again);
}

/// agy's search box shows only the tail of a long id (`una:medium`), and
/// the filtered list's first row is another model: the walk takes the
/// box's tail as the typed text, moves to the row that shows exactly the
/// id, and selects it. Before: the walk waited for the box to show the
/// whole id, and left after the wait.
#[test]
fn agy_model_walk_selects_the_exact_row_when_the_box_shows_the_ids_end() {
    let id = "router/codex/gpt-6-luna:medium";
    let filtered = ["router/codex/gpt-5.6-luna:medium", id, "router/codex/gpt-6-luna:medium-long"];
    let mut w = agy_model_walk(&Target { value: id.into(), efforts: Some(vec![]), ..Default::default() });
    assert_eq!(w.next(&agy_picker("", &LUNA, 0)), SettingMove::Type(id.into()));
    // Partly typed: the box shows a start, not an end, of the id.
    assert_eq!(w.next(&agy_picker("router/co", &LUNA, 0)), SettingMove::Again);
    assert_eq!(w.next(&agy_picker("una:medium", &filtered, 0)), keys(&["down"]));
    assert_eq!(w.next(&agy_picker("una:medium", &filtered, 0)), SettingMove::Again);
    assert_eq!(w.next(&agy_picker("una:medium", &filtered, 1)), keys(&["enter"]));
    assert_eq!(w.next(&agy_input()), SettingMove::Applied);

    // Only rows that merely contain the id: not offered, Esc out.
    let mut w = agy_model_walk(&Target { value: id.into(), ..Default::default() });
    let _ = w.next(&agy_picker("", &LUNA, 0));
    assert_eq!(w.next(&agy_picker("una:medium", &[filtered[0], filtered[2]], 0)), keys(&["esc"]));

    // A row may show the target's label.
    let mut w = agy_model_walk(&Target { value: "gemini-4-neon".into(), label: Some("Gemini 4 Neon".into()), ..Default::default() });
    assert_eq!(w.next(&agy_picker("", &LUNA, 0)), SettingMove::Type("gemini-4-neon".into()));
    assert_eq!(w.next(&agy_picker("neon", &["Gemini 4 Neon"], 0)), keys(&["enter"]));
}

#[test]
fn agy_model_walk_leaves_a_search_with_two_escapes_one_at_a_time() {
    let id = "router/codex/gpt-9-none";
    let mut w = agy_model_walk(&Target { value: id.into(), ..Default::default() });
    assert_eq!(w.next(&agy_picker("", &LUNA, 0)), SettingMove::Type(id.into()));
    // No row shows the id: Esc clears the search, a second Esc leaves.
    assert_eq!(w.next(&agy_picker(id, &[], 0)), keys(&["esc"]));
    assert_eq!(w.next(&agy_picker(id, &[], 0)), SettingMove::Again);
    assert_eq!(w.next(&agy_picker("", &LUNA, 0)), keys(&["esc"]));
    assert_eq!(w.next(&agy_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, "agy's picker does not list the model"));
}

#[test]
fn agy_effort_walk_and_a_model_whose_effort_is_fixed() {
    let mut w = agy_effort_walk(&Target { value: "high".into(), ..Default::default() });
    assert_eq!(w.next(&text("agy", "setting-effort-open")), keys(&["right"]));
    assert_eq!(w.next(&text("agy", "setting-effort-open")), SettingMove::Again);
    assert_eq!(w.next(&text("agy", "setting-effort-high")), keys(&["enter"]));
    assert_eq!(w.next(&text("agy", "setting-effort-high")), SettingMove::Again);
    assert_eq!(w.next(&text("agy", "setting-effort-set")), SettingMove::Applied);

    let mut w = agy_effort_walk(&Target { value: "low".into(), ..Default::default() });
    assert_eq!(w.next(&agy_slider(3)), keys(&["left"]));
    assert_eq!(w.next(&agy_slider(2)), keys(&["left"]));

    // agy answers with a line instead of the slider: nothing to leave.
    let mut w = agy_effort_walk(&Target { value: "high".into(), ..Default::default() });
    assert_eq!(w.next(&text("agy", "setting-effort-not-adjustable")), SettingMove::Stop(SettingNotApplied::ValueNotOffered, "agy says the model's effort is not adjustable"));

    // A level the slider does not have.
    let mut w = agy_effort_walk(&Target { value: "max".into(), ..Default::default() });
    assert_eq!(w.next(&agy_slider(1)), keys(&["esc"]));
    assert!(matches!(w.next(&agy_input()), SettingMove::Stop(SettingNotApplied::ValueNotOffered, _)));
}

// ---------------------------------------------------------------------------
// Claude Code's record: what a picker applied

fn cc(uuid: &str, ts: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut v = json!({"parentUuid": null, "isSidechain": false, "uuid": uuid, "timestamp": ts, "userType": "external",
        "entrypoint": "cli", "cwd": "/Users/example/demo", "sessionId": "s1", "version": "2.1.332", "gitBranch": "main"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// `/model` applied with `s`, as 2.1.332 records it before any turn: the
/// command, the caveat, the output, three `user` entries.
fn model_switch(n: &str, ts: &str, out: &str) -> Vec<serde_json::Value> {
    picker_answer(n, ts, "model", out)
}

/// A bare picker command (`/model`, `/effort`) and its output, as 2.1.332
/// and 2.1.346 record it once the picker is closed: the caveat, the command
/// without arguments, the output, three `user` entries at one time.
fn picker_answer(n: &str, ts: &str, command: &str, out: &str) -> Vec<serde_json::Value> {
    let user = |id: &str, c: &str| cc(id, ts, json!({"type": "user", "message": {"role": "user", "content": c}}));
    vec![
        user(&format!("{n}-cav"), "<local-command-caveat>Caveat: the messages below were generated by the user while running local commands.</local-command-caveat>"),
        user(&format!("{n}-cmd"), &format!("<command-name>/{command}</command-name>\n            <command-message>{command}</command-message>\n            <command-args></command-args>")),
        user(&format!("{n}-out"), &format!("<local-command-stdout>{out}</local-command-stdout>")),
    ]
}

fn append(path: &Path, recs: &[serde_json::Value]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    for r in recs {
        writeln!(f, "{r}").unwrap();
    }
}

fn setting(f: &Follower, c: SettingCategory) -> Option<(String, Option<String>)> {
    f.projection().info().setting(&c).map(|s| (s.value.clone(), s.observed_at.clone()))
}

#[test]
fn a_picker_switch_is_the_current_model_and_effort_until_the_next_reply() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut f = Follower::new(&path, claude::factory);
    append(&path, &model_switch("m1", "2026-12-09T09:52:38.025Z", "Set model to `router/gpt-6-terra` for this session only with `high` effort"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Model), Some(("router/gpt-6-terra".into(), Some("2026-12-09T09:52:38.025Z".into()))));
    assert_eq!(setting(&f, SettingCategory::Effort).map(|s| s.0).as_deref(), Some("high"));

    // Another alias of the same model: the value stays, its time is renewed.
    append(&path, &model_switch("m2", "2026-12-09T09:53:00.000Z", "Set model to `router/gpt-6-terra` for this session only with `high` effort"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Model).and_then(|s| s.1).as_deref(), Some("2026-12-09T09:53:00.000Z"));

    // The default model's name without its mark; `/effort`'s answer.
    append(&path, &model_switch("m3", "2026-12-09T09:54:00.000Z", "Set model to router/gpt-6-luna[1m] (default) for this session only with medium effort"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Model).map(|s| s.0).as_deref(), Some("router/gpt-6-luna[1m]"));
    assert_eq!(setting(&f, SettingCategory::Effort).map(|s| s.0).as_deref(), Some("medium"));
    append(&path, &model_switch("m4", "2026-12-09T09:55:00.000Z", "Set effort level to high (this session only): Comprehensive implementation"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Effort).map(|s| s.0).as_deref(), Some("high"));

    // The next reply states the model and effort the agent ran with.
    append(
        &path,
        &[cc("a1", "2026-12-09T09:56:07.913Z", json!({"type": "assistant", "effort": "high", "message": {"id": "r1", "model": "router/gpt-6-luna", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "OK"}]}}))],
    );
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Model).map(|s| s.0).as_deref(), Some("router/gpt-6-luna"));
}

#[test]
fn what_a_local_command_says_it_set() {
    use SettingCategory::{Effort, Model};
    let s = |t: &str| claude::switched(t);
    assert_eq!(s("Set model to `router/gpt-6-terra` for this session only with `high` effort"), [(Model, "router/gpt-6-terra".into()), (Effort, "high".into())]);
    assert_eq!(s("Set model to Sonnet 5.5 for this session only with low effort"), [(Model, "Sonnet 5.5".into()), (Effort, "low".into())]);
    assert_eq!(s("Set model to router/gpt-6-luna and saved as your default for new sessions"), [(Model, "router/gpt-6-luna".into())]);
    assert_eq!(s("Set effort level to high (this session only): Comprehensive"), [(Effort, "high".into())]);
    assert!(s("Kept model as router/gpt-6-luna").is_empty());
    // Esc that closes a picker after the confirmation was declined.
    assert!(s("Cancelled").is_empty());
}

/// A walk that left the confirmation closes the picker with Esc, and
/// Claude Code records `Cancelled` as the command's output: no setting,
/// and the one recorded before keeps its value and time.
#[test]
fn a_cancelled_picker_in_the_record_is_no_setting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut f = Follower::new(&path, claude::factory);
    append(&path, &model_switch("m1", "2026-12-09T09:52:38.025Z", "Set model to `router/gpt-6-terra` for this session only with `high` effort"));
    f.poll().unwrap();
    let (model, effort) = (setting(&f, SettingCategory::Model), setting(&f, SettingCategory::Effort));
    append(&path, &model_switch("m2", "2026-12-09T09:53:00.000Z", "Cancelled"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Model), model);
    assert_eq!(setting(&f, SettingCategory::Effort), effort);
}

// ---------------------------------------------------------------------------
// Claude Code's record: a setting command refused

/// 2.1.346's answer to `/effort` applied with `s` while
/// `CLAUDE_CODE_EFFORT_LEVEL` is set to another level.
const ENV_REFUSAL: &str = "CLAUDE_CODE_EFFORT_LEVEL=low overrides this session — clear it and medium takes over";

#[test]
fn what_a_local_command_says_it_refused() {
    let r = |t: &str| claude::refused(t);
    assert_eq!(r(ENV_REFUSAL).as_deref(), Some(ENV_REFUSAL));
    // The first line, trimmed; the variable anywhere before `overrides`.
    assert_eq!(r(&format!("\n  {ENV_REFUSAL}  \nmore")).as_deref(), Some(ENV_REFUSAL));
    assert_eq!(r("Not applied: EXAMPLE_LEVEL=high overrides effort this session").as_deref(), Some("Not applied: EXAMPLE_LEVEL=high overrides effort this session"));
    // Bounded like other agent lines.
    assert!(r(&format!("EXAMPLE_LEVEL=low overrides {}", "x".repeat(1000))).is_some_and(|l| l.len() <= 300));
    // What sets, keeps or cancels, and lines that only look alike.
    for t in [
        "Set effort level to medium (this session only): Balanced approach with standard implementation and testing",
        "Set model to `router/gpt-6-terra` for this session only with `high` effort",
        "Kept model as router/gpt-6-luna",
        "Cancelled",
        "Your project settings override this session",
        "Cleared it, but EXAMPLE_LEVEL=low still applies",
        "example_level=low overrides this session",
        "",
    ] {
        assert_eq!(r(t), None, "{t}");
    }
}

/// 2.1.346 with `CLAUDE_CODE_EFFORT_LEVEL=low` (observed in a test
/// session: the slider opens on the variable's level, `s` on another one
/// closes it, and the three records hold this answer; the effort stays):
/// the answer is the effort's refusal, with its line and time; the recorded
/// effort keeps its value and time. Before: no refusal was read.
#[test]
fn an_effort_the_environment_fixes_is_refused_in_the_record() {
    use yahui_agents::projection::SettingRefusal;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut f = Follower::new(&path, claude::factory);
    let refused = |f: &Follower| f.projection().facts().setting_refused.clone();
    append(&path, &picker_answer("e1", "2026-12-09T10:00:00.000Z", "effort", "Set effort level to low (this session only): Quick, straightforward implementation"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Effort), Some(("low".into(), Some("2026-12-09T10:00:00.000Z".into()))));
    assert_eq!(refused(&f), None);

    append(&path, &picker_answer("e2", "2026-12-09T10:01:00.000Z", "effort", ENV_REFUSAL));
    f.poll().unwrap();
    let first = SettingRefusal { category: SettingCategory::Effort, message: ENV_REFUSAL.into(), observed_at: Some("2026-12-09T10:01:00.000Z".into()) };
    assert_eq!(refused(&f), Some(first.clone()));
    assert_eq!(setting(&f, SettingCategory::Effort), Some(("low".into(), Some("2026-12-09T10:00:00.000Z".into()))));

    // The level the variable names is accepted: the effort is renewed, the
    // refusal stays the earlier one.
    append(&path, &picker_answer("e3", "2026-12-09T10:02:00.000Z", "effort", "Set effort level to low (this session only): Quick, straightforward implementation"));
    f.poll().unwrap();
    assert_eq!(setting(&f, SettingCategory::Effort).and_then(|s| s.1).as_deref(), Some("2026-12-09T10:02:00.000Z"));
    assert_eq!(refused(&f), Some(first.clone()));

    // The same words answering a command that changes no setting are no
    // refusal.
    append(&path, &picker_answer("c1", "2026-12-09T10:03:00.000Z", "config", ENV_REFUSAL));
    f.poll().unwrap();
    assert_eq!(refused(&f), Some(first));

    // Refused again: a new refusal (its time).
    append(&path, &picker_answer("e4", "2026-12-09T10:04:00.000Z", "effort", ENV_REFUSAL));
    f.poll().unwrap();
    assert_eq!(refused(&f).and_then(|r| r.observed_at).as_deref(), Some("2026-12-09T10:04:00.000Z"));
}

/// The two `system` `local_command` records (the form of the Test Run's
/// recording: the command, then its output): the same refusal.
#[test]
fn a_refusal_in_local_command_records_is_read_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut f = Follower::new(&path, claude::factory);
    let system = |id: &str, c: &str| cc(id, "2026-12-09T10:05:00.000Z", json!({"type": "system", "subtype": "local_command", "level": "info", "content": c}));
    append(
        &path,
        &[
            system("s-effort", "<command-name>/effort</command-name>\n            <command-message>effort</command-message>\n            <command-args></command-args>"),
            system("s-effort-out", &format!("<local-command-stdout>{ENV_REFUSAL}</local-command-stdout>")),
        ],
    );
    f.poll().unwrap();
    let r = f.projection().facts().setting_refused.clone().unwrap();
    assert_eq!((r.category, r.message.as_str()), (SettingCategory::Effort, ENV_REFUSAL));
}
