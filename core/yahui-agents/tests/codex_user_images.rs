//! Codex user images: the user message names each image by its path; the
//! hidden user `response_item` message written just before it holds the
//! copies the model got (`input_image`, a `data:` URL each, in the same
//! order), and their headers give the path images their size.
//!
//! The shapes are as observed in test sessions. Paginated (Codex 0.150,
//! 0.165 and 0.177, `codex exec` with three images; two image paths pasted
//! in the 0.177 TUI): for each image an opening `input_text`, the `input_image`, a
//! closing `input_text`; the prompt last; then the `UserMessage` item with the
//! `local_image` paths in the same order, the text last. Legacy (Codex 0.140,
//! `codex exec`, no line numbers): the same response item, then `event_msg
//! user_message` with the paths in `local_images`, in the same order. Ids,
//! text, paths and numbers are invented; the PNGs are made here.

mod common;

use base64::Engine as _;
use serde_json::{json, Value};
use yahui_agents::{codex, read_all, Follower};
use yahui_protocol::agent::*;

const THREAD: &str = "0199c0c0-0000-7000-8000-0000000000d1";
const TURN: &str = "0199c0c0-0000-7000-8000-0000000000d2";
const A: &str = "/Users/example/proj/shots/wide.png";
const B: &str = "/Users/example/proj/shots/tall.png";
const C: &str = "/Users/example/proj/shots/third.png";

fn data_url(width: u32, height: u32) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(common::png(width, height)))
}

/// A record of a paginated rollout (numbered lines) or, without `ordinal`,
/// of a legacy one.
fn rec(ordinal: Option<u64>, t: &str, payload: Value) -> Value {
    let mut r = json!({"timestamp": "2026-01-02T03:00:00.000Z", "type": t, "payload": payload});
    if let Some(o) = ordinal {
        r["ordinal"] = json!(o);
    }
    r
}

fn meta(paginated: bool) -> Value {
    let mut p = json!({"session_id": THREAD, "id": THREAD, "timestamp": "2026-01-02T03:00:00.000Z", "cwd": "/Users/example/proj",
        "originator": "codex_exec", "cli_version": "0.140.0", "source": "exec", "model_provider": "provider"});
    if paginated {
        (p["cli_version"], p["history_mode"]) = (json!("0.177.0"), json!("paginated"));
    }
    p
}

/// A user `response_item` message: for each image (a `data:` URL, or
/// `None` for one Codex sends by file id) the wrapper Codex writes around
/// it, then `text`.
fn model_input(images: &[(&str, Option<String>)], text: &str) -> Value {
    let mut content = Vec::new();
    let mut kinds = Vec::new();
    for (k, (path, url)) in images.iter().enumerate() {
        content.push(json!({"type": "input_text", "text": format!("<image name=[Image #{}] path=\"{path}\">", k + 1)}));
        content.push(match url {
            Some(u) => json!({"type": "input_image", "image_url": u, "detail": "original"}),
            None => json!({"type": "input_image", "file_id": format!("file-{k}"), "detail": "original"}),
        });
        content.push(json!({"type": "input_text", "text": "</image>"}));
        kinds.extend(["user.text", "user.image", "user.text"]);
    }
    content.push(json!({"type": "input_text", "text": text}));
    kinds.push("user.text");
    json!({"type": "message", "id": "msg_input", "role": "user", "content": content,
           "internal_chat_message_metadata_passthrough": {"turn_id": TURN, "content_item_kinds": kinds}})
}

/// A context message Codex writes as a user message (no images).
fn context() -> Value {
    json!({"type": "message", "id": "msg_ctx", "role": "user",
           "content": [{"type": "input_text", "text": "<environment_context>\n  <cwd>/Users/example/proj</cwd>\n</environment_context>"}],
           "internal_chat_message_metadata_passthrough": {"turn_id": TURN, "content_item_kinds": ["environments.environment_context"]}})
}

/// The paginated user message: its `local_image` paths, then the text.
fn user_item(id: &str, paths: &[&str], text: &str) -> Value {
    let mut content: Vec<Value> = paths.iter().map(|p| json!({"type": "local_image", "path": p})).collect();
    content.push(json!({"type": "text", "text": text, "text_elements": []}));
    json!({"type": "item_completed", "thread_id": THREAD, "turn_id": TURN,
           "item": {"type": "UserMessage", "id": id, "content": content}, "started_at_ms": 1_767_323_000_000u64, "completed_at_ms": 1_767_323_000_000u64})
}

fn started(turn: &str) -> Value {
    json!({"type": "task_started", "turn_id": turn, "started_at": 1_767_323_000, "model_context_window": 258_400})
}

fn complete(turn: &str) -> Value {
    json!({"type": "task_complete", "turn_id": turn, "last_agent_message": "ok", "duration_ms": 900})
}

fn read(recs: &[Value]) -> Follower {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    std::fs::write(&path, recs.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
    f
}

/// Each user message in order: its text, and each image's (path, width, height).
fn user_messages(f: &Follower) -> Vec<(Option<String>, Vec<(String, Option<u32>, Option<u32>)>)> {
    f.projection()
        .items_in_order()
        .into_iter()
        .filter_map(|it| match &it.body {
            ItemBody::UserMessage(m) => {
                let text = m.blocks.iter().find_map(|b| match b {
                    Block::Text { body } => body.text.clone(),
                    _ => None,
                });
                let images = m
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::Image(i) => Some((i.path.clone().unwrap_or_default(), i.width, i.height)),
                        _ => None,
                    })
                    .collect();
                Some((text, images))
            }
            _ => None,
        })
        .collect()
}

fn sized(path: &str, w: u32, h: u32) -> (String, Option<u32>, Option<u32>) {
    (path.to_owned(), Some(w), Some(h))
}

fn no_size(path: &str) -> (String, Option<u32>, Option<u32>) {
    (path.to_owned(), None, None)
}

/// Paginated (the observed order): the model input, then the `UserMessage`
/// item; its two path images take the sizes of the two copies, in order.
/// Before: neither image had a size.
#[test]
fn paginated_user_images_take_the_size_of_the_model_input_before_them() {
    let p = |o| Some(o);
    let f = read(&[
        rec(p(0), "session_meta", meta(true)),
        rec(p(1), "event_msg", started(TURN)),
        rec(p(2), "response_item", context()),
        rec(p(3), "response_item", model_input(&[(A, Some(data_url(300, 120))), (B, Some(data_url(90, 400)))], "what are these")),
        rec(p(4), "event_msg", user_item("um-1", &[A, B], "what are these")),
        rec(p(5), "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some("what are these".into()), vec![sized(A, 300, 120), sized(B, 90, 400)])]);
}

/// The TUI (observed shape): an image pasted into the composer (a file
/// path pasted, as when a file is dropped on the terminal) is copied to a
/// temporary file, which the records name; the text holds a placeholder for
/// each image. Same order, same pairing.
#[test]
fn images_pasted_in_the_tui_take_the_size_of_the_model_input_before_them() {
    let p = |o| Some(o);
    let a = "/Users/example/tmp/codex-clipboard-a1.png";
    let b = "/Users/example/tmp/codex-clipboard-b2.png";
    let text = "[Image #1] [Image #2] what are these";
    let mut item = user_item("um-1", &[a, b], text);
    item["item"]["client_id"] = json!("0199c0c0-0000-7000-8000-0000000000d4");
    item["item"]["content"][2]["text_elements"] = json!([
        {"byte_range": {"start": 0, "end": 10}, "placeholder": "[Image #1]"},
        {"byte_range": {"start": 11, "end": 21}, "placeholder": "[Image #2]"}]);
    let mut meta = meta(true);
    (meta["originator"], meta["source"]) = (json!("codex-tui"), json!("cli"));
    let f = read(&[
        rec(p(0), "session_meta", meta),
        rec(p(1), "event_msg", started(TURN)),
        rec(p(2), "response_item", context()),
        rec(p(3), "response_item", model_input(&[(a, Some(data_url(300, 120))), (b, Some(data_url(90, 400)))], text)),
        rec(p(4), "event_msg", item),
        rec(p(5), "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some(text.into()), vec![sized(a, 300, 120), sized(b, 90, 400)])]);
}

/// Legacy rollouts: the same model input, then `event_msg user_message`
/// with `local_images`. Before: neither image had a size.
#[test]
fn legacy_user_images_take_the_size_of_the_model_input_before_them() {
    let f = read(&[
        rec(None, "session_meta", meta(false)),
        rec(None, "event_msg", started(TURN)),
        rec(None, "response_item", model_input(&[(A, Some(data_url(300, 120))), (B, Some(data_url(90, 400)))], "what are these")),
        rec(None, "event_msg", json!({"type": "user_message", "message": "what are these", "images": [], "local_images": [A, B], "text_elements": []})),
        rec(None, "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some("what are these".into()), vec![sized(A, 300, 120), sized(B, 90, 400)])]);
}

/// A copy whose header does not read (one sent by file id) leaves its own
/// image without a size; the others keep theirs.
#[test]
fn an_image_whose_copy_states_no_size_has_none() {
    let p = |o| Some(o);
    let f = read(&[
        rec(p(0), "session_meta", meta(true)),
        rec(p(1), "event_msg", started(TURN)),
        rec(p(2), "response_item", model_input(&[(A, None), (B, Some(data_url(90, 400)))], "and these")),
        rec(p(3), "event_msg", user_item("um-1", &[A, B], "and these")),
        rec(p(4), "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some("and these".into()), vec![no_size(A), sized(B, 90, 400)])]);
}

/// Two copies and three path images (an image Codex could not read, or one
/// the message holds by URL): which copy is which is not known, so no image
/// gets a size, in either shape.
#[test]
fn counts_that_differ_give_no_size() {
    let p = |o| Some(o);
    let input = model_input(&[(A, Some(data_url(300, 120))), (B, Some(data_url(90, 400)))], "three");
    let f = read(&[
        rec(p(0), "session_meta", meta(true)),
        rec(p(1), "event_msg", started(TURN)),
        rec(p(2), "response_item", input.clone()),
        rec(p(3), "event_msg", user_item("um-1", &[A, B, C], "three")),
        rec(p(4), "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some("three".into()), vec![no_size(A), no_size(B), no_size(C)])]);

    let f = read(&[
        rec(None, "session_meta", meta(false)),
        rec(None, "event_msg", started(TURN)),
        rec(None, "response_item", input),
        rec(None, "event_msg", json!({"type": "user_message", "message": "three", "images": [], "local_images": [A, B, C], "text_elements": []})),
        rec(None, "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some("three".into()), vec![no_size(A), no_size(B), no_size(C)])]);
}

/// A user response item without images between the copies and the message
/// (a context message): the copies are not the message's, no size.
#[test]
fn a_context_message_between_clears_the_sizes() {
    let p = |o| Some(o);
    let f = read(&[
        rec(p(0), "session_meta", meta(true)),
        rec(p(1), "event_msg", started(TURN)),
        rec(p(2), "response_item", model_input(&[(A, Some(data_url(300, 120))), (B, Some(data_url(90, 400)))], "what are these")),
        rec(p(3), "response_item", context()),
        rec(p(4), "event_msg", user_item("um-1", &[A, B], "what are these")),
        rec(p(5), "event_msg", complete(TURN)),
    ]);
    assert_eq!(user_messages(&f), vec![(Some("what are these".into()), vec![no_size(A), no_size(B)])]);
}

/// The sizes go to one message only: the next user message, without a
/// model input of its own, gets none, although its count is the same.
#[test]
fn the_sizes_are_not_carried_to_the_next_message() {
    let p = |o| Some(o);
    let turn2 = "0199c0c0-0000-7000-8000-0000000000d3";
    let f = read(&[
        rec(p(0), "session_meta", meta(true)),
        rec(p(1), "event_msg", started(TURN)),
        rec(p(2), "response_item", model_input(&[(A, Some(data_url(300, 120))), (B, Some(data_url(90, 400)))], "first")),
        rec(p(3), "event_msg", user_item("um-1", &[A, B], "first")),
        rec(p(4), "event_msg", complete(TURN)),
        rec(p(5), "event_msg", started(turn2)),
        rec(p(6), "event_msg", user_item("um-2", &[B, A], "second")),
        rec(p(7), "event_msg", complete(turn2)),
    ]);
    assert_eq!(
        user_messages(&f),
        vec![
            (Some("first".into()), vec![sized(A, 300, 120), sized(B, 90, 400)]),
            (Some("second".into()), vec![no_size(B), no_size(A)]),
        ]
    );
}
