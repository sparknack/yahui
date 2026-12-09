//! Claude Code's AskUserQuestion matched against the session record: the
//! open call is found by its id in the current turn, however many records
//! follow it, and the form on the screen is matched to it by its structure
//! (the tab names, the page's options and kind), the question's text only
//! supporting it: a layout border, a wrap or a truncation of the text does
//! not stop a form that matches one call; a form that matches several, or
//! one whose text says otherwise, is answered in the terminal.
//!
//! The screens `tests/fixtures/screens/claude/ask-long-bordered`,
//! `ask-pipe-text`, `ask-tests-ticked`, `ask-review-bordered` (119
//! columns), `ask-narrow-wrapped` (50) and `ask-narrow-truncated` (34) are
//! hand-written in the shape Claude Code 2.1.332 draws (observed): every
//! row of a long question after a `│ ` rail at column 0, wrapped at word
//! boundaries; on the review a long question after ` │ ● ` and ` │   `, its
//! answer without the rail; at 50 and 34 columns the hint row wrapped over
//! two rows, at 34 the tab names cut (`S…`).

use serde_json::{json, Value};
use std::path::Path;
use yahui_agents::screen::pages::{self, FormWalk};
use yahui_agents::screen::{claude, Dialog, Move, Screen, ScreenState, Walk};
use yahui_agents::{read_all, Follower};
use yahui_protocol::agent::{AnswerItem, NotSentReason, OptionId, Question, QuestionId, QuestionOption};

const AT: &str = "2026-01-01T00:00:00.000Z";

fn read(name: &str) -> Dialog {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/claude").join(format!("{name}.txt"));
    match claude::read(&Screen::from_text(&std::fs::read_to_string(&p).unwrap())) {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("{name}: not a dialog: {other:?}"),
    }
}

const LONG: &str = "Which parts of the storage layer should the first migration pass cover, given that the index files and the log segments are written by different services, the log segments are much larger than the index files, and the writer keeps appending to the newest segment while older ones move to the new layout?";
const PIPE: &str = "Should the filter keep the shell form a | b, or the drawn form a │ b, when the rule spans more than one line and the rail at the start of a row looks like the operator?";

/// A question as the tool call's input gives it: (header, text, multi, options).
type Q = (&'static str, &'static str, bool, &'static [(&'static str, &'static str)]);

const PARTS: &[(&str, &str)] = &[("Index files", "Small, written by the indexer"), ("Log segments", "Large, written by the writer")];
const SYNTAX: Q = ("Syntax", PIPE, false, &[("Shell form", "a | b"), ("Drawn form", "a │ b")]);
const TESTS: Q = ("Tests", "Which tests should run before the switch?", true, &[("Unit", "Fast"), ("Smoke", "One run of each command"), ("End to end", "Slow")]);

/// The 119-column form.
fn three() -> Vec<Q> {
    vec![("Scope", LONG, false, PARTS), SYNTAX, TESTS]
}

/// The narrow form (50 and 34 columns).
fn narrow() -> Vec<Q> {
    vec![
        ("Scope", LONG, false, &[("Index files", "Small, by the indexer"), ("Log segments", "Large, by the writer")]),
        ("Sequence", "Which order?", false, &[("Readers first", "Then writers"), ("Writers first", "Then readers")]),
        ("Checks", "Which checks?", true, &[("Unit", "Fast"), ("End to end", "Slow")]),
    ]
}

fn input(qs: &[Q]) -> Value {
    json!({"questions": qs.iter().map(|(h, t, m, o)| json!({"question": t, "header": h, "multiSelect": m,
        "options": o.iter().map(|(l, d)| json!({"label": l, "description": d})).collect::<Vec<_>>()})).collect::<Vec<_>>()})
}

/// The record's questions as the Claude Code reader takes them.
fn questions(qs: &[Q]) -> Vec<Question> {
    qs.iter()
        .enumerate()
        .map(|(i, (h, t, m, o))| Question {
            id: QuestionId::from(format!("q{i}")),
            text: (*t).to_owned(),
            header: Some((*h).to_owned()),
            options: o
                .iter()
                .enumerate()
                .map(|(j, (l, d))| QuestionOption { id: OptionId::from(format!("q{i}o{j}")), label: (*l).to_owned(), description: Some((*d).to_owned()), preview: None })
                .collect(),
            multi_select: Some(*m),
            allows_text: Some(true),
            secret: None,
            value_type: None,
            required: None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Records.

fn cc(uuid: &str, parent: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
        "timestamp": AT, "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn prompt(uuid: &str, parent: Option<&str>, text: &str) -> Value {
    cc(uuid, parent, json!({"type":"user","origin":{"kind":"human"},"permissionMode":"default","message":{"role":"user","content": text}}))
}

fn call(uuid: &str, parent: &str, msg: &str, id: &str, name: &str, input: Value) -> Value {
    cc(uuid, Some(parent), json!({"type":"assistant","message":{"id": msg,"model":"x","role":"assistant","stop_reason":"tool_use",
        "content":[{"type":"tool_use","id": id,"name": name,"input": input}]}}))
}

fn result(uuid: &str, parent: &str, id: &str, text: &str, is_error: bool, tur: Value) -> Value {
    cc(uuid, Some(parent), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id": id,"content": text,"is_error": is_error}]},
        "toolUseResult": tur}))
}

fn follow(recs: &[Value]) -> (tempfile::TempDir, Follower) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, recs.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    let f = read_all(&path, yahui_agents::claude::factory).unwrap();
    (dir, f)
}

/// A turn that asks `qs` (`toolu_ask`) and, in the same message, runs
/// `more` other calls that end while the question waits (each a call and
/// its result: two records).
fn asking(qs: &[Q], more: usize) -> Vec<Value> {
    let mut recs = vec![prompt("u1", None, "Plan the storage migration with me."), call("a0", "u1", "m1", "toolu_ask", "AskUserQuestion", input(qs))];
    let mut parent = "a0".to_owned();
    for k in 0..more {
        let (c, r, id) = (format!("c{k}"), format!("r{k}"), format!("toolu_read{k}"));
        recs.push(call(&c, &parent, "m1", &id, "Read", json!({"file_path": format!("/w/src/part{k}.rs")})));
        recs.push(result(&r, &c, &id, "fn main() {}", false, json!({"type":"text","file":{"filePath": format!("/w/src/part{k}.rs"),"content":"fn main() {}","numLines":1,"startLine":1,"totalLines":1}})));
        parent = r;
    }
    recs
}

fn answered(qs: &[Q]) -> Value {
    let answers: serde_json::Map<String, Value> = qs.iter().map(|(_, t, _, o)| ((*t).to_owned(), json!(o[0].0))).collect();
    json!({"questions": input(qs)["questions"], "answers": answers, "annotations": {}})
}

// ---------------------------------------------------------------------------
// The reader.

#[test]
fn a_long_questions_layout_border_is_not_its_text() {
    let d = read("ask-long-bordered");
    assert_eq!(d.question.as_deref(), Some(LONG));
    let p = d.pages.as_ref().unwrap();
    assert_eq!(p.names, ["Scope", "Syntax", "Tests"]);
    // A `|` or `│` inside the text stays.
    let d = read("ask-pipe-text");
    assert_eq!(d.question.as_deref(), Some(PIPE));
    assert_eq!(d.options[1].description.as_deref(), Some("a │ b"));
    // Narrow panes wrap it at words.
    assert_eq!(read("ask-narrow-wrapped").question.as_deref(), Some(LONG));
    let d = read("ask-narrow-truncated");
    assert_eq!(d.question.as_deref(), Some(LONG));
    assert_eq!(d.pages.as_ref().unwrap().names, ["Scope", "S…", "C…"]);
}

#[test]
fn a_hint_row_wrapped_in_a_narrow_pane_ends_one_question_form() {
    // Fails before the fix: only the last row was read as the hint, and
    // "to cancel" is none (no dialog, `no_input_box`).
    for name in ["ask-narrow-wrapped", "ask-narrow-truncated"] {
        let d = read(name);
        assert_eq!((d.kind, d.selected, d.answer_in_terminal), (yahui_agents::screen::DialogKind::Question, Some(0), None), "{name}");
        assert_eq!(d.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Index files", "Log segments", "Type something.", "Chat about this"], "{name}");
        let (_d, f) = follow(&asking(&narrow(), 0));
        let m = pages::matched_call(&d, f.projection()).unwrap();
        assert_eq!((m.call_id.as_str(), m.questions.clone()), ("toolu_ask", questions(&narrow())), "{name}");
    }
}

#[test]
fn a_bordered_review_lists_every_question_and_answer() {
    // Fails before the fix: the rail before `●` hid the question, and the
    // review read no rows.
    let d = read("ask-review-bordered");
    let p = d.pages.as_ref().unwrap();
    assert!(p.on_review);
    let rows: Vec<(&str, &str)> = p.review.iter().map(|r| (r.question.as_str(), r.answer.as_str())).collect();
    assert_eq!(rows, [(LONG, "Index files"), (PIPE, "Shell form"), ("Which tests should run before the switch?", "Unit, Smoke")]);
    assert_eq!(pages::offer(&d, &questions(&three())), Ok(()));
}

// ---------------------------------------------------------------------------
// The offer: structure first, text as support.

#[test]
fn a_long_bordered_question_is_offered() {
    // Fails before the fix: the border stayed in the text, which then
    // differed from the record's (`question_not_in_record`).
    assert_eq!(pages::offer(&read("ask-long-bordered"), &questions(&three())), Ok(()));
}

#[test]
fn text_that_holds_a_pipe_is_offered() {
    assert_eq!(pages::offer(&read("ask-pipe-text"), &questions(&three())), Ok(()));
}

#[test]
fn a_wrapped_question_in_a_narrow_pane_is_offered() {
    assert_eq!(pages::offer(&read("ask-narrow-wrapped"), &questions(&narrow())), Ok(()));
    // Cut tab names (`S…`) fit the record's.
    assert_eq!(pages::offer(&read("ask-narrow-truncated"), &questions(&narrow())), Ok(()));
    // The text says another question: not this one, whatever the structure.
    let mut other = narrow();
    other[0].1 = "Which services should be stopped during the migration?";
    assert_eq!(pages::offer(&read("ask-narrow-wrapped"), &questions(&other)), Err("question_not_in_record"));
    assert_eq!(pages::offer(&read("ask-narrow-truncated"), &questions(&other)), Err("question_not_in_record"));
}

/// A question whose text the form cuts with `…` (not observed: 2.1.332
/// wraps a long question at every width tried, 34 columns included).
fn cut_question() -> Dialog {
    let mut d = read("ask-narrow-wrapped");
    d.question = Some("Which parts of the storage layer should the fi…".into());
    d
}

#[test]
fn a_cut_question_is_offered_unless_it_fits_two_pages() {
    assert_eq!(pages::offer(&cut_question(), &questions(&narrow())), Ok(()));
    let mut other = narrow();
    other[0].1 = "Which services should be stopped during the migration?";
    assert_eq!(pages::offer(&cut_question(), &questions(&other)), Err("question_not_in_record"));
    // Both pages have the same options and texts the cut cannot tell apart.
    let mut two = narrow();
    two[0].1 = "Which parts of the storage layer should the first pass cover?";
    two[1] = ("Sequence", "Which parts of the storage layer should the fifth pass cover?", false, two[0].3);
    assert_eq!(pages::offer(&cut_question(), &questions(&two)), Err("question_not_in_record"));
}

// ---------------------------------------------------------------------------
// The open call in the record.

#[test]
fn the_open_call_is_found_however_many_records_follow_it() {
    // Fails before the fix: only the last 40 records were looked at.
    let (_d, f) = follow(&asking(&three(), 45));
    assert_eq!(pages::asked_questions(f.projection()), Some(questions(&three())));
}

#[test]
fn the_form_is_matched_to_its_call() {
    let (_d, f) = follow(&asking(&three(), 45));
    let m = pages::matched_call(&read("ask-long-bordered"), f.projection()).unwrap();
    assert_eq!((m.call_id.as_str(), m.questions.clone()), ("toolu_ask", questions(&three())));
    assert_eq!(f.projection().item(&m.item).map(|it| it.id.clone()), Some(m.item.clone()));
}

#[test]
fn an_answered_or_cancelled_call_is_not_open() {
    let mut recs = asking(&three(), 0);
    recs.push(result("rq", "a0", "toolu_ask", "User has answered your questions", false, answered(&three())));
    let (_d, f) = follow(&recs);
    assert_eq!(pages::matched_call(&read("ask-long-bordered"), f.projection()).err(), Some("question_not_in_record"));
    assert_eq!(pages::asked_questions(f.projection()), None);

    let mut recs = asking(&three(), 0);
    recs.push(result("rq", "a0", "toolu_ask", "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). STOP what you are doing and wait for the user to tell you how to proceed.", true, json!("User rejected tool use")));
    let (_d, f) = follow(&recs);
    assert_eq!(pages::matched_call(&read("ask-long-bordered"), f.projection()).err(), Some("question_not_in_record"));
}

#[test]
fn an_open_call_of_an_earlier_turn_is_not_the_forms() {
    // The first turn's call never got a result; a later turn asks nothing.
    let mut recs = asking(&three(), 0);
    recs.push(prompt("u2", Some("a0"), "Never mind, just list the files."));
    let (_d, f) = follow(&recs);
    assert_eq!(pages::matched_call(&read("ask-long-bordered"), f.projection()).err(), Some("question_not_in_record"));
}

#[test]
fn calls_with_the_same_names_are_told_apart_by_their_options() {
    // Two open calls in the turn, the same tab names; only one has the
    // options the page shows.
    let other: Vec<Q> = vec![("Scope", LONG, false, &[("Everything", "All at once"), ("Nothing", "Later")]), SYNTAX, TESTS];
    let mut recs = vec![prompt("u1", None, "Plan the storage migration with me.")];
    recs.push(call("a0", "u1", "m1", "toolu_other", "AskUserQuestion", input(&other)));
    recs.push(call("a1", "a0", "m1", "toolu_ask", "AskUserQuestion", input(&three())));
    let (_d, f) = follow(&recs);
    let m = pages::matched_call(&read("ask-long-bordered"), f.projection()).unwrap();
    assert_eq!(m.call_id, "toolu_ask");
    // An answered call of the same shape before an open one: the open one.
    let mut recs = asking(&three(), 0);
    recs.push(result("rq", "a0", "toolu_ask", "User has answered your questions", false, answered(&three())));
    recs.push(call("a2", "rq", "m2", "toolu_again", "AskUserQuestion", input(&three())));
    let (_d, f) = follow(&recs);
    assert_eq!(pages::matched_call(&read("ask-long-bordered"), f.projection()).unwrap().call_id, "toolu_again");
}

#[test]
fn calls_that_cannot_be_told_apart_are_answered_in_the_terminal() {
    let mut recs = vec![prompt("u1", None, "Plan the storage migration with me.")];
    recs.push(call("a0", "u1", "m1", "toolu_one", "AskUserQuestion", input(&three())));
    recs.push(call("a1", "a0", "m1", "toolu_two", "AskUserQuestion", input(&three())));
    let (_d, f) = follow(&recs);
    assert_eq!(pages::matched_call(&read("ask-long-bordered"), f.projection()).err(), Some("question_not_in_record"));
}

// ---------------------------------------------------------------------------
// The walk: the form checked before every key.

fn first_choice() -> Vec<AnswerItem> {
    (0..3).map(|i| AnswerItem { question_id: QuestionId::from(format!("q{i}")), option_ids: vec![OptionId::from(format!("q{i}o0"))], text: None }).collect()
}

#[test]
fn the_walk_goes_on_a_long_bordered_question() {
    let mut walk = FormWalk::answer(&questions(&three()), &first_choice(), true).unwrap();
    // The cursor is on the first option: Enter chooses it.
    assert_eq!(walk.next(&ScreenState::Dialog { dialog: read("ask-long-bordered") }), Move::Keys(vec!["enter"]));
}

#[test]
fn a_form_whose_options_changed_stops_the_walk() {
    let mut walk = FormWalk::answer(&questions(&three()), &first_choice(), true).unwrap();
    let d = read("ask-long-bordered");
    assert_eq!(walk.next(&ScreenState::Dialog { dialog: d.clone() }), Move::Keys(vec!["enter"]));
    // The next read shows the first page again with other options: not
    // the page the Enter should have shown, and not the request's.
    let mut changed = d;
    changed.options[1].label = "Log files".into();
    assert!(matches!(walk.next(&ScreenState::Dialog { dialog: changed }), Move::Stop(NotSentReason::AnswerInTerminal, _)));
    // Before any key: a form whose options are not the record's is not walked.
    let mut walk = FormWalk::answer(&questions(&three()), &first_choice(), true).unwrap();
    let mut changed = read("ask-long-bordered");
    changed.options[0].label = "Index".into();
    assert!(matches!(walk.next(&ScreenState::Dialog { dialog: changed }), Move::Stop(NotSentReason::AnswerInTerminal, _)));
}

/// The answers the bordered review lists: Index files, Shell form, and
/// Unit with Smoke.
fn reviewed() -> Vec<AnswerItem> {
    let a = |q: usize, os: &[usize]| AnswerItem {
        question_id: QuestionId::from(format!("q{q}")),
        option_ids: os.iter().map(|o| OptionId::from(format!("q{q}o{o}"))).collect(),
        text: None,
    };
    vec![a(0, &[0]), a(1, &[0]), a(2, &[0, 1])]
}

/// A screen of `name` with `from` replaced by `to`.
fn read_changed(name: &str, from: &str, to: &str) -> Dialog {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/claude").join(format!("{name}.txt"));
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(text.contains(from));
    match claude::read(&Screen::from_text(&text.replace(from, to))) {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("{name}: not a dialog: {other:?}"),
    }
}

/// The walk over the 119-column form up to its review: Enter on each page.
fn walk_to_review() -> FormWalk {
    let mut walk = FormWalk::answer(&questions(&three()), &reviewed(), true).unwrap();
    for name in ["ask-long-bordered", "ask-pipe-text", "ask-tests-ticked"] {
        assert_eq!(walk.next(&ScreenState::Dialog { dialog: read(name) }), Move::Keys(vec!["enter"]), "{name}");
    }
    walk
}

#[test]
fn a_bordered_review_is_submitted_only_when_every_answer_is_the_one_chosen() {
    // Fails before the fix: the review read no rows, so the walk stopped
    // before "Submit answers".
    let mut walk = walk_to_review();
    assert_eq!(walk.next(&ScreenState::Dialog { dialog: read("ask-review-bordered") }), Move::Submit("enter"));
    // The review lists another answer than the one chosen: nothing sent.
    for (from, to) in [("→ Shell form", "→ Drawn form"), ("→ Unit, Smoke", "→ Unit"), ("→ Index files", "→ Log segments")] {
        let mut walk = walk_to_review();
        let changed = read_changed("ask-review-bordered", from, to);
        assert!(matches!(walk.next(&ScreenState::Dialog { dialog: changed }), Move::Stop(NotSentReason::AnswerInTerminal, _)), "{to}");
    }
}
