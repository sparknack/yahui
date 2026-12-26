//! Search: one search over everything this client knows, the only matcher
//! of the apps (01.03 "Search"). A pure function from a query and the
//! machines' catalogs (the sidebar's inputs) to ranked hits.
//!
//! # Rules
//!
//! 1. **Items.** Every project on several machines, machine, Workspace
//!    Group, workspace (a linked worktree too), tab, pane and terminal
//!    (placed or not) and agent. An agent and the pane it runs in are one
//!    item (the agent); an agent shown in several panes is one item, in its
//!    first pane.
//! 2. **Path.** A hit is drawn as its path, one [`HitSegment`] per level:
//!    a machine `[machine]`; a workspace `[machine, workspace]`; a tab
//!    `[machine, workspace, tab]`; a pane or an agent `[machine, workspace,
//!    tab, pane]`, the last named as its tab strip names the pane, an
//!    agent as its Agents row (its conversation's title, else its own); a
//!    terminal in no pane `[machine, terminal]`; a project or a group its
//!    name alone. The last segment is the item's own.
//! 3. **Fields.** Each segment matches by its text and by its hidden
//!    fields. Names (every segment): a machine's other names (its label
//!    and its Herdr name), a linked worktree's project. Own fields (the
//!    item's own segment only): a workspace's branch and folder (the
//!    checkout's last two components below the machine's home, never the
//!    home path itself); a pane's title, its terminal's title, name and
//!    label; an agent's own title, name and kind, its pane's and its
//!    terminal's titles and label.
//! 4. **Query.** Trimmed, split at white space into words. Every word must
//!    be found (a substring, case and diacritics ignored, any script) in
//!    some segment, and at least one in the item's own segment; so a
//!    machine's name alone finds the machine and not its panes, and a
//!    machine word with an agent word finds that agent on that machine.
//! 5. **Rank.** By the best place a word was found: at the start of the
//!    item's own text, at a word's start in it, elsewhere in it, in an own
//!    hidden field, above the item; then by the sum of those over the
//!    words; then by what the user used last (the workspace's shown time
//!    for a workspace, its tabs and panes; an agent's latest activity),
//!    then the tree's order (the sidebar's, groups last). At most `limit`.
//! 6. **Emphasis.** Each segment carries the ranges of its text where a
//!    word was found (UTF-16 offsets). A word found only in a hidden field
//!    of a segment brings that field along as the segment's `extra` (the
//!    field that holds the most such words, the first on a tie), with its
//!    ranges, so every hit shows why it is one.
//! 7. **Empty query.** No hits: the empty field shows one of the two
//!    lists of [`places`].
//!
//! # The empty field's lists ([`places`])
//!
//! 8. **Recent.** The recent places ([`crate::recent::recent`]) as
//!    workspace hits, latest first, without the place the window shows;
//!    so the first line is the place before it.
//! 9. **Nearby.** Every workspace in the sidebar's order (as the All filter
//!    lists them: shared projects, then machines), each once; a workspace
//!    the sidebar nests under a workspace (a linked worktree, a workspace
//!    under the home workspace's Home row) follows it one level deeper.
//!    `current`: the line of the place the window shows.

use crate::client::Client;
use crate::groups::GroupStore;
use crate::recent::Shown;
use crate::sidebar::{self, NodeKind, SidebarNode, SidebarPrefs, SidebarSource};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use yahui_protocol::catalog::{CatalogState, Tab, Terminal, Workspace};
use yahui_protocol::{MachineId, PaneId, TabId, TerminalId, WorkspaceId};

/// The palette's count of hits.
pub const LIMIT: usize = 50;

/// What a hit, or one segment of its path, is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HitKind {
    Project,
    Machine,
    Group,
    Workspace,
    Tab,
    Pane,
    /// A terminal in no pane.
    Terminal,
    Agent,
}

/// A part of a text, in UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TextRange {
    pub start: u32,
    pub len: u32,
}

/// A hidden field shown because a word was found only there (rule 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SegmentExtra {
    pub text: String,
    pub matched: Vec<TextRange>,
}

/// One level of a hit's path (rule 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HitSegment {
    pub role: HitKind,
    pub text: String,
    /// Where words were found in `text`, in order, not overlapping.
    pub matched: Vec<TextRange>,
    pub extra: Option<SegmentExtra>,
}

/// An agent's mark: its brand (the agent's kind; while it is being started,
/// the launcher's agent) and its state word (none when muted or unknown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HitMark {
    pub kind: Option<String>,
    pub state: Option<String>,
}

/// Where a hit leads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HitTarget {
    pub machine_id: Option<MachineId>,
    pub workspace_id: Option<WorkspaceId>,
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
    pub terminal_id: Option<TerminalId>,
    /// The sidebar's row of the item itself: a project, machine, workspace
    /// or agent row's id, a group's filter id; none for a tab, a pane and a
    /// terminal in no pane.
    pub row_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub kind: HitKind,
    /// Outermost first; the last is the item's own (rule 2).
    pub segments: Vec<HitSegment>,
    /// Agents only.
    pub mark: Option<HitMark>,
    pub target: HitTarget,
    /// The sidebar rows a narrowed sidebar keeps for this hit: its own row,
    /// and the workspace row it is in (a tab, a pane, an agent).
    pub rows: Vec<String>,
}

/// The empty field's two lists (rules 8, 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceList {
    Recent,
    Nearby,
}

/// One line of a list: a workspace hit, and how deep the sidebar sets it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaceLine {
    pub hit: SearchHit,
    pub depth: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Places {
    pub lines: Vec<PlaceLine>,
    /// The index of the line of the place the window shows (Nearby only).
    pub current: Option<u32>,
}

// ---------------------------------------------------------------------------
// Folding: case and diacritics.

/// Precomposed Latin letters (already lowercase) to their base letters.
fn base_letters(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ǒ' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ǔ' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        _ => return None,
    })
}

/// A combining mark (a decomposed accent): left out.
fn combining(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// A text folded for matching, with each folded char's original char.
struct Folded {
    chars: Vec<char>,
    /// Index of the original char each folded char comes from.
    origin: Vec<usize>,
    /// UTF-16 offset of each original char, and the text's length last.
    offsets: Vec<u32>,
}

fn fold(s: &str) -> Folded {
    let mut chars = Vec::new();
    let mut origin = Vec::new();
    let mut offsets = Vec::new();
    let mut at = 0u32;
    for (i, c) in s.chars().enumerate() {
        offsets.push(at);
        at += c.len_utf16() as u32;
        for l in c.to_lowercase() {
            if combining(l) {
                continue;
            }
            match base_letters(l) {
                Some(b) => b.chars().for_each(|b| {
                    chars.push(b);
                    origin.push(i);
                }),
                None => {
                    chars.push(l);
                    origin.push(i);
                }
            }
        }
    }
    offsets.push(at);
    Folded { chars, origin, offsets }
}

fn fold_word(s: &str) -> Vec<char> {
    fold(s).chars
}

impl Folded {
    fn find<'a>(&'a self, w: &'a [char]) -> impl Iterator<Item = usize> + 'a {
        let n = w.len();
        (0..(self.chars.len() + 1).saturating_sub(n)).filter(move |&i| n > 0 && self.chars[i..i + n] == *w)
    }

    fn contains(&self, w: &[char]) -> bool {
        self.find(w).next().is_some()
    }

    /// The best place `w` is found: 0 at the start, 1 at a word's start, 2
    /// elsewhere; with its first position there.
    fn best(&self, w: &[char]) -> Option<(u8, usize)> {
        self.find(w)
            .map(|p| {
                let tier = if p == 0 {
                    0
                } else if !self.chars[p - 1].is_alphanumeric() {
                    1
                } else {
                    2
                };
                (tier, p)
            })
            .min()
    }

    /// The original text's UTF-16 range of folded chars `p..p + n`; an
    /// accent left out after the last char is inside it.
    fn range(&self, p: usize, n: usize) -> TextRange {
        let first = self.origin[p];
        let last = self.origin[p + n - 1];
        let end = match self.origin.get(p + n) {
            Some(&k) if k > last => self.offsets[k],
            Some(_) => self.offsets[last + 1],
            None => *self.offsets.last().unwrap(),
        };
        TextRange { start: self.offsets[first], len: end - self.offsets[first] }
    }
}

/// Ranges sorted and merged.
fn merged(mut r: Vec<TextRange>) -> Vec<TextRange> {
    r.sort_by_key(|r| (r.start, r.len));
    let mut out: Vec<TextRange> = Vec::new();
    for x in r {
        match out.last_mut() {
            Some(l) if x.start <= l.start + l.len => {
                let end = (l.start + l.len).max(x.start + x.len);
                l.len = end - l.start;
            }
            _ => out.push(x),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Items.

/// A hidden field of a segment (rule 3).
#[derive(Clone)]
struct Field {
    text: String,
    /// Matched only while the segment is the item's own.
    own_only: bool,
}

struct Seg {
    role: HitKind,
    text: String,
    fields: Vec<Field>,
}

struct Item {
    kind: HitKind,
    segs: Vec<Seg>,
    used_at: i64,
    mark: Option<HitMark>,
    target: HitTarget,
    rows: Vec<String>,
}

fn names(fields: impl IntoIterator<Item = String>, own_only: bool) -> Vec<Field> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for f in fields {
        let t = f.trim();
        if t.is_empty() || seen.iter().any(|s| s == t) {
            continue;
        }
        seen.push(t.to_owned());
        out.push(Field { text: t.to_owned(), own_only });
    }
    out
}

/// A workspace's folder (rule 3): the checkout's (else its directory's)
/// last two components below the machine's home; none at the home itself.
fn folder(w: &Workspace, home: Option<&str>) -> Option<String> {
    let path = w.worktree.as_ref().map(|t| t.checkout_path.as_str()).or(w.root.as_deref())?;
    let path = path.trim().trim_end_matches('/');
    let rest = match home.map(|h| h.trim_end_matches('/')).filter(|h| !h.is_empty()) {
        Some(h) if path == h => return None,
        Some(h) => path.strip_prefix(&format!("{h}/")).unwrap_or(path),
        None => path,
    };
    let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let tail = parts[parts.len().saturating_sub(2)..].join("/");
    (!tail.is_empty()).then_some(tail)
}

struct Walk<'a> {
    sources: HashMap<&'a str, &'a SidebarSource<'a>>,
    agents: HashMap<(&'a str, &'a str), &'a SidebarNode>,
    times: HashMap<(String, String), i64>,
    placed: HashSet<(String, String)>,
    items: Vec<Item>,
}

impl<'a> Walk<'a> {
    fn machine_seg(&self, m: &str) -> Seg {
        let src = self.sources.get(m);
        let name = src.map(|s| s.name.to_owned()).unwrap_or_default();
        let others = src.map(|s| s.names.iter().flatten().map(|n| n.to_string()).collect::<Vec<_>>()).unwrap_or_default();
        Seg {
            role: HitKind::Machine,
            fields: names(others.into_iter().filter(|n| n.trim() != name.trim()), false),
            text: name,
        }
    }

    fn node(&mut self, n: &'a SidebarNode, project: Option<&str>) {
        match n.kind {
            NodeKind::Project => {
                self.items.push(Item {
                    kind: HitKind::Project,
                    segs: vec![Seg { role: HitKind::Project, text: n.title.clone(), fields: Vec::new() }],
                    used_at: 0,
                    mark: None,
                    target: HitTarget { row_id: Some(n.id.clone()), ..HitTarget::default() },
                    rows: vec![n.id.clone()],
                });
                for c in &n.children {
                    self.node(c, Some(&n.title));
                }
            }
            NodeKind::Machine => {
                // A shared project's machine row is no item of its own.
                if n.id.starts_with("machine:") {
                    if let Some(m) = &n.machine_id {
                        self.items.push(Item {
                            kind: HitKind::Machine,
                            segs: vec![self.machine_seg(m.as_str())],
                            used_at: 0,
                            mark: None,
                            target: HitTarget {
                                machine_id: Some(m.clone()),
                                row_id: Some(n.id.clone()),
                                ..HitTarget::default()
                            },
                            rows: vec![n.id.clone()],
                        });
                    }
                }
                for c in &n.children {
                    self.node(c, project);
                }
            }
            NodeKind::Home => {
                for c in &n.children {
                    self.node(c, None);
                }
            }
            NodeKind::Workspace => {
                self.workspace(n, project);
                // The home workspace's children are no project's.
                let theirs = (!n.home).then_some(n.title.as_str());
                for c in &n.children {
                    self.node(c, theirs);
                }
            }
            NodeKind::Agent => {}
        }
    }

    fn workspace(&mut self, n: &'a SidebarNode, project: Option<&str>) {
        let (Some(m), Some(wid)) = (&n.machine_id, &n.workspace_id) else { return };
        let Some(st) = self.sources.get(m.as_str()).and_then(|s| s.catalog) else { return };
        let Some(w) = st.workspace(wid.as_str()) else { return };
        let used_at = self.times.get(&(m.to_string(), wid.to_string())).copied().unwrap_or(0);
        let linked = w.worktree.as_ref().filter(|t| t.is_linked_worktree);
        let project = project.map(str::to_owned).or_else(|| linked.map(|t| t.repo_name.clone()));
        let mut fields = names(project.filter(|p| p.trim() != w.label.trim()), false);
        fields.extend(names(w.branch.clone().into_iter().chain(folder(w, st.home())), true));
        // Every workspace segment has every field; a branch or a folder counts only on the
        // workspace's own hit (`Field::own_only`).
        let ws_seg = || Seg { role: HitKind::Workspace, text: w.label.clone(), fields: fields.clone() };
        let target = HitTarget {
            machine_id: Some(m.clone()),
            workspace_id: Some(wid.clone()),
            ..HitTarget::default()
        };
        self.items.push(Item {
            kind: HitKind::Workspace,
            segs: vec![self.machine_seg(m.as_str()), ws_seg()],
            used_at,
            mark: None,
            target: HitTarget { row_id: Some(n.id.clone()), ..target.clone() },
            rows: vec![n.id.clone()],
        });
        let mut tabs: Vec<&Tab> = st.tabs().filter(|t| t.workspace_id == w.id).collect();
        tabs.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        for tab in tabs {
            let tab_seg = || Seg { role: HitKind::Tab, text: tab.label.clone(), fields: Vec::new() };
            let tab_target = HitTarget { tab_id: Some(tab.id.clone()), ..target.clone() };
            self.items.push(Item {
                kind: HitKind::Tab,
                segs: vec![self.machine_seg(m.as_str()), ws_seg(), tab_seg()],
                used_at,
                mark: None,
                target: tab_target.clone(),
                rows: vec![n.id.clone()],
            });
            for pid in &tab.pane_ids {
                let Some(pane) = st.pane(pid.as_str()) else { continue };
                let term = pane.content.terminal_id().and_then(|t| st.terminal(t.as_str()));
                let mut pane_target = HitTarget { pane_id: Some(pane.id.clone()), ..tab_target.clone() };
                pane_target.terminal_id = term.map(|t| t.id.clone());
                let agent = term.and_then(|t| self.agents.get(&(m.as_str(), t.id.as_str())).copied());
                let mut segs = vec![self.machine_seg(m.as_str()), ws_seg(), tab_seg()];
                match (term, agent) {
                    (Some(t), Some(a)) => {
                        if !self.placed.insert((m.to_string(), t.id.to_string())) {
                            continue;
                        }
                        segs.push(agent_seg(a, t, pane.title.as_deref()));
                        self.items.push(Item {
                            kind: HitKind::Agent,
                            segs,
                            used_at: activity(t),
                            mark: Some(mark(st, t)),
                            target: HitTarget { row_id: Some(a.id.clone()), ..pane_target },
                            rows: vec![a.id.clone(), n.id.clone()],
                        });
                    }
                    _ => {
                        if let Some(t) = term {
                            self.placed.insert((m.to_string(), t.id.to_string()));
                        }
                        let text = match term {
                            Some(t) => sidebar::pane_name(st, Some(pane), t),
                            None => pane.title.clone().unwrap_or_default(),
                        };
                        let mut own = vec![pane.title.clone().unwrap_or_default()];
                        if let Some(t) = term {
                            own.extend(terminal_fields(t));
                        }
                        segs.push(Seg { role: HitKind::Pane, fields: names(own.into_iter().filter(|f| f.trim() != text.trim()), true), text });
                        self.items.push(Item {
                            kind: HitKind::Pane,
                            segs,
                            used_at,
                            mark: None,
                            target: pane_target,
                            rows: vec![n.id.clone()],
                        });
                    }
                }
            }
        }
    }

    /// The machine's terminals in no pane, after its tree.
    fn unplaced(&mut self, m: &MachineId) {
        let Some(st) = self.sources.get(m.as_str()).and_then(|s| s.catalog) else { return };
        let in_panes: HashSet<&str> =
            st.panes().filter_map(|p| p.content.terminal_id()).map(|t| t.as_str()).collect();
        let mut rest: Vec<&Terminal> = st
            .terminals()
            .filter(|t| t.lifecycle.as_str() == "live" && !in_panes.contains(t.id.as_str()))
            .collect();
        rest.sort_by(|a, b| a.id.cmp(&b.id));
        for t in rest {
            if !self.placed.insert((m.to_string(), t.id.to_string())) {
                continue;
            }
            let target = HitTarget { machine_id: Some(m.clone()), terminal_id: Some(t.id.clone()), ..HitTarget::default() };
            let mut segs = vec![self.machine_seg(m.as_str())];
            if let Some(a) = self.agents.get(&(m.as_str(), t.id.as_str())).copied() {
                segs.push(agent_seg(a, t, None));
                self.items.push(Item {
                    kind: HitKind::Agent,
                    segs,
                    used_at: activity(t),
                    mark: Some(mark(st, t)),
                    target: HitTarget { row_id: Some(a.id.clone()), ..target },
                    rows: vec![a.id.clone()],
                });
            } else {
                let text = sidebar::terminal_label(t).map(|(l, _)| l).unwrap_or_default();
                segs.push(Seg {
                    role: HitKind::Terminal,
                    fields: names(terminal_fields(t).into_iter().filter(|f| f.trim() != text.trim()), true),
                    text,
                });
                self.items.push(Item { kind: HitKind::Terminal, segs, used_at: 0, mark: None, target, rows: Vec::new() });
            }
        }
    }
}

/// A terminal's own names: its title, its name, its label.
fn terminal_fields(t: &Terminal) -> Vec<String> {
    let mut v: Vec<String> = t.title.iter().chain(&t.name).cloned().collect();
    v.extend(sidebar::terminal_label(t).map(|(l, _)| l));
    v
}

/// An agent's segment: titled as its Agents row (its conversation's
/// title, else its own); its own title, name and kind, the pane's and the
/// terminal's names as fields.
fn agent_seg(a: &SidebarNode, t: &Terminal, pane_title: Option<&str>) -> Seg {
    let text = a.conversation_title.clone().unwrap_or_else(|| a.title.clone());
    let mut own = vec![a.title.clone()];
    if let Some(ag) = &t.agent {
        own.extend(ag.name.clone());
        own.push(ag.kind.clone());
    } else if let Some(l) = &t.launch {
        own.push(l.agent.clone());
    }
    own.extend(pane_title.map(str::to_owned));
    own.extend(terminal_fields(t));
    Seg { role: HitKind::Agent, fields: names(own.into_iter().filter(|f| f.trim() != text.trim()), true), text }
}

fn activity(t: &Terminal) -> i64 {
    t.status.as_ref().and_then(|s| crate::usage::unix_ms(&s.observed_at)).unwrap_or(0)
}

fn mark(st: &CatalogState, t: &Terminal) -> HitMark {
    HitMark {
        kind: t.agent.as_ref().map(|a| a.kind.clone()).or_else(|| t.launch.as_ref().map(|l| l.agent.clone())),
        state: (!st.alerts_muted(t.id.as_str())).then(|| t.status.as_ref().map(|s| s.state.clone())).flatten(),
    }
}

// ---------------------------------------------------------------------------
// Matching.

/// How an item matched: its rank key and the hit's segments.
fn matched(item: &Item, words: &[Vec<char>]) -> Option<((u8, u32), Vec<HitSegment>)> {
    let own = item.segs.len() - 1;
    let texts: Vec<Folded> = item.segs.iter().map(|s| fold(&s.text)).collect();
    let fields: Vec<Vec<Folded>> = item.segs.iter().map(|s| s.fields.iter().map(|f| fold(&f.text)).collect()).collect();
    let usable = |si: usize, fi: usize| si == own || !item.segs[si].fields[fi].own_only;
    let mut best = u8::MAX;
    let mut sum = 0u32;
    let mut any_own = false;
    let mut ranges: Vec<Vec<TextRange>> = vec![Vec::new(); item.segs.len()];
    // Per segment and field, the words found only in that hidden field.
    let mut hidden: Vec<Vec<Vec<usize>>> = item.segs.iter().map(|s| vec![Vec::new(); s.fields.len()]).collect();
    for (wi, w) in words.iter().enumerate() {
        let mut tier: Option<u8> = None;
        for (si, t) in texts.iter().enumerate() {
            let in_text: Vec<usize> = t.find(w).collect();
            if let Some(&p) = in_text.first() {
                let (tr, bp) = if si == own { t.best(w).unwrap() } else { (4, p) };
                ranges[si].push(t.range(bp, w.len()));
                tier = Some(tier.map_or(tr, |x| x.min(tr)));
                continue;
            }
            for (fi, f) in fields[si].iter().enumerate() {
                if usable(si, fi) && f.contains(w) {
                    hidden[si][fi].push(wi);
                    let tr = if si == own { 3 } else { 4 };
                    tier = Some(tier.map_or(tr, |x| x.min(tr)));
                }
            }
        }
        let tier = tier?;
        any_own |= tier <= 3;
        best = best.min(tier);
        sum += u32::from(tier);
    }
    if !any_own {
        return None;
    }
    let segments = item
        .segs
        .iter()
        .enumerate()
        .map(|(si, s)| {
            // The field holding the most words not seen in the text.
            let extra = hidden[si]
                .iter()
                .enumerate()
                .filter(|(_, ws)| !ws.is_empty())
                .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(&a.0)))
                .map(|(fi, ws)| {
                    let f = &fields[si][fi];
                    let r = ws.iter().filter_map(|&wi| f.find(&words[wi]).next().map(|p| f.range(p, words[wi].len()))).collect();
                    SegmentExtra { text: s.fields[fi].text.clone(), matched: merged(r) }
                });
            HitSegment { role: s.role, text: s.text.clone(), matched: merged(std::mem::take(&mut ranges[si])), extra }
        })
        .collect();
    Some(((best, sum), segments))
}

fn plain(item: &Item) -> Vec<HitSegment> {
    item.segs
        .iter()
        .map(|s| HitSegment { role: s.role, text: s.text.clone(), matched: Vec::new(), extra: None })
        .collect()
}

fn hit(item: &Item, segments: Vec<HitSegment>) -> SearchHit {
    SearchHit { kind: item.kind, segments, mark: item.mark.clone(), target: item.target.clone(), rows: item.rows.clone() }
}

/// Every item of the tree (rule 1), in the tree's order, with the
/// projection it was read from.
fn items(machines: &[SidebarSource], stores: &[GroupStore], prefs: &SidebarPrefs, own: &[Shown]) -> (sidebar::Sidebar, Vec<Item>) {
    let sb = sidebar::project_with_groups(machines, stores, prefs);
    let mut times: HashMap<(String, String), i64> = HashMap::new();
    for s in machines {
        for w in s.catalog.iter().flat_map(|c| c.workspaces()) {
            if let Some(t) = w.shown_at.as_deref().and_then(crate::usage::unix_ms) {
                times.insert((s.id.to_string(), w.id.to_string()), t);
            }
        }
    }
    for v in own {
        let e = times.entry((v.machine_id.to_string(), v.workspace_id.to_string())).or_insert(v.at_ms);
        *e = (*e).max(v.at_ms);
    }
    let mut walk = Walk {
        sources: machines.iter().map(|s| (s.id.as_str(), s)).collect(),
        agents: sb
            .agents
            .iter()
            .filter_map(|a| Some(((a.machine_id.as_ref()?.as_str(), a.terminal_id.as_ref()?.as_str()), a)))
            .collect(),
        times,
        placed: HashSet::new(),
        items: Vec::new(),
    };
    for p in &sb.shared_projects {
        walk.node(p, None);
    }
    for m in &sb.machines {
        walk.node(m, None);
        if let Some(id) = &m.machine_id {
            walk.unplaced(id);
        }
    }
    for g in &sb.groups {
        walk.items.push(Item {
            kind: HitKind::Group,
            segs: vec![Seg { role: HitKind::Group, text: g.name.clone(), fields: Vec::new() }],
            used_at: 0,
            mark: None,
            target: HitTarget { machine_id: Some(g.store_machine_id.clone()), row_id: Some(g.id.clone()), ..HitTarget::default() },
            rows: vec![g.id.clone()],
        });
    }
    let items = walk.items;
    (sb, items)
}

/// The search (module rules) over `machines` (the sidebar's inputs, in hub
/// order), the Workspace Groups of `stores`, under `prefs`; `own`: this
/// device's visits (the time ranks); `limit`: at most that many hits (none:
/// every hit).
pub fn search(
    query: &str,
    machines: &[SidebarSource],
    stores: &[GroupStore],
    prefs: &SidebarPrefs,
    own: &[Shown],
    limit: Option<usize>,
) -> Vec<SearchHit> {
    let words: Vec<Vec<char>> = query.split_whitespace().map(fold_word).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let (_, items) = items(machines, stores, prefs, own);
    let mut found: Vec<((u8, u32), std::cmp::Reverse<i64>, usize, Vec<HitSegment>)> = items
        .iter()
        .enumerate()
        .filter_map(|(n, i)| matched(i, &words).map(|(k, s)| (k, std::cmp::Reverse(i.used_at), n, s)))
        .collect();
    found.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
    found.truncate(limit.unwrap_or(usize::MAX));
    found.into_iter().map(|(_, _, n, s)| hit(&items[n], s)).collect()
}

/// The workspace rows below `n` in the tree's order, each with its depth
/// (one more below a workspace row: a nested linked worktree).
fn workspace_rows<'a>(n: &'a SidebarNode, depth: u32, out: &mut Vec<(&'a str, u32)>) {
    let deeper = if n.kind == NodeKind::Workspace {
        out.push((&n.id, depth));
        depth + 1
    } else {
        depth
    };
    for c in &n.children {
        workspace_rows(c, deeper, out);
    }
}

/// One of the empty field's lists (rules 8, 9) over the search's inputs;
/// `current`: the workspace the window shows (machine, workspace).
pub fn places(
    list: PlaceList,
    machines: &[SidebarSource],
    stores: &[GroupStore],
    prefs: &SidebarPrefs,
    own: &[Shown],
    now_ms: i64,
    current: Option<(&MachineId, &WorkspaceId)>,
) -> Places {
    let (sb, items) = items(machines, stores, prefs, own);
    let workspace = |m: &MachineId, w: &WorkspaceId| {
        items.iter().find(|i| {
            i.kind == HitKind::Workspace && i.target.machine_id.as_ref() == Some(m) && i.target.workspace_id.as_ref() == Some(w)
        })
    };
    let is_current = |i: &Item| {
        current.is_some_and(|(m, w)| i.target.machine_id.as_ref() == Some(m) && i.target.workspace_id.as_ref() == Some(w))
    };
    match list {
        PlaceList::Recent => {
            let catalogs: Vec<(&MachineId, &CatalogState)> =
                machines.iter().filter_map(|s| Some((s.id, s.catalog?))).collect();
            let lines = crate::recent::recent(&catalogs, own, now_ms)
                .iter()
                .filter_map(|r| workspace(&r.machine_id, &r.workspace_id))
                .filter(|i| !is_current(i))
                .map(|i| PlaceLine { hit: hit(i, plain(i)), depth: 0 })
                .collect();
            Places { lines, current: None }
        }
        PlaceList::Nearby => {
            let mut rows = Vec::new();
            for n in sb.shared_projects.iter().chain(&sb.machines) {
                workspace_rows(n, 0, &mut rows);
            }
            let mut seen = HashSet::new();
            let lines: Vec<(&Item, u32)> = rows
                .into_iter()
                .filter(|(id, _)| seen.insert(*id))
                .filter_map(|(id, d)| {
                    items.iter().find(|i| i.kind == HitKind::Workspace && i.target.row_id.as_deref() == Some(id)).map(|i| (i, d))
                })
                .collect();
            let current = lines.iter().position(|(i, _)| is_current(i)).map(|p| p as u32);
            Places { lines: lines.into_iter().map(|(i, depth)| PlaceLine { hit: hit(i, plain(i)), depth }).collect(), current }
        }
    }
}

impl Client {
    /// [`search`] over every machine this client knows, from the catalogs
    /// it keeps (the sidebar's inputs, its conversation titles too).
    pub fn search(&self, query: &str, prefs: &SidebarPrefs, own: &[Shown], limit: Option<usize>) -> Vec<SearchHit> {
        self.with_sidebar_sources(|sources, stores| search(query, sources, stores, prefs, own, limit))
    }

    /// [`places`] over every machine this client knows.
    pub fn places(
        &self,
        list: PlaceList,
        prefs: &SidebarPrefs,
        own: &[Shown],
        now_ms: i64,
        current: Option<(&MachineId, &WorkspaceId)>,
    ) -> Places {
        self.with_sidebar_sources(|sources, stores| places(list, sources, stores, prefs, own, now_ms, current))
    }
}

#[cfg(test)]
mod tests;
