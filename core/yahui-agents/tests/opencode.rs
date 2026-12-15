//! opencode's session database read through the follower. The database is
//! CONSTRUCTED here with the tables and columns observed on opencode 2.4.2
//! (the columns the reader does not use are left out) and placeholder
//! rows; no real session's content is used.

mod common;

use base64::Engine as _;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use yahui_agents::{opencode, ContentError, Follower, Update};
use yahui_protocol::agent::*;

const SCHEMA: &str = "
CREATE TABLE session_v2 (id text PRIMARY KEY, project_id text NOT NULL, parent_id text, fork_session_id text,
  slug text NOT NULL, directory text NOT NULL, title text, version text NOT NULL, cost real DEFAULT 0 NOT NULL,
  tokens_input integer DEFAULT 0 NOT NULL, tokens_output integer DEFAULT 0 NOT NULL, tokens_reasoning integer DEFAULT 0 NOT NULL,
  tokens_cache_read integer DEFAULT 0 NOT NULL, tokens_cache_write integer DEFAULT 0 NOT NULL, revert text, agent text, model text,
  time_created integer NOT NULL, time_updated integer NOT NULL, time_archived integer);
CREATE TABLE session_message (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, seq integer NOT NULL,
  time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
CREATE UNIQUE INDEX session_message_session_seq_idx ON session_message (session_id, seq);
CREATE TABLE session_part (message_id text NOT NULL, session_id text NOT NULL, ordinal integer NOT NULL, type text NOT NULL,
  call_id text, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL,
  CONSTRAINT session_part_pk PRIMARY KEY(message_id, ordinal));
CREATE TABLE session_inbox (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, payload text NOT NULL,
  delivery text NOT NULL, enqueued_seq integer NOT NULL, time_created integer NOT NULL);
";

const S: &str = "ses_test1";
const T0: i64 = 1_790_000_000_000;

struct Db {
    _dir: tempfile::TempDir,
    path: PathBuf,
    c: Connection,
}

impl Db {
    fn new() -> Db {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        let c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute(
            "insert into session_v2 (id, project_id, slug, directory, title, version, agent, model, time_created, time_updated, tokens_input, cost)
             values (?1, 'p1', 'calm-otter', '/w/demo', 'A title', '2.4.2', 'build', ?2, ?3, ?3, 120, 0.25)",
            params![S, json!({"id": "model-a", "providerID": "prov", "variant": "low"}).to_string(), T0],
        )
        .unwrap();
        Db { _dir: dir, path, c }
    }

    fn msg(&self, id: &str, seq: i64, ty: &str, data: Value) {
        self.c
            .execute(
                "insert or replace into session_message (id, session_id, type, seq, time_created, time_updated, data) values (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, S, ty, seq, T0 + seq, T0 + seq * 10 + self.bump(), data.to_string()],
            )
            .unwrap();
    }

    fn part(&self, msg: &str, ordinal: i64, ty: &str, call: Option<&str>, data: Value) {
        self.c
            .execute(
                "insert or replace into session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![msg, S, ordinal, ty, call, T0, T0 + self.bump(), data.to_string()],
            )
            .unwrap();
    }

    /// A message sent while a step runs: opencode holds it in the inbox.
    fn hold(&self, id: &str, enqueued_seq: i64, text: &str) {
        self.inbox(id, enqueued_seq, "user", "steer", text);
    }

    /// An inbox row of any `type` and `delivery`.
    fn inbox(&self, id: &str, enqueued_seq: i64, ty: &str, delivery: &str, text: &str) {
        self.c
            .execute(
                "insert into session_inbox (id, session_id, type, payload, delivery, enqueued_seq, time_created) values (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, S, ty, json!({"text": text, "files": [], "agents": []}).to_string(), delivery, enqueued_seq, T0 + enqueued_seq],
            )
            .unwrap();
    }

    /// The step ended: the held message leaves the inbox and becomes a user
    /// message with the same id.
    fn admit(&self, id: &str, seq: i64, text: &str) {
        self.c.execute("delete from session_inbox where id = ?1", [id]).unwrap();
        self.msg(id, seq, "user", json!({"text": text, "files": [], "agents": [], "time": {"created": T0 + seq}}));
    }

    /// A different update time for every write.
    fn bump(&self) -> i64 {
        static N: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    fn follower(&self) -> Follower {
        Follower::opencode(&self.path, S, opencode::factory, "gtest".into())
    }
}

fn poll(f: &mut Follower) -> Update {
    f.poll().unwrap()
}

fn drain(f: &mut Follower) {
    loop {
        match poll(f) {
            Update::Reset(_) => continue,
            _ => {
                if let Update::Nothing = poll(f) {
                    return;
                }
            }
        }
    }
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

fn text(b: &Block) -> &str {
    match b {
        Block::Text { body } => body.text.as_deref().unwrap_or(""),
        _ => "",
    }
}

fn first_turn() -> (Db, &'static str) {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "say ok", "files": [], "agents": [], "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov", "variant": "low"}, "content": [],
        "finish": "stop", "cost": 0.01, "tokens": {"input": 100, "output": 3, "reasoning": 0, "cache": {"read": 20, "write": 0}},
        "time": {"created": T0 + 7, "completed": T0 + 9}}));
    db.part("msg_a1", 0, "text", None, json!({"type": "text", "text": "ok"}));
    db.msg("msg_i1", 13, "idle", json!({"outcome": "succeeded", "time": {"created": T0 + 13}}));
    (db, "msg_a1")
}

#[test]
fn a_turn_with_its_settings() {
    let (db, _) = first_turn();
    let mut f = db.follower();
    drain(&mut f);
    let p = f.projection();
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u1").body else { panic!() };
    assert_eq!(text(&u.blocks[0]), "say ok");
    let ItemBody::AssistantMessage(m) = &item(&f, "m:msg_a1:0").body else { panic!() };
    assert_eq!(text(&m.blocks[0]), "ok");
    assert_eq!(m.phase, Some(MessagePhase::Answer));
    assert_eq!(m.model.as_deref(), Some("prov/model-a"));
    let turns = p.turns_in_order();
    assert_eq!(turns.len(), 1);
    assert_eq!((turns[0].state.clone(), turns[0].outcome.clone()), (TurnState::Ended, Some(TurnOutcome::Completed)));
    assert_eq!(turns[0].usage.as_ref().and_then(|u| u.input_tokens), Some(100));
    let info = p.info();
    assert_eq!(info.title.as_deref(), Some("A title"));
    assert_eq!(info.cwd.as_deref(), Some("/w/demo"));
    assert_eq!(info.setting(&SettingCategory::Model).map(|s| s.value.as_str()), Some("prov/model-a"));
    assert_eq!(info.setting(&SettingCategory::Effort).map(|s| s.value.as_str()), Some("low"));
    assert_eq!(info.usage.as_ref().and_then(|u| u.input_tokens), Some(120));
    assert_eq!(p.facts().agent_version.as_deref(), Some("2.4.2"));
    assert!(f.stats().balanced());
    assert_eq!(f.stats().unsupported.len(), 0);
}

#[test]
fn a_running_step_is_read_again_and_merged() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "run it", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov", "variant": "low"}, "content": [], "time": {"created": T0 + 7}}));
    db.part("msg_a1", 0, "tool", Some("call_1"), json!({"type": "tool", "id": "call_1", "name": "shell",
        "state": {"status": "running", "input": {"command": "sleep 1", "workdir": "/w/demo"}, "metadata": {}}, "time": {"created": T0 + 8}}));
    let mut f = db.follower();
    drain(&mut f);
    assert_eq!(tool(&f, "t:call_1").state, ToolState::Running);
    assert_eq!(f.projection().turns_in_order()[0].state, TurnState::Running);
    // The step completes in place, then the turn ends.
    db.part("msg_a1", 0, "tool", Some("call_1"), json!({"type": "tool", "id": "call_1", "name": "shell",
        "state": {"status": "completed", "input": {"command": "sleep 1", "workdir": "/w/demo"}, "content": [{"type": "text", "text": "done\n"}],
                  "metadata": {"exit": 0, "truncated": false}}, "time": {"created": T0 + 8, "ran": T0 + 8, "completed": T0 + 1008}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov", "variant": "low"}, "content": [], "finish": "tool-calls", "time": {"created": T0 + 7}}));
    db.msg("msg_a2", 20, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov", "variant": "low"}, "content": [], "finish": "stop", "time": {"created": T0 + 20}}));
    db.part("msg_a2", 0, "text", None, json!({"type": "text", "text": "finished"}));
    db.msg("msg_i1", 25, "idle", json!({"outcome": "succeeded", "time": {"created": T0 + 25}}));
    match poll(&mut f) {
        Update::Changes(c) => assert!(c.items.iter().any(|i| i.id.as_str() == "t:call_1")),
        other => panic!("{other:?}"),
    }
    let t = tool(&f, "t:call_1");
    assert_eq!(t.state, ToolState::Succeeded);
    assert_eq!(t.output.as_ref().and_then(|b| b.text.as_deref()), Some("done\n"));
    assert_eq!(t.duration_ms, Some(1000));
    match &t.display {
        Some(ToolDisplay::Shell { command, cwd, exit_code, .. }) => assert_eq!((command.as_str(), cwd.as_deref(), *exit_code), ("sleep 1", Some("/w/demo"), Some(0))),
        other => panic!("{other:?}"),
    }
    let turns = f.projection().turns_in_order();
    assert_eq!(turns.len(), 1, "the step read again stays in its turn");
    assert_eq!(turns[0].outcome, Some(TurnOutcome::Completed));
    assert_eq!(f.projection().turn_item_ids(&turns[0].id).len(), 3);
    assert!(f.stats().balanced());
    assert!(f.stats().merged >= 1);
}

#[test]
fn a_rejected_permission_interrupts_the_turn() {
    // Reject in the permission prompt: the tool's error, the step's finish
    // `error` (aborted) and no idle row (observed 2.4.2).
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "run it", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "finish": "error",
        "error": {"type": "aborted", "message": "aborted"}, "time": {"created": T0 + 7}}));
    db.part("msg_a1", 0, "tool", Some("call_1"), json!({"type": "tool", "id": "call_1", "name": "shell",
        "state": {"status": "error", "input": {"command": "echo hi"}, "error": {"type": "aborted", "message": "The user declined this tool call"}}, "time": {"created": T0 + 8}}));
    let mut f = db.follower();
    drain(&mut f);
    let t = tool(&f, "t:call_1");
    assert_eq!(t.state, ToolState::Rejected);
    assert_eq!(t.decision.as_ref().map(|d| d.outcome.clone()), Some(RequestOutcome::Denied));
    let turn = &f.projection().turns_in_order()[0];
    assert_eq!((turn.state.clone(), turn.outcome.clone()), (TurnState::Ended, Some(TurnOutcome::Interrupted)));
    // The next prompt starts a new turn.
    db.msg("msg_u2", 12, "user", json!({"text": "again", "time": {"created": T0 + 12}}));
    drain(&mut f);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u2").body else { panic!() };
    assert_eq!(u.delivery, None);
    assert_eq!(f.projection().turns_in_order().len(), 2);
}

#[test]
fn a_prompt_while_working_is_steered() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "long task", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "finish": "tool-calls", "time": {"created": T0 + 7}}));
    db.msg("msg_u2", 9, "user", json!({"text": "also this", "time": {"created": T0 + 9}}));
    let mut f = db.follower();
    drain(&mut f);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u2").body else { panic!() };
    assert_eq!(u.delivery, Some(Delivery::Steer));
    assert_eq!(f.projection().turns_in_order().len(), 1);
}

#[test]
fn question_answers_and_patch_diff() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "ask me", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "finish": "tool-calls", "time": {"created": T0 + 7}}));
    db.part("msg_a1", 0, "tool", Some("call_q"), json!({"type": "tool", "id": "call_q", "name": "question",
        "state": {"status": "completed", "input": {"questions": [{"header": "Color", "question": "Which one?", "options": [{"label": "Red", "description": "r"}, {"label": "Green", "description": "g"}]}]},
                  "content": [{"type": "text", "text": "answered"}], "metadata": {"answers": [["Green"]], "truncated": false}}, "time": {"created": T0 + 8}}));
    db.part("msg_a1", 1, "tool", Some("call_p"), json!({"type": "tool", "id": "call_p", "name": "patch",
        "state": {"status": "completed", "input": {"patchText": "*** Begin Patch\n*** End Patch"}, "content": [{"type": "text", "text": "ok"}],
                  "metadata": {"files": [{"file": "a.txt", "status": "modified", "additions": 1, "deletions": 1, "patch": "@@ -1 +1 @@\n-a\n+b\n"}]}}, "time": {"created": T0 + 9}}));
    let mut f = db.follower();
    drain(&mut f);
    match &tool(&f, "t:call_q").display {
        Some(ToolDisplay::Question { questions, answers }) => {
            assert_eq!(questions[0].text, "Which one?");
            assert_eq!(questions[0].options.len(), 2);
            assert_eq!(answers[0].answers, vec!["Green".to_owned()]);
        }
        other => panic!("{other:?}"),
    }
    let p = tool(&f, "t:call_p");
    assert_eq!(p.kind, ToolKind::Edit);
    match &p.display {
        Some(ToolDisplay::Diff { files }) => assert_eq!((files[0].path.as_str(), files[0].added, files[0].removed), ("a.txt", Some(1), Some(1))),
        other => panic!("{other:?}"),
    }
    assert_eq!(p.summary.as_deref(), Some("a.txt"));
}

#[test]
fn undo_hides_then_deletes_and_starts_over() {
    let (db, _) = first_turn();
    db.msg("msg_u2", 20, "user", json!({"text": "second", "time": {"created": T0 + 20}}));
    let mut f = db.follower();
    drain(&mut f);
    assert!(f.projection().has("u:msg_u2"));
    let generation = f.generation().to_owned();
    // `/undo`: the revert is staged, nothing is deleted yet.
    db.c.execute("update session_v2 set revert = ?1 where id = ?2", params![json!({"messageID": "msg_u2"}).to_string(), S]).unwrap();
    assert!(matches!(poll(&mut f), Update::Reset("reverted")));
    drain(&mut f);
    assert_ne!(f.generation(), generation);
    assert!(f.projection().has("u:msg_u1") && !f.projection().has("u:msg_u2"), "rows from the revert on are hidden");
    // The next prompt accepts the revert: opencode deletes the rows.
    db.c.execute("delete from session_message where id = 'msg_u2'", []).unwrap();
    db.c.execute("update session_v2 set revert = null where id = ?1", [S]).unwrap();
    assert!(matches!(poll(&mut f), Update::Reset(_)));
    drain(&mut f);
    assert!(!f.projection().has("u:msg_u2"));
    db.msg("msg_u3", 30, "user", json!({"text": "third", "time": {"created": T0 + 30}}));
    assert!(matches!(poll(&mut f), Update::Changes(_)));
    assert!(f.projection().has("u:msg_u3"));
}

/// A running step whose message has a text part and a running tool part.
fn running_step(db: &Db) {
    db.msg("msg_u1", 4, "user", json!({"text": "run it", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "time": {"created": T0 + 7}}));
    db.part("msg_a1", 0, "text", None, json!({"type": "text", "text": "first I look"}));
    db.part("msg_a1", 1, "tool", Some("call_1"), json!({"type": "tool", "id": "call_1", "name": "shell",
        "state": {"status": "running", "input": {"command": "ls"}, "metadata": {}}, "time": {"created": T0 + 8}}));
}

/// opencode can write a message's parts anew: it deletes them and writes
/// the content it has now from ordinal 0 (opencode's projector,
/// `replaceAssistantParts`), or deletes the ordinals past a shorter content
/// (`writeParts`, the write path without part rows). Fewer parts than were
/// read: the session is read again, so no item stays for a part that went
/// away.
#[test]
fn a_message_written_again_with_fewer_parts_is_read_again() {
    let db = Db::new();
    running_step(&db);
    let mut f = db.follower();
    drain(&mut f);
    assert!(f.projection().has("t:call_1"));
    let generation = f.generation().to_owned();
    db.c.execute("delete from session_part where message_id = 'msg_a1'", []).unwrap();
    db.part("msg_a1", 0, "text", None, json!({"type": "text", "text": "the content now"}));
    assert!(matches!(poll(&mut f), Update::Reset("parts_replaced")));
    drain(&mut f);
    assert_ne!(f.generation(), generation);
    assert!(!f.projection().has("t:call_1"), "the part that went away");
    let ItemBody::AssistantMessage(m) = &item(&f, "m:msg_a1:0").body else { panic!() };
    assert_eq!(text(&m.blocks[0]), "the content now");
}

/// The same rewrite with as many parts, another one at an ordinal that was
/// read: read again, as with fewer parts.
#[test]
fn a_part_written_again_as_another_is_read_again() {
    let db = Db::new();
    running_step(&db);
    let mut f = db.follower();
    drain(&mut f);
    db.c.execute("delete from session_part where message_id = 'msg_a1'", []).unwrap();
    db.part("msg_a1", 0, "text", None, json!({"type": "text", "text": "first I look"}));
    db.part("msg_a1", 1, "tool", Some("call_2"), json!({"type": "tool", "id": "call_2", "name": "shell",
        "state": {"status": "running", "input": {"command": "pwd"}, "metadata": {}}, "time": {"created": T0 + 9}}));
    assert!(matches!(poll(&mut f), Update::Reset("parts_replaced")));
    drain(&mut f);
    assert!(!f.projection().has("t:call_1"), "the call that is no longer there");
    assert!(f.projection().has("t:call_2"));
    // Parts added after the ones read, and parts updated in place, are
    // merged as before.
    db.part("msg_a1", 2, "text", None, json!({"type": "text", "text": "and then"}));
    db.part("msg_a1", 1, "tool", Some("call_2"), json!({"type": "tool", "id": "call_2", "name": "shell",
        "state": {"status": "completed", "input": {"command": "pwd"}, "content": [{"type": "text", "text": "/w/demo\n"}], "metadata": {"exit": 0}},
        "time": {"created": T0 + 9, "completed": T0 + 10}}));
    assert!(matches!(poll(&mut f), Update::Changes(_)));
    assert_eq!(tool(&f, "t:call_2").state, ToolState::Succeeded);
    assert!(f.projection().has("m:msg_a1:2"));
}

/// Another database file put in place of the one read (another inode, as a
/// file follower's file replaced): read again, though it holds the same
/// rows, so nothing read from the old file stays. Here the turn read as
/// stopped is still running in the new file.
#[test]
fn a_database_put_in_place_of_the_one_read_is_read_again() {
    let stopped = json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "finish": "error",
        "error": {"type": "aborted", "message": "aborted"}, "tokens": {"input": 900, "output": 3, "reasoning": 0, "cache": {"read": 0, "write": 0}},
        "time": {"created": T0 + 7, "completed": T0 + 9}});
    let running = json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "time": {"created": T0 + 7}});
    let shell = |status: &str| json!({"type": "tool", "id": "call_1", "name": "shell", "state": {"status": status, "input": {"command": "ls"}, "metadata": {}}, "time": {"created": T0 + 8}});
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "run it", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", stopped);
    db.part("msg_a1", 0, "tool", Some("call_1"), shell("error"));
    let mut f = db.follower();
    drain(&mut f);
    let turn = &f.projection().turns_in_order()[0];
    assert_eq!((turn.state.clone(), turn.outcome.clone()), (TurnState::Ended, Some(TurnOutcome::Interrupted)));
    assert!(f.projection().info().context.is_some());

    let other = Db::new();
    other.msg("msg_u1", 4, "user", json!({"text": "run it", "time": {"created": T0}}));
    other.msg("msg_a1", 7, "assistant", running);
    other.part("msg_a1", 0, "tool", Some("call_1"), shell("running"));
    let Db { _dir: _keep, path, c } = db;
    let Db { _dir: _other, path: other_path, c: other_c } = other;
    drop(c);
    drop(other_c);
    std::fs::rename(&other_path, &path).unwrap();
    assert!(matches!(poll(&mut f), Update::Reset("db_replaced")));
    drain(&mut f);
    let turn = &f.projection().turns_in_order()[0];
    assert_eq!((turn.state.clone(), turn.outcome.clone()), (TurnState::Running, None));
    assert_eq!(tool(&f, "t:call_1").state, ToolState::Running);
    assert!(f.projection().info().context.is_none(), "no step has its usage yet");
}

#[test]
fn large_bodies_are_references_and_go_stale() {
    let db = Db::new();
    let big = "y".repeat(40_000);
    db.msg("msg_u1", 4, "user", json!({"text": big, "time": {"created": T0}}));
    let mut f = db.follower();
    drain(&mut f);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u1").body else { panic!() };
    let Block::Text { body } = &u.blocks[0] else { panic!() };
    let r = body.content.clone().expect("a reference");
    let (bytes, size) = f.read_content(r.id.as_str(), &r.version, 0, 1 << 20).unwrap();
    assert_eq!((bytes.len() as u64, size), (CHUNK_MAX_BYTES.min(40_000), 40_000));
    assert!(bytes.iter().all(|b| *b == b'y'));
    assert!(matches!(f.read_content(r.id.as_str(), "gtest.9", 0, 10), Err(ContentError::Stale)));
    // A row read again for a reference must be the row that was read: a
    // row written again since has another size and is refused as changed.
    let log = opencode::DbLog::new(&db.path, S);
    let rec = log.read_at(4, 0).unwrap_err();
    assert_eq!(rec.kind(), std::io::ErrorKind::InvalidData);
    let whole = f.projection().locator(r.id.as_str()).expect("a locator").len;
    assert!(log.read_at(4, whole).is_ok());
    db.msg("msg_u1", 4, "user", json!({"text": "short", "time": {"created": T0}}));
    assert_eq!(log.read_at(4, whole).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn missing_session_then_appears() {
    let db = Db::new();
    let mut f = Follower::opencode(&db.path, "ses_other", opencode::factory, "gx".into());
    assert!(matches!(poll(&mut f), Update::Nothing));
    assert!(!f.exists());
    assert!(!opencode::has_session(&db.path, "ses_other"));
    assert!(opencode::has_session(&db.path, S));
}

#[test]
fn reads_never_write_and_work_without_wal_files() {
    let (db, _) = first_turn();
    let path = db.path.clone();
    drop(db.c);
    // Closing the last connection checkpointed and removed the WAL files:
    // a read-only reader must still open it (as immutable).
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    assert!(!wal.exists());
    let before = std::fs::read(&path).unwrap();
    let mut f = Follower::opencode(&path, S, opencode::factory, "gw".into());
    drain(&mut f);
    assert!(f.projection().has("m:msg_a1:0"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!wal.exists(), "the reader created no WAL file");
    let rows = opencode::sessions_of(&path, Path::new("/w/demo"), T0).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(opencode::sessions_of(&path, Path::new("/w/other"), T0).unwrap().is_empty());
    assert!(opencode::sessions_of(&path, Path::new("/w/demo"), T0 + 1).unwrap().is_empty(), "updated before the process started");
}

#[test]
fn sub_agent_and_archived_sessions_do_not_bind() {
    let db = Db::new();
    for (id, parent, archived) in [("ses_child", Some(S), None), ("ses_arch", None, Some(T0)), ("ses_new", None, None)] {
        db.c.execute(
            "insert into session_v2 (id, project_id, slug, directory, version, time_created, time_updated, parent_id, time_archived) values (?1, 'p1', 's', '/w/demo', '2.4.2', ?2, ?2, ?3, ?4)",
            params![id, T0 + 5000, parent, archived],
        )
        .unwrap();
    }
    let rows = opencode::sessions_of(&db.path, Path::new("/w/demo"), T0 + 1000).unwrap();
    assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["ses_new"]);
}

fn assistant_with(db: &Db, parts: &[(&str, Value)]) {
    db.msg("msg_u1", 4, "user", json!({"text": "go", "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "time": {"created": T0 + 7}}));
    for (i, (call, data)) in parts.iter().enumerate() {
        db.part("msg_a1", i as i64, "tool", Some(call), data.clone());
    }
}

fn todo_part(call: &str, status: &str, input: Value, metadata: Value) -> Value {
    json!({"type": "tool", "id": call, "name": "todowrite", "state": {"status": status, "input": input, "content": [{"type": "text", "text": "[]"}], "metadata": metadata},
        "time": {"created": T0 + 8, "completed": T0 + 9}})
}

#[test]
fn todowrite_is_a_todo_list_and_the_live_plan() {
    let db = Db::new();
    let todos = json!([
        {"content": "Read the lint policy", "status": "in_progress", "priority": "high"},
        {"content": "Run the linter", "status": "pending", "priority": "medium"}]);
    assistant_with(&db, &[("call_todo1", todo_part("call_todo1", "completed", json!({"todos": todos}), json!({"todos": todos})))]);
    let mut f = db.follower();
    drain(&mut f);
    let want = vec![
        PlanEntry { content: "Read the lint policy".into(), status: PlanStatus::InProgress, id: None, priority: Some("high".into()), active_form: None, note: None },
        PlanEntry { content: "Run the linter".into(), status: PlanStatus::Pending, id: None, priority: Some("medium".into()), active_form: None, note: None },
    ];
    match &tool(&f, "t:call_todo1").display {
        Some(ToolDisplay::Todo { entries, explanation: None }) => assert_eq!(entries, &want),
        other => panic!("{other:?}"),
    }
    let plan = f.projection().facts().plan.clone().expect("a live plan");
    assert_eq!((plan.kind, plan.entries, plan.source_item.map(|i| i.as_str().to_owned())), (PlanKind::Todo, want, Some("t:call_todo1".into())));

    // A later call replaces it; the list may come only in the metadata.
    let done = json!([{"content": "Read the lint policy", "status": "completed", "priority": "high"}]);
    db.part("msg_a1", 1, "tool", Some("call_todo2"), todo_part("call_todo2", "completed", Value::Null, json!({"todos": done})));
    drain(&mut f);
    let plan = f.projection().facts().plan.clone().unwrap();
    assert_eq!((plan.entries.len(), plan.entries[0].status.clone(), plan.source_item.map(|i| i.as_str().to_owned())), (1, PlanStatus::Completed, Some("t:call_todo2".into())));

    // A call that failed changes nothing.
    db.part("msg_a1", 2, "tool", Some("call_todo3"), json!({"type": "tool", "id": "call_todo3", "name": "todowrite",
        "state": {"status": "error", "input": {"todos": []}, "error": {"type": "unknown", "message": "invented"}}, "time": {"created": T0 + 10}}));
    drain(&mut f);
    assert_eq!(f.projection().facts().plan.as_ref().and_then(|p| p.source_item.clone()).map(|i| i.as_str().to_owned()), Some("t:call_todo2".into()));
}

/// opencode's `edit` keeps its diff in the metadata (`filediff {file,
/// patch, additions, deletions}` and `diff`, a unified diff; the Test Run
/// recording has both): the edit row is a file
/// diff, as the `patch` tool's is. Without the metadata (a call still
/// running) it is the call's own `oldString` → `newString`, a passage whose
/// place in the file the call does not give: no line numbers.
#[test]
fn an_edit_has_its_diff() {
    let db = Db::new();
    let path = "/w/demo/test/format.test.ts";
    let edit = |call: &str, status: &str, metadata: Value| {
        json!({"type": "tool", "id": call, "name": "edit",
            "state": {"status": status, "input": {"filePath": path, "oldString": "});\n", "newString": "});\n\ntest(\"json output\", () => {});\n"},
                      "content": [{"type": "text", "text": "Edit applied successfully."}], "metadata": metadata},
            "time": {"created": T0 + 8, "completed": T0 + 9}})
    };
    let hunk = "@@ -20,3 +20,5 @@\n });\n+\n+test(\"json output\", () => {});\n";
    let unified = format!("Index: test/format.test.ts\n===================================================================\n--- test/format.test.ts\n+++ test/format.test.ts\n{hunk}");
    assistant_with(
        &db,
        &[
            ("call_e1", edit("call_e1", "completed", json!({"diff": unified, "diagnostics": {},
                "filediff": {"file": "test/format.test.ts", "patch": hunk, "additions": 2, "deletions": 0}}))),
            ("call_e2", edit("call_e2", "completed", json!({"diff": unified, "diagnostics": {}}))),
            ("call_e3", edit("call_e3", "running", Value::Null)),
        ],
    );
    let mut f = db.follower();
    drain(&mut f);
    let change = |call: &str| {
        let t = tool(&f, call);
        assert_eq!((t.kind.clone(), t.summary.as_deref()), (ToolKind::Edit, Some(path)), "{call}");
        match &t.display {
            Some(ToolDisplay::Diff { files }) if files.len() == 1 => {
                let c = &files[0];
                (c.path.clone(), c.op.clone(), c.added, c.removed, c.diff.as_ref().and_then(|b| b.text.clone()).unwrap_or_default())
            }
            other => panic!("{call}: {other:?}"),
        }
    };
    assert_eq!(change("t:call_e1"), (path.to_owned(), FileOp::Modify, Some(2), Some(0), hunk.to_owned()));
    assert_eq!(change("t:call_e2"), (path.to_owned(), FileOp::Modify, Some(2), Some(0), unified.clone()));
    let (_, _, added, removed, diff) = change("t:call_e3");
    assert_eq!((added, removed), (Some(2), Some(0)));
    assert!(diff.ends_with("+++ b/w/demo/test/format.test.ts\n@@\n+\n+test(\"json output\", () => {});\n"), "{diff}");
}

#[test]
fn a_skill_the_model_loads_has_its_display() {
    let db = Db::new();
    assistant_with(&db, &[("call_sk1", json!({"type": "tool", "id": "call_sk1", "name": "skill",
        "state": {"status": "completed", "input": {"name": "changelog"}, "content": [{"type": "text", "text": "invented skill text"}], "metadata": {}},
        "time": {"created": T0 + 8, "completed": T0 + 9}}))]);
    let mut f = db.follower();
    drain(&mut f);
    let t = tool(&f, "t:call_sk1");
    assert_eq!(serde_json::to_value(&t.display).unwrap(), json!({"type": "skill", "name": "changelog"}));
    assert_eq!(t.summary.as_deref(), Some("changelog"));
}

#[test]
fn image_files_of_a_prompt_are_images() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "see the screenshots", "files": [
        {"uri": "file:///Users/example/demo/docs/sample%20run.png", "mime": "image/png", "name": "sample run.png"},
        {"uri": "file:///Users/example/demo/docs/notes.md", "mime": "text/markdown", "name": "notes.md"},
        {"uri": "data:image/png;base64,iVBORw0KGgo=", "mime": "image/png", "name": "pasted.png"},
        {"uri": "https://example.com/remote.png", "mime": "image/png", "name": "remote.png"}],
        "time": {"created": T0}}));
    let mut f = db.follower();
    drain(&mut f);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u1").body else { panic!() };
    assert_eq!(u.blocks.len(), 5, "{:?}", u.blocks);
    assert_eq!(text(&u.blocks[0]), "see the screenshots");
    match &u.blocks[1] {
        Block::Image(m) => assert_eq!(
            (m.path.as_deref(), m.mime.as_deref(), m.name.as_deref(), m.content.is_none()),
            (Some("/Users/example/demo/docs/sample run.png"), Some("image/png"), Some("sample run.png"), true)
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(&u.blocks[2], Block::Mention { path, .. } if path == "file:///Users/example/demo/docs/notes.md"));
    match &u.blocks[3] {
        Block::Image(m) => {
            assert_eq!((m.path.as_deref(), m.name.as_deref()), (None, Some("pasted.png")));
            assert_eq!(m.content.as_ref().map(|c| c.size), Some(8), "the data URL's bytes");
        }
        other => panic!("{other:?}"),
    }
    match &u.blocks[4] {
        Block::Image(m) => assert_eq!((m.path.as_deref(), m.content.is_none(), m.name.as_deref()), (None, true, Some("remote.png"))),
        other => panic!("{other:?}"),
    }
}

/// A tool result's image files (the v2 schema's tool content `file {uri,
/// mime, name?}`; not observed, shapes from the schema): a `data:` URL's
/// bytes by reference, a `file://` URL or an absolute path as the image's
/// path, in order. A file that is not an image is not one. Before: the tool
/// kept only its text and had no images.
#[test]
fn image_files_of_a_tool_result_are_its_images() {
    let db = Db::new();
    assistant_with(&db, &[("call_rd1", json!({"type": "tool", "id": "call_rd1", "name": "read",
        "state": {"status": "completed", "input": {"filePath": "/Users/example/demo/shots"},
                  "content": [
                      {"type": "text", "text": "Read 3 images"},
                      {"type": "file", "uri": "data:image/png;base64,iVBORw0KGgo=", "mime": "image/png", "name": "pasted.png"},
                      {"type": "file", "uri": "file:///Users/example/demo/shots/run%201.png", "mime": "image/png", "name": "run 1.png"},
                      {"type": "file", "uri": "/Users/example/demo/shots/run2.jpg", "mime": "image/jpeg"},
                      {"type": "file", "uri": "file:///Users/example/demo/notes.md", "mime": "text/markdown", "name": "notes.md"}],
                  "metadata": {}},
        "time": {"created": T0 + 8, "completed": T0 + 9}}))]);
    let mut f = db.follower();
    drain(&mut f);
    let t = tool(&f, "t:call_rd1");
    assert_eq!(t.output.as_ref().and_then(|b| b.text.as_deref()), Some("Read 3 images"));
    assert_eq!(t.images.len(), 3, "{:?}", t.images);
    let m = &t.images[0];
    assert_eq!((m.path.as_deref(), m.mime.as_deref(), m.name.as_deref()), (None, Some("image/png"), Some("pasted.png")));
    assert_eq!(m.content.as_ref().map(|c| c.size), Some(8), "the data URL's bytes");
    let m = &t.images[1];
    assert_eq!(
        (m.path.as_deref(), m.mime.as_deref(), m.name.as_deref(), m.content.is_none()),
        (Some("/Users/example/demo/shots/run 1.png"), Some("image/png"), Some("run 1.png"), true)
    );
    let m = &t.images[2];
    assert_eq!((m.path.as_deref(), m.mime.as_deref(), m.name.as_deref()), (Some("/Users/example/demo/shots/run2.jpg"), Some("image/jpeg"), None));
}

/// A tool result's file that is not an image (v2 tool content `file` with
/// a non-image MIME) is not one of its images.
#[test]
fn a_tool_result_file_that_is_not_an_image() {
    let db = Db::new();
    assistant_with(&db, &[("call_rd2", json!({"type": "tool", "id": "call_rd2", "name": "read",
        "state": {"status": "completed", "input": {"filePath": "/Users/example/demo/report.pdf"},
                  "content": [{"type": "text", "text": "Read a PDF"},
                              {"type": "file", "uri": "data:application/pdf;base64,JVBERi0=", "mime": "application/pdf", "name": "report.pdf"}],
                  "metadata": {}},
        "time": {"created": T0 + 8, "completed": T0 + 9}}))]);
    let mut f = db.follower();
    drain(&mut f);
    assert!(tool(&f, "t:call_rd2").images.is_empty());
}

/// A prompt sent while a step runs waits in `session_inbox` (observed
/// 2.4.2): the live queue shows it until opencode admits it as a user
/// message with the same id at the step's end.
#[test]
fn held_messages_are_the_live_queue() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "long task", "files": [], "agents": [], "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "time": {"created": T0 + 7}}));
    let mut f = db.follower();
    drain(&mut f);
    assert!(f.projection().facts().queue.is_empty());
    db.hold("msg_u2", 8, "also check the tests");
    db.hold("msg_u3", 9, "and the docs");
    drain(&mut f);
    let queue: Vec<(String, Option<String>, Option<Delivery>)> =
        f.projection().facts().queue.iter().map(|q| (q.id.clone(), q.text.text.clone(), q.delivery.clone())).collect();
    let held = |id: &str, t: &str| (id.to_owned(), Some(t.to_owned()), Some(Delivery::Steer));
    assert_eq!(queue, [held("msg_u2", "also check the tests"), held("msg_u3", "and the docs")]);
    assert!(f.projection().item("u:msg_u2").is_none(), "held, not yet a message");
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "finish": "tool-calls",
        "time": {"created": T0 + 7, "completed": T0 + 10}}));
    db.admit("msg_u2", 11, "also check the tests");
    drain(&mut f);
    let queue: Vec<&str> = f.projection().facts().queue.iter().map(|q| q.id.as_str()).collect();
    assert_eq!(queue, ["msg_u3"]);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u2").body else { panic!() };
    assert_eq!(text(&u.blocks[0]), "also check the tests");
    db.admit("msg_u3", 12, "and the docs");
    drain(&mut f);
    assert!(f.projection().facts().queue.is_empty());
}

/// Only the user's inbox rows with a delivery Yahui understands are held
/// messages: a row of another `type` (none observed; invented here) or an
/// unknown `delivery` is not the user's message waiting. Before: both were
/// in the live queue, the unknown delivery drawn "At agent".
#[test]
fn only_the_users_inbox_rows_are_held_messages() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "long task", "files": [], "agents": [], "time": {"created": T0}}));
    db.msg("msg_a1", 7, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "time": {"created": T0 + 7}}));
    db.inbox("msg_x1", 8, "system", "steer", "Invented: a reminder for the model.");
    db.inbox("msg_x2", 9, "user", "someday", "Invented: a delivery not known.");
    db.hold("msg_u2", 10, "also check the tests");
    db.inbox("msg_u3", 11, "user", "queue", "and the docs");
    let mut f = db.follower();
    drain(&mut f);
    let queue: Vec<(&str, Option<Delivery>)> = f.projection().facts().queue.iter().map(|q| (q.id.as_str(), q.delivery.clone())).collect();
    assert_eq!(queue, [("msg_u2", Some(Delivery::Steer)), ("msg_u3", Some(Delivery::Queued))]);
}

/// An image pasted or mentioned with `@` (observed 2.4.2): the file's bytes
/// in `data`, where it came from in `source {type: "uri", uri}`, and the
/// placeholder the text carries in `mention`.
#[test]
fn image_files_as_recorded() {
    let db = Db::new();
    db.msg("msg_u1", 4, "user", json!({"text": "[Image 1] what color is it?", "files": [
        {"data": "iVBORw0KGgo=", "mime": "image/png", "source": {"type": "uri", "uri": "file:///Users/example/demo/red%20dot.png"},
         "name": "red dot.png", "mention": {"start": 0, "end": 9, "text": "[Image 1]"}},
        {"data": "IyBOb3Rlcwo=", "mime": "text/markdown", "source": {"type": "uri", "uri": "file:///Users/example/demo/notes.md"},
         "name": "notes.md", "mention": {"start": 30, "end": 39, "text": "@notes.md"}}],
        "agents": [], "time": {"created": T0}}));
    let mut f = db.follower();
    drain(&mut f);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u1").body else { panic!() };
    assert_eq!(u.blocks.len(), 3, "{:?}", u.blocks);
    assert_eq!(text(&u.blocks[0]), "[Image 1] what color is it?");
    match &u.blocks[1] {
        Block::Image(m) => {
            assert_eq!(
                (m.path.as_deref(), m.mime.as_deref(), m.name.as_deref()),
                (Some("/Users/example/demo/red dot.png"), Some("image/png"), Some("red dot.png"))
            );
            assert_eq!(m.content.as_ref().map(|c| c.size), Some(8), "the file's bytes");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&u.blocks[2], Block::Mention { path, .. } if path == "file:///Users/example/demo/notes.md"), "{:?}", u.blocks[2]);
}

/// An image file whose bytes the row holds carries the width and height
/// its header states: a prompt's `data`, a tool result's `data:` URL. One
/// named only by its file has none. Before: none had a size.
#[test]
fn image_files_carry_their_size() {
    let b64 = |w, h| base64::engine::general_purpose::STANDARD.encode(common::png(w, h));
    let db = Db::new();
    assistant_with(&db, &[("call_rd3", json!({"type": "tool", "id": "call_rd3", "name": "read",
        "state": {"status": "completed", "input": {"filePath": "/Users/example/demo/tall.png"},
                  "content": [{"type": "file", "uri": format!("data:image/png;base64,{}", b64(2, 3)), "mime": "image/png", "name": "tall.png"}],
                  "metadata": {}},
        "time": {"created": T0 + 8, "completed": T0 + 9}}))]);
    db.msg("msg_u1", 4, "user", json!({"text": "[Image 1] and the other", "files": [
        {"data": b64(6, 4), "mime": "image/png", "source": {"type": "uri", "uri": "file:///Users/example/demo/wide.png"},
         "name": "wide.png", "mention": {"start": 0, "end": 9, "text": "[Image 1]"}},
        {"uri": "file:///Users/example/demo/other.png", "mime": "image/png", "name": "other.png"}],
        "agents": [], "time": {"created": T0}}));
    let mut f = db.follower();
    drain(&mut f);
    let ItemBody::UserMessage(u) = &item(&f, "u:msg_u1").body else { panic!() };
    let sizes: Vec<_> = u.blocks.iter().filter_map(|b| match b {
        Block::Image(m) => Some((m.width, m.height)),
        _ => None,
    }).collect();
    assert_eq!(sizes, [(Some(6), Some(4)), (None, None)]);
    let t = tool(&f, "t:call_rd3");
    assert_eq!(t.images.iter().map(|i| (i.width, i.height)).collect::<Vec<_>>(), [(Some(2), Some(3))]);
}

/// The skill tool as written (observed 2.4.2): `input {id}`, the loaded
/// text in `content`, `metadata {name, directory, truncated}`; a built-in
/// skill's `metadata.name` differs from the `id` the model asked for.
#[test]
fn a_skill_as_recorded() {
    let db = Db::new();
    assistant_with(&db, &[("call_sk1", json!({"type": "tool", "id": "call_sk1", "name": "skill",
        "state": {"status": "completed", "input": {"id": "release-notes"},
                  "content": [{"type": "text", "text": "<skill_content name=\"release-notes\">\ninvented skill text\n<skill_files>\n</skill_files>\n</skill_content>"}],
                  "metadata": {"name": "Release notes", "directory": "/Users/example/demo/.opencode/skills/release-notes", "truncated": false}},
        "time": {"created": T0 + 8, "completed": T0 + 9}}))]);
    let mut f = db.follower();
    drain(&mut f);
    let t = tool(&f, "t:call_sk1");
    assert_eq!(serde_json::to_value(&t.display).unwrap(), json!({"type": "skill", "name": "release-notes"}));
    assert_eq!(t.summary.as_deref(), Some("release-notes"));
}

/// A finished sub-agent's `task` call, its result in `content` wrapped in
/// `<task_result>` … `</task_result>` as the Test Run recording (2.4.2
/// rows) has it: the task's summary is the text inside. A line before the
/// wrapper is left out with it; a result without the wrapper is whole.
#[test]
fn a_sub_agents_summary_is_its_result_without_the_wrapper() {
    let task = |call: &str, text: &str| {
        json!({"type": "tool", "id": call, "name": "task",
            "state": {"status": "completed", "input": {"description": "Find the docs", "prompt": "List the docs that describe the output.", "subagent_type": "explore"},
                      "content": [{"type": "text", "text": text}],
                      "metadata": {"model": {"providerID": "prov", "modelID": "model-s"}}},
            "time": {"created": T0 + 8, "ran": T0 + 8, "completed": T0 + 9}})
    };
    let db = Db::new();
    assistant_with(&db, &[
        ("call_t1", task("call_t1", "<task_result>\nREADME.md:31 and docs/usage.md:12 describe only the text output.\n</task_result>")),
        ("call_t2", task("call_t2", "task_id: ses_child2\n\n<task_result>\nNo docs describe it.\n</task_result>")),
        ("call_t3", task("call_t3", "Nothing found.")),
    ]);
    let mut f = db.follower();
    drain(&mut f);
    let summary = |call: &str| f.projection().facts().tasks.get(call).and_then(|t| t.summary.as_ref()).and_then(|b| b.text.clone());
    assert_eq!(summary("call_t1").as_deref(), Some("README.md:31 and docs/usage.md:12 describe only the text output."));
    assert_eq!(summary("call_t2").as_deref(), Some("No docs describe it."));
    assert_eq!(summary("call_t3").as_deref(), Some("Nothing found."));
}
