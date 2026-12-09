//! Work still running after a final-looking message (a reported agy case:
//! a reply recorded while a command it started still ran; its row was
//! folded into "Worked · N tools" and the conversation looked finished).
//!
//! All records here are CONSTRUCTED, hand-written in the shapes the agents
//! were observed or documented to write (no session content):
//! - agy: a `RUNNING` result with "task id: …" (observed 1.5.18); the
//!   task's report as a `SYSTEM_MESSAGE` without a `sender` field whose
//!   text carries a `[Message] … sender=<task id> … content=…` header
//!   (observed 1.5.21 on one real session, structure only). Invented text.
//! - Codex: `exec_command` returning "Process running with session ID N",
//!   then `write_stdin` on that session or `exec_command_end`.
//! - Claude Code: `Bash` with `run_in_background`, its result carrying
//!   `backgroundTaskId`, the end as a `<task-notification>` user record.

use serde_json::{json, Value};
use std::io::Write as _;
use yahui_agents::{agy, claude, codex, read_all, Follower};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn append(path: &std::path::Path, vals: &[Value]) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(lines(vals).as_bytes()).unwrap();
}

fn tool(f: &Follower, id: &str) -> ToolCall {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::ToolCall(t) => (**t).clone(),
        other => panic!("{id} is {}", other.kind()),
    }
}

fn task(f: &Follower, launched_by: &str) -> Task {
    f.projection()
        .facts()
        .tasks
        .values()
        .find(|t| t.launched_by.as_ref().is_some_and(|l| l.as_str() == launched_by))
        .unwrap_or_else(|| panic!("no task launched by {launched_by}: {:?}", f.projection().facts().tasks))
        .clone()
}

// ---------------------------------------------------------------------
// agy

const AGY_ID: &str = "11111111-2222-4333-8444-555555555555";

fn agy_rec(step: u64, ty: &str, status: &str, extra: Value) -> Value {
    let mut v = json!({"step_index": step, "source": "MODEL", "type": ty, "status": status, "created_at": "2026-01-02T03:04:05Z"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// A message from background task `sender`, in the shape agy 1.5.21
/// records it (measured: no `sender` field; a preamble line, a blank line,
/// `<SYSTEM_MESSAGE>`, the header line whose `content=` starts the text,
/// the text's further lines, `</SYSTEM_MESSAGE>`). Invented text.
fn agy_report(step: u64, sender: &str, text: &str) -> Value {
    json!({"step_index": step, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": "2026-01-02T03:06:00Z",
        "content": format!("Invented preamble for the model, not typed by the user.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-01-02T03:05:59Z sender={sender} priority=MESSAGE_PRIORITY_HIGH content={text}\n</SYSTEM_MESSAGE>")})
}

/// The end of a command, as agy words it (measured form, invented output).
fn agy_finished(task: &str, code: i64) -> String {
    format!("Task id \"{task}\" finished with result:\nCommand exited with code {code}.\n\nCommand output:\ninvented output line")
}

fn agy_prompt(step: u64, text: &str) -> Value {
    json!({"step_index": step, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z", "content": format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>")})
}

fn agy_file(recs: &[Value]) -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let path = agy::transcript_path(home.path(), AGY_ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, lines(recs)).unwrap();
    (home, path)
}

const T2: &str = "11111111-2222-4333-8444-555555555555/task-2";
const T3: &str = "11111111-2222-4333-8444-555555555555/task-3";

#[test]
fn agy_answer_while_a_background_command_runs_is_not_the_end() {
    let home = tempfile::tempdir().unwrap();
    let path = agy::transcript_path(home.path(), AGY_ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let recs = vec![
        json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z", "content": "<USER_REQUEST>\nbuild\n</USER_REQUEST>"}),
        agy_rec(1, "PLANNER_RESPONSE", "DONE", json!({"content": "Starting the build.", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "make all", "WaitMsBeforeAsync": 1000}}]})),
        agy_rec(2, "GENERIC", "RUNNING", json!({"content": format!("Tool is running as a background task with task id: {T2}\nTask Description: make all")})),
        // The final-looking reply, written while `make all` still runs.
        agy_rec(3, "PLANNER_RESPONSE", "DONE", json!({"content": "The build is running; I will report back."})),
    ];
    std::fs::write(&path, lines(&recs)).unwrap();
    let mut f = Follower::new(&path, agy::factory);
    f.poll().unwrap();
    // The record's turn ended (agy writes no turn end; a reply without
    // calls ends it), but the command runs: running work.
    assert_eq!(f.projection().turns_in_order()[0].outcome, Some(TurnOutcome::Completed));
    assert_eq!(tool(&f, "t:1.0").state, ToolState::Running);
    let t = task(&f, "t:1.0");
    assert_eq!((t.kind.clone(), t.state.clone(), t.id.as_str()), (TaskKind::BackgroundShell, TaskState::Running, T2));
    assert!(f.projection().running_work(), "a background command runs: the conversation works");

    // Another task's end changes nothing here; agy's own reminders (no
    // header) are model context.
    append(&path, &[
        agy_report(4, "11111111-2222-4333-8444-555555555555/task-9", &agy_finished("11111111-2222-4333-8444-555555555555/task-9", 0)),
        agy_rec(5, "SYSTEM_MESSAGE", "DONE", json!({"content": "Invented preamble.\n\n<SYSTEM_MESSAGE>\nAn invented reminder.\n</SYSTEM_MESSAGE>"})),
        agy_rec(6, "PLANNER_RESPONSE", "DONE", json!({"content": "Noted."})),
    ]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.0").state, TaskState::Running);
    assert!(f.projection().running_work());
    assert!(f.projection().item("n:5").is_none(), "a reminder is not shown");

    // The task's own report (measured shape, no `sender` field): the
    // command ends, nothing runs, and the report is its task_notice that
    // wakes the model: a turn whose origin is the task.
    append(&path, &[agy_report(7, T2, &agy_finished(T2, 0)), agy_rec(8, "PLANNER_RESPONSE", "DONE", json!({"content": "The build passed."}))]);
    f.poll().unwrap();
    let call = tool(&f, "t:1.0");
    assert_eq!(call.state, ToolState::Succeeded);
    assert!(matches!(call.display, Some(ToolDisplay::Shell { exit_code: Some(0), .. })));
    assert_eq!(task(&f, "t:1.0").state, TaskState::Completed);
    assert!(!f.projection().running_work());
    let n = f.projection().item("n:7").expect("the report is an item");
    let ItemBody::TaskNotice(tn) = &n.body else { panic!("n:7 is {}", n.body.kind()) };
    assert_eq!((tn.task_id.as_str(), tn.state.clone(), tn.launched_by.as_ref().map(|i| i.as_str())), (T2, TaskState::Completed, Some("t:1.0")));
    assert_eq!(tn.summary.as_ref().and_then(|b| b.text.as_deref()), Some("Command exited with code 0."));
    let origin = f.projection().turns_in_order().last().and_then(|t| t.origin.clone()).unwrap();
    assert_eq!((origin.kind, origin.task_id.as_ref().map(|t| t.as_str()), origin.item_id.as_ref().map(|i| i.as_str())), (TurnOriginKind::BackgroundTask, Some(T2), Some("n:7")));
}

/// One agy round: a prompt, a response with two calls, their results, a
/// short answer. `results` are the two results' (status, content).
fn agy_round(step: u64, results: [(&str, &str); 2]) -> Vec<Value> {
    vec![
        json!({"step_index": step, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z", "content": format!("<USER_REQUEST>\nround {step}\n</USER_REQUEST>")}),
        agy_rec(step + 1, "PLANNER_RESPONSE", "DONE", json!({"content": "Working on it.", "tool_calls": [
            {"name": "run_command", "args": {"CommandLine": format!("job {step}a"), "WaitMsBeforeAsync": 1000}},
            {"name": "run_command", "args": {"CommandLine": format!("job {step}b"), "WaitMsBeforeAsync": 1000}}]})),
        agy_rec(step + 2, "GENERIC", results[0].0, json!({"content": results[0].1})),
        agy_rec(step + 3, "GENERIC", results[1].0, json!({"content": results[1].1})),
        agy_rec(step + 4, "PLANNER_RESPONSE", "DONE", json!({"content": "Done for now."})),
    ]
}

#[test]
fn agy_two_commands_of_an_earlier_round_run_under_two_finished_rounds() {
    // A reported shape (agy): round N starts two commands that run
    // on as background tasks; rounds N+1 and N+2 each run two tools to the
    // end and answer. The work of round N is live, three rounds back.
    let home = tempfile::tempdir().unwrap();
    let path = agy::transcript_path(home.path(), AGY_ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let r2 = format!("Tool is running as a background task with task id: {T2}\nTask Description: job 0a");
    let r3 = format!("Tool is running as a background task with task id: {T3}\nTask Description: job 0b");
    let mut recs = agy_round(0, [("RUNNING", r2.as_str()), ("RUNNING", r3.as_str())]);
    recs.extend(agy_round(5, [("DONE", "Exit code: 0"), ("DONE", "Exit code: 0")]));
    recs.extend(agy_round(10, [("DONE", "Exit code: 0"), ("DONE", "Exit code: 0")]));
    std::fs::write(&path, lines(&recs)).unwrap();
    let mut f = Follower::new(&path, agy::factory);
    f.poll().unwrap();
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 3, "three rounds");
    assert!(turns.iter().all(|t| t.state == TurnState::Ended && t.outcome == Some(TurnOutcome::Completed)), "every round's record ended: {turns:?}");
    for id in ["t:1.0", "t:1.1"] {
        assert_eq!(tool(&f, id).state, ToolState::Running, "{id} of the first round still runs");
        assert_eq!(task(&f, id).state, TaskState::Running);
    }
    for id in ["t:6.0", "t:6.1", "t:11.0", "t:11.1"] {
        assert_eq!(tool(&f, id).state, ToolState::Succeeded);
    }
    assert!(f.projection().running_work(), "work of an earlier round runs: the conversation works");

    // One ends: the other still runs.
    append(&path, &[agy_report(15, T2, &agy_finished(T2, 0))]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.0").state, TaskState::Completed);
    assert!(f.projection().running_work());
    // The last ends, with a failing exit code: nothing runs.
    append(&path, &[agy_report(16, T3, &agy_finished(T3, 1))]);
    f.poll().unwrap();
    assert_eq!(tool(&f, "t:1.1").state, ToolState::Failed);
    assert!(matches!(tool(&f, "t:1.1").display, Some(ToolDisplay::Shell { exit_code: Some(1), .. })));
    assert_eq!(task(&f, "t:1.1").state, TaskState::Failed);
    assert!(!f.projection().running_work());
}

/// agy says a command still runs (measured: "Background command is still
/// running …", from the task): nothing ends. Then the model kills it
/// (measured: `manage_task` `kill`): agy's "was canceled" report follows;
/// the task is stopped, its call cancelled.
#[test]
fn agy_still_running_ends_nothing_and_a_kill_stops_the_task() {
    let (_home, path) = agy_file(&[
        agy_prompt(0, "build"),
        agy_rec(1, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [{"name": "run_command", "args": {"CommandLine": "make all", "WaitMsBeforeAsync": 1000}}]})),
        agy_rec(2, "GENERIC", "RUNNING", json!({"content": format!("Tool is running as a background task with task id: {T2}\nTask Description: make all")})),
        agy_rec(3, "PLANNER_RESPONSE", "DONE", json!({"content": "Building."})),
    ]);
    let mut f = Follower::new(&path, agy::factory);
    f.poll().unwrap();
    append(&path, &[
        agy_report(4, T2, "Background command is still running after 300 seconds: make all"),
        agy_rec(5, "PLANNER_RESPONSE", "DONE", json!({"content": "Still building."})),
    ]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.0").state, TaskState::Running);
    assert_eq!(tool(&f, "t:1.0").state, ToolState::Running);
    assert!(f.projection().running_work());
    assert!(f.projection().item("n:4").is_none(), "progress is model context");

    append(&path, &[
        agy_prompt(6, "stop it"),
        agy_rec(7, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [{"name": "manage_task", "args": {"Action": "kill", "TaskId": T2}}]})),
        agy_rec(8, "GENERIC", "DONE", json!({"content": format!("Task \"{T2}\" cancelled.")})),
    ]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.0").state, TaskState::Stopped);
    assert_eq!(tool(&f, "t:1.0").state, ToolState::Cancelled);
    assert!(!f.projection().running_work());
    // agy's report of the kill (measured: low priority) after it: a notice,
    // nothing more to end.
    append(&path, &[agy_report(9, T2, &format!("Task id \"{T2}\" was canceled with result:\ninvented partial output"))]);
    f.poll().unwrap();
    let ItemBody::TaskNotice(tn) = &f.projection().item("n:9").expect("a notice").body else { panic!("n:9 is not a task notice") };
    assert_eq!((tn.state.clone(), tn.launched_by.as_ref().map(|i| i.as_str())), (TaskState::Stopped, Some("t:1.0")));
    assert_eq!(task(&f, "t:1.0").state, TaskState::Stopped);
}

/// A `schedule` timer is a task too (measured: `DurationSeconds`, `Prompt`,
/// `TimerCondition`; `RUNNING` with "task id: …"). When it fires, its one
/// message is the timer's prompt, which may name another task: the timer
/// ends, the task it names does not. A timer the model kills sends no
/// report: the kill ends it.
#[test]
fn agy_timer_ends_when_it_fires_or_is_killed() {
    let t4 = "11111111-2222-4333-8444-555555555555/task-4";
    let (_home, path) = agy_file(&[
        agy_prompt(0, "build, check back later"),
        agy_rec(1, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [
            {"name": "run_command", "args": {"CommandLine": "make all", "WaitMsBeforeAsync": 1000}},
            {"name": "schedule", "args": {"DurationSeconds": 180, "Prompt": "Check on the build.", "TimerCondition": "invented"}},
            {"name": "schedule", "args": {"DurationSeconds": 300, "Prompt": "Check again.", "TimerCondition": "invented"}}]})),
        agy_rec(2, "GENERIC", "RUNNING", json!({"content": format!("Tool is running as a background task with task id: {T2}\nTask Description: make all")})),
        agy_rec(3, "GENERIC", "RUNNING", json!({"content": format!("Tool is running as a background task with task id: {T3}\nTask Description: Timer: 180 seconds")})),
        agy_rec(4, "GENERIC", "RUNNING", json!({"content": format!("Tool is running as a background task with task id: {t4}\nTask Description: Timer: 300 seconds")})),
        agy_rec(5, "PLANNER_RESPONSE", "DONE", json!({"content": "Waiting."})),
    ]);
    let mut f = Follower::new(&path, agy::factory);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.1").state, TaskState::Running);

    append(&path, &[agy_report(6, T3, &format!("Check on the build, background task {T2}.")), agy_rec(7, "PLANNER_RESPONSE", "DONE", json!({"content": "Still going."}))]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.1").state, TaskState::Completed, "the timer fired");
    assert_eq!(task(&f, "t:1.0").state, TaskState::Running, "the command its prompt names still runs");

    append(&path, &[
        agy_rec(8, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [{"name": "manage_task", "args": {"Action": "kill", "TaskId": t4}}]})),
        agy_rec(9, "GENERIC", "DONE", json!({"content": format!("Task \"{t4}\" cancelled.")})),
        agy_rec(10, "PLANNER_RESPONSE", "DONE", json!({"content": "Timer cancelled."})),
    ]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.2").state, TaskState::Stopped);
    // A kill that fails ends nothing.
    append(&path, &[
        agy_rec(11, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [{"name": "manage_task", "args": {"Action": "kill", "TaskId": T2}}]})),
        agy_rec(12, "GENERIC", "ERROR", json!({"content": "invented failure", "error": "invented failure"})),
    ]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:1.0").state, TaskState::Running);
    assert!(f.projection().running_work());
}

// ---------------------------------------------------------------------
// Codex

fn codex_file(recs: &[Value]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-0000000000f2.jsonl");
    std::fs::write(&path, lines(recs)).unwrap();
    (dir, path)
}

fn cx(t: &str, p: Value) -> Value {
    json!({"timestamp": "2026-01-01T00:00:00.000Z", "type": t, "payload": p})
}

fn codex_head() -> Vec<Value> {
    vec![
        cx("session_meta", json!({"id":"0199a0a0-0000-7000-8000-0000000000f2","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli"})),
        cx("event_msg", json!({"type":"task_started","turn_id":"t1"})),
        cx("event_msg", json!({"type":"user_message","message":"serve it"})),
        cx("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"npm run dev\"}","call_id":"call_1"})),
        cx("response_item", json!({"type":"function_call_output","call_id":"call_1","output":"Process running with session ID 7\nOutput:\nlistening"})),
        cx("event_msg", json!({"type":"agent_message","message":"The server runs.","phase":"final_answer"})),
        cx("event_msg", json!({"type":"task_complete","turn_id":"t1","duration_ms":4000})),
    ]
}

#[test]
fn codex_a_command_still_running_after_the_final_answer_is_running_work() {
    let (_d, path) = codex_file(&codex_head());
    let mut f = Follower::new(&path, codex::factory);
    f.poll().unwrap();
    assert_eq!(f.projection().turns_in_order()[0].state, TurnState::Ended);
    assert_eq!(tool(&f, "t:call_1").state, ToolState::Running, "the call returned, the command runs on");
    let t = task(&f, "t:call_1");
    assert_eq!((t.kind.clone(), t.state.clone()), (TaskKind::BackgroundShell, TaskState::Running));
    assert!(f.projection().running_work());

    // A poll that is still running changes nothing; one that says it
    // exited ends the command.
    append(&path, &[
        cx("response_item", json!({"type":"function_call","name":"write_stdin","arguments":"{\"session_id\":7,\"chars\":\"\"}","call_id":"call_2"})),
        cx("response_item", json!({"type":"function_call_output","call_id":"call_2","output":"Process running with session ID 7"})),
    ]);
    f.poll().unwrap();
    assert!(f.projection().running_work());
    append(&path, &[
        cx("response_item", json!({"type":"function_call","name":"write_stdin","arguments":"{\"session_id\":7,\"chars\":\"\"}","call_id":"call_3"})),
        cx("response_item", json!({"type":"function_call_output","call_id":"call_3","output":"Process exited with code 0\nOutput:\nbye"})),
    ]);
    f.poll().unwrap();
    assert_eq!(tool(&f, "t:call_1").state, ToolState::Succeeded);
    assert_eq!(task(&f, "t:call_1").state, TaskState::Completed);
    assert!(!f.projection().running_work());
}

#[test]
fn codex_two_commands_of_an_earlier_turn_run_under_two_finished_turns() {
    let mut recs = vec![
        cx("session_meta", json!({"id":"0199a0a0-0000-7000-8000-0000000000f2","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli"})),
        cx("event_msg", json!({"type":"task_started","turn_id":"t1"})),
        cx("event_msg", json!({"type":"user_message","message":"serve both"})),
    ];
    for (c, s) in [("call_a", 7), ("call_b", 8)] {
        recs.push(cx("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"npm run dev\"}","call_id":c})));
        recs.push(cx("response_item", json!({"type":"function_call_output","call_id":c,"output":format!("Process running with session ID {s}\nOutput:\nlistening")})));
    }
    recs.push(cx("event_msg", json!({"type":"agent_message","message":"Both run.","phase":"final_answer"})));
    recs.push(cx("event_msg", json!({"type":"task_complete","turn_id":"t1"})));
    for t in ["t2", "t3"] {
        recs.push(cx("event_msg", json!({"type":"task_started","turn_id":t})));
        recs.push(cx("event_msg", json!({"type":"user_message","message":"next"})));
        for i in 0..2 {
            let c = format!("{t}_{i}");
            recs.push(cx("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"ls\"}","call_id":c})));
            recs.push(cx("response_item", json!({"type":"function_call_output","call_id":c,"output":"Process exited with code 0\nOutput:\nok"})));
        }
        recs.push(cx("event_msg", json!({"type":"agent_message","message":"Waiting.","phase":"final_answer"})));
        recs.push(cx("event_msg", json!({"type":"task_complete","turn_id":t})));
    }
    let (_d, path) = codex_file(&recs);
    let f = read_all(&path, codex::factory).unwrap();
    assert_eq!(f.projection().turns_in_order().len(), 3);
    assert!(f.projection().turns_in_order().iter().all(|t| t.state == TurnState::Ended));
    for c in ["t:call_a", "t:call_b"] {
        assert_eq!(task(&f, c).state, TaskState::Running, "{c} of the first turn runs on");
    }
    assert!(f.projection().running_work(), "work of an earlier turn runs");
}

#[test]
fn codex_the_command_end_event_ends_a_background_command() {
    let mut recs = codex_head();
    recs.push(cx("event_msg", json!({"type":"exec_command_end","call_id":"call_1","turn_id":"t1","command":["npm","run","dev"],"cwd":"/w","exit_code":1,"aggregated_output":"crashed","status":"failed"})));
    let (_d, path) = codex_file(&recs);
    let f = read_all(&path, codex::factory).unwrap();
    assert_eq!(tool(&f, "t:call_1").state, ToolState::Failed);
    assert_eq!(task(&f, "t:call_1").state, TaskState::Failed);
    assert!(!f.projection().running_work());
}

// ---------------------------------------------------------------------
// Claude Code

fn cc(uuid: &str, parent: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
        "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// Claude Code lists its sub-agents only (03.03 §7.1): a background
/// command is no task and no running work; its launch call returned, its
/// end is a notice in the timeline.
#[test]
fn claude_a_background_command_is_no_task() {
    let recs = vec![
        cc("u1", None, json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"start the watcher"}})),
        cc("a1", Some("u1"), json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_bg","name":"Bash","input":{"command":"npm run watch","run_in_background":true}}]}})),
        cc("r1", Some("a1"), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":"Command running in background with ID: bash_1","is_error":false}]},
            "toolUseResult":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bash_1"}})),
        cc("a2", Some("r1"), json!({"type":"assistant","message":{"id":"m2","model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"The watcher runs."}]}})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let mut f = Follower::new(&path, claude::factory);
    f.poll().unwrap();
    assert_eq!(f.projection().turns_in_order()[0].state, TurnState::Ended);
    // The call itself returned (the launch succeeded).
    assert_eq!(tool(&f, "t:toolu_bg").state, ToolState::Succeeded);
    assert!(f.projection().facts().tasks.is_empty(), "{:?}", f.projection().facts().tasks);
    assert!(!f.projection().running_work());

    append(&path, &[cc("n1", Some("a2"), json!({"type":"user","origin":{"kind":"task-notification"},"message":{"role":"user",
        "content":"<task-notification>\n<task-id>bash_1</task-id>\n<tool-use-id>toolu_bg</tool-use-id>\n<status>completed</status>\n<summary>Background command \"npm run watch\" completed (exit code 0)</summary>\n</task-notification>"}}))]);
    f.poll().unwrap();
    assert!(f.projection().facts().tasks.is_empty());
    assert!(f.projection().items_in_order().iter().any(|i| matches!(&i.body, ItemBody::TaskNotice(n) if n.task_id.as_str() == "bash_1" && n.state == TaskState::Completed)));
    assert!(!f.projection().running_work());
}

#[test]
fn claude_two_background_commands_of_an_earlier_turn_are_no_work_under_two_finished_turns() {
    let mut recs = vec![
        cc("u1", None, json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"start both"}})),
        cc("a1", Some("u1"), json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_a","name":"Bash","input":{"command":"npm run a","run_in_background":true}},
                       {"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"npm run b","run_in_background":true}}]}})),
        cc("r1", Some("a1"), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_a","content":"Command running in background with ID: bash_a","is_error":false}]},
            "toolUseResult":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bash_a"}})),
        cc("r2", Some("r1"), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_b","content":"Command running in background with ID: bash_b","is_error":false}]},
            "toolUseResult":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bash_b"}})),
        cc("a2", Some("r2"), json!({"type":"assistant","message":{"id":"m2","model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Both run."}]}})),
    ];
    let mut parent = "a2".to_owned();
    for n in 0..2 {
        let u = format!("p{n}");
        recs.push(cc(&u, Some(&parent), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"next"}})));
        let a = format!("q{n}");
        recs.push(cc(&a, Some(&u), json!({"type":"assistant","message":{"id":format!("mq{n}"),"model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":format!("tx{n}"),"name":"Bash","input":{"command":"ls"}},{"type":"tool_use","id":format!("ty{n}"),"name":"Bash","input":{"command":"pwd"}}]}})));
        let r = format!("s{n}");
        recs.push(cc(&r, Some(&a), json!({"type":"user","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":format!("tx{n}"),"content":"ok","is_error":false},
            {"type":"tool_result","tool_use_id":format!("ty{n}"),"content":"/w","is_error":false}]}})));
        let e = format!("e{n}");
        recs.push(cc(&e, Some(&r), json!({"type":"assistant","message":{"id":format!("me{n}"),"model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Waiting."}]}})));
        parent = e;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert_eq!(f.projection().turns_in_order().len(), 3);
    assert!(f.projection().facts().tasks.is_empty(), "background commands are no tasks");
    assert!(!f.projection().running_work());
}

#[test]
fn a_call_left_running_in_an_older_turn_is_not_running_work() {
    // A record that never said how a call ended (no result, then a new
    // prompt): not live work.
    let recs = vec![
        cc("u1", None, json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"a"}})),
        cc("a1", Some("u1"), json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_x","name":"Bash","input":{"command":"ls"}}]}})),
        cc("u2", Some("a1"), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"b"}})),
        cc("a2", Some("u2"), json!({"type":"assistant","message":{"id":"m2","model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"ok"}]}})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert!(!f.projection().running_work());
}
