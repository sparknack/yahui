//! A Claude Code background agent resumed with `SendMessage` (a reported
//! case: the terminal showed two background agents running, the chat one;
//! the other had stopped on an API error and the main agent had resumed
//! it, but its task stayed failed).
//!
//! Every record here is CONSTRUCTED with invented text and ids. The record
//! shapes were measured on one real Claude Code 2.1.332 session (structure
//! only: keys, types, enum values, tag names; no content):
//! - `Agent` with `run_in_background`: the result's `toolUseResult` is
//!   `{status: "async_launched", agentId, isAsync, description, prompt,
//!   outputFile, canContinueAgent, canReadOutputFile, resolvedModel}`;
//! - the agent's end: a `<task-notification>` (`<task-id>` the agent id,
//!   `<tool-use-id>` the `Agent` call, `<status>failed</status>` after an
//!   API rate limit), queued (`enqueue`), then `dequeue` and a `user`
//!   record with `origin.kind: "task-notification"`;
//! - `SendMessage` (input `{to, message, summary, type, recipient,
//!   recipient_kind, content}`, `to` the agent id): to an agent that had
//!   ended, the result is `{success: true, message: "Resuming agent <id>",
//!   pin {id, name, ref}, resumedAgentId, revivedAgentId}` (both ids the
//!   agent's); to an agent still running, `{success: true, message:
//!   "Message queued for …", pin}` and no agent id;
//! - the resumed agent's next end: a notification whose `<task-id>` is the
//!   agent id and whose `<tool-use-id>` is the `SendMessage` call, or none
//!   (both seen), in the same carriers.

use serde_json::{json, Value};
use std::io::Write as _;
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

const AT: &str = "2026-01-01T00:00:00.000Z";
const FAILED_AT: &str = "2026-01-01T00:20:00.000Z";
const RESUMED_AT: &str = "2026-01-01T02:30:00.000Z";
const DONE_AT: &str = "2026-01-01T02:45:00.000Z";

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn append(path: &std::path::Path, vals: &[Value]) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(lines(vals).as_bytes()).unwrap();
}

fn cc(uuid: &str, parent: Option<&str>, ts: &str, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
        "timestamp": ts, "cwd": "/w", "version": "2.1.332", "userType": "external"});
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
    cc(uuid, Some(parent), ts, json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id": id,"content": text}]},
        "toolUseResult": tur}))
}

fn answer(uuid: &str, parent: &str, ts: &str, msg: &str, text: &str) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"assistant","message":{"id": msg,"model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text": text}]}}))
}

fn queue(op: &str, ts: &str, block: Option<&str>) -> Value {
    let mut v = json!({"type": "queue-operation", "operation": op, "timestamp": ts, "sessionId": "s1"});
    if let Some(b) = block {
        v["content"] = json!(b);
    }
    v
}

fn delivered(uuid: &str, parent: &str, ts: &str, block: &str) -> Value {
    cc(uuid, Some(parent), ts, json!({"type":"user","origin":{"kind":"task-notification","producer":"session-task","runId":"run-1"},
        "promptSource":"system","turnOrigin":"task_notification","permissionMode":"default",
        "message":{"role":"user","content": block}}))
}

/// The agent's end as Claude Code writes the block. `call`: its
/// `<tool-use-id>`, if any; `result`: what it handed back (an end's
/// result and usage differ from any other end's).
fn note(call: Option<&str>, status: &str, result: &str) -> String {
    let call = call.map(|c| format!("<tool-use-id>{c}</tool-use-id>\n")).unwrap_or_default();
    format!(
        "<task-notification>\n<task-id>ag-71</task-id>\n{call}<output-file>/tmp/example/ag-71.output</output-file>\n<status>{status}</status>\n<summary>Agent \"Check the parser\" {status}</summary>\n<note>Invented note.</note>\n<result>{result}</result>\n<usage><subagent_tokens>900</subagent_tokens>\n<tool_uses>4</tool_uses>\n<duration_ms>{}</duration_ms></usage>\n</task-notification>",
        result.len() * 1000
    )
}

/// A turn that starts a background agent (`toolu_agent`, agent `ag-71`)
/// and ends while it runs.
fn launched() -> Vec<Value> {
    vec![
        prompt("u1", None, AT, "check the parser in the background"),
        call("a1", "u1", AT, "m1", "toolu_agent", "Agent", json!({"description":"Check the parser","prompt":"look","subagent_type":"general-purpose","run_in_background":true,"model":"x","effort":"high"})),
        result("r1", "a1", AT, "toolu_agent", "Async agent launched successfully.", json!({"status":"async_launched","agentId":"ag-71","isAsync":true,"description":"Check the parser","prompt":"look",
            "outputFile":"/tmp/example/ag-71.output","canContinueAgent":true,"canReadOutputFile":true,"resolvedModel":"x"})),
        answer("a2", "r1", AT, "m2", "It runs in the background."),
    ]
}

/// The agent stops on an API error: its `failed` end, queued, then
/// delivered as a turn the main agent answers.
fn failed(parent: &str) -> Vec<Value> {
    let block = note(Some("toolu_agent"), "failed", "Agent terminated early: an invented API error.");
    vec![
        queue("enqueue", FAILED_AT, Some(&block)),
        queue("dequeue", FAILED_AT, None),
        delivered("nf", parent, FAILED_AT, &block),
        answer("af", "nf", FAILED_AT, "mf", "It stopped on an API error."),
    ]
}

/// A `SendMessage` to the agent (`id` its call). `resumes`: the agent had
/// ended and is resumed; else it runs and the message is only queued.
fn send(n: u32, parent: &str, ts: &str, id: &str, resumes: bool) -> Vec<Value> {
    let tur = if resumes {
        json!({"success":true,"message":"Resuming agent ag-71","pin":{"id":"ag-71","name":"Check the parser","ref":"ag-71"},"resumedAgentId":"ag-71","revivedAgentId":"ag-71"})
    } else {
        json!({"success":true,"message":"Message queued for the agent; it reads it at its next step.","pin":{"id":"ag-71","name":"Check the parser","ref":"ag-71"}})
    };
    let text = tur["message"].as_str().unwrap().to_owned();
    vec![
        prompt(&format!("u{n}"), Some(parent), ts, "carry on with the parser"),
        call(&format!("a{n}"), &format!("u{n}"), ts, &format!("m{n}"), id, "SendMessage", json!({"to":"ag-71","message":"Go on where you stopped.","summary":"go on","type":"message","recipient":"ag-71","recipient_kind":"agent","content":"Go on where you stopped."})),
        result(&format!("r{n}"), &format!("a{n}"), ts, id, &text, tur),
        answer(&format!("b{n}"), &format!("r{n}"), ts, &format!("mb{n}"), "Sent."),
    ]
}

fn read(recs: &[Value]) -> (tempfile::TempDir, std::path::PathBuf, Follower) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    (dir, path, f)
}

/// The agent's task: there is exactly one, the launch's.
fn task(f: &Follower) -> Task {
    let tasks = &f.projection().facts().tasks;
    assert_eq!(tasks.len(), 1, "one task, never a second for the resume: {tasks:?}");
    let t = tasks.values().next().unwrap().clone();
    assert_eq!((t.id.as_str(), t.launched_by.as_ref().map(|l| l.as_str())), ("toolu_agent", Some("t:toolu_agent")), "the launch's own entry");
    t
}

fn state(f: &Follower) -> (TaskState, Option<String>, Option<String>) {
    let t = task(f);
    (t.state, t.started_at, t.ended_at)
}

#[test]
fn an_agent_resumed_after_an_api_error_runs_until_its_next_end() {
    let mut recs = launched();
    recs.extend(failed("a2"));
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(state(&f), (TaskState::Failed, Some(AT.into()), Some(FAILED_AT.into())));
    assert!(!f.projection().running_work());

    // Resumed: running again, from the resume, with no end.
    append(&path, &send(4, "af", RESUMED_AT, "toolu_send", true));
    f.poll().unwrap();
    assert_eq!(state(&f), (TaskState::Running, Some(RESUMED_AT.into()), None), "the resumed agent runs");
    assert!(f.projection().running_work(), "the conversation's background work runs");
    assert_eq!(task(&f).kind, TaskKind::BackgroundAgent);

    // Its next end (naming the `SendMessage` call) ends it.
    let block = note(Some("toolu_send"), "completed", "The parser is fine.");
    append(&path, &[queue("enqueue", DONE_AT, Some(&block)), queue("dequeue", DONE_AT, None), delivered("n2", "b4", DONE_AT, &block)]);
    f.poll().unwrap();
    assert_eq!(state(&f), (TaskState::Completed, Some(RESUMED_AT.into()), Some(DONE_AT.into())));
    assert!(!f.projection().running_work());
    assert!(f.stats().balanced(), "{:?}", f.stats());
}

#[test]
fn a_message_to_a_running_agent_changes_nothing() {
    let mut recs = launched();
    recs.extend(send(3, "a2", RESUMED_AT, "toolu_send", false));
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(state(&f), (TaskState::Running, Some(AT.into()), None), "still the launch's run");

    // A queued message to an agent that has ended (no agent id in the
    // result) does not start it either.
    append(&path, &failed("b3"));
    append(&path, &send(5, "af", DONE_AT, "toolu_send2", false));
    f.poll().unwrap();
    assert_eq!(state(&f), (TaskState::Failed, Some(AT.into()), Some(FAILED_AT.into())));
}

#[test]
fn a_resumed_agent_that_fails_again_is_failed_and_can_be_resumed_again() {
    let mut recs = launched();
    recs.extend(failed("a2"));
    recs.extend(send(4, "af", RESUMED_AT, "toolu_send", true));
    // The second end, without a `<tool-use-id>` (seen too).
    let again = note(None, "failed", "Agent terminated early: another invented API error.");
    recs.extend([queue("enqueue", DONE_AT, Some(&again)), queue("dequeue", DONE_AT, None), delivered("n2", "b4", DONE_AT, &again), answer("a5", "n2", DONE_AT, "m5", "It stopped again.")]);
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(state(&f), (TaskState::Failed, Some(RESUMED_AT.into()), Some(DONE_AT.into())), "the second failure ends the resumed run");

    const LAST: &str = "2026-01-01T03:00:00.000Z";
    append(&path, &send(6, "a5", LAST, "toolu_send2", true));
    f.poll().unwrap();
    assert_eq!(state(&f), (TaskState::Running, Some(LAST.into()), None), "resumed a second time");
}

#[test]
fn an_earlier_end_delivered_after_the_resume_leaves_it_running() {
    // The end is queued, the agent is resumed before the queued end is
    // delivered (one turn stops it and messages it), then that end's
    // delivery: the same end again, not the resumed run's.
    let block = note(Some("toolu_agent"), "failed", "Agent terminated early: an invented API error.");
    let mut recs = launched();
    recs.push(queue("enqueue", FAILED_AT, Some(&block)));
    recs.extend(send(3, "a2", RESUMED_AT, "toolu_send", true));
    recs.extend([queue("dequeue", RESUMED_AT, None), delivered("n1", "b3", RESUMED_AT, &block)]);
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(state(&f), (TaskState::Running, Some(RESUMED_AT.into()), None), "the earlier end is not the resumed run's");

    let done = note(None, "completed", "The parser is fine.");
    append(&path, &[queue("enqueue", DONE_AT, Some(&done))]);
    f.poll().unwrap();
    assert_eq!(state(&f), (TaskState::Completed, Some(RESUMED_AT.into()), Some(DONE_AT.into())));
}
