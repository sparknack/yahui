//! The `herdr-app` document as read from the core, classified before use
//! (02.05 "降级"): missing, understood (safe to edit and write back), or
//! not understood (read-only: shown through labels, never written).

use std::collections::HashSet;

use herdr_app_doc::{ContentKind, Document};
use serde_json::Value;

use crate::tree;

/// What `doc.get {name: "herdr-app"}` returned, classified.
#[derive(Clone, Debug, PartialEq)]
pub enum DocState {
    /// Never written, or deleted (`value: null`).
    Missing,
    Understood(Document),
    /// Valid JSON this crate cannot safely edit; `raw` is kept for diagnostics.
    NotUnderstood { reason: String, raw: Value },
}

/// A document and the version it was read at (the compare-and-set token).
#[derive(Clone, Debug, PartialEq)]
pub struct DocSnapshot {
    pub state: DocState,
    pub version: u64,
}

impl Default for DocSnapshot {
    fn default() -> Self {
        DocSnapshot { state: DocState::Missing, version: 0 }
    }
}

impl DocState {
    pub fn kind(&self) -> DocKind {
        match self {
            DocState::Missing => DocKind::Missing,
            DocState::Understood(_) => DocKind::Understood,
            DocState::NotUnderstood { reason, .. } => DocKind::NotUnderstood(reason.clone()),
        }
    }

    pub fn document(&self) -> Option<&Document> {
        match self {
            DocState::Understood(d) => Some(d),
            _ => None,
        }
    }
}

/// [`DocState`] without the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocKind {
    Missing,
    Understood,
    NotUnderstood(String),
}

/// Classifies a `doc.get` value.
///
/// Understood means: herdr-app-doc parses it and `validate()` passes, and on
/// top of that (checks of this crate, all things herdr-app itself relies on
/// when it edits the layout):
/// - every space and tab has a non-empty id, unique in the document;
/// - every block has content of a kind herdr-app knows (herdr-app `layout.rs`
///   `Content` is an untagged enum: anything else fails its whole read, so
///   herdr-app itself would not understand the document either);
/// - node ids are unique within a tab, and block ids across the document
///   (herdr-app finds panes by id in every tab);
/// - a tab's root is a container (herdr-app `Tab::with_pane` always makes
///   one; splits and removals assume it).
pub fn classify(value: Value) -> DocState {
    if value.is_null() {
        return DocState::Missing;
    }
    let doc: Document = match serde_json::from_value(value.clone()) {
        Ok(d) => d,
        Err(e) => return DocState::NotUnderstood { reason: format!("does not parse: {e}"), raw: value },
    };
    if let Err(e) = doc.validate() {
        return DocState::NotUnderstood { reason: format!("invalid layout: {e:?}"), raw: value };
    }
    match check(&doc) {
        Ok(()) => DocState::Understood(doc),
        Err(reason) => DocState::NotUnderstood { reason, raw: value },
    }
}

fn check(doc: &Document) -> Result<(), String> {
    let mut spaces = HashSet::new();
    let mut tabs = HashSet::new();
    // herdr-app finds a pane by id across every tab (model.rs `address_of`,
    // `tab_of`): the same block id in two tabs is ambiguous to it.
    let mut blocks: HashSet<&str> = HashSet::new();
    for space in doc.spaces() {
        let id = space.id.as_deref().unwrap_or("");
        if id.is_empty() {
            return Err("a space has no id".into());
        }
        if !spaces.insert(id) {
            return Err(format!("space id {id:?} is used twice"));
        }
        for tab in space.tabs.as_deref().unwrap_or_default() {
            let tid = tab.id.as_deref().unwrap_or("");
            if tid.is_empty() {
                return Err(format!("a tab of space {id:?} has no id"));
            }
            if !tabs.insert(tid) {
                return Err(format!("tab id {tid:?} is used twice"));
            }
            let Some(root) = &tab.root else { continue };
            if !tree::is_container(root) {
                return Err(format!("tab {tid:?}: its root is a {:?}, not a container", root.kind));
            }
            let mut ids = HashSet::new();
            for node in tree::walk(root) {
                if let Some(content) = &node.content
                    && content.kind() == ContentKind::Unknown
                {
                    return Err(format!("tab {tid:?}: block {:?} has content of an unknown kind", tree::id(node)));
                }
                for float in node.floating.as_deref().unwrap_or_default() {
                    if float.content.as_ref().is_some_and(|c| c.kind() == ContentKind::Unknown) {
                        return Err(format!("tab {tid:?}: a floating block has content of an unknown kind"));
                    }
                }
                let nid = tree::id(node);
                if node.kind == tree::BLOCK && nid.is_empty() {
                    return Err(format!("tab {tid:?}: a block has no id"));
                }
                if !nid.is_empty() && nid != tid && !ids.insert(nid.to_owned()) {
                    return Err(format!("tab {tid:?}: node id {nid:?} is used twice"));
                }
                if node.kind == tree::BLOCK && !blocks.insert(nid) {
                    return Err(format!("tab {tid:?}: pane id {nid:?} is also used in another tab"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classification() {
        assert_eq!(classify(Value::Null), DocState::Missing);
        assert!(matches!(classify(json!({"spaces": []})), DocState::Understood(_)));
        assert!(matches!(classify(json!({"x": 1})), DocState::Understood(_)), "unknown top-level fields are fine");
        for (bad, why) in [
            (json!([1, 2]), "not an object"),
            (json!({"spaces": 3}), "spaces not a list"),
            (json!({"spaces": [{"tabs": []}]}), "space without id"),
            (json!({"spaces": [{"id": "s"}, {"id": "s"}]}), "duplicate space"),
            (json!({"spaces": [{"id": "s", "tabs": [{"id": "t"}, {"id": "t"}]}]}), "duplicate tab"),
            (json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"id": "t", "type": "grid", "children": []}}]}]}), "unknown node type"),
            (json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"id": "t", "type": "row", "children": [
                {"id": "p", "type": "block", "content": {"hologram": 1}}]}}]}]}), "unknown content"),
            (json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"id": "p", "type": "block", "content": {"terminal": "t1"}}}]}]}), "block root"),
            (json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"id": "t", "type": "row", "children": [
                {"id": "p", "type": "block", "content": {"terminal": "t1"}},
                {"id": "p", "type": "block", "content": {"terminal": "t2"}}]}}]}]}), "duplicate pane"),
            (json!({"spaces": [{"id": "s", "tabs": [
                {"id": "t", "root": {"id": "t", "type": "row", "children": [{"id": "p", "type": "block", "content": {"terminal": "t1"}}]}},
                {"id": "u", "root": {"id": "u", "type": "row", "children": [{"id": "p", "type": "block", "content": {"terminal": "t2"}}]}}]}]}),
             "the same pane id in two tabs"),
        ] {
            assert!(matches!(classify(bad.clone()), DocState::NotUnderstood { .. }), "{why}: {bad}");
        }
    }
}
