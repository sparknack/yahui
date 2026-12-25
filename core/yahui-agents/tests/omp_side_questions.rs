//! omp's side questions (19.8.12, the shapes observed in a test session,
//! written here by hand in our own words). While an ask form waits, a
//! message typed under it is answered beside the turn: the session record
//! gets one `model_usage` line with `purpose: "btw"` holding only the reply
//! (`completion.reply`, no prompt; `parentId` the entry it continues,
//! `stopReason: stop`, usage), and the question is in a side file
//! `<session>/btw-history/entry-<16 hex>.json` (`question`, `answer`,
//! `status: "complete"`, `createdAt` and `updatedAt` in ms, `id`, `leafId` =
//! the line's `parentId`). The form and the turn stay as they were.
//!
//! Before: the line counted its usage and drew nothing.

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use yahui_agents::{pi, Follower, Update};
use yahui_protocol::agent::*;

fn append(path: &Path, recs: &[Value]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    for r in recs {
        writeln!(f, "{r}").unwrap();
    }
}

fn drain(f: &mut Follower) {
    while !matches!(f.poll().unwrap(), Update::Nothing) {}
}

fn entry(t: &str, id: &str, parent: Option<&str>, at: &str, extra: Value) -> Value {
    let mut v = json!({"type": t, "id": id, "parentId": parent, "timestamp": at});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

struct Session {
    _dir: tempfile::TempDir,
    path: PathBuf,
    side: PathBuf,
}

/// A session with a prompt and an answer that opened an ask form (the
/// call still running).
fn session() -> Session {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent/sessions/-Users-example-demo/2026-01-01T00-00-00-000Z_abc.jsonl");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let side = path.with_extension("").join("btw-history");
    append(&path, &[
        json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/Users/example/demo"}),
        entry("message", "u1", None, "2026-01-01T00:00:01.000Z", json!({"message": {"role": "user", "content": "Tidy the cache.", "timestamp": 1}})),
        entry("message", "a1", Some("u1"), "2026-01-01T00:00:02.000Z", json!({"message": {"role": "assistant", "content": [
            {"type": "text", "text": "One choice first."},
            {"type": "toolCall", "id": "call1", "name": "ask", "arguments": {"question": "Keep the old keys?"}}],
            "usage": {"input": 1000, "output": 50, "totalTokens": 1050}, "stopReason": "toolUse", "timestamp": 2}})),
        // A side model's title: usage only, no item.
        entry("model_usage", "t1", Some("a1"), "2026-01-01T00:00:03.000Z", json!({"purpose": "title", "completion": {"reply": "Cache tidy"}, "stopReason": "stop", "usage": {"input": 30, "output": 4, "totalTokens": 34}})),
    ]);
    Session { _dir: dir, path, side }
}

fn btw_line() -> Value {
    entry("model_usage", "b1", Some("t1"), "2026-01-01T00:00:20.000Z", json!({"purpose": "btw",
        "completion": {"reply": "The keys live in `cache.go`."}, "stopReason": "stop",
        "usage": {"input": 200, "output": 20, "totalTokens": 220}}))
}

fn side_file(s: &Session, status: &str) -> PathBuf {
    std::fs::create_dir_all(&s.side).unwrap();
    let p = s.side.join("entry-0123456789abcdef.json");
    std::fs::write(&p, json!({"question": "Where do the keys live?", "answer": "The keys live in `cache.go`.", "status": status,
        "createdAt": 1767225615000i64, "updatedAt": 1767225620000i64, "id": "0123456789abcdef", "leafId": "t1"}).to_string()).unwrap();
    std::fs::write(s.side.join("entry-0123456789abcdef.json.lock"), "").unwrap();
    p
}

fn side_question(f: &Follower) -> (Item, SideQuestion) {
    let it = f.projection().item("btw:b1").expect("the side question item").clone();
    let ItemBody::SideQuestion(q) = it.body.clone() else { panic!("{} is not a side question", it.kind()) };
    (it, q)
}

fn text(b: &Option<Body>) -> Option<&str> {
    b.as_ref().and_then(|b| b.text.as_deref())
}

/// With its side file: the question, the answer and when it was asked, in
/// no turn, after the entry it continues; the turn, the open ask call and
/// the usage stay as they were, the usage counted in the session's totals.
#[test]
fn a_side_question_with_its_file_is_an_item_in_no_turn() {
    let s = session();
    side_file(&s, "complete");
    append(&s.path, &[btw_line()]);
    let mut f = Follower::new(&s.path, pi::factory);
    drain(&mut f);
    let (it, q) = side_question(&f);
    assert!(it.turn_id.is_none(), "in no turn");
    assert_eq!(q.state, SideQuestionState::Completed);
    assert_eq!(text(&q.question), Some("Where do the keys live?"));
    assert_eq!(text(&q.answer), Some("The keys live in `cache.go`."));
    assert_eq!(q.asked_at.as_deref(), Some("2026-01-01T00:00:15Z"));
    assert_eq!(it.created_at.as_deref(), Some("2026-01-01T00:00:20.000Z"));
    let p = f.projection();
    assert!(p.position_of("t:call1").unwrap() < p.position_of("btw:b1").unwrap());
    // The title line is no item.
    assert_eq!(p.items_in_order().iter().filter(|i| i.kind() == "side_question").count(), 1);
    let turn = p.turns_in_order()[0];
    assert_eq!(turn.state, TurnState::Running);
    assert!(!p.turn_item_ids(&turn.id).iter().any(|i| i.as_str() == "btw:b1"));
    let ItemBody::ToolCall(call) = &p.item("t:call1").unwrap().body else { panic!() };
    assert_eq!(call.state, ToolState::Running, "the form still waits");
    assert_eq!(turn.usage.as_ref().and_then(|u| u.input_tokens), Some(1000), "not the turn's usage");
    assert_eq!(p.info().usage.as_ref().and_then(|u| u.input_tokens), Some(1230), "the session's totals count it");

    // The turn goes on after it: the answer to the form, then the reply.
    append(&s.path, &[
        entry("message", "r1", Some("b1"), "2026-01-01T00:00:30.000Z", json!({"message": {"role": "toolResult", "toolCallId": "call1", "toolName": "ask", "content": [{"type": "text", "text": "Yes"}], "timestamp": 3}})),
        entry("message", "a2", Some("r1"), "2026-01-01T00:00:31.000Z", json!({"message": {"role": "assistant", "content": [{"type": "text", "text": "Kept them."}], "stopReason": "stop", "timestamp": 4}})),
    ]);
    drain(&mut f);
    let p = f.projection();
    let order: Vec<&str> = p.items_in_order().iter().map(|i| i.id.as_str()).collect();
    assert_eq!(order, ["u:u1", "t:call1", "m:a1", "btw:b1", "m:a2"]);
    assert_eq!(p.turns_in_order()[0].state, TurnState::Ended);
    assert!(p.item("btw:b1").unwrap().turn_id.is_none());
}

/// No side file (or one that cannot be read): the answer alone, no
/// question, never an error or a gap.
#[test]
fn a_side_question_without_its_file_has_the_answer_only() {
    for unreadable in [false, true] {
        let s = session();
        if unreadable {
            std::fs::create_dir_all(&s.side).unwrap();
            std::fs::write(s.side.join("entry-0123456789abcdef.json"), "{\"question\": \"Where").unwrap();
        }
        append(&s.path, &[btw_line()]);
        let mut f = Follower::new(&s.path, pi::factory);
        drain(&mut f);
        let (_, q) = side_question(&f);
        assert_eq!(q.state, SideQuestionState::Completed);
        assert_eq!(q.question, None);
        assert_eq!(q.asked_at, None);
        assert_eq!(text(&q.answer), Some("The keys live in `cache.go`."));
        assert!(!f.projection().items_in_order().iter().any(|i| matches!(i.kind(), "gap" | "unsupported")));
    }
}

/// Following the session: the item appears when the line is read; a side
/// file written after the line completes it at the next read (nothing new
/// in the record needed); a status other than `complete` is `unknown` until
/// the file is rewritten as `complete`.
#[test]
fn a_side_file_written_after_the_line_completes_the_item() {
    let s = session();
    let mut f = Follower::new(&s.path, pi::factory);
    drain(&mut f);
    append(&s.path, &[btw_line()]);
    drain(&mut f);
    let (first, q) = side_question(&f);
    assert_eq!(q.question, None);

    let p = side_file(&s, "pending");
    drain(&mut f);
    let (second, q) = side_question(&f);
    assert_eq!(text(&q.question), Some("Where do the keys live?"));
    assert_eq!(q.state, SideQuestionState::Indeterminate);
    assert_ne!(first.revision, second.revision, "revised in place");
    assert_eq!(first.position, second.position);

    // Rewritten in place (the folder unchanged), with a later time.
    side_file(&s, "complete");
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    drain(&mut f);
    assert_eq!(side_question(&f).1.state, SideQuestionState::Completed);
}
