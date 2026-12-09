//! Claude Code background work whose end the reader did not match (a
//! reported case: above the composer "4 running" with an elapsed time of
//! hours, and "26 background tasks" with a spinner, in a session where
//! nothing ran).
//!
//! Every record here is CONSTRUCTED with invented text and ids. The record
//! shapes were measured on two real Claude Code sessions (structure only:
//! keys, types, enum values, tag names; no content):
//! - a background command stopped with `TaskStop` gets no
//!   `<task-notification>` at all: the call's result, `toolUseResult
//!   {message, task_id, task_type: "local_bash", command}`, is the only
//!   record of its end (four of four in one session);
//! - a background agent stopped with `TaskStop` (`task_type:
//!   "local_agent"`, `task_id` the agent id) gets a `killed` notification,
//!   queued before the call's result;
//! - a `task_status` attachment names a background agent by its agent id
//!   (`taskId`), with `taskType: "local_agent"`, `status`, `description`,
//!   `deltaSummary`, `outputFilePath`, `canContinueAgent`;
//! - an agent resumed by `SendMessage` (its result `{success, message,
//!   pin, resumedAgentId, revivedAgentId}`) ends again with a notification
//!   whose `<task-id>` is the agent id and whose `<tool-use-id>` is the
//!   `SendMessage` call.

use serde_json::{json, Value};
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

const AT: &str = "2026-01-01T00:00:00.000Z";
const LATER: &str = "2026-01-01T00:05:00.000Z";
const STOP: &str = "2026-01-01T00:09:00.000Z";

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

fn call(uuid: &str, parent: &str, ts: &str, msg: &str, id: &str, name: &str, input: Value) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"assistant","message":{"id": msg,"model":"x","role":"assistant","stop_reason":"tool_use",
        "content":[{"type":"tool_use","id": id,"name": name,"input": input}]}}))
}

fn result(uuid: &str, parent: &str, ts: &str, id: &str, text: &str, tur: Value) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id": id,"content": text,"is_error":false}]},
        "toolUseResult": tur}))
}

fn answer(uuid: &str, parent: &str, ts: &str, msg: &str, text: &str) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"assistant","message":{"id": msg,"model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text": text}]}}))
}

fn enqueue(ts: &str, block: &str) -> Value {
    json!({"type": "queue-operation", "operation": "enqueue", "timestamp": ts, "sessionId": "s1", "content": block})
}

/// A turn that starts a background command (`toolu_bg`, task `bash_9`)
/// and ends while it runs.
fn launched_command() -> Vec<Value> {
    vec![
        prompt("u1", None, AT, "build the docs in the background"),
        call("a1", "u1", AT, "m1", "toolu_bg", "Bash", json!({"command":"make docs","run_in_background":true})),
        result("r1", "a1", AT, "toolu_bg", "Command running in background with ID: bash_9", json!({"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bash_9"})),
        answer("a2", "r1", AT, "m2", "The docs build."),
    ]
}

/// A turn that starts a background agent (`toolu_agent`, agent `ag-71`)
/// and ends while it runs.
fn launched_agent() -> Vec<Value> {
    vec![
        prompt("u1", None, AT, "survey the parser in the background"),
        call("a1", "u1", AT, "m1", "toolu_agent", "Agent", json!({"description":"Survey the parser","prompt":"look","subagent_type":"Explore","run_in_background":true})),
        result("r1", "a1", AT, "toolu_agent", "Async agent launched", json!({"status":"async_launched","agentId":"ag-71","isAsync":true,"description":"Survey the parser","prompt":"look","outputFile":"/tmp/example/ag-71.output","canContinueAgent":true,"canReadOutputFile":true})),
        answer("a2", "r1", AT, "m2", "It runs in the background."),
    ]
}

/// A later turn in which the model stops `task` with `TaskStop`.
fn stopped(task: &str, kind: &str, parent: &str) -> Vec<Value> {
    vec![
        prompt("u2", Some(parent), STOP, "stop it"),
        call("a3", "u2", STOP, "m3", "toolu_stop", "TaskStop", json!({"task_id": task})),
        result("r3", "a3", STOP, "toolu_stop", "Successfully stopped task", json!({"message":"Successfully stopped task","task_id": task,"task_type": kind,"command":"make docs"})),
        answer("a4", "r3", STOP, "m4", "Stopped."),
    ]
}

fn command_done(status: &str) -> String {
    format!(
        "<task-notification>\n<task-id>bash_9</task-id>\n<tool-use-id>toolu_bg</tool-use-id>\n<output-file>/tmp/example/bash_9.output</output-file>\n<status>{status}</status>\n<summary>Background command \"make docs\" {status}</summary>\n</task-notification>"
    )
}

fn agent_note(call: &str, status: &str) -> String {
    format!(
        "<task-notification>\n<task-id>ag-71</task-id>\n<tool-use-id>{call}</tool-use-id>\n<output-file>/tmp/example/ag-71.output</output-file>\n<status>{status}</status>\n<summary>Agent \"Survey the parser\" {status}</summary>\n<note>Invented note.</note>\n<result>Invented result.</result>\n</task-notification>"
    )
}

fn read(recs: &[Value]) -> (tempfile::TempDir, Follower) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    (dir, f)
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

/// A background command is no task (Claude Code lists its sub-agents
/// only, 03.03 §7.1): neither while it runs, nor after its end or a stop.
#[test]
fn a_background_command_is_no_task_and_its_stop_makes_none() {
    let (_dir, f) = read(&launched_command());
    assert!(f.projection().facts().tasks.is_empty(), "{:?}", f.projection().facts().tasks);
    // No notification follows the stop: the result is the end.
    let mut recs = launched_command();
    recs.extend(stopped("bash_9", "local_bash", "a2"));
    let (_dir, f) = read(&recs);
    assert!(f.projection().facts().tasks.is_empty());
    assert!(!f.projection().running_work(), "nothing runs");
    // Finished on its own, then stopped.
    let mut recs = launched_command();
    recs.push(enqueue(LATER, &command_done("completed")));
    recs.extend(stopped("bash_9", "local_bash", "a2"));
    let (_dir, f) = read(&recs);
    assert!(f.projection().facts().tasks.is_empty());
}

#[test]
fn a_stop_after_the_end_keeps_the_end() {
    // An agent: its `killed` notification is queued before the stop's result.
    let mut recs = launched_agent();
    recs.push(prompt("u2", Some("a2"), STOP, "stop it"));
    recs.push(call("a3", "u2", STOP, "m3", "toolu_stop", "TaskStop", json!({"task_id":"ag-71"})));
    recs.push(enqueue(LATER, &agent_note("toolu_agent", "killed")));
    recs.push(result("r3", "a3", STOP, "toolu_stop", "Successfully stopped task", json!({"message":"Successfully stopped task","task_id":"ag-71","task_type":"local_agent","command":"Survey the parser"})));
    let (_dir, f) = read(&recs);
    let t = task(&f, "t:toolu_agent");
    assert_eq!((t.state, t.ended_at.as_deref()), (TaskState::Stopped, Some(LATER)));
}

#[test]
fn a_task_status_names_a_background_agent_by_its_agent_id() {
    let mut recs = launched_agent();
    recs.push(cc("s1", Some("a2"), LATER, json!({"type":"attachment","attachment":{"type":"task_status","taskId":"ag-71","taskType":"local_agent",
        "status":"completed","description":"Survey the parser","deltaSummary":"Invented summary.","outputFilePath":"/tmp/example/ag-71.output","canContinueAgent":true}})));
    let (_dir, f) = read(&recs);
    let t = task(&f, "t:toolu_agent");
    assert_eq!((t.state, t.ended_at.as_deref()), (TaskState::Completed, Some(LATER)), "the status ends the agent");
    assert!(!f.projection().running_work());
    let notice = f
        .projection()
        .items_in_order()
        .into_iter()
        .find_map(|i| match &i.body {
            ItemBody::TaskNotice(n) => Some(n.clone()),
            _ => None,
        })
        .expect("a task notice");
    assert_eq!(notice.launched_by.as_ref().map(|l| l.as_str()), Some("t:toolu_agent"), "the notice names its task's launch");
}

#[test]
fn a_resumed_agent_ends_by_the_notification_of_its_resume() {
    // Ended, resumed by a message, ended again: the second notification
    // names the `SendMessage` call, not the launch.
    let mut recs = launched_agent();
    recs.push(enqueue(LATER, &agent_note("toolu_agent", "completed")));
    recs.push(prompt("u2", Some("a2"), LATER, "ask it one more thing"));
    recs.push(call("a3", "u2", LATER, "m3", "toolu_send", "SendMessage", json!({"to":"ag-71","summary":"one more","message":"look again"})));
    recs.push(result("r3", "a3", LATER, "toolu_send", "Message sent", json!({"success":true,"message":"Message sent","pin":{"id":"ag-71"},"resumedAgentId":"ag-71","revivedAgentId":"ag-71"})));
    recs.push(answer("a4", "r3", LATER, "m4", "Asked."));
    recs.push(enqueue(STOP, &agent_note("toolu_send", "failed")));
    let (_dir, f) = read(&recs);
    let t = task(&f, "t:toolu_agent");
    assert_eq!((t.state, t.ended_at.as_deref()), (TaskState::Failed, Some(STOP)), "the resumed agent's end is its task's");
}
