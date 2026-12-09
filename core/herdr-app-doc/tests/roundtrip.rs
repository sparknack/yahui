#![recursion_limit = "256"]

use herdr_app_doc::{ContentKind, Document, Invalid, Node};
use serde_json::{Value, json};

/// A document with fields no build knows on every kind of object.
fn document_with_unknown_fields() -> Value {
    json!({
        "spaces": [{
            "id": "s1", "name": "yahui", "folder": "/src/yahui", "color": "teal",
            "x_space": {"nested": [1, 2.5, null, "s"]},
            "tabs": [{
                "id": "t1", "name": "", "x_tab": true,
                "floating": [{"pane": {"id": "q", "type": "block", "content": {"terminal": "t9"}}, "rect": [0.2, 0.2, 0.6, 0.6]}],
                "root": {
                    "id": "r", "type": "row", "gap": 4.0, "theme": {"light": "a", "dark": "b"}, "x_node": null,
                    "children": [
                        {"id": "p1", "type": "block", "size": {"weight": 0.3, "x_size": 1},
                         "content": {"terminal": "t7", "x_content": "kept"},
                         "border": {"width": 1.0, "color": "border"}},
                        {"id": "st", "type": "stack", "active": "p3", "header": {"content": "tabs"},
                         "children": [
                            {"id": "p2", "type": "block", "content": {"mod": "files", "props": {"path": "/src"}}},
                            {"id": "p3", "type": "block", "content": {"tab": "t1", "pane": {"lone": true}},
                             "floating": [{"id": "f1", "content": {"agent": "t8"}, "edge": "left", "x_float": [true]}]}
                         ]},
                        {"id": "g", "type": "grid", "cells": [[1, 2]]}
                    ]
                }
            }]
        }],
        "x_document": {"schema": 2}
    })
}

#[test]
fn unknown_fields_survive_a_read_and_write_everywhere() {
    let original = document_with_unknown_fields();
    let doc: Document = serde_json::from_value(original.clone()).unwrap();
    assert_eq!(serde_json::to_value(&doc).unwrap(), original);

    // From text as well, and twice.
    let text = serde_json::to_string(&original).unwrap();
    let doc: Document = serde_json::from_str(&text).unwrap();
    let again: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(again, doc);
    assert_eq!(serde_json::to_value(&again).unwrap(), original);
}

#[test]
fn edits_keep_everything_else() {
    let original = document_with_unknown_fields();
    let mut doc: Document = serde_json::from_value(original.clone()).unwrap();
    doc.spaces.as_mut().unwrap()[0].name = Some("renamed".into());
    let mut expected = original;
    expected["spaces"][0]["name"] = json!("renamed");
    assert_eq!(serde_json::to_value(&doc).unwrap(), expected);
}

#[test]
fn reads_the_structure() {
    let doc: Document = serde_json::from_value(document_with_unknown_fields()).unwrap();
    let space = &doc.spaces()[0];
    assert_eq!(space.folder.as_deref(), Some("/src/yahui"));
    let root = space.tabs.as_ref().unwrap()[0].root.as_ref().unwrap();
    assert_eq!(root.kind, "row");
    assert_eq!(root.children()[0].size.as_ref().unwrap().weight, Some(0.3));
    assert_eq!(
        root.children()[1].children()[0].content.as_ref().unwrap().kind(),
        ContentKind::Mod("files")
    );
    // Terminals in blocks and in floats; unknown tab-level fields are not looked into.
    assert_eq!(root.terminals(), vec![("p1", "t7")]);
    let float = &root.children()[1].children()[1].floating.as_ref().unwrap()[0];
    assert_eq!(float.content.as_ref().unwrap().kind(), ContentKind::Agent("t8"));
    // An unknown node type: readable, but not safe to write back.
    assert_eq!(doc.validate(), Err(Invalid::UnknownNodeType("grid".into())));
}

#[test]
fn empty_and_missing_documents() {
    let doc: Document = serde_json::from_value(json!({})).unwrap();
    assert!(doc.spaces().is_empty());
    assert_eq!(serde_json::to_value(&doc).unwrap(), json!({}));
    assert!(doc.validate().is_ok());
    // `doc.get` of an unwritten name returns `{value: null, version: 0}`.
    assert!(serde_json::from_value::<Document>(Value::Null).is_err());
    // A node must say what it is.
    assert!(serde_json::from_value::<Node>(json!({"id": "x"})).is_err());
}
