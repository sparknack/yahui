//! Records the readers used to drop or show raw: Claude Code's Task* todo
//! tools, its `<teammate-message>` entries, `Skill` calls and server-side
//! web searches, its `api-request-route` records and `auto_mode`
//! attachments, Codex's `!` shell commands and review mode items, agy's
//! `schedule` timers.
//!
//! Every record is CONSTRUCTED, hand-written in the shapes the agents'
//! record formats and the Test Run recordings show, with invented text,
//! ids and paths.

use serde_json::{json, Value};
use std::path::Path;
use yahui_agents::{agy, claude, codex, read_all, Follower};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn read(dir: &Path, name: &str, recs: &[Value], factory: yahui_agents::follower::FormatFactory) -> Follower {
    let path = dir.join(name);
    std::fs::write(&path, lines(recs)).unwrap();
    let f = read_all(&path, factory).unwrap();
    assert!(f.stats().unsupported.is_empty() && f.stats().malformed == 0, "{:?}", f.stats());
    f
}

fn tool(f: &Follower, id: &str) -> ToolCall {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::ToolCall(t) => (**t).clone(),
        other => panic!("{id} is {}", other.kind()),
    }
}

fn display(f: &Follower, id: &str) -> Value {
    serde_json::to_value(tool(f, id).display).unwrap()
}

// ---------------------------------------------------------------------
// Claude Code

fn cc(uuid: &str, ts: &str, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": null, "isSidechain": false, "sessionId": "s1",
        "timestamp": ts, "cwd": "/Users/example/demo", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn prompt(uuid: &str, text: &str) -> Value {
    cc(uuid, "2026-01-02T03:00:00.000Z", json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content": text}}))
}

fn call(uuid: &str, id: &str, name: &str, input: Value) -> Value {
    cc(uuid, "2026-01-02T03:00:01.000Z", json!({"type":"assistant","message":{"id": format!("m-{uuid}"),"model":"model-x","role":"assistant","stop_reason":"tool_use",
        "content":[{"type":"tool_use","id": id,"name": name,"input": input}]}}))
}

fn result(uuid: &str, id: &str, text: &str, tur: Value) -> Value {
    cc(uuid, "2026-01-02T03:00:02.000Z", json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id": id,"content": text}]},"toolUseResult": tur}))
}

fn error_result(uuid: &str, id: &str, text: &str) -> Value {
    cc(uuid, "2026-01-02T03:00:02.000Z", json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id": id,"content": text,"is_error": true}]},"toolUseResult": format!("Error: {text}")}))
}

/// The live plan: kind and (content, status, id, active form) per entry.
fn plan(f: &Follower) -> Option<(PlanKind, Vec<(String, PlanStatus, Option<String>, Option<String>)>, Option<String>)> {
    f.projection().facts().plan.as_ref().map(|p| {
        (
            p.kind.clone(),
            p.entries.iter().map(|e| (e.content.clone(), e.status.clone(), e.id.clone(), e.active_form.clone())).collect(),
            p.source_item.as_ref().map(|i| i.as_str().to_owned()),
        )
    })
}

fn entry(content: &str, status: PlanStatus, id: &str, active: Option<&str>) -> (String, PlanStatus, Option<String>, Option<String>) {
    (content.to_owned(), status, Some(id.to_owned()), active.map(str::to_owned))
}

#[test]
fn claude_task_tools_feed_the_live_plan() {
    let dir = tempfile::tempdir().unwrap();
    let mut recs = vec![
        prompt("u1", "Plan the parser work"),
        call("a1", "toolu_c1", "TaskCreate", json!({"subject": "Write the parser", "description": "Invented.", "activeForm": "Writing the parser"})),
        result("r1", "toolu_c1", "Task #1 created successfully: Write the parser", json!({"task": {"id": "1", "subject": "Write the parser"}})),
        call("a2", "toolu_c2", "TaskCreate", json!({"subject": "Test the parser", "description": "Invented.", "activeForm": "Testing the parser"})),
        // No `toolUseResult` (inferred: the text names the task).
        result("r2", "toolu_c2", "Task #2 created successfully: Test the parser", Value::Null),
    ];
    let f = read(dir.path(), "a.jsonl", &recs, claude::factory);
    assert_eq!(
        plan(&f),
        Some((
            PlanKind::Tasks,
            vec![
                entry("Write the parser", PlanStatus::Pending, "1", Some("Writing the parser")),
                entry("Test the parser", PlanStatus::Pending, "2", Some("Testing the parser")),
            ],
            Some("t:toolu_c2".into())
        ))
    );

    // An update changes its task; a failed one (an error result, or
    // `success: false`) changes nothing; `deleted` removes the task.
    recs.extend([
        call("a3", "toolu_u1", "TaskUpdate", json!({"taskId": "1", "status": "in_progress"})),
        result("r3", "toolu_u1", "Updated task #1 status", json!({"success": true, "taskId": "1", "updatedFields": ["status"]})),
        call("a4", "toolu_u2", "TaskUpdate", json!({"taskId": "2", "status": "completed"})),
        error_result("r4", "toolu_u2", "Task not found"),
        call("a5", "toolu_u3", "TaskUpdate", json!({"taskId": "2", "subject": "Renamed"})),
        result("r5", "toolu_u3", "Task not updated", json!({"success": false, "taskId": "2", "updatedFields": [], "error": "invented"})),
        call("a6", "toolu_u4", "TaskUpdate", json!({"taskId": "1", "subject": "Write the tokenizer", "activeForm": "Writing the tokenizer"})),
        result("r6", "toolu_u4", "Updated task #1 subject, activeForm", json!({"success": true, "taskId": "1", "updatedFields": ["subject", "activeForm"]})),
    ]);
    let f = read(dir.path(), "b.jsonl", &recs, claude::factory);
    assert_eq!(
        plan(&f).map(|p| p.1),
        Some(vec![
            entry("Write the tokenizer", PlanStatus::InProgress, "1", Some("Writing the tokenizer")),
            entry("Test the parser", PlanStatus::Pending, "2", Some("Testing the parser")),
        ])
    );
    recs.extend([
        call("a7", "toolu_u5", "TaskUpdate", json!({"taskId": "2", "status": "deleted"})),
        result("r7", "toolu_u5", "Updated task #2 deleted", json!({"success": true, "taskId": "2", "updatedFields": ["deleted"]})),
    ]);
    let f = read(dir.path(), "c.jsonl", &recs, claude::factory);
    assert_eq!(plan(&f).map(|p| p.1), Some(vec![entry("Write the tokenizer", PlanStatus::InProgress, "1", Some("Writing the tokenizer"))]));

    // `TaskList` is the whole list as Claude Code holds it.
    recs.extend([
        call("a8", "toolu_l1", "TaskList", json!({})),
        result("r8", "toolu_l1", "#1 [completed] Write the tokenizer\n#3 [pending] Ship it", json!({"tasks": [
            {"id": "1", "subject": "Write the tokenizer", "status": "completed"},
            {"id": "3", "subject": "Ship it", "status": "pending"}]})),
    ]);
    let f = read(dir.path(), "d.jsonl", &recs, claude::factory);
    assert_eq!(
        plan(&f),
        Some((
            PlanKind::Tasks,
            vec![entry("Write the tokenizer", PlanStatus::Completed, "1", None), entry("Ship it", PlanStatus::Pending, "3", None)],
            Some("t:toolu_l1".into())
        ))
    );

    // The latest list wins: a TodoWrite after the tasks is the plan.
    recs.extend([
        call("a9", "toolu_t1", "TodoWrite", json!({"todos": [{"content": "One step", "status": "pending", "activeForm": "Stepping"}]})),
        result("r9", "toolu_t1", "Todos have been modified successfully.", json!({"oldTodos": [], "newTodos": []})),
    ]);
    let f = read(dir.path(), "e.jsonl", &recs, claude::factory);
    assert_eq!(plan(&f).map(|p| p.0), Some(PlanKind::Todo));
    // …and a task change after it makes the tasks the plan again.
    recs.extend([
        call("a10", "toolu_u6", "TaskUpdate", json!({"taskId": "3", "status": "in_progress"})),
        result("r10", "toolu_u6", "Updated task #3 status", json!({"success": true, "taskId": "3", "updatedFields": ["status"]})),
    ]);
    let f = read(dir.path(), "f.jsonl", &recs, claude::factory);
    assert_eq!(
        plan(&f).map(|p| (p.0, p.1)),
        Some((PlanKind::Tasks, vec![entry("Write the tokenizer", PlanStatus::Completed, "1", None), entry("Ship it", PlanStatus::InProgress, "3", None)]))
    );
}

#[test]
fn claude_task_list_emptied_leaves_no_plan() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        "a.jsonl",
        &[
            prompt("u1", "go"),
            call("a1", "toolu_c1", "TaskCreate", json!({"subject": "Only task"})),
            result("r1", "toolu_c1", "Task #1 created successfully: Only task", json!({"task": {"id": "1", "subject": "Only task"}})),
            call("a2", "toolu_u1", "TaskUpdate", json!({"taskId": "1", "status": "deleted"})),
            result("r2", "toolu_u1", "Updated task #1 deleted", json!({"success": true, "taskId": "1", "updatedFields": ["deleted"]})),
        ],
        claude::factory,
    );
    assert_eq!(plan(&f), None);
}

fn peers(f: &Follower) -> Vec<(String, Option<String>, String)> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|it| match &it.body {
            ItemBody::PeerMessage(m) => Some((it.id.as_str().to_owned(), m.from.clone(), m.body.as_ref().and_then(|b| b.text.clone()).unwrap_or_default())),
            _ => None,
        })
        .collect()
}

#[test]
fn claude_teammate_messages_are_peer_messages() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        "a.jsonl",
        &[
            // `origin.kind: peer` without a body: the text is the tag.
            cc("u1", "2026-01-02T03:00:00.000Z", json!({"type":"user","origin":{"kind":"peer"},"message":{"role":"user",
                "content":"<teammate-message teammate_id=\"reviewer\" color=\"blue\" summary=\"Asks for a test\">\nPlease add a test that -q wins over -v.\n</teammate-message>"}})),
            cc("a1", "2026-01-02T03:00:01.000Z", json!({"type":"assistant","message":{"id":"m1","model":"model-x","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Added."}]}})),
            // No origin; two messages in one record, in a text block.
            cc("u2", "2026-01-02T03:00:02.000Z", json!({"type":"user","message":{"role":"user","content":[{"type":"text",
                "text":"<teammate-message teammate_id=\"tester\">The suite passes.</teammate-message>\n\n<teammate-message teammate_id=\"lead\" summary=\"Wrap up\">Wrap up and report.</teammate-message>"}]}})),
        ],
        claude::factory,
    );
    assert_eq!(
        peers(&f),
        vec![
            ("p:u1".to_owned(), Some("reviewer".to_owned()), "Please add a test that -q wins over -v.".to_owned()),
            ("p:u2".to_owned(), Some("tester".to_owned()), "The suite passes.".to_owned()),
            ("p:u2:1".to_owned(), Some("lead".to_owned()), "Wrap up and report.".to_owned()),
        ]
    );
    assert!(f.projection().item("u:u2").is_none(), "not a prompt the user typed");
    let turns = f.projection().turns_in_order();
    let origin = turns.last().and_then(|t| t.origin.clone()).unwrap();
    assert_eq!((origin.kind, origin.item_id.map(|i| i.as_str().to_owned())), (TurnOriginKind::Peer, Some("p:u2".to_owned())));
}

#[test]
fn claude_text_around_a_teammate_tag_stays_a_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        "a.jsonl",
        &[cc("u1", "2026-01-02T03:00:00.000Z", json!({"type":"user","message":{"role":"user",
            "content":"Why does <teammate-message teammate_id=\"x\">hi</teammate-message> show up here?"}}))],
        claude::factory,
    );
    assert!(peers(&f).is_empty());
    assert!(f.projection().item("u:u1").is_some());
}

#[test]
fn claude_queued_teammate_message_is_a_peer_message() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        "a.jsonl",
        &[
            prompt("u1", "go"),
            cc("q1", "2026-01-02T03:00:03.000Z", json!({"type":"attachment","attachment":{"type":"queued_command","origin":{"kind":"peer"},
                "prompt":"<teammate-message teammate_id=\"reviewer\">One more case.</teammate-message>"}})),
        ],
        claude::factory,
    );
    assert_eq!(peers(&f), vec![("p:q1".to_owned(), Some("reviewer".to_owned()), "One more case.".to_owned())]);
}

#[test]
fn claude_skill_call_has_its_display() {
    let dir = tempfile::tempdir().unwrap();
    let f = read(
        dir.path(),
        "a.jsonl",
        &[
            prompt("u1", "Write the release notes"),
            call("a1", "toolu_s1", "Skill", json!({"skill": "release-notes", "args": "--since v1.2"})),
            result("r1", "toolu_s1", "Launching skill: release-notes", json!({"success": true, "commandName": "release-notes"})),
            call("a2", "toolu_s2", "Skill", json!({"skill": "changelog"})),
        ],
        claude::factory,
    );
    assert_eq!(display(&f, "t:toolu_s1"), json!({"type": "skill", "name": "release-notes", "args": "--since v1.2"}));
    assert_eq!(tool(&f, "t:toolu_s1").summary.as_deref(), Some("release-notes"));
    assert_eq!(display(&f, "t:toolu_s2"), json!({"type": "skill", "name": "changelog"}));
}

/// A search the API runs itself: a `server_tool_use` named `web_search` and
/// its `web_search_tool_result` in the same assistant record (results
/// `{type: web_search_result, url, title, encrypted_content}`, or an error
/// object with `error_code`). The web search display, as `WebSearch` has.
#[test]
fn claude_server_web_search_is_a_web_search() {
    let dir = tempfile::tempdir().unwrap();
    let server = |uuid: &str, id: &str, query: &str, content: Value| {
        cc(uuid, "2026-01-02T03:00:01.000Z", json!({"type":"assistant","message":{"id": format!("m-{uuid}"),"model":"model-x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"server_tool_use","id": id,"name":"web_search","input":{"query": query}},
                       {"type":"web_search_tool_result","tool_use_id": id,"content": content}]}}))
    };
    let f = read(
        dir.path(),
        "a.jsonl",
        &[
            prompt("u1", "May -q and -v be given together?"),
            server("a1", "srvtoolu_01", "quiet flag together with verbose", json!([
                {"type":"web_search_result","title":"Quiet and verbose together","url":"https://guide.example.com/quiet","encrypted_content":"ZW5jcnlwdGVk","page_age":"2026-10-02"},
                {"type":"web_search_result","url":"https://docs.example.org/cli/flags","encrypted_content":"ZW5jcnlwdGVk"}])),
            server("a2", "srvtoolu_02", "verbosity levels", json!({"type":"web_search_tool_result_error","error_code":"max_uses_exceeded"})),
        ],
        claude::factory,
    );
    let t = tool(&f, "t:srvtoolu_01");
    assert_eq!(
        display(&f, "t:srvtoolu_01"),
        json!({"type":"web","op":"search","query":"quiet flag together with verbose","results":[
            {"url":"https://guide.example.com/quiet","title":"Quiet and verbose together"},
            {"url":"https://docs.example.org/cli/flags"}]})
    );
    assert_eq!((t.kind, t.state, t.summary.as_deref()), (ToolKind::Fetch, ToolState::Succeeded, Some("quiet flag together with verbose")));
    let e = tool(&f, "t:srvtoolu_02");
    assert_eq!(display(&f, "t:srvtoolu_02"), json!({"type":"web","op":"search","query":"verbosity levels"}));
    assert_eq!((e.state, e.error.as_deref()), (ToolState::Failed, Some("max_uses_exceeded")));
}

/// Claude Code 2.1.346 writes an `api-request-route` record before each API
/// request (`type`, `provider`, `credential`, `sessionId`; no uuid) and, after
/// a prompt, an `auto_mode` attachment whose fields are all booleans. The
/// first is request bookkeeping as `api-request` is, the second model
/// context as `plan_mode` is: both hidden, no item.
#[test]
fn claude_request_routes_and_auto_mode_are_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let route = json!({"type": "api-request-route", "provider": "provider", "credential": "placeholder", "sessionId": "s1"});
    let f = read(
        dir.path(),
        "a.jsonl",
        &[
            prompt("u1", "Tidy the help text"),
            cc("m1", "2026-01-02T03:00:00.000Z", json!({"type": "attachment", "attachment": {"type": "auto_mode", "autoModeConsentFlow": false,
                "finishExposedWork": true, "stopOwnProgramsOnly": true, "bashFirst": false, "steerOnly": false, "bypass": false}})),
            route.clone(),
            cc("a1", "2026-01-02T03:00:01.000Z", json!({"type": "assistant", "message": {"id": "m-a1", "model": "model-x", "role": "assistant",
                "stop_reason": "end_turn", "content": [{"type": "text", "text": "Tidied."}]}})),
            route,
        ],
        claude::factory,
    );
    let s = f.stats();
    assert_eq!((s.hidden.get("bookkeeping"), s.hidden.get("model_context")), (Some(&2), Some(&1)), "{s:?}");
    assert!(f.projection().items_in_order().iter().all(|i| !matches!(i.body, ItemBody::Unsupported(_))));
}

// ---------------------------------------------------------------------
// Codex

fn cx(t: &str, p: Value) -> Value {
    json!({"timestamp": "2026-01-02T03:00:00.000Z", "type": t, "payload": p})
}

fn cx_meta(paginated: bool) -> Value {
    let mut m = json!({"id":"0199a0a0-0000-7000-8000-0000000000b2","timestamp":"2026-01-02T03:00:00.000Z","cwd":"/Users/example/demo","originator":"codex-tui","cli_version":"0.170.0","source":"cli","model_provider":"openai"});
    if paginated {
        m["history_mode"] = json!("paginated");
    }
    cx("session_meta", m)
}

/// The history message Codex records for a `!` command (public source,
/// `core/src/user_shell_command.rs`). Invented command and output.
fn shell_message(command: &str, code: i64, output: &str) -> Value {
    cx("response_item", json!({"type":"message","role":"user","content":[{"type":"input_text",
        "text": format!("<user_shell_command>\n<command>\n{command}\n</command>\n<result>\nExit code: {code}\nDuration: 0.0180 seconds\nOutput:\n{output}\n</result>\n</user_shell_command>")}]}))
}

/// The paginated item of the same command (`source: "user_shell"`).
fn shell_item(turn: &str, id: &str, command: &str, code: i64, output: &str) -> Value {
    cx("event_msg", json!({"type":"item_completed","thread_id":"th","turn_id":turn,"item":{"type":"CommandExecution","id":id,
        "command":["/bin/zsh","-lc",command],"cwd":"/Users/example/demo","parsed_cmd":[{"type":"unknown","cmd":command}],
        "source":"user_shell","status":"completed","aggregated_output":output,"exit_code":code,"duration":{"secs":0,"nanos":18000000}}}))
}

fn codex_read(recs: &[Value]) -> Follower {
    let dir = tempfile::tempdir().unwrap();
    read(dir.path(), "rollout-2026-01-02T03-00-00-0199a0a0-0000-7000-8000-0000000000b2.jsonl", recs, codex::factory)
}

fn user_shell_rows(f: &Follower) -> Vec<ToolCall> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|it| match &it.body {
            ItemBody::ToolCall(t) if t.name == "user_shell" => Some((**t).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn codex_user_shell_command_is_a_shell_row_the_user_ran() {
    let f = codex_read(&[cx_meta(false), shell_message("git status --short", 0, " M src/main.rs"), shell_message("false", 1, "")]);
    let rows = user_shell_rows(&f);
    assert_eq!(rows.len(), 2, "{:?}", f.projection().items_in_order());
    let t = &rows[0];
    assert_eq!(
        serde_json::to_value(&t.display).unwrap(),
        json!({"type": "shell", "command": "git status --short", "cwd": "/Users/example/demo", "exit_code": 0})
    );
    assert_eq!((t.state.clone(), t.kind.clone(), t.duration_ms), (ToolState::Succeeded, ToolKind::Execute, Some(18)));
    assert_eq!(t.output.as_ref().and_then(|b| b.text.as_deref()), Some(" M src/main.rs"));
    assert_eq!((rows[1].state.clone(), rows[1].output.clone()), (ToolState::Failed, None));
    // Each in a turn of its own that the user's command started, ended.
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 2);
    for (turn, row) in turns.iter().zip(&rows) {
        let o = turn.origin.clone().unwrap();
        assert_eq!(o.kind, TurnOriginKind::from("shell"));
        assert_eq!(o.item_id.map(|i| i.as_str().to_owned()), Some(format!("t:{}", row.call_id)));
        assert_eq!((turn.state.clone(), turn.outcome.clone()), (TurnState::Ended, Some(TurnOutcome::Completed)));
    }
}

#[test]
fn codex_user_shell_command_in_a_task_of_its_own() {
    // Paginated: the item and the history message say the same command
    // once, in either order.
    for item_first in [true, false] {
        let item = shell_item("turn-05", "user-shell-05", "git status --short", 0, " M src/main.rs\n");
        let msg = shell_message("git status --short", 0, " M src/main.rs");
        let (a, b) = if item_first { (item, msg) } else { (msg, item) };
        let f = codex_read(&[
            cx_meta(true),
            cx("event_msg", json!({"type":"task_started","turn_id":"turn-05"})),
            a,
            b,
            cx("event_msg", json!({"type":"task_complete","turn_id":"turn-05","last_agent_message":null,"duration_ms":40})),
        ]);
        let rows = user_shell_rows(&f);
        assert_eq!(rows.len(), 1, "item first: {item_first}: {:?}", f.projection().items_in_order());
        assert_eq!(rows[0].state, ToolState::Succeeded);
        assert!(matches!(&rows[0].display, Some(ToolDisplay::Shell { command, exit_code: Some(0), .. }) if command == "git status --short"));
        let turns = f.projection().turns_in_order();
        assert_eq!(turns.len(), 1);
        let o = turns[0].origin.clone().unwrap();
        assert_eq!(o.kind, TurnOriginKind::from("shell"), "item first: {item_first}");
        assert_eq!(o.item_id.map(|i| i.as_str().to_owned()), Some(format!("t:{}", rows[0].call_id)));
        assert_eq!(turns[0].outcome, Some(TurnOutcome::Completed));
    }
}

#[test]
fn codex_user_shell_command_during_a_turn_stays_in_it() {
    let f = codex_read(&[
        cx_meta(false),
        cx("event_msg", json!({"type":"task_started","turn_id":"turn-01"})),
        cx("response_item", json!({"type":"message","role":"user","content":[{"type":"input_text","text":"Run the tests"}]})),
        cx("event_msg", json!({"type":"user_message","message":"Run the tests","images":[]})),
        shell_message("ls", 0, "a\nb"),
    ]);
    let rows = user_shell_rows(&f);
    assert_eq!(rows.len(), 1);
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 1, "the command ran inside the running turn");
    assert_eq!(turns[0].origin.as_ref().map(|o| o.kind.clone()), Some(TurnOriginKind::Prompt));
    assert_eq!(turns[0].state, TurnState::Running);
}

// ---------------------------------------------------------------------
// agy

const AGY_ID: &str = "11111111-2222-4333-8444-555555555555";
const TIMER: &str = "11111111-2222-4333-8444-555555555555/task-4";

fn agy_rec(step: u64, ty: &str, status: &str, extra: Value) -> Value {
    let mut v = json!({"step_index": step, "source": "MODEL", "type": ty, "status": status, "created_at": "2026-01-02T03:04:05Z"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn agy_read(recs: &[Value]) -> Follower {
    let home = tempfile::tempdir().unwrap();
    let path = agy::transcript_path(home.path(), AGY_ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, lines(recs)).unwrap();
    read_all(&path, agy::factory).unwrap()
}

/// Unix seconds now: a timer's time is judged against the clock.
fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// A prompt, a `schedule` call of `secs` seconds and its `RUNNING` result
/// written at Unix second `set`, the turn's answer.
fn timer_set_at(set: i64, secs: u64) -> Vec<Value> {
    let at = yahui_agents::agents::rfc3339_from_unix(set);
    vec![
        json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": at, "content": "<USER_REQUEST>\ncheck back later\n</USER_REQUEST>"}),
        agy_rec(1, "PLANNER_RESPONSE", "DONE", json!({"created_at": at, "tool_calls": [{"name": "schedule", "args": {"DurationSeconds": secs, "Prompt": "Check on the build.\nThen report."}}]})),
        agy_rec(2, "GENERIC", "RUNNING", json!({"created_at": at, "content": format!("Created At: {}+00:00\nTool is running as a background task with task id: {TIMER}\nTask Description: Timer: {secs}s, Prompt: Check on the build.", at.trim_end_matches('Z'))})),
        agy_rec(3, "PLANNER_RESPONSE", "DONE", json!({"created_at": at, "content": "Waiting."})),
    ]
}

fn schedules(f: &Follower) -> Vec<Schedule> {
    f.projection().facts().schedules.clone()
}

#[test]
fn agy_timer_is_a_schedule_until_it_fires() {
    let set = now_s() - 10;
    let f = agy_read(&timer_set_at(set, 180));
    assert_eq!(
        schedules(&f),
        vec![Schedule {
            id: TIMER.into(),
            kind: ScheduleKind::Wakeup,
            label: Some("Check on the build.".into()),
            next_at: Some(yahui_agents::agents::rfc3339_from_unix(set + 180)),
            recurring: Some(false),
            expression: None,
        }]
    );
    // A schedule only: no task, and the call that set it has returned.
    assert!(f.projection().facts().tasks.is_empty());
    assert_eq!(tool(&f, "t:1.0").state, ToolState::Succeeded);

    // It fires: its prompt comes back as its one message, and wakes the
    // model: a turn started by the schedule.
    let mut recs = timer_set_at(set, 180);
    recs.push(json!({"step_index": 4, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": yahui_agents::agents::rfc3339_from_unix(set + 181),
        "content": format!("Invented preamble.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-01-02T03:07:05Z sender={TIMER} priority=MESSAGE_PRIORITY_HIGH content=Check on the build.\nThen report.\n</SYSTEM_MESSAGE>")}));
    let fired = agy_read(&recs);
    assert!(schedules(&fired).is_empty());
    let origin = fired.projection().turn("turn:4").and_then(|t| t.origin.clone()).expect("a turn of its own");
    assert_eq!((origin.kind, origin.label.as_deref()), (TurnOriginKind::Schedule, Some("Check on the build.")));
    assert!(fired.projection().items_in_order().iter().all(|i| !matches!(i.body, ItemBody::TaskNotice(_))));

    // Or the model kills it.
    let mut recs = timer_set_at(set, 180);
    recs.extend([
        agy_rec(4, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [{"name": "manage_task", "args": {"Action": "kill", "TaskId": TIMER}}]})),
        agy_rec(5, "GENERIC", "DONE", json!({"content": format!("Task \"{TIMER}\" cancelled.")})),
    ]);
    assert!(schedules(&agy_read(&recs)).is_empty());
}

/// Time passes: a timer well past its time with no message of its own (it
/// fires only while agy runs) is gone, by the rule Claude Code's one-shot
/// schedules follow (ten minutes' grace). Its message, when it comes after
/// all, still starts a turn of the schedule.
#[test]
fn agy_timer_well_past_its_time_is_gone() {
    let now = now_s();
    // Due a minute ago: within the grace, still listed.
    assert_eq!(schedules(&agy_read(&timer_set_at(now - 120, 60))).len(), 1);
    // Due two hours ago: gone.
    assert!(schedules(&agy_read(&timer_set_at(now - 7200, 60))).is_empty());

    // A pending one is gone once its time is well past, judged on a poll.
    let home = tempfile::tempdir().unwrap();
    let path = agy::transcript_path(home.path(), AGY_ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, lines(&timer_set_at(now, 60))).unwrap();
    let mut f = Follower::new(&path, agy::factory);
    f.poll().unwrap();
    assert_eq!(schedules(&f).len(), 1, "pending");
    yahui_agents::codex::clock::advance(std::time::Duration::from_secs(60 + 11 * 60));
    f.poll().unwrap();
    assert!(schedules(&f).is_empty(), "well past its time");
    let mut late = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    std::io::Write::write_all(&mut late, lines(&[json!({"step_index": 4, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": "2026-01-02T03:07:06Z",
        "content": format!("Invented preamble.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-01-02T03:07:05Z sender={TIMER} priority=MESSAGE_PRIORITY_HIGH content=Check on the build.\n</SYSTEM_MESSAGE>")})]).as_bytes()).unwrap();
    f.poll().unwrap();
    assert_eq!(f.projection().turn("turn:4").and_then(|t| t.origin.clone()).map(|o| o.kind), Some(TurnOriginKind::Schedule));
}

#[test]
fn agy_schedule_that_failed_is_no_schedule() {
    let f = agy_read(&[
        json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:00Z", "content": "<USER_REQUEST>\nlater\n</USER_REQUEST>"}),
        agy_rec(1, "PLANNER_RESPONSE", "DONE", json!({"tool_calls": [{"name": "schedule", "args": {"DurationSeconds": 60, "Prompt": "Look again."}}]})),
        agy_rec(2, "GENERIC", "ERROR", json!({"content": "invented failure", "error": "invented failure"})),
    ]);
    assert!(schedules(&f).is_empty());
}
