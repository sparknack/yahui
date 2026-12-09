//! Sub-agents on CONSTRUCTED rollouts (the shapes of Codex 0.170's source:
//! `multi_agents_v2/spawn.rs`, `SubAgentActivityItem`,
//! `InterAgentCommunication::to_model_input_item`, the completion message,
//! `subagent_history_start_ordinal`), placeholder values only; none is
//! copied from a real session.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use yahui_agents::{codex, read_all, Follower, Update};
use yahui_protocol::agent::*;

const PARENT: &str = "0199a0a0-0000-7000-8000-0000000000a1";
const CHILD: &str = "0199a0a0-0000-7000-8000-0000000000c1";
const TS: &str = "2026-01-01T00:00:00.000Z";

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn r(t: &str, p: Value) -> Value {
    json!({"timestamp": TS, "type": t, "payload": p})
}

/// `sessions/2026/01/01/` under a temporary `$CODEX_HOME`.
fn day(dir: &Path) -> PathBuf {
    let d = dir.join("sessions/2026/01/01");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rollout(day: &Path, thread: &str) -> PathBuf {
    day.join(format!("rollout-2026-01-01T00-00-00-{thread}.jsonl"))
}

/// A parent that spawns `/root/inventory`, gets one encrypted message and
/// its final answer, then the completion activity. `paginated`: the
/// activities are `item_completed` items, else legacy events.
fn parent_records(paginated: bool) -> Vec<Value> {
    let activity = |id: &str, kind: &str| {
        let fields = json!({"id": id, "kind": kind, "agent_thread_id": CHILD, "agent_path": "/root/inventory", "model": if kind == "started" { json!("model-x") } else { Value::Null }});
        if paginated {
            let mut item = fields.clone();
            item["type"] = json!("SubAgentActivity");
            r("event_msg", json!({"type": "item_completed", "thread_id": PARENT, "turn_id": "t1", "item": item}))
        } else {
            r("event_msg", json!({"type": "sub_agent_activity", "event_id": id, "occurred_at_ms": 0, "agent_thread_id": CHILD, "agent_path": "/root/inventory", "kind": kind, "model": fields["model"]}))
        }
    };
    vec![
        r("session_meta", json!({"id": PARENT, "timestamp": TS, "cwd": "/w", "originator": "codex_cli_rs", "cli_version": "0.1.0", "source": "cli", "model_provider": "openai"})),
        r("turn_context", json!({"turn_id": "t1", "cwd": "/w", "model": "model-x", "effort": "low"})),
        r("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
        r("event_msg", json!({"type": "user_message", "message": "count the files"})),
        r("response_item", json!({"type": "function_call", "name": "spawn_agent", "arguments": "{\"task_name\":\"inventory\",\"message\":\"Count the files.\",\"agent_type\":\"explorer\"}", "call_id": "call_s"})),
        activity("call_s", "started"),
        r("response_item", json!({"type": "function_call_output", "call_id": "call_s", "output": "{\"task_name\":\"/root/inventory\",\"nickname\":\"Robie\"}"})),
        // A progress message whose payload is encrypted in the record.
        r("response_item", json!({"type": "agent_message", "author": "/root/inventory", "recipient": "/root",
            "content": [{"type": "input_text", "text": "Message Type: MESSAGE\nTask name: /root\nSender: /root/inventory\nPayload:\n"}, {"type": "encrypted_content", "encrypted_content": "opaque"}]})),
        // A parent's message to the child (plain).
        r("response_item", json!({"type": "agent_message", "author": "/root", "recipient": "/root/inventory",
            "content": [{"type": "input_text", "text": "Message Type: MESSAGE\nTask name: /root/inventory\nSender: /root\nPayload:\n{\"also\": \"count dirs\"}"}]})),
        r("response_item", json!({"type": "agent_message", "author": "/root/inventory", "recipient": "/root",
            "content": [{"type": "input_text", "text": "Message Type: FINAL_ANSWER\nTask name: /root\nSender: /root/inventory\nPayload:\nFound 3 files."}]})),
        activity("subagent-completed-t9", "completed"),
        r("event_msg", json!({"type": "agent_message", "message": "Three files.", "phase": "final_answer"})),
        r("event_msg", json!({"type": "task_complete", "turn_id": "t1"})),
    ]
}

/// The child's rollout: its parent's context copied first (two records
/// before `subagent_history_start_ordinal`), then its own work.
fn child_records() -> Vec<Value> {
    let o = |n: u64, mut v: Value| {
        v["ordinal"] = json!(n);
        v
    };
    vec![
        o(0, r("session_meta", json!({"id": CHILD, "timestamp": TS, "cwd": "/w", "originator": "codex_cli_rs", "cli_version": "0.1.0", "parent_thread_id": PARENT, "thread_source": "subagent", "subagent_history_start_ordinal": 3,
            "source": {"subagent": {"thread_spawn": {"parent_thread_id": PARENT, "depth": 1, "agent_path": "/root/inventory"}}}}))),
        o(1, r("event_msg", json!({"type": "user_message", "message": "the parent's prompt"}))),
        o(2, r("event_msg", json!({"type": "agent_message", "message": "the parent's answer", "phase": "final_answer"}))),
        o(3, r("turn_context", json!({"turn_id": "c1", "cwd": "/w", "model": "model-x"}))),
        o(4, r("event_msg", json!({"type": "task_started", "turn_id": "c1"}))),
        o(5, r("response_item", json!({"type": "agent_message", "author": "/root", "recipient": "/root/inventory",
            "content": [{"type": "input_text", "text": "Message Type: NEW_TASK\nTask name: /root/inventory\nSender: /root\nPayload:\nCount the files."}]}))),
        o(6, r("event_msg", json!({"type": "agent_message", "message": "Found 3 files.", "phase": "final_answer"}))),
        o(7, r("event_msg", json!({"type": "task_complete", "turn_id": "c1"}))),
    ]
}

fn peers(f: &Follower) -> Vec<PeerMessage> {
    f.projection()
        .items_in_order()
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::PeerMessage(m) => Some(m.clone()),
            _ => None,
        })
        .collect()
}

fn check_parent(f: &Follower, child_path: &Path) {
    assert!(f.stats().balanced(), "{:?}", f.stats());
    assert!(f.stats().unsupported.is_empty(), "{:?}", f.stats().unsupported);
    let task = f.projection().facts().tasks.get("call_s").expect("the spawn's task");
    // Finished: the completion activity (and the final answer) end it.
    assert_eq!(task.state, TaskState::Completed);
    assert_eq!(task.summary.as_ref().and_then(|b| b.text.as_deref()), Some("Found 3 files."));
    assert_eq!(task.title.as_deref(), Some("inventory"));
    let agent = task.agent.as_ref().unwrap();
    assert_eq!((agent.name.as_deref(), agent.agent_type.as_deref()), (Some("Robie"), Some("explorer")));
    assert_eq!(task.model.as_deref(), Some("model-x"));
    // The child thread's rollout is the task's child conversation.
    let kids = f.children();
    assert_eq!(kids.len(), 1);
    assert_eq!((kids[0].key.as_str(), kids[0].path.as_path()), (CHILD, child_path));
    assert_eq!(kids[0].launched_by.as_ref().map(|i| i.as_str()), Some("t:call_s"));
    // Messages: header fields apart, payload as the body, linked to the task.
    let m = peers(f);
    assert_eq!(m.len(), 3);
    assert_eq!((m[0].from.as_deref(), m[0].to.as_deref(), m[0].message_type.as_deref()), (Some("/root/inventory"), Some("/root"), Some("MESSAGE")));
    assert_eq!((m[0].encrypted, m[0].body.is_none()), (Some(true), true));
    assert_eq!(m[1].body.as_ref().and_then(|b| b.text.as_deref()), Some("{\"also\": \"count dirs\"}"));
    assert_eq!(m[1].to.as_deref(), Some("/root/inventory"));
    assert_eq!(m[2].message_type.as_deref(), Some("FINAL_ANSWER"));
    assert!(m.iter().all(|x| x.task_id.as_ref().map(|t| t.as_str()) == Some("call_s")));
    // One notice: finished (the start is the launch row's).
    let notices: Vec<TaskNotice> = f
        .projection()
        .items_in_order()
        .iter()
        .filter_map(|i| match &i.body {
            ItemBody::TaskNotice(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1);
    assert_eq!((notices[0].task_id.as_str(), notices[0].state.clone()), ("call_s", TaskState::Completed));
    assert_eq!(notices[0].launched_by.as_ref().map(|i| i.as_str()), Some("t:call_s"));
    // The launch row is a task display, in the turn.
    let ItemBody::ToolCall(t) = &f.projection().item("t:call_s").unwrap().body else { panic!() };
    assert!(matches!(&t.display, Some(ToolDisplay::Task { .. })));
}

#[test]
fn codex_v2_subagent_legacy_events_link_the_child_and_end_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let day = day(dir.path());
    let (parent, child) = (rollout(&day, PARENT), rollout(&day, CHILD));
    std::fs::write(&child, lines(&child_records())).unwrap();
    std::fs::write(&parent, lines(&parent_records(false))).unwrap();
    check_parent(&read_all(&parent, codex::factory).unwrap(), &child);
}

#[test]
fn codex_v2_subagent_paginated_items_link_the_child_and_end_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let day = day(dir.path());
    let (parent, child) = (rollout(&day, PARENT), rollout(&day, CHILD));
    std::fs::write(&child, lines(&child_records())).unwrap();
    std::fs::write(&parent, lines(&parent_records(true))).unwrap();
    check_parent(&read_all(&parent, codex::factory).unwrap(), &child);
}

/// The running state: before the completion the task runs (the launch call
/// itself returned at once), and it ends when the completion is appended.
#[test]
fn codex_subagent_runs_until_its_completion_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let day = day(dir.path());
    let (parent, child) = (rollout(&day, PARENT), rollout(&day, CHILD));
    let all = parent_records(true);
    // Up to the encrypted progress message.
    std::fs::write(&parent, lines(&all[..8])).unwrap();
    let mut f = Follower::new(&parent, codex::factory);
    assert!(matches!(f.poll().unwrap(), Update::Changes(_)));
    let task = f.projection().facts().tasks.get("call_s").unwrap();
    assert_eq!(task.state, TaskState::Running);
    let ItemBody::ToolCall(t) = &f.projection().item("t:call_s").unwrap().body else { panic!() };
    assert_eq!(t.state, ToolState::Succeeded);
    // The child's rollout appears after the spawn was read: found later.
    assert!(f.children().is_empty());
    std::fs::write(&child, lines(&child_records())).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2100));
    let _ = f.poll().unwrap();
    assert_eq!(f.children().len(), 1);
    // The rest: the final answer and the completion.
    std::fs::write(&parent, lines(&all)).unwrap();
    let _ = f.poll().unwrap();
    assert_eq!(f.projection().facts().tasks.get("call_s").unwrap().state, TaskState::Completed);
}

/// An interrupted sub-agent ends interrupted; a sub-agent this file did not
/// launch keeps the record's own notice.
#[test]
fn codex_subagent_interrupted_and_foreign_activity() {
    let dir = tempfile::tempdir().unwrap();
    let day = day(dir.path());
    let parent = rollout(&day, PARENT);
    let mut recs = parent_records(false)[..7].to_vec();
    recs.push(r("event_msg", json!({"type": "sub_agent_activity", "event_id": "call_i", "agent_thread_id": CHILD, "agent_path": "/root/inventory", "kind": "interrupted"})));
    recs.push(r("event_msg", json!({"type": "sub_agent_activity", "event_id": "x", "agent_thread_id": "0199a0a0-0000-7000-8000-0000000000ff", "agent_path": "/root/other", "kind": "started"})));
    std::fs::write(&parent, lines(&recs)).unwrap();
    let f = read_all(&parent, codex::factory).unwrap();
    assert_eq!(f.projection().facts().tasks.get("call_s").unwrap().state, TaskState::Interrupted);
    let notices = f.projection().items_in_order().iter().filter(|i| matches!(i.body, ItemBody::TaskNotice(_))).count();
    assert_eq!(notices, 2);
}

/// The child's own rollout hides the context copied from its parent.
#[test]
fn codex_subagent_rollout_hides_the_inherited_context() {
    let dir = tempfile::tempdir().unwrap();
    let day = day(dir.path());
    let child = rollout(&day, CHILD);
    std::fs::write(&child, lines(&child_records())).unwrap();
    let f = read_all(&child, codex::factory).unwrap();
    assert_eq!(f.stats().hidden.get("inherited_context"), Some(&2));
    let users = f.projection().items_in_order().iter().filter(|i| matches!(i.body, ItemBody::UserMessage(_))).count();
    assert_eq!(users, 0);
    let m = peers(&f);
    assert_eq!((m.len(), m[0].message_type.as_deref()), (1, Some("NEW_TASK")));
    assert_eq!(m[0].body.as_ref().and_then(|b| b.text.as_deref()), Some("Count the files."));
}

// ---------------------------------------------------------------------
// Messages to a sub-agent after it started (Codex 0.172 source:
// `multi_agents_v2/send_message.rs` is QueueOnly, `followup_task.rs` is
// TriggerTurn; both write `SubAgentActivity(kind: interacted)` with the
// call's id). A `send_message` to a finished sub-agent was observed in
// 0.172: no new turn of the child followed.

const LATER: &str = "2026-01-01T00:05:00.000Z";

fn later(t: &str, p: Value) -> Value {
    json!({"timestamp": LATER, "type": t, "payload": p})
}

/// One `SubAgentActivity` for the child, as a paginated item or a legacy event.
fn activity(id: &str, kind: &str, paginated: bool) -> Value {
    if paginated {
        later("event_msg", json!({"type": "item_completed", "thread_id": PARENT, "turn_id": "t2",
            "item": {"type": "SubAgentActivity", "id": id, "kind": kind, "agent_thread_id": CHILD, "agent_path": "/root/inventory"}}))
    } else {
        later("event_msg", json!({"type": "sub_agent_activity", "event_id": id, "occurred_at_ms": 0, "agent_thread_id": CHILD, "agent_path": "/root/inventory", "kind": kind}))
    }
}

/// A later parent turn that calls `tool` (`call_m`) on the child; the
/// `interacted` activity carries `activity_id` (the call's id when linked).
fn message_turn(tool: &str, activity_id: &str, paginated: bool) -> Vec<Value> {
    vec![
        later("turn_context", json!({"turn_id": "t2", "cwd": "/w", "model": "model-x", "effort": "low"})),
        later("event_msg", json!({"type": "task_started", "turn_id": "t2"})),
        later("event_msg", json!({"type": "user_message", "message": "tell it one more thing"})),
        later("response_item", json!({"type": "function_call", "name": tool, "arguments": "{\"target\":\"/root/inventory\",\"message\":\"Also count dirs.\"}", "call_id": "call_m"})),
        activity(activity_id, "interacted", paginated),
        later("response_item", json!({"type": "function_call_output", "call_id": "call_m", "output": "{}"})),
        later("event_msg", json!({"type": "agent_message", "message": "Sent.", "phase": "final_answer"})),
        later("event_msg", json!({"type": "task_complete", "turn_id": "t2"})),
    ]
}

fn read(recs: &[Value]) -> Follower {
    let dir = tempfile::tempdir().unwrap();
    let parent = rollout(&day(dir.path()), PARENT);
    std::fs::write(&parent, lines(recs)).unwrap();
    read_all(&parent, codex::factory).unwrap()
}

fn child_task(f: &Follower) -> Task {
    f.projection().facts().tasks.get("call_s").expect("the spawn's task").clone()
}

/// started → completed → FINAL_ANSWER → `send_message` → interacted: the
/// task stays completed with its end time, and nothing runs (an idle pane
/// is not held at `background_work`).
#[test]
fn codex_send_message_to_a_finished_subagent_keeps_it_completed() {
    for paginated in [true, false] {
        let mut recs = parent_records(paginated);
        recs.extend(message_turn("send_message", "call_m", paginated));
        let f = read(&recs);
        let task = child_task(&f);
        assert_eq!(task.state, TaskState::Completed, "paginated: {paginated}");
        assert_eq!(task.ended_at.as_deref(), Some(TS), "paginated: {paginated}");
        assert!(!f.projection().running_work(), "paginated: {paginated}");
    }
}

/// `followup_task` starts a new turn of the child: the completed task runs
/// again, and a later completion ends it.
#[test]
fn codex_followup_task_reopens_a_finished_subagent_until_it_completes() {
    let mut recs = parent_records(true);
    recs.extend(message_turn("followup_task", "call_m", true));
    let f = read(&recs);
    let task = child_task(&f);
    assert_eq!((task.state, task.ended_at), (TaskState::Running, None));
    assert!(f.projection().running_work());
    recs.push(activity("subagent-completed-t3", "completed", true));
    let f = read(&recs);
    let task = child_task(&f);
    assert_eq!((task.state, task.ended_at.as_deref()), (TaskState::Completed, Some(LATER)));
    assert!(!f.projection().running_work());
}

/// An `interacted` whose id names no call of this file proves no new turn:
/// the completed task stays completed.
#[test]
fn codex_unlinked_interaction_keeps_a_subagent_completed() {
    let mut recs = parent_records(true);
    recs.extend(message_turn("send_message", "call_unknown", true));
    let f = read(&recs);
    let task = child_task(&f);
    assert_eq!((task.state, task.ended_at.as_deref()), (TaskState::Completed, Some(TS)));
    assert!(!f.projection().running_work());
}

/// A message to a sub-agent that still runs keeps it running.
#[test]
fn codex_send_message_to_a_running_subagent_keeps_it_running() {
    let mut recs = parent_records(true)[..8].to_vec();
    recs.extend(message_turn("send_message", "call_m", true));
    let f = read(&recs);
    let task = child_task(&f);
    assert_eq!((task.state, task.ended_at), (TaskState::Running, None));
    assert!(f.projection().running_work());
}
