//! Compatibility with herdr-app itself: its `layout.rs`, `model.rs` and
//! `mirror.rs` are compiled here from the pinned submodule (they are plain
//! data code; the rest of herdr-app is the GPUI app). Their own unit tests
//! are compiled and run as part of this test binary as well.

#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../../../third_party/upstream/herdr-app/src/layout.rs"]
mod layout;
#[path = "../../../third_party/upstream/herdr-app/src/mirror.rs"]
mod mirror;
#[path = "../../../third_party/upstream/herdr-app/src/model.rs"]
mod model;

use herdr_app_doc::Document;
use layout::{Axis, Content, Node};
use model::{Model, Tab};
use serde_json::{Value, json};

fn upstream_document() -> mirror::Document {
    let mut m = Model::default();
    m.add_space("s", "work", "/work", Tab::new("t", "task", "p", "t1"));
    m.split("p", Axis::Row, "p2", "t2");
    m.split_with(
        "p2",
        Axis::Column,
        Node::block("files", Content::Mod { name: "files".into(), props: json!({"path": "/work"}) }),
    );
    mirror::Document::capture(&m, None)
}

/// What herdr-app writes, Yahui reads and writes back unchanged, and
/// herdr-app reads that back to the same document.
#[test]
fn upstream_written_document_round_trips() {
    // Split containers get fresh random ids: capture once.
    let original = upstream_document();
    let written = serde_json::to_value(&original).unwrap();
    let ours: Document = serde_json::from_value(written.clone()).unwrap();
    assert!(ours.validate().is_ok());
    let rewritten = serde_json::to_value(&ours).unwrap();
    assert_eq!(rewritten, written);
    let back: mirror::Document = serde_json::from_value(rewritten).unwrap();
    assert_eq!(back, original);

    let tab = &ours.spaces()[0].tabs.as_ref().unwrap()[0];
    let mut terminals: Vec<_> = tab.root.as_ref().unwrap().terminals().into_iter().map(|(_, t)| t).collect();
    terminals.sort();
    assert_eq!(terminals, ["t1", "t2"]);
}

/// The fixture from herdr-app's own `unknown_space_and_tab_fields_survive_a_read_and_write`.
#[test]
fn upstream_fixture_round_trips() {
    let text = json!({"spaces":[{"id":"s","name":"work","folder":"/w","color":"teal","tabs":[{"id":"t","name":"","root":
        {"id":"t","type":"row","children":[{"id":"p","type":"block","content":{"terminal":"t1"}}]},
        "floating":[{"pane":{"id":"q","type":"block","content":{"terminal":"t2"}},"rect":[0.2,0.2,0.6,0.6]}]}]}]});
    let ours: Document = serde_json::from_value(text.clone()).unwrap();
    assert_eq!(serde_json::to_value(ours).unwrap(), text);
}

/// Why the types are hand-written: herdr-app's own types drop unknown fields
/// on nodes and on the document (only spaces and tabs keep theirs).
#[test]
fn upstream_types_drop_unknown_node_and_document_fields() {
    let text = json!({"x_document": 1, "spaces":[{"id":"s","name":"","folder":"","x_space": 2,"tabs":[{"id":"t","name":"","x_tab": 3,
        "root":{"id":"t","type":"row","x_node": 4,"children":[{"id":"p","type":"block","content":{"terminal":"t1","x_content":5}}]}}]}]});
    let upstream: mirror::Document = serde_json::from_value(text.clone()).unwrap();
    let written = serde_json::to_value(upstream).unwrap();
    assert!(written.get("x_document").is_none());
    assert!(written["spaces"][0]["tabs"][0]["root"].get("x_node").is_none());
    assert_eq!(written["spaces"][0]["x_space"], 2);
    assert_eq!(written["spaces"][0]["tabs"][0]["x_tab"], 3);

    let ours: Document = serde_json::from_value(text.clone()).unwrap();
    assert_eq!(serde_json::to_value(ours).unwrap(), text);
}

/// Something Yahui writes (a new space and tab with one terminal) is a
/// document herdr-app accepts.
#[test]
fn yahui_written_document_is_read_by_upstream() {
    let ours: Document = serde_json::from_value(json!({"spaces": [{
        "id": "y1", "name": "from yahui", "folder": "/src",
        "tabs": [{"id": "yt1", "name": "", "root": {"id": "yt1", "type": "row", "children": [
            {"id": "yp1", "type": "block", "content": {"terminal": "t5"}}]}}]
    }]}))
    .unwrap();
    let upstream: mirror::Document = serde_json::from_value(serde_json::to_value(&ours).unwrap()).unwrap();
    let mut m = Model::default();
    upstream.replace(&mut m, None);
    assert_eq!(m.address_of("yp1").as_deref(), Some("t5"));
    let _: Value = serde_json::to_value(mirror::Document::capture(&m, None)).unwrap();
}
