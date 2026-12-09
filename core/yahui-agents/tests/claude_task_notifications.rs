//! Claude Code's `<task-notification>` (a reported case: a finished
//! background agent's notification sat above the composer as a message
//! "At agent", raw XML). The notification is Claude Code's own event: it
//! ends the task it names and is never a held message or a user prompt.
//!
//! Every record here is CONSTRUCTED with invented text and ids. The record
//! shapes (fields, tags, order of records) were measured on one real
//! Claude Code session (structure only, no content): a notification is
//! queued as a `queue-operation` `enqueue` whose `content` is the block,
//! then `dequeue` (no content, no id) and a `user` record with `origin`
//! `{kind: "task-notification", producer, runId}`, `promptSource: "system"`,
//! `turnOrigin: "task_notification"`; or `remove` (with its content and a
//! `reason`) and no delivery record; or, inside a running turn, a
//! `queued_command` attachment with `commandMode: "task-notification"`.
//! A background agent's block often has no `<tool-use-id>`; a monitor's
//! event has `<event>` and no `<status>`. The two variants without an
//! `origin` (older versions) are inferred.

use serde_json::{json, Value};
use std::io::Write as _;
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn append(path: &std::path::Path, vals: &[Value]) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(lines(vals).as_bytes()).unwrap();
}

const AT: &str = "2026-01-01T00:00:00.000Z";
const LATER: &str = "2026-01-01T00:05:00.000Z";

fn cc(uuid: &str, parent: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
        "timestamp": AT, "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn queue(op: &str, content: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"type": "queue-operation", "operation": op, "timestamp": LATER, "sessionId": "s1"});
    if let Some(c) = content {
        v["content"] = json!(c);
    }
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// A background agent's end, as Claude Code writes the block.
fn agent_done(task: &str, call: Option<&str>) -> String {
    let call = call.map(|c| format!("<tool-use-id>{c}</tool-use-id>\n")).unwrap_or_default();
    format!(
        "<task-notification>\n<task-id>{task}</task-id>\n{call}<output-file>/tmp/example/{task}.output</output-file>\n<status>completed</status>\n<summary>Agent \"Survey the parser\" finished</summary>\n<note>Invented note.</note>\n<result>The parser is fine.</result>\n<usage><subagent_tokens>1200</subagent_tokens>\n<tool_uses>3</tool_uses>\n<duration_ms>4000</duration_ms></usage>\n</task-notification>"
    )
}

/// A background command's end.
fn command_done(task: &str, call: &str, status: &str) -> String {
    format!(
        "<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<output-file>/tmp/example/{task}.output</output-file>\n<status>{status}</status>\n<summary>Background command \"make docs\" {status}</summary>\n</task-notification>"
    )
}

/// A monitor's event: no status.
fn monitor_event(task: &str) -> String {
    format!("<task-notification>\n<task-id>{task}</task-id>\n<summary>Monitor \"watch the log\" event</summary>\n<event>a line was seen</event>\n</task-notification>")
}

fn delivered(uuid: &str, parent: &str, block: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"user","origin":{"kind":"task-notification","producer":"session-task","runId":"run-1"},
        "promptSource":"system","turnOrigin":"task_notification","permissionMode":"default",
        "message":{"role":"user","content": block}}))
}

fn prompt(uuid: &str, parent: Option<&str>, text: &str) -> Value {
    cc(uuid, parent, json!({"type":"user","origin":{"kind":"human"},"permissionMode":"default","message":{"role":"user","content": text}}))
}

fn answer(uuid: &str, parent: &str, id: &str, text: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"assistant","message":{"id": id,"model":"x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text": text}]}}))
}

/// A turn that starts a background agent (`toolu_agent`, agent `ag-71`)
/// and ends while it runs.
fn launched_agent() -> Vec<Value> {
    vec![
        prompt("u1", None, "survey the parser in the background"),
        cc("a1", Some("u1"), json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_agent","name":"Agent","input":{"description":"Survey the parser","prompt":"look","subagent_type":"Explore","run_in_background":true}}]}})),
        cc("r1", Some("a1"), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_agent","content":"Async agent launched","is_error":false}]},
            "toolUseResult":{"status":"async_launched","agentId":"ag-71","isAsync":true,"description":"Survey the parser","prompt":"look","outputFile":"/tmp/example/ag-71.output","canContinueAgent":true,"canReadOutputFile":true}})),
        answer("a2", "r1", "m2", "It runs in the background."),
        cc("d1", Some("a2"), json!({"type":"system","subtype":"turn_duration","durationMs":3000})),
    ]
}

/// A turn that starts a background command (`toolu_bg`, task `bash_9`)
/// and ends while it runs.
fn launched_command() -> Vec<Value> {
    vec![
        prompt("u1", None, "build the docs in the background"),
        cc("a1", Some("u1"), json!({"type":"assistant","message":{"id":"m1","model":"x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_bg","name":"Bash","input":{"command":"make docs","run_in_background":true}}]}})),
        cc("r1", Some("a1"), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":"Command running in background with ID: bash_9","is_error":false}]},
            "toolUseResult":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bash_9"}})),
        answer("a2", "r1", "m2", "The docs build."),
    ]
}

fn read(recs: &[Value]) -> (tempfile::TempDir, std::path::PathBuf, Follower) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    (dir, path, f)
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

fn queued(f: &Follower) -> Vec<String> {
    f.projection().facts().queue.iter().map(|q| q.text.text.clone().unwrap_or_default()).collect()
}

/// Every user message's text: none may hold a notification.
fn user_texts(f: &Follower) -> Vec<String> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|i| match &i.body {
            ItemBody::UserMessage(m) => Some(
                m.blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::Text { body } => body.text.clone(),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect()
}

fn notices(f: &Follower) -> Vec<TaskNotice> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|i| match &i.body {
            ItemBody::TaskNotice(n) => Some(n.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_queued_notification_is_no_held_message_and_ends_its_task() {
    // The agent's block names the agent (`ag-71`), not the call: measured
    // without `<tool-use-id>` for some agents.
    let block = agent_done("ag-71", None);
    let mut recs = launched_agent();
    recs.push(queue("enqueue", Some(&block), json!({})));
    let (_dir, path, mut f) = read(&recs);
    assert!(queued(&f).is_empty(), "a notification is not held for the user: {:?}", queued(&f));
    let t = task(&f, "t:toolu_agent");
    assert_eq!((t.state.clone(), t.ended_at.as_deref()), (TaskState::Completed, Some(LATER)), "the queued notification ends the agent");
    assert!(!f.projection().running_work());

    // Delivered as the turn it starts: a task notice, not a prompt.
    append(&path, &[queue("dequeue", None, json!({})), delivered("n1", "d1", &block)]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty());
    assert!(user_texts(&f).iter().all(|t| !t.contains("<task-notification>")), "{:?}", user_texts(&f));
    let n = notices(&f);
    assert_eq!(n.len(), 1, "{n:?}");
    assert_eq!((n[0].state.clone(), n[0].launched_by.as_ref().map(|l| l.as_str())), (TaskState::Completed, Some("t:toolu_agent")));
    let turn = f.projection().turn("turn:n1").expect("the notification starts a turn");
    assert_eq!(turn.origin.as_ref().map(|o| o.kind.clone()), Some(TurnOriginKind::BackgroundTask));
    assert_eq!(task(&f, "t:toolu_agent").ended_at.as_deref(), Some(LATER), "the first word on its end is kept");
}

#[test]
fn two_queued_notifications_and_one_dequeue_leave_nothing_held() {
    // The reported sequence: a notification of a task this file does not
    // know (a subagent's command), then the agent's, then one dequeue and
    // the agent's delivery. Before: the other one stayed "At agent".
    let mut recs = launched_agent();
    recs.push(queue("enqueue", Some(&command_done("bash_elsewhere", "toolu_elsewhere", "completed")), json!({})));
    recs.push(queue("enqueue", Some(&agent_done("ag-71", Some("toolu_agent"))), json!({})));
    recs.push(queue("dequeue", None, json!({})));
    recs.push(delivered("n1", "d1", &agent_done("ag-71", Some("toolu_agent"))));
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert_eq!(task(&f, "t:toolu_agent").state, TaskState::Completed);
    assert!(user_texts(&f).iter().all(|t| !t.contains("<task-notification>")));
    assert!(f.stats().balanced(), "{:?}", f.stats());
}

#[test]
fn a_delivered_notification_is_never_a_prompt() {
    // As measured: `origin` task-notification (already a task notice).
    // Without an `origin` (older versions, inferred) and as a
    // `queued_command` whose only mark is its `commandMode`: the block
    // decides.
    let block = command_done("bash_9", "toolu_bg", "failed");
    let variants = [
        ("measured", delivered("n1", "a2", &block)),
        ("no origin", cc("n1", Some("a2"), json!({"type":"user","permissionMode":"default","message":{"role":"user","content": block}}))),
        ("queued_command", cc("n1", Some("a2"), json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"task-notification","prompt": block,"delivery_id":"dl-1","source_uuid":"su-1"}}))),
    ];
    for (name, rec) in variants {
        let mut recs = launched_command();
        recs.push(rec);
        let (_dir, _path, f) = read(&recs);
        assert!(user_texts(&f).iter().all(|t| !t.contains("<task-notification>")), "{name}: {:?}", user_texts(&f));
        let n = notices(&f);
        assert_eq!(n.len(), 1, "{name}: {n:?}");
        assert_eq!((n[0].task_id.as_str(), n[0].state.clone()), ("bash_9", TaskState::Failed), "{name}");
        assert_eq!(task(&f, "t:toolu_bg").state, TaskState::Failed, "{name}");
    }
}

#[test]
fn a_held_prompt_stays_held_while_a_notification_goes_first() {
    // The user's message waits; a background command ends while the turn
    // runs; the turn ends and Claude Code takes one held entry (`dequeue`
    // says not which): the notification's turn follows. The message is
    // still held.
    let note = command_done("bash_9", "toolu_bg", "completed");
    let mut recs = launched_command();
    recs.truncate(3); // the turn still runs
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(queue("enqueue", Some(&note), json!({})));
    recs.push(answer("a2", "r1", "m2", "The docs build."));
    recs.push(queue("dequeue", None, json!({})));
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()], "a dequeue that may be the notification's takes nothing yet");
    append(&path, &[delivered("n1", "a2", &note)]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()], "it was the notification's");
    assert_eq!(task(&f, "t:toolu_bg").state, TaskState::Completed);

    // Its own turn: the next dequeue and the prompt.
    append(&path, &[answer("a3", "n1", "m3", "Noted."), queue("dequeue", None, json!({})), prompt("u2", Some("a3"), "and then tidy the notes")]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty());
    assert!(user_texts(&f).contains(&"and then tidy the notes".to_owned()));

    // `remove` names what it removes (its content): a notification taken
    // into the turn leaves the held message alone.
    let mut recs = launched_command();
    recs.truncate(3);
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(queue("enqueue", Some(&note), json!({})));
    recs.push(queue("remove", Some(&note), json!({"reason":"delivered_to_agent"})));
    let (_dir, _path, f) = read(&recs);
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()]);
    assert_eq!(task(&f, "t:toolu_bg").state, TaskState::Completed);
}

#[test]
fn a_monitor_event_ends_nothing() {
    // An event carries no status: the task it names runs on.
    let mut recs = launched_command();
    recs.push(queue("enqueue", Some(&monitor_event("bash_9")), json!({})));
    let (_dir, path, mut f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert_eq!(task(&f, "t:toolu_bg").state, TaskState::Running);
    append(&path, &[queue("dequeue", None, json!({})), delivered("n1", "a2", &monitor_event("bash_9"))]);
    f.poll().unwrap();
    assert_eq!(task(&f, "t:toolu_bg").state, TaskState::Running);
    assert!(user_texts(&f).iter().all(|t| !t.contains("<task-notification>")));
    assert!(f.projection().running_work());
}

// ---------------------------------------------------------------------------
// Another agent's message (a reported case: a worker's message drawn
// above the composer as the user's own queued message, with Edit / Send
// now). Claude Code queues it with the same `enqueue` as the user's
// messages; its delivery is a `user` record with `origin.kind` `peer`.
// Constructed records, invented text.

const WORKER_NOTE: &str = "<agent-message from=\"worker\">Invented note: the parser survey is done.</agent-message>";

/// The delivered agent message: a meta `user` record
/// with `origin {kind: peer, from, senderTaskId, name, body}`.
fn peer_delivered(uuid: &str, parent: &str, text: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"user","isMeta":true,
        "origin":{"kind":"peer","from":"worker","senderTaskId":"task-w","name":"worker","body":"Invented note: the parser survey is done."},
        "message":{"role":"user","content": text}}))
}

#[test]
fn a_queued_agent_message_is_no_held_message_of_the_user() {
    for text in [WORKER_NOTE, "<teammate-message teammate_id=\"reviewer\">Invented: one more case.</teammate-message>"] {
        let mut recs = launched_command();
        recs.push(queue("enqueue", Some(text), json!({})));
        let (_dir, _path, f) = read(&recs);
        assert!(queued(&f).is_empty(), "{text}: {:?}", queued(&f));
    }
    // Typed text that only quotes the tag is the user's (queued while the
    // turn runs, as Claude Code queues what the user types).
    let mut recs = launched_command();
    recs.truncate(3);
    recs.push(queue("enqueue", Some("why is <agent-message> in the log?"), json!({})));
    let (_dir, _path, f) = read(&recs);
    assert_eq!(queued(&f), vec!["why is <agent-message> in the log?".to_owned()]);
}

#[test]
fn an_agent_message_dequeued_while_a_notification_is_held_settles_by_its_delivery() {
    // A notification is held (not yet delivered); the worker's message is
    // queued, dequeued (the dequeue says not which) and delivered; then
    // the user queues a message. Before: the worker's message stayed held
    // for good, and the dequeue was left for the user's message.
    let note = command_done("bash_9", "toolu_bg", "completed");
    let mut recs = launched_command();
    recs.push(queue("enqueue", Some(&note), json!({})));
    recs.push(queue("enqueue", Some(WORKER_NOTE), json!({})));
    recs.push(queue("dequeue", None, json!({})));
    recs.push(peer_delivered("p1", "a2", WORKER_NOTE));
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(answer("a3", "p1", "m3", "Noted."));
    let (_dir, path, mut f) = read(&recs);
    let q = &f.projection().facts().queue;
    assert_eq!(q.iter().map(|e| (e.text.text.clone().unwrap_or_default(), e.delivery.clone())).collect::<Vec<_>>(), vec![("and then tidy the notes".to_owned(), Some(Delivery::Queued))]);

    // The notification's turn takes nothing; the user's message leaves
    // with its own.
    append(&path, &[queue("dequeue", None, json!({})), delivered("n1", "a3", &note)]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()]);
    append(&path, &[answer("a4", "n1", "m4", "Done."), queue("dequeue", None, json!({})), prompt("u2", Some("a4"), "and then tidy the notes")]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert!(f.stats().balanced(), "{:?}", f.stats());
}

// ---------------------------------------------------------------------------
// Claude Code's own prompt to go on after a usage limit resets (a reported
// case: it sat above the composer as the user's queued message, with Edit /
// Send now). Its `enqueue` names no origin, like a typed message; its
// delivery is a meta `user` record with `origin.kind` `auto-continuation`.
// Constructed records, invented text.

const GO_ON: &str = "Invented: the limit is over, carry on with the task.";

/// A turn that fails on a usage limit while the user's message `held` waits.
fn limited(held: Option<&str>) -> Vec<Value> {
    let mut recs = vec![prompt("u1", None, "survey the parser")];
    if let Some(h) = held {
        recs.push(queue("enqueue", Some(h), json!({})));
    }
    recs.push(cc("x1", Some("u1"), json!({"type":"assistant","isApiErrorMessage":true,"error":"rate_limit",
        "message":{"id":"x1","model":"<synthetic>","role":"assistant","stop_reason":"stop_sequence",
            "content":[{"type":"text","text":"Usage limit reached · invented words"}]}})));
    recs
}

/// The prompt delivered.
fn went_on(uuid: &str, parent: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"user","isMeta":true,"origin":{"kind":"auto-continuation"},
        "message":{"role":"user","content": GO_ON}}))
}

#[test]
fn an_auto_continue_prompt_is_no_held_message_and_starts_a_limit_reset_turn() {
    let mut recs = limited(None);
    recs.push(queue("enqueue", Some(GO_ON), json!({})));
    recs.push(queue("dequeue", None, json!({})));
    recs.push(went_on("g1", "x1"));
    recs.push(answer("a2", "g1", "m2", "Carrying on."));
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert!(user_texts(&f).iter().all(|t| t != GO_ON), "never the user's message: {:?}", user_texts(&f));
    let turn = f.projection().turn("turn:g1").expect("the prompt starts a turn");
    assert_eq!(turn.origin.as_ref().map(|o| o.kind.clone()), Some(TurnOriginKind::LimitReset));
    assert_eq!(f.projection().item("m:m2").and_then(|i| i.turn_id.as_ref()).map(|t| t.as_str()), Some("turn:g1"), "the answer is in it");
    assert_eq!(f.projection().turn("turn:u1").unwrap().outcome, Some(TurnOutcome::Failed));
    assert!(f.stats().balanced(), "{:?}", f.stats());
}

#[test]
fn an_auto_continue_prompt_dequeued_while_a_notification_is_held_settles_by_its_delivery() {
    // A background command's end is held (not yet delivered); the prompt is
    // queued, dequeued (the dequeue waits for its turn) and delivered; then
    // the user queues a message. Before: the prompt stayed held for good,
    // and the dequeue was left for the user's message.
    let note = command_done("bash_9", "toolu_bg", "completed");
    let mut recs = launched_command();
    recs.push(queue("enqueue", Some(&note), json!({})));
    recs.push(queue("enqueue", Some(GO_ON), json!({})));
    recs.push(queue("dequeue", None, json!({})));
    recs.push(went_on("g1", "a2"));
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(answer("a3", "g1", "m3", "Carrying on."));
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()]);
    assert_eq!(f.projection().turn("turn:g1").and_then(|t| t.origin.as_ref()).map(|o| o.kind.clone()), Some(TurnOriginKind::LimitReset));

    // The notification's turn takes nothing; the user's message leaves
    // with its own.
    append(&path, &[queue("dequeue", None, json!({})), delivered("n1", "a3", &note)]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()]);
    append(&path, &[answer("a4", "n1", "m4", "Done."), queue("dequeue", None, json!({})), prompt("u2", Some("a4"), "and then tidy the notes")]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert!(f.stats().balanced(), "{:?}", f.stats());
}

#[test]
fn the_dequeue_of_an_auto_continue_prompt_never_takes_the_users_held_message() {
    // The user's message (much like the prompt's words) waits when the
    // limit ends the turn; the prompt is queued behind it, and Claude Code
    // takes the prompt first: the dequeue says not which, and took the
    // first at once. Before: the user's message was gone and the prompt
    // stayed held.
    let similar = "Invented: the limit is over, carry on with the task. Then tidy the notes.";
    let mut recs = limited(Some(similar));
    recs.push(queue("enqueue", Some(GO_ON), json!({})));
    recs.push(queue("dequeue", None, json!({})));
    let (_dir, path, mut f) = read(&recs);
    append(&path, &[went_on("g1", "x1"), answer("a2", "g1", "m2", "Carrying on.")]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec![similar.to_owned()]);

    // Its own turn takes it.
    append(&path, &[queue("dequeue", None, json!({})), prompt("u2", Some("a2"), similar)]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert!(user_texts(&f).contains(&similar.to_owned()));

}

#[test]
fn an_auto_continue_prompt_is_never_held_before_its_delivery() {
    // Its `enqueue` comes after the limit ended the turn; the dequeue and
    // the delivery may come in a later read. Before: between the two reads
    // the prompt sat in `live.queue` as the user's message.
    let mut recs = limited(None);
    recs.push(queue("enqueue", Some(GO_ON), json!({})));
    let (_dir, path, mut f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    append(&path, &[queue("dequeue", None, json!({}))]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    append(&path, &[went_on("g1", "x1"), answer("a2", "g1", "m2", "Carrying on.")]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert_eq!(f.projection().turn("turn:g1").and_then(|t| t.origin.as_ref()).map(|o| o.kind.clone()), Some(TurnOriginKind::LimitReset));
}

#[test]
fn a_queued_command_of_claude_codes_own_origin_is_no_steer() {
    // Delivered inside a running turn as a `queued_command` without the
    // meta mark (not seen; its origin says whose it is): no steer of the
    // user's.
    let mut recs = vec![prompt("u1", None, "survey the parser")];
    recs.push(cc("q1", Some("u1"), json!({"type":"attachment","attachment":{"type":"queued_command","prompt": GO_ON,"origin":{"kind":"auto-continuation"}}})));
    let (_dir, _path, f) = read(&recs);
    assert!(user_texts(&f).iter().all(|t| t != GO_ON), "{:?}", user_texts(&f));
}

// ---------------------------------------------------------------------------
// Claude Code's line that the user stopped a background agent (a reported
// case: "At agent  Background agent "…" was stopped…" above the composer
// for good). Measured shape (2.1.337, structure only): after the turn
// ended, a `queue-operation` `enqueue` whose `content` is one plain line
// naming the agent's description in quotes, next to a `system` record with
// subtype `agents_killed`; no `dequeue` or `remove` for it ever follows,
// and the user's next prompt begins a turn. The wording below is invented:
// the reader does not match it.

const STOP_LINE: &str = "Invented: agent \"Survey the parser\" halted at your request.";

fn agents_killed(uuid: &str, parent: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"system","subtype":"agents_killed"}))
}

fn notice_texts(f: &Follower) -> Vec<String> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|i| match &i.body {
            ItemBody::Notice(n) => Some(n.text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn claude_codes_line_that_it_stopped_an_agent_is_no_held_message() {
    // At idle, as measured. Before: held as the user's message for good.
    let mut recs = launched_agent();
    recs.push(queue("enqueue", Some(STOP_LINE), json!({})));
    recs.push(agents_killed("k1", "d1"));
    let (_dir, path, mut f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    // The stopped agent's task ends, with a task notice where it happened.
    assert_eq!(task(&f, "t:toolu_agent").state, TaskState::Stopped);
    let n = notices(&f);
    assert_eq!((n.len(), n.first().map(|n| n.state.clone())), (1, Some(TaskState::Stopped)), "{n:?}");
    append(&path, &[prompt("u2", Some("k1"), "now check the lexer")]);
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert!(user_texts(&f).contains(&"now check the lexer".to_owned()));

    // While a turn runs, in either order next to `agents_killed` (the line
    // read alone first was held until its pair came).
    for killed_first in [false, true] {
        let mut recs = launched_agent();
        recs.push(prompt("u2", Some("d1"), "now check the lexer"));
        let pair = [queue("enqueue", Some(STOP_LINE), json!({})), agents_killed("k1", "u2")];
        if killed_first {
            recs.extend(pair.into_iter().rev());
        } else {
            recs.extend(pair);
        }
        let (_dir, _path, f) = read(&recs);
        assert!(queued(&f).is_empty(), "killed first {killed_first}: {:?}", queued(&f));
        assert_eq!(task(&f, "t:toolu_agent").state, TaskState::Stopped, "killed first {killed_first}");
    }

    // An agent the line does not name (or no such task): the line is a notice.
    let mut recs = launched_command();
    recs.push(queue("enqueue", Some(STOP_LINE), json!({})));
    recs.push(agents_killed("k1", "a2"));
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    assert_eq!(notice_texts(&f), vec![STOP_LINE.to_owned()]);
    assert_eq!(task(&f, "t:toolu_bg").state, TaskState::Running);

    // A message the user typed while the turn runs that merely mentions it
    // stays held.
    let mut recs = launched_agent();
    recs.push(prompt("u2", Some("d1"), "now check the lexer"));
    recs.push(queue("enqueue", Some("Background agent \"Survey the parser\" was stopped by the user. Why?"), json!({})));
    let (_dir, _path, f) = read(&recs);
    assert_eq!(queued(&f), vec!["Background agent \"Survey the parser\" was stopped by the user. Why?".to_owned()]);
}

#[test]
fn an_enqueue_while_no_turn_runs_is_never_held() {
    // Claude Code queues a message the user types only while it works. An
    // unrecognised entry queued at idle (a reminder, hook output, a notice
    // in a wrapper not known: all invented here) is its own.
    for text in ["Invented reminder: the build is green.", "<system-reminder>Invented.</system-reminder>", "Invented hook output: 3 files formatted."] {
        let mut recs = launched_agent();
        recs.push(queue("enqueue", Some(text), json!({})));
        let (_dir, _path, f) = read(&recs);
        assert!(queued(&f).is_empty(), "{text}: {:?}", queued(&f));
    }
}

#[test]
fn an_entry_claude_code_never_delivers_governs_no_later_dequeue() {
    // Its line that it stopped an agent stays in nobody's record; the user
    // types the next prompt at idle, queues a message while it runs, and
    // the turn ends: the dequeue takes that message at once. Before: the
    // line kept every later dequeue waiting for a delivery record.
    let mut recs = launched_agent();
    recs.push(queue("enqueue", Some(STOP_LINE), json!({})));
    recs.push(agents_killed("k1", "d1"));
    recs.push(prompt("u2", Some("k1"), "now check the lexer"));
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(answer("a3", "u2", "m3", "The lexer is fine."));
    recs.push(queue("dequeue", None, json!({})));
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
}

#[test]
fn pop_all_forgets_claude_codes_own_entries() {
    // `popAll` (Up takes the queue back into the box) forgets Claude Code's
    // own entries too: a held notification does not keep the next dequeue
    // waiting. Before: it did.
    let note = command_done("bash_elsewhere", "toolu_elsewhere", "completed");
    let mut recs = launched_command();
    recs.truncate(3);
    recs.push(queue("enqueue", Some(&note), json!({})));
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(queue("popAll", None, json!({})));
    recs.push(queue("enqueue", Some("tidy the notes, then stop"), json!({})));
    recs.push(answer("a2", "r1", "m2", "The docs build."));
    recs.push(queue("dequeue", None, json!({})));
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
}

#[test]
fn a_dequeue_followed_by_claude_codes_own_delivery_took_nothing_of_the_users() {
    // A dequeue that took the user's message at once while Claude Code
    // delivers its own input (its enqueue not recorded): the message is
    // held again. Before: it was gone.
    let note = command_done("bash_elsewhere", "toolu_elsewhere", "completed");
    let mut recs = launched_command();
    recs.truncate(3);
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    recs.push(answer("a2", "r1", "m2", "The docs build."));
    recs.push(queue("dequeue", None, json!({})));
    recs.push(delivered("n1", "a2", &note));
    let (_dir, _path, f) = read(&recs);
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()]);
}

// ---------------------------------------------------------------------------
// The Stop phase after the answer (observed on 2.1.332 and 2.1.337;
// structure and order only). `turn_duration` is written at the real end of
// every turn: right after the answer without a Stop hook; after the hook
// and its `stop_hook_summary` with one; with a hook that sends the model
// back to work (`decision: "block"`), only after the resumed work's own
// answer and second summary, and both summaries say
// `preventedContinuation: false`. What the user types before that is
// queued (a plain `enqueue`, no origin): dequeued after the hook
// (`promptSource` `queued`), or, while the resumed work runs, removed
// (`absorbed_mid_turn`) and delivered as a `queued_command` with origin
// `human`. Constructed records, invented text.

fn stop_hooks(uuid: &str, parent: &str, blocked: bool) -> Value {
    cc(uuid, Some(parent), json!({"type":"system","subtype":"stop_hook_summary","hookCount":1,"hookInfos":[{"command":"invented-hook","durationMs":20000}],
        "hookErrors": if blocked { json!(["Invented: one more check first."]) } else { json!([]) },
        "hookAdditionalContext":[],"preventedContinuation": false,"stopReason":"","hasOutput": blocked,"level":"suggestion"}))
}

fn turn_end(uuid: &str, parent: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"system","subtype":"turn_duration","durationMs":23000,"messageCount":4,"isMeta":false}))
}

fn queued_prompt(uuid: &str, parent: &str, text: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"user","origin":{"kind":"human"},"promptSource":"queued","permissionMode":"default","message":{"role":"user","content": text}}))
}

fn absorbed(text: &str, delivery: &str) -> Value {
    queue("remove", Some(text), json!({"reason":"absorbed_mid_turn","deliveryId": delivery,"commandUuid": format!("cu-{delivery}")}))
}

fn steered(uuid: &str, parent: &str, text: &str, delivery: &str) -> Value {
    cc(uuid, Some(parent), json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","delivery_id": delivery,"humanTurn":true,
        "origin":{"kind":"human"},"prompt": text,"source_uuid": format!("su-{delivery}")}}))
}

const LATE: &str = "Invented reminder: the build is green.";

#[test]
fn without_a_stop_hook_the_turn_ends_at_turn_duration() {
    let recs = vec![prompt("u1", None, "survey the parser"), answer("a1", "u1", "m1", "The parser is fine."), turn_end("d1", "a1"), queue("enqueue", Some(LATE), json!({}))];
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "idle after turn_duration: {:?}", queued(&f));
}

#[test]
fn a_message_typed_while_the_stop_hook_runs_is_held() {
    let mut recs = vec![prompt("u1", None, "survey the parser"), answer("a1", "u1", "m1", "The parser is fine.")];
    recs.push(queue("enqueue", Some("and then tidy the notes"), json!({})));
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned()], "held while the hook runs");
    // The summary does not end the phase (typed between it and
    // `turn_duration`, a few ms apart as observed: still the user's);
    // `turn_duration` does. Before: the summary ended it.
    append(&path, &[stop_hooks("h1", "a1", false), queue("enqueue", Some("and the docs"), json!({}))]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec!["and then tidy the notes".to_owned(), "and the docs".to_owned()]);
    append(&path, &[turn_end("d1", "h1"), queue("dequeue", None, json!({})), queued_prompt("u2", "d1", "and then tidy the notes")]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec!["and the docs".to_owned()]);
    assert!(user_texts(&f).contains(&"and then tidy the notes".to_owned()));
}

#[test]
fn a_stop_hook_that_sends_it_back_to_work_keeps_the_turn_open() {
    // Typed during the hook, then just as the hook's summary is written and
    // before the resumed work's first record. Before: the summary
    // (`preventedContinuation: false`) ended the phase, and the second
    // message was taken for Claude Code's own.
    let first = "and then tidy the notes";
    let second = "and list the changed files";
    let mut recs = vec![prompt("u1", None, "survey the parser"), answer("a1", "u1", "m1", "The parser is fine.")];
    recs.push(queue("enqueue", Some(first), json!({})));
    recs.push(cc("f1", Some("a1"), json!({"type":"user","isMeta":true,"message":{"role":"user","content":"Invented: Stop hook feedback: one more check first."}})));
    recs.push(cc("b1", Some("f1"), json!({"type":"attachment","attachment":{"type":"hook_blocking_error","blockingError":"Invented: one more check first.","hookEvent":"Stop","hookName":"invented-hook","toolUseID":"toolu_hook"}})));
    recs.push(stop_hooks("h1", "b1", true));
    let (_dir, path, mut f) = read(&recs);
    assert_eq!(queued(&f), vec![first.to_owned()]);
    append(&path, &[queue("enqueue", Some(second), json!({}))]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec![first.to_owned(), second.to_owned()]);

    // The resumed work takes both into its running tool call.
    append(
        &path,
        &[
            cc("a2", Some("h1"), json!({"type":"assistant","message":{"id":"m2","model":"x","role":"assistant","stop_reason":"tool_use",
                "content":[{"type":"tool_use","id":"toolu_check","name":"Bash","input":{"command":"make check"}}]}})),
            absorbed(first, "dl-1"),
            absorbed(second, "dl-2"),
            cc("r2", Some("a2"), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_check","content":"ok","is_error":false}]},
                "toolUseResult":{"stdout":"ok","stderr":"","interrupted":false}})),
            steered("q1", "r2", first, "dl-1"),
            steered("q2", "q1", second, "dl-2"),
        ],
    );
    f.poll().unwrap();
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
    let texts = user_texts(&f);
    assert!(texts.contains(&first.to_owned()) && texts.contains(&second.to_owned()), "{texts:?}");

    // Its second answer and summary still leave the phase open; the only
    // `turn_duration` ends it.
    append(&path, &[answer("a3", "q2", "m3", "Checked."), stop_hooks("h2", "a3", false), queue("enqueue", Some("one more thing"), json!({}))]);
    f.poll().unwrap();
    assert_eq!(queued(&f), vec!["one more thing".to_owned()]);
    let recs = {
        let mut r = vec![prompt("u1", None, "survey the parser"), answer("a1", "u1", "m1", "The parser is fine.")];
        r.push(stop_hooks("h1", "a1", false));
        r.push(turn_end("d1", "h1"));
        r.push(queue("enqueue", Some(LATE), json!({})));
        r
    };
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).is_empty(), "{:?}", queued(&f));
}

#[test]
fn a_prompt_that_came_out_of_the_queue_drops_nothing_held() {
    // A held message was taken by a `dequeue` not recorded (or recorded
    // out of order); the prompt says it was queued: the other held message
    // stays (the taken one's row stays too, as before, until a later
    // queue operation). Without the `promptSource` check both were
    // dropped as left over from idle.
    let mut recs = vec![prompt("u1", None, "survey the parser")];
    recs.push(queue("enqueue", Some("first: check the tests"), json!({})));
    recs.push(queue("enqueue", Some("second: then the docs"), json!({})));
    recs.push(answer("a1", "u1", "m1", "The parser is fine."));
    recs.push(cc("d1", Some("a1"), json!({"type":"system","subtype":"turn_duration","durationMs":3000})));
    recs.push(queued_prompt("u2", "d1", "first: check the tests"));
    let (_dir, _path, f) = read(&recs);
    assert!(queued(&f).contains(&"second: then the docs".to_owned()), "{:?}", queued(&f));
}
