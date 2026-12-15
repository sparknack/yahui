//! Images in tool results (`ToolCall.images`). CONSTRUCTED records in the
//! shapes measured on real session files (structure only); the images are
//! invented (a 1×1 PNG, and a PNG signature followed by zero bytes to
//! 3 MiB, PNGs made in the test), the texts and ids placeholders.

mod common;

use base64::Engine as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use yahui_agents::{claude, codex, pi, read_all, Follower};
use yahui_protocol::agent::*;

/// A 1×1 PNG (70 bytes).
const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const MIB3: u64 = 3 * 1024 * 1024;

fn png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(PNG_1X1).unwrap()
}

/// Three megabytes: a reference like any image, read in chunks.
fn huge() -> Vec<u8> {
    let mut b = png()[..8].to_vec();
    b.resize(MIB3 as usize, 0);
    b
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn write(dir: &Path, name: &str, recs: &[Value]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, recs.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    path
}

fn tool<'a>(f: &'a Follower, id: &str) -> &'a ToolCall {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::ToolCall(t) => t,
        other => panic!("{id} is {}", other.kind()),
    }
}

fn text(t: &ToolCall) -> Option<&str> {
    t.output.as_ref().and_then(|b| b.text.as_deref())
}

fn read_whole(f: &mut Follower, c: &ContentRef) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let (chunk, size) = f.read_content(c.id.as_str(), &c.version, out.len() as u64, CHUNK_MAX_BYTES).unwrap();
        assert_eq!(size, c.size, "the bytes read are the size the item states");
        if chunk.is_empty() {
            return out;
        }
        out.extend_from_slice(&chunk);
    }
}

/// The item stays small whatever the size of its images.
fn small_item(f: &Follower, id: &str) {
    let n = serde_json::to_vec(f.projection().item(id).unwrap()).unwrap().len();
    assert!(n < 2048, "{id} is {n} bytes");
}

// ---------------------------------------------------------------------
// Claude Code

fn cc(uuid: &str, parent: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "sessionId": "s1",
                       "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w", "version": "2.1.0", "userType": "external"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn cc_call(uuid: &str, parent: &str, id: &str, name: &str, input: Value) -> Value {
    cc(uuid, Some(parent), json!({"type": "assistant", "message": {"id": format!("m-{uuid}"), "model": "model-x", "role": "assistant",
        "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}))
}

fn cc_result(uuid: &str, parent: &str, id: &str, content: Value, tur: Value) -> Value {
    cc(uuid, Some(parent), json!({"type": "user", "sourceToolAssistantUUID": parent,
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]}, "toolUseResult": tur}))
}

fn cc_image(media_type: &str, data: Value) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}})
}

/// A `Read` of an image (measured: one `image` block, `toolUseResult.file`
/// with `dimensions`), and a tool whose result is text and images (any tool
/// result's content image blocks).
#[test]
fn claude_code_tool_result_images() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        "s1.jsonl",
        &[
            cc("u1", None, json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": "look at the dot"}})),
            cc_call("a1", "u1", "toolu_r", "Read", json!({"file_path": "/w/dot.png"})),
            cc_result("r1", "a1", "toolu_r", json!([cc_image("image/png", json!(PNG_1X1))]),
                json!({"type": "image", "file": {"base64": PNG_1X1, "type": "image/png", "originalSize": 70,
                       "dimensions": {"originalWidth": 2, "originalHeight": 2, "displayWidth": 1, "displayHeight": 1}}})),
            cc_call("a2", "r1", "toolu_m", "mcp__shots__capture", json!({})),
            cc_result("r2", "a2", "toolu_m", json!([
                {"type": "text", "text": "Captured two windows"},
                cc_image("image/png", json!(b64(&huge()))),
                cc_image("image/png", json!("A=")),
                {"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}},
                {"type": "text", "text": "done"},
            ]), json!([{"type": "text", "text": "Captured two windows"}])),
        ],
    );
    let mut f = read_all(&path, claude::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());

    let t = tool(&f, "t:toolu_r").clone();
    assert_eq!(t.state, ToolState::Succeeded);
    assert_eq!(t.output, None, "the result holds no text");
    assert_eq!(t.images.len(), 1);
    let img = &t.images[0];
    let c = img.content.clone().expect("a content reference");
    assert_eq!((c.size, img.mime.as_deref()), (70, Some("image/png")));
    // The display size: the bytes the result holds.
    assert_eq!((img.width, img.height), (Some(1), Some(1)));
    assert_eq!(read_whole(&mut f, &c), png());

    let t = tool(&f, "t:toolu_m").clone();
    assert_eq!(text(&t), Some("Captured two windows\ndone"), "the output keeps the text");
    assert_eq!(t.images.len(), 3);
    let c = t.images[0].content.clone().expect("a content reference");
    assert_eq!(c.size, MIB3);
    assert_eq!(read_whole(&mut f, &c), huge());
    assert!(matches!(&t.images[1], MediaBlock { content: None, mime: Some(m), .. } if m == "image/png"), "malformed: {:?}", t.images[1]);
    assert!(matches!(&t.images[2], MediaBlock { content: None, mime: None, path: None, .. }), "no data: {:?}", t.images[2]);
    assert!(t.images.iter().all(|i| i.width.is_none()), "no header that states a size");
    small_item(&f, "t:toolu_m");
}

/// A tool result's image carries the width and height its header states;
/// a `Read` whose record states the size keeps the record's (here unlike
/// the header's, to show which is taken). Before: only the `Read` had one.
#[test]
fn claude_code_tool_result_images_carry_their_size() {
    let dir = tempfile::tempdir().unwrap();
    let shot = b64(&common::png(4, 3));
    let path = write(
        dir.path(),
        "s1.jsonl",
        &[
            cc("u1", None, json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": "capture it"}})),
            cc_call("a1", "u1", "toolu_m", "mcp__shots__capture", json!({})),
            cc_result("r1", "a1", "toolu_m", json!([{"type": "text", "text": "Captured"}, cc_image("image/png", json!(shot))]), json!([{"type": "text", "text": "Captured"}])),
            cc_call("a2", "r1", "toolu_r", "Read", json!({"file_path": "/w/shot.png"})),
            cc_result("r2", "a2", "toolu_r", json!([cc_image("image/png", json!(shot))]),
                json!({"type": "image", "file": {"base64": shot, "type": "image/png", "originalSize": 90,
                       "dimensions": {"originalWidth": 8, "originalHeight": 6, "displayWidth": 8, "displayHeight": 6}}})),
            // A record that states one side only: the header's size.
            cc_call("a3", "r2", "toolu_r2", "Read", json!({"file_path": "/w/shot.png"})),
            cc_result("r3", "a3", "toolu_r2", json!([cc_image("image/png", json!(shot))]),
                json!({"type": "image", "file": {"base64": shot, "type": "image/png", "originalSize": 90, "dimensions": {"originalWidth": 8}}})),
        ],
    );
    let f = read_all(&path, claude::factory).unwrap();
    let size = |id: &str| tool(&f, id).images.iter().map(|i| (i.width, i.height)).collect::<Vec<_>>();
    assert_eq!(size("t:toolu_m"), [(Some(4), Some(3))]);
    assert_eq!(size("t:toolu_r"), [(Some(8), Some(6))]);
    assert_eq!(size("t:toolu_r2"), [(Some(4), Some(3))]);
}

// ---------------------------------------------------------------------
// pi and omp

fn pi_entry(id: &str, parent: Option<&str>, message: Value) -> Value {
    json!({"type": "message", "id": id, "parentId": parent, "timestamp": "2026-01-01T00:00:00.000Z", "message": message})
}

fn pi_call(id: &str, parent: &str, call: &str, name: &str, args: Value) -> Value {
    pi_entry(id, Some(parent), json!({"role": "assistant", "content": [{"type": "toolCall", "id": call, "name": name, "arguments": args}],
        "api": "a", "provider": "p", "model": "m", "stopReason": "toolUse", "timestamp": 2}))
}

fn pi_result(id: &str, parent: &str, call: &str, name: &str, content: Value) -> Value {
    pi_entry(id, Some(parent), json!({"role": "toolResult", "toolCallId": call, "toolName": name, "content": content, "isError": false, "timestamp": 3}))
}

/// pi's `read` of an image (a text note, then the image) and omp's `eval`
/// (text, then images; omp keeps large images in its blob store).
#[test]
fn pi_and_omp_tool_result_images() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        "2026-01-01T00-00-00-000Z_abc.jsonl",
        &[
            json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"}),
            pi_entry("u1", None, json!({"role": "user", "content": [{"type": "text", "text": "plot it"}], "timestamp": 1})),
            pi_call("a1", "u1", "tc1", "read", json!({"path": "/w/dot.png"})),
            pi_result("r1", "a1", "tc1", "read", json!([
                {"type": "text", "text": "Read image file [image/png]"},
                {"type": "image", "data": PNG_1X1, "mimeType": "image/png"},
            ])),
            pi_call("a2", "r1", "tc2", "eval", json!({"language": "python", "code": "plot()"})),
            pi_result("r2", "a2", "tc2", "eval", json!([
                {"type": "text", "text": "plotted"},
                {"type": "image", "data": "blob:sha256:0000000000000000000000000000000000000000000000000000000000000000", "mimeType": "image/webp"},
                {"type": "image", "data": b64(&huge()), "mimeType": "image/png"},
                {"type": "image", "data": "==", "mimeType": "image/jpeg"},
            ])),
        ],
    );
    let mut f = read_all(&path, pi::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());

    let t = tool(&f, "t:tc1").clone();
    assert_eq!(text(&t), Some("Read image file [image/png]"));
    assert_eq!(t.images.len(), 1);
    let c = t.images[0].content.clone().expect("a content reference");
    assert_eq!((c.size, t.images[0].mime.as_deref()), (70, Some("image/png")));
    assert_eq!(read_whole(&mut f, &c), png());

    let t = tool(&f, "t:tc2").clone();
    assert_eq!(text(&t), Some("plotted"));
    assert_eq!(t.images.len(), 3);
    assert!(matches!(&t.images[0], MediaBlock { content: None, mime: Some(m), .. } if m == "image/webp"), "a blob: {:?}", t.images[0]);
    let c = t.images[1].content.clone().expect("a content reference");
    assert_eq!(c.size, MIB3);
    assert_eq!(read_whole(&mut f, &c), huge());
    assert!(matches!(&t.images[2], MediaBlock { content: None, mime: Some(m), .. } if m == "image/jpeg"), "malformed: {:?}", t.images[2]);
    small_item(&f, "t:tc2");
}

/// omp appends the image a provider generates natively (Responses image
/// generation) to the assistant message as `{type: "image", data,
/// mimeType}`: the answer keeps text, image and text in the order written,
/// the image by reference. Before: the image went to the unsupported path
/// and the answer had its two texts only.
#[test]
fn omp_assistant_images_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        "2026-01-01T00-00-00-000Z_abc.jsonl",
        &[
            json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"}),
            pi_entry("u1", None, json!({"role": "user", "content": [{"type": "text", "text": "draw a dot"}], "timestamp": 1})),
            pi_entry("a1", Some("u1"), json!({"role": "assistant", "content": [
                {"type": "text", "text": "Here it is:"},
                {"type": "image", "data": PNG_1X1, "mimeType": "image/png"},
                {"type": "text", "text": "A single dot."},
            ], "api": "a", "provider": "p", "model": "m", "stopReason": "stop", "timestamp": 2})),
        ],
    );
    let mut f = read_all(&path, pi::factory).unwrap();
    assert!(f.stats().balanced() && f.stats().unsupported.is_empty(), "{:?}", f.stats());
    let blocks = match &f.projection().item("m:a1").expect("the answer").body {
        ItemBody::AssistantMessage(m) => m.blocks.clone(),
        other => panic!("m:a1 is {}", other.kind()),
    };
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    assert!(matches!(&blocks[0], Block::Text { body } if body.text.as_deref() == Some("Here it is:")), "{:?}", blocks[0]);
    let Block::Image(m) = &blocks[1] else { panic!("{:?}", blocks[1]) };
    assert_eq!(m.mime.as_deref(), Some("image/png"));
    let c = m.content.clone().expect("a content reference");
    assert_eq!(read_whole(&mut f, &c), png());
    assert!(matches!(&blocks[2], Block::Text { body } if body.text.as_deref() == Some("A single dot.")), "{:?}", blocks[2]);
    small_item(&f, "m:a1");
}

/// pi's and omp's images carry the width and height their header states:
/// a tool result's (pi's `read`) and an answer's (omp); a blob, never read,
/// has none. Before: none had a size.
#[test]
fn pi_and_omp_images_carry_their_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        "2026-01-01T00-00-00-000Z_abc.jsonl",
        &[
            json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"}),
            pi_entry("u1", None, json!({"role": "user", "content": [{"type": "text", "text": "read it"}], "timestamp": 1})),
            pi_call("a1", "u1", "tc1", "read", json!({"path": "/w/wide.png"})),
            pi_result("r1", "a1", "tc1", "read", json!([
                {"type": "text", "text": "Read image file [image/png]"},
                {"type": "image", "data": b64(&common::png(5, 4)), "mimeType": "image/png"},
                {"type": "image", "data": "blob:sha256:0000000000000000000000000000000000000000000000000000000000000000", "mimeType": "image/png"},
            ])),
            pi_entry("a2", Some("r1"), json!({"role": "assistant", "content": [
                {"type": "text", "text": "Drawn:"},
                {"type": "image", "data": b64(&common::png(6, 2)), "mimeType": "image/png"},
            ], "api": "a", "provider": "p", "model": "m", "stopReason": "stop", "timestamp": 4})),
        ],
    );
    let f = read_all(&path, pi::factory).unwrap();
    let t = tool(&f, "t:tc1");
    assert_eq!(t.images.iter().map(|i| (i.width, i.height)).collect::<Vec<_>>(), [(Some(5), Some(4)), (None, None)]);
    let ItemBody::AssistantMessage(m) = &f.projection().item("m:a2").expect("the answer").body else { panic!("m:a2") };
    assert!(matches!(&m.blocks[1], Block::Image(i) if (i.width, i.height) == (Some(6), Some(2))), "{:?}", m.blocks);
}

// ---------------------------------------------------------------------
// Codex

const TS: &str = "2026-01-01T00:00:00.000Z";

fn cx(t: &str, payload: Value) -> Value {
    json!({"timestamp": TS, "type": t, "payload": payload})
}

fn cx_meta() -> Value {
    cx("session_meta", json!({"id": "0199a0a0-0000-7000-8000-0000000000b1", "timestamp": TS, "cwd": "/w", "cli_version": "0.173.0", "source": "cli"}))
}

fn cx_done(item: Value) -> Value {
    cx("event_msg", json!({"type": "item_completed", "thread_id": "th", "turn_id": "t1", "item": item}))
}

const ROLLOUT: &str = "rollout-2026-01-01T00-00-00-0199a0a0-0000-7000-8000-0000000000b1.jsonl";

/// Code mode's `exec` result (measured: `input_image` data URLs among
/// `input_text` items, after an `ImageView` item with a relative path and
/// an id of its own) and `view_image` called as a function (its output is
/// the image: inferred from Codex's public source).
#[test]
fn codex_tool_output_images_and_view_image() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        ROLLOUT,
        &[
            cx_meta(),
            cx("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
            cx("response_item", json!({"type": "custom_tool_call", "id": "ctc_1", "status": "completed", "call_id": "call-1", "name": "exec",
                "input": "const a = await tools.view_image({path: \"shots/a.png\"}); image(a);\n"})),
            cx_done(json!({"type": "ImageView", "id": "iv1", "path": "shots/a.png"})),
            cx("response_item", json!({"type": "custom_tool_call_output", "id": "ctco_1", "call_id": "call-1", "output": [
                {"type": "input_text", "text": "Script completed\nOutput:\n"},
                {"type": "input_image", "image_url": format!("data:image/png;base64,{PNG_1X1}"), "detail": "original"},
                {"type": "input_text", "text": "second"},
                {"type": "input_image", "image_url": format!("data:image/png;base64,{}", b64(&huge())), "detail": "high"},
                {"type": "input_image", "file_id": "file-1"},
                {"type": "input_image", "image_url": "data:image/png;base64,@@", "detail": "high"},
            ]})),
            cx("response_item", json!({"type": "function_call", "name": "view_image", "arguments": "{\"path\":\"/w/b.png\"}", "call_id": "call-2"})),
            cx("response_item", json!({"type": "function_call_output", "call_id": "call-2", "output": [
                {"type": "input_image", "image_url": format!("data:image/webp;base64,{PNG_1X1}")},
            ]})),
            cx("event_msg", json!({"type": "task_complete", "turn_id": "t1"})),
        ],
    );
    let mut f = read_all(&path, codex::factory).unwrap();
    assert!(f.stats().unsupported.is_empty() && f.stats().malformed == 0, "{:?}", f.stats());

    let t = tool(&f, "t:call-1").clone();
    assert_eq!(t.state, ToolState::Succeeded);
    assert_eq!(text(&t), Some("Script completed\nOutput:\n\nsecond"), "the output keeps the text, no image data");
    assert_eq!(t.images.len(), 4);
    let c = t.images[0].content.clone().expect("a content reference");
    assert_eq!((c.size, t.images[0].mime.as_deref()), (70, Some("image/png")));
    assert_eq!(read_whole(&mut f, &c), png());
    let c = t.images[1].content.clone().expect("a content reference");
    assert_eq!(c.size, MIB3);
    assert_eq!(read_whole(&mut f, &c), huge());
    assert!(matches!(&t.images[2], MediaBlock { content: None, mime: None, path: None, .. }), "a file id: {:?}", t.images[2]);
    assert!(matches!(&t.images[3], MediaBlock { content: None, mime: Some(m), .. } if m == "image/png"), "malformed: {:?}", t.images[3]);
    small_item(&f, "t:call-1");

    // The view in code mode: its own row, the image by its file (relative to the cwd).
    let t = tool(&f, "t:iv1");
    assert_eq!(t.name, "view_image");
    assert!(matches!(&t.display, Some(ToolDisplay::Read { media: Some(ReadMedia::Image), .. })));
    assert_eq!(t.images.len(), 1);
    assert!(matches!(&t.images[0], MediaBlock { content: None, path: Some(p), .. } if p == "/w/shots/a.png"), "{:?}", t.images[0]);

    // `view_image` as a function: the image its output holds.
    let t = tool(&f, "t:call-2").clone();
    assert_eq!(t.output, None);
    assert_eq!(t.images.len(), 1);
    let c = t.images[0].content.clone().expect("a content reference");
    assert_eq!((c.size, t.images[0].mime.as_deref()), (70, Some("image/webp")));
    assert_eq!(read_whole(&mut f, &c), png());
}

/// A generated image is an image of the call, no longer its `output`
/// (inferred: the response item and the `ImageGeneration` item of Codex's
/// public source; neither seen in a real session).
#[test]
fn codex_generated_images_are_images_not_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        ROLLOUT,
        &[
            cx_meta(),
            cx("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
            cx("response_item", json!({"type": "image_generation_call", "id": "ig1", "status": "completed", "revised_prompt": "a red dot", "result": PNG_1X1})),
            cx_done(json!({"type": "ImageGeneration", "id": "ig1", "status": "completed", "revisedPrompt": "a red dot", "result": PNG_1X1,
                           "savedPath": "/w/.generated/ig1.png"})),
            cx_done(json!({"type": "imageGeneration", "id": "ig2", "status": "completed", "fileId": "file-2"})),
            cx_done(json!({"type": "ImageGeneration", "id": "ig3", "status": "completed", "result": b64(&huge()), "saved_path": "/w/.generated/ig3.png"})),
            cx("event_msg", json!({"type": "task_complete", "turn_id": "t1"})),
        ],
    );
    let mut f = read_all(&path, codex::factory).unwrap();
    assert!(f.stats().unsupported.is_empty() && f.stats().malformed == 0, "{:?}", f.stats());

    // One image from the two records of one generation.
    let t = tool(&f, "t:ig1").clone();
    assert_eq!(t.output, None, "the image is not the output");
    assert_eq!(t.images.len(), 1);
    let img = &t.images[0];
    let c = img.content.clone().expect("a content reference");
    assert_eq!((c.size, img.mime.as_deref(), img.path.as_deref()), (70, Some("image/png"), Some("/w/.generated/ig1.png")));
    assert_eq!(read_whole(&mut f, &c), png());

    let t = tool(&f, "t:ig2");
    assert_eq!((t.state.clone(), t.output.clone()), (ToolState::Succeeded, None));
    assert!(matches!(t.images.as_slice(), [MediaBlock { content: None, path: None, .. }]), "a file id: {:?}", t.images);

    let t = tool(&f, "t:ig3").clone();
    assert_eq!(t.output, None);
    let c = t.images[0].content.clone().expect("a content reference");
    assert_eq!((c.size, t.images[0].path.as_deref()), (MIB3, Some("/w/.generated/ig3.png")));
    assert_eq!(read_whole(&mut f, &c), huge());
    small_item(&f, "t:ig3");
}

/// Codex's images carry the width and height their header states: a tool
/// output's `input_image` data URL, and a generated image, also when only
/// the second of its two records holds the bytes. An image named only by
/// its file has none. Before: none had a size.
#[test]
fn codex_images_carry_their_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        dir.path(),
        ROLLOUT,
        &[
            cx_meta(),
            cx("event_msg", json!({"type": "task_started", "turn_id": "t1"})),
            cx("response_item", json!({"type": "function_call", "name": "view_image", "arguments": "{\"path\":\"/w/b.png\"}", "call_id": "call-1"})),
            cx("response_item", json!({"type": "function_call_output", "call_id": "call-1", "output": [
                {"type": "input_image", "image_url": format!("data:image/png;base64,{}", b64(&common::png(4, 3)))},
            ]})),
            cx("response_item", json!({"type": "image_generation_call", "id": "ig1", "status": "completed", "result": b64(&common::png(7, 5))})),
            cx("response_item", json!({"type": "image_generation_call", "id": "ig2", "status": "completed", "file_id": "file-2"})),
            cx_done(json!({"type": "ImageGeneration", "id": "ig2", "status": "completed", "result": b64(&common::png(3, 9)), "savedPath": "/w/.generated/ig2.png"})),
            cx_done(json!({"type": "ImageView", "id": "iv1", "path": "shots/a.png"})),
            cx("event_msg", json!({"type": "task_complete", "turn_id": "t1"})),
        ],
    );
    let f = read_all(&path, codex::factory).unwrap();
    let size = |id: &str| tool(&f, id).images.iter().map(|i| (i.width, i.height)).collect::<Vec<_>>();
    assert_eq!(size("t:call-1"), [(Some(4), Some(3))]);
    assert_eq!(size("t:ig1"), [(Some(7), Some(5))]);
    assert_eq!(size("t:ig2"), [(Some(3), Some(9))]);
    assert_eq!(tool(&f, "t:ig2").images[0].path.as_deref(), Some("/w/.generated/ig2.png"));
    assert_eq!(size("t:iv1"), [(None, None)]);
}
