//! The arrangement: what Yahui shows for this core, computed from the
//! document and the local terminals by herdr-app's reconcile rules
//! (02.05 "对账"; herdr-app `window.rs` `reconcile`/`adopt`/`checked_closed`).
//!
//! `arrange` is pure. It applies the reconcile to a copy of the document
//! ([`crate::edit::fold_reconcile`]) and shows the result; it never writes.
//! What the reconcile changed is reported in [`Pending`], and the next
//! structural write folds the same changes into the document.

use std::collections::{BTreeMap, HashMap, HashSet};

use herdr_app_doc::{ContentKind, Document, Node};

use crate::document::{DocKind, DocState};
use crate::edit::{self, Adoption, StalePane};
use crate::repo::RepoInfo;
use crate::terminals::{self, Terminals, is_live, live_cwd};
use crate::tree;

pub use crate::tree::Axis;

/// What arrange needs besides the document and the terminals.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// This user's home folder: an unnamed workspace in it is called `~`, and
    /// a terminal placed from labels with no folder starts there.
    pub home: String,
    /// Repository facts by folder, as far as git has answered: `None` means
    /// "not in a repository", a missing key "not asked yet".
    pub repos: HashMap<String, Option<RepoInfo>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub document: DocKind,
    pub workspaces: Vec<Workspace>,
    /// Every local terminal, by address.
    pub terminals: BTreeMap<String, TerminalInfo>,
    /// Terminals in no pane that have a parent, by parent address (which may
    /// be a terminal of another machine, or one that is gone).
    pub children_of: BTreeMap<String, Vec<String>>,
    /// Terminals in no pane, without a parent and not placed by labels.
    pub unplaced: Vec<String>,
    pub pending: Pending,
}

/// Changes the reconcile made to the view that the document does not have
/// yet. Folded into the next structural write; never written on their own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    /// Panes whose terminal is gone, dropped from the view.
    pub stale_panes: Vec<StalePane>,
    /// Labeled terminals placed into the view.
    pub adoptions: Vec<Adoption>,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        self.stale_panes.is_empty() && self.adoptions.is_empty()
    }
}

/// Where a workspace or tab comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// In the document.
    Document,
    /// Made by the reconcile for a labeled terminal (not in the document yet).
    Labels,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub id: String,
    /// The name someone gave it; `None`: named Herdr's way (`display_name`).
    pub name: Option<String>,
    /// The name to show: `name`, else the last part of its first terminal's
    /// checkout (a worktree's own folder; outside git, its folder), else of
    /// the folder it was made in (herdr-app `Model::space_name`).
    pub display_name: String,
    /// The folder it was made in (where new terminals start by default).
    pub folder: String,
    /// Where it is now, the folder `display_name` follows: its first
    /// terminal's live folder, else `folder` (empty when neither is known).
    pub place: String,
    /// The repository of its first terminal's folder (else its own folder).
    pub repo: Option<RepoInfo>,
    pub tabs: Vec<Tab>,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: String,
    pub name: Option<String>,
    /// `name`, else its place in the workspace (1, 2, ...), as herdr-app does.
    pub display_name: String,
    /// The split tree. `None`: the document has no layout to show (missing or
    /// not understood: panes come from labels, without splits), or the tab is empty.
    pub layout: Option<LayoutNode>,
    /// Every pane: those of `layout` in tree order, then floating ones.
    pub panes: Vec<Pane>,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutNode {
    Pane { pane_id: String, size: Option<Size> },
    Container { id: String, kind: ContainerKind, children: Vec<LayoutNode>, size: Option<Size> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContainerKind {
    /// Side by side.
    Row,
    /// Top to bottom.
    Column,
    /// One child shown at a time.
    Stack { active: Option<String> },
}

/// A child's size within its parent: a weight (shares), or fixed pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Weight(f64),
    Px(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub id: String,
    pub title: Option<String>,
    pub content: PaneContent,
    /// Floats over the layout instead of being in it.
    pub floating: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneContent {
    Terminal { address: String },
    /// A non-terminal pane. `kind`: `mod` (with the mod's `name`), `tab`,
    /// `agent`, or `unknown`.
    Other { kind: String, name: Option<String> },
}

impl PaneContent {
    pub fn terminal(&self) -> Option<&str> {
        match self {
            PaneContent::Terminal { address } => Some(address),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    Live,
    Finished,
}

/// A program status from OSC 7501 (02.05 `TerminalStatus`, source `program_reported`).
#[derive(Clone, Debug, PartialEq)]
pub struct StatusInfo {
    pub state: String,
    /// `kind` of a blocked status: permission, question, auth, ...
    pub reason: Option<String>,
    pub app: String,
    pub message: String,
    pub title: String,
    pub progress: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalInfo {
    pub address: String,
    pub name: Option<String>,
    pub argv: Vec<String>,
    /// Where it started.
    pub cwd: String,
    /// Where its foreground program works now (None once finished or unknown).
    pub foreground_cwd: Option<String>,
    pub foreground_name: Option<String>,
    /// A process other than its own (the shell) is in the foreground: the
    /// core's `foreground.pid` differs from its `pid`. `None`: finished or unknown.
    pub busy: Option<bool>,
    pub lifecycle: Lifecycle,
    /// Why it ended (or, for a kept live terminal, why it was lost).
    pub reason: Option<String>,
    pub exit_code: Option<i32>,
    pub status: Option<StatusInfo>,
    /// Other 7501 records by id.
    pub records: BTreeMap<String, StatusInfo>,
    pub labels: BTreeMap<String, String>,
    pub parent: Option<String>,
    pub title: String,
    pub cols: u16,
    pub rows: u16,
    pub turn: u64,
    pub keep: bool,
    pub created_ms: u64,
}

impl TerminalInfo {
    pub fn from_record(t: &terminals::Record) -> Self {
        let status = |s: &hc_client::types::Status| StatusInfo {
            state: s.state.clone(),
            reason: s.kind.clone(),
            app: s.app.clone().unwrap_or_default(),
            message: s.msg.clone().unwrap_or_default(),
            title: s.title.clone().unwrap_or_default(),
            progress: s.progress,
        };
        TerminalInfo {
            address: t.address.clone(),
            name: t.name.clone(),
            argv: t.argv.clone(),
            cwd: t.cwd.clone(),
            foreground_cwd: t.foreground.as_ref().map(|f| f.cwd.clone()),
            foreground_name: t.foreground.as_ref().map(|f| f.name.clone()),
            busy: match (is_live(t), &t.foreground, t.pid) {
                (true, Some(f), Some(pid)) => Some(i64::from(f.pid) != i64::from(pid)),
                _ => None,
            },
            lifecycle: if is_live(t) { Lifecycle::Live } else { Lifecycle::Finished },
            reason: t.reason.clone(),
            exit_code: t.exit_code,
            status: t.status.as_ref().map(status),
            records: t.records.iter().map(|(k, s)| (k.clone(), status(s))).collect(),
            labels: t.labels.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            parent: t.parent.clone().filter(|p| !p.is_empty()),
            title: t.title.clone(),
            cols: t.cols,
            rows: t.rows,
            turn: t.turn,
            keep: t.keep,
            created_ms: t.created_ms,
        }
    }
}

impl Arrangement {
    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn tab(&self, id: &str) -> Option<(&Workspace, &Tab)> {
        self.workspaces.iter().find_map(|w| w.tabs.iter().find(|t| t.id == id).map(|t| (w, t)))
    }

    pub fn pane(&self, id: &str) -> Option<(&Workspace, &Tab, &Pane)> {
        self.workspaces
            .iter()
            .find_map(|w| w.tabs.iter().find_map(|t| t.panes.iter().find(|p| p.id == id).map(|p| (w, t, p))))
    }

    /// The pane showing a terminal (the first, if several do).
    pub fn pane_of(&self, address: &str) -> Option<(&Workspace, &Tab, &Pane)> {
        self.workspaces.iter().find_map(|w| {
            w.tabs.iter().find_map(|t| t.panes.iter().find(|p| p.content.terminal() == Some(address)).map(|p| (w, t, p)))
        })
    }

    /// Terminals shown in a workspace's panes, in tab and tree order.
    pub fn workspace_terminals(&self, id: &str) -> Vec<String> {
        self.workspace(id)
            .into_iter()
            .flat_map(|w| w.tabs.iter())
            .flat_map(|t| t.panes.iter())
            .filter_map(|p| p.content.terminal().map(str::to_owned))
            .collect()
    }
}

/// A folder as a name: its last part, `~` for the home folder (herdr-app
/// `model.rs` `folder_name`).
pub fn folder_name(path: &str, home: &str) -> String {
    let full = path;
    let path = path.trim_end_matches(['/', '\\']);
    let home = home.trim_end_matches(['/', '\\']);
    if full.is_empty() || path == home {
        return "~".into();
    }
    if path.is_empty() {
        return full[..1].to_owned();
    }
    path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(path).to_owned()
}

/// Computes the arrangement. `terminals` must be this machine's only.
pub fn arrange(document: &DocState, terminals: &Terminals, cx: &Context) -> Arrangement {
    let (base, with_layout) = match document {
        DocState::Understood(doc) => (doc.clone(), true),
        // Labels and parents only: the same reconcile on an empty document,
        // shown without splits.
        DocState::Missing | DocState::NotUnderstood { .. } => (Document::default(), false),
    };
    let mut doc = base;
    let folded = edit::fold_reconcile(&mut doc, terminals, &HashSet::new(), &cx.home);
    let adopted_spaces: HashSet<&str> = folded.adopted.iter().filter(|a| a.new_workspace).map(|a| a.workspace.as_str()).collect();
    let adopted_tabs: HashSet<&str> = folded.adopted.iter().filter(|a| a.new_tab).map(|a| a.tab.as_str()).collect();

    let mut workspaces = Vec::new();
    let mut shown: HashSet<String> = HashSet::new();
    for space in doc.spaces() {
        let id = space.id.clone().unwrap_or_default();
        let mut tabs = Vec::new();
        for (i, t) in edit::tabs(space).iter().enumerate() {
            let tid = t.id.clone().unwrap_or_default();
            let mut panes = Vec::new();
            let layout = t.root.as_ref().and_then(|r| layout_of(r, &mut panes));
            for node in edit::rest_floating(t) {
                for b in tree::blocks(&node) {
                    panes.push(pane_of(b, true));
                }
            }
            if let Some(root) = &t.root {
                for n in tree::walk(root) {
                    for f in n.floating.as_deref().unwrap_or_default() {
                        panes.push(Pane {
                            id: f.id.clone().unwrap_or_default(),
                            title: None,
                            content: f.content.as_ref().map_or(other("unknown", None), content_of),
                            floating: true,
                        });
                    }
                }
            }
            shown.extend(panes.iter().filter_map(|p| p.content.terminal().map(str::to_owned)));
            let name = t.name.clone().filter(|n| !n.is_empty());
            tabs.push(Tab {
                display_name: name.clone().unwrap_or_else(|| (i + 1).to_string()),
                name,
                layout: if with_layout { layout } else { None },
                panes,
                origin: if adopted_tabs.contains(tid.as_str()) || !with_layout { Origin::Labels } else { Origin::Document },
                id: tid,
            });
        }
        let folder = space.folder.clone().unwrap_or_default();
        let first = tabs.iter().flat_map(|t| t.panes.iter()).find_map(|p| p.content.terminal()).and_then(|a| terminals.get(a));
        let place = first.map(|t| live_cwd(t).to_owned()).filter(|c| !c.is_empty()).unwrap_or_else(|| folder.clone());
        let repo = cx.repos.get(&place).cloned().flatten();
        let top = repo.as_ref().map(|r| r.checkout_path.clone()).unwrap_or_else(|| place.clone());
        let name = space.name.clone().filter(|n| !n.is_empty());
        workspaces.push(Workspace {
            display_name: name.clone().unwrap_or_else(|| folder_name(&top, &cx.home)),
            name,
            folder,
            place,
            repo,
            tabs,
            origin: if adopted_spaces.contains(id.as_str()) || !with_layout { Origin::Labels } else { Origin::Document },
            id,
        });
    }

    let mut children_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut unplaced = Vec::new();
    for t in terminals::sorted(terminals.values()) {
        if shown.contains(&t.address) {
            continue;
        }
        match t.parent.as_deref().filter(|p| !p.is_empty()) {
            Some(parent) => children_of.entry(parent.to_owned()).or_default().push(t.address.clone()),
            None => unplaced.push(t.address.clone()),
        }
    }

    Arrangement {
        document: document.kind(),
        workspaces,
        terminals: terminals.values().map(|t| (t.address.clone(), TerminalInfo::from_record(t))).collect(),
        children_of,
        unplaced,
        pending: Pending { stale_panes: folded.stale, adoptions: folded.adopted },
    }
}

fn other(kind: &str, name: Option<String>) -> PaneContent {
    PaneContent::Other { kind: kind.into(), name }
}

fn content_of(c: &herdr_app_doc::Content) -> PaneContent {
    match c.kind() {
        ContentKind::Terminal(t) => PaneContent::Terminal { address: t.to_owned() },
        ContentKind::Mod(m) => other("mod", Some(m.to_owned())),
        ContentKind::Tab(t) => other("tab", Some(t.to_owned())),
        ContentKind::Agent(a) => other("agent", Some(a.to_owned())),
        ContentKind::Unknown => other("unknown", None),
    }
}

fn pane_of(n: &Node, floating: bool) -> Pane {
    Pane {
        id: tree::id(n).to_owned(),
        title: n.title.clone(),
        content: n.content.as_ref().map_or(other("unknown", None), content_of),
        floating,
    }
}

fn size_of(n: &Node) -> Option<Size> {
    let s = n.size.as_ref()?;
    s.px.map(Size::Px).or(s.weight.map(Size::Weight))
}

/// The layout of a subtree, collecting its panes in tree order. Containers
/// left without panes are not shown.
fn layout_of(n: &Node, panes: &mut Vec<Pane>) -> Option<LayoutNode> {
    if n.kind == tree::BLOCK {
        let p = pane_of(n, false);
        let id = p.id.clone();
        panes.push(p);
        return Some(LayoutNode::Pane { pane_id: id, size: size_of(n) });
    }
    let kind = match n.kind.as_str() {
        tree::ROW => ContainerKind::Row,
        tree::COLUMN => ContainerKind::Column,
        _ => ContainerKind::Stack { active: n.active.clone() },
    };
    let children: Vec<LayoutNode> = n.children().iter().filter_map(|c| layout_of(c, panes)).collect();
    if children.is_empty() {
        return None;
    }
    Some(LayoutNode::Container { id: tree::id(n).to_owned(), kind, children, size: size_of(n) })
}

/// The binary split tree Yahui's catalog uses (`PaneLayout`).
#[derive(Clone, Debug, PartialEq)]
pub enum SplitTree {
    Pane(String),
    /// `ratio`: the share of `first`. `Row` = left/right (Yahui `horizontal`).
    Split { axis: Axis, ratio: f64, first: Box<SplitTree>, second: Box<SplitTree> },
}

impl LayoutNode {
    /// The binary form: a row/column of n children is its first child split
    /// from a row/column of the rest, the ratio from their weights (a child
    /// with a pixel size counts as weight 1). A stack shows its active child
    /// (the first when none is set).
    pub fn to_split_tree(&self) -> SplitTree {
        match self {
            LayoutNode::Pane { pane_id, .. } => SplitTree::Pane(pane_id.clone()),
            LayoutNode::Container { kind: ContainerKind::Stack { active }, children, .. } => {
                let shown = active
                    .as_deref()
                    .and_then(|a| children.iter().find(|c| c.id() == a))
                    .unwrap_or(&children[0]);
                shown.to_split_tree()
            }
            LayoutNode::Container { kind, children, .. } => {
                let axis = if *kind == ContainerKind::Row { Axis::Row } else { Axis::Column };
                line(axis, children)
            }
        }
    }

    pub fn id(&self) -> &str {
        match self {
            LayoutNode::Pane { pane_id, .. } => pane_id,
            LayoutNode::Container { id, .. } => id,
        }
    }

    pub fn size(&self) -> Option<Size> {
        match self {
            LayoutNode::Pane { size, .. } | LayoutNode::Container { size, .. } => *size,
        }
    }

    /// Pane ids in tree order.
    pub fn pane_ids(&self) -> Vec<&str> {
        match self {
            LayoutNode::Pane { pane_id, .. } => vec![pane_id],
            LayoutNode::Container { children, .. } => children.iter().flat_map(|c| c.pane_ids()).collect(),
        }
    }
}

fn weight(n: &LayoutNode) -> f64 {
    match n.size() {
        Some(Size::Weight(w)) if w > 0.0 => w,
        _ => 1.0,
    }
}

fn line(axis: Axis, children: &[LayoutNode]) -> SplitTree {
    if children.len() == 1 {
        return children[0].to_split_tree();
    }
    let total: f64 = children.iter().map(weight).sum();
    SplitTree::Split {
        axis,
        ratio: weight(&children[0]) / total,
        first: Box::new(children[0].to_split_tree()),
        second: Box::new(line(axis, &children[1..])),
    }
}
