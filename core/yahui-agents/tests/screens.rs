//! The screen readers against the captured screens
//! (`tests/fixtures/screens/<agent>/`) and against constructed negative
//! cases: transcript text that merely looks like a dialog must not match.

use std::path::Path;
use yahui_agents::screen::{agy, claude, codex, opencode, pi, *};
use yahui_protocol::agent::{OptionKind, RequestSubject};

fn fixture(agent: &str, name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.txt"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A styled capture (`.ansi`, Herdr's visible/ANSI read), captured in test
/// sessions (Codex 0.170, pi 1.6.1, omp 18.22.2) and sanitized like the
/// text ones.
fn ansi(agent: &str, name: &str) -> Screen {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.ansi"));
    Screen::from_ansi(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
}

fn fixture_ansi(agent: &str, name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.ansi"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn text(agent: &str, name: &str) -> Screen {
    Screen::from_text(&fixture(agent, name))
}

/// A text fixture with styles: the rows given are drawn faint from `col`.
fn styled(raw: &str, faint_rows: &[(usize, usize)]) -> Screen {
    let mut out = String::new();
    for (i, l) in raw.split('\n').enumerate() {
        match faint_rows.iter().find(|(r, _)| *r == i) {
            Some((_, col)) => {
                let (a, b): (String, String) = (l.chars().take(*col).collect(), l.chars().skip(*col).collect());
                out.push_str(&format!("{a}\x1b[2m{b}\x1b[22m"));
            }
            None => out.push_str(l),
        }
        out.push('\n');
    }
    Screen::from_ansi(&out)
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

// ---------------------------------------------------------------------------
// Codex 0.170

#[test]
fn codex_permission_shell() {
    let d = dialog(codex::read(&text("codex", "permission-shell")));
    assert_eq!(d.kind, DialogKind::Permission);
    assert_eq!(d.title, "Would you like to run the following command?");
    assert_eq!(labels(&d), ["Yes, proceed", "Yes, and don't ask again for commands that start with `ls -la`", "No, and tell Codex what to do differently"]);
    assert_eq!(d.options[0].key.as_deref(), Some("y"));
    assert_eq!(d.options[2].key.as_deref(), Some("esc"));
    assert_eq!(d.options.iter().map(|o| o.digit).collect::<Vec<_>>(), [Some(1), Some(2), Some(3)]);
    assert_eq!(d.selected, Some(0));
    assert_eq!(d.esc, EscMeaning::AbortTurn);
    assert!(d.subject.iter().any(|l| l == "$ ls -la"));
    assert!(d.subject.iter().any(|l| l.starts_with("Reason: May I run ls -la")));
    assert!(d.answerable());
    assert_eq!(answer_steps(&d, 2), vec![AnswerStep::MoveTo(2), AnswerStep::Submit]);
}

#[test]
fn codex_permission_edit() {
    let d = dialog(codex::read(&text("codex", "permission-edit")));
    assert_eq!(d.kind, DialogKind::Permission);
    assert_eq!(d.title, "Would you like to make the following edits?");
    assert_eq!(d.options.len(), 3);
    assert_eq!(d.options[1].key.as_deref(), Some("a"));
    assert!(d.subject.iter().any(|l| l == "Destination: /Users/user/work/outside.txt"));
    assert_eq!(d.selected, Some(0));
}

#[test]
fn codex_question() {
    let d = dialog(codex::read(&text("codex", "question")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!(d.question.as_deref(), Some("文件应使用哪种颜色？"));
    assert_eq!(labels(&d), ["红色", "绿色", "蓝色", "None of the above"]);
    assert_eq!(d.options[0].description.as_deref(), Some("选择红色作为文件颜色。"));
    assert_eq!(d.progress.as_deref(), Some("Question 1/1 (1 unanswered)"));
    assert_eq!(d.selected, Some(0));
    assert_eq!(d.esc, EscMeaning::AbortTurn);
    assert!(d.answerable());
    // Two questions: one form, answered together (tests/ask_forms.rs).
    let two = fixture("codex", "question").replace("Question 1/1 (1 unanswered)", "Question 1/2 (2 unanswered)");
    let d2 = dialog(codex::read(&Screen::from_text(&two)));
    let f2 = d2.form.as_ref().expect("a form");
    assert_eq!((d2.answer_in_terminal, f2.count, f2.unanswered, f2.sends), (None, 2, Some(2), false));
    assert_ne!(d.fingerprint(), d2.fingerprint());
    // A request that resolves itself (Codex 0.172, non-blocking) counts down
    // on the progress row: the same request every second.
    let counting = fixture("codex", "question").replace("Question 1/1 (1 unanswered)", "Question 1/1 (1 unanswered)          auto-resolves in 59s");
    let d3 = dialog(codex::read(&Screen::from_text(&counting)));
    assert_eq!(d3.progress.as_deref(), Some("Question 1/1 (1 unanswered)"));
    assert_eq!(d3.fingerprint(), d.fingerprint());
    assert!(d3.answerable());
}

/// Codex 0.170 in a narrow pane (62 and 47 columns): the
/// descriptions wrap under their option (the last one too) and the hint
/// row wraps, "esc to interrupt" alone on the last row. Before, both read
/// as `dialog_without_options` (no card at all).
#[test]
fn codex_question_in_a_narrow_pane() {
    for (name, s) in [("62", text("codex", "question-62")), ("47", ansi("codex", "question-47"))] {
        let d = dialog(codex::read(&s));
        assert_eq!(d.kind, DialogKind::Question, "{name}");
        assert_eq!(d.question.as_deref(), Some("Which fruit should go into notes.txt?"), "{name}");
        assert_eq!(labels(&d), ["Apple", "Banana", "Cherry", "None of the above"], "{name}");
        assert_eq!(d.options[0].description.as_deref(), Some("A crisp, mildly sweet fruit that works well fresh or baked."), "{name}");
        // A word broken at its hyphen is joined back.
        assert_eq!(d.options[2].description.as_deref(), Some("A small, juicy fruit with a sweet-tart flavor."), "{name}");
        assert_eq!(d.esc, EscMeaning::AbortTurn, "{name}");
        assert_eq!(d.selected, Some(0), "{name}");
        assert!(d.answerable(), "{name}");
    }
    // The same dialog at both widths: the same request.
    assert_eq!(dialog(codex::read(&text("codex", "question-62"))).fingerprint(), dialog(codex::read(&ansi("codex", "question-47"))).fingerprint());
}

/// Codex 0.172's asynchronous question, collapsed in the queue panel above
/// the input box ("? 1 question", "⇧← to answer"; observed at
/// 124 and 47 columns): a question dialog without text that the key opens.
#[test]
fn codex_async_question_collapsed() {
    let d = dialog(codex::read(&ansi("codex", "async-queued")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!((d.question.as_deref(), d.options.len()), (None, 0));
    assert_eq!(d.progress.as_deref(), Some("1 question"));
    assert_eq!(d.opens_with, Some("shift+left"));
    assert_eq!(d.answer_in_terminal, None);
    // Not answerable until the source fills it from the record.
    assert!(!d.answerable());
    // A plain read (herdr-core's `terminal.read`) cannot tell a draft in
    // the box from the placeholder; Codex handles the key before the box
    // either way (`handle_question_key`, 0.172), so it is pressed. Before,
    // this was `input_unreadable`: every collapsed question in the app's own
    // terminals was answered in the terminal.
    let narrow = dialog(codex::read(&text("codex", "async-queued-47")));
    assert_eq!((narrow.progress.as_deref(), narrow.opens_with), (Some("1 question"), Some("shift+left")));
    assert_eq!(narrow.answer_in_terminal, None);
    assert_eq!(narrow.fingerprint(), d.fingerprint());
    // A draft in the box (styled read, not faint): the same.
    let raw = fixture_ansi("codex", "async-queued");
    let draft = dialog(codex::read(&Screen::from_ansi(&raw.replacen("\x1b[2mAsk Codex to do anything", "a draft of mine", 1))));
    assert_eq!((draft.opens_with, draft.answer_in_terminal), (Some("shift+left"), None));
    // A footer of four rows (a narrow pane, a long status line) does not
    // make the box unreadable for this.
    let tall = dialog(codex::read(&Screen::from_ansi(&raw.replacen("for shortcuts", "for shortcuts\n  one more footer row", 1))));
    assert_eq!(tall.answer_in_terminal, None);
    // The countdown of the last 20 s does not change the request.
    let counting = dialog(codex::read(&Screen::from_ansi(&raw.replacen("1 question", "1 question · 17s", 1))));
    assert_eq!(counting.fingerprint(), d.fingerprint());
    // A key Yahui does not know is not pressed.
    let other = dialog(codex::read(&Screen::from_ansi(&raw.replacen("⇧←", "⌃x", 1))));
    assert_eq!((other.opens_with, other.answer_in_terminal), (None, Some("open_key_unknown")));
    // The key as Codex labels it on other platforms (`key_hint.rs`), and
    // spelled out.
    for (shown, key) in [("shift+←", "shift+left"), ("^↑", "ctrl+up"), ("alt+→", "alt+right"), ("ctrl+←", "ctrl+left"), ("⌥↓", "alt+down"), ("Shift+Left", "shift+left"), ("S-Left", "shift+left")] {
        let k = dialog(codex::read(&Screen::from_ansi(&raw.replacen("⇧←", shown, 1))));
        assert_eq!((k.opens_with, k.answer_in_terminal), (Some(key), None), "{shown}");
    }
    for shown in ["shift+x", "⇧⇧←", "super+←", "ctrl+shift+←"] {
        let k = dialog(codex::read(&Screen::from_ansi(&raw.replacen("⇧←", shown, 1))));
        assert_eq!(k.answer_in_terminal, Some("open_key_unknown"), "{shown}");
    }
    // Without the panel's header it is not the queue.
    let s = Screen::from_ansi(&raw.replacen("Queued follow-up inputs", "Something else", 1));
    assert_eq!(codex::read(&s), ScreenState::Input { input: InputBox::Empty });
    // Two questions: answered from one card, one after the other (`codex::QueueWalk`).
    let two = dialog(codex::read(&ansi("codex", "async-two-queued")));
    assert_eq!((two.progress.as_deref(), two.answer_in_terminal), (Some("2 questions"), None));
    // Answered: the queue is gone, the box is back ("↪ Re: …" in the transcript).
    assert_eq!(codex::read(&ansi("codex", "async-answered")), ScreenState::Input { input: InputBox::Empty });
}

/// Codex 0.172 live (GPT-6-Luna low, a test CODEX_HOME; masked): the
/// asynchronous question at 119 columns with a status line of two rows (a
/// footer of three rows below the box), read styled (Herdr's `pane.read`
/// ansi) and as plain text (herdr-core's `terminal.read`). Every collapsed
/// panel is pressed: empty box, a draft, after a question was skipped with
/// ⌃]. Before, the plain reads were `input_unreadable` and the styled ones
/// answerable (the box reads `Empty` styled; see the last asserts).
#[test]
fn codex_async_question_live_172() {
    for read in [ansi as fn(&str, &str) -> Screen, text] {
        for name in ["live172-collapsed", "live172-collapsed-draft", "live172-collapsed-after-skip"] {
            let d = dialog(codex::read(&read("codex", name)));
            assert_eq!((d.kind, d.progress.as_deref(), d.opens_with), (DialogKind::Question, Some("1 question"), Some("shift+left")), "{name}");
            assert_eq!(d.answer_in_terminal, None, "{name}");
        }
        let two = dialog(codex::read(&read("codex", "live172-two-queued")));
        assert_eq!((two.progress.as_deref(), two.answer_in_terminal), (Some("2 questions"), None));
        // Opened with ⇧← (one of two, then the last): answerable as shown.
        let e = dialog(codex::read(&read("codex", "live172-editor-1of2")));
        assert_eq!((e.question.as_deref(), e.progress.as_deref()), (Some("Pick a colour"), Some("1 of 2")));
        assert_eq!(labels(&e), ["Red", "Blue", "Other"]);
        assert!(e.answerable() && e.options[2].takes_text);
        let e = dialog(codex::read(&read("codex", "live172-editor")));
        assert_eq!(e.question.as_deref(), Some("Pick a fruit"));
        assert_eq!(labels(&e), ["Apple", "Pear", "Other"]);
        assert!(e.answerable());
    }
    // What the box under the panel reads as (the earlier check):
    // styled, empty (then answerable) or a draft; plain text, unreadable.
    let boxed = |s: String| Screen::from_ansi(&s.replacen("Queued follow-up inputs", "Something else", 1));
    assert_eq!(codex::read(&boxed(fixture_ansi("codex", "live172-collapsed"))), ScreenState::Input { input: InputBox::Empty });
    assert_eq!(codex::read(&boxed(fixture_ansi("codex", "live172-collapsed-draft"))), ScreenState::Input { input: InputBox::Draft });
    let plain = Screen::from_text(&fixture("codex", "live172-collapsed").replacen("Queued follow-up inputs", "Something else", 1));
    assert_eq!(codex::read(&plain), ScreenState::Input { input: InputBox::Unreadable });
}

/// Codex 0.172's question editor, opened with the key: the question, the
/// model's options and "Other" (typed text), Enter submits, Esc collapses.
#[test]
fn codex_async_question_editor() {
    let d = dialog(codex::read(&ansi("codex", "async-open")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!(d.question.as_deref(), Some("Which color for the cover?"));
    assert_eq!(labels(&d), ["Red", "Green", "Blue", "Other"]);
    assert!(d.options[3].takes_text && !d.options[2].takes_text);
    assert_eq!((d.selected, d.esc, d.opens_with, d.progress.as_deref()), (Some(0), EscMeaning::Back, None, None));
    assert!(d.answerable());
    // One of two: the editor answers the one shown.
    let d = dialog(codex::read(&text("codex", "async-two-open")));
    assert_eq!(d.question.as_deref(), Some("Which size for the poster?"));
    assert_eq!(labels(&d), ["Small", "Large", "Other"]);
    assert_eq!(d.progress.as_deref(), Some("1 of 2"));
    assert!(d.answerable());
    // A question without options: typed only.
    let d = dialog(codex::read(&text("codex", "async-freeform")));
    assert_eq!(d.question.as_deref(), Some("What title should the poster have?"));
    assert_eq!((labels(&d), d.options[0].takes_text, d.options[0].description.as_deref()), (vec!["Type your answer"], true, None));
    assert_eq!((d.progress.as_deref(), d.answer_in_terminal), (Some("2 of 2"), Some("no_options")));
}

/// Codex 0.177.3, four async questions queued at once (a Plan-mode test
/// session with invented questions, 120 columns; the model's titles carry
/// "Header — question"; the third has no options). Observed: the panel
/// counts them with a running timer ("? 4 questions · 7s"); ⇧← opens the
/// editor at "1 of 4", ⇧← shows the next one and ⇧→ the one before (on the
/// first: the main prompt); the last has no next key and ⇧← there changes
/// nothing (no wrap); the question without options shows a text field,
/// "Type your answer" faint until text is pasted into it. Enter answers the
/// question shown alone and sends it at once ("↪ Re: <question>" in the
/// transcript); the editor stays open on the question that took its place
/// ("1 of 3" after the first, the last remaining without "k of N"), and
/// closes after the last. The pages are read as one question each; the
/// panel of several stays answered in the terminal.
#[test]
fn codex_v177_four_async_questions() {
    let d = dialog(codex::read(&text("codex", "v177-async4-queued")));
    assert_eq!((d.kind, d.progress.as_deref(), d.opens_with), (DialogKind::Question, Some("4 questions"), Some("shift+left")));
    // Answered from one card (`codex::QueueWalk`): no reason of its own.
    assert_eq!(d.answer_in_terminal, None);
    for (name, progress, question, options) in [
        ("v177-async4-1of4", Some("1 of 4"), "Colour — Which colour should the test card use?", &["Red", "Blue", "Other"][..]),
        ("v177-async4-4of4", Some("4 of 4"), "Size — Which size should it be?", &["Small", "Large", "Other"][..]),
        ("v177-async4-after-first", Some("1 of 3"), "Shape — Which shape should it have?", &["Circle", "Square", "Other"][..]),
        // After the text answer to "2 of 3": the last question in its place.
        ("v177-async4-after-text", Some("2 of 2"), "Size — Which size should it be?", &["Small", "Large", "Other"][..]),
        ("v177-async4-last-left", None, "Shape — Which shape should it have?", &["Circle", "Square", "Other"][..]),
    ] {
        let d = dialog(codex::read(&text("codex", name)));
        assert_eq!((d.progress.as_deref(), d.question.as_deref(), labels(&d)), (progress, Some(question), options.to_vec()), "{name}");
        assert!(d.answerable() && d.selected == Some(0) && d.options[options.len() - 1].takes_text, "{name}");
    }
    // The text field, empty (faint placeholder) and holding pasted text:
    // one row that takes text, the text as its description.
    for (s, progress, held) in [
        (text("codex", "v177-async4-3of4-text"), "3 of 4", None),
        (ansi("codex", "v177-async4-3of4-text"), "3 of 4", None),
        (text("codex", "v177-async4-text-typed"), "2 of 3", Some("violet test")),
    ] {
        let d = dialog(codex::read(&s));
        assert_eq!(d.question.as_deref(), Some("Name — What short name should the test card have?"));
        assert_eq!((labels(&d), d.options[0].takes_text, d.options[0].description.as_deref(), d.selected), (vec!["Type your answer"], true, held, Some(0)));
        assert_eq!((d.progress.as_deref(), d.answer_in_terminal), (Some(progress), Some("no_options")));
    }
    // Every question answered: the editor is gone, the turn still runs.
    assert!(!matches!(codex::read(&text("codex", "v177-async4-done")), ScreenState::Dialog { .. }));
}

#[test]
fn codex_plan_approval() {
    let d = dialog(codex::read(&text("codex", "plan-approval")));
    assert_eq!(d.kind, DialogKind::PlanApproval);
    assert_eq!(d.title, "Implement this plan?");
    assert_eq!(labels(&d), ["Yes, implement this plan", "Yes, clear context and implement", "No, stay in Plan mode"]);
    assert_eq!(d.options[2].description.as_deref(), Some("Continue planning with the model"));
    assert_eq!(d.esc, EscMeaning::Back);
    assert!(d.answerable());
}

#[test]
fn codex_menus_and_input() {
    for name in ["model-picker", "effort-picker"] {
        assert_eq!(codex::read(&text("codex", name)), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None }, "{name}");
    }
    assert_eq!(codex::read(&text("codex", "slash-menu")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    // Text only: a draft cannot be told from Codex's faint placeholder.
    assert_eq!(codex::read(&text("codex", "draft")), ScreenState::Input { input: InputBox::Unreadable });
    let raw = fixture("codex", "draft");
    let row = raw.split('\n').position(|l| l.starts_with("› my unsent draft")).unwrap();
    assert_eq!(codex::read(&styled(&raw, &[])), ScreenState::Input { input: InputBox::Draft });
    // The same row drawn faint is the placeholder: empty.
    assert_eq!(codex::read(&styled(&raw, &[(row, 2)])), ScreenState::Input { input: InputBox::Empty });
    // A bare prompt mark: a text read cannot tell whether a draft goes on further down.
    let empty = raw.replace("› my unsent draft", "›");
    assert_eq!(codex::read(&Screen::from_text(&empty)), ScreenState::Input { input: InputBox::Unreadable });
}

#[test]
fn codex_dialog_text_in_the_transcript_is_not_a_dialog() {
    // The approval's rows scrolled into the transcript, with the input box
    // and footer below: an input screen.
    let raw = fixture("codex", "permission-shell");
    let rows: Vec<&str> = raw.split('\n').collect();
    let mut v: Vec<String> = rows[4..39].iter().map(|s| s.to_string()).collect();
    v.extend(["".into(), "› ".into(), "".into(), "  GPT-6-Luna low · Context 90% left · proj · main".into()]);
    let s = Screen::from_text(&v.join("\n"));
    // (A bare mark in a text read: unreadable, see `codex_bare_box_is_never_read_as_empty`.)
    assert_eq!(codex::read(&s), ScreenState::Input { input: InputBox::Unreadable });
    // The hint row without options above it: never a dialog.
    let s = Screen::from_text("• Ran x\n\n  Press enter to confirm or esc to cancel\n");
    assert!(matches!(codex::read(&s), ScreenState::Unknown { .. }));
    // A user message echoed as `› …` with transcript below it: not the box.
    let s = Screen::from_text("› hello there\n\n• Working on it\n  line\n  line\n  line\n  line\n");
    assert!(matches!(codex::read(&s), ScreenState::Unknown { .. }));
}

/// Codex's folder trust prompt at its first start in a folder, as Codex
/// 0.170 drew it (`folder-trust` at 120 columns, `folder-trust-80` at 80,
/// the folder wrapped after a hyphen).
/// Invented folder; Codex's own words as shown.
#[test]
fn codex_folder_trust_is_answerable_and_never_offers_leaving() {
    let folder = "Folder: /Users/example/Projects/clients/northwind/quarterly-reports/summary-builder/untrusted";
    let question = "Trust this folder? Codex can read, edit, and run files here, subject to your permission settings. Folder settings can run code automatically, even without a model request. Continue only if you trust these files. Your trust decision will be saved.";
    let wide = dialog(codex::read(&text("codex", "folder-trust")));
    let narrow = dialog(codex::read(&text("codex", "folder-trust-80")));
    for d in [&wide, &narrow] {
        assert_eq!(d.kind, DialogKind::Trust);
        assert_eq!(d.title, "Folder access");
        assert_eq!(d.subject, [folder]);
        assert_eq!(d.question.as_deref(), Some(question));
        // 0.170's hint offers no quit key: no option of its own.
        assert_eq!(labels(d), ["Trust and continue", "Back to Agent Command Center"]);
        assert_eq!(d.options.iter().map(|o| o.digit).collect::<Vec<_>>(), [Some(1), Some(2)]);
        assert!(!d.options[0].ends_agent && d.options[1].ends_agent, "going back leaves the session");
        assert_eq!((d.options[0].kind.clone(), d.options[1].kind.clone()), (Some(OptionKind::AllowAlways), None));
        assert_eq!((d.selected, d.answer_in_terminal, d.esc.clone()), (Some(0), None, EscMeaning::Unknown));
    }
    assert_eq!(wide.fingerprint(), narrow.fingerprint());
    let raw = fixture("codex", "folder-trust");
    let moved = dialog(codex::read(&Screen::from_text(&raw.replace("› 1. Trust", "  1. Trust").replace("  2. Back", "› 2. Back"))));
    assert_eq!((moved.selected, moved.fingerprint() == wide.fingerprint()), (Some(1), true));
}

#[test]
fn codex_numbered_rows_without_trust_are_no_trust_prompt() {
    // The same rows without the trust question are not this prompt (a
    // generic dialog at most, with no folder read out of it).
    let raw = fixture("codex", "folder-trust");
    let other = raw.replace("Trust this folder?", "Keep this folder?");
    if let ScreenState::Dialog { dialog } = codex::read(&Screen::from_text(&other)) {
        assert!(dialog.subject.iter().all(|s| !s.starts_with("Folder: ")), "{dialog:?}");
    }
    // The prompt's words in the transcript, the input box below: input.
    let raw = raw.trim_end().to_owned() + "\n\n• Ran ls\n\n› \n\n  model-x low · Context 90% left · demo · main\n";
    assert_eq!(codex::read(&Screen::from_text(&raw)), ScreenState::Input { input: InputBox::Unreadable });
}

// ---------------------------------------------------------------------------
// Codex 0.177: the trust prompts and the hooks views. The `v177-*` screens
// are written by hand in the shapes Codex 0.177.4 showed through Herdr's
// pane read in test sessions (titles, labels, legends, columns, marks,
// styles and wrapping as seen; paths, hook names and commands are ours).

/// The options a request offers, as `(id, label, kind, act)`: not leaving
/// the session.
fn offered(d: &Dialog) -> Vec<(String, &str, Option<OptionKind>, OptionAct)> {
    d.options.iter().enumerate().filter(|(_, o)| !o.ends_agent).map(|(i, o)| (o.id(i), o.label.as_str(), o.kind.clone(), o.act)).collect()
}

fn opt(id: &str, label: &'static str, kind: OptionKind, act: OptionAct) -> (String, &'static str, Option<OptionKind>, OptionAct) {
    (id.to_owned(), label, Some(kind), act)
}

/// Codex 0.177.4's hook prompt (its legend "enter confirm · esc skip"),
/// read through Herdr. Before: `draft` (the selected option's `›` row at
/// column 0 was taken for the input box holding text).
#[test]
fn codex_hooks_prompt_is_never_a_draft() {
    let wide = ansi("codex", "v177-hooks-prompt");
    for s in [wide.clone(), Screen::from_text(&wide.plain()), text("codex", "v177-hooks-prompt-2-selected"), text("codex", "v177-hooks-prompt-w40"), text("codex", "v177-hooks-prompt-w28")] {
        assert_eq!(codex::read(&s).word(), "dialog", "{}", s.plain());
    }
}

#[test]
fn codex_hooks_prompt_is_a_trust_dialog_with_its_kinds() {
    let labels3 = ["Review hooks", "Trust all and continue", "Continue without trusting (hooks won't run)"];
    let note = "Hooks can run outside the sandbox after you trust them.";
    let d = dialog(codex::read(&ansi("codex", "v177-hooks-prompt")));
    assert_eq!((d.kind, d.title.as_str()), (DialogKind::Trust, "Hooks need review"));
    assert_eq!(d.question.as_deref(), Some(format!("3 hooks are new or changed.\n{note}").as_str()));
    assert_eq!(labels(&d), labels3);
    assert_eq!(
        offered(&d),
        [opt("o1", labels3[0], OptionKind::Other, OptionAct::Row), opt("o2", labels3[1], OptionKind::AllowAlways, OptionAct::Row), opt("o3", labels3[2], OptionKind::Skip, OptionAct::Row)]
    );
    // "Review hooks" opens the hooks list: chosen in the terminal.
    assert_eq!(d.options.iter().map(|o| o.in_terminal).collect::<Vec<_>>(), [true, false, false]);
    // Esc is the third option: not offered twice.
    assert_eq!((d.selected, d.esc, d.answerable()), (Some(0), EscMeaning::Unknown, true));
    // The cursor on "Trust all and continue": the same request.
    let moved = dialog(codex::read(&text("codex", "v177-hooks-prompt-2-selected")));
    assert_eq!((moved.selected, moved.fingerprint()), (Some(1), d.fingerprint()));
    // Narrow panes wrap the lines and the third label.
    for (name, count) in [("v177-hooks-prompt-w40", "1 hook is new or changed."), ("v177-hooks-prompt-w28", "2 hooks are new or changed.")] {
        let n = dialog(codex::read(&text("codex", name)));
        assert_eq!(n.question.as_deref(), Some(format!("{count}\n{note}").as_str()), "{name}");
        assert_eq!(offered(&n), offered(&d), "{name}");
        assert_eq!(n.selected, Some(0), "{name}");
    }
}

/// A dialog Codex 0.177 draws with its key legend that no reader knows
/// (made up: a title, numbered options, "enter confirm · esc skip").
/// Before: `draft`, and at launch `ready` with a draft.
#[test]
fn codex_an_unknown_dialog_with_a_key_legend_is_no_draft() {
    let s = ansi("codex", "v177-made-up-dialog");
    for s in [s.clone(), Screen::from_text(&s.plain())] {
        let d = dialog(codex::read(&s));
        assert_eq!((d.kind, d.title.as_str(), d.answer_in_terminal), (DialogKind::Other, "Import settings from another tool?", Some("unknown_dialog")));
        assert_eq!((labels(&d), d.selected), (vec!["Import settings", "Not now"], Some(0)));
        assert!(!d.answerable());
        assert_eq!(
            codex::launch(&s),
            yahui_agents::launch::LaunchScreen::Unknown { why: "unknown_dialog", detail: Some("Import settings from another tool?".into()) }
        );
    }
    // Without numbered options: a view not known.
    let view = Screen::from_text("\n  Plugins\n\n› Notes helper      on\n  Shell guard       off\n\n  enter open · esc close\n");
    assert_eq!(codex::read(&view), ScreenState::Unknown { why: "unknown_view" });
}

/// Codex's hooks list (`/hooks`, or "Review hooks" chosen in the
/// terminal) and one event's hooks (0.177.4, wide and narrow, styled and
/// as text): views in the terminal by their key legend (`unknown_view`),
/// never the input box or a draft (the `›` of the row under the cursor).
/// Before: trust dialogs Yahui answered by keys.
#[test]
fn codex_hooks_views_are_views_in_the_terminal() {
    let list = ansi("codex", "v177-hooks-list");
    let view = ansi("codex", "v177-hook-view");
    for s in [list.clone(), Screen::from_text(&list.plain()), text("codex", "v177-hooks-list-w40"), view.clone(), Screen::from_text(&view.plain()), text("codex", "v177-hook-view-user")] {
        assert_eq!(codex::read(&s), ScreenState::Unknown { why: "unknown_view" }, "{}", s.plain());
    }
}

// Only one dialog is live on Codex's screen, and it is the lowest thing
// drawn. Rows of the transcript that reproduce a dialog (an agent quoting a
// file, a tool's output) are not it: written by hand below, indented under
// the reply that prints them.

/// Codex's hook review prompt as transcript rows.
fn hooks_copy() -> Vec<&'static str> {
    vec![
        "    Hooks need review",
        "    1 hook is new or changed.",
        "    Hooks can run outside the sandbox after you trust them.",
        "",
        "    › 1. Review hooks",
        "      2. Trust all and continue",
        "      3. Continue without trusting (hooks won't run)",
        "",
        "    enter confirm · esc skip",
    ]
}

/// Codex's folder trust prompt as transcript rows.
fn trust_copy() -> Vec<&'static str> {
    vec![
        "    Folder access",
        "    /Users/example/work/app",
        "",
        "    Trust this folder? Codex can read, edit, and run files here.",
        "",
        "    › 1. Trust and continue",
        "      2. Back to Agent Command Center",
        "",
        "    enter continue · esc back · ⌃c quit",
    ]
}

/// The key rows of Codex's `/resume` session picker as transcript rows.
fn resume_copy() -> Vec<&'static str> {
    vec![" enter resume   ⌃a archive   esc exit   ⌃c exit   tab focus   ←/→ option", " ⌃o comfy   ⌃t preview   ⌃e exp   ↑/↓ browse"]
}

/// A user message, the agent's reply quoting `copy`, then `below`.
fn under_a_copy(copy: &[&str], below: &[&str]) -> Screen {
    let mut rows = vec!["› Show me the notice in notes.txt.", "", "• notes.txt says:", ""];
    rows.extend_from_slice(copy);
    rows.extend(["", ""]);
    rows.extend_from_slice(below);
    Screen::from_text(&rows.join("\n"))
}

/// Codex 0.170's question dialog (the shape of `question`; made up).
const QUESTION: [&str; 8] = [
    "  Question 1/1 (1 unanswered)",
    "  Which colour should the notes use?",
    "",
    "  › 1. Red               Use red for the notes.",
    "    2. Green             Use green for the notes.",
    "    3. None of the above  Optionally, add details in notes (tab)",
    "",
    "  tab to add notes | enter to submit answer | esc to interrupt",
];

/// A question's options are indented, so the input box finder takes none
/// of its rows and the live screen reaches into the transcript. A hook
/// review, a folder trust or the session picker's keys copied there are
/// not read: the question is. Before: the hook review and the folder trust
/// with their kinds (Enter then confirmed the question's selected option),
/// the picker.
#[test]
fn codex_a_dialog_copied_above_a_question_is_transcript() {
    let question = dialog(codex::read(&Screen::from_text(&QUESTION.join("\n"))));
    assert_eq!((question.kind, question.question.as_deref()), (DialogKind::Question, Some("Which colour should the notes use?")));
    let mut wrong = Vec::new();
    for (name, copy) in [("hooks", hooks_copy()), ("trust", trust_copy()), ("resume", resume_copy())] {
        match codex::read(&under_a_copy(&copy, &QUESTION)) {
            ScreenState::Dialog { dialog: d } if d.fingerprint() == question.fingerprint() => {
                assert_eq!((labels(&d), d.selected, d.answerable()), (vec!["Red", "Green", "None of the above"], Some(0), true), "{name}");
            }
            ScreenState::Dialog { dialog: d } => wrong.push(format!("{name}: {:?} {:?}", d.kind, d.title)),
            other => wrong.push(format!("{name}: {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same copies above the input box: the input box.
#[test]
fn codex_a_dialog_copied_above_the_input_box_is_transcript() {
    let input = ["› Ask Codex to do anything", "", "  GPT-6-Luna low · ~/work/app"];
    for (name, copy) in [("hooks", hooks_copy()), ("trust", trust_copy()), ("resume", resume_copy())] {
        assert_eq!(codex::read(&under_a_copy(&copy, &input)), ScreenState::Input { input: InputBox::Unreadable }, "{name}");
    }
}

/// The hooks list's `↓` row keeps the input box finder from taking its
/// cursor row: the live screen starts at the top. A folder trust copied
/// into the transcript above the list is not read: the list is, a view in
/// the terminal. Before: the folder trust.
#[test]
fn codex_a_folder_trust_copied_above_the_hooks_list_is_transcript() {
    let raw = fixture("codex", "v177-hooks-list-w40");
    let mut rows: Vec<&str> = raw.split('\n').collect();
    let copy: Vec<&str> = ["• notes.txt says:", ""].into_iter().chain(trust_copy()).collect();
    assert!(rows[4..4 + copy.len()].iter().all(|r| r.is_empty()));
    rows.splice(4..4 + copy.len(), copy);
    assert_eq!(codex::read(&Screen::from_text(&rows.join("\n"))), ScreenState::Unknown { why: "unknown_view" });
}

/// An approval's rows left in the transcript (its selected option at
/// column 0: the input box finder takes it, the live screen starts under
/// it) above a dialog no reader knows whose options are indented: that
/// dialog, answered in the terminal. Before: the approval, answerable
/// (Enter then confirmed the other dialog's selected option).
#[test]
fn codex_an_approval_copied_above_an_unknown_dialog_is_transcript() {
    let rows = [
        "• Ran cat notes.txt",
        "",
        "  Would you like to run the following command?",
        "",
        "  $ rm -rf build",
        "",
        "› 1. Yes, proceed (y)",
        "  2. No, and tell Codex what to do differently (esc)",
        "",
        "  Press enter to confirm or esc to cancel",
        "",
        "",
        "  Import settings from another tool?",
        "",
        "  › 1. Import settings",
        "    2. Not now",
        "",
        "  enter confirm · esc skip",
    ];
    let d = dialog(codex::read(&Screen::from_text(&rows.join("\n"))));
    assert_eq!((d.kind, d.title.as_str(), d.answer_in_terminal), (DialogKind::Other, "Import settings from another tool?", Some("unknown_dialog")));
    assert!(!d.answerable());
}

/// Every agent's folder trust is a trust dialog whose reader gives each
/// option its kind: the trust kept for later launches, the agent's own way
/// out the decline (never offered in a session), Codex's "Back" leaving
/// for its session list with no kind (never offered).
#[test]
fn folder_trust_dialogs_are_trust_with_kinds() {
    let shown = |d: &Dialog| d.options.iter().map(|o| (o.label.clone(), o.kind.clone(), o.ends_agent, o.act)).collect::<Vec<_>>();
    let row = |l: &str, k: Option<OptionKind>, ends: bool| (l.to_owned(), k, ends, OptionAct::Row);
    let claude = dialog(claude::read(&text("claude", "folder-trust")));
    assert_eq!(claude.kind, DialogKind::Trust);
    assert_eq!(shown(&claude), [row("No, exit", Some(OptionKind::Decline), true), row("Yes, I trust this folder", Some(OptionKind::AllowAlways), false)]);
    let agy = dialog(agy::read(&ansi("agy", "folder-trust")));
    assert_eq!(agy.kind, DialogKind::Trust);
    assert_eq!(shown(&agy), [row("Yes, I trust this folder", Some(OptionKind::AllowAlways), false), row("No, exit", Some(OptionKind::Decline), true)]);
    let codex = dialog(codex::read(&ansi("codex", "v177-folder-trust")));
    assert_eq!((codex.kind, codex.title.as_str()), (DialogKind::Trust, "Folder access"));
    assert_eq!(
        shown(&codex),
        [
            row("Trust and continue", Some(OptionKind::AllowAlways), false),
            row("Back to Agent Command Center", None, true),
            ("Quit".to_owned(), Some(OptionKind::Decline), true, OptionAct::Key("ctrl+c")),
        ]
    );
    assert_eq!((codex.selected, codex.answerable()), (Some(0), true));
    assert_eq!(offered(&codex), [opt("o1", "Trust and continue", OptionKind::AllowAlways, OptionAct::Row)]);
}

/// What a request read from a dialog says it is about: a folder trust's
/// folder (a session's request had none), and for a trust dialog the other
/// lines it shows after its question.
#[test]
fn trust_parts_carry_the_folder() {
    let folder = |p: &str| RequestSubject { paths: vec![p.to_owned()], ..Default::default() };
    let (subject, message) = dialog(codex::read(&ansi("codex", "v177-folder-trust"))).request_parts();
    assert_eq!(subject, folder("/Users/example/src/app"));
    assert_eq!(message.len(), 1);
    assert!(message[0].starts_with("Trust this folder? Codex can read, edit, and run files here") && message[0].ends_with("Your trust decision will be saved."), "{message:?}");
    let (subject, _) = dialog(claude::read(&text("claude", "folder-trust"))).request_parts();
    assert_eq!(subject, folder("/Users/user/work/demo"));
    let (subject, _) = dialog(agy::read(&ansi("agy", "folder-trust"))).request_parts();
    assert_eq!(subject, folder("/Users/me/work/agy"));

    // Not a trust dialog: the command and the reason, nothing else.
    let (subject, message) = dialog(codex::read(&text("codex", "permission-shell"))).request_parts();
    assert_eq!(subject.command.as_deref(), Some("ls -la"));
    assert!(subject.paths.is_empty());
    assert_eq!(message.len(), 1);
    assert!(message[0].starts_with("May I run ls -la"), "{message:?}");
}

#[test]
fn codex_selection_moves_and_fingerprint_stays() {
    let raw = fixture("codex", "permission-shell");
    let moved = raw.replace("› 1. Yes, proceed (y)", "  1. Yes, proceed (y)").replace(
        "  3. No, and tell Codex what to do differently (esc)",
        "› 3. No, and tell Codex what to do differently (esc)",
    );
    let a = dialog(codex::read(&Screen::from_text(&raw)));
    let b = dialog(codex::read(&Screen::from_text(&moved)));
    assert_eq!(b.selected, Some(2));
    assert_eq!(a.fingerprint(), b.fingerprint());
    // A different command is a different dialog.
    let other = dialog(codex::read(&Screen::from_text(&raw.replace("$ ls -la", "$ ls -lah"))));
    assert_ne!(a.fingerprint(), other.fingerprint());
}

// ---------------------------------------------------------------------------
// pi 1.6.1

#[test]
fn pi_screens() {
    assert_eq!(pi::read_pi(&text("pi", "draft")), ScreenState::Input { input: InputBox::Draft });
    assert_eq!(pi::read_pi(&text("pi", "slash-menu")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    assert_eq!(pi::read_pi(&text("pi", "effort-picker")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
    assert_eq!(pi::read_pi(&text("pi", "model-picker")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
    // Working, with a steering message queued above the box: empty box.
    assert_eq!(pi::read_pi(&text("pi", "queued-steering")), ScreenState::Input { input: InputBox::Empty });
    // The draft emptied.
    let raw = fixture("pi", "draft").replace("my unsent draft", "");
    assert_eq!(pi::read_pi(&Screen::from_text(&raw)), ScreenState::Input { input: InputBox::Empty });
    // No rules: not pi's input screen.
    assert!(matches!(pi::read_pi(&Screen::from_text("hello\nworld\n")), ScreenState::Unknown { .. }));
}

// ---------------------------------------------------------------------------
// omp 18.22.2

#[test]
fn omp_ask() {
    let d = dialog(pi::read_omp(&text("omp", "question")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!(d.title, "Ask");
    assert_eq!(d.question.as_deref(), Some("Which color?"));
    assert_eq!(labels(&d), ["Red", "Green", "Blue", "Other: type your own"]);
    assert!(d.options[3].takes_text);
    assert_eq!((d.selected, d.chosen, d.on_submit), (Some(0), Some(0), false));
    assert_eq!(d.confirm, Confirm::ChooseThenSubmit);
    assert_eq!(d.esc, EscMeaning::Cancel);
    assert!(d.answerable());
    assert_eq!(answer_steps(&d, 1), vec![AnswerStep::MoveTo(1), AnswerStep::Choose, AnswerStep::MoveToSubmit, AnswerStep::Submit]);
    // The cursor on Submit.
    let raw = fixture("omp", "question").replace("│ ❯ ◉ Red ", "│   ◉ Red ").replace("│   Submit  ", "│ ❯ Submit  ");
    let d2 = dialog(pi::read_omp(&Screen::from_text(&raw)));
    assert!(d2.on_submit && d2.selected.is_none());
    assert_eq!(d.fingerprint(), d2.fingerprint());
}

#[test]
fn omp_plan_review() {
    let d = dialog(pi::read_omp(&text("omp", "plan-approval")));
    assert_eq!(d.kind, DialogKind::PlanApproval);
    assert_eq!(d.title, "Plan Review");
    assert_eq!(d.question.as_deref(), Some("Plan mode - next step"));
    assert_eq!(labels(&d), ["Approve and execute", "Approve and compact context", "Approve and keep context (~16k / 272k)", "Save"]);
    assert_eq!(d.selected, Some(0));
    assert_eq!(d.esc, EscMeaning::Cancel);
    assert_eq!(d.confirm, Confirm::Enter);
}

#[test]
fn omp_input_and_menus() {
    assert_eq!(pi::read_omp(&text("omp", "draft")), ScreenState::Input { input: InputBox::Draft });
    assert_eq!(pi::read_omp(&text("omp", "queued")), ScreenState::Input { input: InputBox::Empty });
    assert_eq!(pi::read_omp(&text("omp", "slash-menu")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    assert_eq!(pi::read_omp(&text("omp", "double-esc-rewind")), ScreenState::Menu { menu: MenuKind::History, dismiss: None });
}

/// The omp capture `idle-empty` (theme as captured: the idle brand `π`
/// and omp's "dim" are 107;114;128, typed text 229;229;231) with `content`
/// drawn after the box's `╰─ `, and the status row's brand replaced by
/// `brand` when given. Texts are made up.
fn omp_box(content: &str, brand: Option<&str>) -> Screen {
    let raw = fixture_ansi("omp", "idle-empty");
    let (head, tail) = raw.rsplit_once("╰─ \x1b[0m").unwrap();
    let mut s = format!("{head}╰─ \x1b[0m{content}{tail}");
    if let Some(b) = brand {
        s = s.replacen("\x1b[38;2;107;114;128m\x1b[48;2;15;18;22mπ", b, 1);
    }
    Screen::from_ansi(&s)
}

const OMP_DIM: &str = "\x1b[38;2;107;114;128m";
const OMP_TEXT: &str = "\x1b[38;2;229;229;231m";

/// omp's prompt suggestion (pi-tui `Editor.predictions`, 18.22.2): a
/// predicted next prompt painted after the cursor in the theme's "dim"
/// colour (24-bit, not SGR 2), the colour the status line's idle brand is
/// drawn in. It is not the user's text: the box is empty (a reported
/// case: sending was refused as "text you haven't sent").
#[test]
fn omp_prompt_suggestion_is_not_a_draft() {
    let word = |content: &str| pi::read_omp(&omp_box(content, None)).word();
    // The suggestion alone, with the hardware cursor (as captured) or the
    // software cursor bar in front of it.
    assert_eq!(word(&format!("{OMP_DIM}run the tests once more\x1b[39m")), "input_empty");
    assert_eq!(word(&format!("{OMP_TEXT}▏{OMP_DIM}run the tests once more\x1b[39m")), "input_empty");
    // Text the user typed: refused as today.
    assert_eq!(word(&format!("{OMP_TEXT}run the tests once more\x1b[39m")), "draft");
    // Typed text with the rest of a suggestion after it.
    assert_eq!(word(&format!("{OMP_TEXT}run the\x1b[39m{OMP_DIM} tests once more\x1b[39m")), "draft");
    assert_eq!(word(&format!("{OMP_TEXT}run the▏{OMP_DIM} tests once more\x1b[39m")), "draft");
    // A cursor bar alone is the empty box; a typed bar is not a cursor.
    assert_eq!(word(&format!("{OMP_TEXT}▏\x1b[39m")), "input_empty");
    assert_eq!(word(&format!("{OMP_TEXT}a▏\x1b[39m")), "draft");
    // Without the idle brand to compare with (a turn runs: the brand is a
    // spinner in the accent colour), no colour counts as a suggestion.
    let working = Some("\x1b[38;2;0;180;255m\x1b[48;2;15;18;22m⠹ 3s");
    assert_eq!(pi::read_omp(&omp_box(&format!("{OMP_DIM}run the tests\x1b[39m"), working)).word(), "draft");
    // A text-only read cannot tell them apart: a draft.
    assert_eq!(pi::read_omp(&Screen::from_text(&omp_box(&format!("{OMP_DIM}run the tests\x1b[39m"), None).plain())).word(), "draft");
}

/// omp's key hint at the input box's right edge ("⇧⇥ to change thinking
/// effort", 18.22.2, seen on every launch with a reasoning model): the keys
/// in the accent colour, the words in "dim", after a run of spaces. Not the
/// user's text.
#[test]
fn omp_key_hint_at_the_right_edge_is_not_a_draft() {
    const ACCENT: &str = "\x1b[38;2;0;180;255m";
    let hint = format!("{}{ACCENT}⇧⇥\x1b[39m{OMP_DIM} to change thinking effort\x1b[39m", " ".repeat(86));
    let word = |content: &str, brand: Option<&str>| pi::read_omp(&omp_box(content, brand)).word();
    assert_eq!(word(&hint, None), "input_empty");
    // With a suggestion, or with the cursor bar, in front of it.
    assert_eq!(word(&format!("{OMP_DIM}run the tests\x1b[39m{hint}"), None), "input_empty");
    assert_eq!(word(&format!("{OMP_TEXT}▏\x1b[39m{hint}"), None), "input_empty");
    // While a turn runs (no idle brand to read "dim" from): the keys and the
    // words still differ in colour.
    let working = Some("\x1b[38;2;0;180;255m\x1b[48;2;15;18;22m⠹ 3s");
    assert_eq!(word(&hint, working), "input_empty");
    // Typed text before it is a draft.
    assert_eq!(word(&format!("{OMP_TEXT}run the tests\x1b[39m{hint}"), None), "draft");
    // Text the user typed far to the right is one colour: a draft.
    assert_eq!(word(&format!("{}{OMP_TEXT}⇧⇥ to change thinking effort\x1b[39m", " ".repeat(86)), None), "draft");
    // Words in another colour without keys in front: a draft.
    assert_eq!(word(&format!("{}{OMP_DIM}to change{OMP_TEXT} thinking effort\x1b[39m", " ".repeat(86)), working), "draft");
    // A text-only read cannot tell: a draft.
    assert_eq!(pi::read_omp(&Screen::from_text(&omp_box(&hint, None).plain())).word(), "draft");
}

/// A pane scrolled back shows transcript without the input box: that view
/// is not the agent's screen (`unknown`), so the backend reads the live
/// screen instead (yahui-backend-herdr `terminal_screen`, Herdr `recent`
/// with the viewport's row count): the same rows, or with older rows on top
/// when the live screen ends in blank rows. Both read as the box.
#[test]
fn omp_scrolled_view_and_live_screen() {
    let raw = fixture_ansi("omp", "idle-empty");
    let rows: Vec<&str> = raw.split('\n').collect();
    let last = rows.iter().rposition(|r| r.contains("╰─ ")).unwrap();
    let viewport = rows[..last - 3].join("\n");
    assert_eq!(pi::read_omp(&Screen::from_ansi(&viewport)).word(), "unknown");
    let live = rows[..=last].join("\n");
    assert_eq!(pi::read_omp(&Screen::from_ansi(&live)).word(), "input_empty");
    let older_on_top = format!("an older answer\n\n{live}");
    assert_eq!(pi::read_omp(&Screen::from_ansi(&older_on_top)).word(), "input_empty");
}

#[test]
fn omp_transcript_box_is_not_a_dialog() {
    // The ask form's rows above (the tool row in the transcript, lines
    // 20–26 of the capture) with the input box below: an input screen.
    let raw = fixture("omp", "question");
    let rows: Vec<&str> = raw.split('\n').collect();
    let mut v: Vec<String> = rows[..27].iter().map(|s| s.to_string()).collect();
    v.extend([
        "".into(),
        " π > ◔ GPT-6-Luna · Codex > 📁 work/omp > ⑂ main > $0.00".into(),
        "╰─ ".into(),
    ]);
    assert_eq!(pi::read_omp(&Screen::from_text(&v.join("\n"))), ScreenState::Input { input: InputBox::Empty });
    // A box at the bottom without a key hint row is not read as a dialog.
    let s = Screen::from_text("╭─ Ask ─────╮\n│ Which?    │\n│ ❯ ◉ Red   │\n╰───────────╯");
    assert!(matches!(pi::read_omp(&s), ScreenState::Unknown { .. }));
    // omp's selector for `/effort` (observed on 18.22.2): a picker.
    let s = Screen::from_text("╭─ Thinking Level ──────────╮\n│   off      No reasoning   │\n│ ❯ low      Light          │\n│   medium   Moderate       │\n╰───────────────────────────╯");
    assert_eq!(pi::read_omp(&s), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
}

/// omp 19.4.9 draws its Ask form above the status line and the input box
/// (captured in a test session, masked): the box has no key hint row, omp's
/// working row `⎋ …` sits between it and the status line, and the input
/// box `╰─` stays drawn under them. Before, the input box was read
/// (`input_empty`) and a message would have gone into a screen that asks a
/// question. Now it is the question with its options; one radio question
/// with its cursor shown is answered from Yahui (Esc not offered: it only
/// takes the focus out of the form).
#[test]
fn omp_ask_above_the_input_box() {
    for (name, s) in [("ansi", ansi("omp", "ask-above-input")), ("text", text("omp", "ask-above-input"))] {
        let d = dialog(pi::read_omp(&s));
        assert_eq!((d.kind, d.title.as_str()), (DialogKind::Question, "Ask"), "{name}");
        assert_eq!(d.question.as_deref(), Some("Which color do you prefer?"), "{name}");
        assert_eq!(labels(&d), ["Red", "Green", "Blue", "Other: type your own"], "{name}");
        assert_eq!((d.selected, d.chosen, d.on_submit), (Some(0), Some(0), false), "{name}");
        assert_eq!(d.esc, EscMeaning::Unknown, "{name}");
        assert_eq!(d.answer_in_terminal, None, "{name}");
        assert!(d.answerable(), "{name}");
        let f = d.form.as_ref().unwrap();
        assert!(f.space_picks && !f.types_text, "{name}");
        assert!(!matches!(pi::launch_omp(&s), yahui_agents::launch::LaunchScreen::Ready { .. }), "{name}");
    }
    let raw = fixture("omp", "ask-above-input");
    // The status line and the input box are still read (the model row).
    assert_eq!(pi::status_line_omp(&text("omp", "ask-above-input"), &Known::default()).first().map(|(c, _)| c.clone()), Some(SettingCategory::Model));
    // Without the working row, a blank row between: still the form.
    let no_working = raw.replace("  ⎋ Asking color preference\n", "");
    assert_eq!(pi::read_omp(&Screen::from_text(&no_working)).word(), "dialog");
    // Without the cursor while the status line asks (`❓`): the form
    // without focus, still the dialog.
    let unfocused = raw.replace("│ ❯ ◉ Red ", "│   ◉ Red ");
    assert_eq!(pi::read_omp(&Screen::from_text(&unfocused)).word(), "dialog");
    // Without the cursor under an idle status line: not a dialog.
    let idle = unfocused.replace(" ❓ 4s > ", " π > ");
    assert_eq!(pi::read_omp(&Screen::from_text(&idle)).word(), "input_empty");
    // A box of another title with a cursor row is not a dialog either.
    let other = raw.replace("╭─ Ask ──", "╭─ Read ─");
    assert_eq!(pi::read_omp(&Screen::from_text(&other)).word(), "input_empty");
    // Transcript rows between the box and the status line: the box is the
    // transcript's.
    let below = raw.replace("  ⎋ Asking color preference\n", "  ⎋ Asking color preference\n\n Red.\n");
    assert_eq!(pi::read_omp(&Screen::from_text(&below)).word(), "input_empty");
}

/// omp 19.4.9's Ask form in the shapes it takes besides the focused one
/// question (captured in a test session, masked). After Esc the form stays
/// open without the cursor and the input box shows "↑ answer the
/// questions above, or type here to skip them" (read as a draft before);
/// a form of two fields is titled `Ask · 0 of 2 answered` (read as the
/// empty input box before), also with the cursor on Submit and the fields
/// drawn as summaries. All are the dialog, answered in the terminal. An
/// answered `? Ask` box in the transcript and the brief `⢿ Ask` box while
/// the tool starts are not dialogs.
#[test]
fn omp_194_ask_without_focus_or_with_a_count() {
    for (name, s) in [("ansi", ansi("omp", "ask-above-defocused")), ("text", text("omp", "ask-above-defocused"))] {
        let d = dialog(pi::read_omp(&s));
        assert_eq!((d.kind, d.question.as_deref()), (DialogKind::Question, Some("Which season?")), "{name}");
        assert_eq!(labels(&d), ["Spring", "Autumn", "Other: type your own"], "{name}");
        assert_eq!((d.selected, d.chosen, d.on_submit), (None, Some(0), false), "{name}");
        assert_eq!(d.answer_in_terminal, Some("selection_unreadable"), "{name}");
        assert!(!d.answerable(), "{name}");
        assert!(!matches!(pi::launch_omp(&s), yahui_agents::launch::LaunchScreen::Ready { .. }), "{name}");
    }
    for (file, progress) in [("ask-above-counted", "0 of 2 answered"), ("ask-above-counted-submit", "2 of 2 answered")] {
        for (name, s) in [("ansi", ansi("omp", file)), ("text", text("omp", file))] {
            let d = dialog(pi::read_omp(&s));
            assert_eq!((d.kind, d.progress.as_deref()), (DialogKind::Question, Some(progress)), "{file} {name}");
            assert_eq!(d.answer_in_terminal, Some("multiple_questions"), "{file} {name}");
            assert!(!d.answerable(), "{file} {name}");
        }
    }
    for file in ["ask-above-answered", "ask-above-progress"] {
        assert_eq!(pi::read_omp(&ansi("omp", file)), ScreenState::Input { input: InputBox::Empty }, "{file}");
        assert_eq!(pi::read_omp(&text("omp", file)), ScreenState::Input { input: InputBox::Empty }, "{file}");
    }
}

#[test]
fn readers_are_in_the_agent_table() {
    assert!(yahui_agents::agents::find("claude").unwrap().screen.is_some());
    let find = |k| yahui_agents::agents::find(k).unwrap().screen.is_some();
    assert!(find("codex") && find("pi") && find("omp"));
}

// ---------------------------------------------------------------------------
// Styled captures (what the source reads from Herdr)

#[test]
fn styled_inputs() {
    let empty = ScreenState::Input { input: InputBox::Empty };
    let draft = ScreenState::Input { input: InputBox::Draft };
    // Codex draws its placeholder faint: an empty box, also in Plan mode.
    assert_eq!(codex::read(&ansi("codex", "idle-empty")), empty);
    assert_eq!(codex::read(&ansi("codex", "plan-mode-idle")), empty);
    assert_eq!(codex::read(&ansi("codex", "draft")), draft);
    assert_eq!(pi::read_pi(&ansi("pi", "idle-empty")), empty);
    assert_eq!(pi::read_pi(&ansi("pi", "draft")), draft);
    // omp with its update banner above, and in plan mode.
    assert_eq!(pi::read_omp(&ansi("omp", "idle-empty")), empty);
    assert_eq!(pi::read_omp(&ansi("omp", "plan-mode-idle")), empty);
    assert_eq!(pi::read_omp(&ansi("omp", "draft")), draft);
    assert_eq!(codex::read(&ansi("codex", "model-picker")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
}

#[test]
fn styled_dialogs() {
    let d = dialog(codex::read(&ansi("codex", "permission-shell")));
    assert_eq!((d.kind, d.selected, d.options.len()), (DialogKind::Permission, Some(0), 3));
    assert!(d.subject.iter().any(|l| l == "$ ls -la"));
    let d = dialog(codex::read(&ansi("codex", "permission-edit")));
    assert_eq!(d.title, "Would you like to make the following edits?");
    assert_eq!(labels(&d)[1], "Yes, and don't ask again for these files");
    let d = dialog(codex::read(&ansi("codex", "question")));
    assert_eq!((d.kind, d.question.as_deref()), (DialogKind::Question, Some("Which color?")));
    assert_eq!(labels(&d), ["Red", "Green", "Blue", "None of the above"]);
    let d = dialog(codex::read(&ansi("codex", "plan-approval")));
    assert_eq!((d.kind, d.selected), (DialogKind::PlanApproval, Some(0)));
    let d = dialog(pi::read_omp(&ansi("omp", "ask")));
    assert_eq!((d.kind, d.question.as_deref()), (DialogKind::Question, Some("Which color do you prefer?")));
    assert_eq!(labels(&d), ["Red", "Green", "Blue", "Other: type your own"]);
    assert!(d.answerable());
    let d = dialog(pi::read_omp(&ansi("omp", "plan-review")));
    assert_eq!((d.kind, d.selected, d.options.len()), (DialogKind::PlanApproval, Some(0), 4));
}

#[test]
fn pi_and_omp_status_lines_show_model_and_effort() {
    let s = pi::status_line_pi(&ansi("pi", "idle-empty"), &Known::default());
    assert_eq!(s, vec![(SettingCategory::Model, "codex/gpt-6-luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);
    let s = pi::status_line_omp(&ansi("omp", "idle-empty"), &Known::default());
    assert_eq!(s, vec![(SettingCategory::Model, "GPT-6-Luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);
    assert_eq!(pi::status_line_omp(&ansi("omp", "plan-mode-idle"), &Known::default()).len(), 2);
    assert!(pi::status_line_pi(&Screen::from_text("hello\nworld"), &Known::default()).is_empty());
    assert!(pi::status_line_omp(&ansi("omp", "plan-review"), &Known::default()).is_empty());
}

#[test]
fn codex_new_conversation_dialog_is_answerable() {
    // Codex 0.170 `/new` as observed, the transcript above masked.
    let raw = [
        "• xxxxx xx xxxx",
        "",
        "",
        "  Where should the new conversation run?",
        "",
        "",
        "› 1. Use current Git worktree  Keep using the current working directory",
        "  2. Create new Git worktree   Create a separate checkout of this repository in another directory",
        "",
        "  enter select · esc back",
    ]
    .join("\n");
    let d = dialog(codex::read(&Screen::from_text(&raw)));
    assert_eq!((d.kind, d.title.as_str(), d.options.len(), d.selected), (DialogKind::Other, "Where should the new conversation run?", 2, Some(0)));
    assert_eq!(d.options[0].label, "Use current Git worktree");
    assert!(d.answerable(), "{d:?}");
    let d = dialog(codex::read(&Screen::from_text(&raw.replace("new conversation", "forked conversation"))));
    assert!(d.answerable() && d.title.contains("forked"));
    // `/resume`'s full-screen session picker: a picker, never typed into.
    let resume = [
        "  xxxxxxxx xxxx",
        "",
        "─────────────────────────────────────────── 1 / 12 · 100% ─",
        " enter resume   ⌃a archive   esc exit   ⌃c exit   tab focus   ←/→ option",
        " ⌃o comfy   ⌃t preview   ⌃e exp   ↑/↓ browse",
    ]
    .join("\n");
    assert_eq!(codex::read(&Screen::from_text(&resume)), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
}

/// What the source knows for Codex in these tests: the model cache's slug
/// and display name (made up).
fn codex_known() -> Known {
    Known { models: vec!["gpt-6-luna".into(), "GPT-6-Luna".into()], efforts: vec!["low".into(), "medium".into(), "high".into()] }
}

/// A made-up idle Codex screen: the input box, a blank row, then the given
/// footer rows.
fn codex_footer(rows: &[&str]) -> Screen {
    let mut s = vec!["› earlier prompt", "", "• An answer.", "", "› Ask Codex to do anything", ""];
    s.extend_from_slice(rows);
    Screen::from_text(&s.join("\n"))
}

#[test]
fn codex_status_line_shows_model_and_effort() {
    let s = codex::status_line(&ansi("codex", "idle-empty"), &codex_known());
    assert_eq!(s, vec![(SettingCategory::Model, "GPT-6-Luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);
    // Plan mode raised the effort: the line says so.
    let s = codex::status_line(&ansi("codex", "plan-mode-idle"), &codex_known());
    assert_eq!(s.get(1), Some(&(SettingCategory::Effort, "medium".to_owned())));
    // A draft keeps the line; a dialog or a picker has none.
    assert_eq!(codex::status_line(&ansi("codex", "draft"), &codex_known()).len(), 2);
    assert!(codex::status_line(&text("codex", "model-picker"), &codex_known()).is_empty());
    assert!(codex::status_line(&ansi("codex", "permission-shell"), &codex_known()).is_empty());
    // Without knowing the model names nothing is guessed.
    assert!(codex::status_line(&ansi("codex", "idle-empty"), &Known::default()).iter().all(|(c, _)| *c != SettingCategory::Model));
}

/// The status line's parts are the user's choice and order: the model is
/// found by its name wherever it stands, and a directory, a branch, a
/// project or a thread name is never taken for it (the v0.0.1 report).
#[test]
fn codex_status_line_is_read_by_meaning_not_position() {
    let k = codex_known();
    let model = |m: &str| (SettingCategory::Model, m.to_owned());
    let effort = |e: &str| (SettingCategory::Effort, e.to_owned());
    let read = |rows: &[&str]| codex::status_line(&codex_footer(rows), &k);
    // The default items: model-with-reasoning, current-dir, thread-name.
    assert_eq!(read(&["  GPT-6-Luna high · ~/work/proj · fix the parser"]), vec![model("GPT-6-Luna"), effort("high")]);
    // Directory and branch first, the model later.
    assert_eq!(read(&["  ~/work/proj · feature-x · GPT-6-Luna medium · Context 88% left"]), vec![model("GPT-6-Luna"), effort("medium")]);
    // A project name and a branch only: nothing (the record's values are shown).
    assert!(read(&["  proj · main · Context 100% left"]).is_empty());
    assert!(read(&["  proj · main"]).is_empty());
    // model-name and reasoning as separate parts, any order.
    assert_eq!(read(&["  main · low · gpt-6-luna"]), vec![model("gpt-6-luna"), effort("low")]);
    // A service tier after the effort (model-with-reasoning with fast mode).
    assert_eq!(read(&["  GPT-6-Luna xhigh fast · proj"]), vec![model("GPT-6-Luna"), effort("xhigh")]);
    // "default": no effort set; the model alone.
    assert_eq!(read(&["  GPT-6-Luna default · proj"]), vec![model("GPT-6-Luna")]);
    // A thread name that ends with an effort word is not a model.
    assert!(read(&["  proj · make it high"]).is_empty());
    // A branch named like an effort beside the real one: the model's effort wins.
    assert_eq!(read(&["  GPT-6-Luna low · high"]), vec![model("GPT-6-Luna"), effort("low")]);
    // Two bare effort words disagree: no effort.
    assert!(read(&["  low · high"]).is_empty());
    // A part cut by the width is not read.
    assert!(read(&["  proj · GPT-6-Lu…"]).is_empty());
    // The right-aligned mode indicator and the hint row are not parts of it.
    assert_eq!(read(&["  proj · GPT-6-Luna low                    Plan mode (⇧tab to cycle)", "  ⇥ for agents · ? for shortcuts"]), vec![model("GPT-6-Luna"), effort("low")]);
    // An unknown model ("loading" while Codex starts) is not shown.
    assert!(read(&["  loading default · proj"]).is_empty());
}

/// pi's stats row is found by its context counter; the model and level by
/// their form (made-up footers).
#[test]
fn pi_status_line_is_read_by_meaning() {
    let k = Known { models: vec!["codex/gpt-6-luna".into()], efforts: vec![] };
    let pi = |rows: &[&str]| {
        // The input box: the footer is under its lower rule.
        let rule = "─".repeat(40);
        let mut s = vec![rule.as_str(), "", rule.as_str()];
        s.extend_from_slice(rows);
        pi::status_line_pi(&Screen::from_text(&s.join("\n")), &k)
    };
    let model = |m: &str| (SettingCategory::Model, m.to_owned());
    let effort = |e: &str| (SettingCategory::Effort, e.to_owned());
    assert_eq!(pi(&["~/proj (main)", "↑1.2k ↓300 0.4%/272k (auto)        gpt-6-luna • medium"]), vec![model("gpt-6-luna"), effort("medium")]);
    // Several providers: "(provider) model".
    assert_eq!(pi(&["~/proj (main)", "?/272k        (codex) gpt-6-luna • thinking off"]), vec![model("codex/gpt-6-luna"), effort("off")]);
    // An extension status row below the stats row.
    assert_eq!(pi(&["~/proj (main) • my session", "0.4%/272k        gpt-6-luna • low", "build  ok • low"]), vec![model("gpt-6-luna"), effort("low")]);
    // A model without a level is read only when known (a narrow footer cuts it).
    assert_eq!(pi(&["~/proj", "0.4%/272k        gpt-6-luna"]), vec![model("gpt-6-luna")]);
    assert!(pi(&["~/proj", "0.4%/272k        gpt-6-lu"]).is_empty());
    // A routed model and a row that is not the stats row.
    assert!(pi(&["~/proj", "0.4%/272k        auto • low → gpt-6-luna • high"]).is_empty());
    assert!(pi(&["~/proj (main)        gpt-6-luna • low"]).is_empty());
}

/// opencode's variant is the one part that is an effort word.
#[test]
fn opencode_status_line_variant_by_meaning() {
    let raw = fixture("opencode", "idle-empty");
    let k = Known::default();
    assert_eq!(opencode::status_line(&Screen::from_text(&raw), &k), vec![(SettingCategory::Effort, "low".to_owned())]);
    // A speed part ("fast") is not an effort; a custom variant reads as nothing.
    let fast = raw.replace("· low", "· fast");
    assert!(opencode::status_line(&Screen::from_text(&fast), &k).is_empty());
    let both = raw.replace("· low", "· low · fast");
    assert_eq!(opencode::status_line(&Screen::from_text(&both), &k), vec![(SettingCategory::Effort, "low".to_owned())]);
}

// ---------------------------------------------------------------------------
// Claude Code 2.1.332 (captured in a test session; transcript masked,
// paths and names replaced; `folder-trust` is the captured
// `folder-trust-yes-selected` with the cursor moved to where it was first)

#[test]
fn claude_input_box_draft_menus_and_pickers() {
    // `idle-named-rule`: the upper rule carries the session name (placeholder here).
    for (name, want) in [("idle-empty", "input_empty"), ("draft", "draft"), ("running-bash", "input_empty"), ("after-esc-bash", "input_empty"), ("idle-named-rule", "input_empty")] {
        assert_eq!(claude::read(&text("claude", name)).word(), want, "{name} (text)");
        assert_eq!(claude::read(&ansi("claude", name)).word(), want, "{name} (ansi)");
    }
    // A prompt queued while Claude works: the box shows a faint
    // placeholder ("Press up to edit queued messages", the cursor cell on
    // its first letter): empty in a styled read. A text-only read tells it
    // by its words (`claude_queued_messages`); this capture's words are
    // masked, so its text-only read is typed text.
    assert_eq!(claude::read(&ansi("claude", "queued-while-working")).word(), "input_empty");
    assert_eq!(claude::read(&text("claude", "queued-while-working")).word(), "draft");
    assert_eq!(claude::read(&text("claude", "slash-menu")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    assert_eq!(claude::read(&ansi("claude", "slash-menu")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    // `/effort`'s slider and `/model`'s picker ("Enter to save" writes the
    // user's settings; Yahui never confirms them).
    assert_eq!(claude::read(&text("claude", "effort-picker")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
    assert_eq!(claude::read(&text("claude", "model-picker")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
    // The effort shown above the box.
    assert_eq!(claude::status_line(&text("claude", "idle-empty"), &Known::default()), vec![(SettingCategory::Effort, "low".to_owned())]);
}

#[test]
fn claude_input_box_in_a_pane_narrower_than_twenty_columns() {
    // A split tab on a phone gives each pane about 17 columns; Claude Code
    // draws the box's rules as wide as the pane (`idle-narrow`, written
    // by hand in that shape). Before: unknown (`no_input_box`).
    let raw = fixture("claude", "idle-narrow");
    for s in [Screen::from_text(&raw), Screen::from_ansi(&raw)] {
        assert_eq!(claude::read(&s).word(), "input_empty");
    }
    assert_eq!(claude::read(&Screen::from_text(&raw.replace("\n❯\n", "\n❯ go on\n"))).word(), "draft");
    // The session's name on the upper rule, as wide as the lower one.
    let named = raw.replacen("─────────────────\n❯", "──── xxxxx-xxxx ─\n❯", 1);
    assert_eq!(claude::read(&Screen::from_text(&named)).word(), "input_empty");
    // The other shapes of a named upper rule (Claude Code 2.1.332 at 17 and
    // 12 columns, titles written by hand): a title too long for the pane cut
    // with "…" after a space and no leading `─`, a title with one leading
    // `─`, and a title with double-width characters (17 cells in 15
    // characters). Each reads empty and with a draft. Before: unknown
    // (`no_input_box`).
    let narrow12 = raw.replace("─────────────────", "────────────");
    let shapes = [
        (raw.replacen("─────────────────\n❯", " xxxxxxxxxxxxx… ─\n❯", 1), "truncated at 17"),
        (narrow12.replacen("────────────\n❯", " xxxxxxxx… ─\n❯", 1), "truncated at 12"),
        (raw.replacen("─────────────────\n❯", "─ xxxxx-xxxxxxx ─\n❯", 1), "one leading dash"),
        (raw.replacen("─────────────────\n❯", "───── 名字-xxxx ─\n❯", 1), "double-width title"),
    ];
    for (shape, what) in &shapes {
        let draft = shape.replace("\n❯\n", "\n❯ go on\n");
        for s in [Screen::from_text(shape), Screen::from_ansi(shape)] {
            assert_eq!(claude::read(&s).word(), "input_empty", "{what}");
        }
        for s in [Screen::from_text(&draft), Screen::from_ansi(&draft)] {
            assert_eq!(claude::read(&s).word(), "draft", "{what}");
        }
    }
    // Rules of different widths are no box (a pane's rules are as wide as
    // each other), nor are rows shorter than eight columns.
    let uneven = raw.replacen("─────────────────\n❯", "──────────────\n❯", 1);
    assert_eq!(claude::read(&Screen::from_text(&uneven)).word(), "unknown");
    let uneven_wide = raw.replacen("─────────────────\n❯", "──── 名字-xxxx ─\n❯", 1);
    assert_eq!(claude::read(&Screen::from_text(&uneven_wide)).word(), "unknown");
    let tiny = raw.replace("─────────────────", "──────");
    assert_eq!(claude::read(&Screen::from_text(&tiny)).word(), "unknown");
}

#[test]
fn claude_input_box_with_the_background_agents_list_below() {
    // Claude Code lists its background agents under the footer ("⏺ main",
    // a "◯ …" row per agent, "↓ N more"; observed in 2.1.337, a status
    // line row from the user's settings above the mode row): the box is ten
    // rows above the bottom. Before: unknown (`no_input_box`).
    for s in [text("claude", "idle-agents-below"), ansi("claude", "idle-agents-below")] {
        assert_eq!(claude::read(&s).word(), "input_empty");
        assert!(claude::queue(&s).is_empty());
    }
    let typed = fixture("claude", "idle-agents-below").replace("\n❯\n", "\n❯ check the logs\n");
    assert_eq!(claude::read(&Screen::from_text(&typed)).word(), "draft");
    // The same list under every other box: each reads as it does without it
    // (the box, the slash menu, the held messages, the effort above the box).
    let list = "\n  \n  ⏺ main\n".to_owned() + &"  ◯ general-purpose  Wri…  2m 3s · ↓ 4.1k tokens\n".repeat(5) + "  ↓ 2 more\n";
    let names = ["idle-empty", "draft", "running-bash", "after-esc-bash", "idle-named-rule", "queued-while-working", "slash-menu", "queued-two", "queued-one", "queued-two-taken-back", "queued-two-sent"];
    for name in names {
        for ansi in [false, true] {
            let raw = if ansi { fixture_ansi("claude", name) } else { fixture("claude", name) };
            let screen = |r: &str| if ansi { Screen::from_ansi(r) } else { Screen::from_text(r) };
            let (base, with) = (screen(&raw), screen(&(raw.trim_end_matches('\n').to_owned() + &list)));
            assert_eq!(claude::read(&with), claude::read(&base), "{name}");
            assert_eq!(claude::queue(&with), claude::queue(&base), "{name}");
            assert_eq!(claude::status_line(&with, &Known::default()), claude::status_line(&base, &Known::default()), "{name}");
        }
    }
}

#[test]
fn claude_bash_permission() {
    let d = dialog(claude::read(&ansi("claude", "permission-bash")));
    assert_eq!(d.kind, DialogKind::Permission);
    assert_eq!(d.title, "Bash command");
    assert_eq!(d.question.as_deref(), Some("Do you want to proceed?"));
    assert_eq!(d.subject, vec!["$ sleep 20 && touch done.txt".to_owned()]);
    assert_eq!(d.options.len(), 4);
    assert_eq!(d.options[0].label, "Yes");
    assert!(d.options[1].label.starts_with("Yes, and always allow access to") && d.options[1].label.ends_with("from this project"), "{:?}", d.options[1].label);
    assert_eq!(d.options[3].label, "No");
    assert_eq!((d.selected, d.esc, d.confirm), (Some(0), EscMeaning::AbortTurn, Confirm::Enter));
    assert!(d.answerable());
    assert_eq!(dialog(claude::read(&text("claude", "permission-bash"))).fingerprint(), d.fingerprint());
}

/// Why a Bash permission asks: the rows between the command's closing
/// dashed rule and "Do you want to proceed?" (2.1.332; main and a child's,
/// at 120 and 52 columns, and the generic one). Not the tool's description
/// above the command, not the options' explanations. Before: dropped. A
/// child's "· from the general-purpose agent" after the title is who asks
/// (`requester`). Before: part of the title.
#[test]
fn claude_bash_permission_reason() {
    const MAIN: &str = r#"$ printf '%s\n' "$(printf '%s' SYNTHETIC_MAIN)" > /Users/example/test/outside/main.txt"#;
    const CHILD: &str = r#"$ printf '%s\n' "$(printf '%s' SYNTHETIC_CHILD)" > /Users/example/test/outside/child.txt"#;
    const QUOTED: &str = "Reason: Quoted text in this command can't be checked before it runs";
    // A child's prompt says who asks after its title: the requester.
    for (name, requester, command) in [
        ("permission-bash-reason", None, MAIN),
        ("permission-bash-reason-child", Some("general-purpose"), CHILD),
        // The reason wrapped over two rows: one line again.
        ("permission-bash-reason-child-52", Some("general-purpose"), CHILD),
    ] {
        let d = dialog(claude::read(&ansi("claude", name)));
        assert_eq!((d.kind, d.title.as_str(), d.question.as_deref()), (DialogKind::Permission, "Bash command", Some("Do you want to proceed?")), "{name}");
        assert_eq!(d.requester.as_deref(), requester, "{name}");
        assert_eq!(d.subject, [command, QUOTED], "{name}");
        assert_eq!(labels(&d), ["Yes", "Yes, and switch to auto mode · auto mode handles these prompts for you", "No"], "{name}");
        assert_eq!(dialog(claude::read(&text("claude", name))), d, "{name}");
    }
    let d = dialog(claude::read(&ansi("claude", "permission-bash-generic-reason")));
    assert_eq!(d.subject, [r#"$ python3 -c "print(12345)""#, "Reason: This command requires approval"]);
    assert_eq!(d.options.len(), 4);

    // Without the reason rows: the usual card, only the reason gone.
    let raw = fixture("claude", "permission-bash-reason");
    let without = raw.replace(" Quoted text in this command can't be checked before it runs\n\n", "");
    assert_ne!(raw, without);
    let mut want = dialog(claude::read(&text("claude", "permission-bash-reason")));
    want.subject.pop();
    assert_eq!(dialog(claude::read(&Screen::from_text(&without))), want);

    // Made-up rows: two short lines in a wide pane are two lines (the next
    // row's first word would have fit after the first); rows the pane
    // wrapped are joined.
    let two = raw.replace(" Quoted text in this command can't be checked before it runs\n", " First note\n Second note\n");
    assert_eq!(dialog(claude::read(&Screen::from_text(&two))).subject[1], "Reason: First note\nSecond note");
}

#[test]
fn claude_edit_permission_and_moved_selection() {
    let d = dialog(claude::read(&text("claude", "permission-edit")));
    assert_eq!((d.kind, d.title.as_str()), (DialogKind::Permission, "Edit file"));
    assert_eq!(d.subject, vec!["Destination: notes.txt".to_owned()]);
    assert_eq!(labels(&d)[0], "Yes");
    assert_eq!(labels(&d)[2], "No");
    assert_eq!(d.selected, Some(0));
    let moved = dialog(claude::read(&ansi("claude", "permission-edit-no-selected")));
    assert_eq!(moved.selected, Some(2));
    assert_eq!(moved.fingerprint(), d.fingerprint(), "the selection is not part of the identity");
    assert_eq!(answer_steps(&d, 2), vec![AnswerStep::MoveTo(2), AnswerStep::Submit]);
}

#[test]
fn claude_questions() {
    let d = dialog(claude::read(&ansi("claude", "question-single")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!(d.title, "☐ Favourite colour");
    assert_eq!(d.question.as_deref(), Some("What is your favourite colour?"));
    assert_eq!(labels(&d), vec!["Red", "Green", "Blue", "Type something.", "Chat about this"]);
    assert!(d.options[0].description.is_none(), "a description equal to the label is dropped");
    // The write-in row takes text; "Chat about this" ends the form.
    assert!(d.options[3].takes_text && !d.options[4].takes_text);
    assert!(d.answerable());
    assert_eq!(dialog(claude::read(&text("claude", "question-single-green-selected"))).selected, Some(1));
    // The same form with the input box's named rule drawn under its hint row.
    let d = dialog(claude::read(&ansi("claude", "question-with-rule-below")));
    assert_eq!((d.kind, d.selected, d.options.len()), (DialogKind::Question, Some(0), 5));
    assert!(d.answerable());
    // A question that takes several choices, several questions on tabs:
    // forms answered together, with the record's questions
    // (tests/claude_question_forms.rs).
    for name in ["question-multiselect", "question-multiselect-toggled"] {
        let d = dialog(claude::read(&text("claude", name)));
        assert_eq!((d.kind, d.answer_in_terminal), (DialogKind::Question, None), "{name}");
        assert_eq!(d.pages.as_ref().map(|p| p.ticks.len()), Some(5), "{name}");
        assert!(d.answerable());
    }
    let d = dialog(claude::read(&text("claude", "question-multi")));
    assert_eq!((d.kind, d.answer_in_terminal), (DialogKind::Question, None));
    assert_eq!(d.pages.map(|p| p.names.len()), Some(2));
}

#[test]
fn claude_plan_approval() {
    let d = dialog(claude::read(&ansi("claude", "plan-approval")));
    assert_eq!(d.kind, DialogKind::PlanApproval);
    assert_eq!(d.title, "Ready to code?");
    assert_eq!(labels(&d), vec!["Yes, and use auto mode", "Yes, manually approve edits", "Tell Claude what to change"]);
    assert!(d.options[2].takes_text);
    assert_eq!(d.options[2].description.as_deref(), Some("shift+tab to approve with this feedback"));
    assert_eq!((d.selected, d.esc), (Some(0), EscMeaning::Back));
    assert!(d.answerable());
}

#[test]
fn claude_folder_trust_never_offers_exit() {
    let first = dialog(claude::read(&text("claude", "folder-trust")));
    assert_eq!(first.kind, DialogKind::Trust);
    assert_eq!(labels(&first), vec!["No, exit", "Yes, I trust this folder"]);
    assert!(first.options[0].ends_agent && !first.options[1].ends_agent);
    assert_eq!(first.selected, Some(0));
    assert_eq!(first.esc, EscMeaning::Unknown);
    let moved = dialog(claude::read(&ansi("claude", "folder-trust-yes-selected")));
    assert_eq!((moved.selected, moved.fingerprint() == first.fingerprint()), (Some(1), true));
}

/// The menu Claude Code shows at its usage limit ("What do you want to
/// do?" over numbered options, the same hint row as the folder trust;
/// observed once, times are placeholders). Before: unknown
/// (`trust_dialog_unreadable`), so nothing kept typed text out of it.
#[test]
fn claude_usage_limit_menu_is_a_question() {
    let want = ["Stop and wait for limit to reset", "Wait here, then continue automatically at Dec 12 at 1am", "Switch to usage credits", "Upgrade your plan"];
    for (name, s, selected) in [
        ("usage-limit-menu (ansi)", ansi("claude", "usage-limit-menu"), 0),
        ("usage-limit-menu (text)", text("claude", "usage-limit-menu"), 0),
        ("usage-limit-menu-wait-selected (ansi)", ansi("claude", "usage-limit-menu-wait-selected"), 1),
        ("usage-limit-menu-wait-selected (text)", text("claude", "usage-limit-menu-wait-selected"), 1),
        // A narrow pane: option 2's label wraps under itself (inferred).
        ("usage-limit-menu-narrow (text)", text("claude", "usage-limit-menu-narrow"), 0),
    ] {
        let d = dialog(claude::read(&s));
        assert_eq!(d.kind, DialogKind::Question, "{name}");
        assert_eq!(d.question.as_deref(), Some("What do you want to do?"), "{name}");
        assert_eq!(labels(&d), want, "{name}");
        assert_eq!(d.options.iter().map(|o| o.digit).collect::<Vec<_>>(), vec![Some(1), Some(2), Some(3), Some(4)], "{name}");
        assert!(d.options.iter().all(|o| !o.takes_text && !o.ends_agent && o.description.is_none()), "{name}");
        assert_eq!((d.selected, d.confirm, d.esc), (Some(selected), Confirm::Enter, EscMeaning::Unknown), "{name}");
        assert_eq!(d.answer_in_terminal, None, "{name}");
        assert!(d.answerable(), "{name}");
        // Typed text is not a prompt here: nothing is held.
        assert!(claude::queue(&s).is_empty(), "{name}");
    }
    // The selection is not part of the identity.
    let first = dialog(claude::read(&ansi("claude", "usage-limit-menu")));
    let moved = dialog(claude::read(&ansi("claude", "usage-limit-menu-wait-selected")));
    assert_eq!(first.fingerprint(), moved.fingerprint());
    // The answer's keys: arrows to the option, then Enter.
    assert_eq!(answer_steps(&first, 2), vec![AnswerStep::MoveTo(2), AnswerStep::Submit]);
    assert_eq!(arrows_for(&first, 0, 2), vec!["down", "down"]);
    assert_eq!(arrows_for(&moved, 1, 0), vec!["up"]);
    // Gone with the menu: the same screen with its input box back reads as the box.
    let raw = fixture("claude", "usage-limit-menu");
    let cut = raw.find('▔').unwrap();
    let back = raw[..cut].to_owned() + &"─".repeat(80) + "\n❯ \n" + &"─".repeat(80) + "\n  ⏸ manual mode on · ? for shortcuts\n";
    assert_eq!(claude::read(&Screen::from_text(&back)).word(), "input_empty");
    // A numbered menu without its question row, or without its rule, is
    // not this menu (nor the folder trust): unknown.
    let no_title = raw.replace("  What do you want to do?\n", "");
    assert!(matches!(claude::read(&Screen::from_text(&no_title)), ScreenState::Unknown { .. }));
    let no_rule = raw.replace(&"▔".repeat(80), "");
    assert!(matches!(claude::read(&Screen::from_text(&no_rule)), ScreenState::Unknown { .. }));
    // The folder trust reads as before.
    assert_eq!(labels(&dialog(claude::read(&text("claude", "folder-trust")))), vec!["No, exit", "Yes, I trust this folder"]);
}

#[test]
fn claude_dialog_text_in_the_transcript_is_not_a_dialog() {
    // The transcript keeps a finished dialog's words ("Do you want to
    // proceed?", numbered rows) above the input box: the box decides.
    let raw = "⏺ Bash(ls)\n  Do you want to proceed?\n ❯ 1. Yes\n   2. No\n Esc to cancel · Tab to amend\n\n".to_owned()
        + &"─".repeat(80) + "\n❯ \n" + &"─".repeat(80) + "\n  ⏸ manual mode on · ? for shortcuts\n";
    assert_eq!(claude::read(&Screen::from_text(&raw)).word(), "input_empty");
    // A hint row without options is not a dialog.
    let bare = "─".repeat(80) + "\n Bash command\n Esc to cancel · Tab to amend\n";
    assert!(matches!(claude::read(&Screen::from_text(&bare)), ScreenState::Unknown { .. }));
    // A box without its prompt row is unknown, not an empty input.
    let odd = "─".repeat(80) + "\n  something\n" + &"─".repeat(80) + "\n  footer\n";
    assert!(matches!(claude::read(&Screen::from_text(&odd)), ScreenState::Unknown { .. }));
}

// ---------------------------------------------------------------------------
// opencode 2.4.2

#[test]
fn opencode_input_box() {
    for name in ["idle-empty", "working", "working-esc-armed"] {
        assert_eq!(opencode::read(&ansi("opencode", name)).word(), "input_empty", "{name}");
        assert_eq!(opencode::read(&text("opencode", name)).word(), "input_empty", "{name} (text)");
    }
    assert_eq!(opencode::read(&ansi("opencode", "draft")).word(), "draft");
    assert_eq!(opencode::read(&text("opencode", "draft")).word(), "draft");
    assert_eq!(opencode::status_line(&ansi("opencode", "idle-empty"), &Known::default()), vec![(SettingCategory::Effort, "low".to_owned())]);
    // No variant chosen: the status line names none.
    let raw = fixture("opencode", "idle-empty").replace("Codex router · low", "Codex router");
    assert!(opencode::status_line(&Screen::from_text(&raw), &Known::default()).is_empty());
}

#[test]
fn opencode_home_has_no_session() {
    // After /new the TUI shows its home screen (logo, centred box with a
    // gray placeholder): nothing typed there reaches the bound session.
    for s in [ansi("opencode", "home"), text("opencode", "home"), ansi("opencode", "home-draft")] {
        assert_eq!(opencode::read(&s), ScreenState::NoSession { view: "home" });
    }
}

#[test]
fn opencode_menus() {
    assert_eq!(opencode::read(&ansi("opencode", "slash-menu")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    for name in ["effort-picker", "sessions-picker", "sessions-picker-current"] {
        assert_eq!(opencode::read(&ansi("opencode", name)), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None }, "{name}");
        assert_eq!(opencode::read(&text("opencode", name)), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None }, "{name} (text)");
    }
}

#[test]
fn opencode_permission() {
    let d = dialog(opencode::read(&ansi("opencode", "permission-shell")));
    assert_eq!(d.kind, DialogKind::Permission);
    assert_eq!(d.title, "Permission required");
    assert_eq!(d.subject, vec!["$ echo perm-test"]);
    assert_eq!(labels(&d), vec!["Allow once", "Always allow", "Reject"]);
    assert_eq!((d.selected, d.horizontal, d.esc), (Some(0), true, EscMeaning::Unknown));
    assert!(d.answerable());
    assert_eq!(arrows_for(&d, 0, 2), vec!["right", "right"]);
    let r = dialog(opencode::read(&ansi("opencode", "permission-shell-reject-selected")));
    assert_eq!((r.selected, r.fingerprint() == d.fingerprint()), (Some(2), true));
    // Text only: the selection is drawn with colours alone.
    let t = dialog(opencode::read(&text("opencode", "permission-shell")));
    assert_eq!((t.selected, t.answer_in_terminal, t.answerable()), (None, Some("selection_unreadable"), false));
    assert_eq!(t.fingerprint(), d.fingerprint());
}

#[test]
fn opencode_question() {
    let d = dialog(opencode::read(&ansi("opencode", "question")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!(d.question.as_deref(), Some("Which color do you prefer?"));
    assert_eq!(labels(&d), vec!["Red", "Green", "Blue", "Type your own answer"]);
    assert_eq!(d.options[1].description.as_deref(), Some("Green"));
    assert!(d.options[3].takes_text && !d.options[0].takes_text);
    assert_eq!((d.selected, d.horizontal), (Some(0), false));
    assert!(d.answerable());
    let g = dialog(opencode::read(&ansi("opencode", "question-green-selected")));
    assert_eq!((g.selected, g.fingerprint() == d.fingerprint()), (Some(1), true));
    assert!(!dialog(opencode::read(&text("opencode", "question"))).answerable());
}

#[test]
fn opencode_first_round_captures() {
    // The first-round text captures (same version, no variant chosen).
    assert_eq!(opencode::read(&text("opencode", "draft-round1")).word(), "draft");
    assert_eq!(opencode::read(&text("opencode", "slash-menu-round1")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    let q = dialog(opencode::read(&text("opencode", "question-round1")));
    assert_eq!((q.kind, q.question.as_deref(), q.options.len()), (DialogKind::Question, Some("Which color?"), 4));
    assert!(opencode::status_line(&text("opencode", "draft-round1"), &Known::default()).is_empty());
}

#[test]
fn opencode_transcript_bars_are_not_the_box() {
    // A user message block in the transcript is drawn with bars too; with
    // no box under it the screen is not an input box.
    let raw = "  ┃\n  ┃  hello\n  ┃\n\n     ok\n";
    assert!(matches!(opencode::read(&Screen::from_text(raw)), ScreenState::Unknown { .. }));
    // A hint row without options is not a dialog.
    let bare = "  ┃\n  ┃  △ Permission required\n  ┃\n  ┃  ctrl+f fullscreen  ⇆ select  enter confirm\n";
    assert!(matches!(opencode::read(&Screen::from_text(bare)), ScreenState::Unknown { .. }));
}

// ---------------------------------------------------------------------------
// Antigravity CLI 1.5.18

#[test]
fn agy_input_box() {
    for name in ["idle-empty", "working", "working-command", "after-esc", "idle-plan-mode", "new-conversation"] {
        assert_eq!(agy::read(&ansi("agy", name)).word(), "input_empty", "{name}");
        assert_eq!(agy::read(&text("agy", name)).word(), "input_empty", "{name} (text)");
    }
    assert_eq!(agy::read(&ansi("agy", "draft")).word(), "draft");
    // Without styles typed text and 1.5.32's faint placeholder look alike.
    assert_eq!(agy::read(&text("agy", "draft")).word(), "input_unreadable");
    assert_eq!(agy::status_line(&text("agy", "idle-empty"), &Known::default()), vec![(SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())]);
    assert_eq!(agy::status_line(&text("agy", "draft"), &Known::default()), vec![(SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())]);
    assert_eq!(
        agy::status_line(&text("agy", "idle-plan-mode"), &Known::default()),
        vec![(SettingCategory::Mode, "plan".to_owned()), (SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())]
    );
    // A dialog's footer looks the same but is not the input box's.
    assert!(agy::status_line(&text("agy", "permission-command"), &Known::default()).is_empty());
    // Without the box's lower rule nothing is read as the box (the
    // transcript echoes prompts as "> …" under shorter rules).
    let raw = fixture("agy", "idle-empty");
    let mut rows: Vec<&str> = raw.split('\n').collect();
    let last_rule = rows.iter().rposition(|r| r.starts_with("────")).unwrap();
    rows.remove(last_rule);
    assert_eq!(agy::read(&Screen::from_text(&rows.join("\n"))).word(), "unknown");
}

/// agy 1.5.27 in a 39-column pane (captured in a test session, masked): the box's
/// rules are as wide as the pane (39) and the transcript's rule above is
/// shorter (36). Before, a rule had to be at least 40 wide and both read
/// `unknown / no_input_box`; now agy's rules are read at any width from 8
/// cells, as Codex's and Claude Code's.
#[test]
fn agy_input_box_in_a_narrow_pane() {
    use yahui_agents::launch::LaunchScreen;
    for (name, input) in [("idle-39", InputBox::Empty), ("draft-39", InputBox::Draft)] {
        for (how, s) in [("ansi", ansi("agy", name)), ("text", text("agy", name))] {
            // Text without styles may be the placeholder (1.5.32).
            let input = if how == "text" && input == InputBox::Draft { InputBox::Unreadable } else { input };
            assert_eq!(agy::read(&s), ScreenState::Input { input }, "{name} {how}");
            assert_eq!(agy::launch(&s), LaunchScreen::Ready { input: Some(input), dismiss: None }, "{name} {how}");
        }
    }
    let raw = fixture("agy", "idle-39");
    let rule39 = "─".repeat(39);
    // Rules of different widths: no box.
    let uneven = raw.replacen(&format!("{rule39}\n>"), &format!("{}\n>", "─".repeat(38)), 1);
    assert_eq!(agy::read(&Screen::from_text(&uneven)).word(), "unknown");
    // Rules narrower than 8 cells: no box.
    let tiny = format!("{}\n>\n{}\n? for shortcuts", "─".repeat(6), "─".repeat(6));
    assert_eq!(agy::read(&Screen::from_text(&tiny)).word(), "unknown");
    let eight = format!("{}\n>\n{}\n? for shortcuts", "─".repeat(8), "─".repeat(8));
    assert_eq!(agy::read(&Screen::from_text(&eight)).word(), "input_empty");
}

/// agy 1.5.32 just started (constructed in the shape of a real start
/// screen; invented account and folder): a notice with a `┃` bar above the
/// box, and in the empty box a placeholder in colour 8 (faint) after the
/// `>` mark. Typed text is drawn in the default colour. Before, agy's box
/// had no placeholder in Yahui's reader: the placeholder read as a draft,
/// the launch never read ready and a send was refused (`draft_present`).
/// A read without styles cannot tell the placeholder from typed text:
/// `input_unreadable`, as for Codex. `v1532-start-40`: the placeholder
/// wrapped onto a second row (how agy wraps it at 40 columns was not
/// observed).
#[test]
fn agy_v1532_placeholder_is_an_empty_box() {
    use yahui_agents::launch::LaunchScreen;
    for (name, input) in [("v1532-start", InputBox::Empty), ("v1532-start-40", InputBox::Empty), ("v1532-draft", InputBox::Draft)] {
        let s = ansi("agy", name);
        assert_eq!(agy::read(&s), ScreenState::Input { input }, "{name}");
        assert_eq!(agy::launch(&s), LaunchScreen::Ready { input: Some(input), dismiss: None }, "{name}");
        assert!(agy::queue(&s).is_empty(), "{name}");
        let t = text("agy", name);
        assert_eq!(agy::read(&t), ScreenState::Input { input: InputBox::Unreadable }, "{name} text");
        assert_eq!(agy::launch(&t), LaunchScreen::Ready { input: Some(InputBox::Unreadable), dismiss: None }, "{name} text");
    }
    let luna = vec![(SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())];
    assert_eq!(agy::status_line(&ansi("agy", "v1532-start"), &Known::default()), luna);
    assert_eq!(agy::status_line(&ansi("agy", "v1532-draft"), &Known::default()), luna);
    // The notice above the box's upper rule changes no read.
    let raw = fixture_ansi("agy", "v1532-start");
    let notice: Vec<&str> = raw.split('\n').filter(|r| r.contains('┃')).collect();
    assert_eq!(notice.len(), 3);
    let mut without = raw.clone();
    for r in &notice {
        without = without.replacen(&format!("{r}\n"), "", 1);
    }
    assert_eq!(agy::read(&Screen::from_ansi(&without)), agy::read(&ansi("agy", "v1532-start")));
    assert_eq!(agy::status_line(&Screen::from_ansi(&without), &Known::default()), luna);
    // Typed text after the placeholder's mark in the default colour, a
    // faint cell among it: still a draft.
    let mixed = raw.replace("\x1b[38;5;8mAuto mode: edits", "\x1b[0mfix \x1b[38;5;8mAuto mode: edits");
    assert_eq!(agy::read(&Screen::from_ansi(&mixed)).word(), "draft");
}

/// Messages agy holds while it works (shapes observed on agy 1.5.18;
/// invented text): "▸ … (alt+m to send immediately)" above the
/// box until alt+m, then "▸ …" over "⎿  Sending to agent..." until the
/// turn's next opening takes it.
#[test]
fn agy_queued_messages() {
    use yahui_protocol::agent::Delivery;
    let q = |name: &str| agy::queue(&text("agy", name));
    assert_eq!(q("queued"), vec![Queued { text: "Please also list the largest file.".into(), delivery: Delivery::Queued, cut: None }]);
    assert_eq!(q("queued-sending"), vec![Queued { text: "Please also list the largest file.".into(), delivery: Delivery::Steer, cut: None }]);
    assert_eq!(q("queued-tasks"), vec![Queued { text: "Then summarise the result in one line.".into(), delivery: Delivery::Queued, cut: None }]);
    // Two held: the hint is on the last only, and alt+m sends them all (one message).
    let two = |d: Delivery| vec![Queued { text: "First: check the tests.".into(), delivery: d.clone(), cut: None }, Queued { text: "Second: then the docs.".into(), delivery: d, cut: None }];
    assert_eq!(q("queued-two"), two(Delivery::Queued));
    assert_eq!(q("queued-two-sending"), two(Delivery::Steer));
    // The box and its status line read as before.
    for name in ["queued", "queued-sending", "queued-tasks", "queued-two", "queued-two-sending"] {
        assert_eq!(agy::read(&text("agy", name)).word(), "input_empty", "{name}");
        assert_eq!(agy::status_line(&text("agy", name), &Known::default()), vec![(SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())], "{name}");
    }
    // Up took both back into the box (one per line): a draft, nothing held;
    // after the clear keys an empty box.
    assert_eq!(agy::read(&styled(&fixture("agy", "queued-two-taken-back"), &[])).word(), "draft");
    assert!(q("queued-two-taken-back").is_empty());
    assert_eq!(agy::read(&text("agy", "queued-cleared")).word(), "input_empty");
    assert!(q("queued-cleared").is_empty());
    // Nothing held: nothing read (the transcript's "> …" echoes are not queued messages).
    for name in ["idle-empty", "working", "working-command", "draft", "permission-command"] {
        assert!(q(name).is_empty(), "{name}");
    }
}

/// A `▸ ` row above agy's box without its queue's mark (no "(alt+m to
/// send immediately)" on the group's last row, no "Sending" row) is not a
/// held message, nor is a row of another group above a blank row, nor an
/// indented row before the group's first `▸` row. Made-up rows in the
/// observed screen. Before: each was read as held, or as part of one.
#[test]
fn agy_rows_drawn_like_held_messages_are_not_held() {
    use yahui_protocol::agent::Delivery;
    let raw = fixture("agy", "queued");
    let held = "▸ Please also list the largest file. (alt+m to send immediately)";
    assert!(raw.contains(held));
    let with = |rows: &str| agy::queue(&Screen::from_text(&raw.replace(held, rows)));
    // No mark: nothing.
    assert!(with("▸ Invented: a line drawn like a held message.").is_empty());
    assert!(with("▸ Invented: one line.\n  and an indented one under it.").is_empty());
    // Another group above a blank row, and indented rows before the
    // group's first `▸`: only the marked group, its own rows.
    let only = vec![Queued { text: "Please also list the largest file.".into(), delivery: Delivery::Queued, cut: None }];
    assert_eq!(with(&format!("▸ Invented: not held.\n  Invented: its second row.\n\n{held}")), only);
    assert_eq!(with(&format!("  Invented: an indented transcript row.\n{held}")), only);
}

/// agy 1.6.4 never wraps a held message: its row is cut with "..." to the
/// pane's width by cells (the hint after it on the group's last row; a
/// double-width character that does not fit is left out), and a message of
/// several lines shows its first line and "..." (shapes observed at 71 and
/// 122 columns; invented text). No blank row between the group and the box.
#[test]
fn agy_v164_held_rows_cut_with_dots() {
    use yahui_protocol::agent::Delivery;
    let q = |name: &str| agy::queue(&text("agy", name));
    let held = |t: &str, cut: Option<&str>| Queued { text: t.into(), delivery: Delivery::Queued, cut: cut.map(Into::into) };
    assert_eq!(
        q("v164-queued-cut-71"),
        vec![
            held("Tidy the drawer: pens on the left, pencils in the middle, erasers ...", Some("Tidy the drawer: pens on the left, pencils in the middle, erasers")),
            held("把绿色的杯子 green cup 放在桌子左边，把黄色的碗 yellow bowl 放在右...", Some("把绿色的杯子 green cup 放在桌子左边，把黄色的碗 yellow bowl 放在右")),
            held("note one: the kettle is cold...", Some("note one: the kettle is cold")),
        ]
    );
    // The hint takes the last row's room: the same message shows less there.
    assert_eq!(q("v164-queued-cut-last-71"), vec![held("Water the plants.", None), held("把绿色的杯子 green cup 放在桌子左边，...", Some("把绿色的杯子 green cup 放在桌子左边，"))]);
    // Wider: the mixed one fits whole; only the long one is cut.
    let wide = q("v164-queued-cut-122");
    assert_eq!(wide[..2], [held("Water the plants.", None), held("把绿色的杯子 green cup 放在桌子左边，把黄色的碗 yellow bowl 放在右边的架子上 please", None)]);
    assert!(wide[2].cut.as_deref().is_some_and(|c| c.ends_with("erasers on the right, and the c")), "{wide:?}");
    for name in ["v164-queued-cut-71", "v164-queued-cut-last-71", "v164-queued-cut-122"] {
        assert_eq!(agy::read(&text("agy", name)).word(), "input_empty", "{name}");
    }
}

/// agy 1.6.4 waiting on a background command and the checks it scheduled
/// for it, inside its turn (spinner row above the box): with more tasks
/// than its panel shows, the panel under the box ends with "↓ N more".
/// The footer under the panel still gives the model, and the held rows
/// above the box are the queue, cut ones flagged; with nothing held the
/// footer's left part is "esc to cancel" and there is no queue (shapes
/// observed at 119 columns; invented text). Before: the "↓ N more" row was
/// taken for the footer, so no model was read.
#[test]
fn agy_v164_task_panel_with_more_rows() {
    use yahui_protocol::agent::Delivery;
    let model = vec![(SettingCategory::Model, "provider/gpt-6-luna:low".to_owned())];
    let cut = |t: &str| Queued { text: format!("{t}..."), delivery: Delivery::Queued, cut: Some(t.to_owned()) };
    let held = text("agy", "v164-tasks-more-queued");
    assert_eq!(agy::status_line(&held, &Known::default()), model);
    assert_eq!(
        agy::queue(&held),
        vec![
            cut("Garden note: plant the tulips along the fence, water the young basil twice, then move the clay pots into the s"),
            cut("Kitchen note: wipe the counters, sort the spice jars by colour, then put the kett"),
        ]
    );
    let busy = text("agy", "v164-tasks-more");
    assert_eq!(agy::status_line(&busy, &Known::default()), model);
    assert!(agy::queue(&busy).is_empty());
    for s in [&held, &busy] {
        assert_eq!(agy::read(s).word(), "input_empty");
    }
}

/// `live.queue` from agy's held rows and the prompts Yahui delivered that
/// the record does not show yet: a cut row is the one delivered prompt
/// whose first line begins with it (its command, its whole text); with two
/// such prompts, or none (typed in the terminal), it stays the cut start,
/// `text_cut`, no command. A row shown whole stays as shown.
#[test]
fn agy_cut_held_rows_tied_to_delivered_prompts() {
    use yahui_protocol::agent::{Body, Delivery, QueueEntry};
    use yahui_protocol::CommandId;
    const TIDY: &str = "Tidy the drawer: pens on the left, pencils in the middle, erasers on the right, and the clips in the small tin box.";
    const CUPS: &str = "把绿色的杯子 green cup 放在桌子左边，把黄色的碗 yellow bowl 放在右边的架子上 please";
    const NOTES: &str = "note one: the kettle is cold\nnote two: the window is open";
    let sent = |id: &str, t: &str| DeliveredPrompt { command_id: CommandId::from(id), text: t.into() };
    let entry = |i: usize, t: &str, cmd: Option<&str>, cut: bool| QueueEntry {
        id: format!("screen:{i}"),
        text: Body::inline(t.to_owned()),
        delivery: Some(Delivery::Queued),
        command_id: cmd.map(CommandId::from),
        text_cut: cut,
    };
    let narrow = || agy::queue(&text("agy", "v164-queued-cut-71"));
    // Each cut row with the one prompt it can be: that send, whole.
    assert_eq!(
        queue_entries(narrow(), &[sent("c-notes", NOTES), sent("c-tidy", TIDY), sent("c-cups", CUPS)]),
        vec![entry(0, TIDY, Some("c-tidy"), false), entry(1, CUPS, Some("c-cups"), false), entry(2, NOTES, Some("c-notes"), false)]
    );
    // White space run together on both sides.
    let spaced = TIDY.replace("pens on", "pens  on");
    assert_eq!(queue_entries(narrow(), &[sent("c-tidy", &spaced)])[0], entry(0, &spaced, Some("c-tidy"), false));
    // Two delivered prompts share the row's start: neither, the start cut.
    let longer = format!("{TIDY} Then dust the shelf.");
    let both = queue_entries(narrow(), &[sent("c-tidy", TIDY), sent("c-tidy2", &longer)]);
    assert_eq!(both[0], entry(0, "Tidy the drawer: pens on the left, pencils in the middle, erasers ...", None, true));
    // Typed in the terminal (no delivered prompt): cut, no command.
    assert_eq!(
        queue_entries(narrow(), &[]),
        vec![
            entry(0, "Tidy the drawer: pens on the left, pencils in the middle, erasers ...", None, true),
            entry(1, "把绿色的杯子 green cup 放在桌子左边，把黄色的碗 yellow bowl 放在右...", None, true),
            entry(2, "note one: the kettle is cold...", None, true),
        ]
    );
    // Only a prompt whose first line begins with the start: the second line's text is not it.
    assert_eq!(queue_entries(narrow(), &[sent("c-x", "note two: the window is open\nnote one: the kettle is cold")])[2], entry(2, "note one: the kettle is cold...", None, true));
    // A row shown whole is unchanged (a client pairs it by its text), and the prompt it shows is no candidate for a cut row.
    let last = agy::queue(&text("agy", "v164-queued-cut-last-71"));
    assert_eq!(
        queue_entries(last.clone(), &[sent("c-water", "Water the plants."), sent("c-cups", CUPS)]),
        vec![entry(0, "Water the plants.", None, false), entry(1, CUPS, Some("c-cups"), false)]
    );
    let whole = vec![Queued { text: "Water the plants and the herbs.".into(), delivery: Delivery::Queued, cut: None }, Queued { text: "Water the plants...".into(), delivery: Delivery::Queued, cut: Some("Water the plants".into()) }];
    assert_eq!(queue_entries(whole, &[sent("c-w", "Water the plants and the herbs.")])[1], entry(1, "Water the plants...", None, true));
    // The wide pane: the long one is tied, the whole ones stay.
    let wide = queue_entries(agy::queue(&text("agy", "v164-queued-cut-122")), &[sent("c-long", &format!("{TIDY} {TIDY}")), sent("c-cups", CUPS)]);
    assert_eq!(wide, vec![entry(0, "Water the plants.", None, false), entry(1, CUPS, None, false), entry(2, &format!("{TIDY} {TIDY}"), Some("c-long"), false)]);
}

#[test]
fn claude_queued_messages() {
    use yahui_protocol::agent::Delivery;
    let q = |s: &Screen| claude::queue(s);
    let held = |t: &str| Queued { text: t.into(), delivery: Delivery::Queued, cut: None };
    let (a, b) = ("Please also run the linter.", "Then list the changed files.");
    // Styled: both held messages (gray, a blank row between), not the
    // turn's own prompt (white text).
    assert_eq!(q(&ansi("claude", "queued-two")), vec![held(a), held(b)]);
    // Without styles only the message over the hint is certain.
    assert_eq!(q(&text("claude", "queued-two")), vec![held(b)]);
    // Right under the turn's prompt (a blank row between): the prompt is not held.
    assert_eq!(q(&ansi("claude", "queued-one")), vec![held(a)]);
    assert_eq!(q(&text("claude", "queued-one")), vec![held(a)]);
    // Another send-now chord where the terminal reports no extended keys (tmux).
    assert_eq!(q(&ansi("claude", "queued-one-chord")), vec![held(a)]);
    // Up took both back into the box: a draft, nothing held; ctrl+u: empty.
    assert!(q(&ansi("claude", "queued-two-taken-back")).is_empty());
    assert_eq!(claude::read(&ansi("claude", "queued-two-taken-back")).word(), "draft");
    assert!(q(&ansi("claude", "queued-cleared")).is_empty());
    assert_eq!(claude::read(&ansi("claude", "queued-cleared")).word(), "input_empty");
    // After ctrl+enter the hint is gone: nothing held.
    assert!(q(&ansi("claude", "queued-two-sent")).is_empty());
    // The box: empty (the faint placeholder) while held, and after.
    for name in ["queued-two", "queued-one", "queued-two-sent"] {
        assert_eq!(claude::read(&ansi("claude", name)).word(), "input_empty", "{name}");
    }
    // Read without styles (herdr-core's `terminal.read`; Claude Code
    // 2.1.357 in a herdr-core terminal of 200 columns draws the same rows):
    // the placeholder's words under the hint row are the empty box, not a
    // draft. Before: `draft`, so every message sent while Claude Code worked
    // turned sending off until it took the message.
    for name in ["queued-two", "queued-one"] {
        assert_eq!(claude::read(&text("claude", name)).word(), "input_empty", "{name} (text)");
    }
    let one = fixture("claude", "queued-one");
    // The mark and a no-break space, as drawn.
    let box_row = "❯\u{a0}Press up to edit queued messages\n";
    assert!(one.contains(box_row) && one.contains("  ⎿  Queued · ctrl+enter to send now\n"));
    // Wrapped in a narrow pane (rows written by hand): the words still.
    let wrapped = one.replace(box_row, "❯\u{a0}Press up to edit\n  queued messages\n");
    assert_eq!(claude::read(&Screen::from_text(&wrapped)).word(), "input_empty");
    // Typed text in the box while messages are held, more than the
    // placeholder's words, or the words without the hint row above: a draft.
    for (what, s) in [
        ("typed while held", one.replace(box_row, "❯\u{a0}check the logs\n")),
        ("more words", one.replace(box_row, "❯\u{a0}Press up to edit queued messages now\n")),
        ("no hint row", one.replace("  ⎿  Queued · ctrl+enter to send now\n", "\n")),
    ] {
        assert_eq!(claude::read(&Screen::from_text(&s)).word(), "draft", "{what}");
    }
    for name in ["queued-while-working", "idle-empty", "draft", "running-bash", "permission-bash"] {
        assert!(q(&text("claude", name)).is_empty(), "{name}");
    }
}

#[test]
fn claude_agent_message_in_the_queued_area_is_not_the_owners() {
    // A worker's message held above the hint (made-up rows; the shape is
    // not observed) is not one of the user's held rows. The walk up from
    // the hint stops at its `›` row, so the user's message above it is not
    // read either: no proof, no steer (refused, not sent).
    let raw = fixture_ansi("claude", "queued-two").replace("❯ Then list the changed files.", "› Message from worker\x1b[0m\n  Invented note from the worker.");
    let q = claude::queue(&Screen::from_ansi(&raw));
    assert!(q.iter().all(|e| !e.text.contains("worker")), "{q:?}");
    assert!(q.is_empty(), "{q:?}");
}

#[test]
fn agy_menus() {
    for name in ["slash-menu", "slash-menu-effort"] {
        assert_eq!(agy::read(&text("agy", name)), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None }, "{name}");
    }
    for name in ["config-picker", "model-picker", "resume-picker"] {
        assert_eq!(agy::read(&ansi("agy", name)), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None }, "{name}");
        assert_eq!(agy::read(&text("agy", name)), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None }, "{name} (text)");
    }
}

#[test]
fn agy_command_permission() {
    let d = dialog(agy::read(&text("agy", "permission-command")));
    assert_eq!(d.kind, DialogKind::Permission);
    assert_eq!(d.title, "Command");
    assert_eq!(d.question.as_deref(), Some("Run this command?"));
    assert_eq!(d.subject, vec!["$ ls -a".to_owned()]);
    assert_eq!(
        labels(&d),
        vec![
            "Yes, run command",
            "Yes, and always allow in this conversation for commands that start with 'ls'",
            "Yes, and always allow for commands that start with 'ls' (Persist to settings.json)",
            "No, cancel",
        ]
    );
    assert_eq!(d.options[0].digit, Some(1));
    assert_eq!(d.selected, Some(0));
    assert!(d.answerable());
    assert_eq!(d.esc, EscMeaning::Unknown);
    assert_eq!(dialog(agy::read(&ansi("agy", "permission-command-2-selected"))).selected, Some(1));
    // The same dialog whatever the selection.
    assert_eq!(d.fingerprint(), dialog(agy::read(&text("agy", "permission-command-2-selected"))).fingerprint());
    assert_eq!(answer_steps(&d, 3), vec![AnswerStep::MoveTo(3), AnswerStep::Submit]);
    assert_eq!(arrows_for(&d, 0, 3), vec!["down"; 3]);
    // A command with line breaks: the labels keep them; the subject joins them.
    let m = dialog(agy::read(&text("agy", "permission-command-multiline-no-selected")));
    assert_eq!(m.options.len(), 4);
    assert_eq!(m.selected, Some(3));
    assert_eq!(m.subject, vec!["$ cat > hello.txt <<'EOF' hi EOF".to_owned()]);
    assert!(m.options[1].label.ends_with("<<'EOF'\nhi\nEOF'"), "{:?}", m.options[1].label);
}

#[test]
fn agy_file_permissions() {
    let c = dialog(agy::read(&text("agy", "permission-create")));
    assert_eq!((c.kind, c.title.as_str(), c.question.as_deref()), (DialogKind::Permission, "Create file", Some("Allow creation of this file?")));
    assert_eq!(c.subject, vec!["Destination: /Users/me/work/agy/hello.txt".to_owned()]);
    assert_eq!(labels(&c), vec!["Yes, allow creation", "No, deny creation"]);
    assert_eq!(c.selected, Some(0));
    assert_eq!(dialog(agy::read(&ansi("agy", "permission-create-no-selected"))).selected, Some(1));
    let e = dialog(agy::read(&text("agy", "permission-edit")));
    assert_eq!((e.title.as_str(), e.question.as_deref()), ("Pending edit", Some("Accept this file edit?")));
    assert_eq!(labels(&e), vec!["Yes, accept this change", "No, reject this change"]);
    let r = dialog(agy::read(&text("agy", "permission-edit-reject-selected")));
    assert_eq!(r.selected, Some(1));
    assert_eq!(r.fingerprint(), e.fingerprint());
}

#[test]
fn agy_question() {
    let d = dialog(agy::read(&text("agy", "question")));
    assert_eq!(d.kind, DialogKind::Question);
    assert_eq!(d.question.as_deref(), Some("Which colour do you prefer?"));
    assert_eq!(d.progress.as_deref(), Some("1/1"));
    assert_eq!(labels(&d), vec!["Red", "Green", "Blue", "Write-in..."]);
    assert!(d.options[3].takes_text);
    assert!(d.answerable());
    assert_eq!(dialog(agy::read(&text("agy", "question-green-selected"))).selected, Some(1));
    // Several questions: one form, answered together (tests/ask_forms.rs).
    let two = dialog(agy::read(&Screen::from_text(&fixture("agy", "question").replace("Question 1/1:", "Question 1/2:"))));
    let f2 = two.form.as_ref().expect("a form");
    assert_eq!((two.answer_in_terminal, f2.count, f2.sends), (None, 2, false));
}

#[test]
fn agy_folder_trust() {
    let d = dialog(agy::read(&ansi("agy", "folder-trust")));
    assert_eq!(d.kind, DialogKind::Trust);
    assert_eq!(d.question.as_deref(), Some("Do you trust the contents of this project?"));
    assert_eq!(labels(&d), vec!["Yes, I trust this folder", "No, exit"]);
    assert!(d.options[1].ends_agent && !d.options[0].ends_agent);
    assert_eq!(d.subject, vec!["Folder: /Users/me/work/agy".to_owned()]);
    assert_eq!(d.selected, Some(0));
    assert_eq!(dialog(agy::read(&text("agy", "folder-trust-no-selected"))).selected, Some(1));
}

#[test]
fn agy_transcript_dialog_text_is_not_a_dialog() {
    // A dialog's rows scrolled into the transcript above an input box.
    let d = fixture("agy", "permission-command");
    let rows: Vec<&str> = d.split('\n').collect();
    let hint = rows.iter().rposition(|r| r.contains("↑/↓ Navigate")).unwrap();
    let mut s: Vec<String> = rows[..=hint].iter().map(|r| r.to_string()).collect();
    let rule = "─".repeat(119);
    s.extend([rule.clone(), ">".into(), rule, "? for shortcuts                                    router/codex/gpt-6-luna:low".into()]);
    assert_eq!(agy::read(&Screen::from_text(&s.join("\n"))).word(), "input_empty");
}

#[test]
fn agy_background_task_panel_under_the_box() {
    // Constructed from the shape seen with a background command (1.5.18):
    // a task panel between further rules under the box, the footer naming
    // the tasks.
    let raw = fixture("agy", "idle-empty");
    let mut rows: Vec<String> = raw.split('\n').map(str::to_owned).collect();
    let foot = rows.iter().rposition(|r| !r.trim().is_empty()).unwrap();
    let rule = rows[foot - 1].clone();
    rows[foot] = format!("{:<71}router/codex/gpt-6-luna:low · 1 task(s) · /tasks", "");
    rows.insert(foot, rule.clone());
    rows.insert(foot, "  ● [16:10:31] sleep 20 && touch x.txt running".into());
    let s = Screen::from_text(&rows.join("\n"));
    assert_eq!(agy::read(&s).word(), "input_empty");
    assert_eq!(agy::status_line(&s, &Known::default()), vec![(SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())]);
    let draft = rows.join("\n").replacen("\n>\n", "\n> queued text\n", 1);
    assert_eq!(agy::read(&styled(&draft, &[])).word(), "draft");
}

/// agy 1.5.27 with a `statusLine` command printing "statusline probe" and
/// agy 1.5.26 on a built-in model with an effort (captured in a test
/// session, paths masked). Custom only: that output is the one row under
/// the box, left-aligned. Stacked (`stack_with_default`): agy's footer,
/// then the output. Built-in model: the footer's right is "model · effort".
/// Before: the last row was read, so "statusline probe" became the model,
/// and "Gemini 4 Neon · high" became mode "Gemini 4 Neon", model "high".
/// agy's feedback survey in place of its input box (1.5.26, test sessions;
/// `collision-*`, `survey-*`): a picker, so a message waits (overridable,
/// `menu_open`). With a `statusLine` command that draws a rule as wide as
/// the transcript's separators, the last prompt echo and that rule read as
/// a draft before; without it, unknown. The box before and after the survey
/// reads as before. `0` (Skip) is its dismiss key: a forced send presses
/// it first (a paste would be taken by the survey); agy's other pickers
/// name none.
#[test]
fn agy_feedback_survey_is_a_picker() {
    for (name, word) in [("collision-feedback", "menu"), ("survey-native", "menu"), ("collision-control", "input_empty"), ("survey-typing-after", "draft")] {
        for (how, s) in [("ansi", ansi("agy", name)), ("text", text("agy", name))] {
            let word = if how == "text" && word == "draft" { "input_unreadable" } else { word };
            assert_eq!(agy::read(&s).word(), word, "{name} {how}");
            if word == "menu" {
                assert!(agy::queue(&s).is_empty() && agy::status_line(&s, &Known::default()).is_empty(), "{name} {how}");
                // Its Skip takes it away and changes nothing else.
                assert_eq!(agy::read(&s), ScreenState::Menu { menu: MenuKind::Picker, dismiss: Some("0") }, "{name} {how}");
            }
        }
    }
    assert_eq!(agy::read(&text("agy", "setting-model-open")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
    // A choice row in the transcript above the input box is not the survey.
    let above = fixture("agy", "collision-control").replacen("  Synthetic response complete.", " Rate it:\n [1] Good  [0] Skip", 1);
    assert_eq!(agy::read(&Screen::from_text(&above)).word(), "input_empty");
}

#[test]
fn agy_footer_under_a_status_line_command() {
    let luna = vec![(SettingCategory::Model, "router/codex/gpt-6-luna:medium".to_owned())];
    for (name, word, want) in [
        ("status-custom-idle", "input_empty", vec![]),
        ("status-custom-draft", "draft", vec![]),
        ("status-stacked-idle", "input_empty", luna.clone()),
        ("status-stacked-draft", "draft", luna.clone()),
    ] {
        for (how, s) in [("ansi", ansi("agy", name)), ("text", text("agy", name))] {
            let word = if how == "text" && word == "draft" { "input_unreadable" } else { word };
            assert_eq!(agy::read(&s).word(), word, "{name} {how}");
            assert_eq!(agy::status_line(&s, &Known::default()), want, "{name} {how}");
        }
    }
    for (how, s) in [("ansi", ansi("agy", "idle-native-effort")), ("text", text("agy", "idle-native-effort"))] {
        assert_eq!(agy::read(&s).word(), "input_empty", "{how}");
        assert_eq!(
            agy::status_line(&s, &Known::default()),
            vec![(SettingCategory::Model, "Gemini 4 Neon".to_owned()), (SettingCategory::Effort, "high".to_owned())],
            "{how}"
        );
    }
    // In plan mode (constructed): the mode first, the effort last.
    let plan = fixture("agy", "idle-native-effort").replace("       Gemini 4 Neon · high", "plan · Gemini 4 Neon · high");
    assert_eq!(
        agy::status_line(&Screen::from_text(&plan), &Known::default()),
        vec![
            (SettingCategory::Mode, "plan".to_owned()),
            (SettingCategory::Model, "Gemini 4 Neon".to_owned()),
            (SettingCategory::Effort, "high".to_owned())
        ]
    );
    // A gateway id's ":medium" stays part of the model (no effort).
    assert_eq!(agy::status_line(&text("agy", "status-stacked-idle"), &Known::default()), luna);
}

// ---------------------------------------------------------------------------
// The input box after a draft is deleted in the terminal (v0.0.1 report:
// "has text you haven't sent" stayed). Made-up screens: an empty box with
// the agent's placeholder, the box after deletion, a draft, a multi-line
// draft and a pasted-content placeholder.

const FAINT: &str = "\x1b[2m";
const NORMAL: &str = "\x1b[22m";

fn codex_box(rows: &[&str]) -> Screen {
    let mut s = vec!["\x1b[0m• Earlier answer.".to_owned(), String::new(), String::new()];
    s.extend(rows.iter().map(|r| r.to_string()));
    s.push(String::new());
    // The status line's parts are coloured (observed 0.170, 0.172).
    s.push("  \x1b[38;2;246;226;183mGPT-6-Luna low\x1b[0m · Context 90% left · proj · main".into());
    s.push("  ⇥ for agents · ? for shortcuts".into());
    Screen::from_ansi(&s.join("\n"))
}

#[test]
fn codex_input_box_empty_again_after_a_draft_is_deleted() {
    let word = |rows: &[&str]| codex::read(&codex_box(rows)).word();
    // The placeholder (faint), also with the trailing cells Codex clears.
    assert_eq!(word(&[&format!("\x1b[1m› \x1b[0m{FAINT}Ask Codex to do anything{NORMAL}")]), "input_empty");
    assert_eq!(word(&[&format!("\x1b[1m› \x1b[0m{FAINT}Summarize recent commits{NORMAL}          ")]), "input_empty");
    // Everything deleted, no placeholder drawn.
    assert_eq!(word(&["\x1b[1m›\x1b[0m"]), "input_empty");
    assert_eq!(word(&["\x1b[1m› \x1b[0m   "]), "input_empty");
    // Text typed again.
    assert_eq!(word(&["\x1b[1m› \x1b[0mfix the tests"]), "draft");
    // A multi-line draft, with an empty line in it and a trailing one.
    assert_eq!(word(&["\x1b[1m› \x1b[0mfirst line", "  second line"]), "draft");
    assert_eq!(word(&["\x1b[1m› \x1b[0mfirst line", "", "  third line", ""]), "draft");
    // A draft whose first line is empty.
    assert_eq!(word(&["\x1b[1m› \x1b[0m", "  second line"]), "draft");
    // A pasted block shown as its placeholder is a draft.
    assert_eq!(word(&["\x1b[1m› \x1b[0m[Pasted Content 1834 chars]"]), "draft");
    // Text only: a draft cannot be told from the placeholder; a bare mark is empty.
    let text_only = |rows: &[&str]| {
        let mut s = rows.iter().map(|r| r.to_string()).collect::<Vec<_>>();
        s.extend(["".into(), "  GPT-6-Luna low · Context 90% left".to_owned()]);
        codex::read(&Screen::from_text(&s.join("\n"))).word()
    };
    assert_eq!(text_only(&["› first line", "", "  third line"]), "input_unreadable");
    assert_eq!(text_only(&["›"]), "input_unreadable");
    // A `›` message in the transcript with the answer under it is not the box.
    assert_eq!(text_only(&["› earlier prompt", "", "• The answer.", "", "  more"]), "unknown");
}

fn claude_box(prompt: &[&str]) -> Screen {
    let rule = "─".repeat(60);
    let mut s = vec!["⏺ Earlier answer.".to_owned(), String::new(), rule.clone()];
    s.extend(prompt.iter().map(|r| r.to_string()));
    s.push(rule);
    s.push("  ⏵⏵ auto mode on (shift+tab to cycle)".into());
    Screen::from_ansi(&s.join("\n"))
}

#[test]
fn claude_input_box_empty_again_after_a_draft_is_deleted() {
    let word = |rows: &[&str]| claude::read(&claude_box(rows)).word();
    assert_eq!(word(&["❯ "]), "input_empty");
    // A faint suggestion in the empty box (the cursor cell reversed on its first letter).
    assert_eq!(word(&[&format!("❯ \x1b[7mT\x1b[27m{FAINT}ry \"fix the failing test\"{NORMAL}")]), "input_empty");
    assert_eq!(word(&["❯ fix the tests"]), "draft");
    assert_eq!(word(&["❯ first line", "  second line"]), "draft");
    assert_eq!(word(&["❯ [Pasted text #1 +24 lines]"]), "draft");
}

#[test]
fn claude_prompt_suggestion_is_not_a_draft() {
    // A reported case: the composer turned off with "text you haven't
    // sent" while Claude Code's box showed only its gray suggestion.
    // Made-up text in the suggestion's shape: faint text, the cursor cell
    // reversed (not faint) on its first letter.
    let word = |rows: &[&str]| claude::read(&claude_box(rows)).word();
    let rev = |c: &str| format!("\x1b[7m{c}\x1b[27m");
    // Two characters (before: read as a draft, fewer than three).
    assert_eq!(word(&[&format!("❯\u{a0}{}{FAINT}k{NORMAL}", rev("o"))]), "input_empty");
    // Wrapped over two rows (before: only a one-row box could be empty).
    assert_eq!(
        word(&[&format!("❯\u{a0}{}{FAINT}un the parser tests again and then{NORMAL}", rev("R")), &format!("  {FAINT}list what still fails{NORMAL}")]),
        "input_empty"
    );
    // Typed text, typed text with the rest of a suggestion after it, and a
    // lone reversed character (typed, the cursor moved onto it: no faint
    // cell to tell it from a one-letter suggestion) stay drafts.
    assert_eq!(word(&["❯ ok"]), "draft");
    assert_eq!(word(&[&format!("❯ run the {}{FAINT}arser tests{NORMAL}", rev("p"))]), "draft");
    assert_eq!(word(&[&format!("❯\u{a0}{}", rev("o"))]), "draft");
    assert_eq!(word(&[&format!("❯\u{a0}{}k", rev("o"))]), "draft");
    // Two reversed cells are not the one cursor.
    assert_eq!(word(&[&format!("❯\u{a0}{}{}{FAINT}k{NORMAL}", rev("o"), rev("x"))]), "draft");
    // Typed on the second row under a suggestion-looking first row.
    assert_eq!(word(&[&format!("❯\u{a0}{}{FAINT}k{NORMAL}", rev("o")), "  typed here"]), "draft");
}

#[test]
fn pi_opencode_agy_input_box_after_deletion() {
    // pi: the box between rules; deleted → empty, typed → draft, multi-line → draft.
    let raw = fixture("pi", "draft");
    for (t, want) in [("", "input_empty"), ("   ", "input_empty"), ("line one\nline two", "draft"), ("[paste #1 +30 lines]", "draft")] {
        assert_eq!(pi::read_pi(&Screen::from_text(&raw.replace("my unsent draft", t))).word(), want, "{t:?}");
    }
    // opencode: the gray placeholder is empty, typed text a draft.
    let raw = fixture("opencode", "draft");
    let line = "Use the question tool to ask me which color I prefer, with the options Red, Green and Blue.";
    let ansi_of = |t: &str| Screen::from_ansi(&raw.replace(line, t));
    assert_eq!(opencode::read(&ansi_of("")).word(), "input_empty");
    assert_eq!(opencode::read(&ansi_of("\x1b[38;2;128;128;128mAsk anything... \"Fix a TODO in the codebase\"\x1b[39m")).word(), "input_empty");
    assert_eq!(opencode::read(&ansi_of("fix the tests")).word(), "draft");
    // agy: the box between rules.
    let raw = fixture("agy", "draft");
    for (t, want) in [(">", "input_empty"), (">    ", "input_empty"), ("> line one\n  line two", "draft")] {
        assert_eq!(agy::read(&styled(&raw.replace("> draft text here", t), &[])).word(), want, "{t:?}");
    }
}

// ---------------------------------------------------------------------------
// Every agent's input box is found by its own shape, the lowest match on
// the screen; what is drawn under it (status rows, panels, hints of any
// length) is not read. The `idle-*-below` and `idle-lookalike-above`
// fixtures are written by hand.

/// The fixture with `extra` appended under its last row (one blank row between).
fn with_rows_below(raw: &str, extra: &[String]) -> String {
    let mut s = raw.trim_end_matches('\n').to_owned();
    s.push_str("\n\n");
    s.push_str(&extra.join("\n"));
    s.push('\n');
    s
}

fn panel(n: usize) -> Vec<String> {
    let mut v = vec!["  Background jobs".to_owned()];
    v.extend((1..=n).map(|i| format!("    • job-{i}   running {i}m")));
    v
}

/// `raw` read as text, or as ANSI for an `.ansi` fixture.
fn screen_of(raw: &str, ansi: bool) -> Screen {
    if ansi {
        Screen::from_ansi(raw)
    } else {
        Screen::from_text(raw)
    }
}

#[test]
fn codex_input_box_with_rows_below() {
    // A background-terminals list under the status line and the key hints.
    // Before: unknown (only up to three rows after the blank row were the
    // footer), and no status line.
    let raw = fixture("codex", "idle-panel-below");
    let row = raw.split('\n').position(|l| l == "› Ask Codex to do anything").unwrap();
    assert_eq!(codex::read(&Screen::from_text(&raw)).word(), "input_unreadable");
    assert_eq!(codex::read(&styled(&raw, &[(row, 2)])).word(), "input_empty");
    assert_eq!(codex::read(&styled(&raw.replace("› Ask Codex to do anything", "› run the tests"), &[])).word(), "draft");
    assert_eq!(codex::status_line(&Screen::from_text(&raw), &codex_known()), vec![(SettingCategory::Model, "GPT-6-Luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);
    // A user's message above whose gap is followed by an indented row looks
    // like the box: the lowest one is read (the lookalike holds text).
    let raw = fixture("codex", "idle-lookalike-above");
    let row = raw.split('\n').position(|l| l == "› Ask Codex to do anything").unwrap();
    assert_eq!(codex::read(&styled(&raw, &[(row, 2)])).word(), "input_empty");
    // A message with the next history cell ("• …") after its gap is never
    // the box, however many rows follow.
    let msg = "› fix the parser\n\n• Fixed the parser.\n\n".to_owned() + &panel(9).join("\n");
    assert_eq!(codex::read(&Screen::from_text(&msg)).word(), "unknown");
    // The same panel under every captured box reads as without it.
    for (name, ansi) in [
        ("idle-empty", true),
        ("draft", true),
        ("draft", false),
        ("plan-mode-idle", true),
        ("async-queued", true),
        ("async-queued-47", false),
        ("live172-collapsed", true),
        ("live172-collapsed-draft", true),
        ("live172-collapsed-draft", false),
        ("live172-two-queued", true),
        ("slash-menu", false),
    ] {
        let raw = if ansi { fixture_ansi("codex", name) } else { fixture("codex", name) };
        let (base, with) = (screen_of(&raw, ansi), screen_of(&with_rows_below(&raw, &panel(9)), ansi));
        assert_eq!(codex::read(&with), codex::read(&base), "{name}");
        assert_eq!(codex::status_line(&with, &codex_known()), codex::status_line(&base, &codex_known()), "{name}");
    }
}

#[test]
fn pi_input_box_with_rows_below() {
    // Extension status rows under the footer. Before: unknown (`no_footer`:
    // at most four rows under the lower rule), and no status line.
    let raw = fixture("pi", "idle-widgets-below");
    assert_eq!(pi::read_pi(&Screen::from_text(&raw)).word(), "input_empty");
    let typed = raw.replacen(&format!("{}\n\n", "─".repeat(100)), &format!("{}\nrun the tests\n", "─".repeat(100)), 1);
    assert_eq!(pi::read_pi(&Screen::from_text(&typed)).word(), "draft");
    let k = Known::default();
    assert_eq!(pi::status_line_pi(&Screen::from_text(&raw), &k), vec![(SettingCategory::Model, "codex/gpt-6-luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);
    // A pair of rules with text between in the transcript: the lowest pair is the box.
    // In a text read the quoted pair and the rows between it and the box
    // are pairs too: which one is the box is not certain (unreadable, never
    // empty). Styled, the box's rules have the editor's colour.
    assert_eq!(pi::read_pi(&text("pi", "idle-lookalike-above")).word(), "input_unreadable");
    let blue = fixture("pi", "idle-lookalike-above").replacen(&format!("\n{0}\n\n{0}\n", "─".repeat(100)), &format!("\n\x1b[38;5;4m{0}\x1b[0m\n\n\x1b[38;5;4m{0}\x1b[0m\n", "─".repeat(100)), 1);
    assert_eq!(pi::read_pi(&Screen::from_ansi(&blue)).word(), "input_empty");
    // A shorter rule (another width) under a full-width one is no box.
    let short = format!("{}\nquoted\n{}\n~/work\n", "─".repeat(100), "─".repeat(60));
    assert_eq!(pi::read_pi(&Screen::from_text(&short)).word(), "unknown");
    for (name, ansi) in [("idle-empty", true), ("draft", true), ("draft", false), ("queued-steering", false), ("slash-menu", false), ("model-picker", false), ("effort-picker", false), ("launch-no-models", false)] {
        let raw = if ansi { fixture_ansi("pi", name) } else { fixture("pi", name) };
        let (base, with) = (screen_of(&raw, ansi), screen_of(&with_rows_below(&raw, &panel(9)), ansi));
        assert_eq!(pi::read_pi(&with), pi::read_pi(&base), "{name}");
        assert_eq!(pi::status_line_pi(&with, &k), pi::status_line_pi(&base, &k), "{name}");
    }
}

#[test]
fn omp_input_box_with_rows_below() {
    // A checks and todo panel under the input row (no `❯` row: no menu).
    // Before: a slash menu (anything under the box was one).
    let raw = fixture("omp", "idle-panel-below");
    assert_eq!(pi::read_omp(&Screen::from_text(&raw)).word(), "input_empty");
    assert_eq!(pi::read_omp(&Screen::from_text(&raw.replace("\n╰─\n", "\n╰─ run the tests\n"))).word(), "draft");
    assert_eq!(pi::status_line_omp(&Screen::from_text(&raw), &Known::default()), vec![(SettingCategory::Model, "GPT-6-Luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);
    // A menu right under the box is still a menu.
    let menu = raw.replace("\n╰─\n Checks\n", "\n╰─ /\n❯ ✦  skill:      70 skills\n  ⬢  model        Model\n Checks\n");
    assert_eq!(pi::read_omp(&Screen::from_text(&menu)), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });
    // A status row and an input row quoted at column 0 above: the lowest is the box.
    assert_eq!(pi::read_omp(&text("omp", "idle-lookalike-above")).word(), "input_empty");
    for (name, ansi) in [("idle-empty", true), ("draft", true), ("draft", false), ("plan-mode-idle", true), ("queued", false), ("slash-menu", false)] {
        let raw = if ansi { fixture_ansi("omp", name) } else { fixture("omp", name) };
        let extra: Vec<String> = panel(9).into_iter().map(|r| format!(" {}", r.trim_start())).collect();
        let (base, with) = (screen_of(&raw, ansi), screen_of(&with_rows_below(&raw, &extra), ansi));
        assert_eq!(pi::read_omp(&with), pi::read_omp(&base), "{name}");
        assert_eq!(pi::status_line_omp(&with, &Known::default()), pi::status_line_omp(&base, &Known::default()), "{name}");
    }
}

#[test]
fn opencode_input_box_with_rows_below() {
    // A list of 18 rows under the footer. Before: unknown (the box's bottom
    // was looked for among the last 16 non-blank rows).
    let raw = fixture("opencode", "idle-panel-below");
    assert_eq!(opencode::read(&Screen::from_text(&raw)).word(), "input_empty");
    let typed = raw.replacen("  ┃\n  ┃  Build ·", "  ┃  run the tests\n  ┃  Build ·", 1);
    assert_eq!(opencode::read(&Screen::from_text(&typed)).word(), "draft");
    assert_eq!(opencode::status_line(&Screen::from_text(&raw), &Known::default()), vec![(SettingCategory::Effort, "low".to_owned())]);
    // A box with its bottom row quoted in the transcript above: the lowest is the box.
    assert_eq!(opencode::read(&text("opencode", "idle-lookalike-above")).word(), "input_empty");
    let names = ["idle-empty", "draft", "home", "home-draft", "working", "working-esc-armed", "slash-menu", "effort-picker", "sessions-picker", "sessions-picker-current"];
    for name in names {
        for ansi in [false, true] {
            let raw = if ansi { fixture_ansi("opencode", name) } else { fixture("opencode", name) };
            let (base, with) = (screen_of(&raw, ansi), screen_of(&with_rows_below(&raw, &panel(17)), ansi));
            assert_eq!(opencode::read(&with), opencode::read(&base), "{name}");
            assert_eq!(opencode::status_line(&with, &Known::default()), opencode::status_line(&base, &Known::default()), "{name}");
        }
    }
}

#[test]
fn agy_input_box_with_rows_below() {
    // Ten task rows under the box with no rule of their own, the footer
    // under them. Before: unknown (the box's lower rule had to be within
    // eight rows of the footer).
    let raw = fixture("agy", "idle-tasks-below");
    assert_eq!(agy::read(&Screen::from_text(&raw)).word(), "input_empty");
    assert_eq!(agy::read(&styled(&raw.replacen("\n>\n", "\n> run the tests\n", 1), &[])).word(), "draft");
    assert_eq!(agy::status_line(&Screen::from_text(&raw), &Known::default()), vec![(SettingCategory::Model, "router/codex/gpt-6-luna:low".to_owned())]);
    // A full-width pair with a prompt row quoted in the transcript: the lowest is the box.
    assert_eq!(agy::read(&text("agy", "idle-lookalike-above")).word(), "input_empty");
    // The rows put between the box and the footer of every captured box.
    let names = ["idle-empty", "draft", "working", "after-esc", "idle-plan-mode", "queued", "queued-tasks", "queued-two", "queued-two-sending", "queued-sending", "queued-two-taken-back", "queued-cleared"];
    for name in names {
        let raw = fixture("agy", name);
        let rows: Vec<&str> = raw.trim_end_matches('\n').split('\n').collect();
        let (head, foot) = rows.split_at(rows.len() - 1);
        let mut v: Vec<String> = head.iter().map(|r| r.to_string()).collect();
        v.extend((1..=10).map(|i| format!("  ● [10:{i:02}:00] job-{i} running")));
        v.push(foot[0].to_owned());
        let (base, with) = (Screen::from_text(&raw), Screen::from_text(&v.join("\n")));
        assert_eq!(agy::read(&with), agy::read(&base), "{name}");
        assert_eq!(agy::queue(&with), agy::queue(&base), "{name}");
        assert_eq!(agy::status_line(&with, &Known::default()), agy::status_line(&base, &Known::default()), "{name}");
    }
}

#[test]
fn boxes_in_the_transcript_above_the_input_box() {
    // Captured in test sessions (Codex 0.172, pi 1.6.1, omp 19.4.8,
    // opencode 2.4.2, agy 1.5.25; text masked): a box drawn in the
    // transcript above the input box (Codex: with `›` rows in it and in the
    // user's messages around it; opencode: a finished turn's model row too).
    // The input box under it is read.
    let k = Known { models: vec!["codex/gpt-6-luna".into()], efforts: vec![] };
    let model = |m: &str| (SettingCategory::Model, m.to_owned());
    let effort = |e: &str| (SettingCategory::Effort, e.to_owned());
    assert_eq!(codex::read(&ansi("codex", "transcript-box")).word(), "input_empty");
    assert_eq!(codex::read(&text("codex", "transcript-box")).word(), "input_unreadable");
    assert_eq!(codex::status_line(&ansi("codex", "transcript-box"), &k), vec![model("codex/gpt-6-luna"), effort("low")]);
    for s in [ansi("pi", "transcript-box"), text("pi", "transcript-box")] {
        assert_eq!(pi::read_pi(&s).word(), "input_empty");
        assert_eq!(pi::status_line_pi(&s, &k), vec![model("codex/gpt-6-luna"), effort("low")]);
    }
    for s in [ansi("omp", "transcript-box"), text("omp", "transcript-box")] {
        assert_eq!(pi::read_omp(&s).word(), "input_empty");
        assert_eq!(pi::status_line_omp(&s, &k), vec![model("GPT-6-Luna"), effort("low")]);
    }
    for s in [ansi("opencode", "transcript-box"), text("opencode", "transcript-box")] {
        assert_eq!(opencode::read(&s).word(), "input_empty");
    }
    for s in [ansi("agy", "transcript-box"), text("agy", "transcript-box")] {
        assert_eq!(agy::read(&s).word(), "input_empty");
        assert_eq!(agy::status_line(&s, &k), vec![model("router/codex/gpt-6-luna:low")]);
    }
}

/// Observed in test sessions (Codex 0.170, pi 1.6.1, omp 19.4.8, opencode
/// 2.4.2, agy 1.5.26; text masked): screens the readers misread, each
/// failing before. A box whose content cannot be read with certainty is
/// `Unreadable` (delivery refuses), never empty.
#[test]
fn observed_drafts_and_boxes_never_read_as_empty_or_misplaced() {
    // Codex: `›` alone, two blank rows, the draft, a blank row, the status
    // line (Shift+Enter twice, then typing). Before: empty.
    for s in [ansi("codex", "draft-leading-gap"), text("codex", "draft-leading-gap")] {
        assert_eq!(codex::read(&s).word(), "input_unreadable");
    }
    // A bare mark with one blank row and the coloured status line under it
    // is empty; with the status line drawn plain (a text read too) it is not certain.
    let raw = fixture_ansi("codex", "draft-leading-gap");
    let rows: Vec<&str> = raw.split('\n').collect();
    let at = rows.iter().position(|r| r.contains("xxx xxxx xxxxxxxxx")).unwrap();
    let mut cut: Vec<&str> = rows.clone();
    cut.drain(at - 2..=at);
    assert_eq!(codex::read(&Screen::from_ansi(&cut.join("\n"))).word(), "input_empty");
    // The transcript's echo of a message has its `›` faint: without the box
    // under it a styled read finds no box (a text read cannot tell).
    let raw = fixture_ansi("codex", "echo-indented-paragraph");
    let rows: Vec<&str> = raw.split('\n').collect();
    let box_row = rows.iter().rposition(|r| r.contains("Ask Codex to do anything")).unwrap();
    assert_eq!(codex::read(&Screen::from_ansi(&raw)).word(), "input_empty");
    let mut no_box: Vec<&str> = rows[..box_row].to_vec();
    no_box.extend_from_slice(&rows[box_row + 1..]);
    assert_eq!(codex::read(&Screen::from_ansi(&no_box.join("\n"))).word(), "unknown");
    // Every status item on: the status line wraps over three rows at 40 columns.
    let k = Known { models: vec!["codex/gpt-6-luna".into()], efforts: vec![] };
    let s = ansi("codex", "statusline-wrapped-40");
    assert_eq!(codex::read(&s).word(), "input_empty");
    assert_eq!(codex::status_line(&s, &k), vec![(SettingCategory::Model, "codex/gpt-6-luna".to_owned()), (SettingCategory::Effort, "low".to_owned())]);

    // omp: a draft whose first line is empty goes on under `╰─`. Before: empty.
    for s in [ansi("omp", "multiline-leading-newline"), text("omp", "multiline-leading-newline")] {
        assert_eq!(pi::read_omp(&s).word(), "draft");
    }
    // The `@` file menu under the box (its category strip first, `❯` on the selected file).
    assert_eq!(pi::read_omp(&ansi("omp", "at-completion")), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None });

    // pi: an extension's widget draws a rule of its own under the editor.
    // Styled, the editor's rules have their colour: the box is found
    // (before: the widget's row read as a draft). A text read cannot tell
    // which pair is the box.
    assert_eq!(pi::read_pi(&ansi("pi", "widget-with-rule")).word(), "input_empty");
    let blank_widget = fixture("pi", "widget-with-rule").replace("Widget line one", "");
    assert_eq!(pi::read_pi(&Screen::from_text(&blank_widget)).word(), "input_unreadable");

    // opencode: the home at 60 columns (the box at the margin). Before: a session's box.
    for s in [ansi("opencode", "home-60"), text("opencode", "home-60")] {
        assert_eq!(opencode::read(&s), ScreenState::NoSession { view: "home" });
    }
    // The Status panel over the transcript takes the keys. Before: the box under it.
    for s in [ansi("opencode", "status-panel"), text("opencode", "status-panel")] {
        assert_eq!(opencode::read(&s), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
    }
    assert_eq!(opencode::read(&ansi("opencode", "command-picker")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });

    // agy: eleven background tasks (five shown, "↓ 6 more", a closing rule)
    // under the box; `/tasks` is a picker.
    for s in [ansi("agy", "tasks-inline-tall"), text("agy", "tasks-inline-tall")] {
        assert_eq!(agy::read(&s).word(), "input_empty");
    }
    assert_eq!(agy::read(&ansi("agy", "tasks-panel")), ScreenState::Menu { menu: MenuKind::Picker, dismiss: None });
}

// ---------------------------------------------------------------------------
// Codex 0.174: the input box between two full-width gray rules, the status
// rows right under the lower one (captured in test sessions, 120, 60 and
// 40 columns; text masked). Read by the shared finder
// (`screen::composer`). Each failed before: no box was found
// (`no_input_box`), or a menu or part of a draft was taken for the box.

fn v174(name: &str) -> [Screen; 2] {
    let name = format!("v174-{name}");
    [ansi("codex", &name), text("codex", &name)]
}

/// A styled read and a text read of a 0.174 capture: `styled` and
/// `input_unreadable` (a text read cannot tell the faint placeholder from typed text).
fn v174_input(name: &str, styled: &str) {
    let [a, t] = v174(name);
    assert_eq!(codex::read(&a).word(), styled, "{name} styled");
    assert_eq!(codex::read(&t).word(), "input_unreadable", "{name} text");
    let input = |w: &str| match w {
        "input_empty" => InputBox::Empty,
        "draft" => InputBox::Draft,
        _ => InputBox::Unreadable,
    };
    assert_eq!(codex::launch(&a), yahui_agents::launch::LaunchScreen::Ready { input: Some(input(styled)), dismiss: None }, "{name} styled launch");
    assert_eq!(codex::launch(&t), yahui_agents::launch::LaunchScreen::Ready { input: Some(InputBox::Unreadable), dismiss: None }, "{name} text launch");
}

#[test]
fn codex_174_idle_and_draft_at_every_width() {
    for name in ["idle-120", "idle-60", "idle-40", "extended-idle-40"] {
        v174_input(name, "input_empty");
    }
    for name in ["draft-120", "draft-60", "draft-40", "extended-draft-40", "wrap"] {
        v174_input(name, "draft");
    }
}

#[test]
fn codex_174_startup_composer_is_starting() {
    // Only "? for shortcuts" right under the lower rule: the app server is
    // still starting. The ready box has its status row there.
    for s in v174("startup") {
        assert_eq!(codex::launch(&s), yahui_agents::launch::LaunchScreen::Starting);
    }
    let [a, t] = v174("startup");
    assert_eq!((codex::read(&a).word(), codex::read(&t).word()), ("input_empty", "input_unreadable"));
    assert!(!matches!(codex::launch(&v174("idle-120")[0]), yahui_agents::launch::LaunchScreen::Starting));
}

#[test]
fn codex_174_draft_with_a_blank_line_is_read_whole() {
    v174_input("multiline-blank", "draft");
    // The draft's first paragraph drawn faint, its last plain: only a read
    // of the whole box (down to the lower rule) finds the typed text.
    let raw = fixture_ansi("codex", "v174-multiline-blank");
    let first = "\x1b[1m›\x1b[0m xxxxxxx xxxxx\n  xxxxxx xxxxxxx xxxx\n";
    assert!(raw.contains(first));
    let faint_first = raw.replacen(first, "\x1b[1m›\x1b[0m \x1b[2mxxxxxxx xxxxx\x1b[0m\n  \x1b[2mxxxxxx xxxxxxx xxxx\x1b[0m\n", 1);
    assert_eq!(codex::read(&Screen::from_ansi(&faint_first)).word(), "draft");
}

#[test]
fn codex_174_working_with_a_draft_or_a_queued_message() {
    v174_input("working", "input_empty");
    v174_input("working-draft", "draft");
    v174_input("working-queued", "input_empty");
    // Messages held for the next tool call above the box, earlier messages
    // echoed in the transcript.
    v174_input("transcript-working", "input_empty");
}

#[test]
fn codex_174_live_box_below_old_echoes() {
    // The transcript's echoes are `›` at column 0 too (faint, on a tinted
    // background); the lowest `›` between the rules is the box.
    v174_input("transcript-idle", "input_empty");
}

#[test]
fn codex_174_menus_over_the_box() {
    // The slash menu and the `@` Mentions list above the upper rule (each
    // with a `›` on its selected row): menus, not drafts.
    for name in ["slash", "at"] {
        for s in v174(name) {
            assert_eq!(codex::read(&s), ScreenState::Menu { menu: MenuKind::Slash, dismiss: None }, "{name}");
            assert_eq!(codex::launch(&s), yahui_agents::launch::LaunchScreen::Ready { input: None, dismiss: None }, "{name}");
        }
    }
}

#[test]
fn codex_174_async_question_above_the_upper_rule() {
    let [a, t] = v174("async-queued");
    for (s, below) in [(a, InputBox::Empty), (t, InputBox::Unreadable)] {
        let d = dialog(codex::read(&s));
        assert_eq!(d.kind, DialogKind::Question);
        assert_eq!((d.progress.as_deref(), d.opens_with, d.answer_in_terminal), (Some("1 question"), Some("shift+left"), None));
        assert_eq!(d.input_below, Some(below));
    }
}

#[test]
fn codex_174_status_rows_under_the_lower_rule() {
    let want = vec![(SettingCategory::Model, "GPT-6-Luna".to_owned()), (SettingCategory::Effort, "low".to_owned())];
    // One row; wrapped over three rows at 40 columns, with or without the key hints under it.
    for name in ["idle-120", "draft-60", "extended-idle-40", "extended-draft-40"] {
        for s in v174(name) {
            assert_eq!(codex::status_line(&s, &codex_known()), want, "{name}");
        }
    }
}

// ---------------------------------------------------------------------------
// Dialogs, pickers, menus and startup screens are found anywhere on the live
// screen, never in a window of rows at its bottom: what an agent draws under
// them (notices, status rows, panels, lists of background work) is not read,
// and a key hint row above the input box is the transcript's. The rows put
// under the captures and the `*-below` / `*-stacked` fixtures are written by
// hand.

/// The captures of `name`: its text one, and its ANSI one when there is one.
fn captures(agent: &str, name: &str) -> Vec<(String, bool)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent);
    let mut v = Vec::new();
    if dir.join(format!("{name}.txt")).exists() {
        v.push((fixture(agent, name), false));
    }
    if dir.join(format!("{name}.ansi")).exists() {
        v.push((fixture_ansi(agent, name), true));
    }
    assert!(!v.is_empty(), "{agent}/{name}");
    v
}

/// Every capture of `names` reads the same through `read` with `extra` put
/// under its last row (one blank row between), and not as `unknown`
/// (checked by `known`).
fn same_with_rows_below<T: PartialEq + std::fmt::Debug>(agent: &str, names: &[&str], extra: &[String], read: impl Fn(&Screen) -> T, known: impl Fn(&T) -> bool) {
    for name in names {
        for (raw, ansi) in captures(agent, name) {
            let (base, with) = (read(&screen_of(&raw, ansi)), read(&screen_of(&with_rows_below(&raw, extra), ansi)));
            assert!(known(&base), "{agent}/{name} (ansi: {ansi}): {base:?}");
            assert_eq!(with, base, "{agent}/{name} (ansi: {ansi})");
        }
    }
}

fn read_known(s: &ScreenState) -> bool {
    s.word() != "unknown"
}

fn launch_known(s: &yahui_agents::launch::LaunchScreen) -> bool {
    !matches!(s, yahui_agents::launch::LaunchScreen::Unknown { .. })
}

/// `top` above `bottom`, one blank row between: a dialog's rows the
/// transcript keeps or quotes above the input box.
fn above(top: &str, bottom: &str) -> Screen {
    Screen::from_text(&format!("{}\n\n{}", top.trim_end_matches('\n'), bottom))
}

#[test]
fn codex_dialogs_and_pickers_with_rows_below() {
    // A notice and the background terminals panel under the approval's key
    // hint row. Before: unknown (the hint row had to be within the last
    // three rows, at most one row under it).
    let base = codex::read(&text("codex", "permission-shell"));
    assert_eq!(codex::read(&text("codex", "permission-shell-notices-below")), base);
    let names = ["permission-shell", "permission-edit", "plan-approval", "question", "question-62", "form-q3-1", "form-q3-1-notes", "form-q3-2-none-noted", "live172-editor", "live172-editor-1of2", "model-picker", "effort-picker"];
    same_with_rows_below("codex", &names, &panel(9), codex::read, read_known);
    // A trust prompt or the hook prompt is drawn alone under the transcript,
    // its legend the screen's last row (every capture): with rows under
    // the legend it is not read as one, and nothing is answered by keys.
    // Before: read the same.
    let alone = ["folder-trust", "v177-folder-trust", "v177-hooks-prompt", "v177-hooks-prompt-w40"];
    for name in alone {
        for (raw, ansi) in captures("codex", name) {
            assert_eq!(codex::read(&screen_of(&raw, ansi)).dialog().map(|d| d.kind), Some(DialogKind::Trust), "{name} (ansi: {ansi})");
            let with = codex::read(&screen_of(&with_rows_below(&raw, &panel(9)), ansi));
            assert!(with.dialog().is_none_or(|d| d.kind != DialogKind::Trust && !d.answerable()), "{name} (ansi: {ansi}): {with:?}");
        }
    }
    // Startup: the update menu and the sign-in choice; the folder trust and
    // the hook prompt with rows under them are answered in the terminal.
    same_with_rows_below("codex", &["launch-update", "launch-signed-out"], &panel(17), codex::launch, launch_known);
    for name in ["v177-folder-trust", "v177-hooks-prompt"] {
        let s = Screen::from_ansi(&with_rows_below(&fixture_ansi("codex", name), &panel(17)));
        assert!(matches!(codex::launch(&s), yahui_agents::launch::LaunchScreen::Unknown { .. }), "{name}");
    }
    // The approval's rows above the input box are the transcript's.
    let box_ = fixture("codex", "v174-idle-120");
    let want = codex::read(&Screen::from_text(&box_));
    assert_eq!(codex::read(&above(&fixture("codex", "permission-shell"), &box_)), want);
    assert_eq!(codex::read(&above(&fixture("codex", "folder-trust"), &box_)), want);
}

#[test]
fn agy_dialogs_and_pickers_with_rows_below() {
    // A `statusLine` command's output of three rows stacked under the
    // footer. Before: unknown (the hint row had to be within three rows
    // above the last one).
    assert_eq!(agy::read(&text("agy", "permission-command-status-stacked")), agy::read(&text("agy", "permission-command")));
    let status: Vec<String> = ["build ok · 2 tasks running", "branch main · 3 files changed", "session demo · 41% context", "probe 1", "probe 2", "probe 3"].map(str::to_owned).to_vec();
    let names = [
        "permission-command",
        "permission-create",
        "permission-edit",
        "question",
        "form-mq-q1",
        "form-mq-q2-writein-open",
        "form-one-single-writein-typed",
        "folder-trust",
        "config-picker",
        "model-picker",
        "resume-picker",
        "slash-menu",
        "survey-native",
        "setting-model-open",
        "setting-effort-open",
    ];
    same_with_rows_below("agy", &names, &status, agy::read, read_known);
    same_with_rows_below("agy", &["setting-model-open", "setting-model-search"], &status, setting::agy_model_picker, Option::is_some);
    // Startup: the folder trust, the sign-in page.
    same_with_rows_below("agy", &["folder-trust", "launch-signed-out"], &panel(17), agy::launch, launch_known);
    // A dialog's rows above the input box are the transcript's.
    let box_ = fixture("agy", "idle-empty");
    let want = agy::read(&Screen::from_text(&box_));
    assert_eq!(agy::read(&above(&fixture("agy", "permission-command"), &box_)), want);
}

#[test]
fn opencode_dialogs_with_rows_below() {
    // Before: unknown (the dialog's last bar row had to be within the last
    // four rows).
    let names = ["permission-shell", "question", "form-one", "form-one-editor", "form-q3-t1", "form-q3-t2-editor"];
    same_with_rows_below("opencode", &names, &panel(5), opencode::read, read_known);
    // The review page (read styled only).
    let raw = fixture_ansi("opencode", "form-q3-review");
    let base = opencode::read(&Screen::from_ansi(&raw));
    assert_eq!(base.word(), "dialog");
    assert_eq!(opencode::read(&Screen::from_ansi(&with_rows_below(&raw, &panel(5)))), base);
}

#[test]
fn omp_dialogs_and_views_with_rows_below() {
    // Before: unknown (a dialog box had to end on the last row, the rewind
    // view's hint within the last three).
    let extra: Vec<String> = panel(5).into_iter().map(|r| format!(" {}", r.trim_start())).collect();
    let names = ["question", "plan-approval", "form-f1", "form-f1-other-typed", "double-esc-rewind"];
    same_with_rows_below("omp", &names, &extra, pi::read_omp, read_known);
    // Startup: the setup wizard (before: within 40 rows of the bottom).
    same_with_rows_below("omp", &["launch-signin", "launch-theme"], &panel(41), pi::launch_omp, launch_known);
    // The 19.4.9 form above the input box is still read.
    for name in ["ask-above-input", "ask-above-season"] {
        assert_eq!(pi::read_omp(&text("omp", name)).word(), "dialog", "{name}");
    }
}

#[test]
fn pi_trust_with_rows_below() {
    // Before: not the trust prompt (at most four rows under its options).
    same_with_rows_below("pi", &["launch-trust"], &panel(5), pi::launch_pi, launch_known);
    let base = pi::launch_pi(&text("pi", "launch-trust"));
    assert!(matches!(base, yahui_agents::launch::LaunchScreen::Ask(_)), "{base:?}");
}

#[test]
fn claude_dialogs_and_pickers_with_the_background_agents_list_below() {
    // The background agents list (as under the input box in
    // `idle-agents-below`) under a permission dialog. Before: unknown (the
    // hint row had to be the last row).
    assert_eq!(claude::read(&text("claude", "permission-bash-agents-below")), claude::read(&text("claude", "permission-bash")));
    let list: Vec<String> = ["  ⏺ main", "  ◯ general-purpose  Rea…  21m 7s · ↓ 120.4k tokens", "  ◯ general-purpose  Fix…  9m 42s · ↓ 88.1k tokens", "  ◯ Explore  Fin…  3m 15s · ↓ 31.0k tokens", "  ↓ 1 more"]
        .map(str::to_owned)
        .to_vec();
    let names = [
        "permission-bash",
        "permission-edit",
        "plan-approval",
        "question-single",
        "question-multi",
        "question-with-rule-below",
        "ask-fruit",
        "ask-agent",
        "ask-narrow-wrapped",
        "ask-review",
        "ask-day-food-review",
        "ask346-day",
        "ask346-review",
        "ask346-tea-on-write-in-w28",
        "folder-trust",
        "usage-limit-menu",
        "setting-model-confirm",
        "model-picker",
        "effort-picker",
    ];
    same_with_rows_below("claude", &names, &list, claude::read, read_known);
    same_with_rows_below("claude", &["setting-model-current", "setting-model-terra", "setting-model-wide-first"], &list, setting::claude_model_picker, Option::is_some);
    same_with_rows_below("claude", &["effort-picker", "setting-effort-high"], &list, setting::claude_effort_picker, Option::is_some);
    // Startup: the trust, the bypass warning, sign-in, the security notes.
    same_with_rows_below("claude", &["folder-trust", "launch-bypass", "launch-signed-out", "launch-security-notes"], &panel(17), claude::launch, launch_known);
    // A dialog's rows above the input box are the transcript's.
    let box_ = fixture("claude", "idle-empty");
    let want = claude::read(&Screen::from_text(&box_));
    assert_eq!(claude::read(&above(&fixture("claude", "permission-bash"), &box_)), want);
    assert_eq!(claude::read(&above(&fixture("claude", "ask-review"), &box_)), want);
}
