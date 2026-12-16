//! Codex 0.177 questions asked through code mode: the model's `exec` runs
//! code that calls the question tool, so the record holds one `exec` call
//! whose input is that code and no question (shapes observed on Codex
//! 0.177.3 test sessions: keys, nesting and values as recorded; ids, text
//! and code invented). The question form is then read from the screen when
//! it is drawn whole. Screens: Codex 0.177.3 test sessions with invented
//! prompts (`v177-ask-whole` at 119 columns, `v177-ask-wrapped` at 57,
//! `v177-ask-short` 10 rows high); the screens made from `v177-ask-whole`
//! by an edit (the cursor moved, the hint's "option k/N" alone) are
//! CONSTRUCTED.

use serde_json::{json, Value};
use std::path::Path;
use yahui_agents::screen::ask::{self, AskWalk};
use yahui_agents::screen::{codex, Dialog, Move, Screen, ScreenState, Walk};
use yahui_agents::{read_all, Follower};
use yahui_protocol::agent::*;

const THREAD: &str = "0199c0c0-0000-7000-8000-0000000000d1";
const TURN: &str = "0199c0c0-0000-7000-8000-0000000000d2";

fn rec(o: u64, t: &str, payload: Value) -> Value {
    json!({"timestamp": format!("2026-01-03T04:00:{:02}.000Z", o % 60), "type": t, "payload": payload})
}

fn meta() -> Value {
    rec(0, "session_meta", json!({"session_id": THREAD, "id": THREAD, "timestamp": "2026-01-03T04:00:00.000Z", "cwd": "/Users/example/demo",
        "runtime_workspace_roots": ["/Users/example/demo"], "originator": "codex-tui", "cli_version": "0.177.3", "source": "cli",
        "thread_source": "user", "model_provider": "provider", "history_mode": "paginated", "git": {}}))
}

fn started(o: u64) -> Value {
    rec(o, "event_msg", json!({"type": "task_started",
        "turn_attribution": {"turn_id": TURN, "turn_trigger": "user", "parent_turn_id": null, "initiating_agent_path": null, "root_turn_id": TURN},
        "turn_id": TURN, "root_turn_id": TURN, "started_at": 1_767_412_800, "model_context_window": 258_400, "collaboration_mode_kind": "plan"}))
}

fn meta_of(o: u64) -> Value {
    json!({"turn_id": TURN, "create_time": 1_767_412_800.0 + o as f64})
}

fn prompt(o: u64, text: &str) -> Vec<Value> {
    vec![
        rec(o, "response_item", json!({"type": "message", "id": format!("msg_{o}"), "role": "user", "content": [{"type": "input_text", "text": text}],
            "internal_chat_message_metadata_passthrough": meta_of(o)})),
        rec(o + 1, "event_msg", json!({"type": "item_completed", "thread_id": THREAD, "turn_id": TURN,
            "item": {"type": "UserMessage", "id": format!("u{o}"), "client_id": format!("c{o}"), "content": [{"type": "text", "text": text, "text_elements": []}]},
            "started_at_ms": 1_767_412_800_000u64, "completed_at_ms": 1_767_412_800_000u64})),
    ]
}

/// The model's code run by `exec` (the record's `input`: text, not data).
fn exec(o: u64, call: &str, code: &str) -> Value {
    rec(o, "response_item", json!({"type": "custom_tool_call", "id": format!("ctc_{o}"), "status": "completed", "call_id": call, "name": "exec",
        "input": code, "internal_chat_message_metadata_passthrough": meta_of(o)}))
}

fn exec_output(o: u64, call: &str, output: Value) -> Value {
    rec(o, "response_item", json!({"type": "custom_tool_call_output", "id": format!("ctco_{o}"), "call_id": call, "output": output,
        "internal_chat_message_metadata_passthrough": meta_of(o)}))
}

/// What the script returns once the question is answered: two text items,
/// a framing line, then the question tool's answers as JSON.
fn answers(label: &str) -> Value {
    let a = json!({"answers": {"trail": {"answers": [label]}}}).to_string();
    json!([{"type": "input_text", "text": "Script completed\nWall time 6.4 seconds\nOutput:\n"}, {"type": "input_text", "text": a}])
}

/// Answered at once: the call's output is the script's answers.
fn answered(o: u64, call: &str, label: &str) -> Vec<Value> {
    vec![exec_output(o, call, answers(label))]
}

/// Answered after the script was left running (the question open long):
/// `exec`'s output says so, then the model's `wait` on the script, whose
/// output is the answers. All of it is written only once the answer was
/// sent.
fn answered_after_wait(o: u64, call: &str, label: &str) -> Vec<Value> {
    let args = json!({"cell_id": "7", "yield_time_ms": 30000}).to_string();
    vec![
        exec_output(o, call, json!("Script running with cell ID 7\nWall time 10.0 seconds\nOutput:\n")),
        rec(o + 1, "response_item", json!({"type": "function_call", "id": format!("fc_{o}"), "name": "wait", "arguments": args, "call_id": "call_wait",
            "internal_chat_message_metadata_passthrough": meta_of(o + 1)})),
        rec(o + 2, "response_item", json!({"type": "function_call_output", "id": format!("fco_{o}"), "call_id": "call_wait", "output": answers(label),
            "internal_chat_message_metadata_passthrough": meta_of(o + 2)})),
    ]
}

/// Esc on the form: the call's output, the notice the model is given, the turn's end.
fn dismissed(o: u64, call: &str) -> Vec<Value> {
    vec![
        exec_output(o, call, json!("aborted by user after 4.2s")),
        rec(o + 1, "response_item", json!({"type": "message", "id": format!("msg_{o}"), "role": "developer",
            "content": [{"type": "input_text", "text": "<turn_aborted>\nThe user interrupted the turn.\n</turn_aborted>"}],
            "internal_chat_message_metadata_passthrough": meta_of(o)})),
        rec(o + 2, "event_msg", json!({"type": "turn_aborted", "root_turn_id": TURN, "turn_id": TURN, "reason": "interrupted",
            "started_at": 1_767_412_800, "completed_at": 1_767_412_805, "duration_ms": 5000})),
    ]
}

const ASK: &str = "const r = await tools.message_user__request_user_input({questions:[{header:\"Trail\",id:\"trail\",\
question:\"Which trail should the test hike take?\",options:[{label:\"Harbor\",description:\"A breezy coastal route with open water views.\"},\
{label:\"Meadow\",description:\"A gentle path through open fields and wildflowers.\"},{label:\"Summit\",description:\"A steep climb with wide views from the top.\"},\
{label:\"Valley\",description:\"A sheltered route through a quiet green valley.\"}]}]});\ntext(r);\n";

/// The turn so far: the prompt, then each line of `more`.
fn record(more: Vec<Value>) -> Follower {
    let mut recs = vec![meta(), started(1)];
    recs.extend(prompt(2, "Ask me which trail the test hike takes, with four short choices."));
    recs.extend(more);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("rollout-2026-01-03T04-00-00-{THREAD}.jsonl"));
    std::fs::write(&path, recs.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    let f = read_all(&path, yahui_agents::codex::factory).unwrap();
    assert!(f.stats().unsupported.is_empty() && f.stats().malformed == 0, "{:?}", f.stats());
    f
}

/// The question asked open: `exec` is running its code, the form is drawn.
fn asking() -> Follower {
    record(vec![exec(10, "call_ask", ASK)])
}

/// The record after `exec` and then `more`.
fn after(more: Vec<Value>) -> Follower {
    let mut all = vec![exec(10, "call_ask", ASK)];
    all.extend(more);
    record(all)
}

fn tool<'a>(f: &'a Follower, id: &str) -> &'a ToolCall {
    let it = f.projection().item(id).unwrap_or_else(|| panic!("no {id}"));
    let ItemBody::ToolCall(t) = &it.body else { panic!("{it:?}") };
    t
}

fn raw(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens/codex").join(format!("{name}.txt"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A screen changed by `edits` (each found exactly once): CONSTRUCTED.
fn edit(s: &str, edits: &[(&str, &str)]) -> String {
    let mut out = s.to_owned();
    for (from, to) in edits {
        assert_eq!(out.matches(from).count(), 1, "{from:?}");
        out = out.replace(from, to);
    }
    out
}

fn dialog(s: &str) -> Dialog {
    match codex::read(&Screen::from_text(s)) {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    }
}

/// The dialog of `screen` checked against `f`'s record, as the source checks every read.
fn checked(screen: &str, f: &Follower) -> Dialog {
    let mut d = dialog(screen);
    ask::check(&mut d, Some(f.projection()));
    d
}

/// The one-question form with the cursor on option `row` (0-based).
fn cursor_on(row: usize) -> String {
    let s = raw("v177-ask-whole");
    if row == 0 {
        return s;
    }
    let labels = ["1. Harbor ", "2. Meadow ", "3. Summit ", "4. Valley "];
    edit(&s, &[(&format!("  › {}", labels[0]), &format!("    {}", labels[0])), (&format!("    {}", labels[row]), &format!("  › {}", labels[row]))])
}

fn answer(options: &[&str], text: Option<&str>) -> Vec<AnswerItem> {
    vec![AnswerItem { question_id: QuestionId::from("q1"), option_ids: options.iter().map(|o| OptionId::from(*o)).collect(), text: text.map(str::to_owned) }]
}

/// The questions of the form on `screen` (a whole one-question form) for the open call of `f`.
fn screen_questions(screen: &str, f: &Follower) -> Vec<Question> {
    let d = checked(screen, f);
    assert_eq!(d.answer_in_terminal, None);
    ask::questions(&d, Some(f.projection())).expect("the screen's questions")
}

#[test]
fn a_one_page_form_takes_its_question_from_the_screen() {
    let f = asking();
    // The record: the call is open, and shows nothing of what it runs.
    let t = tool(&f, "t:call_ask");
    assert_eq!((t.name.as_str(), &t.kind, &t.state, t.display.is_none(), t.output.is_none()), ("exec", &ToolKind::Other, &ToolState::Running, true, true));

    let d = checked(&raw("v177-ask-whole"), &f);
    assert_eq!((d.kind.clone(), d.answer_in_terminal), (yahui_agents::screen::DialogKind::Question, None));
    let qs = ask::questions(&d, Some(f.projection())).expect("the screen's questions");
    let [q] = qs.as_slice() else { panic!("{qs:?}") };
    assert_eq!((q.id.as_str(), q.text.as_str(), q.header.as_deref(), q.multi_select), ("q1", "Which trail should the test hike take?", None, Some(false)));
    let opts: Vec<(&str, &str, Option<&str>)> = q.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.description.as_deref())).collect();
    assert_eq!(
        opts,
        [
            ("q1.o1", "Harbor", Some("A breezy coastal route with open water views.")),
            ("q1.o2", "Meadow", Some("A gentle path through open fields and wildflowers.")),
            ("q1.o3", "Summit", Some("A steep climb with wide views from the top.")),
            ("q1.o4", "Valley", Some("A sheltered route through a quiet green valley.")),
        ]
    );
    // "None of the above" takes notes, but a secret question is drawn as
    // any other (only its notes are masked, once typed): Yahui types no
    // answer into a form read from the screen; a typed answer is given in
    // the terminal.
    assert_eq!((q.allows_text, q.secret), (Some(true), None));
    assert!(!d.form.as_ref().unwrap().types_text);
    assert_eq!(ask::offer(&d, &qs), Ok(()));
    // The same screen for another open call is another request.
    let later = record(vec![exec(10, "call_later", ASK)]);
    assert_ne!(d.fingerprint(), checked(&raw("v177-ask-whole"), &later).fingerprint());
    assert_eq!(d.fingerprint(), checked(&raw("v177-ask-whole"), &asking()).fingerprint());

    // The direct call is still read from the record, first: its ids, its typed answer.
    let args = json!({"questions": [{"id": "trail", "header": "Trail", "question": "Which trail should the test hike take?", "options": [
        {"label": "Harbor", "description": "d"}, {"label": "Meadow", "description": "d"},
        {"label": "Summit", "description": "d"}, {"label": "Valley", "description": "d"}]}]})
    .to_string();
    let direct = record(vec![rec(10, "response_item", json!({"type": "function_call", "name": "request_user_input", "arguments": args, "call_id": "call_direct",
        "internal_chat_message_metadata_passthrough": meta_of(10)}))]);
    let d = checked(&raw("v177-ask-whole"), &direct);
    assert_eq!((d.answer_in_terminal, d.form.as_ref().unwrap().types_text), (None, true));
    let qs = ask::questions(&d, Some(direct.projection())).unwrap();
    assert_eq!(qs.iter().map(|q| (q.id.as_str(), q.allows_text, q.options[0].id.as_str())).collect::<Vec<_>>(), [("trail", Some(true), "trail.0")]);
}

/// The first, a middle and the last option: the arrows from the cursor,
/// then Enter, which sends (one question).
#[test]
fn the_walk_answers_any_option_of_the_screen_question() {
    let f = asking();
    let qs = screen_questions(&raw("v177-ask-whole"), &f);
    let first = checked(&raw("v177-ask-whole"), &f);
    let read = |row: usize| ScreenState::Dialog { dialog: checked(&cursor_on(row), &f) };

    let mut w = AskWalk::answer(&first, &qs, &answer(&["q1.o1"], None)).unwrap();
    assert_eq!(w.next(&read(0)), Move::Submit("enter"));

    let mut w = AskWalk::answer(&first, &qs, &answer(&["q1.o3"], None)).unwrap();
    assert_eq!(w.next(&read(0)), Move::Keys(vec!["down", "down"]));
    assert_eq!(w.next(&read(2)), Move::Submit("enter"));

    let mut w = AskWalk::answer(&first, &qs, &answer(&["q1.o4"], None)).unwrap();
    assert_eq!(w.next(&read(0)), Move::Keys(vec!["down", "down", "down"]));
    // Not redrawn yet: read again.
    assert_eq!(w.next(&read(0)), Move::Again);
    assert_eq!(w.next(&read(3)), Move::Submit("enter"));
}

/// "None of the above" takes notes, which could be a secret question's:
/// refused before any key, the typed answer given in the terminal.
#[test]
fn a_typed_answer_to_the_screen_question_is_refused_before_any_key() {
    let f = asking();
    let qs = screen_questions(&raw("v177-ask-whole"), &f);
    let first = checked(&raw("v177-ask-whole"), &f);
    let Err((reason, _)) = AskWalk::answer(&first, &qs, &answer(&[], Some("the coastal loop"))) else { panic!("text taken") };
    assert_eq!(reason, NotSentReason::TextUnsupported);
    // Nor an option with text beside it.
    assert!(AskWalk::answer(&first, &qs, &answer(&["q1.o2"], Some("after lunch"))).is_err());
    // "None of the above" is not one of the question's options.
    assert_eq!(qs[0].options.len(), 4);
    assert_eq!(AskWalk::answer(&first, &qs, &answer(&["q1.o5"], None)).err().map(|e| e.0), Some(NotSentReason::OptionGone));
}

/// Where the line is: only a form of one question, every option on its
/// own row down to "None of the above", nothing hidden.
#[test]
fn only_a_form_drawn_whole_is_answered_from_the_screen() {
    let f = asking();
    assert_eq!(checked(&raw("v177-ask-whole"), &f).answer_in_terminal, None);
    // A narrow pane (57 columns) wraps every option's description onto
    // more rows: a label and its description cannot be told apart again.
    let d = checked(&raw("v177-ask-wrapped"), &f);
    assert_eq!((d.options.len(), d.form.as_ref().unwrap().fields.is_empty()), (5, true));
    assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
    // A short pane (10 rows): two options hidden, the hint counts them.
    let d = checked(&raw("v177-ask-short"), &f);
    assert_eq!((d.options.len(), d.progress.as_deref()), (3, Some("Question 1/1 (1 unanswered)")));
    assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
    // The hint's count alone says options are hidden.
    let counted = edit(&raw("v177-ask-whole"), &[("  tab to add notes | enter", "  option 1/5 | tab to add notes | enter")]);
    assert_eq!(checked(&counted, &f).answer_in_terminal, Some("question_not_in_record"));
    // A form of two questions (the 0.175 capture): one page at a time.
    let d = checked(&raw("v175-form2-1"), &f);
    assert_eq!((d.progress.as_deref(), d.answer_in_terminal), (Some("Question 1/2 (2 unanswered)"), Some("question_not_in_record")));
}

#[test]
fn without_an_open_call_the_screen_question_stays_in_the_terminal() {
    assert_eq!(checked(&raw("v177-ask-whole"), &asking()).answer_in_terminal, None);
    // No call at all (the record lags the screen, or the form is not this conversation's).
    assert_eq!(checked(&raw("v177-ask-whole"), &record(vec![])).answer_in_terminal, Some("question_not_in_record"));
    // Two calls open: which one asks is not known.
    let two = record(vec![exec(10, "call_ask", ASK), exec(11, "call_other", "const r = await tools.exec_command({cmd:\"sleep 30\"});\ntext(r);\n")]);
    assert_eq!(checked(&raw("v177-ask-whole"), &two).answer_in_terminal, Some("question_not_in_record"));
    // No record.
    let mut d = dialog(&raw("v177-ask-whole"));
    ask::check(&mut d, None);
    assert_eq!(d.answer_in_terminal, Some("question_not_in_record"));
}

/// How the request ends, in each shape the record takes: the questions
/// are gone for the request read while the call was open (before the
/// screen is read again), and a form read again would be another one, in
/// the terminal.
fn ends(f: &Follower) {
    let open = checked(&raw("v177-ask-whole"), &asking());
    assert_eq!(open.answer_in_terminal, None);
    assert_eq!(ask::questions(&open, Some(f.projection())), None);
    let again = checked(&raw("v177-ask-whole"), f);
    assert_eq!(again.answer_in_terminal, Some("question_not_in_record"));
    assert_ne!(again.fingerprint(), open.fingerprint());
}

/// Answered (from Yahui or in the terminal): the call's output is the
/// script's answers, shown as the call's result; no question card is
/// made of it.
#[test]
fn the_answered_question_ends_with_its_call() {
    let f = after(answered(11, "call_ask", "Summit"));
    let t = tool(&f, "t:call_ask");
    assert_eq!((&t.state, t.display.is_none()), (&ToolState::Succeeded, true));
    let out = t.output.as_ref().and_then(|b| b.text.as_deref()).unwrap_or_default();
    assert!(out.contains("Script completed") && out.contains(r#"{"answers":{"trail":{"answers":["Summit"]}}}"#), "{out:?}");
    assert_eq!(f.projection().current_turn().map(|t| t.state.clone()), Some(TurnState::Running));
    ends(&f);
}

/// Answered after the script was left running: `exec` ends with its
/// running note, `wait` with the answers; both written once the answer
/// was sent, so no call is open after it.
#[test]
fn the_question_answered_after_a_wait_ends_with_both_calls() {
    let f = after(answered_after_wait(11, "call_ask", "Valley"));
    let t = tool(&f, "t:call_ask");
    assert_eq!(t.state, ToolState::Succeeded);
    assert!(t.output.as_ref().and_then(|b| b.text.as_deref()).is_some_and(|o| o.starts_with("Script running with cell ID 7")));
    let w = tool(&f, "t:call_wait");
    assert_eq!((w.name.as_str(), &w.kind, &w.state, w.display.is_none()), ("wait", &ToolKind::Other, &ToolState::Succeeded, true));
    assert!(w.output.as_ref().and_then(|b| b.text.as_deref()).is_some_and(|o| o.contains(r#"["Valley"]"#)));
    ends(&f);
}

/// Esc in the terminal: the call's output and the turn's end close it.
#[test]
fn the_dismissed_question_ends_with_its_call() {
    let f = after(dismissed(11, "call_ask"));
    assert_eq!(tool(&f, "t:call_ask").state, ToolState::Interrupted);
    assert!(f.projection().item("t:call_wait").is_none());
    assert_eq!(f.projection().current_turn().map(|t| t.state.clone()), Some(TurnState::Ended));
    ends(&f);
}
