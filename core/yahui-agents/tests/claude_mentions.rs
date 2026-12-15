//! Claude Code's `file` attachments → `mention` blocks, by the message they
//! belong to along the `parentUuid` chain.
//!
//! Shapes observed on Claude Code 2.1.332 and 2.1.346 (synthetic test
//! sessions, structure only); every record here is CONSTRUCTED in them, with
//! invented text, names and paths:
//!
//! - An `@` prompt: the prompt (`origin.kind: human`, `promptSource:
//!   typed`), right after it one `file` attachment per file (the first under
//!   the prompt, each next under the one before), then a chain of other
//!   attachments (`environment`, `model`, `deferred_tools_delta`,
//!   `agent_listing_delta`, `skill_listing`; 2.1.346 also `auto_mode`,
//!   `instructions`, `session_context`, `date`, `remote_session_change`),
//!   last `prompt_snapshot`, which the reply hangs off.
//! - A manual `/compact`, each record under the one before: the
//!   `compact_boundary` (no parent; its logical parent the last
//!   `turn_duration`), the summary (`isCompactSummary`), the command's three
//!   records (the `isMeta` caveat, the `/compact` command name, its stdout),
//!   then one record per file used before (the `@` files and the files the
//!   Read tool read): on 2.1.332 a `file` attachment with its content, on
//!   2.1.346 a `compact_file_reference` (`pathOnly: true`); then
//!   `deferred_tools_delta`, `agent_listing_delta`, `skill_listing`,
//!   `environment`, `model`, which the next prompt hangs off.
//!
//! Only the keys the reader reads carry values; the other observed keys
//! (`rendered`, `renderedRole`, `savedCopyFraming.enveloped`,
//! `compactMetadata.preservedSegment`, `preservedMessages`) hold `null`
//! placeholders, and the context attachments only their `type`. Not
//! observed: a steered message (`queued_command`) with an `@` file, and an
//! automatic compaction.

use serde_json::{json, Value};
use yahui_agents::{claude, read_all, Follower};
use yahui_protocol::agent::*;

const V332: &str = "2.1.332";
const V346: &str = "2.1.346";

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn cc(version: &str, uuid: &str, parent: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"parentUuid": parent, "isSidechain": false, "uuid": uuid, "timestamp": "2026-12-06T10:00:00.000Z",
        "userType": "external", "entrypoint": "cli", "cwd": "/Users/example/demo", "sessionId": "s1", "version": version, "gitBranch": "main"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn abs(rel: &str) -> String {
    format!("/Users/example/demo/{rel}")
}

/// A record chain under construction: each record's parent is the last one.
struct Chain {
    version: &'static str,
    recs: Vec<Value>,
    last: Option<String>,
}

impl Chain {
    fn new(version: &'static str) -> Chain {
        Chain { version, recs: Vec::new(), last: None }
    }

    fn push(&mut self, uuid: &str, extra: Value) {
        let rec = cc(self.version, uuid, self.last.as_deref(), extra);
        self.push_with_parent(rec, uuid);
    }

    fn push_with_parent(&mut self, rec: Value, uuid: &str) {
        self.recs.push(rec);
        self.last = Some(uuid.to_owned());
    }

    fn attachment(&mut self, uuid: &str, kind: &str) {
        self.push(uuid, json!({"type": "attachment", "attachment": {"type": kind}}));
    }

    fn file(&mut self, uuid: &str, rel: &str) {
        self.push(uuid, json!({"type": "attachment", "rendered": null, "renderedRole": null,
            "attachment": {"type": "file", "filename": abs(rel), "displayPath": rel,
                "content": {"type": "text", "file": {"filePath": abs(rel), "content": "fn main() {}\n", "numLines": 1, "startLine": 1, "totalLines": 1}},
                "savedCopyFraming": {"enveloped": null}}}));
    }

    /// A typed prompt with its `@` files and the context attachments after
    /// them; the reply goes under the `prompt_snapshot`.
    fn prompt(&mut self, uuid: &str, text: &str, files: &[&str]) {
        self.push(uuid, json!({"type": "user", "origin": {"kind": "human"}, "promptSource": "typed", "promptId": format!("p-{uuid}"),
            "permissionMode": "default", "message": {"role": "user", "content": text}}));
        for (i, rel) in files.iter().enumerate() {
            self.file(&format!("{uuid}-f{i}"), rel);
        }
        let mut kinds = vec!["environment", "model", "deferred_tools_delta", "agent_listing_delta", "skill_listing"];
        if self.version == V346 {
            kinds.extend(["auto_mode", "instructions", "session_context", "date", "remote_session_change"]);
        }
        kinds.push("prompt_snapshot");
        for (i, kind) in kinds.iter().enumerate() {
            self.attachment(&format!("{uuid}-c{i}"), kind);
        }
    }

    /// A Read tool call and its result.
    fn read_file(&mut self, n: u32, rel: &str) {
        let id = format!("toolu_{n}");
        self.push(&format!("r{n}-call"), json!({"type": "assistant", "requestId": format!("req-{n}"), "message": {"id": format!("msg-{n}"),
            "model": "model-x", "role": "assistant", "stop_reason": "tool_use",
            "content": [{"type": "tool_use", "id": id, "name": "Read", "input": {"file_path": abs(rel)}}]}}));
        self.push(&format!("r{n}-result"), json!({"type": "user", "sourceToolAssistantUUID": format!("r{n}-call"),
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "1\tfn main() {}"}]},
            "toolUseResult": {"type": "text", "file": {"filePath": abs(rel), "content": "fn main() {}\n", "numLines": 1, "startLine": 1, "totalLines": 1}}}));
    }

    /// The final answer and the turn's end.
    fn answer(&mut self, n: u32, text: &str) {
        self.push(&format!("a{n}"), json!({"type": "assistant", "requestId": format!("req-a{n}"), "message": {"id": format!("msg-a{n}"),
            "model": "model-x", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": text}],
            "usage": {"input_tokens": 10, "output_tokens": 5}}}));
        self.push(&format!("t{n}"), json!({"type": "system", "subtype": "turn_duration", "durationMs": 4000, "messageCount": 2}));
    }

    /// A manual `/compact` after the last `turn_duration`, and the files used
    /// before it attached again (2.1.332: `file` records; 2.1.346:
    /// `compact_file_reference`).
    fn compact(&mut self, files: &[&str]) {
        let logical = self.last.clone();
        let boundary = cc(self.version, "k1", None, json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted",
            "level": "info", "logicalParentUuid": logical,
            "compactMetadata": {"trigger": "manual", "preservedSegment": null, "preservedMessages": null}}));
        self.push_with_parent(boundary, "k1");
        self.push("k2", json!({"type": "user", "isCompactSummary": true, "isVisibleInTranscriptOnly": true,
            "message": {"role": "user", "content": "Summary: the logging of the CLI was tidied; src/log.rs and src/cli.rs changed."}}));
        self.push("k3", json!({"type": "user", "isMeta": true, "message": {"role": "user", "content":
            "<local-command-caveat>Caveat: the messages below came from local commands the user ran.</local-command-caveat>"}}));
        self.push("k4", json!({"type": "user", "message": {"role": "user", "content":
            "<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"}}));
        self.push("k5", json!({"type": "user", "message": {"role": "user", "content": "<local-command-stdout>Compacted the conversation.</local-command-stdout>"}}));
        for (i, rel) in files.iter().enumerate() {
            let uuid = format!("k-f{i}");
            if self.version == V332 {
                self.file(&uuid, rel);
            } else {
                self.push(&uuid, json!({"type": "attachment", "attachment": {"type": "compact_file_reference", "filename": abs(rel), "displayPath": rel, "pathOnly": true}}));
            }
        }
        for (i, kind) in ["deferred_tools_delta", "agent_listing_delta", "skill_listing", "environment", "model"].iter().enumerate() {
            self.attachment(&format!("k-c{i}"), kind);
        }
    }

    fn read(&self) -> Follower {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(&path, lines(&self.recs)).unwrap();
        read_all(&path, claude::factory).unwrap()
    }
}

/// The blocks of a user message: text as `T:<text>`, mentions as `@<path>`.
fn blocks(f: &Follower, id: &str) -> Vec<String> {
    let item = f.projection().item(id).unwrap_or_else(|| panic!("no item {id}"));
    let ItemBody::UserMessage(m) = &item.body else { panic!("{id} is {}", item.kind()) };
    m.blocks
        .iter()
        .map(|b| match b {
            Block::Text { body } => format!("T:{}", body.text.as_deref().unwrap_or("")),
            Block::Mention { path, .. } => format!("@{path}"),
            other => format!("{other:?}"),
        })
        .collect()
}

/// Every mention in the conversation, with the message it is on.
fn mentions(f: &Follower) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for item in f.projection().items_in_order() {
        if let ItemBody::UserMessage(m) = &item.body {
            for b in &m.blocks {
                if let Block::Mention { path, .. } = b {
                    out.push((item.id.as_str().to_owned(), path.clone()));
                }
            }
        }
    }
    out
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

/// Every record accounted for, none unsupported.
fn all_read(f: &Follower) {
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
}

/// The `/compact` command's records: a command row with its output, no
/// message; the summary is the compaction's.
fn compact_rows(f: &Follower) {
    let ItemBody::Compaction(c) = &f.projection().item("k:k1").expect("the compaction").body else { panic!() };
    assert!(c.summary.as_ref().and_then(|b| b.text.as_deref()).is_some_and(|t| t.starts_with("Summary: ")));
    let ItemBody::Command(cmd) = &f.projection().item("c:k4").expect("the /compact row").body else { panic!() };
    assert_eq!(cmd.name, "/compact");
    assert_eq!(cmd.output.as_ref().and_then(|b| b.text.as_deref()), Some("Compacted the conversation."));
    for id in ["u:k2", "u:k3", "u:k4", "u:k5"] {
        assert!(f.projection().item(id).is_none(), "{id} is a message");
    }
}

/// The session the compaction tests share: a prompt with two `@` files, a
/// turn that reads two more with the Read tool, `/compact`, then the next
/// prompt with no file.
fn compacted_session(version: &'static str) -> Chain {
    let mut c = Chain::new(version);
    c.prompt("u1", "Tidy the logging in @src/log.rs and @src/cli.rs", &["src/log.rs", "src/cli.rs"]);
    c.read_file(1, "src/main.rs");
    c.read_file(2, "Cargo.toml");
    c.answer(1, "Tidied the logging.");
    c.compact(&["src/log.rs", "src/cli.rs", "src/main.rs", "Cargo.toml"]);
    c.prompt("u2", "Go on with the tests", &[]);
    c.answer(2, "The tests pass.");
    c
}

/// 2.1.332: the files come back as `file` records under the `/compact`
/// command's output. They are no one's mention: the summary belongs to no
/// message, the caveat inherits nothing, and the command name and its
/// output are a command row, not a message.
#[test]
fn files_a_compaction_attaches_again_are_no_mention_2_1_332() {
    let f = compacted_session(V332).read();
    assert_eq!(blocks(&f, "u:u1"), ["T:Tidy the logging in @src/log.rs and @src/cli.rs", "@src/log.rs", "@src/cli.rs"]);
    assert_eq!(blocks(&f, "u:u2"), ["T:Go on with the tests"]);
    assert_eq!(mentions(&f), pairs(&[("u:u1", "src/log.rs"), ("u:u1", "src/cli.rs")]));
    compact_rows(&f);
    all_read(&f);
}

/// 2.1.346: the files come back as `compact_file_reference` records, model
/// context whoever they hang off.
#[test]
fn files_a_compaction_attaches_again_are_no_mention_2_1_346() {
    let f = compacted_session(V346).read();
    assert_eq!(blocks(&f, "u:u1"), ["T:Tidy the logging in @src/log.rs and @src/cli.rs", "@src/log.rs", "@src/cli.rs"]);
    assert_eq!(blocks(&f, "u:u2"), ["T:Go on with the tests"]);
    assert_eq!(mentions(&f), pairs(&[("u:u1", "src/log.rs"), ("u:u1", "src/cli.rs")]));
    compact_rows(&f);
    all_read(&f);
}

/// The `@` files of a prompt, on both versions: mentions of that prompt,
/// whatever context attachments follow them; the reply hangs off the
/// `prompt_snapshot`.
#[test]
fn files_the_user_referenced_are_mentions_of_their_message() {
    for version in [V332, V346] {
        let mut c = Chain::new(version);
        c.prompt("u1", "Explain how @src/log.rs and @src/cli.rs print", &["src/log.rs", "src/cli.rs"]);
        c.answer(1, "Both print through log().");
        c.prompt("u2", "And @README.md?", &["README.md"]);
        c.answer(2, "It says nothing about logging.");
        let f = c.read();
        assert_eq!(blocks(&f, "u:u1"), ["T:Explain how @src/log.rs and @src/cli.rs print", "@src/log.rs", "@src/cli.rs"], "{version}");
        assert_eq!(blocks(&f, "u:u2"), ["T:And @README.md?", "@README.md"], "{version}");
        all_read(&f);
    }
}

/// Not observed: a message steered into a running turn (`queued_command`)
/// with an `@` file, its file under it as a prompt's is.
#[test]
fn a_steered_messages_file_is_its_mention() {
    let mut c = Chain::new(V332);
    c.prompt("u1", "Run the tests", &[]);
    c.push("b1", json!({"type": "assistant", "requestId": "req-1", "message": {"id": "msg-1", "model": "model-x", "role": "assistant",
        "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "cargo test"}}]}}));
    c.push("q1", json!({"type": "attachment", "attachment": {"type": "queued_command", "prompt": "and look at @README.md too",
        "commandMode": "prompt", "origin": {"kind": "human"}}}));
    c.file("q1-f0", "README.md");
    c.push("r1", json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"}]},
        "toolUseResult": {"stdout": "ok", "stderr": "", "interrupted": false, "isImage": false}}));
    c.answer(1, "The tests pass; the README says nothing about them.");
    let f = c.read();
    assert_eq!(blocks(&f, "u:u1"), ["T:Run the tests"]);
    assert_eq!(blocks(&f, "q:q1"), ["T:and look at @README.md too", "@README.md"]);
    all_read(&f);
}

/// Both in one session (2.1.332): the first prompt keeps its own file only,
/// the files the compaction attaches again are no one's, the prompt after
/// it has its own.
#[test]
fn a_compactions_files_and_the_users_files_in_one_session() {
    let mut c = Chain::new(V332);
    c.prompt("u1", "Explain @src/log.rs", &["src/log.rs"]);
    c.read_file(1, "src/main.rs");
    c.answer(1, "It prints to stderr.");
    c.compact(&["src/log.rs", "src/main.rs"]);
    c.prompt("u2", "Now read @docs/usage.md", &["docs/usage.md"]);
    c.answer(2, "It describes the flags.");
    let f = c.read();
    assert_eq!(blocks(&f, "u:u1"), ["T:Explain @src/log.rs", "@src/log.rs"]);
    assert_eq!(blocks(&f, "u:u2"), ["T:Now read @docs/usage.md", "@docs/usage.md"]);
    assert_eq!(mentions(&f), pairs(&[("u:u1", "src/log.rs"), ("u:u2", "docs/usage.md")]));
    compact_rows(&f);
    all_read(&f);
}
