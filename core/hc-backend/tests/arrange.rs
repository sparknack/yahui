//! `arrange`: every reconcile rule, table-driven where the shape allows.

mod common;

use common::*;
use hc_backend::arrange::{
    Arrangement, Axis, ContainerKind, Context, LayoutNode, Lifecycle, Origin, PaneContent, Size, SplitTree, arrange,
};
use hc_backend::document::{DocKind, DocState, classify};
use hc_backend::repo::RepoInfo;
use hc_backend::terminals::Terminals;
use serde_json::{Value, json};

fn cx() -> Context {
    Context { home: "/home/u".into(), ..Default::default() }
}

fn run(document: Value, terminals: &Terminals) -> Arrangement {
    arrange(&classify(document), terminals, &cx())
}

/// `space/tab: pane=terminal, ...` for every tab, in order.
fn outline(a: &Arrangement) -> Vec<String> {
    a.workspaces
        .iter()
        .flat_map(|w| {
            w.tabs.iter().map(move |t| {
                let panes: Vec<String> = t
                    .panes
                    .iter()
                    .map(|p| match &p.content {
                        PaneContent::Terminal { address } => format!("{}={address}", p.id),
                        PaneContent::Other { kind, name } => format!("{}={kind}:{}", p.id, name.clone().unwrap_or_default()),
                    })
                    .collect();
                format!("{}/{}: {}", w.id, t.id, panes.join(","))
            })
        })
        .collect()
}

#[test]
fn understood_document_with_nested_splits_and_a_mod_pane() {
    let d = doc(vec![space("s1", "work", "/w", vec![json!({"id": "t1", "name": "", "x_tab": 1, "root": {
        "id": "t1", "type": "row", "children": [
            {"id": "p1", "type": "block", "content": {"terminal": "t1"}, "size": {"weight": 0.25}, "title": "shell"},
            {"id": "c1", "type": "column", "size": {"weight": 0.75}, "children": [
                {"id": "p2", "type": "block", "content": {"terminal": "t2"}, "size": {"weight": 2.0}},
                {"id": "p3", "type": "block", "content": {"mod": "files", "props": {"path": "/w"}}, "size": {"weight": 1.0}},
                {"id": "p4", "type": "block", "content": {"terminal": "t3"}, "size": {"px": 120.0}}
            ]}
        ]}})])]);
    let terms = terminals(vec![term("t1").space("s1").tab("t1"), term("t2"), term("t3")]);
    let a = run(d, &terms);
    assert_eq!(a.document, DocKind::Understood);
    assert!(a.pending.is_empty());
    assert_eq!(outline(&a), ["s1/t1: p1=t1,p2=t2,p3=mod:files,p4=t3"]);
    let w = &a.workspaces[0];
    assert_eq!((w.name.as_deref(), w.display_name.as_str(), w.origin), (Some("work"), "work", Origin::Document));
    let t = &w.tabs[0];
    assert_eq!((t.name.as_deref(), t.display_name.as_str()), (None, "1"));
    assert_eq!(t.panes[0].title.as_deref(), Some("shell"));
    let LayoutNode::Container { kind: ContainerKind::Row, children, .. } = t.layout.as_ref().unwrap() else { panic!() };
    assert_eq!(children[0].size(), Some(Size::Weight(0.25)));
    let LayoutNode::Container { kind: ContainerKind::Column, children: col, .. } = &children[1] else { panic!() };
    assert_eq!(col[2].size(), Some(Size::Px(120.0)));
    // The binary form: row(p1 | column(p2 | (p3 | p4))).
    let SplitTree::Split { axis: Axis::Row, ratio, first, second } = t.layout.as_ref().unwrap().to_split_tree() else { panic!() };
    assert_eq!(ratio, 0.25);
    assert_eq!(*first, SplitTree::Pane("p1".into()));
    let SplitTree::Split { axis: Axis::Column, ratio, second: rest, .. } = *second else { panic!() };
    assert_eq!(ratio, 0.5, "2 / (2 + 1 + 1): a px child counts as weight 1");
    let SplitTree::Split { ratio, .. } = *rest else { panic!() };
    assert_eq!(ratio, 0.5);
    assert!(a.unplaced.is_empty() && a.children_of.is_empty());
}

#[test]
fn stale_panes_are_dropped_from_the_view_and_reported() {
    struct Case {
        name: &'static str,
        terminals: Terminals,
        outline: Vec<&'static str>,
        stale: Vec<&'static str>,
    }
    let d = || {
        doc(vec![
            space("s1", "a", "/a", vec![tab("t1", "", vec![pane("p1", "t1"), pane("p2", "t2")]), tab("t2", "", vec![pane("p3", "t3")])]),
            space("s2", "b", "/b", vec![tab("t3", "", vec![pane("p4", "t4")])]),
        ])
    };
    let cases = vec![
        Case {
            name: "all live",
            terminals: terminals(vec![term("t1"), term("t2"), term("t3"), term("t4")]),
            outline: vec!["s1/t1: p1=t1,p2=t2", "s1/t2: p3=t3", "s2/t3: p4=t4"],
            stale: vec![],
        },
        Case {
            name: "exited and killed terminals lose their pane; a tab and a space left empty close",
            terminals: terminals(vec![term("t1"), term("t2").finished("exited"), term("t3").finished("killed"), term("t4").finished("exited")]),
            outline: vec!["s1/t1: p1=t1"],
            stale: vec!["p2", "p3", "p4"],
        },
        Case {
            name: "a removed terminal (no record) is gone",
            terminals: terminals(vec![term("t1"), term("t3"), term("t4")]),
            outline: vec!["s1/t1: p1=t1", "s1/t2: p3=t3", "s2/t3: p4=t4"],
            stale: vec!["p2"],
        },
        Case {
            name: "other endings keep their pane (as herdr-app's checked_closed)",
            terminals: terminals(vec![term("t1"), term("t2").finished("server_stop"), term("t3").finished("holder_lost"), term("t4")]),
            outline: vec!["s1/t1: p1=t1,p2=t2", "s1/t2: p3=t3", "s2/t3: p4=t4"],
            stale: vec![],
        },
    ];
    for c in cases {
        let a = run(d(), &c.terminals);
        assert_eq!(outline(&a), c.outline, "{}", c.name);
        let stale: Vec<&str> = a.pending.stale_panes.iter().map(|p| p.pane.as_str()).collect();
        assert_eq!(stale, c.stale, "{}", c.name);
        assert!(a.pending.adoptions.is_empty(), "{}", c.name);
    }
    // A finished terminal whose pane is gone is unplaced until removed.
    let a = run(d(), &terminals(vec![term("t1"), term("t2").finished("exited"), term("t3"), term("t4")]));
    assert_eq!(a.unplaced, ["t2"]);
    assert_eq!(a.terminals["t2"].lifecycle, Lifecycle::Finished);
}

#[test]
fn labeled_terminals_are_placed_like_herdr_app_adopts_them() {
    struct Case {
        name: &'static str,
        terminal: common::TermBuilder,
        outline: Vec<&'static str>,
        new_workspace: bool,
        new_tab: bool,
    }
    let base = || doc(vec![
        space("s1", "a", "/a", vec![tab("t1", "", vec![pane("p1", "t1")])]),
        space("s2", "b", "/b", vec![tab("t2", "", vec![pane("p2", "t2")])]),
    ]);
    let cases = vec![
        Case {
            name: "known space and tab: split right of the tab's last pane",
            terminal: term("t9").space("s1").tab("t1"),
            outline: vec!["s1/t1: p1=t1,p-t9=t9", "s2/t2: p2=t2"],
            new_workspace: false,
            new_tab: false,
        },
        Case {
            name: "known space, unknown tab id: a new tab under the label's id",
            terminal: term("t9").space("s1").tab("tX"),
            outline: vec!["s1/t1: p1=t1", "s1/tX: p-t9=t9", "s2/t2: p2=t2"],
            new_workspace: false,
            new_tab: true,
        },
        Case {
            name: "known space, no tab label: a new tab of its own",
            terminal: term("t9").space("s2"),
            outline: vec!["s1/t1: p1=t1", "s2/t2: p2=t2", "s2/tb-t9: p-t9=t9"],
            new_workspace: false,
            new_tab: true,
        },
        Case {
            name: "unknown space id: a new unnamed workspace at the end",
            terminal: term("t9").space("sZ").tab("tZ"),
            outline: vec!["s1/t1: p1=t1", "s2/t2: p2=t2", "sZ/tZ: p-t9=t9"],
            new_workspace: true,
            new_tab: true,
        },
        Case {
            name: "a tab label naming a tab of another space does not cross spaces",
            terminal: term("t9").space("s1").tab("t2"),
            outline: vec!["s1/t1: p1=t1", "s1/tb-t9: p-t9=t9", "s2/t2: p2=t2"],
            new_workspace: false,
            new_tab: true,
        },
    ];
    for c in cases {
        let terms = terminals(vec![term("t1"), term("t2"), c.terminal]);
        let a = run(base(), &terms);
        assert_eq!(outline(&a), c.outline, "{}", c.name);
        let ad = &a.pending.adoptions;
        assert_eq!(ad.len(), 1, "{}", c.name);
        assert_eq!((ad[0].new_workspace, ad[0].new_tab), (c.new_workspace, c.new_tab), "{}", c.name);
        assert!(a.unplaced.is_empty(), "{}", c.name);
    }

    // The split shows in the layout, with herdr-app's halving.
    let a = run(base(), &terminals(vec![term("t1"), term("t2"), term("t9").space("s1").tab("t1")]));
    let t = &a.workspaces[0].tabs[0];
    let SplitTree::Split { ratio, .. } = t.layout.as_ref().unwrap().to_split_tree() else { panic!() };
    assert_eq!(ratio, 0.5);
    assert_eq!(t.origin, Origin::Document);

    // A new unnamed workspace: its folder is the terminal's live folder, and it
    // is named after it.
    let a = run(base(), &terminals(vec![term("t1"), term("t2"), term("t9").space("sZ").cwd("/src/old").foreground_cwd("/src/proj")]));
    let w = a.workspace("sZ").unwrap();
    assert_eq!((w.name.as_deref(), w.folder.as_str(), w.display_name.as_str(), w.origin), (None, "/src/proj", "proj", Origin::Labels));
}

#[test]
fn finished_labeled_terminals_are_not_placed() {
    let a = run(doc(vec![]), &terminals(vec![term("t1").space("s1").tab("t1").finished("exited")]));
    assert!(a.workspaces.is_empty());
    assert_eq!(a.unplaced, ["t1"]);
}

#[test]
fn sub_agents_and_unplaced_terminals() {
    let terms = terminals(vec![
        term("t1").space("s1").tab("t1"),
        term("t2").parent("t1"),
        term("t3").parent("t2"),
        term("t4").parent("t1").space("s1").tab("t1"),
        term("t5"),
        term("t6").parent("mac/t3"),
        term("t7").parent("t99"),
    ]);
    let a = run(doc(vec![space("s1", "", "/a", vec![tab("t1", "", vec![pane("p1", "t1")])])]), &terms);
    assert_eq!(outline(&a), ["s1/t1: p1=t1,p-t4=t4"], "a child with its own label is placed by it");
    assert_eq!(a.children_of["t1"], ["t2"]);
    assert_eq!(a.children_of["t2"], ["t3"], "grandchildren sit under their own parent");
    assert_eq!(a.children_of["mac/t3"], ["t6"], "a parent on another machine");
    assert_eq!(a.children_of["t99"], ["t7"], "a parent that is gone");
    assert_eq!(a.unplaced, ["t5"]);
    assert_eq!(a.terminals["t2"].parent.as_deref(), Some("t1"));
}

#[test]
fn without_an_understood_document_the_hierarchy_comes_from_labels() {
    let terms = terminals(vec![
        term("t1").space("s1").tab("ta"),
        term("t2").space("s1").tab("ta"),
        term("t3").space("s1").tab("tb"),
        term("t4").space("s2"),
        term("t5").parent("t1"),
        term("t6"),
    ]);
    let not_understood = json!({"spaces": [{"id": "s1", "tabs": [{"id": "ta", "root": {"id": "ta", "type": "grid"}}]}]});
    for (name, d) in [("missing", Value::Null), ("not understood", not_understood)] {
        let state = classify(d);
        let a = arrange(&state, &terms, &cx());
        assert_eq!(outline(&a), ["s1/ta: p-t1=t1,p-t2=t2", "s1/tb: p-t3=t3", "s2/tb-t4: p-t4=t4"], "{name}");
        assert!(a.workspaces.iter().flat_map(|w| &w.tabs).all(|t| t.layout.is_none()), "{name}: no splits");
        assert!(a.workspaces.iter().all(|w| w.origin == Origin::Labels && w.name.is_none()), "{name}");
        assert_eq!(a.children_of["t1"], ["t5"], "{name}");
        assert_eq!(a.unplaced, ["t6"], "{name}");
        assert_eq!(a.pending.adoptions.len(), 4, "{name}");
        match name {
            "missing" => assert_eq!(a.document, DocKind::Missing),
            _ => assert!(matches!(a.document, DocKind::NotUnderstood(_))),
        }
    }
}

#[test]
fn unknown_fields_do_not_disturb_the_view() {
    let d = json!({"x_doc": {"a": 1}, "spaces": [{"id": "s1", "name": "", "folder": "/a", "x_space": true, "tabs": [
        {"id": "t1", "name": "main", "x_tab": [1], "floating": [{"pane": {"id": "q", "type": "block", "content": {"terminal": "t2"}}, "rect": [0, 0, 1, 1]}],
         "root": {"id": "t1", "type": "row", "x_node": "y", "children": [
            {"id": "p1", "type": "block", "content": {"terminal": "t1", "x_content": 2}, "size": {"weight": 1, "x_size": 3}}]}}]}]});
    let a = run(d, &terminals(vec![term("t1"), term("t2")]));
    assert_eq!(a.document, DocKind::Understood);
    assert_eq!(outline(&a), ["s1/t1: p1=t1,q=t2"]);
    let t = &a.workspaces[0].tabs[0];
    assert!(t.panes[1].floating, "the tab's own floating blocks are panes, outside the layout");
    assert_eq!(t.layout.as_ref().unwrap().pane_ids(), ["p1"]);
    assert!(a.pending.is_empty(), "a terminal in a floating block is placed");
}

#[test]
fn non_terminal_panes_of_every_kind() {
    let d = doc(vec![space("s1", "", "/a", vec![tab("t1", "", vec![
        json!({"id": "a", "type": "block", "content": {"mod": "diff", "props": {}}}),
        json!({"id": "b", "type": "block", "content": {"tab": "active"}}),
        json!({"id": "c", "type": "block", "content": {"agent": "focused"}}),
        json!({"id": "d", "type": "block", "content": {"context": "x"}}),
    ])])]);
    let a = run(d, &Terminals::new());
    assert_eq!(outline(&a), ["s1/t1: a=mod:diff,b=tab:active,c=agent:focused,d=tab:x"]);
}

#[test]
fn workspace_names() {
    let repo = |top: &str| RepoInfo {
        repo_key: "/src/r".into(),
        repo_name: "r".into(),
        branch: Some("main".into()),
        is_linked_worktree: top != "/src/r",
        checkout_path: top.into(),
    };
    let mut cx = cx();
    cx.repos.insert("/src/r/sub".into(), Some(repo("/src/r")));
    cx.repos.insert("/wt/feature".into(), Some(repo("/wt/feature")));
    cx.repos.insert("/plain".into(), None);
    let d = doc(vec![
        space("named", "Mine", "/x", vec![tab("t1", "", vec![pane("p1", "t1")])]),
        space("inrepo", "", "/x", vec![tab("t2", "", vec![pane("p2", "t2")])]),
        space("worktree", "", "/x", vec![tab("t3", "", vec![pane("p3", "t3")])]),
        space("plain", "", "/x", vec![tab("t4", "", vec![pane("p4", "t4")])]),
        space("home", "", "/x", vec![tab("t5", "", vec![pane("p5", "t5")])]),
        space("empty", "", "/made/here", vec![json!({"id": "t6", "name": "", "root": {"id": "t6", "type": "row", "children": []}})]),
        space("unknown", "", "/x", vec![tab("t7", "", vec![pane("p7", "t7")])]),
    ]);
    let terms = terminals(vec![
        term("t1").cwd("/src/r/sub"),
        term("t2").cwd("/src/r/sub"),
        term("t3").cwd("/wt/feature"),
        term("t4").cwd("/plain"),
        term("t5").cwd("/home/u/"),
        term("t7").cwd("/not/asked/yet"),
    ]);
    let a = arrange(&classify(d), &terms, &cx);
    let names: Vec<(&str, &str)> = a.workspaces.iter().map(|w| (w.id.as_str(), w.display_name.as_str())).collect();
    assert_eq!(names, [
        ("named", "Mine"),
        ("inrepo", "r"),
        ("worktree", "feature"),
        ("plain", "plain"),
        ("home", "~"),
        ("empty", "here"),
        ("unknown", "yet"),
    ]);
    assert!(a.workspace("worktree").unwrap().repo.as_ref().unwrap().is_linked_worktree);
    assert_eq!(a.workspace("plain").unwrap().repo, None);
    let empty = a.workspace("empty").unwrap();
    assert!(empty.tabs[0].panes.is_empty() && empty.tabs[0].layout.is_none(), "an empty tab stays");
}

#[test]
fn terminal_facts() {
    let terms = terminals(vec![
        term("t1").status("blocked", Some("permission")).set("title", json!("claude")).set("turn", json!(3)).set("name", json!("agent"))
            .foreground_cwd("/w/sub").set("keep", json!(true)),
        term("t2").set("state", json!("live")).set("reason", json!("signaled")).set("pid", Value::Null),
    ]);
    let a = run(Value::Null, &terms);
    let t = &a.terminals["t1"];
    let s = t.status.as_ref().unwrap();
    assert_eq!((s.state.as_str(), s.reason.as_deref(), s.app.as_str()), ("blocked", Some("permission"), "claude"));
    assert_eq!((t.title.as_str(), t.turn, t.name.as_deref(), t.foreground_cwd.as_deref(), t.keep), ("claude", 3, Some("agent"), Some("/w/sub"), true));
    assert_eq!((t.cols, t.rows), (80, 24));
    let lost = &a.terminals["t2"];
    assert_eq!((lost.lifecycle, lost.reason.as_deref()), (Lifecycle::Live, Some("signaled")), "a kept, lost terminal stays live");
}

#[test]
fn not_understood_documents_classify_as_such() {
    let state = classify(json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"id": "t", "type": "row", "children": [{"id": "p", "type": "block", "content": {"hologram": 1}}]}}]}]}));
    assert!(matches!(state, DocState::NotUnderstood { .. }));
}
