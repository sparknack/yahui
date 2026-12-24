//! Claude Code's records when its session is quit with background work
//! running, resumed, or moved into a background job, and the ends of
//! background work they carry (03.03 §7.1; 03.04 R19, R83).
//!
//! Every record here is CONSTRUCTED with invented text, ids and times. The
//! shapes follow Claude Code 2.1.337 as observed on a synthetic test session
//! (structure only: record types, keys, tags, status words, order):
//! - "exit and stop tasks": for every background shell still alive, the
//!   main session's and the sub-agents' alike, the parent's file gets a
//!   `queue-operation` `enqueue` of a `killed` block that is never dequeued
//!   or removed; nothing is written for the sub-agents themselves;
//! - on resume, before any turn: an `enqueue` of a `stopped` block for the
//!   background agent that was running (no `<tool-use-id>`, a `<note>`, no
//!   `<result>`) and for the main session's shell (a `<tool-use-id>`, no
//!   `<output-file>`; it already had `killed`), two `dequeue`s, then one
//!   `user` record per block with `origin {kind: "task-notification"}`,
//!   `promptSource: "system"`, `queueTranscriptOnly: true`;
//! - a sub-agent's shell starts only in the sub-agent's own file; its end is
//!   also in the parent's (`enqueue`, then `remove` with `reason:
//!   "delivered_to_agent"`, `completed`; or the `killed` at exit);
//! - a sub-agent's final report after it went on by itself has no
//!   `<tool-use-id>`;
//! - "move to background and exit": the original file gets a `continued-in`
//!   record (`sessionId`, `continuedInSessionId`, `timestamp`).

use serde_json::{json, Value};
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

const AT: &str = "2026-01-01T00:00:00.000Z";
const EXIT: &str = "2026-01-01T00:05:00.000Z";
const RESUME: &str = "2026-01-01T00:06:00.000Z";
const LATER: &str = "2026-01-01T00:07:00.000Z";

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn cc(uuid: &str, parent: Option<&str>, ts: &str, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
        "timestamp": ts, "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn prompt(uuid: &str, parent: Option<&str>, ts: &str, text: &str) -> Value {
    cc(uuid, parent, ts, json!({"type":"user","origin":{"kind":"human"},"permissionMode":"default","message":{"role":"user","content": text}}))
}

fn answer(uuid: &str, parent: &str, ts: &str, msg: &str, text: &str) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"assistant","message":{"id": msg,"model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text": text}]}}))
}

fn queue(op: &str, ts: &str, content: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"type": "queue-operation", "operation": op, "timestamp": ts, "sessionId": "s1"});
    if let Some(c) = content {
        v["content"] = json!(c);
    }
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// A block Claude Code delivers without a turn (on resume): the record's
/// own shape, not a typed prompt.
fn transcript_only(uuid: &str, parent: &str, ts: &str, block: &str) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"user","origin":{"kind":"task-notification"},"promptSource":"system",
        "queueTranscriptOnly":true,"queueSkipAttachments":true,"permissionMode":"default","message":{"role":"user","content": block}}))
}

/// A background shell's end: task `task`, started by call `call`.
fn shell_note(task: &str, call: &str, status: &str) -> String {
    format!(
        "<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<output-file>/tmp/example/{task}.output</output-file>\n<status>{status}</status>\n<summary>Background command \"Slow check\" {status}</summary>\n</task-notification>"
    )
}

/// The `stopped` Claude Code writes on resume for the main session's shell:
/// no `<output-file>`, a `<note>`.
fn shell_stopped_on_resume(task: &str, call: &str) -> String {
    format!(
        "<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<status>stopped</status>\n<summary>Background command \"Slow check\" was stopped</summary>\n<note>Invented note: it did not finish before the session ended.</note>\n</task-notification>"
    )
}

/// The `stopped` Claude Code writes on resume for a background agent that
/// was running: no `<tool-use-id>`, no `<result>`.
fn agent_stopped_on_resume(agent: &str) -> String {
    format!(
        "<task-notification>\n<task-id>{agent}</task-id>\n<output-file>/tmp/example/{agent}.output</output-file>\n<status>stopped</status>\n<summary>Agent \"Survey the parser\" was stopped</summary>\n<note>Invented note: it did not finish before the session ended.</note>\n</task-notification>"
    )
}

/// A background agent's report; `call`: its `<tool-use-id>`, if any;
/// `interim`: it waits on its own background work.
fn agent_report(agent: &str, call: Option<&str>, interim: bool, result: &str) -> String {
    let call = call.map(|c| format!("<tool-use-id>{c}</tool-use-id>\n")).unwrap_or_default();
    let (summary, note) = if interim {
        ("is waiting on its own background work", "This agent stopped with background work of its own still running. It may resume on its own when that work completes or reports, and the same task-id notifies again if it does; the result below may be interim.")
    } else {
        ("finished", "Invented note.")
    };
    format!(
        "<task-notification>\n<task-id>{agent}</task-id>\n{call}<output-file>/tmp/example/{agent}.output</output-file>\n<status>completed</status>\n<summary>Agent \"Survey the parser\" {summary}</summary>\n<note>{note}</note>\n<result>{result}</result>\n<usage>total_tokens: 1200</usage>\n</task-notification>"
    )
}

/// A turn that starts a background command (`toolu_bg`, task `bsh-main`)
/// and ends while it runs.
fn launched_command() -> Vec<Value> {
    vec![
        prompt("u1", None, AT, "build the docs in the background"),
        cc("a1", Some("u1"), AT, json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_bg","name":"Bash","input":{"command":"sleep 600","description":"Slow check","run_in_background":true}}]}})),
        cc("r1", Some("a1"), AT, json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":"Command running in background with ID: bsh-main","is_error":false}]},
            "toolUseResult":{"stdout":"","stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false,"backgroundTaskId":"bsh-main","backgroundOutputPath":"/tmp/example/bsh-main.output"}})),
        answer("a2", "r1", AT, "m2", "The check runs."),
        cc("d1", Some("a2"), AT, json!({"type":"system","subtype":"turn_duration","durationMs":3000})),
    ]
}

/// A turn that starts a background agent (`toolu_agent`, agent `ag-1`) and
/// ends while it runs.
fn launched_agent() -> Vec<Value> {
    vec![
        prompt("u2", Some("d1"), AT, "survey the parser in the background"),
        cc("a3", Some("u2"), AT, json!({"type":"assistant","message":{"id":"m3","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"Survey the parser","prompt":"look","subagent_type":"general-purpose","run_in_background":true}}]}})),
        cc("r3", Some("a3"), AT, json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_agent","content":"Async agent launched","is_error":false}]},
            "toolUseResult":{"status":"async_launched","agentId":"ag-1","isAsync":true,"description":"Survey the parser","prompt":"look","outputFile":"/tmp/example/ag-1.output","canContinueAgent":true,"canReadOutputFile":true,"resolvedModel":"x"}})),
        answer("a4", "r3", AT, "m4", "It runs in the background."),
        cc("d2", Some("a4"), AT, json!({"type":"system","subtype":"turn_duration","durationMs":2000,"pendingBackgroundAgentCount":1})),
    ]
}

fn read(recs: &[Value]) -> (tempfile::TempDir, Follower) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    (dir, f)
}

fn task(f: &Follower, key: &str) -> Task {
    f.projection().facts().tasks.get(key).unwrap_or_else(|| panic!("no task {key}: {:?}", f.projection().facts().tasks)).clone()
}

fn ended(t: &Task) -> (TaskState, Option<&str>) {
    (t.state.clone(), t.ended_at.as_deref())
}

/// The task notices drawn, in order: (task id, state).
fn notices(f: &Follower) -> Vec<(String, TaskState)> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|i| match &i.body {
            ItemBody::TaskNotice(n) => Some((n.task_id.as_str().to_owned(), n.state.clone())),
            _ => None,
        })
        .collect()
}

/// "Exit and stop tasks" with the main session's shell alive: the `killed`
/// enqueued at exit, never dequeued, ends it at that record's time.
#[test]
fn a_killed_enqueued_at_exit_and_never_dequeued_ends_the_shell() {
    let mut recs = launched_command();
    recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-main", "toolu_bg", "killed")), json!({})));
    let (_dir, f) = read(&recs);
    assert_eq!(ended(&task(&f, "toolu_bg")), (TaskState::Stopped, Some(EXIT)));
    assert!(f.projection().facts().queue.is_empty(), "Claude Code's own entry is never a held message");
}

/// The end of a shell the record does not list (a sub-agent's: its start is
/// only in the sub-agent's own file) is kept by its id, from the `killed`
/// at exit and from an `enqueue` and `remove` of its `completed`; nothing
/// is listed for it, and the end of a shell the record lists is not kept
/// there. Before: such an end was dropped (the task was not found).
#[test]
fn the_end_of_a_shell_started_elsewhere_is_kept_by_its_id() {
    let mut recs = launched_command();
    recs.extend(launched_agent());
    let done = shell_note("bsh-sub-1", "toolu_sub_shell1", "completed");
    recs.push(queue("enqueue", LATER, Some(&done), json!({})));
    recs.push(queue("remove", LATER, Some(&done), json!({"reason": "delivered_to_agent"})));
    recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-sub-2", "toolu_sub_shell2", "killed")), json!({})));
    recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-main", "toolu_bg", "killed")), json!({})));
    let (_dir, f) = read(&recs);
    let facts = f.projection().facts();
    assert_eq!(facts.unlisted_ends.keys().map(String::as_str).collect::<Vec<_>>(), ["bsh-sub-1", "bsh-sub-2"]);
    assert_eq!(facts.tasks.keys().map(String::as_str).collect::<Vec<_>>(), ["toolu_agent", "toolu_bg"], "nothing listed for them");
    assert_eq!(ended(&task(&f, "toolu_bg")), (TaskState::Stopped, Some(EXIT)));
}

/// The end of the main session's own shell read before the result that
/// lists it (its notice queued before the call's result was written): the
/// result lists the shell with that end, its state and its time. Before:
/// the shell was listed running.
#[test]
fn an_end_read_before_its_launch_result_ends_the_shell_listed_after_it() {
    let mut recs = launched_command();
    let mut result = recs.remove(2);
    result["timestamp"] = json!(LATER);
    recs.insert(2, queue("enqueue", EXIT, Some(&shell_note("bsh-main", "toolu_bg", "failed")), json!({})));
    recs.insert(3, result);
    let (_dir, f) = read(&recs);
    let t = task(&f, "toolu_bg");
    assert_eq!((t.id.as_str(), t.state.clone(), t.ended_at.as_deref()), ("bsh-main", TaskState::Failed, Some(EXIT)));
    assert!(f.projection().facts().unlisted_ends.is_empty(), "listed now: {:?}", f.projection().facts().unlisted_ends);
}

/// A second final word for the same task moves neither its state nor its
/// end: `killed` then `stopped` (the same state), and `completed` then
/// `stopped` (another one). Before: the second changed a finished task's
/// state and end time.
#[test]
fn the_first_recorded_end_stands() {
    for (first, want) in [("killed", TaskState::Stopped), ("completed", TaskState::Completed)] {
        let mut recs = launched_command();
        recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-main", "toolu_bg", first)), json!({})));
        recs.push(queue("enqueue", RESUME, Some(&shell_stopped_on_resume("bsh-main", "toolu_bg")), json!({})));
        recs.push(queue("dequeue", RESUME, None, json!({})));
        recs.push(transcript_only("n1", "d1", RESUME, &shell_stopped_on_resume("bsh-main", "toolu_bg")));
        let (_dir, f) = read(&recs);
        assert_eq!(ended(&task(&f, "toolu_bg")), (want, Some(EXIT)), "{first} then stopped");
        assert_eq!(notices(&f), [("bsh-main".to_owned(), TaskState::Stopped)], "the later word is still a notice");
    }
}

/// On resume Claude Code writes `stopped` for the background agent that was
/// running (no `<tool-use-id>`, matched by its agent id) and for the main
/// session's shell (which had `killed` at exit): `stopped` is a known word
/// and a final state, so the agent ends at the record's time and the shell
/// keeps its end.
#[test]
fn stopped_written_on_resume_ends_the_task() {
    let mut recs = launched_command();
    recs.extend(launched_agent());
    recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-main", "toolu_bg", "killed")), json!({})));
    recs.push(queue("enqueue", RESUME, Some(&agent_stopped_on_resume("ag-1")), json!({})));
    recs.push(queue("enqueue", RESUME, Some(&shell_stopped_on_resume("bsh-main", "toolu_bg")), json!({})));
    recs.push(queue("dequeue", RESUME, None, json!({})));
    recs.push(queue("dequeue", RESUME, None, json!({})));
    recs.push(transcript_only("n1", "d2", RESUME, &agent_stopped_on_resume("ag-1")));
    recs.push(transcript_only("n2", "n1", RESUME, &shell_stopped_on_resume("bsh-main", "toolu_bg")));
    let (_dir, f) = read(&recs);
    assert_eq!(ended(&task(&f, "toolu_agent")), (TaskState::Stopped, Some(RESUME)));
    assert_eq!(ended(&task(&f, "toolu_bg")), (TaskState::Stopped, Some(EXIT)));
    assert_eq!(notices(&f), [("ag-1".to_owned(), TaskState::Stopped), ("bsh-main".to_owned(), TaskState::Stopped)]);
    assert!(f.projection().facts().queue.is_empty());
}

/// Notices Claude Code only writes into the transcript open no turn: the
/// `killed` queued at exit and never taken (nothing runs), and the
/// `stopped` notices delivered on resume with `queueTranscriptOnly` (no
/// turn runs for them). They still end their tasks and are task notices.
/// Before: the resume's notices opened a background-task turn that stayed
/// running.
#[test]
fn notices_written_only_into_the_transcript_open_no_turn() {
    let runs = |f: &Follower| f.projection().current_turn().is_some_and(|t| t.state == TurnState::Running);
    let mut recs = launched_command();
    recs.extend(launched_agent());
    recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-main", "toolu_bg", "killed")), json!({})));
    let (dir, f) = read(&recs);
    assert!(!runs(&f), "the exit opens no turn: {:?}", f.projection().current_turn());
    drop((dir, f));

    recs.push(queue("enqueue", RESUME, Some(&agent_stopped_on_resume("ag-1")), json!({})));
    recs.push(queue("enqueue", RESUME, Some(&shell_stopped_on_resume("bsh-main", "toolu_bg")), json!({})));
    recs.push(queue("dequeue", RESUME, None, json!({})));
    recs.push(queue("dequeue", RESUME, None, json!({})));
    recs.push(transcript_only("n1", "d2", RESUME, &agent_stopped_on_resume("ag-1")));
    recs.push(transcript_only("n2", "n1", RESUME, &shell_stopped_on_resume("bsh-main", "toolu_bg")));
    let (_dir, f) = read(&recs);
    assert!(!runs(&f), "the resume opens no turn: {:?}", f.projection().current_turn());
    assert_eq!(ended(&task(&f, "toolu_agent")), (TaskState::Stopped, Some(RESUME)));
    assert_eq!(notices(&f), [("ag-1".to_owned(), TaskState::Stopped), ("bsh-main".to_owned(), TaskState::Stopped)]);
}

/// A sub-agent that went on by itself after an interim report sends its
/// final report without `<tool-use-id>`: it still ends its task, matched by
/// its agent id.
#[test]
fn a_final_report_without_its_call_ends_the_sub_agent() {
    let mut recs = launched_command();
    recs.extend(launched_agent());
    let interim = agent_report("ag-1", Some("toolu_agent"), true, "Interim result.");
    recs.push(queue("enqueue", EXIT, Some(&interim), json!({})));
    recs.push(queue("dequeue", EXIT, None, json!({})));
    recs.push(cc("n1", Some("d2"), EXIT, json!({"type":"user","origin":{"kind":"task-notification","producer":"session-task","runId":"run-1"},
        "promptSource":"system","turnOrigin":"task_notification","permissionMode":"default","message":{"role":"user","content": interim}})));
    recs.push(answer("a5", "n1", EXIT, "m5", "It waits."));
    recs.push(cc("d3", Some("a5"), EXIT, json!({"type":"system","subtype":"turn_duration","durationMs":1000})));
    let (dir, f) = read(&recs);
    assert_eq!(task(&f, "toolu_agent").state, TaskState::WaitingBackground);
    drop((dir, f));

    // Its shell ended (the parent's record of it), it went on and reported
    // again, without the call.
    let done = shell_note("bsh-sub-1", "toolu_sub_shell1", "completed");
    recs.push(queue("enqueue", LATER, Some(&done), json!({})));
    recs.push(queue("remove", LATER, Some(&done), json!({"reason": "delivered_to_agent"})));
    let last = agent_report("ag-1", None, false, "Final result.");
    recs.push(queue("enqueue", LATER, Some(&last), json!({})));
    recs.push(queue("dequeue", LATER, None, json!({})));
    recs.push(cc("n2", Some("d3"), LATER, json!({"type":"user","origin":{"kind":"task-notification","producer":"session-task","runId":"run-2"},
        "promptSource":"system","turnOrigin":"task_notification","permissionMode":"default","message":{"role":"user","content": last}})));
    let (_dir, f) = read(&recs);
    assert_eq!(ended(&task(&f, "toolu_agent")), (TaskState::Completed, Some(LATER)));
}

/// The record Claude Code leaves in the original file when the session
/// moves into a background job is bookkeeping: nothing is drawn for it.
/// Before: an unsupported row.
#[test]
fn continued_in_is_not_drawn() {
    let mut recs = launched_command();
    recs.push(json!({"type": "continued-in", "sessionId": "s1", "continuedInSessionId": "s2", "timestamp": EXIT}));
    recs.push(queue("enqueue", EXIT, Some(&shell_note("bsh-sub-2", "toolu_sub_shell2", "killed")), json!({})));
    let (_dir, f) = read(&recs);
    let unsupported: Vec<_> = f.projection().items_in_order().into_iter().filter(|i| matches!(i.body, ItemBody::Unsupported(_))).collect();
    assert!(unsupported.is_empty(), "{unsupported:?}");
    assert!(f.stats().hidden.get("bookkeeping").is_some_and(|n| *n >= 1), "{:?}", f.stats().hidden);
}

// ---------------------------------------------------------------------------
// Quit with a question form open, then resume (Claude Code 2.1.332, observed
// twice on a synthetic test session; shapes only, text invented):
// - at the quit (SIGTERM), after the open `AskUserQuestion` call: `cost-state`,
//   `last-prompt`, `cost-state` (Claude Code writes `cost-state` only as its
//   process leaves the session: seen at each quit and nowhere else);
// - on resume, idle: `tools-used` only; the screen says "Interrupted · no
//   answer saved for Claude's questions";
// - with the next prompt: a `user` result for the open call (`toolDenialKind:
//   "interrupted"`, `is_error`, `sourceToolAssistantUUID`), a `<synthetic>`
//   assistant record (`stop_sequence`, `isApiErrorMessage: false`,
//   `madeBy: "other"`, "No response requested."), then the prompt.

/// The turn that asks, its call left open, and the quit (`quit`: the records
/// of a quit Claude Code wrote; a kill writes none).
fn asked_then_quit(quit: bool) -> Vec<Value> {
    let mut recs = vec![
        prompt("u1", None, AT, "ask me which planet"),
        cc("a1", Some("u1"), AT, json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_ask","name":"AskUserQuestion","input":{"questions":[{"question":"Pick a planet","header":"Planet","multiSelect":false,
                "options":[{"label":"Mars","description":"Invented."},{"label":"Venus","description":"Invented."}]}]}}]}})),
    ];
    if quit {
        let cost = json!({"type":"cost-state","totalCostUSD":0.01,"modelUsage":{},"startTime":1,"totalDuration":1000});
        recs.push(cost.clone());
        recs.push(json!({"type":"last-prompt","lastPrompt":"ask me which planet","leafUuid":"a1","sessionId":"s1"}));
        recs.push(cost);
    }
    recs.push(json!({"type":"tools-used","tools":["AskUserQuestion"],"sessionId":"s1"}));
    recs
}

/// What the next prompt after the resume writes, and its turn.
fn next_prompt_after_resume() -> Vec<Value> {
    vec![
        cc("r1", Some("a1"), LATER, json!({"type":"user","sourceToolAssistantUUID":"a1","toolDenialKind":"interrupted","toolUseResult":"[Invented: the call was cut off.]",
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_ask","content":"[Invented: the call was cut off.]","is_error":true}]}})),
        cc("f1", Some("r1"), LATER, json!({"type":"assistant","isApiErrorMessage":false,"madeBy":"other",
            "message":{"id":"f1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence","content":[{"type":"text","text":"Invented filler."}]}})),
        prompt("u2", Some("f1"), LATER, "say ok"),
        answer("a2", "u2", LATER, "m2", "ok"),
        cc("d2", Some("a2"), LATER, json!({"type":"system","subtype":"turn_duration","durationMs":1000})),
    ]
}

fn turn_end(f: &Follower, id: &str) -> (TurnState, Option<TurnOutcome>) {
    let t = f.projection().turn(id).unwrap_or_else(|| panic!("no turn {id}"));
    (t.state.clone(), t.outcome.clone())
}

fn call_state(f: &Follower, call: &str) -> ToolState {
    f.projection()
        .items_in_order()
        .into_iter()
        .find_map(|i| match &i.body {
            ItemBody::ToolCall(t) if t.call_id == call => Some(t.state.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no call {call}"))
}

fn answers(f: &Follower) -> Vec<String> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|i| match &i.body {
            ItemBody::AssistantMessage(m) => Some(format!("{:?}", m.blocks)),
            _ => None,
        })
        .collect()
}

/// The quit with the form open ends the turn and its call `interrupted` at
/// once: the resumed process runs no turn, as its screen says. Before: both
/// stayed `running` until the next prompt.
#[test]
fn a_question_left_open_at_quit_ends_its_turn_interrupted() {
    let (_dir, f) = read(&asked_then_quit(true));
    assert_eq!(turn_end(&f, "turn:u1"), (TurnState::Ended, Some(TurnOutcome::Interrupted)));
    assert_eq!(call_state(&f, "toolu_ask"), ToolState::Interrupted);
}

/// What the next prompt writes keeps the earlier turn `interrupted` and its
/// call `interrupted` (not denied), draws no filler, and the prompt has its
/// own turn. Before: the call became `rejected`, the filler was drawn as a
/// reply, and the earlier turn ended `completed`.
#[test]
fn the_next_prompt_after_the_resume_keeps_the_turn_interrupted() {
    let mut recs = asked_then_quit(true);
    recs.extend(next_prompt_after_resume());
    let (_dir, f) = read(&recs);
    assert_eq!(turn_end(&f, "turn:u1"), (TurnState::Ended, Some(TurnOutcome::Interrupted)));
    assert_eq!(call_state(&f, "toolu_ask"), ToolState::Interrupted);
    assert!(answers(&f).iter().all(|a| !a.contains("Invented filler.")), "{:?}", answers(&f));
    assert_eq!(turn_end(&f, "turn:u2"), (TurnState::Ended, Some(TurnOutcome::Completed)));
}

/// Without the records of a quit (the process killed; inferred), the result
/// written with the next prompt ends the turn `interrupted`.
#[test]
fn a_call_cut_off_without_a_quit_record_ends_its_turn_interrupted() {
    let mut recs = asked_then_quit(false);
    let (dir, f) = read(&recs);
    assert_eq!(turn_end(&f, "turn:u1").0, TurnState::Running, "nothing says it ended yet");
    drop((dir, f));
    recs.extend(next_prompt_after_resume());
    let (_dir, f) = read(&recs);
    assert_eq!(turn_end(&f, "turn:u1"), (TurnState::Ended, Some(TurnOutcome::Interrupted)));
    assert_eq!(call_state(&f, "toolu_ask"), ToolState::Interrupted);
    assert_eq!(turn_end(&f, "turn:u2"), (TurnState::Ended, Some(TurnOutcome::Completed)));
}
