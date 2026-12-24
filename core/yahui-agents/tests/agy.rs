//! Antigravity CLI (agy 1.5.18): the transcript reader on constructed
//! records shaped as the real ones observed in a test session, and the
//! binding helpers. No real session content.

use std::io::Write as _;
use yahui_agents::{agy, read_all};
use yahui_protocol::agent::*;

const ID: &str = "11111111-2222-4333-8444-555555555555";

fn transcript(lines: &[serde_json::Value]) -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let app = agy::app_dir(home.path());
    let path = agy::transcript_path(home.path(), ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::create_dir_all(app.join("cache")).unwrap();
    std::fs::write(app.join("cache/last_conversations.json"), format!("{{\"/work/a\": \"{ID}\"}}")).unwrap();
    let mut f = std::fs::File::create(&path).unwrap();
    for l in lines {
        writeln!(f, "{}", serde_json::to_string(l).unwrap()).unwrap();
    }
    (home, path)
}

fn prompt(step: u64, text: &str) -> serde_json::Value {
    serde_json::json!({"step_index": step, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z",
        "content": format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-01-02T11:04:05+08:00.\n</ADDITIONAL_METADATA>")})
}

fn response(step: u64, content: Option<&str>, calls: serde_json::Value) -> serde_json::Value {
    let mut v = serde_json::json!({"step_index": step, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-01-02T03:04:06Z",
        "model": "MODEL_X", "input_tokens": 100, "cache_read_tokens": 1000, "output_tokens": 5});
    if let Some(c) = content {
        v["content"] = c.into();
    }
    if calls.as_array().is_some_and(|a| !a.is_empty()) {
        v["tool_calls"] = calls;
    }
    v
}

fn result(step: u64, status: &str, body: &str, error: Option<&str>) -> serde_json::Value {
    let mut v = serde_json::json!({"step_index": step, "source": "MODEL", "type": "GENERIC", "status": status, "created_at": "2026-01-02T03:04:07Z",
        "content": format!("Created At: 2026-01-02T11:04:07+08:00\nCompleted At: 2026-01-02T11:04:09+08:00\nCreated At: 2026-01-02T11:04:07+08:00\nCompleted At: 2026-01-02T11:04:09+08:00\n{body}")});
    if let Some(e) = error {
        v["error"] = e.into();
    }
    v
}

fn tool<'a>(items: &'a [&'a Item], name: &str) -> Vec<&'a ToolCall> {
    items.iter().filter_map(|i| match &i.body {
        ItemBody::ToolCall(t) if t.name == name => Some(&**t),
        _ => None,
    }).collect()
}

#[test]
fn reads_a_session_shaped_like_the_real_one() {
    let first = serde_json::json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:05Z",
        "content": "<USER_REQUEST>\nfirst\nline 二\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>\n<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection` from None to Model One. No need to comment on this change.\n</USER_SETTINGS_CHANGE>"});
    let lines = vec![
        first,
        response(1, Some("ok"), serde_json::json!([])),
        prompt(2, "run ls"),
        response(3, Some("I'll run it."), serde_json::json!([{"name": "run_command", "args": {"CommandLine": "ls -a", "WaitMsBeforeAsync": 10000, "toolSummary": "List entries"}}])),
        result(4, "DONE", "Command exited with code 0.\n\nCommand output:\n.\t..\r\n", None),
        response(5, Some("2"), serde_json::json!([])),
        prompt(6, "make a file"),
        response(7, None, serde_json::json!([{"name": "run_command", "args": {"CommandLine": "touch f"}}])),
        result(8, "ERROR", "Encountered error in step execution: permission check failed", Some("permission check failed for command \"touch f\": user denied permission to run command:\ntouch f")),
        prompt(9, "write it"),
        response(10, None, serde_json::json!([{"name": "write_file", "args": {"Path": "/work/a/hello.txt", "Content": "hi\n"}}])),
        result(11, "DONE", "Created file.", None),
        serde_json::json!({"step_index": 12, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": "2026-01-02T03:04:08Z", "content": "<SYSTEM_MESSAGE>\nReminder\n</SYSTEM_MESSAGE>"}),
        response(13, Some("Created hello.txt."), serde_json::json!([])),
        prompt(14, "edit it"),
        response(15, None, serde_json::json!([{"name": "edit_file", "args": {"Path": "/work/a/hello.txt", "Target": "hi", "Replacement": "hello"}}])),
        result(16, "ERROR", "Encountered error in step execution: denied", Some("permission check failed for write_file \"/work/a/hello.txt\": user denied permission for write_file(/work/a/hello.txt)")),
        prompt(17, "ask me"),
        response(18, None, serde_json::json!([{"name": "ask_question", "args": {"questions": [{"options": ["Red", "Green", "Blue"], "question": "Which colour?"}]}}])),
        result(19, "DONE", "A1: Green", None),
        response(21, Some("Green"), serde_json::json!([])),
        prompt(22, "sleep"),
        response(23, Some("Running."), serde_json::json!([{"name": "run_command", "args": {"CommandLine": "sleep 20 && touch done.txt"}}])),
        // Esc: no result for step 24; the next prompt is step 25.
        prompt(25, "/compact"),
        serde_json::json!({"step_index": 26, "source": "SYSTEM", "type": "CHECKPOINT", "status": "DONE", "created_at": "2026-01-02T03:05:00Z", "input_tokens": 10, "cache_read_tokens": 20, "output_tokens": 30, "content": "# Summary\nsomething"}),
    ];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let s = f.stats();
    assert!(s.balanced(), "{s:?}");
    assert_eq!(s.malformed, 0);
    assert!(s.unsupported.is_empty(), "{s:?}");
    assert_eq!(s.hidden.get("model_context"), Some(&1));
    let p = f.projection();
    assert_eq!(p.info().cwd.as_deref(), Some("/work/a"));
    assert_eq!(p.info().setting(&SettingCategory::Model).map(|s| s.value.as_str()), Some("Model One"));
    let items = p.items_in_order();
    // The prompt as typed (wrapper and metadata undone).
    let users: Vec<String> = items.iter().filter_map(|i| match &i.body {
        ItemBody::UserMessage(m) => m.blocks.iter().find_map(|b| match b { Block::Text { body } => body.text.clone(), _ => None }),
        _ => None,
    }).collect();
    assert_eq!(users[0], "first\nline 二");
    assert_eq!(users.last().unwrap(), "/compact");
    let runs = tool(&items, "run_command");
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].state, ToolState::Succeeded);
    assert!(matches!(&runs[0].display, Some(ToolDisplay::Shell { command, exit_code: Some(0), .. }) if command == "ls -a"));
    assert_eq!(runs[0].output.as_ref().and_then(|b| b.text.as_deref()), Some("Command exited with code 0.\n\nCommand output:\n.\t..\r\n"));
    assert_eq!(runs[0].duration_ms, Some(2000));
    assert_eq!(runs[1].state, ToolState::Rejected);
    assert_eq!(runs[1].decision.as_ref().map(|d| d.outcome.clone()), Some(RequestOutcome::Denied));
    assert_eq!(runs[2].state, ToolState::Interrupted);
    let w = tool(&items, "write_file");
    assert_eq!(w[0].state, ToolState::Succeeded);
    assert!(matches!(&w[0].display, Some(ToolDisplay::Diff { files }) if files[0].op == FileOp::Add && files[0].added == Some(1)));
    let e = tool(&items, "edit_file");
    assert_eq!(e[0].state, ToolState::Rejected);
    assert!(matches!(&e[0].display, Some(ToolDisplay::Diff { files }) if files[0].op == FileOp::Modify));
    let q = tool(&items, "ask_question");
    match &q[0].display {
        Some(ToolDisplay::Question { questions, answers }) => {
            assert_eq!(questions[0].options.len(), 3);
            assert_eq!(answers[0].answers, vec!["Green".to_owned()]);
        }
        other => panic!("{other:?}"),
    }
    assert!(items.iter().any(|i| matches!(&i.body, ItemBody::Compaction(c) if c.summary.is_some())));
    // Turns: answered, answered, declined, answered, declined, answered,
    // interrupted, compacted.
    let outcomes: Vec<Option<TurnOutcome>> = p.turns_in_order().iter().map(|t| t.outcome.clone()).collect();
    assert_eq!(
        outcomes,
        vec![
            Some(TurnOutcome::Completed),
            Some(TurnOutcome::Completed),
            Some(TurnOutcome::Interrupted),
            Some(TurnOutcome::Completed),
            Some(TurnOutcome::Interrupted),
            Some(TurnOutcome::Completed),
            Some(TurnOutcome::Interrupted),
            Some(TurnOutcome::Completed),
        ]
    );
    let t1 = p.turns_in_order()[1].usage.clone().unwrap();
    assert_eq!((t1.input_tokens, t1.output_tokens, t1.cache_read_tokens), (Some(200), Some(10), Some(2000)));
}

/// `replace_file_content` names a passage of the file (`TargetContent`): its
/// diff is numbered from the file's line only where `StartLine`..`EndLine`
/// pins where the target begins; without them it has no line numbers
/// (never the passage's own: the added line is line 9 of the file, not 2).
#[test]
fn a_replaced_passage_is_numbered_only_where_the_call_says_where_it_is() {
    let target = "    parser.add_option(\"--limit\", type=int)\n";
    let replacement = "    parser.add_option(\"--limit\", type=int)\n    parser.add_option(\"-v\", \"--verbose\")\n";
    let call = |extra: serde_json::Value| {
        let mut args = serde_json::json!({"TargetFile": "/work/a/cli.py", "TargetContent": target, "ReplacementContent": replacement});
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::json!([{"name": "replace_file_content", "args": args}])
    };
    let lines = vec![
        prompt(0, "add a flag"),
        response(1, None, call(serde_json::json!({}))),
        result(2, "DONE", "Edited.", None),
        response(3, None, call(serde_json::json!({"StartLine": 8, "EndLine": 8}))),
        result(4, "DONE", "Edited.", None),
        // A range wider than the target says only that it is somewhere in there.
        response(5, None, call(serde_json::json!({"StartLine": 1, "EndLine": 40}))),
        result(6, "DONE", "Edited.", None),
    ];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let items = f.projection().items_in_order();
    let diffs: Vec<String> = tool(&items, "replace_file_content").iter().map(|t| match &t.display {
        Some(ToolDisplay::Diff { files }) => files[0].diff.as_ref().and_then(|b| b.text.clone()).unwrap(),
        other => panic!("{other:?}"),
    }).collect();
    let hunk = |d: &str| d.lines().find(|l| l.starts_with("@@")).unwrap().to_owned();
    assert_eq!(hunk(&diffs[0]), "@@", "{}", diffs[0]);
    assert_eq!(hunk(&diffs[1]), "@@ -9,0 +9,1 @@", "{}", diffs[1]);
    assert_eq!(hunk(&diffs[2]), "@@", "{}", diffs[2]);
    assert!(diffs.iter().all(|d| d.ends_with("@@\n+    parser.add_option(\"-v\", \"--verbose\")\n")), "{diffs:?}");
}

/// `multi_replace_file_content` replaces several passages of one file
/// (`ReplacementChunks[] {TargetContent, ReplacementContent, StartLine,
/// EndLine, AllowMultiple}`, as in the Test Run recording):
/// one file diff, one hunk per chunk in the call's order, each numbered only
/// where its own `StartLine`..`EndLine` pins where its target begins.
#[test]
fn a_multi_replace_is_one_diff_with_a_hunk_per_chunk() {
    let chunks = serde_json::json!([
        {"TargetContent": "        with open(path, \"x\") as f:", "ReplacementContent": "        with open(path, \"w\") as f:", "StartLine": 31, "EndLine": 31, "AllowMultiple": false},
        // A range wider than the target says only that it is somewhere in there.
        {"TargetContent": "def load(path):\n    return read(path)\n", "ReplacementContent": "def load(path):\n    return read(path, \"utf-8\")\n", "StartLine": 1, "EndLine": 60, "AllowMultiple": false},
        {"TargetContent": "VERSION = 1\n", "ReplacementContent": "VERSION = 2\nSTRICT = True\n"}]);
    let call = |chunks: serde_json::Value| serde_json::json!([{"name": "multi_replace_file_content",
        "args": {"TargetFile": "/work/a/store.py", "Instruction": "Overwrite an existing note file", "ReplacementChunks": chunks, "toolSummary": "Overwrite in save()"}}]);
    let lines = vec![
        prompt(0, "fix the store"),
        response(1, None, call(chunks.clone())),
        result(2, "DONE", "The following changes were made by the multi_replace_file_content tool to: /work/a/store.py.", None),
        // The compact transcript keeps the chunks as a JSON string.
        response(3, None, call(serde_json::Value::String(chunks.to_string()))),
        result(4, "DONE", "Edited.", None),
    ];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let items = f.projection().items_in_order();
    let calls = tool(&items, "multi_replace_file_content");
    assert_eq!(calls.len(), 2);
    for t in calls {
        assert_eq!(t.summary.as_deref(), Some("/work/a/store.py"));
        let Some(ToolDisplay::Diff { files }) = &t.display else { panic!("{:?}", t.display) };
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].path.as_str(), files[0].op.clone(), files[0].added, files[0].removed), ("/work/a/store.py", FileOp::Modify, Some(4), Some(3)));
        assert_eq!(
            files[0].diff.as_ref().and_then(|b| b.text.as_deref()),
            Some(concat!(
                "--- a/work/a/store.py\n+++ b/work/a/store.py\n",
                "@@ -31,1 +31,1 @@\n-        with open(path, \"x\") as f:\n+        with open(path, \"w\") as f:\n",
                "@@\n-    return read(path)\n+    return read(path, \"utf-8\")\n",
                "@@\n-VERSION = 1\n+VERSION = 2\n+STRICT = True\n",
            ))
        );
    }
}

#[test]
fn compact_transcript_arguments_are_json_strings() {
    let lines = vec![
        prompt(0, "x"),
        response(1, None, serde_json::json!([{"name": "run_command", "args": {"CommandLine": "\"ls -a\"", "WaitMsBeforeAsync": "10000"}}])),
        result(2, "DONE", "Command exited with code 0.", None),
    ];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let items = f.projection().items_in_order();
    assert!(matches!(&tool(&items, "run_command")[0].display, Some(ToolDisplay::Shell { command, .. }) if command == "ls -a"));
}

fn ids(f: &yahui_agents::Follower) -> Vec<String> {
    f.projection().items_in_order().iter().map(|i| i.id.to_string()).collect()
}

/// A step number used again by another kind of record is one more record.
/// It used to ask for a reset; the re-read met the same two records and
/// asked again, on every poll.
#[test]
fn a_reused_step_number_is_read_in_place() {
    let lines = vec![prompt(0, "a"), response(1, Some("b"), serde_json::json!([])), prompt(1, "again"), response(2, Some("c"), serde_json::json!([]))];
    let (_home, path) = transcript(&lines);
    let mut f = yahui_agents::Follower::new(&path, agy::factory);
    for _ in 0..3 {
        let u = f.poll().unwrap();
        assert!(!matches!(u, yahui_agents::Update::Reset(_)), "{u:?}");
    }
    assert_eq!(ids(&f), ["u:0", "m:1", "u:1", "m:2"]);
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 2);
    assert!(turns.iter().all(|t| t.outcome == Some(TurnOutcome::Completed)), "{turns:?}");
    // A rewrite of the file itself is the tail's: a shorter file starts over.
    std::fs::write(&path, format!("{}\n{}\n", prompt(0, "a"), prompt(1, "z"))).unwrap();
    assert!(matches!(f.poll().unwrap(), yahui_agents::Update::Reset("file_truncated")));
    assert!(matches!(f.poll().unwrap(), yahui_agents::Update::Changes(_)));
    assert_eq!(ids(&f), ["u:0", "u:1"]);
}

#[test]
fn a_background_step_written_again_replaces_itself() {
    let lines = vec![
        prompt(0, "x"),
        response(1, None, serde_json::json!([{"name": "run_command", "args": {"CommandLine": "long"}}])),
        result(2, "RUNNING", "Background task started", None),
        result(2, "RUNNING", "Background task started", None),
    ];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    assert!(f.stats().unsupported.is_empty());
    assert_eq!(tool(&f.projection().items_in_order(), "run_command")[0].state, ToolState::Running);
}

#[test]
fn a_background_task_does_not_hold_the_turn() {
    let lines = vec![
        prompt(0, "x"),
        response(1, Some("Running."), serde_json::json!([{"name": "run_command", "args": {"CommandLine": "sleep 20", "WaitMsBeforeAsync": 1000}}])),
        result(2, "RUNNING", "Tool is running as a background task with task id: c/task-2\nTask Description: sleep 20", None),
        response(3, Some("Still running; I will report back."), serde_json::json!([])),
    ];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let p = f.projection();
    let t = tool(&p.items_in_order(), "run_command")[0].clone();
    assert_eq!(t.state, ToolState::Running);
    assert!(matches!(&t.display, Some(ToolDisplay::Shell { task_id: Some(id), .. }) if id.as_str() == "c/task-2"));
    assert_eq!(p.turns_in_order()[0].outcome, Some(TurnOutcome::Completed));
}

#[test]
fn input_facts() {
    use yahui_agents::input::{prepare_prompt, AGY};
    assert_eq!(prepare_prompt(&AGY, "/help").unwrap(), "/help ");
    assert_eq!(prepare_prompt(&AGY, "/compact keep it short").unwrap(), "/compact keep it short");
    assert_eq!(prepare_prompt(&AGY, "/tmp/x is broken").unwrap(), "/tmp/x is broken");
    assert_eq!(prepare_prompt(&AGY, "hi\n二").unwrap(), "hi\n二");
    assert_eq!(prepare_prompt(&AGY, "/exit"), Err(TextRefusal::ExitsAgent));
    assert_eq!(prepare_prompt(&AGY, "/quit now"), Err(TextRefusal::ExitsAgent));
    assert_eq!(yahui_agents::agents::find("antigravity-cli").unwrap().kind, "agy");
    assert!(yahui_agents::agents::proof_verified("presence_lock"));
}

// --- A message sent while agy works (observed on agy 1.5.18, GPT-6-Luna
// low; shapes only, invented text) -----------------------------------------

/// A record with its own `created_at`.
fn at(mut v: serde_json::Value, t: &str) -> serde_json::Value {
    v["created_at"] = t.into();
    v
}

/// The client's state of what the reader made from `lines` (the snapshot a
/// watch would get), generation `g1`.
fn client_state(lines: &[serde_json::Value]) -> (ConversationState, tempfile::TempDir) {
    let (home, path) = transcript(lines);
    let f = read_all(&path, agy::factory).unwrap();
    let p = f.projection();
    let snap = serde_json::json!({
        "conversation": {"id": "conv-a", "machine_id": "m", "agent": {"kind": "agy"}, "generation": "g1", "terminal_id": "term-1", "binding": "b"},
        "revision": "1",
        "info": {},
        "live": {"activity": {"state": "working", "observed_at": "2026-01-02T03:04:05Z", "freshness": "live"}},
        "capabilities": {"available": ["prompt.submit"]},
        "turns": p.turns_in_order(),
        "items": p.items_in_order(),
        "page": {"has_more": false, "index_state": "ready"},
    });
    (ConversationState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap(), home)
}

fn delivered_prompt(id: &str, created_at: &str) -> yahui_protocol::command::Command {
    serde_json::from_value(serde_json::json!({
        "id": id, "kind": "prompt.submit", "state": "submitted",
        "created_at": created_at, "dispatch_deadline": created_at, "updated_at": created_at,
        "target": {"terminal_id": "term-1"}, "result": {}, "error": null
    }))
    .unwrap()
}

fn sent(text: &str) -> AgentIntent {
    AgentIntent::Prompt(PromptSubmit { text: text.into(), attachments: vec![], delivery: None, force: false })
}

/// Run 2 of the observation: a prompt whose command agy moved to the
/// background (`RUNNING`, never written again), a message typed while it
/// works (queued: "▸ … (alt+m to send immediately)"), alt+m ("Sending to
/// agent..."), the message recorded mid-turn at the next opening, the turn
/// polling its task, then a second queued message recorded after the turn.
fn observed_run() -> Vec<serde_json::Value> {
    vec![
        at(prompt(42, "Run a slow command, then say ok."), "2026-01-02T03:44:28Z"),
        at(response(43, None, serde_json::json!([{"name": "run_command", "args": {"CommandLine": "sleep 30"}}])), "2026-01-02T03:44:28Z"),
        at(result(44, "RUNNING", "Tool is running as a background task with task id: c/task-44\nTask Description: sleep 30", None), "2026-01-02T03:44:31Z"),
        // Steered with alt+m; written at the next opening.
        at(prompt(45, "Also mention the colour teal."), "2026-01-02T03:44:50Z"),
        at(response(46, None, serde_json::json!([{"name": "manage_task", "args": {"Action": "status"}}])), "2026-01-02T03:44:55Z"),
        at(result(47, "DONE", "Task: c/task-44 running", None), "2026-01-02T03:44:57Z"),
        at(response(48, Some("ok teal"), serde_json::json!([])), "2026-01-02T03:45:16Z"),
        // Queued without alt+m: recorded after the turn.
        at(prompt(49, "Finally name a fruit."), "2026-01-02T03:45:17Z"),
        at(response(50, Some("plum"), serde_json::json!([])), "2026-01-02T03:45:17Z"),
    ]
}

#[test]
fn a_message_steered_mid_turn_settles_its_outbox_entry() {
    let lines = observed_run();
    // Sent from Yahui while the command ran (the file held steps 42–44).
    let (before, _h1) = client_state(&lines[..3]);
    let mut ob = Outbox::default();
    ob.track(yahui_protocol::CommandId::new("c-steer"), sent("Also mention the colour teal."), &before);
    ob.track(yahui_protocol::CommandId::new("c-queued"), sent("Finally name a fruit."), &before);
    ob.on_command(&delivered_prompt("c-steer", "2026-01-02T03:44:34Z"));
    ob.on_command(&delivered_prompt("c-queued", "2026-01-02T03:44:59Z"));
    ob.settle(&before);
    assert!(ob.get("c-steer").is_some());

    let (after, _h2) = client_state(&lines);
    let u = after.item("u:45").expect("the steered message is an item");
    assert!(matches!(&u.body, ItemBody::UserMessage(m) if m.delivery == Some(Delivery::Steer)));
    ob.settle(&after);
    assert!(ob.get("c-steer").is_none(), "settled by the mid-turn user message");
    assert_eq!(ob.shown("c-steer").map(|i| i.as_str()), Some("u:45"));
    assert!(ob.get("c-queued").is_none(), "settled by the next turn's prompt");
}

/// Run 3: two messages held, alt+m: agy sends them as one user message,
/// their texts on separate lines (observed). Both outbox entries settle by
/// it (an entry from the app sent together with another used to stay
/// forever).
#[test]
fn messages_agy_sends_together_settle_their_outbox_entries() {
    let lines = vec![
        at(prompt(74, "Run a slow command, then say fine."), "2026-01-02T03:50:06Z"),
        at(response(75, None, serde_json::json!([{"name": "run_command", "args": {"CommandLine": "sleep 25"}}])), "2026-01-02T03:50:06Z"),
        at(result(76, "RUNNING", "Tool is running as a background task with task id: c/task-76\nTask Description: sleep 25", None), "2026-01-02T03:50:09Z"),
        at(prompt(77, "First: check the tests.\nSecond: then the docs."), "2026-01-02T03:50:21Z"),
        at(response(78, Some("fine"), serde_json::json!([])), "2026-01-02T03:50:40Z"),
    ];
    let (before, _h1) = client_state(&lines[..3]);
    let mut ob = Outbox::default();
    ob.track(yahui_protocol::CommandId::new("c1"), sent("First: check the tests."), &before);
    ob.track(yahui_protocol::CommandId::new("c2"), sent("Second: then the docs."), &before);
    // A text that is only part of a line does not count.
    ob.track(yahui_protocol::CommandId::new("c3"), sent("check the tests"), &before);
    for c in ["c1", "c2", "c3"] {
        ob.on_command(&delivered_prompt(c, "2026-01-02T03:50:12Z"));
    }
    let (after, _h2) = client_state(&lines);
    ob.settle(&after);
    assert!(ob.get("c1").is_none() && ob.get("c2").is_none(), "both settled by the combined message");
    assert_eq!(ob.shown("c2").map(|i| i.as_str()), Some("u:77"));
    assert!(ob.get("c3").is_some());
}

// ---------------------------------------------------------------------
// The error that ends a turn (agy 1.5.26 and 1.5.27, test sessions
// against a synthetic model endpoint): only in the conversation database
// (`conversations/<id>.db`, `steps.step_payload`); the transcript has the
// prompt and the retries. Payloads below are written field by field as the
// observed ones decode; the texts are the synthetic endpoint's.

const QUOTA_TEXT: &str = "agent executor error: generating and executing: Error 429, Message: Synthetic quota denial., Status: RESOURCE_EXHAUSTED, Details: [map[@type:type.googleapis.com/google.rpc.ErrorInfo domain:router/ metadata:map[errorId:provider-id-1 quotaResetDelay:5184s quotaResetTime:2030-01-02T03:04:05Z] reason:INDIVIDUAL_QUOTA_REACHED]]";
const QUOTA_INFO: &str = r#"{"@type":"type.googleapis.com/google.rpc.ErrorInfo","domain":"router/","metadata":{"errorId":"provider-id-1","quotaResetDelay":"5184s","quotaResetTime":"2030-01-02T03:04:05Z"},"reason":"INDIVIDUAL_QUOTA_REACHED"}"#;
const QUOTA_FAILURE: &str = r#"{"@type":"type.googleapis.com/google.rpc.QuotaFailure","violations":[{"description":"Individual quota reached","subject":"synthetic-account"}]}"#;
const RETRY_INFO: &str = r#"{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"2s"}"#;

fn pb_key(field: u64, wire: u64) -> Vec<u8> {
    pb_varint(field << 3 | wire)
}

fn pb_varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

fn pb_bytes(field: u64, body: &[u8]) -> Vec<u8> {
    let mut out = pb_key(field, 2);
    out.extend(pb_varint(body.len() as u64));
    out.extend(body);
    out
}

fn pb_num(field: u64, v: u64) -> Vec<u8> {
    let mut out = pb_key(field, 0);
    out.extend(pb_varint(v));
    out
}

/// A `CortexStep` with an error: `error_message` (24) → `error` (3) →
/// `CortexErrorDetails`, `should_show_user` (5) on the final one only.
fn error_step(text: &str, local_id: &str, code: u64, details: &[&str], shown: bool) -> Vec<u8> {
    let mut d = pb_bytes(1, b"Agent execution terminated due to error.");
    d.extend(pb_bytes(2, text.as_bytes()));
    d.extend(pb_bytes(3, format!("{text}\n(full error, longer)").as_bytes()));
    d.extend(pb_bytes(6, local_id.as_bytes()));
    d.extend(pb_num(7, code));
    d.extend(pb_bytes(9, text.as_bytes()));
    for x in details {
        d.extend(pb_bytes(10, x.as_bytes()));
    }
    let mut em = pb_bytes(3, &d);
    if shown {
        em.extend(pb_num(5, 1));
    }
    // Fields the reader does not know come before and after it.
    let mut step = pb_num(1, 17);
    step.extend(pb_bytes(24, &em));
    step.extend(pb_num(4, 3));
    step
}

/// The conversation database with `rows` (step, payload) in `steps`; with
/// `idx`, a step column (else the rows' order says the step).
fn write_db(home: &std::path::Path, rows: &[(u64, Vec<u8>)], idx: bool) {
    let db = agy::errors::db_path(&agy::app_dir(home), ID);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(&db).unwrap();
    if idx {
        c.execute_batch("CREATE TABLE IF NOT EXISTS steps (idx INTEGER PRIMARY KEY, step_payload BLOB, error_details BLOB)").unwrap();
    } else {
        c.execute_batch("CREATE TABLE IF NOT EXISTS steps (step_payload BLOB, error_details BLOB)").unwrap();
    }
    for (step, payload) in rows {
        if idx {
            c.execute("INSERT OR REPLACE INTO steps (idx, step_payload) VALUES (?1, ?2)", rusqlite::params![*step as i64, payload]).unwrap();
        } else {
            c.execute("INSERT INTO steps (step_payload) VALUES (?1)", rusqlite::params![payload]).unwrap();
        }
    }
}

fn retry_row(step: u64, text: &str) -> serde_json::Value {
    serde_json::json!({"step_index": step, "source": "SYSTEM", "type": "ERROR_MESSAGE", "status": "DONE", "created_at": "2026-01-02T03:04:06Z",
        "error": format!("API error (attempt {step}): {text}")})
}

fn notice(p: &yahui_agents::Projection, id: &str) -> Notice {
    match &p.item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::Notice(n) => n.clone(),
        other => panic!("{id}: {other:?}"),
    }
}

/// Structured quota 429 (1.5.26): the transcript has only the prompt; the
/// database's shown error fails the turn as a usage limit with agy's exact
/// text and the quota's reset time, and sets `live.limit`.
#[test]
fn a_quota_error_from_the_database_fails_the_turn_as_a_usage_limit() {
    let (home, path) = transcript(&[prompt(0, "go")]);
    write_db(home.path(), &[(0, pb_num(1, 14)), (1, error_step(QUOTA_TEXT, "local-id-1", 429, &[QUOTA_INFO, QUOTA_FAILURE, RETRY_INFO], true))], true);
    let f = read_all(&path, agy::factory).unwrap();
    let p = f.projection();
    let t = &p.turns_in_order()[0];
    assert_eq!((t.state, t.outcome.clone()), (TurnState::Ended, Some(TurnOutcome::Failed)));
    let e = t.error.clone().unwrap();
    assert_eq!(e.category, ErrorCategory::UsageLimit);
    assert_eq!(e.code.as_deref(), Some("INDIVIDUAL_QUOTA_REACHED"));
    assert_eq!(e.message.and_then(|m| m.text).as_deref(), Some(QUOTA_TEXT));
    assert_eq!(e.resets_at.as_deref(), Some("2030-01-02T03:04:05Z"));
    let l = p.facts().limit.clone().expect("live.limit");
    assert_eq!(l.resets_at.as_deref(), Some("2030-01-02T03:04:05Z"));
    assert_eq!(l.message.as_deref(), Some("Synthetic quota denial."));
    assert_eq!(l.limit_type.as_deref(), Some("INDIVIDUAL_QUOTA_REACHED"));
    let n = notice(p, "e:1");
    assert_eq!((n.text.as_str(), n.level), ("Synthetic quota denial.", Some(NoticeLevel::Error)));
    // The next prompt opens a turn of its own (it used to be a steer into
    // the turn that never ended), and its answer ends the limit.
    let (home, path) = transcript(&[prompt(0, "go"), prompt(2, "again"), response(3, Some("ok"), serde_json::json!([]))]);
    write_db(home.path(), &[(1, error_step(QUOTA_TEXT, "local-id-1", 429, &[QUOTA_INFO], true))], true);
    let f = read_all(&path, agy::factory).unwrap();
    let p = f.projection();
    let outcomes: Vec<Option<TurnOutcome>> = p.turns_in_order().iter().map(|t| t.outcome.clone()).collect();
    assert_eq!(outcomes, vec![Some(TurnOutcome::Failed), Some(TurnOutcome::Completed)]);
    assert!(p.facts().limit.is_none());
}

/// A quota with only its delay (no reset time): reset = the turn's start
/// plus the delay. The literal wording without details is a usage limit
/// too, without a reset.
#[test]
fn a_quota_reset_from_its_delay_or_none() {
    let info = r#"{"reason":"INDIVIDUAL_QUOTA_REACHED","metadata":{"quotaResetDelay":"5184s"}}"#;
    let (home, path) = transcript(&[prompt(0, "go")]);
    // No step column: a row per step, in order.
    write_db(home.path(), &[(0, pb_num(1, 14)), (1, error_step(QUOTA_TEXT, "local-id-2", 429, &[info], true))], false);
    let f = read_all(&path, agy::factory).unwrap();
    let e = f.projection().turns_in_order()[0].error.clone().unwrap();
    assert_eq!((e.category, e.resets_at.as_deref()), (ErrorCategory::UsageLimit, Some("2026-01-02T04:30:29Z")));
    let words = "agent executor error: generating and executing: Error 429, Message: Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h26m24s., Status: RESOURCE_EXHAUSTED, Details: []";
    let (home, path) = transcript(&[prompt(0, "go")]);
    write_db(home.path(), &[(1, error_step(words, "local-id-3", 429, &[], true))], true);
    let f = read_all(&path, agy::factory).unwrap();
    let e = f.projection().turns_in_order()[0].error.clone().unwrap();
    assert_eq!((e.category, e.resets_at), (ErrorCategory::UsageLimit, None));
    assert_eq!(
        f.projection().facts().limit.clone().unwrap().message.as_deref(),
        Some("Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h26m24s.")
    );
}

/// Plain 429 and 503 (1.5.26, 1.5.27): eight retry rows in the transcript
/// keep the turn running (notices with their attempt, `live.retry`); the
/// database's final error, written last, ends it as a rate limit or the
/// provider's. The retries' own database steps are not shown errors.
#[test]
fn retries_keep_the_turn_running_until_the_final_error() {
    for (code, text, category, word) in [
        (429, "Error 429, Message: Synthetic request rate limited., Status: RESOURCE_EXHAUSTED, Details: []", ErrorCategory::RateLimit, "RESOURCE_EXHAUSTED"),
        (503, "Error 503, Message: Synthetic service unavailable., Status: UNAVAILABLE, Details: []", ErrorCategory::Provider, "UNAVAILABLE"),
    ] {
        let mut lines = vec![prompt(0, "go")];
        lines.extend((1..=8).map(|s| retry_row(s, text)));
        let (home, path) = transcript(&lines);
        let mut rows: Vec<(u64, Vec<u8>)> = vec![(0, pb_num(1, 14))];
        rows.extend((1..=8).map(|s| (s, error_step(&format!("API error (attempt {s}): {text}"), &format!("retry-{s}"), code, &[], false))));
        write_db(home.path(), &rows, true);
        let mut f = yahui_agents::Follower::new(&path, agy::factory);
        while !matches!(f.poll().unwrap(), yahui_agents::Update::Nothing) {}
        let p = f.projection();
        assert_eq!(p.turns_in_order()[0].state, TurnState::Running, "{code}");
        let n = notice(p, "e:8");
        assert_eq!(n.attempt, Some(8), "{code}");
        assert_eq!(p.facts().retry.clone().and_then(|r| r.attempt), Some(8), "{code}");
        // The final error.
        let final_text = format!("agent executor error: generating and executing: {text}");
        write_db(home.path(), &[(9, error_step(&final_text, "local-final", code, &[], true))], true);
        while !matches!(f.poll().unwrap(), yahui_agents::Update::Nothing) {}
        let p = f.projection();
        let t = &p.turns_in_order()[0];
        assert_eq!(t.outcome, Some(TurnOutcome::Failed), "{code}");
        let e = t.error.clone().unwrap();
        assert_eq!((e.category, e.code.as_deref(), e.resets_at), (category, Some(word), None), "{code}");
        assert_eq!(e.message.and_then(|m| m.text), Some(final_text), "{code}");
        assert!(p.facts().retry.is_none() && p.facts().limit.is_none(), "{code}");
        assert_eq!(p.turns_in_order().len(), 1, "{code}");
    }
}

/// A question skipped with Esc ("A1: User Skipped") or whose step was
/// cancelled by quitting ("Step was canceled") ends so, in agy's words
/// (1.6.3). Before: both `succeeded`, "User Skipped" read as the answer.
#[test]
fn skipped_and_cancelled_questions_end_so() {
    let ask = |step: u64| response(step, None, serde_json::json!([{"name": "ask_question", "args": {"questions": [{"options": ["Plum", "Fig"], "question": "Which fruit?"}]}}]));
    let lines = vec![prompt(1, "ask me"), ask(2), result(3, "DONE", "A1: User Skipped", None), response(4, Some("Skipped."), serde_json::json!([])),
        prompt(5, "ask again"), ask(6), result(7, "DONE", "Step was canceled", None)];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let p = f.projection();
    let items = p.items_in_order();
    let q = tool(&items, "ask_question");
    assert_eq!(q[0].decision.as_ref().map(|d| d.outcome.clone()), Some(RequestOutcome::Skipped));
    assert!(matches!(&q[0].display, Some(ToolDisplay::Question { answers, .. }) if answers.is_empty()), "{:?}", q[0].display);
    assert_eq!(q[1].decision.as_ref().map(|d| d.outcome.clone()), Some(RequestOutcome::Cancelled));
}

/// agy quit with a question or a command open: once the conversation is
/// resumed the step reads "Step was canceled", and the resumed screen says
/// the turn was interrupted (1.6.3, observed for a question; a command's
/// step inferred). The turn ends `interrupted` there and the next prompt
/// has its own. Before: the turn stayed running until the next prompt, and
/// the command read `succeeded`.
#[test]
fn a_step_cancelled_by_quitting_ends_its_turn_interrupted() {
    let ask = response(2, None, serde_json::json!([{"name": "ask_question", "args": {"questions": [{"options": ["Mars", "Venus"], "question": "Which planet?"}]}}]));
    let run = response(5, None, serde_json::json!([{"name": "run_command", "args": {"CommandLine": "sleep 60"}}]));
    let lines = vec![prompt(1, "ask me"), ask, result(3, "DONE", "Step was canceled", None), prompt(4, "wait a minute"), run, result(6, "DONE", "Step was canceled", None)];
    let (_home, path) = transcript(&lines);
    let f = read_all(&path, agy::factory).unwrap();
    let p = f.projection();
    let turns = p.turns_in_order();
    assert_eq!(turns.len(), 2);
    for t in &turns {
        assert_eq!((t.state.clone(), t.outcome.clone(), t.end_reason.as_deref()), (TurnState::Ended, Some(TurnOutcome::Interrupted), Some("cancelled")), "{}", t.id.as_str());
    }
    let items = p.items_in_order();
    assert_eq!(tool(&items, "ask_question")[0].decision.as_ref().map(|d| d.outcome.clone()), Some(RequestOutcome::Cancelled));
    assert_eq!(tool(&items, "run_command")[0].state, ToolState::Interrupted);
}
