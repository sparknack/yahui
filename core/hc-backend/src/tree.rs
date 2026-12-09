//! Tree operations on the document's layout nodes, mirroring herdr-app
//! `src/layout.rs` (`Node::remove`, `remove_inner`, `collapse`, `split`,
//! `swap`) on the lossless types of `herdr-app-doc`, so that a write keeps
//! every field this crate does not know.

use herdr_app_doc::{Content, ContentKind, Node, Size};

pub const ROW: &str = "row";
pub const COLUMN: &str = "column";
pub const STACK: &str = "stack";
pub const BLOCK: &str = "block";

/// Split axis: `Row` puts panes side by side (Yahui "right"), `Column`
/// stacks them (Yahui "down").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

impl Axis {
    pub fn kind(self) -> &'static str {
        match self {
            Axis::Row => ROW,
            Axis::Column => COLUMN,
        }
    }
}

pub fn is_container(n: &Node) -> bool {
    matches!(n.kind.as_str(), ROW | COLUMN | STACK)
}

fn is_line(n: &Node) -> bool {
    matches!(n.kind.as_str(), ROW | COLUMN)
}

pub fn axis(n: &Node) -> Option<Axis> {
    match n.kind.as_str() {
        ROW => Some(Axis::Row),
        COLUMN => Some(Axis::Column),
        _ => None,
    }
}

pub fn id(n: &Node) -> &str {
    n.id.as_deref().unwrap_or("")
}

/// A block showing `content`.
pub fn block(id: &str, content: Content) -> Node {
    Node {
        id: Some(id.to_owned()),
        kind: BLOCK.into(),
        content: Some(content),
        ..Default::default()
    }
}

pub fn terminal_content(address: &str) -> Content {
    Content {
        terminal: Some(address.to_owned()),
        ..Default::default()
    }
}

pub fn container(id: &str, axis: Axis, children: Vec<Node>) -> Node {
    Node {
        id: Some(id.to_owned()),
        kind: axis.kind().into(),
        children: Some(children),
        ..Default::default()
    }
}

/// The terminal a block shows.
pub fn terminal_of(n: &Node) -> Option<&str> {
    match n.content.as_ref()?.kind() {
        ContentKind::Terminal(t) => Some(t),
        _ => None,
    }
}

/// herdr-app's `is_pane`: a block showing a terminal or a mod. Other block
/// contents (a tab or agent view) only appear in window layouts.
pub fn is_pane(n: &Node) -> bool {
    n.kind == BLOCK
        && n
            .content
            .as_ref()
            .is_some_and(|c| matches!(c.kind(), ContentKind::Terminal(_) | ContentKind::Mod(_)))
}

pub fn children_mut(n: &mut Node) -> Option<&mut Vec<Node>> {
    if is_container(n) {
        Some(n.children.get_or_insert_with(Vec::new))
    } else {
        None
    }
}

pub fn find<'a>(n: &'a Node, id: &str) -> Option<&'a Node> {
    if n.id.as_deref() == Some(id) {
        return Some(n);
    }
    n.children().iter().find_map(|c| find(c, id))
}

pub fn find_mut<'a>(n: &'a mut Node, id: &str) -> Option<&'a mut Node> {
    if n.id.as_deref() == Some(id) {
        return Some(n);
    }
    n.children.as_mut()?.iter_mut().find_map(|c| find_mut(c, id))
}

/// Every node depth first, self included.
pub fn walk(n: &Node) -> Vec<&Node> {
    let mut out = vec![n];
    for c in n.children() {
        out.extend(walk(c));
    }
    out
}

/// Blocks that are panes, in tree order.
pub fn panes(n: &Node) -> Vec<&Node> {
    walk(n).into_iter().filter(|n| is_pane(n)).collect()
}

/// Every block of the subtree, in tree order (whatever its content).
pub fn blocks(n: &Node) -> Vec<&Node> {
    walk(n).into_iter().filter(|n| n.kind == BLOCK).collect()
}

fn parent_id(n: &Node, id: &str) -> Option<String> {
    for c in n.children() {
        if c.id.as_deref() == Some(id) {
            return n.id.clone();
        }
        if let Some(p) = parent_id(c, id) {
            return Some(p);
        }
    }
    None
}

fn weight(s: &Option<Size>) -> Option<f64> {
    match s {
        Some(Size { px: Some(_), .. }) => None,
        Some(Size { weight: Some(w), .. }) => Some(*w),
        _ => Some(1.0),
    }
}

fn set_weight(s: &mut Option<Size>, w: f64) {
    let mut size = s.take().unwrap_or_default();
    size.weight = Some(w);
    size.px = None;
    *s = Some(size);
}

/// layout.rs `Node::remove`: removes node `id`; a row/column left with one
/// child gives way to it (which takes its slot's size), emptied rows and
/// columns vanish, stacks stay even empty.
pub fn remove(root: &mut Node, id: &str) -> Option<Node> {
    let removed = remove_inner(root, id)?;
    collapse(root);
    Some(removed)
}

fn remove_inner(node: &mut Node, id: &str) -> Option<Node> {
    let line = is_line(node);
    let stack = node.kind == STACK;
    let c = node.children.as_mut()?;
    if let Some(i) = c.iter().position(|n| n.id.as_deref() == Some(id)) {
        let removed = c.remove(i);
        // Its share goes back to the neighbor it was split from (the one
        // before it, else the next).
        if line
            && let Some(gone) = weight(&removed.size)
            && let Some(n) = c.get_mut(i.saturating_sub(1))
            && let Some(w) = weight(&n.size)
        {
            set_weight(&mut n.size, w + gone);
        }
        if stack && node.active.as_deref() == Some(id) {
            let c = node.children.as_ref().unwrap();
            node.active = c.get(i).or(c.last()).and_then(|n| n.id.clone());
        }
        return Some(removed);
    }
    node.children.as_mut()?.iter_mut().find_map(|n| remove_inner(n, id))
}

fn collapse(node: &mut Node) {
    let in_stack = node.kind == STACK;
    let Some(c) = node.children.as_mut() else { return };
    for n in c.iter_mut() {
        collapse(n);
    }
    if in_stack {
        return;
    }
    c.retain(|n| !(is_line(n) && n.children().is_empty()));
    for n in c.iter_mut() {
        if is_line(n) && n.children().len() == 1 {
            let size = n.size.take();
            let mut only = n.children.as_mut().unwrap().remove(0);
            only.size = size;
            *n = only;
        }
    }
}

/// layout.rs `Node::split`: puts `new` beside `target` along `axis` (after
/// it), reusing the parent when it runs along that axis, else wrapping the
/// target in a new container `container_id` that takes the target's slot
/// size. Upstream halves the target's share; `ratio` (Yahui's share of the
/// first, i.e. the target) splits it unevenly instead.
pub fn split(root: &mut Node, target: &str, axis: Axis, mut new: Node, container_id: &str, ratio: Option<f64>) -> bool {
    let r = ratio.filter(|r| *r > 0.0 && *r < 1.0).unwrap_or(0.5);
    if let Some(parent) = parent_id(root, target)
        && let Some(p) = find_mut(root, &parent)
        && self::axis(p) == Some(axis)
    {
        let c = p.children.as_mut().unwrap();
        let i = c.iter().position(|n| n.id.as_deref() == Some(target)).unwrap();
        let share = weight(&c[i].size).unwrap_or(1.0);
        if weight(&c[i].size).is_some() {
            set_weight(&mut c[i].size, share * r);
        }
        set_weight(&mut new.size, share * (1.0 - r));
        c.insert(i + 1, new);
        return true;
    }
    let Some(t) = find_mut(root, target) else { return false };
    let mut old = std::mem::take(t);
    let slot = old.size.take();
    if ratio.is_some() {
        set_weight(&mut old.size, r);
        set_weight(&mut new.size, 1.0 - r);
    }
    let mut wrapper = container(container_id, axis, vec![old, new]);
    wrapper.size = slot;
    *t = wrapper;
    true
}

/// layout.rs `Node::swap`: swaps two nodes' places (sizes stay with the places).
pub fn swap(root: &mut Node, a: &str, b: &str) -> bool {
    let (Some(na), Some(nb)) = (find(root, a).cloned(), find(root, b).cloned()) else { return false };
    if find(&na, b).is_some() || find(&nb, a).is_some() {
        return false;
    }
    let (sa, sb) = (na.size.clone(), nb.size.clone());
    let tmp = format!("\u{0}swap-{b}");
    if let Some(x) = find_mut(root, a) {
        *x = Node { size: sa, ..nb };
        x.id = Some(tmp.clone());
    }
    if let Some(y) = find_mut(root, b) {
        *y = Node { size: sb, ..na };
    }
    if let Some(x) = find_mut(root, &tmp) {
        x.id = Some(b.to_owned());
    }
    true
}

/// Puts `node` as the last child of a tab root (an empty tab, or one whose
/// root is a container without panes).
pub fn push_child(root: &mut Node, node: Node) -> bool {
    match children_mut(root) {
        Some(c) => {
            c.push(node);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(v: serde_json::Value) -> Node {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn split_reuses_a_parent_on_the_same_axis_and_halves_the_share() {
        let mut root = node(json!({"id":"t","type":"row","children":[
            {"id":"p","type":"block","content":{"terminal":"t1"}}]}));
        assert!(split(&mut root, "p", Axis::Row, block("p2", terminal_content("t2")), "s1", None));
        let v = serde_json::to_value(&root).unwrap();
        assert_eq!(v["children"][0]["size"], json!({"weight": 0.5}));
        assert_eq!(v["children"][1]["id"], "p2");
        assert_eq!(v["children"][1]["size"], json!({"weight": 0.5}));
        // Across the axis: wrapped in a column that takes the slot's size.
        assert!(split(&mut root, "p2", Axis::Column, block("p3", terminal_content("t3")), "s2", Some(0.25)));
        let v = serde_json::to_value(&root).unwrap();
        assert_eq!(v["children"][1]["id"], "s2");
        assert_eq!(v["children"][1]["type"], "column");
        assert_eq!(v["children"][1]["size"], json!({"weight": 0.5}));
        assert_eq!(v["children"][1]["children"][0]["size"], json!({"weight": 0.25}));
        assert_eq!(v["children"][1]["children"][1]["size"], json!({"weight": 0.75}));
    }

    #[test]
    fn remove_gives_the_share_back_and_collapses() {
        let mut root = node(json!({"id":"t","type":"row","children":[
            {"id":"p","type":"block","content":{"terminal":"t1"},"size":{"weight":0.5}},
            {"id":"s","type":"column","size":{"weight":0.5},"x":1,"children":[
                {"id":"p2","type":"block","content":{"terminal":"t2"}},
                {"id":"p3","type":"block","content":{"terminal":"t3"}}]}]}));
        remove(&mut root, "p3").unwrap();
        let v = serde_json::to_value(&root).unwrap();
        assert_eq!(v["children"][1]["id"], "p2", "a column with one child gives way to it");
        assert_eq!(v["children"][1]["size"], json!({"weight": 0.5}));
        remove(&mut root, "p2").unwrap();
        let v = serde_json::to_value(&root).unwrap();
        assert_eq!(v["children"].as_array().unwrap().len(), 1);
        assert_eq!(v["children"][0]["size"], json!({"weight": 1.0}));
    }

    #[test]
    fn swap_keeps_sizes_with_places_and_unknown_fields_with_nodes() {
        let mut root = node(json!({"id":"t","type":"row","children":[
            {"id":"a","type":"block","content":{"terminal":"t1"},"size":{"weight":0.3},"look":"x"},
            {"id":"b","type":"block","content":{"mod":"files"},"size":{"weight":0.7}}]}));
        assert!(swap(&mut root, "a", "b"));
        let v = serde_json::to_value(&root).unwrap();
        assert_eq!(v["children"][0]["id"], "b");
        assert_eq!(v["children"][0]["size"], json!({"weight": 0.3}));
        assert_eq!(v["children"][1]["id"], "a");
        assert_eq!(v["children"][1]["look"], "x");
        assert_eq!(v["children"][1]["size"], json!({"weight": 0.7}));
    }
}
