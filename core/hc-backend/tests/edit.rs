//! Every structural command as a pure document transformation: what it
//! changes, that unknown fields survive at every level, and that herdr-app's
//! own reader (its `layout.rs`, `model.rs`, `mirror.rs`, compiled here from the
//! pinned submodule) reads the result.

#![allow(dead_code, unused_imports, clippy::all)]

mod common;

#[path = "../../../third_party/upstream/herdr-app/src/layout.rs"]
mod layout;
#[path = "../../../third_party/upstream/herdr-app/src/mirror.rs"]
mod mirror;
#[path = "../../../third_party/upstream/herdr-app/src/model.rs"]
mod model;

use std::collections::HashSet;

use common::*;
use hc_backend::edit::{self, Destination, EditError};
use hc_backend::tree::Axis;
use herdr_app_doc::Document;
use serde_json::{Value, json};

/// A document with an unknown field on every level: document, space, tab,
/// container node, block node, content and size.
fn rich() -> Value {
    json!({
        "x_doc": {"keep": "me"},
        "spaces": [
            {"id": "s1", "name": "one", "folder": "/a", "x_space": 1, "tabs": [
                {"id": "t1", "name": "", "x_tab": 2, "root": {"id": "t1", "type": "row", "x_node": 3, "children": [
                    {"id": "p1", "type": "block", "x_block": 4, "content": {"terminal": "t1", "x_content": 5}, "size": {"weight": 0.5, "x_size": 6}},
                    {"id": "c1", "type": "column", "size": {"weight": 0.5}, "x_col": 7, "children": [
                        {"id": "p2", "type": "block", "content": {"terminal": "t2"}},
                        {"id": "p3", "type": "block", "content": {"mod": "files", "props": {"path": "/a"}}}]}]}},
                {"id": "t2", "name": "second", "root": {"id": "t2", "type": "row", "children": [
                    {"id": "p4", "type": "block", "content": {"terminal": "t4"}}]}}]},
            {"id": "s2", "name": "two", "folder": "/b", "x_space2": 8, "tabs": [
                {"id": "t3", "name": "", "root": {"id": "t3", "type": "row", "children": [
                    {"id": "p5", "type": "block", "content": {"terminal": "t5"}}]}}]}
        ]
    })
}

fn parse(v: Value) -> Document {
    serde_json::from_value(v).unwrap()
}

fn json_of(d: &Document) -> Value {
    serde_json::to_value(d).unwrap()
}

/// Every unknown field of `rich()` that still has its object must be intact.
fn assert_unknowns(d: &Document) {
    let v = json_of(d);
    assert_eq!(v["x_doc"], json!({"keep": "me"}));
    let find = |id: &str| -> Option<Value> {
        fn walk(v: &Value, id: &str) -> Option<Value> {
            if v.get("id").and_then(Value::as_str) == Some(id) {
                return Some(v.clone());
            }
            match v {
                Value::Object(o) => o.values().find_map(|c| walk(c, id)),
                Value::Array(a) => a.iter().find_map(|c| walk(c, id)),
                _ => None,
            }
        }
        walk(&v, id)
    };
    for (id, key, value) in [
        ("s1", "x_space", json!(1)),
        ("s2", "x_space2", json!(8)),
        ("t1", "x_tab", json!(2)),
        ("p1", "x_block", json!(4)),
        ("c1", "x_col", json!(7)),
    ] {
        if let Some(o) = find(id) {
            assert_eq!(o[key], value, "{id}.{key} in {v}");
        }
    }
    if let Some(p1) = find("p1") {
        assert_eq!(p1["content"]["x_content"], 5);
    }
    // A size belongs to its slot (herdr-app: "sizes stay with the places"; a
    // split's wrapper takes the target's slot size). Only moving p1 itself
    // drops its old slot, as herdr-app's `move_pane` resets the moved size.
    if find("p1").is_some() && !MOVED_P1.with(|m| m.get()) {
        assert!(v.to_string().contains(r#""x_size":6"#), "the size slot of p1 survives: {v}");
    }
    // The tab root (id t1, the first match is the tab itself).
    if let Some(t1) = v["spaces"].as_array().unwrap().iter().flat_map(|s| s["tabs"].as_array().unwrap()).find(|t| t["id"] == "t1") {
        assert_eq!(t1["root"]["x_node"], 3);
    }
    upstream_reads(d);
}

/// herdr-app's reader accepts it, and finds every terminal where we put it.
fn upstream_reads(d: &Document) {
    let up: mirror::Document = serde_json::from_value(json_of(d)).expect("herdr-app reads it");
    let mut m = model::Model::default();
    up.replace(&mut m, None);
    for s in d.spaces() {
        for t in edit::tabs(s) {
            for (pane, address) in edit::tab_terminals(t) {
                if t.root.as_ref().and_then(|r| hc_backend::tree::find(r, &pane)).is_some() {
                    assert_eq!(m.address_of(&pane).as_deref(), Some(address.as_str()), "pane {pane}");
                }
            }
        }
    }
}

thread_local! {
    static MOVED_P1: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn outline(d: &Document) -> Vec<String> {
    d.spaces()
        .iter()
        .flat_map(|s| {
            edit::tabs(s).iter().map(move |t| {
                let panes: Vec<String> = t.root.as_ref().map(|r| hc_backend::tree::panes(r).iter().map(|p| p.id.clone().unwrap()).collect()).unwrap_or_default();
                format!("{}/{}: {}", s.id.as_deref().unwrap(), t.id.as_deref().unwrap(), panes.join(","))
            })
        })
        .collect()
}

fn base() -> Vec<&'static str> {
    vec!["s1/t1: p1,p2,p3", "s1/t2: p4", "s2/t3: p5"]
}

#[test]
fn every_edit_keeps_unknown_fields_and_stays_readable_upstream() {
    type Edit = Box<dyn Fn(&mut Document) -> Result<(), EditError>>;
    let cases: Vec<(&str, Edit, Vec<&str>)> = vec![
        ("add space", Box::new(|d| {
            edit::add_space(d, edit::new_space("s3", "new", "/c", edit::new_tab("t9", "", edit::terminal_pane("p9", "t9"))));
            Ok(())
        }), vec!["s1/t1: p1,p2,p3", "s1/t2: p4", "s2/t3: p5", "s3/t9: p9"]),
        ("add tab", Box::new(|d| edit::add_tab(d, "s2", edit::new_tab("t9", "x", edit::terminal_pane("p9", "t9")))),
            vec!["s1/t1: p1,p2,p3", "s1/t2: p4", "s2/t3: p5", "s2/t9: p9"]),
        ("rename space", Box::new(|d| edit::rename_space(d, "s1", "renamed")), base()),
        ("rename tab", Box::new(|d| edit::rename_tab(d, "t1", "named")), base()),
        ("rename pane", Box::new(|d| edit::rename_pane(d, "p1", "title")), base()),
        ("move space to the end", Box::new(|d| edit::move_space(d, "s1", None)), vec!["s2/t3: p5", "s1/t1: p1,p2,p3", "s1/t2: p4"]),
        ("move space before", Box::new(|d| edit::move_space(d, "s2", Some("s1"))), vec!["s2/t3: p5", "s1/t1: p1,p2,p3", "s1/t2: p4"]),
        ("move tab", Box::new(|d| edit::move_tab(d, "t2", Some("t1"))), vec!["s1/t2: p4", "s1/t1: p1,p2,p3", "s2/t3: p5"]),
        ("split right", Box::new(|d| edit::split_pane(d, "p1", Axis::Row, None, edit::terminal_pane("p9", "t9"), "sx").map(|_| ())),
            vec!["s1/t1: p1,p9,p2,p3", "s1/t2: p4", "s2/t3: p5"]),
        ("split down with a ratio", Box::new(|d| edit::split_pane(d, "p1", Axis::Column, Some(0.7), edit::terminal_pane("p9", "t9"), "sx").map(|_| ())),
            vec!["s1/t1: p1,p9,p2,p3", "s1/t2: p4", "s2/t3: p5"]),
        ("close a pane", Box::new(|d| edit::remove_pane(d, "p2").map(|_| ())), vec!["s1/t1: p1,p3", "s1/t2: p4", "s2/t3: p5"]),
        ("close the last pane of a tab", Box::new(|d| edit::remove_pane(d, "p4").map(|_| ())), vec!["s1/t1: p1,p2,p3", "s2/t3: p5"]),
        ("close the last pane of a space", Box::new(|d| edit::remove_pane(d, "p5").map(|_| ())), vec!["s1/t1: p1,p2,p3", "s1/t2: p4"]),
        ("close a tab", Box::new(|d| edit::remove_tab(d, "t1").map(|_| ())), vec!["s1/t2: p4", "s2/t3: p5"]),
        ("close a space", Box::new(|d| edit::remove_space(d, "s2").map(|_| ())), vec!["s1/t1: p1,p2,p3", "s1/t2: p4"]),
        ("swap in a tab", Box::new(|d| edit::swap_panes(d, "p1", "p3").map(|_| ())), vec!["s1/t1: p3,p2,p1", "s1/t2: p4", "s2/t3: p5"]),
        ("swap across tabs", Box::new(|d| edit::swap_panes(d, "p1", "p5").map(|_| ())), vec!["s1/t1: p5,p2,p3", "s1/t2: p4", "s2/t3: p1"]),
        ("move beside a pane", Box::new(|d| edit::move_pane(d, "p4", &Destination::Tab { tab: "t1".into(), beside: Some("p2".into()), axis: Axis::Row }, "sx").map(|_| ())),
            vec!["s1/t1: p1,p2,p4,p3", "s2/t3: p5"]),
        ("move to a tab's end", Box::new(|d| edit::move_pane(d, "p2", &Destination::Tab { tab: "t3".into(), beside: None, axis: Axis::Row }, "sx").map(|_| ())),
            vec!["s1/t1: p1,p3", "s1/t2: p4", "s2/t3: p5,p2"]),
        ("move to a new tab", Box::new(|d| edit::move_pane(d, "p1", &Destination::NewTab { space: "s2".into(), tab: "t9".into() }, "sx").map(|_| ())),
            vec!["s1/t1: p2,p3", "s1/t2: p4", "s2/t3: p5", "s2/t9: p1"]),
        ("move to a new space", Box::new(|d| edit::move_pane(d, "p3", &Destination::NewSpace { space: "s9".into(), tab: "t9".into(), folder: "/z".into() }, "sx").map(|_| ())),
            vec!["s1/t1: p1,p2", "s1/t2: p4", "s2/t3: p5", "s9/t9: p3"]),
        ("set the root ratio", Box::new(|d| edit::set_ratio(d, "t1", &[], 0.8)), base()),
        ("set a nested ratio", Box::new(|d| edit::set_ratio(d, "t1", &[true], 0.25)), base()),
    ];
    for (name, f, outline_after) in cases {
        MOVED_P1.with(|m| m.set(name == "move to a new tab"));
        let mut d = parse(rich());
        f(&mut d).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(outline(&d), outline_after, "{name}");
        assert_unknowns(&d);
    }
}

#[test]
fn edit_details() {
    // Ratios: the root split of t1 is p1 | c1, 0.5 each.
    let mut d = parse(rich());
    edit::set_ratio(&mut d, "t1", &[], 0.8).unwrap();
    let v = json_of(&d);
    let root = &v["spaces"][0]["tabs"][0]["root"];
    assert_eq!(root["children"][0]["size"]["weight"], 0.8);
    assert!((root["children"][1]["size"]["weight"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    edit::set_ratio(&mut d, "t1", &[true], 0.25).unwrap();
    let v = json_of(&d);
    let col = &v["spaces"][0]["tabs"][0]["root"]["children"][1]["children"];
    let (a, b) = (col[0]["size"]["weight"].as_f64().unwrap(), col[1]["size"]["weight"].as_f64().unwrap());
    assert!((a / (a + b) - 0.25).abs() < 1e-9 && (a + b - 2.0).abs() < 1e-9, "{a} {b}: the share changes, the total weight stays");
    assert!(matches!(edit::set_ratio(&mut d, "t1", &[false], 0.5), Err(EditError::NotFound(_))), "p1 is a pane, not a split");
    assert!(matches!(edit::set_ratio(&mut d, "t1", &[], 1.5), Err(EditError::Invalid(_))));

    // Rename to empty: named Herdr's way again; a pane title clears.
    let mut d = parse(rich());
    edit::rename_space(&mut d, "s1", "").unwrap();
    edit::rename_pane(&mut d, "p1", "x").unwrap();
    edit::rename_pane(&mut d, "p1", "").unwrap();
    let v = json_of(&d);
    assert_eq!(v["spaces"][0]["name"], "");
    assert!(v["spaces"][0]["tabs"][0]["root"]["children"][0].get("title").is_none());

    // Targets that are not there: the layout changed.
    let mut d = parse(rich());
    for r in [
        edit::rename_space(&mut d, "nope", "x"),
        edit::rename_tab(&mut d, "nope", "x"),
        edit::remove_pane(&mut d, "nope").map(|_| ()),
        edit::split_pane(&mut d, "nope", Axis::Row, None, edit::terminal_pane("q", "t9"), "s").map(|_| ()),
        edit::move_space(&mut d, "s1", Some("nope")),
    ] {
        assert!(matches!(r, Err(EditError::NotFound(_))), "{r:?}");
    }
    assert!(matches!(edit::move_tab(&mut d, "t1", Some("t3")), Err(EditError::Invalid(_))), "tabs move within their workspace");
    assert!(matches!(edit::swap_panes(&mut d, "p1", "p1"), Err(EditError::Invalid(_))));
    assert_eq!(json_of(&d), rich(), "failed edits change nothing");

    // Moving the only pane of a tab into a new tab of the same space.
    let mut d = parse(rich());
    edit::move_pane(&mut d, "p4", &Destination::NewTab { space: "s1".into(), tab: "t9".into() }, "sx").unwrap();
    assert_eq!(outline(&d), ["s1/t1: p1,p2,p3", "s1/t9: p4", "s2/t3: p5"]);
    // ... but not into a tab its own departure closes.
    let mut d = parse(rich());
    assert!(edit::move_pane(&mut d, "p4", &Destination::Tab { tab: "t2".into(), beside: None, axis: Axis::Row }, "sx").is_err());
    assert_eq!(json_of(&d), rich());
}

#[test]
fn the_reconcile_fold_writes_what_the_view_shows() {
    let terms = terminals(vec![
        term("t1"),
        term("t2").finished("exited"),
        term("t4"),
        term("t5"),
        term("t7").space("s2").tab("t3"),
        term("t8").space("sN").cwd("/n"),
        term("t9").space("s1").tab("t1"),
    ]);
    let mut d = parse(rich());
    let r = edit::fold_reconcile(&mut d, &terms, &HashSet::from(["t9".to_owned()]), "/home/u");
    assert_eq!(r.stale.iter().map(|s| s.pane.as_str()).collect::<Vec<_>>(), ["p2"]);
    assert_eq!(r.adopted.iter().map(|a| a.terminal.as_str()).collect::<Vec<_>>(), ["t7", "t8"], "t9 is skipped");
    assert_eq!(outline(&d), ["s1/t1: p1,p3", "s1/t2: p4", "s2/t3: p5,p-t7", "sN/tb-t8: p-t8"]);
    let v = json_of(&d);
    assert_eq!(v["spaces"][2]["folder"], "/n");
    assert_eq!(v["spaces"][2]["name"], "");
    assert_unknowns(&d);
    // Folding again changes nothing.
    let again = d.clone();
    let r = edit::fold_reconcile(&mut d, &terms, &HashSet::new(), "/home/u");
    assert_eq!(r.adopted.iter().map(|a| a.terminal.as_str()).collect::<Vec<_>>(), ["t9"]);
    let mut d2 = again;
    let r2 = edit::fold_reconcile(&mut d2, &terms, &HashSet::from(["t9".to_owned()]), "/home/u");
    assert!(r2.is_empty());

    // Into an empty document: what a missing document becomes on its first write.
    let mut d = Document::default();
    edit::fold_reconcile(&mut d, &terms, &HashSet::new(), "/home/u");
    assert_eq!(outline(&d), ["s2/t3: p-t7", "sN/tb-t8: p-t8", "s1/t1: p-t9"], "adopted in address order, as herdr-app");
    upstream_reads(&d);
}

/// herdr-app adopts a labeled terminal as soon as it sees it, possibly between
/// a command's `terminal.run` and its document write. On that write's re-read
/// the command places the terminal itself: the other client's pane for it
/// goes, and the terminal ends up in exactly one pane (the command's).
#[test]
fn a_terminal_the_command_places_is_taken_out_of_a_peers_adoption() {
    let terms = terminals(vec![term("t1"), term("t2"), term("t4"), term("t5"), term("t9").space("sN").tab("tN")]);
    // What herdr-app's own `adopt` (window.rs) made of t9: a new unnamed space under
    // the label's id, its own random pane id.
    let mut d = parse(rich());
    let mut adopted = json_of(&d);
    adopted["spaces"].as_array_mut().unwrap().push(json!({"id": "sN", "name": "", "folder": "/home/u", "tabs": [
        {"id": "tN", "name": "", "root": {"id": "tN", "type": "row", "children": [
            {"id": "pa0d1e5f1a2b3c4d5e6f708192a3b4c5d", "type": "block", "content": {"terminal": "t9"}}]}}]}));
    d = parse(adopted);
    let r = edit::fold_reconcile(&mut d, &terms, &HashSet::from(["t9".to_owned()]), "/home/u");
    assert_eq!(r.taken_out, ["pa0d1e5f1a2b3c4d5e6f708192a3b4c5d"]);
    assert_eq!((r.closed_tabs.clone(), r.closed_spaces.clone()), (vec!["tN".to_owned()], vec!["sN".to_owned()]));
    // The command's block takes the peer's pane id: it stays valid.
    let pane = r.pane_id_for("t9", "pY");
    assert_eq!(pane, "pa0d1e5f1a2b3c4d5e6f708192a3b4c5d");
    assert_eq!(r.pane_id_for("t5", "pZ"), "pZ", "a terminal nobody else placed gets the command's fresh id");
    // workspace.create's own edit: the space under the same id, once.
    edit::add_space(&mut d, edit::new_space("sN", "named", "/n", edit::new_tab("tN", "", edit::terminal_pane(&pane, "t9"))));
    assert_eq!(outline(&d), ["s1/t1: p1,p2,p3", "s1/t2: p4", "s2/t3: p5", "sN/tN: pa0d1e5f1a2b3c4d5e6f708192a3b4c5d"]);
    assert_unknowns(&d);
    upstream_reads(&d);

    // A peer that split the tab's last pane for it (a known tab): pane.split puts it
    // where the command says, and the peer's split is undone.
    let mut v = rich();
    v["spaces"][0]["tabs"][1]["root"]["children"].as_array_mut().unwrap().push(json!({"id": "pPeer", "type": "block", "content": {"terminal": "t9"}}));
    let mut d = parse(v);
    let terms = terminals(vec![term("t1"), term("t2"), term("t4"), term("t5"), term("t9").space("s1").tab("t2")]);
    let r = edit::fold_reconcile(&mut d, &terms, &HashSet::from(["t9".to_owned()]), "/home/u");
    assert_eq!(r.taken_out, ["pPeer"]);
    assert!(r.closed_tabs.is_empty());
    edit::split_pane(&mut d, "p1", Axis::Row, None, edit::terminal_pane(&r.pane_id_for("t9", "pY"), "t9"), "sY").unwrap();
    assert_eq!(edit::placed(&d).iter().filter(|a| a.as_str() == "t9").count(), 1);
    assert_eq!(outline(&d), ["s1/t1: p1,pPeer,p2,p3", "s1/t2: p4", "s2/t3: p5"]);
    assert_unknowns(&d);
    // Without the terminal in `skip` (the view, other commands) nothing is taken out.
    let mut v = rich();
    v["spaces"][0]["tabs"][1]["root"]["children"].as_array_mut().unwrap().push(json!({"id": "pPeer", "type": "block", "content": {"terminal": "t9"}}));
    let mut d = parse(v);
    assert!(edit::fold_reconcile(&mut d, &terms, &HashSet::new(), "/home/u").is_empty());
}

/// A terminal a command adds by labels while the document is understood is
/// written where the reconcile would put it, under the command's own (herdr-app
/// form) ids: the view does not move, and the result's pane id is in the
/// document.
#[test]
fn a_terminal_added_by_labels_is_placed_as_the_reconcile_would() {
    let pane = edit::fresh_id("p");
    let container = edit::fresh_id("s");
    // tab.create unnamed / terminal.create into a new tab: a new tab at the end.
    let mut d = parse(rich());
    let a = edit::place_terminal(&mut d, "t9", "s2", Some("tNew"), "/x", &pane, &container);
    assert!((a.new_tab, a.new_workspace) == (true, false));
    assert_eq!(outline(&d), ["s1/t1: p1,p2,p3", "s1/t2: p4", "s2/t3: p5", format!("s2/tNew: {pane}").as_str()]);
    assert_unknowns(&d);
    // The same as the reconcile's own adoption, but for the ids.
    let mut by_reconcile = parse(rich());
    let terms = terminals(vec![term("t1"), term("t2"), term("t4"), term("t5"), term("t9").space("s2").tab("tNew")]);
    edit::fold_reconcile(&mut by_reconcile, &terms, &HashSet::new(), "/home/u");
    assert_eq!(json_of(&by_reconcile).to_string().replace("p-t9", &pane), json_of(&d).to_string());
    // terminal.create into a known tab: split to the right of its last pane
    // (t1's last pane p3 is in a column: the split makes a row container).
    let mut d = parse(rich());
    edit::place_terminal(&mut d, "t9", "s1", Some("t1"), "/x", &pane, &container);
    assert_eq!(outline(&d), [format!("s1/t1: p1,p2,p3,{pane}").as_str(), "s1/t2: p4", "s2/t3: p5"]);
    assert!(json_of(&d).to_string().contains(&format!("\"id\":\"{container}\"")), "the split container gets the command's id");
    assert_unknowns(&d);
    // workspace.create unnamed: a new unnamed space in the folder.
    let mut d = parse(rich());
    let a = edit::place_terminal(&mut d, "t9", "sNew", Some("tNew"), "/x", &pane, &container);
    assert!(a.new_workspace);
    let v = json_of(&d);
    assert_eq!((v["spaces"][2]["name"].clone(), v["spaces"][2]["folder"].clone()), (json!(""), json!("/x")));
    upstream_reads(&d);
}

/// Documents the real herdr-app 0.1.16 wrote (herdr-app-doc's fixture, captured
/// from a headless run on Linux): understood, and with every terminal live the fold
/// changes nothing (no stale pane, nothing to adopt), so a write keeps them as is.
#[test]
fn documents_written_by_herdr_app_are_understood_and_fold_to_themselves() {
    let all: Value = serde_json::from_str(include_str!("../../herdr-app-doc/tests/fixtures/herdr-app-0.1.16.json")).unwrap();
    for original in all["documents"].as_array().unwrap() {
        let hc_backend::document::DocState::Understood(mut d) = hc_backend::document::classify(original.clone()) else {
            panic!("not understood: {original}");
        };
        let live: Vec<_> = edit::placed(&d).into_iter().map(|a| term(&a)).collect();
        assert!(edit::fold_reconcile(&mut d, &terminals(live), &HashSet::new(), "/home/dev").is_empty());
        assert_eq!(&json_of(&d), original);
        upstream_reads(&d);
    }
}

#[test]
fn kill_trees_spare_labeled_children() {
    let terms = terminals(vec![
        term("t1"),
        term("t2").parent("t1"),
        term("t3").parent("t2"),
        term("t4").parent("t1").space("s1"),
        term("t5"),
    ]);
    let mut doomed = edit::kill_tree(&terms, &["t1".to_owned()]);
    doomed.sort();
    assert_eq!(doomed, ["t1", "t2", "t3"]);
}
