//! Claude Code's `/context` report → `info.context.breakdown`.
//!
//! Every record is CONSTRUCTED in the shapes Claude Code 2.1.332 wrote in a
//! test session (structure only): the command and its colour grid as two
//! `system/local_command` records, then the report as a hidden user record
//! (`isMeta`, `rowSource: "local"`) holding Markdown. Text, names, numbers
//! and paths are invented.

use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use yahui_agents::{claude, read_all, Follower, Update};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn append(path: &Path, recs: &[Value]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    f.write_all(lines(recs).as_bytes()).unwrap();
}

fn cc(uuid: &str, ts: &str, extra: Value) -> Value {
    let mut v = json!({"parentUuid": null, "isSidechain": false, "uuid": uuid, "timestamp": ts, "userType": "external",
        "entrypoint": "cli", "cwd": "/Users/example/demo", "sessionId": "s1", "version": "2.1.332", "gitBranch": "main"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// `/context` as Claude Code records it: the command, its grid, the report.
fn context_run(n: &str, ts: &str, report: &str) -> Vec<Value> {
    vec![
        cc(&format!("{n}-cmd"), ts, json!({"type": "system", "subtype": "local_command", "level": "info", "isMeta": false,
            "content": "<command-name>/context</command-name>\n            <command-message>context</command-message>\n            <command-args></command-args>"})),
        cc(&format!("{n}-out"), ts, json!({"type": "system", "subtype": "local_command", "level": "info", "isMeta": false,
            "commandRun": {"command": "context", "args": ""}, "isDisplayOnly": true,
            "content": "<local-command-stdout> \u{1b}[1mContext usage\u{1b}[22m\n\u{26c0} \u{26c1} \u{26f6} \u{26f6}   model-x\n\u{26f6} \u{26f6} \u{26f6} \u{26f6}   10.7k/272k tokens (4%)</local-command-stdout>"})),
        cc(&format!("{n}-md"), ts, json!({"type": "user", "isMeta": true, "rowSource": "local", "promptId": format!("{n}-p"),
            "message": {"role": "user", "content": report}})),
    ]
}

/// The first report: no messages yet, two MCP tools listed one by one.
const REPORT_1: &str = "## Context Usage\n\n**Model:** model-x  \n**Tokens:** 10.7k / 272k (4%)\n\n### Estimated usage by category\n\n\
| Category | Tokens | Percentage |\n|----------|--------|------------|\n\
| System prompt | 1.8k | 0.6% |\n| System tools | 6k | 2.2% |\n| System tools (deferred) | 4.4k | 1.6% |\n\
| Custom agents | 18 | 0.0% |\n| Memory files | 476 | 0.2% |\n| Skills | 2.4k | 0.9% |\n\
| Free space | 228.3k | 83.9% |\n| Autocompact buffer | 33k | 12.1% |\n\n\
### MCP Tools\n\n| Tool | Server | Tokens |\n|------|--------|--------|\n\
| mcp__demo-notes__list_notes | demo-notes | 0 |\n| mcp__demo-notes__lookup_note | demo-notes | 0 |\n\n\
### Custom Agents\n\n| Agent Type | Source | Tokens |\n|------------|--------|--------|\n| note-checker | Flag | 18 |\n\n\
### Memory Files\n\n| Type | Path | Tokens |\n|------|------|--------|\n| User | /Users/example/.claude/CLAUDE.md | 476 |\n\n\
### Skills\n\n| Skill | Source | Tokens |\n|-------|--------|--------|\n\
| release-notes | User | ~480 |\n| changelog | Built-in | ~390 |\n| and 5 more |  | ~260 |\n\n";

/// The second: after a reply, many MCP tools summed up by server.
const REPORT_2: &str = "## Context Usage\n\n**Model:** model-x  \n**Tokens:** 15.8k / 272k (6%)\n\n### Estimated usage by category\n\n\
| Category | Tokens | Percentage |\n|----------|--------|------------|\n\
| System prompt | 1.8k | 0.6% |\n| System tools | 6.1k | 2.3% |\n| MCP tools (deferred) | 396 | 0.1% |\n\
| System tools (deferred) | 4.4k | 1.6% |\n| Memory files | 476 | 0.2% |\n| Skills | 2.4k | 0.9% |\n\
| Messages | 5k | 1.8% |\n| Free space | 223.2k | 82.1% |\n| Autocompact buffer | 33k | 12.1% |\n\n\
### Other MCP tools, by server\n\n| Server | Tools | Tokens if all were loaded |\n|--------|-------|---------------------------|\n\
| demo-notes | 30 | 396 |\n\n\
### Memory Files\n\n| Type | Path | Tokens |\n|------|------|--------|\n| User | /Users/example/.claude/CLAUDE.md | 476 |\n\n";

fn prompt_and_reply(ts: &str) -> Vec<Value> {
    vec![
        cc("u1", ts, json!({"type": "user", "origin": {"kind": "human"}, "promptId": "p1",
            "message": {"role": "user", "content": "Reply with the word ok"}})),
        cc("a1", ts, json!({"type": "assistant", "message": {"id": "m1", "model": "model-x", "role": "assistant", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": "ok"}],
            "usage": {"input_tokens": 15799, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "output_tokens": 5}}})),
        cc("t1", ts, json!({"type": "system", "subtype": "turn_duration", "durationMs": 900})),
    ]
}

fn breakdown(f: &Follower) -> Option<ContextBreakdownRef> {
    f.projection().info().context.as_ref().and_then(|c| c.breakdown.clone())
}

/// The breakdown the reference reads to.
fn read(f: &mut Follower, r: &ContextBreakdownRef) -> ContextBreakdown {
    assert_eq!(r.content.mime.as_deref(), Some("application/json"));
    let (bytes, size) = f.read_content(r.content.id.as_str(), &r.content.version, 0, CHUNK_MAX_BYTES).unwrap();
    assert_eq!((bytes.len() as u64, size), (r.content.size, r.content.size));
    serde_json::from_slice(&bytes).unwrap()
}

fn kinds(b: &ContextBreakdown) -> Vec<(&str, &str, u64, Option<bool>)> {
    b.categories.iter().map(|c| (c.kind.as_str(), c.label.as_str(), c.tokens, c.deferred)).collect()
}

#[test]
fn a_context_report_becomes_the_breakdown_and_a_later_one_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut f = Follower::new(&path, claude::factory);

    // The first /context, before any reply: no reading to compare with.
    append(&path, &context_run("x1", "2026-12-06T10:00:00.000Z", REPORT_1));
    let Update::Changes(c) = f.poll().unwrap() else { panic!("changes") };
    let r1 = c.info.and_then(|i| i.context).and_then(|c| c.breakdown).expect("the breakdown travels in info");
    assert_eq!((r1.observed_at.as_str(), r1.at_used_tokens), ("2026-12-06T10:00:00.000Z", None));
    let b1 = read(&mut f, &r1);
    assert_eq!((b1.used_tokens, b1.window_tokens, b1.estimated), (Some(10_700), Some(272_000), Some(true)));
    assert_eq!(
        kinds(&b1),
        [
            ("system_prompt", "System prompt", 1800, None),
            ("system_tools", "System tools", 6000, None),
            ("system_tools", "System tools (deferred)", 4400, Some(true)),
            ("agents", "Custom agents", 18, None),
            ("memory", "Memory files", 476, None),
            ("skills", "Skills", 2400, None),
            ("free", "Free space", 228_300, None),
            ("autocompact_buffer", "Autocompact buffer", 33_000, None),
        ]
    );
    assert_eq!(b1.categories[0].percent, Some(0.6));
    assert_eq!(b1.categories[3].percent, Some(0.0));
    let entry = |name: &str, source: Option<&str>, tokens: u64| ContextEntry { name: name.into(), source: source.map(Into::into), tokens, count: None };
    assert_eq!(b1.mcp_tools, [entry("mcp__demo-notes__list_notes", Some("demo-notes"), 0), entry("mcp__demo-notes__lookup_note", Some("demo-notes"), 0)]);
    assert_eq!(b1.agents, [entry("note-checker", Some("Flag"), 18)]);
    assert_eq!(b1.memory_files, [entry("/Users/example/.claude/CLAUDE.md", Some("User"), 476)]);
    assert_eq!(b1.skills, [entry("release-notes", Some("User"), 480), entry("changelog", Some("Built-in"), 390), entry("and 5 more", None, 260)]);
    assert!(b1.mcp_servers.is_empty());

    // The transcript is unchanged: the command with its grid as output; the
    // report itself is model context.
    let ItemBody::Command(cmd) = &f.projection().item("c:x1-cmd").expect("the command row").body else { panic!("a command") };
    assert_eq!(cmd.name, "/context");
    assert!(cmd.output.as_ref().and_then(|o| o.text.as_deref()).is_some_and(|t| t.contains("Context usage")));
    assert_eq!(f.projection().len(), 1);
    assert_eq!(f.stats().hidden.get("model_context"), Some(&1));

    // A reply moves the reading on; the breakdown stays as it was.
    append(&path, &prompt_and_reply("2026-12-06T10:01:00.000Z"));
    f.poll().unwrap();
    assert_eq!(f.projection().info().context.as_ref().unwrap().used_tokens, Some(15_799));
    assert_eq!(breakdown(&f), Some(r1.clone()));

    // The second /context replaces it, with the reading it was taken at.
    append(&path, &context_run("x2", "2026-12-06T10:02:00.000Z", REPORT_2));
    let Update::Changes(c) = f.poll().unwrap() else { panic!("changes") };
    let r2 = c.info.and_then(|i| i.context).and_then(|c| c.breakdown).expect("the new breakdown travels in info");
    assert_eq!((r2.observed_at.as_str(), r2.at_used_tokens), ("2026-12-06T10:02:00.000Z", Some(15_799)));
    assert_ne!(r2.content.id, r1.content.id);
    let b2 = read(&mut f, &r2);
    assert_eq!(b2.used_tokens, Some(15_800));
    assert_eq!(kinds(&b2)[2], ("mcp_tools", "MCP tools (deferred)", 396, Some(true)));
    assert_eq!(kinds(&b2)[6], ("messages", "Messages", 5000, None));
    assert_eq!(b2.mcp_servers, [ContextEntry { name: "demo-notes".into(), source: None, tokens: 396, count: Some(30) }]);
    assert!(b2.skills.is_empty() && b2.agents.is_empty() && b2.mcp_tools.is_empty());
    // The first one still reads (the file only grows).
    assert_eq!(read(&mut f, &r1), b1);

    // A report that does not read: no breakdown (not the older one), no
    // item, nothing unaccounted for.
    append(&path, &context_run("x3", "2026-12-06T10:03:00.000Z", "## Context Usage\n\nThe usage could not be counted.\n\n| a | b |\n|---|---|\n| c | d |\n"));
    f.poll().unwrap();
    assert_eq!(breakdown(&f), None);
    assert!(f.projection().info().context.as_ref().unwrap().used_tokens.is_some());
    assert_eq!(f.stats().hidden.get("model_context"), Some(&3));
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
}

#[test]
fn a_compaction_drops_the_breakdown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut recs = context_run("x1", "2026-12-06T10:00:00.000Z", REPORT_1);
    std::fs::write(&path, lines(&recs)).unwrap();
    assert!(breakdown(&read_all(&path, claude::factory).unwrap()).is_some());
    recs.push(cc("k1", "2026-12-06T10:05:00.000Z", json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted", "level": "info",
        "compactMetadata": {"trigger": "manual", "preTokens": 15800, "postTokens": 3000, "durationMs": 2000}})));
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert_eq!(breakdown(&f), None);
    // Nothing else of the context goes with it.
    assert!(f.projection().info().context.is_some());
}

fn compaction(uuid: &str, ts: &str, post: Option<u64>) -> Value {
    let mut meta = json!({"trigger": "auto", "preTokens": 15800, "durationMs": 2000});
    if let Some(t) = post {
        meta["postTokens"] = json!(t);
    }
    cc(uuid, ts, json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted", "level": "info", "compactMetadata": meta}))
}

fn used(f: &Follower) -> Option<u64> {
    f.projection().info().context.as_ref().and_then(|c| c.used_tokens)
}

/// A compaction's `postTokens` is the reading from then on: it travels in
/// `info` with the boundary, with no reply after it (an automatic compaction
/// while idle). The next reply reads it again. A boundary without
/// `postTokens` leaves no reading: the one before described the context
/// that is gone.
#[test]
fn a_compaction_sets_the_context_reading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let mut f = Follower::new(&path, claude::factory);
    append(&path, &prompt_and_reply("2026-12-06T10:01:00.000Z"));
    f.poll().unwrap();
    assert_eq!(used(&f), Some(15_799));

    append(&path, &[compaction("k1", "2026-12-06T10:05:00.000Z", Some(3000))]);
    let Update::Changes(c) = f.poll().unwrap() else { panic!("changes") };
    assert_eq!(c.info.and_then(|i| i.context).and_then(|c| c.used_tokens), Some(3000), "the reading travels with the boundary");
    let ItemBody::Compaction(k) = &f.projection().item("k:k1").expect("the compaction row").body else { panic!("a compaction") };
    assert_eq!((k.tokens_before, k.tokens_after), (Some(15_800), Some(3000)));

    append(&path, &[
        cc("u2", "2026-12-06T10:06:00.000Z", json!({"type": "user", "origin": {"kind": "human"}, "promptId": "p2",
            "message": {"role": "user", "content": "Reply with the word ok"}})),
        cc("a2", "2026-12-06T10:06:01.000Z", json!({"type": "assistant", "message": {"id": "m2", "model": "model-x", "role": "assistant", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": "ok"}],
            "usage": {"input_tokens": 3, "cache_read_input_tokens": 3100, "cache_creation_input_tokens": 200, "output_tokens": 5}}})),
    ]);
    f.poll().unwrap();
    assert_eq!(used(&f), Some(3303), "the next reply reads it again");

    append(&path, &[compaction("k2", "2026-12-06T10:09:00.000Z", None)]);
    f.poll().unwrap();
    assert_eq!(used(&f), None);
}

#[test]
fn a_report_in_a_text_block_reads_too_and_other_hidden_records_set_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let recs = vec![
        // Model context that is not the report.
        cc("m1", "2026-12-06T10:00:00.000Z", json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "<system-reminder>note</system-reminder>"}})),
        // A prompt quoting the report's heading is a prompt.
        cc("u1", "2026-12-06T10:00:01.000Z", json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": "## Context Usage\n\nwhat is this?"}})),
    ];
    std::fs::write(&path, lines(&recs)).unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert!(f.projection().info().context.is_none());
    assert!(f.projection().item("u:u1").is_some());

    let blocks = cc("x1-md", "2026-12-06T10:02:00.000Z", json!({"type": "user", "isMeta": true, "rowSource": "local",
        "message": {"role": "user", "content": [{"type": "text", "text": REPORT_2}]}}));
    std::fs::write(&path, lines(&[blocks])).unwrap();
    let mut f = read_all(&path, claude::factory).unwrap();
    let r = breakdown(&f).expect("a breakdown");
    assert_eq!(read(&mut f, &r).window_tokens, Some(272_000));
}

#[test]
fn report_numbers_read_as_claude_code_rounds_them() {
    let report = |rows: &str| format!("## Context Usage\n\n**Tokens:** 1.2M / 2M (60%)\n\n### Usage by category\n\n| Category | Tokens | Percentage |\n|---|---|---|\n{rows}");
    let b = claude::context_breakdown(&report("| Messages | 1,200.5k | 60.0% |\n| Plugin hooks | ~12 | <0.1% |\n| Broken | lots | 1% |\n")).unwrap();
    assert_eq!((b.used_tokens, b.window_tokens, b.estimated), (Some(1_200_000), Some(2_000_000), None));
    // A label Yahui does not know is `other`, its words kept; a percent
    // that is not a number is absent; a row whose tokens do not read is
    // left out.
    assert_eq!(kinds(&b), [("messages", "Messages", 1_200_500, None), ("other", "Plugin hooks", 12, None)]);
    assert_eq!((b.categories[0].percent, b.categories[1].percent), (Some(60.0), None));
    // Not the report, or no category: nothing.
    assert!(claude::context_breakdown("# Context Usage\n").is_none());
    assert!(claude::context_breakdown(&report("")).is_none());
}
