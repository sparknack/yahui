//! Images in records. CONSTRUCTED fixtures in the documented shapes of
//! Claude Code (an `image` block with a base64 `source`), pi
//! (`{type: "image", data, mimeType}`) and Codex
//! (`image_generation_call.result`); the images are invented (a 1×1 PNG,
//! a PNG signature followed by zero bytes, PNGs made in the test).

mod common;

use base64::Engine as _;
use serde_json::{json, Value};
use yahui_agents::{claude, codex, pi, read_all, Follower};
use yahui_protocol::agent::*;

/// A 1×1 PNG (70 bytes).
const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn claude_prompt(uuid: &str, content: Value) -> Value {
    json!({"type": "user", "uuid": uuid, "parentUuid": null, "isSidechain": false, "sessionId": "s1",
           "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w", "userType": "external",
           "origin": {"kind": "human"}, "message": {"role": "user", "content": content}})
}

fn claude_image(data: Value) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}})
}

fn blocks<'a>(f: &'a Follower, id: &str) -> &'a [Block] {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::UserMessage(m) => &m.blocks,
        other => panic!("{id} is {}", other.kind()),
    }
}

fn read_whole(f: &mut Follower, c: &ContentRef) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let (chunk, size) = f.read_content(c.id.as_str(), &c.version, out.len() as u64, CHUNK_MAX_BYTES).unwrap();
        assert_eq!(size, c.size, "the bytes read are the size the item states");
        assert!(chunk.len() as u64 <= CHUNK_MAX_BYTES);
        if chunk.is_empty() {
            return out;
        }
        out.extend_from_slice(&chunk);
    }
}

#[test]
fn user_image_reads_back_its_bytes_and_a_huge_one_travels_by_reference() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s1.jsonl");
    let small = base64::engine::general_purpose::STANDARD.decode(PNG_1X1).unwrap();
    let mut huge = small[..8].to_vec();
    huge.resize(3 * 1024 * 1024, 0);
    std::fs::write(
        &path,
        lines(&[
            claude_prompt("u1", json!([{"type": "text", "text": "what is this"}, claude_image(json!(PNG_1X1))])),
            claude_prompt("u2", json!([claude_image(json!(b64(&huge)))])),
        ]),
    )
    .unwrap();
    let mut f = read_all(&path, claude::factory).unwrap();
    assert!(f.stats().balanced(), "{:?}", f.stats());

    let Block::Image(img) = &blocks(&f, "u:u1")[1] else { panic!("an image block") };
    let c = img.content.clone().expect("a content reference");
    assert_eq!((c.size, img.mime.as_deref()), (70, Some("image/png")));
    assert_eq!(read_whole(&mut f, &c), small);

    // Three megabytes: a reference like any image, read in chunks; the item
    // itself stays small.
    let Block::Image(img) = &blocks(&f, "u:u2")[0] else { panic!("an image block") };
    let c = img.content.clone().expect("a content reference");
    assert_eq!(c.size, huge.len() as u64);
    assert!(serde_json::to_vec(f.projection().item("u:u2").unwrap()).unwrap().len() < 1024);
    assert_eq!(read_whole(&mut f, &c), huge);
}

/// A user's image carries the width and height its header states (neither
/// record states them): Claude Code's `image` block and pi's. One whose
/// header does not read has neither. Before: no image had a size.
#[test]
fn user_images_carry_the_size_their_header_states() {
    let dir = tempfile::tempdir().unwrap();
    let mut headless = b"\x89PNG\r\n\x1a\n".to_vec();
    headless.resize(64, 0);

    let path = dir.path().join("s1.jsonl");
    std::fs::write(
        &path,
        lines(&[claude_prompt(
            "u1",
            json!([{"type": "text", "text": "two shots"}, claude_image(json!(b64(&common::png(3, 2)))), claude_image(json!(b64(&headless)))]),
        )]),
    )
    .unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    let b = blocks(&f, "u:u1");
    assert!(matches!(&b[1], Block::Image(m) if (m.width, m.height) == (Some(3), Some(2)) && m.content.is_some()), "{:?}", b[1]);
    assert!(matches!(&b[2], Block::Image(m) if (m.width, m.height) == (None, None) && m.content.is_some()), "{:?}", b[2]);

    let path = dir.path().join("2026-01-01T00-00-00-000Z_abc.jsonl");
    std::fs::write(
        &path,
        lines(&[
            json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"}),
            json!({"type": "message", "id": "m1", "parentId": null, "timestamp": "2026-01-01T00:00:00.000Z",
                   "message": {"role": "user", "timestamp": 1, "content": [
                       {"type": "text", "text": "and this"},
                       {"type": "image", "data": b64(&common::png(2, 5)), "mimeType": "image/png"}]}}),
        ]),
    )
    .unwrap();
    let f = read_all(&path, pi::factory).unwrap();
    let b = blocks(&f, "u:m1");
    assert!(matches!(&b[1], Block::Image(m) if (m.width, m.height) == (Some(2), Some(5))), "{b:?}");
}

/// Image data that does not decode keeps its block (type known, nothing to
/// read) and the rest of the item; it never stops the reader.
#[test]
fn malformed_image_data_keeps_the_item() {
    let dir = tempfile::tempdir().unwrap();

    let path = dir.path().join("s1.jsonl");
    std::fs::write(
        &path,
        lines(&[claude_prompt(
            "u1",
            json!([
                {"type": "text", "text": "look"},
                claude_image(json!("A=")),
                claude_image(json!("not base64!!")),
                claude_image(json!("")),
                claude_image(json!(42)),
                claude_image(json!(PNG_1X1)),
            ]),
        )]),
    )
    .unwrap();
    let f = read_all(&path, claude::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
    let b = blocks(&f, "u:u1");
    assert_eq!(b.len(), 6);
    assert!(matches!(&b[0], Block::Text { body } if body.text.as_deref() == Some("look")));
    for (i, img) in b[1..5].iter().enumerate() {
        assert!(matches!(img, Block::Image(MediaBlock { content: None, mime: Some(m), .. }) if m == "image/png"), "block {}: {img:?}", i + 1);
    }
    assert!(matches!(&b[5], Block::Image(MediaBlock { content: Some(c), .. }) if c.size == 70));

    let path = dir.path().join("2026-01-01T00-00-00-000Z_abc.jsonl");
    std::fs::write(
        &path,
        lines(&[
            json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"}),
            json!({"type": "message", "id": "m1", "parentId": null, "timestamp": "2026-01-01T00:00:00.000Z",
                   "message": {"role": "user", "timestamp": 1, "content": [
                       {"type": "text", "text": "and this"},
                       {"type": "image", "data": "==", "mimeType": "image/jpeg"}]}}),
        ]),
    )
    .unwrap();
    let f = read_all(&path, pi::factory).unwrap();
    assert!(f.stats().balanced(), "{:?}", f.stats());
    let b = blocks(&f, "u:m1");
    assert!(matches!(&b[1], Block::Image(MediaBlock { content: None, mime: Some(m), .. }) if m == "image/jpeg"), "{b:?}");

    let path = dir.path().join("rollout.jsonl");
    let ts = "2026-01-01T00:00:00.000Z";
    std::fs::write(
        &path,
        lines(&[
            json!({"timestamp": ts, "type": "session_meta", "payload": {"id": "0199a0a0-0000-7000-8000-000000000001", "timestamp": ts, "cwd": "/w", "cli_version": "0.1.0", "source": "cli"}}),
            json!({"timestamp": ts, "type": "response_item", "payload": {"type": "image_generation_call", "id": "ig1", "status": "completed", "revised_prompt": "a cat", "result": "A="}}),
        ]),
    )
    .unwrap();
    let f = read_all(&path, codex::factory).unwrap();
    let Some(Item { body: ItemBody::ToolCall(t), .. }) = f.projection().item("t:ig1") else { panic!("the generation's row") };
    assert_eq!((t.state.clone(), t.output.clone()), (ToolState::Succeeded, None));
}
