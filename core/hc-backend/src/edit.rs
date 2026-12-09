//! Pure transformations of the `herdr-app` document: the reconcile fold and
//! one edit per structural command. Each edit changes only what it must; all
//! other fields, known or not, stay as they were (they live in the `rest` maps
//! of herdr-app-doc's types and in nodes that are moved whole).
//!
//! Upstream references are herdr-app `src/model.rs` (spaces/tabs/panes),
//! `src/layout.rs` (tree) and `src/window.rs` (`reconcile`, `adopt`).

use std::collections::{BTreeSet, HashSet};

use herdr_app_doc::{Document, Node, Space, Tab};

use crate::terminals::{Terminals, is_live, live_cwd};
use crate::tree::{self, Axis};

pub const SPACE_LABEL: &str = herdr_app_doc::SPACE_LABEL;
pub const TAB_LABEL: &str = herdr_app_doc::TAB_LABEL;

/// Why an edit does not apply to the document as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The target is not in the document (any more): the layout changed.
    NotFound(String),
    /// The request cannot be expressed on this document.
    Invalid(String),
}

pub type EditResult<T> = Result<T, EditError>;

fn not_found(what: &str, id: &str) -> EditError {
    EditError::NotFound(format!("no {what} {id:?} in the layout"))
}

/// A random id like herdr-app's `Model::fresh_id` (`p`, `tb`, `sp`, `s` + 32 hex).
pub fn fresh_id(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{prefix}{:016x}{:016x}", random(), random())
}

/// The pane id a terminal gets when it is placed from its labels. Fixed per
/// terminal so that the view, the result of a label-only command and the
/// document written later agree.
pub fn adopted_pane_id(address: &str) -> String {
    format!("p-{address}")
}

/// The tab id for a terminal labeled with a space but no tab.
pub fn adopted_tab_id(address: &str) -> String {
    format!("tb-{address}")
}

fn adopted_container_id(pane: &str) -> String {
    format!("s-{pane}")
}

pub fn spaces_mut(doc: &mut Document) -> &mut Vec<Space> {
    doc.spaces.get_or_insert_with(Vec::new)
}

pub fn tabs(space: &Space) -> &[Tab] {
    space.tabs.as_deref().unwrap_or_default()
}

pub fn tabs_mut(space: &mut Space) -> &mut Vec<Tab> {
    space.tabs.get_or_insert_with(Vec::new)
}

fn sid(s: &Space) -> &str {
    s.id.as_deref().unwrap_or("")
}

fn tid(t: &Tab) -> &str {
    t.id.as_deref().unwrap_or("")
}

/// An empty tab root, as herdr-app reads a missing one (`mirror.rs` `empty_root`).
fn root_mut(tab: &mut Tab) -> &mut Node {
    let id = tab.id.clone().unwrap_or_default();
    tab.root.get_or_insert_with(|| tree::container(&id, Axis::Row, vec![]))
}

/// herdr-app `Tab::new`: a row (id = the tab's) holding one pane.
pub fn new_tab(id: &str, name: &str, pane: Node) -> Tab {
    Tab {
        id: Some(id.to_owned()),
        name: Some(name.to_owned()),
        root: Some(tree::container(id, Axis::Row, vec![pane])),
        rest: Default::default(),
    }
}

pub fn new_space(id: &str, name: &str, folder: &str, tab: Tab) -> Space {
    Space {
        id: Some(id.to_owned()),
        name: Some(name.to_owned()),
        folder: Some(folder.to_owned()),
        tabs: Some(vec![tab]),
        rest: Default::default(),
    }
}

pub fn terminal_pane(id: &str, address: &str) -> Node {
    tree::block(id, tree::terminal_content(address))
}

pub fn space_index(doc: &Document, id: &str) -> Option<usize> {
    doc.spaces().iter().position(|s| sid(s) == id)
}

pub fn tab_index(doc: &Document, tab: &str) -> Option<(usize, usize)> {
    doc.spaces()
        .iter()
        .enumerate()
        .find_map(|(si, s)| tabs(s).iter().position(|t| tid(t) == tab).map(|ti| (si, ti)))
}

/// The space and tab whose root holds node `id` (a pane block).
pub fn pane_index(doc: &Document, pane: &str) -> Option<(usize, usize)> {
    doc.spaces().iter().enumerate().find_map(|(si, s)| {
        tabs(s).iter().position(|t| t.root.as_ref().and_then(|r| tree::find(r, pane)).is_some_and(|n| n.kind == tree::BLOCK)).map(|ti| (si, ti))
    })
}

fn tab_mut(doc: &mut Document, (si, ti): (usize, usize)) -> &mut Tab {
    &mut tabs_mut(&mut spaces_mut(doc)[si])[ti]
}

/// The ids (space, tab) of a position.
pub fn ids_at(doc: &Document, (si, ti): (usize, usize)) -> (String, String) {
    let s = &doc.spaces()[si];
    (sid(s).to_owned(), tid(&tabs(s)[ti]).to_owned())
}

/// Floating blocks a newer herdr-app keeps in a tab's `floating` field
/// (#718, see herdr-app `mirror.rs` test `unknown_space_and_tab_fields_survive`):
/// each entry's `pane` is a node. Read only: this crate never edits them.
pub fn rest_floating(tab: &Tab) -> Vec<Node> {
    tab.rest
        .get("floating")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        .filter_map(|f| f.get("pane").cloned())
        .filter_map(|p| serde_json::from_value::<Node>(p).ok())
        .collect()
}

/// Every terminal a tab shows anywhere: its tree, blocks floating on nodes,
/// and the tab's own floating blocks. `(pane id, address)`.
pub fn tab_terminals(tab: &Tab) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(root) = &tab.root {
        out.extend(root.terminals().into_iter().map(|(p, a)| (p.to_owned(), a.to_owned())));
    }
    for node in rest_floating(tab) {
        out.extend(node.terminals().into_iter().map(|(p, a)| (p.to_owned(), a.to_owned())));
    }
    out
}

/// Every terminal the document shows.
pub fn placed(doc: &Document) -> HashSet<String> {
    doc.spaces().iter().flat_map(|s| tabs(s).iter()).flat_map(tab_terminals).map(|(_, a)| a).collect()
}

/// Whether a pane's terminal is gone for good, as herdr-app decides it
/// (`window.rs` `checked_closed`): no record (removed, or never here), or a
/// finished record that ended on its own or was killed. A terminal that
/// finished for another reason (server stop, holder lost, host shutdown,
/// stopped by restart) keeps its pane, as upstream does.
pub fn is_gone(terminals: &Terminals, address: &str) -> bool {
    match terminals.get(address) {
        None => true,
        Some(t) => !is_live(t) && matches!(t.reason.as_deref(), Some("exited" | "killed")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StalePane {
    pub workspace: String,
    pub tab: String,
    pub pane: String,
    pub terminal: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adoption {
    pub terminal: String,
    pub workspace: String,
    pub tab: String,
    pub pane: String,
    pub new_workspace: bool,
    pub new_tab: bool,
}

/// What reconciling the document against the terminals changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reconciled {
    pub stale: Vec<StalePane>,
    pub adopted: Vec<Adoption>,
    /// Tabs and spaces that closed because their last pane was stale.
    pub closed_tabs: Vec<String>,
    pub closed_spaces: Vec<String>,
    /// Panes another client made for a `skip` terminal (its reconcile
    /// adopted the terminal from its labels before this write), taken out.
    pub taken_out: Vec<String>,
    /// For each `skip` terminal with such a pane: the first one's id. The
    /// command places the terminal under this id, so the pane id the other
    /// client recorded (and maybe already shows) stays valid.
    pub taken_from: std::collections::BTreeMap<String, String>,
}

impl Reconciled {
    pub fn is_empty(&self) -> bool {
        self.stale.is_empty() && self.adopted.is_empty() && self.taken_out.is_empty()
    }

    /// The pane id a command gives the block it makes for `address`: the id of
    /// the pane another client had made for it (taken out by the fold), else
    /// `fresh`.
    pub fn pane_id_for(&self, address: &str, fresh: &str) -> String {
        self.taken_from.get(address).cloned().unwrap_or_else(|| fresh.to_owned())
    }
}

/// herdr-app's `reconcile` + `adopt` (window.rs ~2262–2370) applied to a
/// document: drops panes whose terminal is gone (closing a tab and space left
/// without panes, as `Model::remove_pane` does), then places every live
/// terminal labeled `herdr.space` that no pane shows. `skip`: terminals a
/// command is about to place itself; a pane another client already gave one
/// (herdr-app adopts a labeled terminal as soon as it sees it, possibly
/// between this command's `terminal.run` and its write) is removed, so the
/// command's own placement is the only one.
pub fn fold_reconcile(doc: &mut Document, terminals: &Terminals, skip: &HashSet<String>, home: &str) -> Reconciled {
    let mut out = Reconciled::default();
    // Stale panes, in document order.
    let mut stale = Vec::new();
    for s in doc.spaces() {
        for t in tabs(s) {
            let Some(root) = &t.root else { continue };
            for (pane, address) in root.terminals() {
                if is_gone(terminals, address) {
                    stale.push(StalePane { workspace: sid(s).into(), tab: tid(t).into(), pane: pane.into(), terminal: address.into() });
                }
            }
        }
    }
    for p in &stale {
        let Some(at) = tab_index(doc, &p.tab) else { continue };
        let in_tree = doc.spaces()[at.0].tabs.as_deref().unwrap_or_default()[at.1]
            .root
            .as_ref()
            .and_then(|r| tree::find(r, &p.pane))
            .is_some();
        if in_tree {
            if let Ok(r) = remove_pane(doc, &p.pane) {
                if r.tab_closed {
                    out.closed_tabs.push(p.tab.clone());
                }
                if r.space_closed {
                    out.closed_spaces.push(p.workspace.clone());
                }
            }
        } else {
            remove_float(root_mut(tab_mut(doc, at)), &p.pane);
        }
    }
    out.stale = stale;

    // Terminals the command places itself: no other pane for them.
    let doubles: Vec<(String, String)> =
        doc.spaces().iter().flat_map(|s| tabs(s).iter()).flat_map(tab_terminals).filter(|(_, a)| skip.contains(a)).collect();
    for (pane, address) in doubles {
        if let Ok(r) = remove_pane(doc, &pane) {
            out.taken_from.entry(address).or_insert_with(|| pane.clone());
            if r.tab_closed {
                out.closed_tabs.push(r.tab.clone());
            }
            if r.space_closed {
                out.closed_spaces.push(r.workspace.clone());
            }
            out.taken_out.push(pane);
        }
    }

    // Orphans: live, labeled, shown nowhere. Upstream sorts them by address.
    let shown = placed(doc);
    let mut orphans: Vec<_> = terminals
        .values()
        .filter(|t| is_live(t) && !shown.contains(&t.address) && !skip.contains(&t.address))
        .filter_map(|t| {
            let space = t.labels.get(SPACE_LABEL).filter(|s| !s.is_empty())?;
            let tab = t.labels.get(TAB_LABEL).filter(|s| !s.is_empty());
            Some((t.address.clone(), space.clone(), tab.cloned()))
        })
        .collect();
    orphans.sort();
    for (address, space, tab) in orphans {
        let folder = terminals.get(&address).map(|t| live_cwd(t).to_owned()).filter(|f| !f.is_empty()).unwrap_or_else(|| home.to_owned());
        out.adopted.push(adopt(doc, &address, &space, tab.as_deref(), &folder));
    }
    out
}

fn remove_float(root: &mut Node, id: &str) -> bool {
    if let Some(f) = root.floating.as_mut()
        && let Some(i) = f.iter().position(|f| f.id.as_deref() == Some(id))
    {
        f.remove(i);
        if f.is_empty() {
            root.floating = None;
        }
        return true;
    }
    root.children.as_mut().is_some_and(|c| c.iter_mut().any(|n| remove_float(n, id)))
}

fn unused_pane_id(doc: &Document, address: &str) -> String {
    let base = adopted_pane_id(address);
    let used = |id: &str| doc.spaces().iter().flat_map(|s| tabs(s).iter()).any(|t| t.root.as_ref().and_then(|r| tree::find(r, id)).is_some());
    if !used(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| !used(id)).unwrap()
}

/// herdr-app `adopt` (window.rs ~2330): puts a live terminal where its labels
/// say. An unknown space is made under the label's id, unnamed, in the
/// terminal's folder; an unknown tab is made in the space (at the end: there
/// is no selected tab here); a known tab gets the terminal split to the right
/// of its last pane.
pub fn adopt(doc: &mut Document, address: &str, space: &str, tab: Option<&str>, folder: &str) -> Adoption {
    let pane = unused_pane_id(doc, address);
    let container = adopted_container_id(&pane);
    place_terminal(doc, address, space, tab, folder, &pane, &container)
}

/// Puts a terminal where labels `space`/`tab` say, as [`adopt`] does, under
/// the given pane id (and container id, if the tab is split): what a command
/// writes for a terminal it adds by labels while the document is understood,
/// so the view does not move when the document records it.
pub fn place_terminal(doc: &mut Document, address: &str, space: &str, tab: Option<&str>, folder: &str, pane: &str, container: &str) -> Adoption {
    let pane = pane.to_owned();
    let block = terminal_pane(&pane, address);
    let mut wanted_tab = tab.map(str::to_owned).unwrap_or_else(|| adopted_tab_id(address));
    // A tab id that already names a tab in another space would be ambiguous.
    if let Some(at) = tab_index(doc, &wanted_tab)
        && ids_at(doc, at).0 != space
    {
        wanted_tab = adopted_tab_id(address);
    }
    let mut result = Adoption {
        terminal: address.into(),
        workspace: space.into(),
        tab: wanted_tab.clone(),
        pane: pane.clone(),
        new_workspace: false,
        new_tab: false,
    };
    let Some(si) = space_index(doc, space) else {
        spaces_mut(doc).push(new_space(space, "", folder, new_tab(&wanted_tab, "", block)));
        result.new_workspace = true;
        result.new_tab = true;
        return result;
    };
    let s = &mut spaces_mut(doc)[si];
    if let Some(t) = tabs_mut(s).iter_mut().find(|t| tid(t) == wanted_tab) {
        let root = root_mut(t);
        match tree::panes(root).last().map(|p| tree::id(p).to_owned()) {
            Some(last) => {
                tree::split(root, &last, Axis::Row, block, container, None);
            }
            None => {
                tree::push_child(root, block);
            }
        }
        return result;
    }
    tabs_mut(s).push(new_tab(&wanted_tab, "", block));
    result.new_tab = true;
    result
}

/// What closed with a removed pane.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovedPane {
    pub node: Node,
    pub workspace: String,
    pub tab: String,
    pub tab_closed: bool,
    pub space_closed: bool,
}

/// herdr-app `Model::remove_pane`: removes a pane; a tab left without panes
/// closes, and a space left without tabs closes.
pub fn remove_pane(doc: &mut Document, pane: &str) -> EditResult<RemovedPane> {
    let at = pane_index(doc, pane).ok_or_else(|| not_found("pane", pane))?;
    let (workspace, tab) = ids_at(doc, at);
    let t = tab_mut(doc, at);
    let root = root_mut(t);
    let node = tree::remove(root, pane).ok_or_else(|| not_found("pane", pane))?;
    let mut out = RemovedPane { node, workspace, tab: tab.clone(), tab_closed: false, space_closed: false };
    if tree::panes(root).is_empty() {
        out.tab_closed = true;
        out.space_closed = remove_tab(doc, &tab)?.1;
    }
    Ok(out)
}

/// herdr-app `Model::remove_tab`: returns the tab's terminals and whether its
/// space closed with it (a space without tabs closes).
pub fn remove_tab(doc: &mut Document, tab: &str) -> EditResult<(Vec<String>, bool)> {
    let (si, ti) = tab_index(doc, tab).ok_or_else(|| not_found("tab", tab))?;
    let s = &mut spaces_mut(doc)[si];
    let removed = tabs_mut(s).remove(ti);
    let addresses = tab_terminals(&removed).into_iter().map(|(_, a)| a).collect();
    let closed = tabs(s).is_empty();
    if closed {
        spaces_mut(doc).remove(si);
    }
    Ok((addresses, closed))
}

/// herdr-app `Model::remove_space`: returns its terminals.
pub fn remove_space(doc: &mut Document, space: &str) -> EditResult<Vec<String>> {
    let si = space_index(doc, space).ok_or_else(|| not_found("workspace", space))?;
    let s = spaces_mut(doc).remove(si);
    Ok(tabs(&s).iter().flat_map(tab_terminals).map(|(_, a)| a).collect())
}

pub fn add_space(doc: &mut Document, space: Space) {
    spaces_mut(doc).push(space);
}

/// Adds a tab at the end of its space (herdr-app `add_tab_unselected`: there
/// is no selected tab to put it after).
pub fn add_tab(doc: &mut Document, space: &str, tab: Tab) -> EditResult<()> {
    let si = space_index(doc, space).ok_or_else(|| not_found("workspace", space))?;
    tabs_mut(&mut spaces_mut(doc)[si]).push(tab);
    Ok(())
}

/// Empty name: named Herdr's way again (after its first terminal's folder).
pub fn rename_space(doc: &mut Document, space: &str, name: &str) -> EditResult<()> {
    let si = space_index(doc, space).ok_or_else(|| not_found("workspace", space))?;
    spaces_mut(doc)[si].name = Some(name.trim().to_owned());
    Ok(())
}

pub fn rename_tab(doc: &mut Document, tab: &str, name: &str) -> EditResult<()> {
    let at = tab_index(doc, tab).ok_or_else(|| not_found("tab", tab))?;
    tab_mut(doc, at).name = Some(name.trim().to_owned());
    Ok(())
}

/// A pane's title (a node's `title`); empty clears it.
pub fn rename_pane(doc: &mut Document, pane: &str, title: &str) -> EditResult<()> {
    let at = pane_index(doc, pane).ok_or_else(|| not_found("pane", pane))?;
    let root = root_mut(tab_mut(doc, at));
    let node = tree::find_mut(root, pane).ok_or_else(|| not_found("pane", pane))?;
    node.title = (!title.is_empty()).then(|| title.to_owned());
    Ok(())
}

/// Moves a space before another (None: to the end).
pub fn move_space(doc: &mut Document, space: &str, before: Option<&str>) -> EditResult<()> {
    let from = space_index(doc, space).ok_or_else(|| not_found("workspace", space))?;
    if before == Some(space) {
        return Ok(());
    }
    if let Some(b) = before {
        space_index(doc, b).ok_or_else(|| not_found("workspace", b))?;
    }
    let spaces = spaces_mut(doc);
    let s = spaces.remove(from);
    let to = before.and_then(|b| spaces.iter().position(|x| sid(x) == b)).unwrap_or(spaces.len());
    spaces.insert(to, s);
    Ok(())
}

/// Moves a tab before another tab of its space (None: to the end).
pub fn move_tab(doc: &mut Document, tab: &str, before: Option<&str>) -> EditResult<()> {
    let (si, ti) = tab_index(doc, tab).ok_or_else(|| not_found("tab", tab))?;
    if before == Some(tab) {
        return Ok(());
    }
    if let Some(b) = before {
        let (bs, _) = tab_index(doc, b).ok_or_else(|| not_found("tab", b))?;
        if bs != si {
            return Err(EditError::Invalid(format!("tab {b:?} is in another workspace: tabs move within their workspace")));
        }
    }
    let list = tabs_mut(&mut spaces_mut(doc)[si]);
    let t = list.remove(ti);
    let to = before.and_then(|b| list.iter().position(|x| tid(x) == b)).unwrap_or(list.len());
    list.insert(to, t);
    Ok(())
}

/// Splits pane `target` with `new` (`ratio`: the target's share).
pub fn split_pane(doc: &mut Document, target: &str, axis: Axis, ratio: Option<f64>, new: Node, container_id: &str) -> EditResult<(String, String)> {
    let at = pane_index(doc, target).ok_or_else(|| not_found("pane", target))?;
    let ids = ids_at(doc, at);
    let root = root_mut(tab_mut(doc, at));
    if !tree::split(root, target, axis, new, container_id, ratio) {
        return Err(not_found("pane", target));
    }
    Ok(ids)
}

/// Swaps two panes. In one tab this is herdr-app `Model::swap_panes` (sizes
/// stay with the places); across tabs the two blocks trade places the same
/// way. Returns the (space, tab) each pane ends up in: `(a's new place, b's
/// new place)`.
pub fn swap_panes(doc: &mut Document, a: &str, b: &str) -> EditResult<((String, String), (String, String))> {
    if a == b {
        return Err(EditError::Invalid("a pane cannot be swapped with itself".into()));
    }
    let at_a = pane_index(doc, a).ok_or_else(|| not_found("pane", a))?;
    let at_b = pane_index(doc, b).ok_or_else(|| not_found("pane", b))?;
    let (ids_a, ids_b) = (ids_at(doc, at_a), ids_at(doc, at_b));
    if at_a == at_b {
        let root = root_mut(tab_mut(doc, at_a));
        if !tree::swap(root, a, b) {
            return Err(EditError::Invalid("one pane holds the other".into()));
        }
        return Ok((ids_a.clone(), ids_a));
    }
    let na = tree::find(root_mut(tab_mut(doc, at_a)), a).cloned().unwrap();
    let nb = tree::find(root_mut(tab_mut(doc, at_b)), b).cloned().unwrap();
    {
        let x = tree::find_mut(root_mut(tab_mut(doc, at_a)), a).unwrap();
        *x = Node { size: x.size.take(), ..nb };
    }
    {
        let y = tree::find_mut(root_mut(tab_mut(doc, at_b)), b).unwrap();
        *y = Node { size: y.size.take(), ..na };
    }
    Ok((ids_b, ids_a))
}

/// Where `pane.move` puts a pane.
#[derive(Clone, Debug, PartialEq)]
pub enum Destination {
    /// Beside a pane of the tab (`axis`, after it), or after its last pane.
    Tab { tab: String, beside: Option<String>, axis: Axis },
    /// A new tab at the end of a space.
    NewTab { space: String, tab: String },
    /// A new space at the end.
    NewSpace { space: String, tab: String, folder: String },
}

/// Moves a pane (same id, the whole node with every field) to `dest`.
/// Removing it from its place closes a tab or space it leaves empty, as
/// `Model::remove_pane` does. Returns the (space, tab) it lands in.
pub fn move_pane(doc: &mut Document, pane: &str, dest: &Destination, container_id: &str) -> EditResult<(String, String)> {
    pane_index(doc, pane).ok_or_else(|| not_found("pane", pane))?;
    match dest {
        Destination::Tab { tab, beside, .. } => {
            tab_index(doc, tab).ok_or_else(|| not_found("tab", tab))?;
            if let Some(b) = beside {
                if b == pane {
                    return Err(EditError::Invalid("a pane cannot move beside itself".into()));
                }
                let at = pane_index(doc, b).ok_or_else(|| not_found("pane", b))?;
                if ids_at(doc, at).1 != *tab {
                    return Err(EditError::Invalid(format!("pane {b:?} is not in tab {tab:?}")));
                }
            }
        }
        Destination::NewTab { space, .. } => {
            space_index(doc, space).ok_or_else(|| not_found("workspace", space))?;
        }
        Destination::NewSpace { .. } => {}
    }
    // A pane alone in its tab, moving into a new tab of its own space: the
    // tab must not close under it. Work on a copy and check the target still exists.
    let mut work = doc.clone();
    let mut node = remove_pane(&mut work, pane)?.node;
    node.size = None;
    let landed = match dest {
        Destination::Tab { tab, beside, axis } => {
            let at = tab_index(&work, tab).ok_or_else(|| EditError::Invalid(format!("moving the pane closes tab {tab:?}")))?;
            let ids = ids_at(&work, at);
            let root = root_mut(tab_mut(&mut work, at));
            let target = beside.clone().or_else(|| tree::panes(root).last().map(|p| tree::id(p).to_owned()));
            let axis = if beside.is_some() { *axis } else { Axis::Row };
            match target {
                Some(t) => {
                    tree::split(root, &t, axis, node, container_id, None);
                }
                None => {
                    tree::push_child(root, node);
                }
            }
            ids
        }
        Destination::NewTab { space, tab } => {
            space_index(&work, space).ok_or_else(|| EditError::Invalid(format!("moving the pane closes workspace {space:?}")))?;
            add_tab(&mut work, space, new_tab(tab, "", node))?;
            (space.clone(), tab.clone())
        }
        Destination::NewSpace { space, tab, folder } => {
            add_space(&mut work, new_space(space, "", folder, new_tab(tab, "", node)));
            (space.clone(), tab.clone())
        }
    };
    *doc = work;
    Ok(landed)
}

/// `layout.set_ratio`: `path` walks the tab's layout as the binary tree
/// [`crate::arrange::SplitTree`] shows it (a row of n children is the first
/// child, then the rest). Sets the first part's share of that split, keeping
/// the other children's proportions.
pub fn set_ratio(doc: &mut Document, tab: &str, path: &[bool], ratio: f64) -> EditResult<()> {
    if !(ratio > 0.0 && ratio < 1.0) {
        return Err(EditError::Invalid(format!("ratio {ratio} is not between 0 and 1")));
    }
    let at = tab_index(doc, tab).ok_or_else(|| not_found("tab", tab))?;
    let root = root_mut(tab_mut(doc, at));
    let mut node = root;
    // Skip containers with one child (they show as that child).
    let mut start = 0usize;
    let mut steps = path.iter();
    loop {
        node = descend_single(node);
        let line = tree::axis(node).is_some();
        let n = node.children().len();
        if !line || n < 2 {
            return Err(EditError::NotFound(format!("no split at {path:?} in tab {tab:?}")));
        }
        // The split covers children[start..]; `first` is children[start].
        match steps.next() {
            None => break,
            Some(false) => {
                let c = &mut node.children.as_mut().unwrap()[start];
                node = c;
                start = 0;
            }
            Some(true) => {
                if n - start > 2 {
                    start += 1;
                } else {
                    let c = &mut node.children.as_mut().unwrap()[n - 1];
                    node = c;
                    start = 0;
                }
            }
        }
    }
    let children = node.children.as_mut().unwrap();
    let part = &mut children[start..];
    if part.iter().any(|c| c.size.as_ref().is_some_and(|s| s.px.is_some())) {
        return Err(EditError::Invalid("that split has a fixed pixel size".into()));
    }
    let w = |c: &Node| c.size.as_ref().and_then(|s| s.weight).unwrap_or(1.0);
    let total: f64 = part.iter().map(w).sum();
    let rest: f64 = part[1..].iter().map(w).sum();
    let first = ratio * total;
    let scale = if rest > 0.0 { (total - first) / rest } else { 0.0 };
    let set = |c: &mut Node, v: f64| {
        let mut s = c.size.take().unwrap_or_default();
        s.weight = Some(v);
        c.size = Some(s);
    };
    let others: Vec<f64> = part[1..].iter().map(|c| w(c) * scale).collect();
    set(&mut part[0], first);
    for (c, v) in part[1..].iter_mut().zip(others) {
        set(c, v);
    }
    Ok(())
}

fn descend_single(mut node: &mut Node) -> &mut Node {
    while tree::is_container(node) && node.children().len() == 1 {
        node = &mut node.children.as_mut().unwrap()[0];
    }
    node
}

/// The terminals of a set of tabs and their sub-agents that would be lost
/// with them: herdr-app `kill` (window.rs ~2836) ends a terminal's whole
/// tree, sparing children that have their own `herdr.space` label.
pub fn kill_tree(terminals: &Terminals, roots: &[String]) -> Vec<String> {
    let mut doomed: Vec<String> = roots.to_vec();
    let mut seen: BTreeSet<String> = roots.iter().cloned().collect();
    let mut i = 0;
    while i < doomed.len() {
        let parent = doomed[i].clone();
        for (addr, t) in terminals {
            let child = t.parent.as_deref() == Some(parent.as_str());
            let kept = t.labels.get(SPACE_LABEL).is_some_and(|s| !s.is_empty());
            if child && !kept && seen.insert(addr.clone()) {
                doomed.push(addr.clone());
            }
        }
        i += 1;
    }
    doomed
}
