//! Documents the real herdr-app wrote (official 0.1.16 release, headless on
//! Linux), verbatim: this crate reads them, writes
//! them back unchanged, and finds them valid.

use herdr_app_doc::{ContentKind, Document};
use serde_json::Value;

fn fixtures() -> Vec<Value> {
    let all: Value = serde_json::from_str(include_str!("fixtures/herdr-app-0.1.16.json")).unwrap();
    all["documents"].as_array().unwrap().clone()
}

#[test]
fn documents_written_by_herdr_app_0_1_16_read_and_write_back_unchanged() {
    for original in fixtures() {
        let doc: Document = serde_json::from_value(original.clone()).unwrap();
        assert_eq!(serde_json::to_value(&doc).unwrap(), original);
        assert_eq!(doc.validate(), Ok(()));
        for space in doc.spaces() {
            assert!(space.id.as_deref().is_some_and(|id| id.starts_with("sp") && id.len() == 34), "{space:?}");
            for tab in space.tabs.as_deref().unwrap() {
                let root = tab.root.as_ref().unwrap();
                // The root is a row under the tab's own id; blocks show terminals.
                assert_eq!((root.id.as_deref(), root.kind.as_str()), (tab.id.as_deref(), "row"));
                for (pane, terminal) in root.terminals() {
                    assert!(pane.starts_with('p') && pane.len() == 33, "{pane}");
                    assert!(terminal.starts_with('t'), "{terminal}");
                }
                root.walk(&mut |n| {
                    if let Some(c) = &n.content {
                        assert!(matches!(c.kind(), ContentKind::Terminal(_)), "{c:?}");
                    }
                });
            }
        }
    }
}

#[test]
fn a_split_across_the_axis_is_a_nested_container_without_child_sizes() {
    // pane.split right, then down on the new pane: the row's two children get 0.5,
    // the column that wraps the second takes its slot (0.5), its children none.
    let doc: Document = serde_json::from_value(fixtures()[0].clone()).unwrap();
    let root = doc.spaces()[0].tabs.as_deref().unwrap()[0].root.as_ref().unwrap();
    let weights: Vec<Option<f64>> = root.children().iter().map(|c| c.size.as_ref().and_then(|s| s.weight)).collect();
    assert_eq!(weights, [Some(0.5), Some(0.5)]);
    let column = &root.children()[1];
    assert_eq!(column.kind, "column");
    assert!(column.id.as_deref().is_some_and(|id| id.starts_with('s') && id.len() == 33));
    assert!(column.children().iter().all(|c| c.size.is_none()));
}
