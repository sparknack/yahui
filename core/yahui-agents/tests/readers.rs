//! Reader tests on constructed fixtures. Every fixture here is CONSTRUCTED
//! from the documented formats of Claude Code, Codex, pi and omp with
//! placeholder values; none is copied from a real session.

use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use yahui_agents::{claude, codex, pi, read_all, ContentError, Follower, Update};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn append(path: &Path, s: &str) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    f.write_all(s.as_bytes()).unwrap();
}

fn item<'a>(f: &'a Follower, id: &str) -> &'a Item {
    f.projection().item(id).unwrap_or_else(|| panic!("no item {id}"))
}

fn tool<'a>(f: &'a Follower, id: &str) -> &'a ToolCall {
    match &item(f, id).body {
        ItemBody::ToolCall(t) => t,
        other => panic!("{id} is {}", other.kind()),
    }
}

// ---------------------------------------------------------------------
// Claude Code (constructed)

fn env(uuid: &str, parent: Option<&str>) -> Value {
    json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
           "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w", "gitBranch": "main", "version": "2.1.0", "userType": "external"})
}

fn with(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

fn claude_records() -> Vec<Value> {
    let big = "x".repeat(40_000);
    vec![
        with(env("u1", None), json!({"type":"user","promptId":"p1","origin":{"kind":"human"},"permissionMode":"default",
            "message":{"role":"user","content":"fix the bug"}})),
        with(env("a1", Some("u1")), json!({"type":"assistant","thinkingDurationMs": 1200, "requestId":"r1","apiBlockIndex":0,
            "message":{"id":"msg1","model":"model-x","role":"assistant","stop_reason":"tool_use","content":[{"type":"thinking","thinking":"plan","signature":"sig"}]}})),
        with(env("a2", Some("a1")), json!({"type":"assistant","requestId":"r1","apiBlockIndex":1,
            "message":{"id":"msg1","model":"model-x","role":"assistant","stop_reason":"tool_use","content":[{"type":"text","text":"Let me look."}]}})),
        with(env("a3", Some("a2")), json!({"type":"assistant","requestId":"r1","apiBlockIndex":2,
            "message":{"id":"msg1","model":"model-x","role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"cargo test\nmore","description":"Run tests"}}]}})),
        with(env("a4", Some("a3")), json!({"type":"assistant","requestId":"r1","apiBlockIndex":3,
            "message":{"id":"msg1","model":"model-x","role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_2","name":"Edit","input":{"file_path":"/w/a.rs","old_string":"a","new_string":"b"}}]}})),
        with(env("r1", Some("a3")), json!({"type":"user","sourceToolAssistantUUID":"a3",
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content": big,"is_error":false}]},
            "toolUseResult":{"stdout":"ok","stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false}})),
        with(env("r2", Some("a4")), json!({"type":"user","sourceToolAssistantUUID":"a4",
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_2","content":"The file was edited","is_error":false}]},
            "toolUseResult":{"filePath":"/w/a.rs","oldString":"a","newString":"b","originalFile":"a\n","userModified":false,"replaceAll":false,
                "structuredPatch":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":2,"lines":["-a","+b","+c"]}]}})),
        with(env("a5", Some("r2")), json!({"type":"assistant","message":{"id":"msg2","model":"model-x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_3","name":"Agent","input":{"description":"Explore code","prompt":"look","subagent_type":"Explore"}}]}})),
        with(env("r3", Some("a5")), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_3","content":[{"type":"text","text":"found it"}]}]},
            "toolUseResult":{"status":"completed","agentId":"ag1","agentType":"Explore","content":[{"type":"text","text":"found it"}],"totalDurationMs":5000,"totalTokens":10,"totalToolUseCount":2}})),
        with(env("c1", None), json!({"type":"system","subtype":"compact_boundary","content":"Conversation compacted","level":"info","logicalParentUuid":"r3",
            "compactMetadata":{"trigger":"auto","preTokens":150000,"postTokens":20000,"durationMs":3000}})),
        with(env("c2", Some("c1")), json!({"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true,"message":{"role":"user","content":"Summary of earlier work"}})),
        with(env("a6", Some("c2")), json!({"type":"assistant","message":{"id":"msg3","model":"model-x","role":"assistant","stop_reason":"end_turn",
            "content":[{"type":"text","text":"Done."}],"usage":{"input_tokens":10,"cache_read_input_tokens":1000,"cache_creation_input_tokens":5,"output_tokens":20}}})),
        with(env("t1", Some("a6")), json!({"type":"system","subtype":"turn_duration","durationMs":64000,"messageCount":12})),
        json!({"type":"brand-new-record","sessionId":"s1","token":"secret-value","payload":{"a":1}}),
        json!({"type":"cost-state","sessionId":"s1","totalCostUSD":1.5,"modelUsage":{"model-x":{"inputTokens":100,"outputTokens":50,"cacheReadInputTokens":10,"cacheCreationInputTokens":5,"thinkingTokens":3,"costUSD":1.5}}}),
        json!({"type":"custom-title","customTitle":"Bug hunt","sessionId":"s1"}),
        json!({"type":"last-prompt","lastPrompt":"fix the bug","leafUuid":"a6","sessionId":"s1"}),
        with(env("e1", Some("t1")), json!({"type":"attachment","attachment":{"type":"environment","snapshot":{"workingDirectory":"/w"}}})),
        with(env("u2", Some("e1")), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":[{"type":"text","text":"second"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"aGVsbG8="}}]}})),
        with(env("a7", Some("u2")), json!({"type":"assistant","message":{"id":"msg4","model":"model-x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":"toolu_4","name":"Read","input":{"file_path":"/w/b.rs"}}]}})),
        // Queued while the turn runs (Claude Code queues typed text only then).
        json!({"type":"queue-operation","operation":"enqueue","content":"and also this","deliveryId":"d1","sessionId":"s1","timestamp":"2026-01-01T00:00:00.000Z"}),
        with(env("i1", Some("a7")), json!({"type":"user","message":{"role":"user","content":"[Request interrupted by user]"}})),
    ]
}

#[test]
fn claude_full_read_maps_every_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut text = lines(&claude_records());
    // A malformed line between records.
    text.insert_str(text.find("{\"cwd\"").unwrap(), "{\"type\":\"user\", broken\n");
    std::fs::write(&path, &text).unwrap();
    // Sub-agent transcript and its descriptor.
    let sub = dir.path().join("s1").join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("agent-ag1.meta.json"), json!({"agentType":"Explore","toolUseId":"toolu_3"}).to_string()).unwrap();
    std::fs::write(
        sub.join("agent-ag1.jsonl"),
        lines(&[
            with(env("s1u", None), json!({"type":"user","isSidechain":true,"agentId":"ag1","message":{"role":"user","content":"look"}})),
            with(env("s1a", Some("s1u")), json!({"type":"assistant","isSidechain":true,"agentId":"ag1","message":{"id":"sm1","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"found it"}]}})),
        ]),
    )
    .unwrap();

    let mut f = read_all(&path, claude::factory).unwrap();
    let s = f.stats().clone();
    assert!(s.balanced(), "{s:?}");
    assert_eq!(s.malformed, 1);
    assert_eq!(s.unsupported.get("brand-new-record"), Some(&1));
    assert_eq!(s.hidden.get("model_context"), Some(&1));
    assert_eq!(s.hidden.get("bookkeeping"), Some(&1));

    // One assistant message for the text blocks of msg1.
    let ItemBody::AssistantMessage(m) = &item(&f, "m:msg1").body else { panic!() };
    assert_eq!(m.blocks.len(), 1);
    assert_eq!(m.phase, Some(MessagePhase::Commentary));
    let ItemBody::Reasoning(r) = &item(&f, "r:a1:0").body else { panic!() };
    assert_eq!(r.duration_ms, Some(1200));

    // Tool call + result merged; a large output is a reference.
    let bash = tool(&f, "t:toolu_1");
    assert_eq!(bash.state, ToolState::Succeeded);
    assert!(matches!(&bash.display, Some(ToolDisplay::Shell { command, description, .. }) if command.starts_with("cargo test") && description.as_deref() == Some("Run tests")));
    let out = bash.output.clone().unwrap();
    let c = out.content.clone().expect("40 000 bytes travel by reference");
    assert_eq!(c.size, 40_000);
    assert!(out.preview.as_ref().unwrap().len() <= PREVIEW_MAX_BYTES);
    let (chunk, size) = f.read_content(c.id.as_str(), &c.version, 0, 100_000).unwrap();
    assert_eq!((chunk.len(), size), (CHUNK_MAX_BYTES as usize, 40_000));
    let (chunk, _) = f.read_content(c.id.as_str(), &c.version, 32_768, 32_768).unwrap();
    assert_eq!(chunk.len(), 40_000 - 32_768);
    assert_eq!(f.read_content(c.id.as_str(), "other", 0, 10), Err(ContentError::Stale));

    let edit = tool(&f, "t:toolu_2");
    let Some(ToolDisplay::Diff { files }) = &edit.display else { panic!() };
    assert_eq!((files[0].added, files[0].removed), (Some(2), Some(1)));
    assert_eq!(files[0].op, FileOp::Modify);

    // Sub-agent launch: typed display, task, child transcript.
    let agent = tool(&f, "t:toolu_3");
    assert!(matches!(&agent.display, Some(ToolDisplay::Task { agent_type, .. }) if agent_type.as_deref() == Some("Explore")));
    assert_eq!(agent.duration_ms, Some(5000));
    let task = f.projection().facts().tasks.get("toolu_3").unwrap();
    assert_eq!(task.state, TaskState::Completed);
    let children = f.children();
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].launched_by.as_ref().map(|i| i.as_str()), Some("t:toolu_3"));
    let child = read_all(&children[0].path, claude::factory).unwrap();
    assert_eq!(child.projection().len(), 2);

    // Compaction with its summary.
    let ItemBody::Compaction(k) = &item(&f, "k:c1").body else { panic!() };
    assert_eq!((k.tokens_before, k.tokens_after, k.trigger.as_deref()), (Some(150_000), Some(20_000), Some("auto")));
    assert!(k.summary.is_some());

    // Turns: the first ended by end_turn + turn_duration, the second
    // interrupted with its running tool.
    let t1 = f.projection().turn("turn:u1").unwrap();
    assert_eq!((t1.state, t1.outcome.clone(), t1.duration_ms), (TurnState::Ended, Some(TurnOutcome::Completed), Some(64_000)));
    let t2 = f.projection().turn("turn:u2").unwrap();
    assert_eq!(t2.outcome, Some(TurnOutcome::Interrupted));
    assert_eq!(tool(&f, "t:toolu_4").state, ToolState::Interrupted);
    let ItemBody::UserMessage(u2) = &item(&f, "u:u2").body else { panic!() };
    assert!(matches!(&u2.blocks[1], Block::Image(MediaBlock { content: Some(c), mime: Some(m), .. }) if c.size == 5 && m == "image/png"));

    // Info: title, usage, settings, context, queue.
    let info = f.projection().info();
    assert_eq!(info.title.as_deref(), Some("Bug hunt"));
    assert_eq!(info.usage.as_ref().unwrap().cost.as_ref().unwrap().amount, 1.5);
    assert_eq!(info.setting(&SettingCategory::Model).unwrap().value, "model-x");
    assert_eq!(info.context.as_ref().unwrap().used_tokens, Some(1015));
    assert_eq!(f.projection().facts().queue.len(), 1);

    // Unknown record: generic fallback, secrets masked.
    let unknown = f.projection().items_in_order().into_iter().find(|i| matches!(i.body, ItemBody::Unsupported(_))).unwrap();
    let ItemBody::Unsupported(u) = &unknown.body else { panic!() };
    assert_eq!(u.label, "brand-new-record");
    assert!(!u.preview.as_ref().unwrap().contains("secret-value"));
    // Malformed line: a gap.
    assert!(f.projection().items_in_order().iter().any(|i| matches!(&i.body, ItemBody::Gap(g) if g.reason == GapReason::Unreadable)));
}

#[test]
fn claude_streaming_partial_records_and_growth() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let recs = claude_records();
    let mut f = Follower::new(&path, claude::factory);
    assert!(matches!(f.poll().unwrap(), Update::Nothing));
    // First record, then the tool call split across two writes.
    append(&path, &lines(&recs[..1]));
    let Update::Changes(c1) = f.poll().unwrap() else { panic!() };
    assert_eq!((c1.base_revision, c1.revision), (0, 1));
    let call = format!("{}\n", recs[3]);
    let (a, b) = call.split_at(call.len() / 2);
    append(&path, a);
    assert!(matches!(f.poll().unwrap(), Update::Nothing), "a partial record is held");
    append(&path, b);
    let Update::Changes(c2) = f.poll().unwrap() else { panic!() };
    assert_eq!(c2.base_revision, 1);
    let running = c2.items.iter().find(|i| i.id.as_str() == "t:toolu_1").unwrap().clone();
    let ItemBody::ToolCall(t) = &running.body else { panic!() };
    assert_eq!(t.state, ToolState::Running);
    // The result revises the same item in place.
    append(&path, &lines(&recs[5..6]));
    let Update::Changes(c3) = f.poll().unwrap() else { panic!() };
    let done = c3.items.iter().find(|i| i.id.as_str() == "t:toolu_1").unwrap();
    assert_eq!(done.position, running.position);
    assert!(done.revision.numeric_cmp(&running.revision).is_gt());
    let ItemBody::ToolCall(t) = &done.body else { panic!() };
    assert_eq!(t.state, ToolState::Succeeded);
}

#[test]
fn claude_interrupt_marker_as_a_text_block_ends_the_turn_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(
        &path,
        lines(&[
            with(env("u1", None), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"work for a while"}})),
            with(env("i1", Some("u1")), json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}})),
        ]),
    )
    .unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].outcome, Some(TurnOutcome::Interrupted));
    assert_eq!(f.projection().items_in_order().len(), 1, "the marker is not a message");
}

/// The first two lines of a diff tool's diff.
fn diff_headers(f: &Follower, id: &str) -> Vec<String> {
    let Some(ToolDisplay::Diff { files }) = &tool(f, id).display else { panic!("{id}: no diff") };
    let text = files[0].diff.as_ref().and_then(|d| d.text.clone()).expect("an inline diff");
    text.lines().take(2).map(str::to_owned).collect()
}

/// Claude Code names files by absolute path: the diff's file headers are
/// `a/<path>` and `b/<path>` without a doubled slash (as git writes them),
/// both for the diff computed from the call and for the one from the
/// result's hunks.
#[test]
fn claude_diff_headers_of_an_absolute_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let file = "/Users/example/demo/src/cli.rs";
    std::fs::write(
        &path,
        lines(&[
            with(env("u1", None), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"rename the flag"}})),
            with(env("a1", Some("u1")), json!({"type":"assistant","message":{"id":"m1","model":"model-x","role":"assistant","stop_reason":"tool_use",
                "content":[{"type":"tool_use","id":"toolu_e","name":"Edit","input":{"file_path":file,"old_string":"quiet","new_string":"silent"}}]}})),
        ]),
    )
    .unwrap();
    let want = vec!["--- a/Users/example/demo/src/cli.rs".to_owned(), "+++ b/Users/example/demo/src/cli.rs".to_owned()];
    assert_eq!(diff_headers(&read_all(&path, claude::factory).unwrap(), "t:toolu_e"), want, "computed from the call");
    append(
        &path,
        &lines(&[with(env("r1", Some("a1")), json!({"type":"user","sourceToolAssistantUUID":"a1",
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_e","content":"The file was updated."}]},
            "toolUseResult":{"filePath":file,"oldString":"quiet","newString":"silent","structuredPatch":[{"oldStart":4,"oldLines":1,"newStart":4,"newLines":1,"lines":["-quiet","+silent"]}]}}))]),
    );
    assert_eq!(diff_headers(&read_all(&path, claude::factory).unwrap(), "t:toolu_e"), want, "from the result's hunks");
}

/// A call the user rejected, in a result record without `toolDenialKind`:
/// Claude Code's rejection is an error result whose content starts with
/// its fixed rejection sentence (with feedback, the user's words follow)
/// and whose `toolUseResult` is the string "User rejected tool use"
/// (SDK form: "Error: User declined tool execution."). A failure or a
/// success that only contains such words keeps its outcome.
#[test]
fn claude_rejection_without_its_kind_is_rejected_and_other_results_keep_their_outcome() {
    const REJECTED: &str = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file).";
    let call = |n: usize, name: &str, input: Value| {
        let parent = if n == 1 { "u1".to_owned() } else { format!("r{}", n - 1) };
        with(env(&format!("a{n}"), Some(&parent)), json!({"type":"assistant","message":{"id": format!("m{n}"),"model":"model-x","role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id": format!("toolu_{n}"),"name": name,"input": input}]}}))
    };
    let result = |n: usize, content: String, is_error: bool, tur: Value| {
        with(env(&format!("r{n}"), Some(&format!("a{n}"))), json!({"type":"user","sourceToolAssistantUUID": format!("a{n}"),
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id": format!("toolu_{n}"),"content": content,"is_error": is_error}]},
            "toolUseResult": tur}))
    };
    let bash = |c: &str| json!({"command": c});
    let recs = vec![
        with(env("u1", None), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"clean up and push"}})),
        // Rejected.
        call(1, "Bash", bash("rm -rf build")),
        result(1, format!("{REJECTED} STOP what you are doing and wait for the user to tell you how to proceed."), true, json!("User rejected tool use")),
        // Rejected with the user's feedback.
        call(2, "Edit", json!({"file_path":"/Users/example/demo/src/cli.rs","old_string":"a","new_string":"b"})),
        result(2, format!("{REJECTED} To tell you how to proceed, the user said:\nKeep the old name"), true, json!("User rejected tool use")),
        // Declined (SDK form).
        call(3, "Bash", bash("git push")),
        result(3, "Error: User declined tool execution.".into(), true, json!("Error: User declined tool execution.")),
        // Failures whose output mentions the words.
        call(4, "Bash", bash("grep -r proceed notes")),
        result(4, format!("Exit code 2\n{REJECTED}\ngrep: notes/old: Permission denied"), true, json!(format!("Error: Exit code 2\n{REJECTED}\ngrep: notes/old: Permission denied"))),
        call(5, "Bash", bash("cat run.log")),
        result(5, "Exit code 1\nUser rejected tool use".into(), true, json!("Error: Exit code 1\nUser rejected tool use")),
        // A success that shows the words.
        call(6, "Read", json!({"file_path":"/Users/example/demo/notes/denials.md"})),
        result(6, format!("1\t{REJECTED}\n2\tUser declined tool execution"), false, json!({"type":"text","file":{"filePath":"/Users/example/demo/notes/denials.md","content":"","numLines":2,"startLine":1,"totalLines":2}})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    for (id, want) in [
        ("t:toolu_1", ToolState::Rejected),
        ("t:toolu_2", ToolState::Rejected),
        ("t:toolu_3", ToolState::Rejected),
        ("t:toolu_4", ToolState::Failed),
        ("t:toolu_5", ToolState::Failed),
        ("t:toolu_6", ToolState::Succeeded),
    ] {
        let t = tool(&f, id);
        assert_eq!(t.state, want, "{id}");
        let denied = t.decision.as_ref().map(|d| d.outcome.clone());
        assert_eq!(denied, (want == ToolState::Rejected).then_some(RequestOutcome::Denied), "{id}");
    }
    assert_eq!(tool(&f, "t:toolu_1").decision.as_ref().unwrap().label, None, "no kind is named");
    assert_eq!(tool(&f, "t:toolu_5").error.as_deref(), Some("Exit code 1"));
}

#[test]
fn claude_rewritten_or_truncated_file_resets_the_generation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let recs = claude_records();
    std::fs::write(&path, lines(&recs[..6])).unwrap();
    let mut f = Follower::new(&path, claude::factory);
    assert!(matches!(f.poll().unwrap(), Update::Changes(_)));
    let gen = f.generation().to_owned();
    let out = tool(&f, "t:toolu_1").output.clone().unwrap().content.unwrap();
    // Rewritten from the top (same inode, other content).
    let mut w = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    w.write_all(lines(&recs[1..7]).as_bytes()).unwrap();
    drop(w);
    assert!(matches!(f.poll().unwrap(), Update::Reset("file_rewritten")));
    assert_ne!(f.generation(), gen);
    assert_eq!(f.read_content(out.id.as_str(), &out.version, 0, 10), Err(ContentError::Stale));
    assert!(matches!(f.poll().unwrap(), Update::Changes(_)));
    // Truncated.
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(10).unwrap();
    assert!(matches!(f.poll().unwrap(), Update::Reset("file_truncated")));
}

// ---------------------------------------------------------------------
// Codex (constructed)

fn codex_records() -> Vec<Value> {
    let ts = "2026-01-01T00:00:00.000Z";
    let r = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p});
    vec![
        r("session_meta", json!({"id":"0199a0a0-0000-7000-8000-000000000001","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli","model_provider":"openai","history_mode":"legacy","git":{"branch":"main"}})),
        r("turn_context", json!({"turn_id":"t1","cwd":"/w","approval_policy":"on-request","sandbox_policy":{"type":"workspace-write"},"model":"gpt-x","effort":"medium","summary":"auto"})),
        r("event_msg", json!({"type":"task_started","turn_id":"t1","model_context_window":200000})),
        r("response_item", json!({"type":"message","role":"user","content":[{"type":"input_text","text":"fix it"}]})),
        r("event_msg", json!({"type":"user_message","message":"fix it","images":[],"local_images":[]})),
        r("response_item", json!({"type":"reasoning","id":"rs1","summary":[{"type":"summary_text","text":"**Looking** at code"}],"encrypted_content":"opaque"})),
        r("event_msg", json!({"type":"agent_reasoning","text":"**Looking** at code"})),
        r("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"cargo build\",\"workdir\":\"/w\"}","call_id":"call_1"})),
        r("response_item", json!({"type":"function_call_output","call_id":"call_1","output":"Process exited with code 101\nerror: build failed"})),
        r("response_item", json!({"type":"custom_tool_call","name":"apply_patch","call_id":"call_2","input":"*** Begin Patch\n*** Update File: a.rs\n@@\n-a\n+b\n*** End Patch\n"})),
        r("event_msg", json!({"type":"patch_apply_end","call_id":"call_2","turn_id":"t1","stdout":"","stderr":"","success":true,"changes":{"/w/a.rs":{"type":"update","unified_diff":"@@ -1 +1 @@\n-a\n+b\n"}}})),
        r("response_item", json!({"type":"custom_tool_call_output","call_id":"call_2","output":"Success"})),
        r("response_item", json!({"type":"function_call","name":"update_plan","arguments":"{\"plan\":[{\"step\":\"build\",\"status\":\"completed\"},{\"step\":\"test\",\"status\":\"in_progress\"}]}","call_id":"call_3"})),
        r("response_item", json!({"type":"function_call_output","call_id":"call_3","output":"Plan updated"})),
        r("event_msg", json!({"type":"agent_message","message":"Fixed.","phase":"final_answer"})),
        r("event_msg", json!({"type":"token_count","info":{"total_token_usage":{"input_tokens":70,"cached_input_tokens":10,"output_tokens":20,"reasoning_output_tokens":5,"total_tokens":90},"last_token_usage":{"input_tokens":40},"model_context_window":200000},"rate_limits":{"primary":{"used_percent":12.5,"window_minutes":300,"resets_at":1700000000},"secondary":{"used_percent":3.0}}})),
        r("event_msg", json!({"type":"task_complete","turn_id":"t1","last_agent_message":"Fixed.","duration_ms":4000})),
        r("world_state", json!({"full":true,"state":{}})),
        r("turn_context", json!({"turn_id":"t2","cwd":"/w","approval_policy":"on-request","model":"gpt-y","effort":"medium"})),
        r("event_msg", json!({"type":"task_started","turn_id":"t2"})),
        r("event_msg", json!({"type":"user_message","message":"run tests"})),
        r("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"cargo test\"}","call_id":"call_4"})),
        r("event_msg", json!({"type":"turn_aborted","turn_id":"t2","reason":"interrupted"})),
        r("compacted", json!({"message":"Summary of the thread","window_number":1})),
        r("event_msg", json!({"type":"context_compacted"})),
        r("event_msg", json!({"type":"future_event_kind","x":1})),
    ]
}

#[test]
fn codex_rollout_maps_turns_tools_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000001.jsonl");
    std::fs::write(&path, lines(&codex_records())).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    let s = f.stats();
    assert!(s.balanced(), "{s:?}");
    assert_eq!(s.hidden.get("model_history"), Some(&1));
    assert_eq!(s.hidden.get("duplicate_of_response_item"), Some(&1));
    assert_eq!(s.unsupported.get("event_msg:future_event_kind"), Some(&1));

    let t1 = f.projection().turn("turn:t1").unwrap();
    assert_eq!((t1.state, t1.outcome.clone(), t1.duration_ms), (TurnState::Ended, Some(TurnOutcome::Completed), Some(4000)));
    assert_eq!(t1.origin.as_ref().unwrap().kind, TurnOriginKind::Prompt);
    let build = tool(&f, "t:call_1");
    assert_eq!(build.state, ToolState::Failed);
    assert!(matches!(&build.display, Some(ToolDisplay::Shell { exit_code: Some(101), cwd: Some(c), .. }) if c == "/w"));
    let patch = tool(&f, "t:call_2");
    assert_eq!(patch.state, ToolState::Succeeded);
    assert!(matches!(&patch.display, Some(ToolDisplay::Diff { files }) if files[0].path == "/w/a.rs" && files[0].added == Some(1)));
    let plan = f.projection().facts().plan.as_ref().unwrap();
    assert_eq!(plan.entries[1].status, PlanStatus::InProgress);
    let ItemBody::Reasoning(r) = &item(&f, "r:rs1").body else { panic!() };
    assert_eq!(r.visibility, ReasoningVisibility::Summary);
    assert_eq!(r.subject.as_deref(), Some("Looking"));

    let t2 = f.projection().turn("turn:t2").unwrap();
    assert_eq!(t2.outcome, Some(TurnOutcome::Interrupted));
    assert_eq!(tool(&f, "t:call_4").state, ToolState::Interrupted);

    let info = f.projection().info();
    assert_eq!(info.setting(&SettingCategory::Model).unwrap().value, "gpt-y");
    assert_eq!(info.setting(&SettingCategory::Sandbox).unwrap().value, "workspace-write");
    assert_eq!(info.usage.as_ref().unwrap().total_tokens, Some(90));
    assert_eq!(info.context.as_ref().unwrap().window_tokens, Some(200_000));
    assert_eq!(info.rate_limits[0].window, "300m");
    assert_eq!(info.rate_limits[0].period_s, Some(18_000), "window_minutes × 60");
    assert_eq!(info.rate_limits[0].resets_at.as_deref(), Some("2023-11-14T22:13:20Z"));
    // A window without `window_minutes`: named by its key, no period.
    assert_eq!((info.rate_limits[1].window.as_str(), info.rate_limits[1].period_s), ("secondary", None));
    assert_eq!(info.branch.as_deref(), Some("main"));
    // The model change is a config_change item; the compaction is one item.
    let kinds: Vec<&str> = f.projection().items_in_order().iter().map(|i| i.kind()).collect();
    assert_eq!(kinds.iter().filter(|k| **k == "config_change").count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == "compaction").count(), 1);
}

/// The account a Codex session belongs to (`info.account`): from
/// `session_meta`'s `creator_user_id` and `creator_account_id` (Codex's
/// open source; synthetic ids), as an opaque key that is the same for the
/// same login in every session and never the ids themselves.
#[test]
fn codex_session_meta_names_the_account_by_an_opaque_key() {
    let dir = tempfile::tempdir().unwrap();
    let account_of = |name: &str, meta: Value| {
        let path = dir.path().join(format!("rollout-2026-01-01T00-00-00-{name}.jsonl"));
        let mut base = json!({"id": name, "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w", "originator": "codex_cli_rs", "cli_version": "0.1.0", "source": "cli"});
        for (k, v) in meta.as_object().unwrap() {
            base[k] = v.clone();
        }
        let recs = [
            json!({"timestamp": "2026-01-01T00:00:00.000Z", "type": "session_meta", "payload": base}),
            json!({"timestamp": "2026-01-01T00:00:01.000Z", "type": "event_msg", "payload": {"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":5.0,"window_minutes":300,"resets_at":1700000000}}}}),
        ];
        std::fs::write(&path, lines(&recs)).unwrap();
        read_all(&path, codex::factory).unwrap().projection().info().account.clone()
    };
    let a = account_of("0199a0a0-0000-7000-8000-00000000000a", json!({"creator_user_id": "user-synthetic-1", "creator_account_id": "acct-synthetic-1"}));
    let key = a.clone().expect("a key");
    assert_eq!(key.len(), 32);
    assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(!key.contains("synthetic"), "never the ids themselves");
    assert_eq!(
        account_of("0199a0a0-0000-7000-8000-00000000000b", json!({"creator_user_id": "user-synthetic-1", "creator_account_id": "acct-synthetic-1"})),
        a,
        "the same login in another session"
    );
    assert_ne!(account_of("0199a0a0-0000-7000-8000-00000000000c", json!({"creator_user_id": "user-synthetic-2", "creator_account_id": "acct-synthetic-1"})), a, "another member of the workspace");
    assert_ne!(account_of("0199a0a0-0000-7000-8000-00000000000d", json!({"creator_user_id": "user-synthetic-1", "creator_account_id": "acct-synthetic-2"})), a, "the same user in another workspace");
    assert_eq!(account_of("0199a0a0-0000-7000-8000-00000000000e", json!({"creator_account_id": "acct-synthetic-1"})), None, "no user: no key");
    assert_eq!(account_of("0199a0a0-0000-7000-8000-00000000000f", json!({})), None, "older sessions name no account");
}

/// A command that exits non-zero: unified exec's output starts with a
/// header (`Chunk ID`, `Wall time`, `Process exited with code N`,
/// `Original token count`, `Output:`), the older form with `Exit code: N`.
/// The error line is the exit-code line, not the header's first line.
#[test]
fn codex_failed_command_error_is_its_exit_line() {
    let ts = "2026-01-01T00:00:00.000Z";
    let r = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p});
    let call = |id: &str, cmd: &str| r("response_item", json!({"type":"function_call","name":"exec_command","arguments": json!({"cmd": cmd, "workdir": "/w"}).to_string(),"call_id": id}));
    let out = |id: &str, text: &str| r("response_item", json!({"type":"function_call_output","call_id": id,"output": text}));
    let recs = vec![
        r("session_meta", json!({"id":"0199a0a0-0000-7000-8000-0000000000e1","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli"})),
        r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
        r("event_msg", json!({"type":"user_message","message":"check it"})),
        call("call_1", "make check"),
        out("call_1", "Chunk ID: 3f9a2c\nWall time: 0.8100 seconds\nProcess exited with code 2\nOriginal token count: 12\nOutput:\nmake: *** [check] Error 2\n"),
        call("call_2", "make lint"),
        out("call_2", "Exit code: 1\nWall time: 0.2 seconds\nOutput:\nlint: 3 warnings\n"),
        r("event_msg", json!({"type":"task_complete","turn_id":"t1","duration_ms":2000})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-0000000000e1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    for (id, code, line) in [("t:call_1", 2, "Process exited with code 2"), ("t:call_2", 1, "Exit code: 1")] {
        let t = tool(&f, id);
        assert_eq!(t.state, ToolState::Failed, "{id}");
        assert_eq!(t.error.as_deref(), Some(line), "{id}");
        assert!(matches!(&t.display, Some(ToolDisplay::Shell { exit_code: Some(c), .. }) if *c == code), "{id}");
    }
}

/// Codex auto-compaction (constructed): the token count past
/// the limit says it starts once the turn's tools returned; the compaction
/// record, or the model answering again, says it ended.
#[test]
fn codex_auto_compaction_is_live_until_its_record() {
    let ts = "2026-01-01T00:00:00.000Z";
    let r = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p});
    let count = |n: u64| r("event_msg", json!({"type":"token_count","info":{"total_token_usage":{"total_tokens":n},"last_token_usage":{"input_tokens":n - 100,"total_tokens":n},"model_context_window":100000}}));
    let recs = vec![
        r("session_meta", json!({"id":"0199a0a0-0000-7000-8000-000000000002","timestamp":ts,"cwd":"/w","cli_version":"0.1.0","history_mode":"legacy"})),
        r("event_msg", json!({"type":"task_started","turn_id":"t1","model_context_window":100000})),
        r("event_msg", json!({"type":"user_message","message":"go"})),
        r("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"ls\"}","call_id":"c1"})),
        count(50_000),
        r("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"ls\"}","call_id":"c2"})),
        count(96_000),
        r("response_item", json!({"type":"function_call_output","call_id":"c1","output":"Process exited with code 0\na"})),
        r("response_item", json!({"type":"function_call_output","call_id":"c2","output":"Process exited with code 0\nb"})),
        r("compacted", json!({"message":"","window_number":1})),
        r("event_msg", json!({"type":"context_compacted"})),
        count(96_000),
        r("response_item", json!({"type":"reasoning","id":"rs9","summary":[],"encrypted_content":"opaque"})),
    ];
    // After each record and 3 s of silence: compacting? Under the limit no; past it, not while
    // the calls run; once they returned yes; the compaction record ends it; the model answering
    // ends it too.
    let want = [false, false, false, false, false, false, false, false, true, false, false, true, false];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000002.jsonl");
    std::fs::write(&path, lines(&recs[..1])).unwrap();
    let mut f = read_all(&path, codex::factory).unwrap();
    let compacting = |f: &mut Follower| {
        f.poll().unwrap();
        f.projection().facts().compacting
    };
    let mut got = vec![false];
    for rec in &recs[1..] {
        append(&path, &lines(std::slice::from_ref(rec)));
        // The grace: right after a record (output, a call returning), never.
        assert!(!compacting(&mut f), "said at once after {rec}");
        codex::clock::advance(std::time::Duration::from_secs(3));
        let now = compacting(&mut f);
        got.push(now);
        if now {
            // The bound: 3 minutes without the compaction record, the plain working row again.
            codex::clock::advance(std::time::Duration::from_secs(170));
            assert!(compacting(&mut f), "still within the bound");
            codex::clock::advance(std::time::Duration::from_secs(10));
            assert!(!compacting(&mut f), "past the bound");
        }
    }
    assert_eq!(got, want);
}

/// Codex 0.170 in code mode with paginated items, as observed on a real
/// session: the model's tool calls are `exec` scripts
/// (`custom_tool_call`) and `wait {cell_id}` calls; the commands and patches
/// they ran are `item_completed` items with snake_case fields (`parsed_cmd`,
/// `aggregated_output`, `changes` keyed by path); a message typed while the
/// turn runs is a further `UserMessage` in it; a question's answers are the
/// output JSON; Esc in an approval dialog ends the call with "aborted by
/// user". CONSTRUCTED: the same structure with placeholder values.
fn codex_code_mode_records() -> Vec<Value> {
    let ts = "2026-01-01T00:00:00.000Z";
    let r = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p});
    let done = |item: Value| r("event_msg", json!({"type":"item_completed","thread_id":"th","turn_id":"t1","item":item,"started_at_ms":1,"completed_at_ms":2}));
    vec![
        r("session_meta", json!({"id":"0199a0a0-0000-7000-8000-000000000002","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.170.0","source":"cli","model_provider":"openai"})),
        r("turn_context", json!({"turn_id":"t1","cwd":"/w","approval_policy":"on-request","sandbox_policy":{"type":"workspace-write"},"model":"gpt-x","effort":"low"})),
        r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
        done(json!({"type":"UserMessage","id":"u1","client_id":"c1","content":[{"type":"text","text":"do things","text_elements":[]}]})),
        r("response_item", json!({"type":"custom_tool_call","id":"ct1","status":"completed","call_id":"call_1","name":"exec","input":"const r = await tools.exec_command({cmd:\"rg word\"}); text(r.output);"})),
        done(json!({"type":"CommandExecution","id":"exec-1","process_id":"1","command":["/bin/zsh","-lc","rg word"],"cwd":"/w","parsed_cmd":[{"type":"search","cmd":"rg word","query":"word","path":null}],"source":"unified_exec_startup","status":"completed","aggregated_output":"a.txt:word\n","exit_code":0,"duration":{"secs":1,"nanos":500000000}})),
        r("response_item", json!({"type":"custom_tool_call_output","id":"o1","call_id":"call_1","output":[{"type":"input_text","text":"Script completed"},{"type":"input_text","text":"a.txt:word\n"}]})),
        done(json!({"type":"CommandExecution","id":"exec-2","process_id":"2","command":["/bin/zsh","-lc","cat a.txt"],"cwd":"/w","parsed_cmd":[{"type":"read","cmd":"cat a.txt","name":"a.txt","path":"a.txt"}],"source":"unified_exec_startup","status":"completed","aggregated_output":"word\n","exit_code":0})),
        done(json!({"type":"CommandExecution","id":"exec-3","process_id":"3","command":["/bin/zsh","-lc","make"],"cwd":"file:///w","parsed_cmd":[{"type":"unknown","cmd":"make"}],"source":"unified_exec_startup","status":"completed","aggregated_output":"boom\n","exit_code":2})),
        done(json!({"type":"FileChange","id":"fc1","changes":{"/w/a.txt":{"type":"update","unified_diff":"@@ -1 +1,2 @@\n word\n+more\n","move_path":null}},"status":"completed","stdout":"","stderr":""})),
        done(json!({"type":"UserMessage","id":"u2","client_id":"c2","content":[{"type":"text","text":"also this","text_elements":[]}]})),
        r("response_item", json!({"type":"function_call","name":"wait","arguments":"{\"cell_id\":\"6\",\"yield_time_ms\":30000}","call_id":"call_2"})),
        r("response_item", json!({"type":"function_call_output","call_id":"call_2","output":"Script completed"})),
        r("response_item", json!({"type":"function_call","name":"request_user_input","arguments":"{\"questions\":[{\"id\":\"color\",\"header\":\"Color\",\"question\":\"Which color?\",\"options\":[{\"label\":\"red\",\"description\":\"r\"},{\"label\":\"green\",\"description\":\"g\"}]}]}","call_id":"call_3"})),
        r("response_item", json!({"type":"function_call_output","call_id":"call_3","output":"{\"answers\":{\"color\":{\"answers\":[\"green\"]}}}"})),
        r("response_item", json!({"type":"custom_tool_call","id":"ct4","status":"completed","call_id":"call_4","name":"exec","input":"const r = await tools.exec_command({cmd:\"ls\",sandbox_permissions:\"require_escalated\"});"})),
        r("response_item", json!({"type":"custom_tool_call_output","id":"o4","call_id":"call_4","output":"aborted by user after 3.0s"})),
        r("event_msg", json!({"type":"turn_aborted","turn_id":"t1","reason":"interrupted"})),
        // A background command of the stopped turn finishes later.
        done(json!({"type":"CommandExecution","id":"exec-4","process_id":"4","command":["/bin/zsh","-lc","sleep 9"],"cwd":"/w","parsed_cmd":[{"type":"unknown","cmd":"sleep 9"}],"source":"unified_exec_startup","status":"completed","aggregated_output":"","exit_code":0})),
    ]
}

#[test]
fn codex_code_mode_items_and_answers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000002.jsonl");
    std::fs::write(&path, lines(&codex_code_mode_records())).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    let s = f.stats();
    assert!(s.balanced(), "{s:?}");
    assert!(s.unsupported.is_empty() && s.malformed == 0, "{s:?}");

    // parsed_cmd search / read become those displays; output and duration are read.
    let search = tool(&f, "t:exec-1");
    assert_eq!(search.kind, ToolKind::Search);
    assert!(matches!(&search.display, Some(ToolDisplay::Search { mode: SearchMode::Content, pattern: Some(p), root: Some(r), .. }) if p == "word" && r == "/w"));
    assert!(search.output.is_some());
    assert_eq!(search.duration_ms, Some(1500));
    let read = tool(&f, "t:exec-2");
    assert!(matches!(&read.display, Some(ToolDisplay::Read { path, .. }) if path == "/w/a.txt"));
    // An unparsed command stays a shell command; a nonzero exit fails it.
    let make = tool(&f, "t:exec-3");
    assert_eq!(make.state, ToolState::Failed);
    assert!(matches!(&make.display, Some(ToolDisplay::Shell { exit_code: Some(2), cwd: Some(c), .. }) if c == "/w"));
    // The FileChange item carries the diff.
    let patch = tool(&f, "t:fc1");
    assert!(matches!(&patch.display, Some(ToolDisplay::Diff { files }) if files[0].path == "/w/a.txt" && files[0].added == Some(1) && files[0].removed == Some(0)));
    // A message typed while the turn ran was taken into it.
    let ItemBody::UserMessage(u1) = &item(&f, "u:u1").body else { panic!() };
    assert_eq!(u1.delivery, None);
    let ItemBody::UserMessage(u2) = &item(&f, "u:u2").body else { panic!() };
    assert_eq!(u2.delivery, Some(Delivery::Steer));
    // Code mode's wait is not an agent tool.
    assert_eq!(tool(&f, "t:call_2").kind, ToolKind::Other);
    // The question's recorded answer.
    let q = tool(&f, "t:call_3");
    assert!(matches!(&q.display, Some(ToolDisplay::Question { answers, .. })
        if answers.len() == 1 && answers[0].answers == vec!["green".to_owned()] && answers[0].question.as_deref() == Some("Which color?")));
    // Codex offers "None of the above" with notes on every question, with
    // `is_other` or without.
    let Some(ToolDisplay::Question { questions, .. }) = &q.display else { panic!() };
    assert_eq!(questions[0].allows_text, Some(true));
    // Esc in the approval dialog: the call is interrupted, not succeeded.
    assert_eq!(tool(&f, "t:call_4").state, ToolState::Interrupted);
    assert_eq!(f.projection().turn("turn:t1").unwrap().outcome, Some(TurnOutcome::Interrupted));
    // ... and stays in it: no turn of unknown origin.
    assert_eq!(item(&f, "t:exec-4").turn_id.as_ref().map(|t| t.as_str()), Some("turn:t1"));
    assert_eq!(f.projection().turns_in_order().len(), 1);
}

/// Codex 0.172's asynchronous question (`request_user_input_async`) as
/// observed: the call, the async agent message that repeats
/// it (with `questions`), `{"accepted":true}` at once, and later the
/// answer as a user message in the reply envelope. CONSTRUCTED: the same
/// structure with placeholder values.
#[test]
fn codex_async_question_and_its_answer() {
    let ts = "2026-01-01T00:00:00.000Z";
    let r = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p});
    let done = |item: Value| r("event_msg", json!({"type":"item_completed","thread_id":"th","turn_id":"t1","item":item}));
    let reply = "<send_user_message_question_reply>\n[{\"answer\":\"Green\",\"question\":\"Which color?\",\"questionItemId\":\"[\\\"request_user_input_async\\\",\\\"call_9\\\",0]\"}]\n</send_user_message_question_reply>";
    let recs = vec![
        r(
            "session_meta",
            json!({"id":"0199a0a0-0000-7000-8000-000000000003","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.172.0","source":"cli","model_provider":"openai"}),
        ),
        r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
        done(json!({"type":"UserMessage","id":"u1","client_id":"c1","content":[{"type":"text","text":"ask me","text_elements":[]}]})),
        r(
            "response_item",
            json!({"type":"function_call","name":"request_user_input_async","arguments":"{\"questions\":[{\"title\":\"Which color?\",\"options\":[\"Red\",\"Green\"]},{\"title\":\"Any title?\"}]}","call_id":"call_9"}),
        ),
        done(
            json!({"type":"AgentMessage","id":"call_9","content":[{"type":"Text","text":"Which color?\n- Red\n- Green\n\nAny title?"}],"phase":"final_answer","delivery":"async","questions":[{"title":"Which color?","options":["Red","Green"]},{"title":"Any title?","options":null}]}),
        ),
        r("response_item", json!({"type":"function_call_output","call_id":"call_9","output":"{\"accepted\":true}"})),
        done(json!({"type":"UserMessage","id":"u2","client_id":"c2","content":[{"type":"text","text":reply,"text_elements":[]}]})),
        r("event_msg", json!({"type":"task_complete","turn_id":"t1","last_agent_message":"done"})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-000000000003.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    let s = f.stats();
    assert!(s.balanced(), "{s:?}");
    assert!(s.unsupported.is_empty() && s.malformed == 0, "{s:?}");
    // The async message repeats the call: hidden.
    assert_eq!(s.hidden.get("async_question_message"), Some(&1));
    let q = tool(&f, "t:call_9");
    assert_eq!(q.name, "request_user_input_async");
    assert_eq!(q.state, ToolState::Succeeded);
    let Some(ToolDisplay::Question { questions, answers }) = &q.display else { panic!("{:?}", q.display) };
    assert_eq!(questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["Which color?", "Any title?"]);
    assert_eq!(questions[0].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Red", "Green"]);
    assert!(questions[1].options.is_empty());
    assert_eq!(questions[0].allows_text, Some(true));
    // The reply answers the first question only.
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].question_id.as_ref().map(|q| q.as_str()), Some("q0"));
    assert_eq!(answers[0].answers, vec!["Green".to_owned()]);
    // The reply is an answer to the question (a request record), not a message the user typed.
    let ItemBody::RequestRecord(r) = &item(&f, "u:u2").body else { panic!("{:?}", item(&f, "u:u2").body) };
    assert_eq!(r.request_kind, RequestKind::Question);
    assert_eq!(r.decision.outcome, RequestOutcome::Answered);
    assert_eq!((r.title.as_deref(), r.decision.label.as_deref()), (Some("Which color?"), Some("Green")));
}

// ---------------------------------------------------------------------
// pi / omp (constructed)

fn pi_entry(t: &str, id: &str, parent: Option<&str>, extra: Value) -> Value {
    with(json!({"type": t, "id": id, "parentId": parent, "timestamp": "2026-01-01T00:00:00.000Z"}), extra)
}

/// pi 1.6 as observed on a real session: the system prompt
/// is a `message` with role `system` (model context); a prompt typed while
/// the turn runs is written, without a flag, when pi delivers it after the
/// running tool; Esc stops a command with the error result "Command aborted"
/// and ends the turn with stopReason `aborted`. CONSTRUCTED: the same
/// structure with placeholder values.
#[test]
fn pi_steered_prompt_and_aborted_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("2026-01-01T00-00-00-000Z_def.jsonl");
    let usage = json!({"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"reasoning":0,"totalTokens":2,"cost":{"total":0.0}});
    let a = |id: &str, parent: &str, content: Value, stop: &str| pi_entry("message", id, Some(parent), json!({"message":{"role":"assistant","content":content,"api":"openai-responses","provider":"p","model":"m","usage":usage,"stopReason":stop,"timestamp":2}}));
    let recs = vec![
        json!({"type":"session","version":3,"id":"def","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w"}),
        pi_entry("model_change", "m0", None, json!({"provider":"p","modelId":"m"})),
        pi_entry("thinking_level_change", "k0", Some("m0"), json!({"thinkingLevel":"low"})),
        pi_entry("message", "s0", Some("k0"), json!({"message":{"role":"system","content":"","sections":{"preamble":"x"},"timestamp":1}})),
        pi_entry("message", "u1", Some("s0"), json!({"message":{"role":"user","content":[{"type":"text","text":"run it"}],"timestamp":1}})),
        a("a1", "u1", json!([{"type":"toolCall","id":"tc1","name":"bash","arguments":{"command":"sleep 1","timeout":null}}]), "toolUse"),
        pi_entry("message", "r1", Some("a1"), json!({"message":{"role":"toolResult","toolCallId":"tc1","toolName":"bash","content":[{"type":"text","text":"(no output)"}],"isError":false,"timestamp":3}})),
        pi_entry("message", "u2", Some("r1"), json!({"message":{"role":"user","content":[{"type":"text","text":"also this"}],"timestamp":2}})),
        a("a2", "u2", json!([{"type":"text","text":"done"}]), "stop"),
        pi_entry("message", "u3", Some("a2"), json!({"message":{"role":"user","content":[{"type":"text","text":"next"}],"timestamp":4}})),
        a("a3", "u3", json!([{"type":"toolCall","id":"tc2","name":"bash","arguments":{"command":"sleep 9"}}]), "toolUse"),
        pi_entry("message", "r3", Some("a3"), json!({"message":{"role":"toolResult","toolCallId":"tc2","toolName":"bash","content":[{"type":"text","text":"Command aborted"}],"details":{},"isError":true,"timestamp":5}})),
        pi_entry("message", "a4", Some("r3"), json!({"message":{"role":"assistant","content":[],"api":"openai-responses","provider":"p","model":"m","usage":usage,"stopReason":"aborted","errorMessage":"Operation aborted","timestamp":6}})),
    ];
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, pi::factory).unwrap();
    let s = f.stats();
    assert!(s.balanced(), "{s:?}");
    assert!(s.unsupported.is_empty(), "{s:?}");
    assert_eq!(s.hidden.get("model_context"), Some(&1));
    let ItemBody::UserMessage(u1) = &item(&f, "u:u1").body else { panic!() };
    assert_eq!(u1.delivery, None);
    let ItemBody::UserMessage(u2) = &item(&f, "u:u2").body else { panic!() };
    assert_eq!(u2.delivery, Some(Delivery::Steer));
    assert_eq!(item(&f, "u:u2").turn_id, item(&f, "u:u1").turn_id);
    let ItemBody::UserMessage(u3) = &item(&f, "u:u3").body else { panic!() };
    assert_eq!(u3.delivery, None);
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(turns[0].outcome, Some(TurnOutcome::Completed));
    assert_eq!(turns[1].outcome, Some(TurnOutcome::Interrupted));
    assert_eq!(tool(&f, "t:tc2").state, ToolState::Interrupted);
}

/// omp 18.22 as observed: `ask` takes an HTML form and its
/// result's details list each field's question and answer; plan mode submits
/// the plan with `propose`. CONSTRUCTED: the same structure, placeholder values.
#[test]
fn omp_ask_form_answers_and_plan_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("2026-01-01T00-00-00-000Z_ghi.jsonl");
    let usage = json!({"input":1,"output":1,"totalTokens":2});
    let recs = vec![
        json!({"type":"session","version":3,"id":"ghi","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w"}),
        pi_entry("message", "u1", None, json!({"message":{"role":"user","content":[{"type":"text","text":"ask me"}],"timestamp":1}})),
        pi_entry("message", "a1", Some("u1"), json!({"message":{"role":"assistant","content":[
            {"type":"toolCall","id":"c1","name":"ask","arguments":{"html":"<form><fieldset><legend>Which?</legend><label><input type=\"radio\" name=\"pick\" value=\"a\"> A</label></fieldset></form>"}},
            {"type":"toolCall","id":"c2","name":"propose","arguments":{"title":"Do the thing"}}],
            "provider":"p","model":"m","usage":usage,"stopReason":"toolUse","timestamp":2}})),
        pi_entry("message", "r1", Some("a1"), json!({"message":{"role":"toolResult","toolCallId":"c1","toolName":"ask","content":[{"type":"text","text":"User answers:\n{\"pick\": \"a\"}"}],"details":{"answers":[{"name":"pick","question":"Which?","answer":"a"}]},"isError":false,"timestamp":3}})),
        pi_entry("message", "r2", Some("r1"), json!({"message":{"role":"toolResult","toolCallId":"c2","toolName":"propose","content":[{"type":"text","text":"Plan ready for review."}],"isError":false,"timestamp":4}})),
    ];
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, pi::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
    let ask = tool(&f, "t:c1");
    assert!(matches!(&ask.display, Some(ToolDisplay::Question { questions, answers })
        if questions[0].text == "Which?" && answers[0].answers == vec!["a".to_owned()] && answers[0].question_id.as_ref().map(|q| q.as_str()) == Some("pick")));
    let plan = tool(&f, "t:c2");
    assert_eq!((plan.kind.clone(), plan.summary.as_deref()), (ToolKind::Plan, Some("Do the thing")));
}

#[test]
fn pi_session_maps_messages_and_follows_the_current_branch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("2026-01-01T00-00-00-000Z_abc.jsonl");
    let header = json!({"type":"session","version":3,"id":"abc","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w"});
    let base = vec![
        header,
        pi_entry("model_change", "m0", None, json!({"provider":"anthropic","modelId":"m1"})),
        pi_entry("message", "a", Some("m0"), json!({"message":{"role":"user","content":"hello","timestamp":1}})),
        pi_entry("message", "b", Some("a"), json!({"message":{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"running"},{"type":"toolCall","id":"tc1","name":"bash","arguments":{"command":"ls"}}],
            "provider":"anthropic","model":"m1","usage":{"input":10,"output":5,"cacheRead":0,"cacheWrite":0,"totalTokens":15,"cost":{"total":0.01}},"stopReason":"toolUse","timestamp":2}})),
        pi_entry("message", "c", Some("b"), json!({"message":{"role":"toolResult","toolCallId":"tc1","toolName":"bash","content":[{"type":"text","text":"a\nb\nCommand exited with code 2"}],"isError":true,"timestamp":3}})),
        pi_entry("message", "d", Some("c"), json!({"message":{"role":"assistant","content":[{"type":"text","text":"done"}],"provider":"anthropic","model":"m1","usage":{"input":20,"output":5,"totalTokens":25},"stopReason":"stop","timestamp":4}})),
        // A second branch from b's result: the user went back and asked again.
        pi_entry("message", "e", Some("a"), json!({"message":{"role":"assistant","content":[{"type":"text","text":"other answer"}],"provider":"anthropic","model":"m1","usage":{"input":1,"output":1},"stopReason":"stop","timestamp":5}})),
        pi_entry("label", "l1", Some("e"), json!({"targetId":"a","label":"cp"})),
        pi_entry("custom_message", "x1", Some("l1"), json!({"customType":"deploy","content":"deployed","display":true})),
        pi_entry("custom", "x2", Some("x1"), json!({"customType":"state","data":{}})),
        pi_entry("future_entry", "f1", Some("x2"), json!({"x":1})),
    ];
    std::fs::write(&path, lines(&base)).unwrap();
    let mut f = Follower::new(&path, pi::factory);
    assert!(matches!(f.poll().unwrap(), Update::Changes(_)));
    let s = f.stats().clone();
    assert!(s.balanced(), "{s:?}");
    // b, c, d are off the branch that ends at f1 (a → e → l1 → x1 → x2 → f1).
    assert_eq!(s.hidden.get("off_branch"), Some(&3));
    assert!(f.projection().item("m:e").is_some());
    assert!(f.projection().item("t:tc1").is_none());
    assert_eq!(s.unsupported.get("future_entry"), Some(&1));
    assert!(matches!(&item(&f, "x:x1").body, ItemBody::Notice(n) if n.source_label.as_deref() == Some("deploy")));

    // An append that continues an older branch moves it: re-read.
    append(&path, &lines(&[pi_entry("message", "g", Some("d"), json!({"message":{"role":"user","content":"continue","timestamp":6}}))]));
    assert!(matches!(f.poll().unwrap(), Update::Reset("branch_changed")));
    assert!(matches!(f.poll().unwrap(), Update::Changes(_)));
    let bash = tool(&f, "t:tc1");
    assert_eq!(bash.state, ToolState::Failed);
    assert!(matches!(&bash.display, Some(ToolDisplay::Shell { exit_code: Some(2), .. })));
    assert!(f.projection().item("m:e").is_none());
    let t = f.projection().turn("turn:a").unwrap();
    assert_eq!((t.state, t.outcome.clone()), (TurnState::Ended, Some(TurnOutcome::Completed)));
    assert_eq!(t.usage.as_ref().unwrap().total_tokens, Some(40));
    assert!(matches!(&item(&f, "r:b:0").body, ItemBody::Reasoning(r) if r.visibility == ReasoningVisibility::Full));
    // A plain append on the branch is a patch.
    append(&path, &lines(&[pi_entry("compaction", "k", Some("g"), json!({"summary":"sum","firstKeptEntryId":"d","tokensBefore":5000}))]));
    let Update::Changes(c) = f.poll().unwrap() else { panic!() };
    assert!(matches!(&c.items[0].body, ItemBody::Compaction(k) if k.tokens_before == Some(5000)));
}

/// Tokens spent outside the answers, as the Test Run recordings write them:
/// pi's `usage` entry (a cache kept warm between turns) and omp's
/// `model_usage` (a side model's call). The session's usage adds every
/// counter of them as of an answer, the cache's reads and writes included;
/// a turn's usage stays its answers'. CONSTRUCTED, placeholder values.
#[test]
fn pi_usage_entries_add_every_counter_to_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("2026-01-01T00-00-00-000Z_use.jsonl");
    let recs = vec![
        json!({"type":"session","version":3,"id":"use","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w"}),
        pi_entry("message", "u1", None, json!({"message":{"role":"user","content":"go","timestamp":1}})),
        pi_entry("message", "a1", Some("u1"), json!({"message":{"role":"assistant","content":[{"type":"text","text":"done"}],"api":"example","provider":"p","model":"m",
            "usage":{"input":100,"output":10,"cacheRead":1000,"cacheWrite":50,"totalTokens":1160,"cost":{"total":0.01}},"stopReason":"stop","timestamp":2}})),
        pi_entry("usage", "w1", Some("a1"), json!({"kind":"cache_warm","provider":"p","model":"m",
            "usage":{"input":0,"output":0,"cacheRead":5000,"cacheWrite":0,"totalTokens":5000,"cost":{"input":0,"output":0,"cacheRead":0.005,"cacheWrite":0,"total":0.005}}})),
        pi_entry("model_usage", "j1", Some("w1"), json!({"purpose":"judgment","model":"p/m-mini",
            "usage":{"input":80,"output":2,"cacheRead":0,"cacheWrite":7,"totalTokens":89,"cost":{"total":0.0004}}})),
    ];
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, pi::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
    let counts = |u: &Usage| (u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.total_tokens);
    let session = f.projection().info().usage.clone().expect("the session's usage");
    assert_eq!(counts(&session), (Some(180), Some(12), Some(6000), Some(57), Some(6249)));
    assert!((session.cost.as_ref().unwrap().amount - 0.0154).abs() < 1e-9, "{:?}", session.cost);
    let turn = f.projection().turns_in_order()[0].usage.clone().expect("the turn's usage");
    assert_eq!(counts(&turn), (Some(100), Some(10), Some(1000), Some(50), Some(1160)));
}

/// The model setting and its changes. pi writes the selected model as a
/// `model_change` (`provider` + `modelId`; omp: `model` "provider/modelId")
/// when the session starts and on every switch; an assistant message names
/// the model it ran on in its own spelling (`provider` and `model` apart; a
/// virtual model's physical one). Only a switch is a config change.
#[test]
fn pi_model_changes_are_the_switches() {
    let usage = json!({"input":1,"output":1,"totalTokens":2});
    let user = |id: &str, parent: Option<&str>| pi_entry("message", id, parent, json!({"message":{"role":"user","content":"go","timestamp":1}}));
    let answer = |id: &str, parent: &str, model: &str| {
        pi_entry("message", id, Some(parent), json!({"message":{"role":"assistant","content":[{"type":"text","text":"done"}],"api":"example","provider":"p","model":model,"usage":usage,"stopReason":"stop","timestamp":2}}))
    };
    let header = |id: &str| json!({"type":"session","version":3,"id":id,"timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w"});
    let changes = |f: &Follower| -> Vec<(Option<String>, String)> {
        f.projection()
            .items_in_order()
            .iter()
            .filter_map(|i| match &i.body {
                ItemBody::ConfigChange(c) if c.category == SettingCategory::Model => Some((c.previous.clone(), c.value.clone())),
                _ => None,
            })
            .collect()
    };
    let model = |f: &Follower| f.projection().info().setting(&SettingCategory::Model).map(|s| s.value.clone());
    let dir = tempfile::tempdir().unwrap();
    let read = |name: &str, recs: &[Value]| {
        let path = dir.path().join(name);
        std::fs::write(&path, lines(recs)).unwrap();
        read_all(&path, pi::factory).unwrap()
    };

    // pi: the starting model, answers in their own spelling, a switch, an
    // answer naming another (physical) model, the same model selected again.
    let f = read(
        "2026-01-01T00-00-00-000Z_m1.jsonl",
        &[
            header("m1"),
            pi_entry("model_change", "c0", None, json!({"provider":"p","modelId":"m"})),
            user("u1", Some("c0")),
            answer("a1", "u1", "m"),
            pi_entry("model_change", "c1", Some("a1"), json!({"provider":"p","modelId":"n"})),
            user("u2", Some("c1")),
            answer("a2", "u2", "n-2026-01"),
            pi_entry("model_change", "c2", Some("a2"), json!({"provider":"p","modelId":"n"})),
        ],
    );
    assert_eq!(changes(&f), vec![(Some("p/m".to_owned()), "p/n".to_owned())]);
    assert_eq!(model(&f).as_deref(), Some("p/n"));

    // omp: the combined spelling.
    let f = read(
        "2026-01-01T00-00-00-000Z_m2.jsonl",
        &[header("m2"), pi_entry("model_change", "c0", None, json!({"model":"p/m","role":"default"})), user("u1", Some("c0")), answer("a1", "u1", "m")],
    );
    assert_eq!(changes(&f), vec![]);
    assert_eq!(model(&f).as_deref(), Some("p/m"));

    // No model_change yet: the first answer says which model, in the same spelling.
    let f = read("2026-01-01T00-00-00-000Z_m3.jsonl", &[header("m3"), user("u1", None), answer("a1", "u1", "m")]);
    assert_eq!(changes(&f), vec![]);
    assert_eq!(model(&f).as_deref(), Some("p/m"));
}

#[test]
fn omp_title_slot_and_extras() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("2026-01-01_s.jsonl");
    let recs = vec![
        json!({"type":"title","v":1,"title":"Refactor","source":"auto","updatedAt":"2026-01-01T00:00:00Z","pad":"    "}),
        json!({"type":"session","version":3,"id":"s","timestamp":"2026-01-01T00:00:00.000Z","cwd":"/w"}),
        pi_entry("message", "a", None, json!({"message":{"role":"user","content":"go","timestamp":1}})),
        pi_entry("mode_change", "b", Some("a"), json!({"mode":"plan","data":{}})),
        pi_entry("message", "c", Some("b"), json!({"message":{"role":"assistant","content":[{"type":"toolCall","id":"t1","name":"task","arguments":{"tasks":[]}}],"stopReason":"toolUse","model":"m"}})),
        pi_entry("message", "d", Some("c"), json!({"message":{"role":"toolResult","toolCallId":"t1","toolName":"task","content":[{"type":"text","text":"ok"}],"isError":false,"details":{"results":[{"id":"sub1"}]}}})),
        pi_entry("message", "e", Some("d"), json!({"message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"Interrupted by user","model":"m"}})),
        pi_entry("reset_boundary", "f", Some("e"), json!({})),
    ];
    std::fs::write(&path, lines(&recs)).unwrap();
    std::fs::create_dir_all(dir.path().join("2026-01-01_s")).unwrap();
    std::fs::write(dir.path().join("2026-01-01_s/sub1.jsonl"), lines(&recs[1..3])).unwrap();
    let f = read_all(&path, pi::factory).unwrap();
    assert!(f.stats().balanced());
    assert_eq!(f.projection().info().title.as_deref(), Some("Refactor"));
    assert_eq!(f.projection().info().setting(&SettingCategory::Mode).unwrap().value, "plan");
    assert_eq!(f.children().len(), 1);
    // The abort sentinel is an interruption, not an error.
    assert_eq!(f.projection().turn("turn:a").unwrap().outcome, Some(TurnOutcome::Interrupted));
    assert!(f.projection().items_in_order().iter().any(|i| matches!(&i.body, ItemBody::Boundary(b) if b.reason == BoundaryReason::Cleared)));
}

// ---------------------------------------------------------------------
// Final answers marked by the agent's record (v0.0.2 report: a reply
// followed by a background command's completion in the same turn was
// folded into the turn's work).

fn answers(f: &Follower) -> Vec<(String, Option<bool>, Option<TurnId>, String)> {
    f.projection()
        .items_in_order()
        .iter()
        .filter_map(|it| match &it.body {
            ItemBody::AssistantMessage(m) => {
                let text = m.blocks.iter().find_map(|b| match b {
                    Block::Text { body } => body.text.clone(),
                    _ => None,
                });
                Some((text.unwrap_or_default(), m.final_answer, it.turn_id.clone(), it.position.to_string()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn codex_final_answer_is_marked_and_late_tool_events_stay_in_the_turn() {
    let ts = "2026-01-01T00:00:00.000Z";
    let r = |t: &str, p: Value| json!({"timestamp": ts, "type": t, "payload": p});
    let recs = vec![
        r("session_meta", json!({"id":"0199a0a0-0000-7000-8000-0000000000f1","timestamp":ts,"cwd":"/w","originator":"codex_cli_rs","cli_version":"0.1.0","source":"cli"})),
        r("event_msg", json!({"type":"task_started","turn_id":"t1"})),
        r("event_msg", json!({"type":"user_message","message":"build it"})),
        r("event_msg", json!({"type":"agent_message","message":"Starting the build.","phase":"commentary"})),
        r("response_item", json!({"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"make\"}","call_id":"call_1"})),
        r("response_item", json!({"type":"function_call_output","call_id":"call_1","output":"Process running with session ID 7"})),
        r("event_msg", json!({"type":"agent_message","message":"The build runs in the background.","phase":"final_answer"})),
        // A background command ending after the reply, in the same turn.
        r("event_msg", json!({"type":"exec_command_end","call_id":"call_bg","turn_id":"t1","command":["make"],"cwd":"/w","exit_code":0,"aggregated_output":"done","status":"completed"})),
        r("event_msg", json!({"type":"task_complete","turn_id":"t1","duration_ms":4000})),
        r("event_msg", json!({"type":"agent_message","message":"Older Codex: no phase."})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-0000000000f1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    let a = answers(&f);
    let get = |t: &str| a.iter().find(|x| x.0 == t).unwrap_or_else(|| panic!("{t}: {a:?}")).clone();
    let reply = get("The build runs in the background.");
    assert_eq!(reply.1, Some(true));
    assert_eq!(get("Starting the build.").1, None);
    assert_eq!(get("Older Codex: no phase.").1, None);
    // The late tool is of the same turn and comes after the reply (the page
    // keeps the marked reply as the reply).
    let late = item(&f, "t:call_bg");
    assert_eq!(late.turn_id, reply.2);
    let num = |s: &str| s.parse::<u128>().unwrap();
    assert!(num(&late.position.to_string()) > num(&reply.3));
    // On the wire it is `final`.
    let items = f.projection().items_in_order();
    let marked = items.iter().find(|i| matches!(&i.body, ItemBody::AssistantMessage(m) if m.final_answer.is_some())).unwrap();
    assert_eq!(serde_json::to_value(marked).unwrap()["final"], json!(true));
}

#[test]
fn claude_end_turn_marks_the_final_answer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&claude_records())).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    let a = answers(&f);
    assert_eq!(a.iter().find(|x| x.0 == "Done.").unwrap().1, Some(true), "{a:?}");
    assert_eq!(a.iter().find(|x| x.0 == "Let me look.").unwrap().1, None, "tool_use is not final");
}

/// A Stop hook that blocks after the answer (`decision: "block"`) sends
/// Claude Code back to work in the same turn. Observed on 2.1.332 and
/// 2.1.337 (structure and order only; text invented): the answer's
/// `end_turn`, a meta "Stop hook feedback" `user` record, a
/// `hook_blocking_error` attachment, `stop_hook_summary` with
/// `preventedContinuation: false`, one `hookErrors` entry and `hasOutput`,
/// the resumed work, its own answer and summary, then the turn's only
/// `turn_duration`. A hook that makes it stop (`continue: false`) writes
/// `preventedContinuation: true`, then `turn_duration`. The first answer
/// of a blocked turn was interim. Before: the reader read `true` as "sent
/// back" and `false` as "let it stop", the other way round.
#[test]
fn claude_stop_hook_that_continues_demotes_the_answer_it_followed() {
    let say = |uuid: &str, parent: &str, id: &str, stop: &str, content: Value| {
        with(env(uuid, Some(parent)), json!({"type":"assistant","message":{"id": id,"model":"model-x","role":"assistant","stop_reason": stop,"content": content}}))
    };
    // `errors`: the hook's block reason (sent back); `stop`: `continue: false`.
    let hook = |uuid: &str, parent: &str, errors: bool, stop: bool| {
        with(env(uuid, Some(parent)), json!({"type":"system","subtype":"stop_hook_summary","hookCount":1,
            "hookInfos":[{"command":"./check.sh","durationMs":40}],
            "hookErrors": if errors { json!(["[./check.sh]: the tests were not run (invented)"]) } else { json!([]) },"hookAdditionalContext":[],
            "preventedContinuation": stop,"stopReason":"","hasOutput": errors || stop,"level":"suggestion","toolUseID":"x"}))
    };
    let recs = vec![
        with(env("u1", None), json!({"type":"user","origin":{"kind":"human"},"message":{"role":"user","content":"tidy the module"}})),
        say("a1", "u1", "m1", "end_turn", json!([{"type":"text","text":"Tidied."}])),
        with(env("f1", Some("a1")), json!({"type":"user","isMeta":true,"message":{"role":"user","content":"Stop hook feedback:\n[./check.sh]: the tests were not run (invented)"}})),
        with(env("b1", Some("f1")), json!({"type":"attachment","attachment":{"type":"hook_blocking_error","blockingError":"the tests were not run (invented)","hookEvent":"Stop","hookName":"./check.sh","toolUseID":"x"}})),
        hook("h1", "b1", true, false),
        say("a2", "h1", "m2", "tool_use", json!([{"type":"tool_use","id":"toolu_9","name":"Bash","input":{"command":"cargo test"}}])),
        with(env("r2", Some("a2")), json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_9","content":"ok"}]}})),
        say("a3", "r2", "m3", "end_turn", json!([{"type":"text","text":"Tidied, and the tests pass."}])),
        hook("h2", "a3", false, false),
        with(env("d1", Some("h2")), json!({"type":"system","subtype":"turn_duration","durationMs":9000})),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    let a = answers(&f);
    let get = |t: &str| a.iter().find(|x| x.0 == t).unwrap_or_else(|| panic!("{t}: {a:?}")).clone();
    assert_eq!(get("Tidied.").1, None, "the hook sent it back: not final");
    assert_eq!(get("Tidied, and the tests pass.").1, Some(true));
    assert_eq!(get("Tidied.").2, get("Tidied, and the tests pass.").2, "one turn");
    let turn = f.projection().turn("turn:u1").unwrap();
    assert_eq!((turn.state.clone(), turn.outcome.clone(), turn.duration_ms), (TurnState::Ended, Some(TurnOutcome::Completed), Some(9000)));
    let h1 = hook_of_in(&f, "h:h1");
    assert_eq!((h1.outcome, h1.target.as_ref().map(|t| t.as_str())), (HookOutcome::Blocked, Some("m:m1")), "points at the demoted answer");
    assert_eq!(hook_of_in(&f, "h:h2").target, None, "the last hook let it stop");
    let wire = serde_json::to_value(item(&f, "h:h1")).unwrap();
    assert_eq!(wire["target"], json!("m:m1"), "{wire}");

    // Blocked, but nothing follows in that turn (yet): the answer stays final.
    let path = dir.path().join("s2.jsonl");
    std::fs::write(&path, lines(&recs[..5])).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert_eq!(answers(&f)[0].1, Some(true));
    assert_eq!(hook_of_in(&f, "h:h1").target, None);

    // `continue: false` (`preventedContinuation: true`) stops it: the
    // answer is final, and work after the turn's `turn_duration` is
    // another turn.
    let stopped = vec![
        recs[0].clone(),
        recs[1].clone(),
        hook("h1", "a1", false, true),
        with(env("d1", Some("h1")), json!({"type":"system","subtype":"turn_duration","durationMs":3000})),
        say("a2", "d1", "m2", "end_turn", json!([{"type":"text","text":"Invented: a later reply."}])),
    ];
    let path = dir.path().join("s4.jsonl");
    std::fs::write(&path, lines(&stopped)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    let a = answers(&f);
    assert_eq!(a.iter().find(|x| x.0 == "Tidied.").unwrap().1, Some(true), "{a:?}");
    assert_eq!(hook_of_in(&f, "h:h1").target, None);
    assert_ne!(hook_of_in(&f, "h:h1").outcome, HookOutcome::Blocked);

    // A message the user queued goes on from the answer, not the hook.
    let mut queued = recs[..5].to_vec();
    queued.push(with(env("q1", Some("h1")), json!({"type":"attachment","attachment":{"type":"queued_command","prompt":"and update the notes","commandMode":"prompt","origin":{"kind":"human"}}})));
    queued.push(say("a4", "q1", "m4", "end_turn", json!([{"type":"text","text":"Notes updated."}])));
    let path = dir.path().join("s3.jsonl");
    std::fs::write(&path, lines(&queued)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    let a = answers(&f);
    assert_eq!(a.iter().find(|x| x.0 == "Tidied.").unwrap().1, Some(true), "{a:?}");
    assert_eq!(hook_of_in(&f, "h:h1").target, None);
}

fn hook_of_in(f: &Follower, id: &str) -> HookRun {
    match &item(f, id).body {
        ItemBody::Hook(h) => h.clone(),
        other => panic!("{id} is {}", other.kind()),
    }
}

/// A Claude record with a line that does not parse, past the first 4 KiB
/// (so correcting it in place is not seen as a rewrite), between two good
/// ones. Returns the path, the bad line's offset and its correct first byte.
fn gap_file(dir: &Path) -> (std::path::PathBuf, u64) {
    let path = dir.join("s1.jsonl");
    let u1 = with(env("u1", None), json!({"type":"user","promptId":"p1","origin":{"kind":"human"},
        "message":{"role":"user","content": format!("first {}", "y".repeat(5000))}}));
    let u2 = with(env("u2", Some("u1")), json!({"type":"user","promptId":"p2","origin":{"kind":"human"},
        "message":{"role":"user","content":"second prompt"}}));
    let a1 = with(env("a1", Some("u2")), json!({"type":"assistant","message":{"id":"m1","model":"model-x","role":"assistant","stop_reason":"end_turn",
        "content":[{"type":"text","text":"Done."}]}}));
    let first = format!("{u1}\n");
    // The bad line: the same bytes with its opening brace damaged.
    let bad = format!("#{}\n", &u2.to_string()[1..]);
    std::fs::write(&path, format!("{first}{bad}{a1}\n")).unwrap();
    (path, first.len() as u64)
}

fn gaps(f: &Follower) -> Vec<(String, Gap)> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|i| match &i.body {
            ItemBody::Gap(g) => Some((i.id.as_str().to_owned(), g.clone())),
            _ => None,
        })
        .collect()
}

fn has_text(f: &Follower, needle: &str) -> bool {
    f.projection().items_in_order().iter().any(|i| text_in(i).contains(needle))
}

fn text_in(i: &Item) -> String {
    i.body
        .blocks()
        .map(|bs| {
            bs.iter()
                .filter_map(|b| match b {
                    Block::Text { body } => body.text.clone(),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_corrected_line_is_recovered_by_reading_again() {
    let dir = tempfile::tempdir().unwrap();
    let (path, at) = gap_file(dir.path());
    let mut f = read_all(&path, claude::factory).unwrap();
    let g = gaps(&f);
    assert_eq!(g.len(), 1, "{g:?}");
    let (gap_id, gap) = g[0].clone();
    assert_eq!(gap.reason, GapReason::Unreadable);
    assert_eq!(gap.retryable, Some(true), "reading again can help");
    assert!(!has_text(&f, "second prompt"));
    let before = f.generation().to_owned();

    // Still bad: nothing changes.
    assert_eq!(f.reread(&ItemId::from(gap_id.clone())).unwrap(), yahui_agents::Reread::StillUnreadable);
    assert_eq!(f.generation(), before);
    assert_eq!(gaps(&f).len(), 1);
    // Not a gap of this generation.
    assert_eq!(f.reread(&ItemId::from("nope")).unwrap(), yahui_agents::Reread::GapGone);

    // Corrected in place (same length, past the head): following does not see it…
    {
        use std::io::{Seek, SeekFrom};
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(at)).unwrap();
        file.write_all(b"{").unwrap();
    }
    assert!(matches!(f.poll().unwrap(), Update::Nothing));
    assert_eq!(gaps(&f).len(), 1);
    // …reading again does: the gap is replaced by the record's item, as a new generation.
    assert_eq!(f.reread(&ItemId::from(gap_id.clone())).unwrap(), yahui_agents::Reread::Recovered);
    assert_ne!(f.generation(), before);
    assert!(gaps(&f).is_empty());
    assert!(has_text(&f, "second prompt"));
    assert!(has_text(&f, "Done."));
    // The old gap is gone from this generation.
    assert_eq!(f.reread(&ItemId::from(gap_id)).unwrap(), yahui_agents::Reread::GapGone);
}
