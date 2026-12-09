//! Codex 0.170 rollout records in the shapes observed on a real session
//! (code mode, paginated history): `!` commands, `/review`,
//! the usage records, and code mode's items. Keys, nesting, enum and tag values
//! are as recorded; ids, text, paths and numbers are invented.

use serde_json::{json, Value};
use yahui_agents::{codex, read_all, Follower};
use yahui_protocol::agent::*;

const THREAD: &str = "0199b0b0-0000-7000-8000-0000000000c1";
const REVIEW_THREAD: &str = "0199b0b0-0000-7000-8000-0000000000c2";

fn rec(ordinal: u64, t: &str, payload: Value) -> Value {
    json!({"timestamp": format!("2026-01-02T03:00:{:02}.000Z", ordinal % 60), "ordinal": ordinal, "type": t, "payload": payload})
}

fn meta() -> Value {
    rec(0, "session_meta", json!({"session_id": THREAD, "id": THREAD, "timestamp": "2026-01-02T03:00:00.000Z", "cwd": "/Users/example/proj",
        "runtime_workspace_roots": ["/Users/example/proj"], "originator": "codex-tui", "cli_version": "0.170.0", "source": "cli",
        "thread_source": "user", "model_provider": "openai", "history_mode": "paginated", "git": {"commit_hash": "0".repeat(40), "branch": "master"}}))
}

fn started(o: u64, turn: &str, parent: Option<&str>, trigger: Option<&str>) -> Value {
    let root = parent.unwrap_or(turn);
    rec(o, "event_msg", json!({"type": "task_started",
        "turn_attribution": {"turn_id": turn, "turn_trigger": trigger, "parent_turn_id": parent, "initiating_agent_path": null, "root_turn_id": root},
        "turn_id": turn, "root_turn_id": root, "started_at": 1_767_323_000, "model_context_window": 258_400, "collaboration_mode_kind": "default"}))
}

fn complete(o: u64, turn: &str, last: Option<&str>) -> Value {
    rec(o, "event_msg", json!({"type": "task_complete", "root_turn_id": turn, "turn_id": turn, "last_agent_message": last,
        "started_at": 1_767_323_000, "completed_at": 1_767_323_001, "duration_ms": 66}))
}

fn item(o: u64, thread: &str, turn: &str, item: Value) -> Value {
    rec(o, "event_msg", json!({"type": "item_completed", "thread_id": thread, "turn_id": turn, "item": item,
        "started_at_ms": 1_767_323_000_000u64, "completed_at_ms": 1_767_323_000_040u64}))
}

fn command(id: &str, source: &str, cmd: &str, status: &str, code: i64, output: &str) -> Value {
    let mut v = json!({"type": "CommandExecution", "id": id, "command": ["/bin/zsh", "-lc", cmd], "cwd": "file:///Users/example/proj",
        "parsed_cmd": [{"type": "list_files", "cmd": cmd, "path": null}], "source": source, "status": status,
        "aggregated_output": output, "exit_code": code, "duration": {"secs": 0, "nanos": 32_607_291}});
    // Commands the model runs carry the process they ran in.
    if source != "user_shell" {
        v["process_id"] = json!(format!("p-{id}"));
    }
    v
}

/// The history message of a `!` command, as recorded beside its item.
fn shell_message(o: u64, turn: &str, cmd: &str, code: i64, output: &str) -> Value {
    let mut r = rec(o, "response_item", json!({"type": "message", "id": format!("msg_{o}"), "role": "user",
        "content": [{"type": "input_text", "text": format!("<user_shell_command>\n<command>\n{cmd}\n</command>\n<result>\nExit code: {code}\nDuration: 0.0326 seconds\nOutput:\n{output}\n</result>\n</user_shell_command>")}],
        "internal_chat_message_metadata_passthrough": {"turn_id": turn, "create_time": 1_767_323_000.5, "content_item_kinds": ["user_shell_command"],
            "content_item_metadata": [{"provenance": {"type": "harness", "hook": false}}]}}));
    r["metadata"] = json!({"history_sequence": o, "sampled_through_sequence": 0, "client_authored": false, "mcp_attribution": {"status": "none"}});
    r
}

fn usage(input: u64, cached: u64, output: u64) -> Value {
    json!({"input_tokens": input, "cached_input_tokens": cached, "cache_write_input_tokens": 0, "output_tokens": output,
        "reasoning_output_tokens": 0, "total_tokens": input + output})
}

/// One response's usage record: the response, the turn so far, the thread so far.
fn usage_record(o: u64, turn: &str, resp: Value, turn_total: Value, thread_total: Value) -> Value {
    rec(o, "token_usage_record", json!({"thread_id": THREAD, "turn_id": turn, "session_id": THREAD, "root_turn_id": turn,
        "response_id": format!("resp_{o}"), "usage": resp, "turn_token_usage": turn_total, "thread_token_usage": thread_total}))
}

fn token_count(o: u64, total: Value, last: Value) -> Value {
    rec(o, "event_msg", json!({"type": "token_count", "info": {"total_token_usage": total, "last_token_usage": last,
        "last_usage_includes_reasoning": true, "model_context_window": 258_400}, "rate_limits": null}))
}

fn prompt(o: u64, turn: &str, id: &str, text: &str) -> Vec<Value> {
    vec![
        rec(o, "response_item", json!({"type": "message", "id": format!("msg_{o}"), "role": "user", "content": [{"type": "input_text", "text": text}]})),
        item(o + 1, THREAD, turn, json!({"type": "UserMessage", "id": id, "client_id": format!("c-{id}"), "content": [{"type": "text", "text": text, "text_elements": []}]})),
    ]
}

fn answer(o: u64, turn: &str, id: &str, text: &str, phase: Option<&str>) -> Value {
    let mut it = json!({"type": "AgentMessage", "id": id, "content": [{"type": "Text", "text": text}]});
    if let Some(ph) = phase {
        it["phase"] = json!(ph);
    }
    item(o, THREAD, turn, it)
}

fn read(recs: &[Value]) -> Follower {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("rollout-2026-01-02T03-00-00-{THREAD}.jsonl"));
    std::fs::write(&path, recs.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    assert!(f.stats().unsupported.is_empty() && f.stats().malformed == 0, "{:?}", f.stats());
    f
}

fn bodies(f: &Follower) -> Vec<Value> {
    f.projection()
        .items_in_order()
        .into_iter()
        .map(|it| match &it.body {
            ItemBody::Notice(n) => json!({"notice": n.text, "label": n.source_label}),
            ItemBody::UserMessage(_) => json!("user_message"),
            ItemBody::AssistantMessage(_) => json!("assistant_message"),
            ItemBody::ToolCall(t) => json!({"tool": t.name, "state": t.state.as_str()}),
            other => json!(other.kind()),
        })
        .collect()
}

/// `!ls` and a failing `!ls missing-file` run while Codex waits: each a
/// turn of its own with no prompt, the `CommandExecution` item
/// (`source: user_shell`) first, then the history message of the same
/// command; one `user_shell` row each.
#[test]
fn user_shell_commands_as_recorded() {
    let f = read(&[
        meta(),
        started(1, "turn-1", None, None),
        item(2, THREAD, "turn-1", command("cmd-1", "user_shell", "ls", "completed", 0, "calc.py\nnotes.txt\n")),
        shell_message(3, "turn-1", "ls", 0, "calc.py\nnotes.txt\n"),
        complete(4, "turn-1", None),
        started(5, "turn-2", None, None),
        item(6, THREAD, "turn-2", command("cmd-2", "user_shell", "ls missing-file", "failed", 1, "ls: missing-file: No such file or directory\n")),
        shell_message(7, "turn-2", "ls missing-file", 1, "ls: missing-file: No such file or directory\n"),
        complete(8, "turn-2", None),
    ]);
    assert_eq!(bodies(&f), [json!({"tool": "user_shell", "state": "succeeded"}), json!({"tool": "user_shell", "state": "failed"})]);
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 2);
    for turn in &turns {
        assert_eq!(turn.origin.as_ref().map(|o| o.kind.clone()), Some(TurnOriginKind::Shell));
        let ids = f.projection().turn_item_ids(&turn.id);
        let [id] = ids else { panic!("{ids:?}") };
        let ItemBody::ToolCall(t) = &f.projection().item(id).unwrap().body else { panic!() };
        // `parsed_cmd` says what the command does: a listing.
        assert_eq!(serde_json::to_value(&t.display).unwrap(), json!({"type": "search", "mode": "files", "root": "/Users/example/proj"}));
    }
}

/// `/review` of the uncommitted changes: the paginated review items carry
/// `target` and `user_facing_hint`, then `review_output`; the review runs as
/// a sub-agent whose prompt and commands Codex writes here under its own
/// thread id; the rendered review follows as the turn's message.
#[test]
fn review_as_recorded() {
    let mut recs = vec![meta(), started(1, "turn-0", None, Some("user"))];
    recs.extend(prompt(2, "turn-0", "u-0", "Add hello.txt."));
    recs.extend([answer(4, "turn-0", "m-0", "Added.", Some("final_answer")), complete(5, "turn-0", Some("Added."))]);
    recs.extend([
        item(6, THREAD, "turn-r", json!({"type": "EnteredReviewMode", "id": "rv-1", "target": {"type": "uncommittedChanges"}, "user_facing_hint": "current changes"})),
        started(7, "turn-r2", Some("turn-r"), None),
        item(8, REVIEW_THREAD, "turn-r2", json!({"type": "UserMessage", "id": "rv-u", "content": [{"type": "text", "text": "Review the current changes and list the problems.", "text_elements": []}]})),
        item(9, REVIEW_THREAD, "turn-r2", command("cmd-r", "unified_exec_startup", "git status --short", "completed", 0, "?? hello.txt\n")),
        rec(10, "response_item", json!({"type": "message", "id": "msg_10", "role": "user",
            "content": [{"type": "input_text", "text": "<user_action>\n  <context>Invented context.</context>\n  <action>review</action>\n  <results>\n  Invented results.\n  </results>\n</user_action>\n"}]})),
        item(11, THREAD, "turn-r", json!({"type": "ExitedReviewMode", "id": "rv-2", "review_output": {"findings": [],
            "overall_correctness": "patch is correct", "overall_explanation": "The new file is plain text; nothing to fix.", "overall_confidence_score": 0.9}})),
        rec(12, "response_item", json!({"type": "message", "id": "msg_12", "role": "assistant", "content": [{"type": "output_text", "text": "The new file is plain text; nothing to fix."}]})),
        answer(13, "turn-r", "msg_12", "The new file is plain text; nothing to fix.", None),
        complete(14, "turn-r", None),
    ]);
    let f = read(&recs);
    let review = |t: &str| json!({"notice": t, "label": "Review"});
    assert_eq!(
        bodies(&f),
        [json!("user_message"), json!("assistant_message"), review("current changes"), json!({"tool": "exec_command", "state": "succeeded"}),
            review("Review finished: no findings"), json!("assistant_message")]
    );
    // One turn for the review: entering it starts the turn, the sub-agent's
    // turn is part of it, `task_complete` ends it.
    let turns = f.projection().turns_in_order();
    let got: Vec<(String, TurnState, Option<TurnOutcome>, usize)> =
        turns.iter().map(|t| (t.id.to_string(), t.state.clone(), t.outcome.clone(), f.projection().turn_item_ids(&t.id).len())).collect();
    let done = |id: &str, n: usize| (id.to_owned(), TurnState::Ended, Some(TurnOutcome::Completed), n);
    assert_eq!(got, [done("turn:turn-0", 2), done("turn:turn-r", 4)]);
}

/// Each response writes a `token_usage_record` with the turn's running
/// total (`turn_token_usage`) and the thread's (`thread_token_usage`, equal
/// to the next `token_count`'s `total_token_usage`): the latest is the
/// turn's usage; the session's stays the `token_count` total.
#[test]
fn turn_usage_from_the_usage_records() {
    let mut recs = vec![meta(), started(1, "turn-1", None, Some("user"))];
    recs.extend(prompt(2, "turn-1", "u-1", "Say one."));
    recs.extend([
        usage_record(4, "turn-1", usage(25_161, 0, 29), usage(25_161, 0, 29), usage(25_161, 0, 29)),
        token_count(5, usage(25_161, 0, 29), usage(25_161, 0, 29)),
        answer(6, "turn-1", "m-1", "One.", Some("final_answer")),
        usage_record(7, "turn-1", usage(25_214, 24_960, 5), usage(50_375, 24_960, 34), usage(50_375, 24_960, 34)),
        token_count(8, usage(50_375, 24_960, 34), usage(25_214, 24_960, 5)),
        complete(9, "turn-1", Some("One.")),
        started(10, "turn-2", None, Some("user")),
    ]);
    recs.extend(prompt(11, "turn-2", "u-2", "Say two."));
    recs.extend([
        usage_record(13, "turn-2", usage(25_250, 25_088, 45), usage(25_250, 25_088, 45), usage(75_625, 50_048, 79)),
        token_count(14, usage(75_625, 50_048, 79), usage(25_250, 25_088, 45)),
        answer(15, "turn-2", "m-2", "Two.", Some("final_answer")),
        complete(16, "turn-2", Some("Two.")),
    ]);
    let f = read(&recs);
    let turns = f.projection().turns_in_order();
    let got: Vec<Option<(Option<u64>, Option<u64>, Option<u64>, Option<u64>)>> =
        turns.iter().map(|t| t.usage.as_ref().map(|u| (u.input_tokens, u.cache_read_tokens, u.output_tokens, u.total_tokens))).collect();
    assert_eq!(got, [Some((Some(50_375), Some(24_960), Some(34), Some(50_409))), Some((Some(25_250), Some(25_088), Some(45), Some(25_295)))]);
    let s = f.projection().info().usage.clone().unwrap();
    assert_eq!((s.input_tokens, s.cache_read_tokens, s.output_tokens, s.total_tokens), (Some(75_625), Some(50_048), Some(79), Some(75_704)));
}

/// Code mode (the model's tools behind one `exec` call that runs a script):
/// the script is a `custom_tool_call` named `exec`, each tool it calls an
/// item of its own (`CommandExecution` with `source:
/// unified_exec_startup`, `FileChange` with the whole new file), the
/// script's result a `custom_tool_call_output` whose first part is its own
/// header.
#[test]
fn code_mode_command_and_new_file_as_recorded() {
    let exec = |o: u64, call: &str, js: &str| {
        rec(o, "response_item", json!({"type": "custom_tool_call", "id": format!("ctc_{o}"), "status": "completed", "call_id": call, "name": "exec", "input": js}))
    };
    let out = |o: u64, call: &str, value: &str| {
        rec(o, "response_item", json!({"type": "custom_tool_call_output", "id": format!("ctco_{o}"), "call_id": call,
            "output": [{"type": "input_text", "text": "Script completed\nWall time 0.0 seconds\nOutput:\n"}, {"type": "input_text", "text": value}]}))
    };
    let mut failing = command("cmd-1", "unified_exec_startup", "ls missing-file", "failed", 1, "ls: missing-file: No such file or directory\n");
    failing["parsed_cmd"] = json!([{"type": "list_files", "cmd": "ls missing-file", "path": "missing-file"}]);
    let mut recs = vec![meta(), started(1, "turn-1", None, Some("user"))];
    recs.extend(prompt(2, "turn-1", "u-1", "List a file that is not there."));
    recs.extend([
        exec(4, "call_1", "const r = await tools.exec_command({cmd:\"ls missing-file\"});\ntext(r.exit_code);\n"),
        item(5, THREAD, "turn-1", failing),
        out(6, "call_1", "1"),
        answer(7, "turn-1", "m-1", "1", Some("final_answer")),
        complete(8, "turn-1", Some("1")),
        started(9, "turn-2", None, Some("user")),
    ]);
    recs.extend(prompt(10, "turn-2", "u-2", "Add hello.txt."));
    recs.extend([
        exec(12, "call_2", "const patch = \"*** Begin Patch\\n*** Add File: hello.txt\\n+one\\n+two\\n+three\\n*** End Patch\";\ntext(await tools.apply_patch(patch));\n"),
        item(13, THREAD, "turn-2", json!({"type": "FileChange", "id": "fc-1", "changes": {"/Users/example/proj/hello.txt": {"type": "add", "content": "one\ntwo\nthree\n"}},
            "status": "completed", "stdout": "Success. Updated the following files:\nA hello.txt\n", "stderr": ""})),
        out(14, "call_2", "ok"),
        answer(15, "turn-2", "m-2", "Added.", Some("final_answer")),
        complete(16, "turn-2", Some("Added.")),
    ]);
    let f = read(&recs);
    assert_eq!(
        bodies(&f),
        [
            json!("user_message"),
            json!({"tool": "exec", "state": "succeeded"}),
            json!({"tool": "exec_command", "state": "failed"}),
            json!("assistant_message"),
            json!("user_message"),
            json!({"tool": "exec", "state": "succeeded"}),
            json!({"tool": "apply_patch", "state": "succeeded"}),
            json!("assistant_message"),
        ]
    );
    // The new file is numbered from its first line, as Codex draws it.
    let ItemBody::ToolCall(t) = &f.projection().item("t:fc-1").unwrap().body else { panic!() };
    let Some(ToolDisplay::Diff { files }) = &t.display else { panic!("{:?}", t.display) };
    let [file] = files.as_slice() else { panic!("{files:?}") };
    assert_eq!((file.path.as_str(), &file.op, file.added, file.removed), ("/Users/example/proj/hello.txt", &FileOp::Add, Some(3), Some(0)));
    let diff = file.diff.as_ref().and_then(|d| d.text.as_deref()).unwrap_or_default();
    assert!(diff.ends_with("@@ -1,0 +1,3 @@\n+one\n+two\n+three\n"), "{diff}");
}
