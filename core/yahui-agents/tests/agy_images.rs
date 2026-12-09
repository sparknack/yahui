//! agy: images in prompts and tool results (`media`).
//! CONSTRUCTED records in the shapes agy 1.5.23 writes: invented text and
//! 16×16 PNGs, written where the records point. The test home's path has a
//! space, so the `file://` URLs of tool results are percent-encoded.

use base64::Engine as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use yahui_agents::{agy, read_all, Follower};
use yahui_protocol::agent::*;

const ID: &str = "11111111-2222-4333-8444-555555555555";
/// A red square (80 bytes).
const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAF0lEQVR4nGP4z8BAEiJN9aiGUQ1DSgMAkPn/Afnh+ngAAAAASUVORK5CYII=";
/// A blue square (78 bytes).
const BLUE: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFUlEQVR4nGNgYPhPIhrVMKph2GoAAJLb/wFh5Z4RAAAAAElFTkSuQmCC";
const UPLOAD_0: &str = ".user_uploaded/uploaded_media_0_1767323045000.png";
const UPLOAD_1: &str = ".user_uploaded/uploaded_media_1_1767323045000.png";

fn bytes(b64: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(b64).unwrap()
}

/// A test home whose path has a space.
fn home() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("ex ample");
    std::fs::create_dir_all(&home).unwrap();
    (dir, home)
}

fn brain(home: &Path) -> PathBuf {
    agy::app_dir(home).join("brain").join(ID)
}

/// Writes the image agy keeps at `rel` under the conversation's folder;
/// its absolute path.
fn image(home: &Path, rel: &str, b64: &str) -> String {
    let path = brain(home).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes(b64)).unwrap();
    path.to_str().unwrap().to_owned()
}

/// A tool result's image file (`step_<N>_media_<i>.png`): its absolute path.
fn step_media(home: &Path, step: u64, b64: &str) -> String {
    image(home, &format!(".system_generated/logs/media/step_{step}_media_0.png"), b64)
}

/// How agy names a tool result's image: a `file://` URL.
fn file_url(path: &str) -> String {
    format!("file://{}", path.replace(' ', "%20"))
}

fn read(home: &Path, lines: &[Value]) -> Follower {
    let path = agy::transcript_path(home, ID);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, lines.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
    let f = read_all(&path, agy::factory).unwrap();
    let s = f.stats();
    assert!(s.balanced() && s.unsupported.is_empty() && s.malformed == 0, "{s:?}");
    f
}

fn prompt(step: u64, request: &str, metadata: &str, media: Option<Value>) -> Value {
    let mut v = json!({"step_index": step, "source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": "2026-01-02T03:04:00Z",
        "content": format!("<USER_REQUEST>\n{request}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-01-02T11:04:00+08:00.\n{metadata}</ADDITIONAL_METADATA>")});
    if let Some(m) = media {
        v["media"] = m;
    }
    v
}

fn response(step: u64, content: Option<&str>, calls: Value) -> Value {
    let mut v = json!({"step_index": step, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-01-02T03:04:01Z",
        "model": "MODEL_X", "input_tokens": 1201, "cache_read_tokens": 0, "output_tokens": 5});
    if let Some(c) = content {
        v["content"] = c.into();
    }
    if calls.as_array().is_some_and(|a| !a.is_empty()) {
        v["tool_calls"] = calls;
    }
    v
}

/// A `read_file` result of an image: the header twice, then the note.
fn image_result(step: u64, media: Value) -> Value {
    json!({"step_index": step, "source": "MODEL", "type": "GENERIC", "status": "DONE", "created_at": "2026-01-02T03:04:02Z",
        "content": "Created At: 2026-01-02T11:04:02+08:00\nCompleted At: 2026-01-02T11:04:02+08:00\nCreated At: 2026-01-02T11:04:02+08:00\nCompleted At: 2026-01-02T11:04:02+08:00\nShowing binary file of type image/png",
        "media": media})
}

fn png(uri: &str) -> Value {
    json!({"mime_type": "image/png", "uri": uri})
}

fn blocks<'a>(f: &'a Follower, id: &str) -> &'a [Block] {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::UserMessage(m) => &m.blocks,
        other => panic!("{id} is {}", other.kind()),
    }
}

fn images(blocks: &[Block]) -> Vec<&MediaBlock> {
    blocks.iter().filter_map(|b| match b {
        Block::Image(m) => Some(m),
        _ => None,
    }).collect()
}

fn tool<'a>(f: &'a Follower, id: &str) -> &'a ToolCall {
    match &f.projection().item(id).unwrap_or_else(|| panic!("no item {id}")).body {
        ItemBody::ToolCall(t) => t,
        other => panic!("{id} is {}", other.kind()),
    }
}

/// An image named by its file: the page reads it from `path`, nothing is
/// in the item.
fn by_path(m: &MediaBlock, path: &str, b64: &str) {
    assert_eq!(m.path.as_deref(), Some(path));
    assert_eq!(m.mime.as_deref(), Some("image/png"));
    assert!(m.content.is_none(), "{m:?}");
    assert_eq!(std::fs::read(path).unwrap(), bytes(b64), "the path names the image's file");
}

#[test]
fn pasted_images_are_image_blocks_of_the_prompt_in_paste_order() {
    let (_dir, home) = home();
    let p0 = image(&home, UPLOAD_0, RED);
    let p1 = image(&home, UPLOAD_1, BLUE);
    let meta = format!("\nThe user has uploaded 2 image(s):\n- {p0}\n- {p1}\nYou can embed these images in an artifact if you need the USER to review them.\n");
    let f = read(&home, &[
        prompt(0, "Compare the two squares.", &meta, Some(json!([png(&p0), png(&p1)]))),
        response(1, Some("Red, then blue."), json!([])),
    ]);
    let b = blocks(&f, "u:0");
    assert!(matches!(&b[0], Block::Text { body } if body.text.as_deref() == Some("Compare the two squares.")), "{b:?}");
    let imgs = images(b);
    assert_eq!(imgs.len(), 2);
    by_path(imgs[0], &p0, RED);
    by_path(imgs[1], &p1, BLUE);
}

#[test]
fn a_tool_results_image_is_on_its_call() {
    let (_dir, home) = home();
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let square = work.join("square.png").to_str().unwrap().to_owned();
    std::fs::write(&square, bytes(BLUE)).unwrap();
    let p0 = image(&home, UPLOAD_0, RED);
    let s2 = step_media(&home, 2, BLUE);
    let s3 = step_media(&home, 3, RED);
    let s7 = step_media(&home, 7, BLUE);
    let mention = format!("\nThe user has mentioned some items in the form @[ITEM]. Here is extra information about the items that were mentioned by the user, in the order that they appear:\n\n@[square.png] is a [File]:\n{square}\n");
    let f = read(&home, &[
        prompt(0, "Read both files.", "", None),
        // One `read_file` per image, results by position.
        response(1, None, json!([{"name": "read_file", "args": {"Path": square}}, {"name": "read_file", "args": {"Path": p0}}])),
        image_result(2, json!([png(&file_url(&s2))])),
        image_result(3, json!([png(&file_url(&s3))])),
        response(4, Some("Blue, then red."), json!([])),
        // An `@` mention attaches nothing: the model reads the file.
        prompt(5, "Describe @[square.png] briefly.", &mention, None),
        response(6, Some("I'll open it."), json!([{"name": "read_file", "args": {"Path": square}}])),
        image_result(7, json!([png(&file_url(&s7))])),
        response(8, Some("A blue square."), json!([])),
    ]);
    for (call, path, b64) in [("t:1.0", &s2, BLUE), ("t:1.1", &s3, RED), ("t:6.0", &s7, BLUE)] {
        let t = tool(&f, call);
        assert_eq!(t.state, ToolState::Succeeded);
        assert_eq!(t.output.as_ref().and_then(|b| b.text.as_deref()), Some("Showing binary file of type image/png"));
        assert_eq!(t.images.len(), 1, "{call}");
        by_path(&t.images[0], path, b64);
        assert!(matches!(&t.display, Some(ToolDisplay::Read { media: Some(ReadMedia::Image), .. })), "{call}: {:?}", t.display);
    }
    let b = blocks(&f, "u:5");
    assert!(images(b).is_empty(), "{b:?}");
}

#[test]
fn media_that_names_no_local_file_keeps_a_block_without_content() {
    let (_dir, home) = home();
    let missing = brain(&home).join(UPLOAD_0).to_str().unwrap().to_owned();
    let f = read(&home, &[
        prompt(0, "Look.", "", Some(json!([
            png(&missing),
            png("https://example.com/a.png"),
            png("uploads/a.png"),
            png("file://elsewhere.example.com/a.png"),
            png(""),
            {"mime_type": "image/png", "uri": 42},
            {"mime_type": "image/png"},
            {"uri": missing},
            "not an object",
        ]))),
        response(1, None, json!([{"name": "read_file", "args": {"Path": "/w/a.png"}}, {"name": "read_file", "args": {"Path": "/w/b.png"}}])),
        image_result(2, json!([png("data:image/png;base64,iVBORw0KGgo="), png("file:///w/a%20b.png")])),
        image_result(3, json!("not a list")),
        response(4, Some("Nothing to see."), json!([])),
    ]);
    let imgs = images(blocks(&f, "u:0"));
    assert_eq!(imgs.len(), 9);
    assert!(imgs.iter().all(|m| m.content.is_none()));
    // A missing file still names where it was: the page cannot read it and
    // shows the path alone.
    assert_eq!(imgs[0].path.as_deref(), Some(missing.as_str()));
    assert_eq!(imgs[7].path.as_deref(), Some(missing.as_str()));
    assert!(imgs[1..7].iter().chain(&imgs[8..]).all(|m| m.path.is_none()), "{imgs:?}");
    let mimes: Vec<Option<&str>> = imgs.iter().map(|m| m.mime.as_deref()).collect();
    let png_ = Some("image/png");
    assert_eq!(mimes, [png_, png_, png_, png_, png_, png_, png_, None, None]);
    let t = tool(&f, "t:1.0");
    assert!(t.images.iter().all(|m| m.content.is_none()));
    // Another scheme names no file; a file that is not there keeps its path.
    assert_eq!(t.images.iter().map(|m| m.path.as_deref()).collect::<Vec<_>>(), [None, Some("/w/a b.png")]);
    assert!(tool(&f, "t:1.1").images.is_empty());
}
