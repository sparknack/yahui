//! The sidebar projection (00 GUI "侧边栏由客户端计算，对所有 hub 的机器并集投影一次";
//! arch §4): a pure function from the merged machines, their catalogs and
//! the client's preferences to a tree of plain values, shared by the CLI and
//! the Apple clients, plus [`changes`], a small "what changed" signal.
//!
//! # Rules (arch §4)
//!
//! 1. **Project name** of a workspace: its label; a linked worktree takes the
//!    label of the main workspace of the same `repo_key` on the same machine
//!    (same runtime first), else the repo name.
//! 2. **Shared projects.** A project name (case-sensitive) found on at least
//!    two machines is lifted to the top: `project → machine → workspaces`,
//!    projects sorted by lowercase name, then the raw name. Only with
//!    [`SidebarPrefs::group_projects`] ("Group matching projects across
//!    machines"); off, no project is shared and every workspace stays under
//!    its machine by rule 3.
//! 3. **Machine groups.** The rest stays under its machine, groups in the
//!    order of their first workspace (Herdr's workspace order per runtime;
//!    runtimes by session name, backend, id), a group's main workspaces
//!    first, each with its linked worktrees (same `repo_key`, same runtime)
//!    as children, then linked worktrees without a main workspace in their
//!    runtime. A workspace is always under its own runtime: a worktree in
//!    one runtime of a main in another keeps the main's project name (rule
//!    1) but is a workspace of its own runtime, not the main's child.
//! 4. **Machines** in the client's preferred order ([`SidebarPrefs::machine_order`]),
//!    the others after them in the input order (hub order).
//! 5. **Home.** A workspace whose directory is its machine's home directory
//!    goes to that machine's `Home` group, whatever its label (a renamed one
//!    too); rule 10 says what the group's row is. Its directory is the one its backend reports
//!    (`Workspace.root`: Herdr's first tab's root pane, live: a `cd` away
//!    takes it out of Home, a `cd ~` brings it
//!    back); the home is the one the machine's catalog reports (never
//!    another machine's). Without either, it is not Home. Home groups are
//!    never shared across machines, and each is one runtime's: a machine
//!    has one Home group per runtime with such a workspace, holding that
//!    runtime's only, with that runtime's id, its status and counts rolled
//!    up from them. With [`SidebarPrefs::home_first`] (the default) the Home
//!    groups are the first groups of their machine, in runtime order; off,
//!    each takes its place by its first workspace like any group.
//! 6. **Stale.** A machine that is unreachable or whose catalog is being
//!    resynced keeps its last catalog, marked stale (shared projects are not
//!    split); a machine never snapshotted is a machine row only.
//!
//! 7. **Workspace Groups** ([`SidebarGroup`]; 01.08 "Client library and
//!    projection"): the groups of every kept store, stores in machine
//!    order (stores of machines not listed after them), groups in their
//!    store's order. A member is *shown* (a workspace row as under the
//!    machine, without children, in machine then workspace order) when its
//!    machine's catalog has the workspace; *closed* when the machine's
//!    catalog is current and lacks it; *unavailable* otherwise (machine not
//!    listed, never snapshotted, or behind). A group is `offline` unless its
//!    store is live and reachable over a route that speaks `groups`, and
//!    `editable` only when also that route's hub lets this device write.
//!    [`Sidebar::group_home`] is where new groups go: the chosen machine
//!    ([`SidebarPrefs::group_home`]) when it can take them, else Automatic
//!    (the reachable machine speaking `groups` that holds the most groups,
//!    ties by machine order; with none holding any, the first hub's local
//!    machine, else the first such machine).
//!
//! Each row carries stable ids, kind, title and subtitle, machine / runtime
//! / workspace / terminal ids, backend, reachability and staleness, counts,
//! the aggregated terminal status (the state word kept verbatim; open
//! vocabulary) with an attention flag, and the management actions the
//! runtime's capabilities allow on that row. Collapsed state is an input and
//! is only reflected (`collapsed`), never stored.
//!
//! A terminal whose status alerts are muted ([`CatalogState::alerts_muted`]:
//! its own mute, or a muted tab shows it) gives no row a status or an
//! attention count; it still counts as a terminal and an agent. Its Agents
//! row is [`SidebarNode::muted`], without status.
//!
//! Each row also lists the agents it shows by their marks ([`AgentMark`]):
//! the terminals below it whose status gives a mark (blocked, error, done,
//! working; never a muted one), those asking for the user first, then done,
//! then working, in the tree's order within a state, at most [`MARKS`].
//!
//! 8. **Agents groups** ([`Sidebar::agent_groups`]): the agents in three
//!    groups. *Active*: in a turn or waiting for the user (`blocked`, then
//!    `error`, then `working`; an agent being started counts as working).
//!    *Done*: `done`, the turn ended and nobody has seen it (a muted agent's
//!    `done` is no news: Idle). *Idle*: every other agent. Within a group
//!    by latest activity (its status's `observed_at`, newest first), then
//!    the tree's order; a group without agents is left out. An Agents row carries its conversation's title
//!    ([`SidebarNode::conversation_title`]) when this client knows it, else
//!    the title the agent set on its terminal.
//!
//! 9. **A project's mark.** A project on several machines carries the mark
//!    of its first main workspace (not a linked worktree) in its order
//!    (machines in order, the workspace order under each): that
//!    workspace's [`SidebarNode::hue`] and [`SidebarNode::remote_url`];
//!    neither when it has none, or there is no such workspace.
//! 10. **The home workspace.** In a runtime's Home group, the first
//!    workspace that still has the name its backend gives a workspace made
//!    in the home folder ([`HOME_NAME`]) is the home workspace, and the
//!    Home row is that workspace's row: kind `Workspace`, its workspace id,
//!    mark, status, agents and actions, titled `Home`, with the Home row's
//!    id (`machine:<id>/home/<runtime id>`); the group's other workspaces
//!    are its children, rolled up into it as a main workspace's linked
//!    worktrees. Renamed (or closed), it is an ordinary child and the next
//!    such workspace, if any, is the row. Without one the Home row is a
//!    row of kind `Home` holding the group. Both are [`SidebarNode::home`].

use crate::client::{CatalogView, Client, MachineView};
use crate::groups::{GroupStore, StoreState};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use yahui_protocol::catalog::{CatalogState, Freshness, Pane, Terminal, Workspace};
use yahui_protocol::groups::{GroupId, GroupMember};
use yahui_protocol::agent::ChatBinding;
use yahui_protocol::{ConversationId, MachineId, RuntimeId, TerminalId, WorkspaceId};

/// Client preferences that shape the sidebar (stored by the client).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarPrefs {
    /// Machine ids in the preferred order; machines not named follow in the
    /// input order.
    pub machine_order: Vec<String>,
    /// Ids of collapsed nodes.
    pub collapsed: BTreeSet<String>,
    /// A machine's `Home` group comes first among its groups (rule 5; on
    /// by default, "Show Home first").
    pub home_first: bool,
    /// The machine new Workspace Groups go to ("Keep New Groups On"; `None`:
    /// Automatic). See [`Sidebar::group_home`].
    pub group_home: Option<String>,
    /// Rule 2 applies: a project on several machines is lifted to the shared
    /// projects ("Group matching projects across machines"). Off, every
    /// workspace stays under its machine.
    pub group_projects: bool,
}

impl Default for SidebarPrefs {
    fn default() -> Self {
        SidebarPrefs {
            machine_order: Vec::new(),
            collapsed: BTreeSet::new(),
            home_first: true,
            group_home: None,
            group_projects: true,
        }
    }
}

/// One machine as the projection sees it.
#[derive(Debug, Clone, Copy)]
pub struct SidebarSource<'a> {
    pub id: &'a MachineId,
    /// The machine's name ([`MachineView::name`]): its rows' title.
    pub name: &'a str,
    /// Its other names, as the search matches them: its label and its
    /// Herdr name ([`MachineView::label`], [`MachineView::herdr_name`]).
    pub names: [Option<&'a str>; 2],
    /// Some hub reaches it now.
    pub reachable: bool,
    pub upgrade_required: bool,
    /// The kept catalog (possibly from before a disconnect).
    pub catalog: Option<&'a CatalogState>,
    /// The catalog is behind (resync pending).
    pub catalog_stale: bool,
    /// Its selected route lists `groups`: it can hold groups now.
    pub speaks_groups: bool,
    /// The catalog is the one kept from the last run and this run has not
    /// judged the machine yet ([`crate::client::CatalogView::held`]): its
    /// rows look as when last seen (reachable, not stale), without actions.
    pub held: bool,
    /// That route's hub lets this device change groups (`groups.create` in
    /// its hello).
    pub group_writes: bool,
    /// The first hub lists it as its own machine (`transport: local`): on a
    /// Mac, This Mac.
    pub first_hub_local: bool,
    /// The titles of the machine's conversations this client knows (by
    /// conversation id): the session's `info.title` of a watched or kept
    /// conversation.
    pub titles: Option<&'a HashMap<String, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Project,
    Machine,
    Home,
    Workspace,
    Agent,
}

/// Counts below (and including) a node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SidebarCounts {
    pub workspaces: u32,
    pub tabs: u32,
    /// Live terminals placed in the workspaces' tabs.
    pub terminals: u32,
    /// Of those, the ones running an agent.
    pub agents: u32,
    /// Of those, the ones whose status asks for attention.
    pub attention: u32,
}

/// The most urgent terminal status below a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusMark {
    /// The state word as the source sent it (`blocked`, `error`, `working`,
    /// `done`, `idle`, `unknown`, or a word this version does not know).
    pub state: String,
    pub reason: Option<String>,
    /// `blocked`, `error` or `done`: show an attention mark.
    pub attention: bool,
    /// The terminal it comes from.
    pub terminal_id: TerminalId,
}

/// An agent a row shows by its mark ([`SidebarNode::marks`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentMark {
    pub terminal_id: TerminalId,
    /// The agent's kind as its terminal reports it (`claude`, `codex`, …; a
    /// terminal an agent is being started in: the launcher's agent), the key
    /// of its brand mark; none for a terminal without an agent.
    pub kind: Option<String>,
    /// `blocked`, `error`, `done` or `working`.
    pub state: String,
    /// The pane's name as its tab strip shows it ([`pane_name`]); empty when
    /// nothing names it.
    pub title: String,
}

/// The most agents a row shows by their marks.
pub const MARKS: usize = 3;

/// The name the backends give a workspace made in the home folder (the
/// folder's name there): what makes it the home workspace (rule 10).
pub const HOME_NAME: &str = "~";

/// An Agents group (rule 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentGroup {
    Active,
    Done,
    Idle,
}

/// One Agents group and its rows, in order (rule 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarAgentGroup {
    pub group: AgentGroup,
    /// Ids of rows of [`Sidebar::agents`].
    pub agents: Vec<String>,
}

/// A management command a row allows, and the runtime to send it to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarAction {
    /// The capability entry (`workspace.rename`, `workspace.close:keep`, …).
    pub kind: String,
    pub runtime_id: RuntimeId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarNode {
    /// Stable across recomputations: `project:<name>`,
    /// `project:<name>/machine:<id>`, `machine:<id>`,
    /// `machine:<id>/home/<runtime id>`, `workspace:<id>`, `agent:<terminal id>`.
    pub id: String,
    pub kind: NodeKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub machine_id: Option<MachineId>,
    /// The runtime the row is in: every workspace, Home and agent row; a
    /// machine row only when its machine has one runtime; never a project.
    pub runtime_id: Option<RuntimeId>,
    pub workspace_id: Option<WorkspaceId>,
    pub terminal_id: Option<TerminalId>,
    /// `herdr`, `herdr-core`, … (display only; actions come from capabilities).
    pub backend: Option<String>,
    pub reachable: bool,
    pub stale: bool,
    /// Machine rows: the machine needs an upgrade before it can be used.
    pub upgrade_required: bool,
    /// Workspace rows: a linked worktree.
    pub linked_worktree: bool,
    /// Workspace rows: the workspace's own hue in degrees (`Workspace.hue`);
    /// a project on several machines: its first main workspace's (rule 9);
    /// `None` from an older source and on every other row. Display: the
    /// row's colour block.
    pub hue: Option<u16>,
    /// Rows of a main workspace (not a linked worktree): its repository's
    /// remote (`Workspace.remote_url`), whose owner's picture is the row's
    /// mark; a project on several machines: its first main workspace's
    /// (rule 9); `None` on every other row. Display: the project icon.
    pub remote_url: Option<String>,
    /// A runtime's Home row (rules 5, 10): the home workspace's own row, or
    /// the row of kind `Home` holding the group without one. Display: the
    /// house glyph where the row has no mark of its own.
    pub home: bool,
    pub counts: SidebarCounts,
    /// The most urgent status below and including the node (what a
    /// collapsed row shows).
    pub status: Option<StatusMark>,
    /// The node's own agents' status, without its children's (what an
    /// expanded row shows): a workspace's terminals, an agent's own; none
    /// for projects, machines and Home.
    pub own_status: Option<StatusMark>,
    /// Of the node's own terminals, the ones whose status asks for attention.
    pub own_attention: u32,
    /// The agents below and including the node to show by their marks
    /// (what a collapsed row shows): asking for the user (blocked, error)
    /// first, then done, then working; within a state in the tree's order;
    /// at most [`MARKS`].
    pub marks: Vec<AgentMark>,
    /// The same of the node's own agents only (what an expanded row shows):
    /// a workspace's terminals, an agent's own; none for projects, machines
    /// and Home.
    pub own_marks: Vec<AgentMark>,
    /// Agents rows: the agent's status alerts are muted
    /// ([`CatalogState::alerts_muted`]), so the row has no status and no
    /// attention and draws the muted glyph. False on every other row, whose
    /// status and attention leave muted agents out.
    pub muted: bool,
    /// Agents rows: the title of the agent's conversation (its session's
    /// `info.title`) when this client knows it; none on every other row.
    pub conversation_title: Option<String>,
    pub actions: Vec<SidebarAction>,
    /// From [`SidebarPrefs::collapsed`].
    pub collapsed: bool,
    pub children: Vec<SidebarNode>,
    /// Machine rows of a machine with more than one runtime: one row per
    /// runtime, id `<machine row id>#<runtime id>`, without children. Its
    /// counts and status roll up the children of this row in that runtime;
    /// `stale` is also set when that runtime is not live; its actions are
    /// that runtime's. Empty on every other row.
    pub runtimes: Vec<SidebarNode>,
}

/// One Workspace Group as the sidebar shows it (rule 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarGroup {
    /// `group:<store machine>/<group id>`: the filter button's identity.
    pub id: String,
    /// The target of writes: the group in its store.
    pub group_id: GroupId,
    pub store_machine_id: MachineId,
    pub name: String,
    /// The store is live and its route's hub lets this device write:
    /// Rename, Delete, Add/Remove and Remove Closed are on.
    pub editable: bool,
    /// The store is not reachable now: the last snapshot this client has.
    pub offline: bool,
    /// The shown members: workspace rows as under All (without children),
    /// in machine order, then the machine's workspace order.
    pub members: Vec<SidebarNode>,
    /// Members whose machine's current catalog has no such workspace: what
    /// Remove Closed Workspaces removes.
    pub closed: Vec<GroupMember>,
    /// Members that cannot be shown or judged now (machine not listed,
    /// never snapshotted, or behind).
    pub unavailable: u32,
}

/// The projection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Sidebar {
    pub shared_projects: Vec<SidebarNode>,
    pub machines: Vec<SidebarNode>,
    /// Every live terminal running an agent, in machine, workspace, tab and
    /// layout order (unplaced ones last per machine).
    pub agents: Vec<SidebarNode>,
    /// The agents in their groups (rule 8): Active, Done, Idle, each only
    /// with agents.
    pub agent_groups: Vec<SidebarAgentGroup>,
    /// Workspace Groups (rule 7).
    pub groups: Vec<SidebarGroup>,
    /// Where a new group goes (rule 7); `None` when no reachable machine
    /// speaks `groups`.
    pub group_home: Option<MachineId>,
}

/// What differs between two projections (by node id; children aside).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SidebarChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Nodes whose own values changed (title, status, counts, …).
    pub changed: Vec<String>,
    /// The order of the nodes (or groups) present in both differs.
    pub reordered: bool,
    /// [`Sidebar::group_home`] changed.
    pub group_home: bool,
}

impl SidebarChanges {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && !self.reordered
            && !self.group_home
    }
}

impl Sidebar {
    /// Every node in pre-order (shared projects, machines, agents).
    pub fn walk(&self) -> Vec<&SidebarNode> {
        fn go<'a>(n: &'a SidebarNode, out: &mut Vec<&'a SidebarNode>) {
            out.push(n);
            for c in &n.children {
                go(c, out);
            }
        }
        let mut out = Vec::new();
        for n in self
            .shared_projects
            .iter()
            .chain(&self.machines)
            .chain(&self.agents)
        {
            go(n, &mut out);
        }
        out
    }

    pub fn find(&self, id: &str) -> Option<&SidebarNode> {
        self.walk().into_iter().find(|n| n.id == id)
    }
}

/// What changed from `old` to `new`. Groups count by their id (`group:…`),
/// a group's members as part of its own values.
pub fn changes(old: &Sidebar, new: &Sidebar) -> SidebarChanges {
    /// A row's own values (not its children) are equal; nothing is copied.
    fn own_eq(a: &SidebarNode, b: &SidebarNode) -> bool {
        let SidebarNode {
            id,
            kind,
            title,
            subtitle,
            machine_id,
            runtime_id,
            workspace_id,
            terminal_id,
            backend,
            reachable,
            stale,
            upgrade_required,
            linked_worktree,
            hue,
            remote_url,
            home,
            counts,
            status,
            own_status,
            own_attention,
            marks,
            own_marks,
            muted,
            conversation_title,
            actions,
            collapsed,
            children: _,
            runtimes,
        } = a;
        (id, kind, title, subtitle, machine_id, runtime_id, workspace_id, terminal_id)
            == (&b.id, &b.kind, &b.title, &b.subtitle, &b.machine_id, &b.runtime_id, &b.workspace_id, &b.terminal_id)
            && (backend, reachable, stale, upgrade_required, linked_worktree, counts, status, actions, collapsed)
                == (&b.backend, &b.reachable, &b.stale, &b.upgrade_required, &b.linked_worktree, &b.counts, &b.status, &b.actions, &b.collapsed)
            && (own_status, own_attention, muted, runtimes, hue) == (&b.own_status, &b.own_attention, &b.muted, &b.runtimes, &b.hue)
            && (remote_url, home) == (&b.remote_url, &b.home)
            && (marks, own_marks, conversation_title) == (&b.marks, &b.own_marks, &b.conversation_title)
    }
    let a: Vec<&SidebarNode> = old.walk();
    let b: Vec<&SidebarNode> = new.walk();
    let am: HashMap<&str, &SidebarNode> = a.iter().map(|n| (n.id.as_str(), *n)).collect();
    let bm: HashMap<&str, &SidebarNode> = b.iter().map(|n| (n.id.as_str(), *n)).collect();
    let mut c = SidebarChanges::default();
    for n in &b {
        match am.get(n.id.as_str()) {
            None => c.added.push(n.id.clone()),
            Some(o) if !own_eq(o, n) => c.changed.push(n.id.clone()),
            _ => {}
        }
    }
    for n in &a {
        if !bm.contains_key(n.id.as_str()) {
            c.removed.push(n.id.clone());
        }
    }
    let ka: Vec<&str> = a
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| bm.contains_key(id))
        .collect();
    let kb: Vec<&str> = b
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| am.contains_key(id))
        .collect();
    c.reordered = ka != kb;
    let ga: HashMap<&str, &SidebarGroup> = old.groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let gb: HashMap<&str, &SidebarGroup> = new.groups.iter().map(|g| (g.id.as_str(), g)).collect();
    for g in &new.groups {
        match ga.get(g.id.as_str()) {
            None => c.added.push(g.id.clone()),
            Some(o) if *o != g => c.changed.push(g.id.clone()),
            _ => {}
        }
    }
    for g in &old.groups {
        if !gb.contains_key(g.id.as_str()) {
            c.removed.push(g.id.clone());
        }
    }
    let oa: Vec<&str> = old.groups.iter().map(|g| g.id.as_str()).filter(|id| gb.contains_key(id)).collect();
    let ob: Vec<&str> = new.groups.iter().map(|g| g.id.as_str()).filter(|id| ga.contains_key(id)).collect();
    c.reordered |= oa != ob;
    c.reordered |= old.agent_groups != new.agent_groups;
    c.group_home = old.group_home != new.group_home;
    c
}

// ---------------------------------------------------------------------------

const MACHINE_ACTIONS: &[&str] = &["workspace.create"];
const WORKSPACE_ACTIONS: &[&str] = &[
    "workspace.rename",
    "workspace.move",
    "workspace.close",
    "tab.create",
];
const REPO_ACTIONS: &[&str] = &["worktree.create", "worktree.open"];
const LINKED_ACTIONS: &[&str] = &["worktree.remove"];
const AGENT_ACTIONS: &[&str] = &["terminal.end"];

fn rank(state: &str) -> u8 {
    match state {
        "blocked" => 6,
        "error" => 5,
        "working" => 4,
        "done" => 3,
        "idle" => 1,
        "unknown" => 0,
        _ => 2,
    }
}

fn needs_attention(state: &str) -> bool {
    matches!(state, "blocked" | "error" | "done")
}

/// The terminal's status as a mark; none without a status, and none when its
/// status alerts are muted ([`CatalogState::alerts_muted`]), so that no row
/// shows or counts a muted terminal's status.
fn mark_of(st: &CatalogState, t: &Terminal) -> Option<StatusMark> {
    if st.alerts_muted(t.id.as_str()) {
        return None;
    }
    let s = t.status.as_ref()?;
    Some(StatusMark {
        state: s.state.clone(),
        reason: s.reason.clone(),
        attention: needs_attention(&s.state),
        terminal_id: t.id.clone(),
    })
}

/// Where an agent in `state` goes among a row's marks; `None`: it shows no
/// mark (idle, unknown, a word this version does not know).
fn mark_order(state: &str) -> Option<u8> {
    match state {
        "blocked" => Some(0),
        "error" => Some(1),
        "done" => Some(2),
        "working" => Some(3),
        _ => None,
    }
}

/// The terminal as a row's mark, shown in `pane` (none: in no pane); none
/// when its status shows no mark or its alerts are muted.
fn agent_mark(st: &CatalogState, t: &Terminal, pane: Option<&Pane>) -> Option<AgentMark> {
    let m = mark_of(st, t)?;
    mark_order(&m.state)?;
    Some(AgentMark {
        terminal_id: t.id.clone(),
        kind: t
            .agent
            .as_ref()
            .map(|a| a.kind.clone())
            .or_else(|| t.launch.as_ref().map(|l| l.agent.clone())),
        state: m.state,
        title: pane_name(st, pane, t),
    })
}

/// `marks` in mark order, the tree's order kept within a state (a stable
/// sort of lists concatenated in that order), cut to [`MARKS`]. Each list
/// already cut keeps the first [`MARKS`] of all.
fn cut_marks(mut marks: Vec<AgentMark>) -> Vec<AgentMark> {
    marks.sort_by_key(|m| mark_order(&m.state).unwrap_or(u8::MAX));
    marks.truncate(MARKS);
    marks
}

/// The marks of `nodes` together, in their order.
fn rolled<'a>(nodes: impl IntoIterator<Item = &'a SidebarNode>) -> Vec<AgentMark> {
    cut_marks(nodes.into_iter().flat_map(|n| n.marks.iter().cloned()).collect())
}

/// Where a terminal's own label comes from ([`terminal_label`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelSource {
    Title,
    Name,
    Agent,
    Folder,
}

/// A terminal's own label: its title, else its name, else its agent's name
/// (its kind without one), else its directory's last component; none when it
/// has none of them.
pub fn terminal_label(t: &Terminal) -> Option<(String, LabelSource)> {
    let set = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    set(&t.title)
        .map(|l| (l, LabelSource::Title))
        .or_else(|| set(&t.name).map(|l| (l, LabelSource::Name)))
        .or_else(|| {
            t.agent
                .as_ref()
                .map(|a| (set(&a.name).unwrap_or_else(|| a.kind.clone()), LabelSource::Agent))
        })
        .or_else(|| {
            t.cwd.as_deref().and_then(|c| {
                c.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                    .map(|l| (l.to_owned(), LabelSource::Folder))
            })
        })
}

/// The name of the launcher starting an agent in `t` (its runtime's
/// launcher of that agent, else the agent's word); none when no agent is
/// being started.
fn launcher_name(st: &CatalogState, t: &Terminal) -> Option<String> {
    let l = t.launch.as_ref()?;
    Some(
        st.runtime(t.runtime_id.as_str())
            .and_then(|r| r.launchers.iter().find(|x| x.agent == l.agent))
            .map(|x| x.name.clone())
            .unwrap_or_else(|| l.agent.clone()),
    )
}

/// A pane's name as its tab strip shows it: the pane's title; else, while
/// an agent is being started in it, the launcher's name; else its
/// terminal's label ([`terminal_label`]); else empty (the views say
/// Untitled).
pub fn pane_name(st: &CatalogState, pane: Option<&Pane>, t: &Terminal) -> String {
    if let Some(title) = pane.and_then(|p| p.title.as_deref()).filter(|s| !s.is_empty()) {
        return title.to_owned();
    }
    t.agent
        .is_none()
        .then(|| launcher_name(st, t))
        .flatten()
        .or_else(|| terminal_label(t).map(|(l, _)| l))
        .unwrap_or_default()
}

fn worse(a: Option<StatusMark>, b: Option<StatusMark>) -> Option<StatusMark> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(a), Some(b)) => Some(if rank(&b.state) > rank(&a.state) {
            b
        } else {
            a
        }),
    }
}

/// `kids` become `node`'s children: its counts, status and marks roll up
/// theirs; its own status and marks stay its own.
fn adopt(node: &mut SidebarNode, kids: Vec<SidebarNode>) {
    for c in &kids {
        add(&mut node.counts, &c.counts);
        node.status = worse(node.status.take(), c.status.clone());
    }
    node.marks = cut_marks(node.marks.iter().chain(kids.iter().flat_map(|c| &c.marks)).cloned().collect());
    node.children.extend(kids);
}

fn add(a: &mut SidebarCounts, b: &SidebarCounts) {
    a.workspaces += b.workspaces;
    a.tabs += b.tabs;
    a.terminals += b.terminals;
    a.agents += b.agents;
    a.attention += b.attention;
}

/// Capability entries of `rt` whose kind is one of `kinds`.
fn actions(st: &CatalogState, rt: &RuntimeId, kinds: &[&str], usable: bool) -> Vec<SidebarAction> {
    if !usable {
        return Vec::new();
    }
    let Some(r) = st.runtime(rt.as_str()) else {
        return Vec::new();
    };
    if r.freshness != Freshness::Live {
        return Vec::new();
    }
    let mut out: Vec<SidebarAction> = Vec::new();
    for k in kinds {
        for c in &r.capabilities {
            let (kind, _) = yahui_protocol::command::split_capability(c);
            if kind == *k {
                out.push(SidebarAction {
                    kind: c.clone(),
                    runtime_id: rt.clone(),
                });
            }
        }
    }
    out
}

/// One machine's catalog, prepared.
struct Prepared<'a> {
    src: SidebarSource<'a>,
    st: Option<&'a CatalogState>,
    stale: bool,
    /// Workspaces in sidebar order (runtimes by session name, backend, id;
    /// then Herdr's order).
    order: Vec<&'a Workspace>,
}

fn prepare<'a>(src: SidebarSource<'a>) -> Prepared<'a> {
    let stale = !src.reachable || src.catalog_stale;
    let mut order = Vec::new();
    if let Some(st) = src.catalog {
        let mut rts: Vec<_> = st.runtimes().collect();
        rts.sort_by(|a, b| {
            (&a.session_name, a.backend.as_str(), &a.id).cmp(&(
                &b.session_name,
                b.backend.as_str(),
                &b.id,
            ))
        });
        for r in rts {
            let mut ws: Vec<&Workspace> =
                st.workspaces().filter(|w| w.runtime_id == r.id).collect();
            ws.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
            order.extend(ws);
        }
    }
    Prepared {
        src,
        st: src.catalog,
        stale,
        order,
    }
}

/// A path in one comparable form against `home`: `~` and `~/…` expanded,
/// trailing slashes dropped, macOS's `/private/{var,tmp,etc}` as the
/// `/var`, `/tmp`, `/etc` it is linked from.
fn normal_path(path: &str, home: &str) -> String {
    let path = path.trim();
    let mut p = if path == "~" {
        home.to_owned()
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        path.to_owned()
    };
    while p.len() > 1 && p.ends_with('/') {
        p.pop();
    }
    for dir in ["/var", "/tmp", "/etc"] {
        let private = format!("/private{dir}");
        if p == private || p.starts_with(&format!("{private}/")) {
            p.replace_range(..private.len(), dir);
        }
    }
    p
}

/// Rule 5: the workspace's directory is its machine's home directory.
fn is_home(st: Option<&CatalogState>, w: &Workspace) -> bool {
    let home = st.and_then(|s| s.home()).filter(|h| !h.trim().is_empty());
    let root = w.root.as_deref().filter(|r| !r.trim().is_empty());
    match (home, root) {
        (Some(home), Some(root)) => normal_path(root, home) == normal_path(home, home),
        _ => false,
    }
}

fn is_linked(w: &Workspace) -> bool {
    w.worktree.as_ref().is_some_and(|t| t.is_linked_worktree)
}

/// Rule 1.
fn project_name(p: &Prepared, w: &Workspace) -> String {
    let Some(wt) = w.worktree.as_ref().filter(|t| t.is_linked_worktree) else {
        return w.label.clone();
    };
    let main = |same_rt: bool| {
        p.order.iter().find(|m| {
            m.worktree
                .as_ref()
                .is_some_and(|t| !t.is_linked_worktree && t.repo_key == wt.repo_key)
                && (!same_rt || m.runtime_id == w.runtime_id)
        })
    };
    main(true)
        .or_else(|| main(false))
        .map(|m| m.label.clone())
        .unwrap_or_else(|| wt.repo_name.clone())
}

impl<'a> Prepared<'a> {
    fn workspace_node(&self, w: &Workspace, prefs: &SidebarPrefs) -> SidebarNode {
        let st = self.st.expect("workspaces come from a catalog");
        let rt = st.runtime(w.runtime_id.as_str());
        let mut counts = SidebarCounts {
            workspaces: 1,
            ..SidebarCounts::default()
        };
        let mut status = None;
        let mut marks = Vec::new();
        let mut tabs: Vec<_> = st.tabs().filter(|t| t.workspace_id == w.id).collect();
        tabs.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        let mut seen = BTreeSet::new();
        for t in &tabs {
            counts.tabs += 1;
            for pid in &t.pane_ids {
                let pane = st.pane(pid.as_str());
                let Some(tid) = pane.and_then(|p| p.content.terminal_id()) else {
                    continue;
                };
                let Some(term) = st.terminal(tid.as_str()) else {
                    continue;
                };
                if !seen.insert(tid.clone()) || term.lifecycle.as_str() != "live" {
                    continue;
                }
                counts.terminals += 1;
                if term.agent.is_some() || term.launch.is_some() {
                    counts.agents += 1;
                }
                let m = mark_of(st, term);
                if m.as_ref().is_some_and(|m| m.attention) {
                    counts.attention += 1;
                }
                status = worse(status, m);
                marks.extend(agent_mark(st, term, pane));
            }
        }
        let marks = cut_marks(marks);
        let stale = self.stale || rt.is_none_or(|r| r.freshness != Freshness::Live);
        let usable = !stale && !self.src.held;
        let mut acts = actions(st, &w.runtime_id, WORKSPACE_ACTIONS, usable);
        if w.worktree.is_some() {
            acts.extend(actions(st, &w.runtime_id, REPO_ACTIONS, usable));
        }
        if is_linked(w) {
            acts.extend(actions(st, &w.runtime_id, LINKED_ACTIONS, usable));
        }
        let id = format!("workspace:{}", w.id);
        SidebarNode {
            collapsed: prefs.collapsed.contains(&id),
            id,
            kind: NodeKind::Workspace,
            title: w.label.clone(),
            subtitle: w.branch.clone(),
            machine_id: Some(self.src.id.clone()),
            runtime_id: Some(w.runtime_id.clone()),
            workspace_id: Some(w.id.clone()),
            terminal_id: None,
            backend: rt.map(|r| r.backend.as_str().to_owned()),
            reachable: self.src.reachable,
            stale,
            upgrade_required: false,
            linked_worktree: is_linked(w),
            hue: w.hue,
            remote_url: w.remote_url.clone().filter(|_| !is_linked(w)),
            home: false,
            own_attention: counts.attention,
            own_status: status.clone(),
            own_marks: marks.clone(),
            marks,
            muted: false,
            conversation_title: None,
            counts,
            status,
            actions: acts,
            children: Vec::new(),
            runtimes: Vec::new(),
        }
    }

    /// A project's workspaces on one machine of a project on several machines
    /// (project → machine → worktree): each main repository first,
    /// its linked worktrees after it as siblings (not its children), then
    /// linked worktrees without a main here.
    fn flat_group_nodes(&self, ws: &[&Workspace], prefs: &SidebarPrefs) -> Vec<SidebarNode> {
        let mut out = Vec::new();
        for mut n in self.group_nodes(ws, prefs) {
            let kids = std::mem::take(&mut n.children);
            if !kids.is_empty() {
                // The main's own counts and status, without its worktrees'.
                if let Some(w) = ws.iter().find(|w| Some(&w.id) == n.workspace_id.as_ref()) {
                    let own = self.workspace_node(w, prefs);
                    n.counts = own.counts;
                    n.status = own.status;
                    n.marks = own.marks;
                }
            }
            out.push(n);
            out.extend(kids);
        }
        out
    }

    /// A group's workspaces: mains (each with its linked worktrees in its
    /// own runtime), then linked worktrees without a main in the group and
    /// their runtime.
    fn group_nodes(&self, ws: &[&Workspace], prefs: &SidebarPrefs) -> Vec<SidebarNode> {
        let mut out = Vec::new();
        let mut placed = BTreeSet::new();
        for m in ws.iter().filter(|w| !is_linked(w)) {
            let mut node = self.workspace_node(m, prefs);
            let mut kids = Vec::new();
            if let Some(key) = m.worktree.as_ref().map(|t| &t.repo_key) {
                let linked: Vec<&&Workspace> = ws
                    .iter()
                    .filter(|w| {
                        is_linked(w)
                            && !placed.contains(&w.id)
                            && w.runtime_id == m.runtime_id
                            && w.worktree.as_ref().is_some_and(|t| &t.repo_key == key)
                    })
                    .collect();
                for l in linked {
                    placed.insert(l.id.clone());
                    kids.push(self.workspace_node(l, prefs));
                }
            }
            adopt(&mut node, kids);
            out.push(node);
        }
        for l in ws
            .iter()
            .filter(|w| is_linked(w) && !placed.contains(&w.id))
        {
            out.push(self.workspace_node(l, prefs));
        }
        out
    }

    fn container(
        &self,
        id: String,
        kind: NodeKind,
        title: String,
        children: Vec<SidebarNode>,
        prefs: &SidebarPrefs,
    ) -> SidebarNode {
        let mut counts = SidebarCounts::default();
        let mut status = None;
        for c in &children {
            add(&mut counts, &c.counts);
            status = worse(status, c.status.clone());
        }
        let machine_row = kind == NodeKind::Machine;
        let mut acts = Vec::new();
        let mut runtime_id = None;
        let mut backend = None;
        let mut runtimes = Vec::new();
        // A machine none of whose runtimes is live is offline as a whole.
        let mut none_live = false;
        if machine_row {
            if let Some(st) = self.st {
                let mut rts: Vec<_> = st.runtimes().collect();
                none_live = !rts.is_empty() && rts.iter().all(|r| r.freshness != Freshness::Live);
                rts.sort_by(|a, b| (&a.session_name, &a.id).cmp(&(&b.session_name, &b.id)));
                if rts.len() == 1 {
                    runtime_id = Some(rts[0].id.clone());
                    backend = Some(rts[0].backend.as_str().to_owned());
                }
                for r in &rts {
                    let acts_here = actions(st, &r.id, MACHINE_ACTIONS, !self.stale && !self.src.held);
                    acts.extend(acts_here.iter().cloned());
                    if rts.len() == 1 {
                        continue;
                    }
                    // The runtime's own row: the rollup of this row's children in it.
                    // Every child of a machine row is in one runtime (a workspace
                    // row, or a runtime's Home row, which carries its runtime), so
                    // the runtime rows add up to the machine row.
                    let mut rc = SidebarCounts::default();
                    let mut rs = None;
                    let mine: Vec<&SidebarNode> =
                        children.iter().filter(|c| c.runtime_id.as_ref() == Some(&r.id)).collect();
                    for c in &mine {
                        add(&mut rc, &c.counts);
                        rs = worse(rs, c.status.clone());
                    }
                    let rm = rolled(mine);
                    let rid = format!("{id}#{}", r.id);
                    runtimes.push(SidebarNode {
                        collapsed: prefs.collapsed.contains(&rid),
                        id: rid,
                        kind,
                        title: title.clone(),
                        subtitle: None,
                        machine_id: Some(self.src.id.clone()),
                        runtime_id: Some(r.id.clone()),
                        workspace_id: None,
                        terminal_id: None,
                        backend: Some(r.backend.as_str().to_owned()),
                        reachable: self.src.reachable,
                        stale: self.stale || r.freshness != Freshness::Live,
                        upgrade_required: self.src.upgrade_required,
                        linked_worktree: false,
                        hue: None,
                        remote_url: None,
                        home: false,
                        counts: rc,
                        status: rs,
                        own_status: None,
                        own_attention: 0,
                        marks: rm,
                        own_marks: Vec::new(),
                        muted: false,
                        conversation_title: None,
                        actions: acts_here,
                        children: Vec::new(),
                        runtimes: Vec::new(),
                    });
                }
            }
        }
        SidebarNode {
            collapsed: prefs.collapsed.contains(&id),
            id,
            kind,
            title,
            subtitle: None,
            machine_id: Some(self.src.id.clone()),
            runtime_id,
            workspace_id: None,
            terminal_id: None,
            backend,
            reachable: self.src.reachable,
            stale: self.stale || self.st.is_none() || none_live,
            upgrade_required: machine_row && self.src.upgrade_required,
            linked_worktree: false,
            hue: None,
            remote_url: None,
            home: kind == NodeKind::Home,
            counts,
            status,
            own_status: None,
            own_attention: 0,
            marks: rolled(&children),
            own_marks: Vec::new(),
            muted: false,
            conversation_title: None,
            actions: acts,
            children,
            runtimes,
        }
    }

    fn agents(&self, out: &mut Vec<SidebarNode>, prefs: &SidebarPrefs) {
        let Some(st) = self.st else { return };
        let mut seen = BTreeSet::new();
        let mut push = |t: &Terminal, pane: Option<&Pane>, subtitle: Option<String>, manual: Option<String>| {
            // An agent being started (`launch`) is listed from the start,
            // under its launcher's name until the agent itself is known.
            if (t.agent.is_none() && t.launch.is_none())
                || t.lifecycle.as_str() != "live"
                || !seen.insert(t.id.clone())
            {
                return;
            }
            let rt = st.runtime(t.runtime_id.as_str());
            let name = match &t.agent {
                Some(a) => a.name.clone().unwrap_or_else(|| a.kind.clone()),
                None => launcher_name(st, t).unwrap_or_default(),
            };
            let stale = self.stale || rt.is_none_or(|r| r.freshness != Freshness::Live);
            let id = format!("agent:{}", t.id);
            let m = mark_of(st, t);
            let marks: Vec<AgentMark> = agent_mark(st, t, pane).into_iter().collect();
            out.push(SidebarNode {
                collapsed: prefs.collapsed.contains(&id),
                id,
                kind: NodeKind::Agent,
                title: manual.unwrap_or(name),
                subtitle,
                machine_id: Some(self.src.id.clone()),
                runtime_id: Some(t.runtime_id.clone()),
                workspace_id: None,
                terminal_id: Some(t.id.clone()),
                backend: rt.map(|r| r.backend.as_str().to_owned()),
                reachable: self.src.reachable,
                stale,
                upgrade_required: false,
                linked_worktree: false,
                hue: None,
                remote_url: None,
                home: false,
                counts: SidebarCounts {
                    terminals: 1,
                    agents: 1,
                    attention: u32::from(m.as_ref().is_some_and(|m| m.attention)),
                    ..SidebarCounts::default()
                },
                own_attention: u32::from(m.as_ref().is_some_and(|m| m.attention)),
                own_status: m.clone(),
                status: m,
                own_marks: marks.clone(),
                marks,
                muted: st.alerts_muted(t.id.as_str()),
                conversation_title: conversation_title(t, self.src.titles),
                actions: actions(st, &t.runtime_id, AGENT_ACTIONS, !stale && !self.src.held),
                children: Vec::new(),
                runtimes: Vec::new(),
            });
        };
        for w in &self.order {
            let mut tabs: Vec<_> = st.tabs().filter(|t| t.workspace_id == w.id).collect();
            tabs.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
            for tab in tabs {
                for pid in &tab.pane_ids {
                    let pane = st.pane(pid.as_str());
                    if let Some(t) = pane
                        .and_then(|p| p.content.terminal_id())
                        .and_then(|t| st.terminal(t.as_str()))
                    {
                        let manual = manual_title(pane.and_then(|p| p.title.as_deref()), &tab.label);
                        push(t, pane, Some(format!("{} / {}", w.label, tab.label)), manual);
                    }
                }
            }
        }
        let mut rest: Vec<&Terminal> = st.terminals().collect();
        rest.sort_by(|a, b| a.id.cmp(&b.id));
        for t in rest {
            push(t, None, None, None);
        }
    }
}

/// The conversation a terminal's agent is bound to (else the one it is
/// active in).
fn conversation_of(t: &Terminal) -> Option<&ConversationId> {
    match &t.chat_binding {
        ChatBinding::Bound { conversation_id, .. } => Some(conversation_id),
        _ => t.active_conversation_id.as_ref(),
    }
}

/// The title of a terminal's conversation for its Agents row: the
/// catalog's (`Terminal.conversation_title`, which the source publishes
/// for every agent, watched or not), else this client's watch of the
/// conversation or the one it kept (`titles`), else the terminal's own
/// title (`Terminal.title`, what the agent set on its terminal: an agent
/// whose records carry no title still names its session there), else none
/// (the row keeps its own title). The catalog's wins over a watch: while a
/// conversation is read the source publishes the reader's own title there,
/// so a watch is newer only until that publish, and every device shows the
/// same one.
fn conversation_title(t: &Terminal, titles: Option<&HashMap<String, String>>) -> Option<String> {
    let given = |s: &&str| !s.trim().is_empty();
    t.conversation_title
        .as_deref()
        .filter(given)
        .or_else(|| conversation_of(t).and_then(|c| titles?.get(c.as_str())).map(String::as_str).filter(given))
        .or_else(|| t.title.as_deref().filter(given))
        .map(|s| s.trim().to_owned())
}

/// Rule 8: the agent's group, and its place among the group's states
/// (blocked, error, working; one for Done and Idle).
fn agent_group(st: &CatalogState, t: &Terminal) -> (AgentGroup, u8) {
    let state = t.status.as_ref().map(|s| s.state.as_str());
    match state {
        Some("blocked") => (AgentGroup::Active, 0),
        Some("error") => (AgentGroup::Active, 1),
        Some("working") => (AgentGroup::Active, 2),
        _ if t.agent.is_none() && t.launch.is_some() => (AgentGroup::Active, 2),
        Some("done") if !st.alerts_muted(t.id.as_str()) => (AgentGroup::Done, 0),
        _ => (AgentGroup::Idle, 0),
    }
}

/// Rule 8 over the Agents rows of `prepared` (`agents`, in the tree's order).
fn agent_groups(prepared: &[Prepared], agents: &[SidebarNode]) -> Vec<SidebarAgentGroup> {
    let mut keyed: Vec<(AgentGroup, u8, std::cmp::Reverse<&str>, &str)> = Vec::new();
    for n in agents {
        let found = prepared.iter().find(|p| n.machine_id.as_ref() == Some(p.src.id)).and_then(|p| {
            let st = p.st?;
            Some((st, st.terminal(n.terminal_id.as_ref()?.as_str())?))
        });
        let Some((st, t)) = found else { continue };
        let (g, rank) = agent_group(st, t);
        let at = t.status.as_ref().map(|s| s.observed_at.as_str()).unwrap_or("");
        keyed.push((g, rank, std::cmp::Reverse(at), n.id.as_str()));
    }
    // Stable: the tree's order among equals.
    keyed.sort_by(|a, b| (a.0 as u8, a.1, a.2).cmp(&(b.0 as u8, b.1, b.2)));
    let mut out: Vec<SidebarAgentGroup> = Vec::new();
    for (g, _, _, id) in keyed {
        match out.last_mut() {
            Some(last) if last.group == g => last.agents.push(id.to_owned()),
            _ => out.push(SidebarAgentGroup { group: g, agents: vec![id.to_owned()] }),
        }
    }
    out
}

/// The title the user gave an agent's place by hand, if any: a tab
/// named by hand (its default label is a plain number) and a pane with a title
/// (a pane has none by default). Both: "pane · tab"; one: that one; none: `None`
/// (the agent's own name stays the row's title).
pub fn manual_title(pane_title: Option<&str>, tab_label: &str) -> Option<String> {
    let pane = pane_title.map(str::trim).filter(|s| !s.is_empty());
    let tab = tab_label.trim();
    let tab = (!tab.is_empty() && !tab.chars().all(|c| c.is_ascii_digit())).then_some(tab);
    match (pane, tab) {
        (Some(p), Some(t)) => Some(format!("{p} · {t}")),
        (Some(p), None) => Some(p.to_owned()),
        (None, Some(t)) => Some(t.to_owned()),
        (None, None) => None,
    }
}

/// The sidebar of `machines` (in input order) under `prefs`, without
/// Workspace Groups (see [`project_with_groups`]).
pub fn project(machines: &[SidebarSource], prefs: &SidebarPrefs) -> Sidebar {
    project_with_groups(machines, &[], prefs)
}

/// Rule 7: the groups of `stores` over the prepared machines.
fn groups_of(prepared: &[Prepared], stores: &[GroupStore], prefs: &SidebarPrefs) -> Vec<SidebarGroup> {
    let pos = |m: &MachineId| prepared.iter().position(|p| p.src.id == m);
    let mut ordered: Vec<&GroupStore> = stores.iter().collect();
    // Stable: stores of listed machines in machine order, the others after.
    ordered.sort_by_key(|s| pos(&s.machine_id).unwrap_or(usize::MAX));
    let mut out = Vec::new();
    for store in ordered {
        let src = pos(&store.machine_id).map(|i| prepared[i].src);
        let live = store.state == StoreState::Live && src.is_some_and(|s| s.reachable && s.speaks_groups);
        let editable = live && src.is_some_and(|s| s.group_writes);
        for g in &store.groups {
            let set: HashSet<(&str, &str)> = g
                .members
                .iter()
                .map(|m| (m.machine_id.as_str(), m.workspace_id.as_str()))
                .collect();
            let mut members = Vec::new();
            for p in prepared {
                for w in &p.order {
                    if set.contains(&(p.src.id.as_str(), w.id.as_str())) {
                        members.push(p.workspace_node(w, prefs));
                    }
                }
            }
            let mut closed = Vec::new();
            let mut unavailable = 0u32;
            for m in &g.members {
                let Some(p) = pos(&m.machine_id).map(|i| &prepared[i]) else {
                    unavailable += 1;
                    continue;
                };
                let Some(st) = p.st else {
                    unavailable += 1;
                    continue;
                };
                if st.workspaces().any(|w| w.id == m.workspace_id) {
                    continue; // shown
                }
                if p.src.reachable && !p.src.catalog_stale && !p.src.held {
                    closed.push(m.clone());
                } else {
                    unavailable += 1;
                }
            }
            out.push(SidebarGroup {
                id: format!("group:{}/{}", store.machine_id, g.id),
                group_id: g.id.clone(),
                store_machine_id: store.machine_id.clone(),
                name: g.name.clone(),
                editable,
                offline: !live,
                members,
                closed,
                unavailable,
            });
        }
    }
    out
}

/// Rule 7: where a new group goes.
fn group_home_of(prepared: &[Prepared], stores: &[GroupStore], prefs: &SidebarPrefs) -> Option<MachineId> {
    let candidates: Vec<&SidebarSource> = prepared
        .iter()
        .map(|p| &p.src)
        .filter(|s| s.reachable && s.speaks_groups)
        .collect();
    if let Some(chosen) = &prefs.group_home {
        if let Some(s) = candidates.iter().find(|s| s.id.as_str() == chosen) {
            return Some(s.id.clone());
        }
    }
    let held = |s: &SidebarSource| {
        stores
            .iter()
            .find(|x| &x.machine_id == s.id)
            .map_or(0, |x| x.groups.len())
    };
    let mut best: Option<(&SidebarSource, usize)> = None;
    for s in &candidates {
        let n = held(s);
        if n > 0 && best.is_none_or(|(_, b)| n > b) {
            best = Some((s, n));
        }
    }
    best.map(|(s, _)| s)
        .or_else(|| candidates.iter().copied().find(|s| s.first_hub_local))
        .or_else(|| candidates.first().copied())
        .map(|s| s.id.clone())
}

/// The sidebar of `machines` (in input order) and the Workspace Groups of
/// `stores` under `prefs`.
pub fn project_with_groups(
    machines: &[SidebarSource],
    stores: &[GroupStore],
    prefs: &SidebarPrefs,
) -> Sidebar {
    // Rule 4: machine order.
    let mut ordered: Vec<SidebarSource> = Vec::new();
    for id in &prefs.machine_order {
        if let Some(m) = machines.iter().find(|m| m.id.as_str() == id) {
            if !ordered.iter().any(|o| o.id == m.id) {
                ordered.push(*m);
            }
        }
    }
    for m in machines {
        if !ordered.iter().any(|o| o.id == m.id) {
            ordered.push(*m);
        }
    }
    let prepared: Vec<Prepared> = ordered.into_iter().map(prepare).collect();

    // Rules 1, 2, 5: project names per machine; shared when on ≥ 2 machines.
    let mut on_machines: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut names: Vec<HashMap<WorkspaceId, String>> = Vec::new();
    for (i, p) in prepared.iter().enumerate() {
        let mut n = HashMap::new();
        for w in &p.order {
            if is_home(p.st, w) {
                continue;
            }
            let name = project_name(p, w);
            on_machines.entry(name.clone()).or_default().insert(i);
            n.insert(w.id.clone(), name);
        }
        names.push(n);
    }
    let shared: BTreeSet<&String> = on_machines
        .iter()
        .filter(|(_, ms)| prefs.group_projects && ms.len() >= 2)
        .map(|(k, _)| k)
        .collect();

    let mut shared_names: Vec<&String> = shared.iter().copied().collect();
    shared_names.sort_by(|a, b| (a.to_lowercase(), *a).cmp(&(b.to_lowercase(), *b)));
    let mut shared_projects = Vec::new();
    for name in shared_names {
        let pid = format!("project:{name}");
        let mut children = Vec::new();
        for (i, p) in prepared.iter().enumerate() {
            let ws: Vec<&Workspace> = p
                .order
                .iter()
                .copied()
                .filter(|w| names[i].get(&w.id) == Some(name))
                .collect();
            if ws.is_empty() {
                continue;
            }
            let nodes = p.flat_group_nodes(&ws, prefs);
            children.push(p.container(
                format!("{pid}/machine:{}", p.src.id),
                NodeKind::Machine,
                p.src.name.to_owned(),
                nodes,
                prefs,
            ));
        }
        let mut counts = SidebarCounts::default();
        let mut status = None;
        let mut stale = false;
        for c in &children {
            add(&mut counts, &c.counts);
            status = worse(status, c.status.clone());
            stale |= c.stale;
        }
        // Rule 9: the mark of the first main workspace.
        let first_main = children
            .iter()
            .flat_map(|m| &m.children)
            .find(|n| n.kind == NodeKind::Workspace && !n.linked_worktree);
        let (hue, remote_url) = first_main.map_or((None, None), |n| (n.hue, n.remote_url.clone()));
        // Actions live on the machine rows of the machine section.
        for c in &mut children {
            c.actions.clear();
            for r in &mut c.runtimes {
                r.actions.clear();
            }
        }
        shared_projects.push(SidebarNode {
            collapsed: prefs.collapsed.contains(&pid),
            id: pid,
            kind: NodeKind::Project,
            title: name.clone(),
            subtitle: None,
            machine_id: None,
            runtime_id: None,
            workspace_id: None,
            terminal_id: None,
            backend: None,
            reachable: children.iter().any(|c| c.reachable),
            stale,
            upgrade_required: false,
            linked_worktree: false,
            hue,
            remote_url,
            home: false,
            counts,
            status,
            own_status: None,
            own_attention: 0,
            marks: rolled(&children),
            own_marks: Vec::new(),
            muted: false,
            conversation_title: None,
            actions: Vec::new(),
            children,
            runtimes: Vec::new(),
        });
    }

    // Rules 3, 5, 6: machine groups.
    let mut machine_nodes = Vec::new();
    let mut agents = Vec::new();
    for (i, p) in prepared.iter().enumerate() {
        // A project's group, or a runtime's Home group (rule 5: a home
        // workspace has no project name).
        #[derive(PartialEq)]
        enum Key<'a> {
            Project(&'a String),
            Home(&'a RuntimeId),
        }
        let mut groups: Vec<(Key, Vec<&Workspace>)> = Vec::new();
        for w in &p.order {
            let key = match names[i].get(&w.id) {
                Some(n) if shared.contains(n) => continue,
                Some(n) => Key::Project(n),
                None => Key::Home(&w.runtime_id),
            };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(w),
                None => groups.push((key, vec![w])),
            }
        }
        if prefs.home_first {
            // A stable sort: only the Home groups move, keeping their order.
            groups.sort_by_key(|(k, _)| matches!(k, Key::Project(_)));
        }
        let mut children = Vec::new();
        for (key, ws) in groups {
            match key {
                Key::Project(_) => children.extend(p.group_nodes(&ws, prefs)),
                Key::Home(rt) => {
                    let id = format!("machine:{}/home/{rt}", p.src.id);
                    // Rule 10: the home workspace is the row, the others its children.
                    let at = ws.iter().position(|w| w.label == HOME_NAME);
                    let mut nodes: Vec<SidebarNode> = ws.iter().map(|w| p.workspace_node(w, prefs)).collect();
                    let home = match at {
                        Some(i) => {
                            let mut row = nodes.remove(i);
                            adopt(&mut row, nodes);
                            row.collapsed = prefs.collapsed.contains(&id);
                            row.id = id;
                            row.title = "Home".into();
                            row.home = true;
                            row
                        }
                        None => {
                            let mut row = p.container(id, NodeKind::Home, "Home".into(), nodes, prefs);
                            row.runtime_id = Some(rt.clone());
                            row.backend = p
                                .st
                                .and_then(|st| st.runtime(rt.as_str()))
                                .map(|r| r.backend.as_str().to_owned());
                            row
                        }
                    };
                    children.push(home);
                }
            }
        }
        machine_nodes.push(p.container(
            format!("machine:{}", p.src.id),
            NodeKind::Machine,
            p.src.name.to_owned(),
            children,
            prefs,
        ));
        p.agents(&mut agents, prefs);
    }
    Sidebar {
        shared_projects,
        machines: machine_nodes,
        agent_groups: agent_groups(&prepared, &agents),
        agents,
        groups: groups_of(&prepared, stores, prefs),
        group_home: group_home_of(&prepared, stores, prefs),
    }
}

/// The inputs of the projection from a client's current state.
pub fn sources_of<'a>(
    machines: &'a [MachineView],
    catalogs: &'a [Option<CatalogView>],
) -> Vec<SidebarSource<'a>> {
    machines
        .iter()
        .zip(catalogs)
        .map(|(m, c)| source(m, c.as_ref().map(|c| (&c.state, c.stale, c.held))))
        .collect()
}

/// One machine's input: its catalog, whether that is stale (`None`: no
/// catalog kept, which counts as stale) and whether it is held.
fn source<'a>(m: &'a MachineView, catalog: Option<(&'a CatalogState, bool, bool)>) -> SidebarSource<'a> {
    let selected = m
        .selected_hub
        .and_then(|h| m.routes.iter().find(|r| r.hub == h));
    let held = catalog.is_some_and(|(_, _, held)| held);
    SidebarSource {
        id: &m.id,
        name: &m.name,
        names: [Some(&m.label), m.herdr_name.as_deref()],
        reachable: m.reachable || held,
        upgrade_required: !m.upgrade_required().is_empty(),
        catalog: catalog.map(|(c, _, _)| c),
        catalog_stale: !held && catalog.is_none_or(|(_, stale, _)| stale),
        held,
        speaks_groups: m.reachable
            && selected.is_some_and(|r| r.protocols.contains_key(yahui_protocol::version::GROUPS)),
        group_writes: selected.is_some_and(|r| r.group_writes),
        first_hub_local: m.routes.iter().any(|r| {
            r.hub == 0
                && matches!(
                    r.kind,
                    crate::route::RouteKind::Direct | crate::route::RouteKind::RelayDirect
                )
        }),
        titles: None,
    }
}

impl Client {
    /// The sidebar of every machine this client knows, from the catalogs it
    /// keeps (watch them with [`Client::watch_catalog`]; a machine whose
    /// catalog is not kept is a machine row only), with the Workspace
    /// Groups it keeps ([`Client::watch_groups`]).
    pub fn sidebar(&self, prefs: &SidebarPrefs) -> Sidebar {
        self.with_sidebar_sources(|sources, stores| project_with_groups(sources, stores, prefs))
    }

    /// `f` over the projection's inputs: every machine with its kept
    /// catalog and the conversation titles this client knows, and the
    /// Workspace Groups it keeps (the sidebar's and the search's).
    pub(crate) fn with_sidebar_sources<R>(&self, f: impl FnOnce(&[SidebarSource], &[GroupStore]) -> R) -> R {
        let machines = self.machines();
        // Shared, not copied: the projection only reads them.
        let catalogs: Vec<Option<crate::client::SharedCatalog>> =
            machines.iter().map(|m| self.catalog_shared(&m.id)).collect();
        let titles = self.conversation_titles();
        let sources: Vec<SidebarSource> = machines
            .iter()
            .zip(&catalogs)
            .map(|(m, c)| SidebarSource {
                titles: titles.get(&m.id),
                ..source(m, c.as_ref().map(|c| (&*c.state, c.stale, c.held)))
            })
            .collect();
        f(&sources, &self.groups())
    }

    /// The titles of the conversations this client knows, by machine and
    /// conversation id: a watched conversation's (its state now), else the
    /// one this device kept from an earlier run. An Agents row takes the
    /// catalog's before these ([`conversation_title`]).
    fn conversation_titles(&self) -> HashMap<MachineId, HashMap<String, String>> {
        let mut out: HashMap<MachineId, HashMap<String, String>> = HashMap::new();
        let mut put = |(m, c, t): (MachineId, String, String)| {
            out.entry(m).or_default().insert(c, t);
        };
        self.kept_titles().into_iter().for_each(&mut put);
        self.kept_watches().lock().unwrap().titles().into_iter().for_each(&mut put);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// (id, label, order, worktree (repo_key, linked), terminals (id, agent, status)).
    type Ws<'a> = (
        &'a str,
        &'a str,
        i64,
        Option<(&'a str, bool)>,
        Vec<(&'a str, bool, Option<&'a str>)>,
    );

    fn catalog(m: &str, caps: &[&str], ws: Vec<Ws>) -> CatalogState {
        let rt = format!("rt-{m}");
        let mut workspaces = Vec::new();
        let mut tabs = Vec::new();
        let mut panes = Vec::new();
        let mut terminals = Vec::new();
        for (id, label, order, wt, terms) in ws {
            let worktree = wt.map(|(key, linked)| {
                json!({"repo_key": key, "repo_name": format!("repo-{key}"),
                       "checkout_path": format!("/src/{id}"), "is_linked_worktree": linked})
            });
            workspaces.push(
                json!({"id": id, "runtime_id": rt, "label": label, "order": order,
                "active_tab_id": null, "worktree": worktree, "branch": wt.map(|_| "main"),
                "revision": "1"}),
            );
            let tab = format!("{id}-tab");
            let pids: Vec<String> = terms
                .iter()
                .take(1)
                .map(|(t, _, _)| format!("{t}-pane"))
                .collect();
            let layout = pids.first().map(|p| json!({"kind": "pane", "pane_id": p}));
            tabs.push(
                json!({"id": tab, "workspace_id": id, "label": "t", "order": 0,
                "pane_ids": pids, "layout": layout, "revision": "1"}),
            );
            for (i, (t, agent, status)) in terms.into_iter().enumerate() {
                if i == 0 {
                    panes.push(json!({"id": format!("{t}-pane"), "runtime_id": rt,
                        "workspace_id": id, "tab_id": tab, "title": null,
                        "content": {"kind": "terminal", "terminal_id": t}, "revision": "1"}));
                }
                let agent: Value = if agent {
                    json!({"kind": "claude", "name": null, "identified_by": "backend"})
                } else {
                    Value::Null
                };
                let status: Value = match status {
                    Some(s) => json!({"state": s, "reason": null, "source": "backend_detected",
                                      "observed_at": "2026-01-01T00:00:00Z"}),
                    None => Value::Null,
                };
                terminals.push(json!({"id": t, "runtime_id": rt, "lifecycle": "live",
                    "parent_terminal_id": null, "cwd": null, "title": null, "status": status,
                    "agent": agent, "active_conversation_id": null,
                    "chat_binding": {"state": "unavailable", "revision": "0", "reason": "x"},
                    "write_gate": "free", "transcript_state": "unsupported",
                    "capabilities": [], "revision": "1"}));
            }
        }
        let snap = json!({"machine_id": m, "revision": "1",
            "runtimes": [{"id": rt, "machine_id": m, "backend": "herdr", "session_name": "default",
                "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x",
                "capabilities": caps}],
            "workspaces": workspaces, "tabs": tabs, "panes": panes, "terminals": terminals});
        CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap()
    }

    fn src<'a>(
        id: &'a MachineId,
        name: &'a str,
        c: Option<&'a CatalogState>,
    ) -> SidebarSource<'a> {
        SidebarSource {
            id,
            name,
            names: [None, None],
            reachable: true,
            upgrade_required: false,
            catalog: c,
            catalog_stale: false,
            speaks_groups: true,
            held: false,
            group_writes: true,
            first_hub_local: false,
            titles: None,
        }
    }

    /// One workspace, one tab, a pane per agent: (terminal id, state,
    /// observed at, muted, conversation id).
    fn agents_catalog(agents: &[(&str, Option<&str>, &str, bool, Option<&str>)]) -> CatalogState {
        CatalogState::from_snapshot(serde_json::from_value(agents_snapshot(agents)).unwrap()).unwrap()
    }

    /// [`agents_catalog`]'s snapshot.
    fn agents_snapshot(agents: &[(&str, Option<&str>, &str, bool, Option<&str>)]) -> Value {
        let pids: Vec<String> = agents.iter().map(|a| format!("{}-pane", a.0)).collect();
        let layout = pids.iter().rev().fold(Value::Null, |rest, p| {
            let leaf = json!({"kind": "pane", "pane_id": p});
            if rest.is_null() { leaf } else { json!({"kind": "split", "axis": "horizontal", "ratio": 0.5, "first": leaf, "second": rest}) }
        });
        let panes: Vec<Value> = agents
            .iter()
            .map(|a| json!({"id": format!("{}-pane", a.0), "runtime_id": "rt-A", "workspace_id": "w",
                "tab_id": "w-tab", "title": null, "content": {"kind": "terminal", "terminal_id": a.0},
                "revision": "1"}))
            .collect();
        let terminals: Vec<Value> = agents
            .iter()
            .map(|(t, state, at, muted, conv)| {
                let status = state.map(|s| json!({"state": s, "reason": null, "source": "backend_detected", "observed_at": at}));
                json!({"id": t, "runtime_id": "rt-A", "lifecycle": "live", "parent_terminal_id": null,
                    "cwd": null, "title": null, "status": status,
                    "agent": {"kind": "codex", "name": null, "identified_by": "backend"},
                    "active_conversation_id": conv,
                    "chat_binding": {"state": "unavailable", "revision": "0", "reason": "x"},
                    "write_gate": "free", "transcript_state": "unsupported", "capabilities": [],
                    "muted": muted, "revision": "1"})
            })
            .collect();
        let snap = json!({"machine_id": "A", "revision": "1",
            "runtimes": [{"id": "rt-A", "machine_id": "A", "backend": "herdr", "session_name": "default",
                "epoch": "e", "revision": "1", "freshness": "live", "observed_at": "x", "capabilities": []}],
            "workspaces": [{"id": "w", "runtime_id": "rt-A", "label": "W", "order": 0, "active_tab_id": null,
                "worktree": null, "branch": null, "revision": "1"}],
            "tabs": [{"id": "w-tab", "workspace_id": "w", "label": "1", "order": 0, "pane_ids": pids,
                "layout": layout, "revision": "1"}],
            "panes": panes, "terminals": terminals});
        snap
    }

    fn grouped(s: &Sidebar) -> Vec<(AgentGroup, Vec<&str>)> {
        s.agent_groups
            .iter()
            .map(|g| (g.group, g.agents.iter().map(|a| a.strip_prefix("agent:").unwrap()).collect()))
            .collect()
    }

    #[test]
    fn agents_fall_into_active_done_and_idle_by_state_and_latest_activity() {
        let at = |m: u8| format!("2026-01-01T00:{m:02}:00Z");
        let (a1, a2, a3, a4, a5, a7, a8, a9, a10) = (at(1), at(2), at(3), at(4), at(5), at(7), at(8), at(9), at(10));
        let c = agents_catalog(&[
            ("idle", Some("idle"), &a5, false, None),
            ("work-old", Some("working"), &a1, false, None),
            ("blocked", Some("blocked"), &a2, false, None),
            ("done-old", Some("done"), &a3, false, None),
            ("seen", Some("idle"), &a9, false, None),
            ("done-new", Some("done"), &a9, false, None),
            ("work-new", Some("working"), &a8, false, None),
            ("unknown", Some("unknown"), &a7, false, None),
            ("none", None, "", false, None),
            ("muted-done", Some("done"), &a10, true, None),
            ("error", Some("error"), &a4, false, None),
        ]);
        let id = MachineId::from("A");
        let s = project(&[src(&id, "A", Some(&c))], &SidebarPrefs::default());
        assert_eq!(
            grouped(&s),
            vec![
                (AgentGroup::Active, vec!["blocked", "error", "work-new", "work-old"]),
                (AgentGroup::Done, vec!["done-new", "done-old"]),
                // A muted agent's done is no news; a seen done is idle.
                (AgentGroup::Idle, vec!["muted-done", "seen", "unknown", "idle", "none"]),
            ]
        );
        // The flat list (the iPad's and iPhone's) keeps the tree's order.
        assert_eq!(ids(&s.agents)[..3], ["agent:idle", "agent:work-old", "agent:blocked"]);
    }

    #[test]
    fn a_group_without_agents_is_left_out() {
        let c = agents_catalog(&[("a", Some("idle"), "2026-01-01T00:00:00Z", false, None), ("b", Some("done"), "x", false, None)]);
        let id = MachineId::from("A");
        let s = project(&[src(&id, "A", Some(&c))], &SidebarPrefs::default());
        assert_eq!(grouped(&s), vec![(AgentGroup::Done, vec!["b"]), (AgentGroup::Idle, vec!["a"])]);
        let none = project(&[src(&id, "A", None)], &SidebarPrefs::default());
        assert!(none.agent_groups.is_empty());
    }

    #[test]
    fn an_agents_row_carries_its_conversations_title_when_known() {
        let c = agents_catalog(&[
            ("titled", Some("idle"), "x", false, Some("c1")),
            ("untitled", Some("idle"), "x", false, Some("c2")),
            ("unbound", Some("idle"), "x", false, None),
        ]);
        let id = MachineId::from("A");
        let titles: HashMap<String, String> =
            [("c1".to_owned(), "Fix the parser".to_owned()), ("c2".to_owned(), " ".to_owned())].into();
        let s = project(&[SidebarSource { titles: Some(&titles), ..src(&id, "A", Some(&c)) }], &SidebarPrefs::default());
        let got: Vec<(&str, Option<&str>)> =
            s.agents.iter().map(|n| (n.title.as_str(), n.conversation_title.as_deref())).collect();
        // The agent's name stays the title (the iPad's and iPhone's lists).
        assert_eq!(got, vec![("codex", Some("Fix the parser")), ("codex", None), ("codex", None)]);
        let before = project(&[src(&id, "A", Some(&c))], &SidebarPrefs::default());
        let ch = changes(&before, &s);
        assert_eq!(ch.changed, vec!["agent:titled"]);
    }

    /// The catalog's conversation title comes first, then this client's
    /// watched or kept one, then none (the agent's name stays the title);
    /// a blank one counts as none. Before: only the client's own titles.
    #[test]
    fn an_agents_row_takes_the_catalogs_conversation_title_first() {
        let mut snap = agents_snapshot(&[
            ("both", Some("idle"), "x", false, Some("c1")),
            ("catalog", Some("idle"), "x", false, Some("c2")),
            ("client", Some("idle"), "x", false, Some("c3")),
            ("blank", Some("idle"), "x", false, Some("c4")),
        ]);
        for (t, title) in snap["terminals"].as_array_mut().unwrap().iter_mut().zip(["Source title", "Unwatched", "", " "]) {
            if !title.is_empty() {
                t["conversation_title"] = json!(title);
            }
        }
        let c = CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let id = MachineId::from("A");
        let titles: HashMap<String, String> = [("c1", "Watched title"), ("c3", "Kept title"), ("c4", "Watched four")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        let s = project(&[SidebarSource { titles: Some(&titles), ..src(&id, "A", Some(&c)) }], &SidebarPrefs::default());
        let got: Vec<(&str, Option<&str>)> = s.agents.iter().map(|n| (n.title.as_str(), n.conversation_title.as_deref())).collect();
        assert_eq!(
            got,
            vec![("codex", Some("Source title")), ("codex", Some("Unwatched")), ("codex", Some("Kept title")), ("codex", Some("Watched four"))]
        );
        // Without the client's titles: the catalog's alone.
        let s = project(&[src(&id, "A", Some(&c))], &SidebarPrefs::default());
        let got: Vec<Option<&str>> = s.agents.iter().map(|n| n.conversation_title.as_deref()).collect();
        assert_eq!(got, vec![Some("Source title"), Some("Unwatched"), None, None]);
    }

    /// A session without a conversation title anywhere (an agent whose
    /// records carry none) is titled by what the agent set on its terminal;
    /// a conversation title, the catalog's or this client's, comes before
    /// it. Before: such a row had no title of its own and showed its tab's
    /// label or the agent's name.
    #[test]
    fn an_agents_row_without_a_conversation_title_takes_its_terminals_own() {
        let mut snap = agents_snapshot(&[
            ("terminal", Some("idle"), "x", false, Some("c1")),
            ("catalog", Some("idle"), "x", false, Some("c2")),
            ("client", Some("idle"), "x", false, Some("c3")),
            ("blank", Some("idle"), "x", false, Some("c4")),
            ("unbound", Some("idle"), "x", false, None),
        ]);
        let own = [" Describe pebbles ", "Terminal two", "Terminal three", " ", "Terminal five"];
        for (t, title) in snap["terminals"].as_array_mut().unwrap().iter_mut().zip(own) {
            t["title"] = json!(title);
        }
        snap["terminals"][1]["conversation_title"] = json!("Source title");
        let c = CatalogState::from_snapshot(serde_json::from_value(snap).unwrap()).unwrap();
        let id = MachineId::from("A");
        let titles: HashMap<String, String> = [("c3".to_owned(), "Kept title".to_owned())].into();
        let s = project(&[SidebarSource { titles: Some(&titles), ..src(&id, "A", Some(&c)) }], &SidebarPrefs::default());
        let got: Vec<Option<&str>> = s.agents.iter().map(|n| n.conversation_title.as_deref()).collect();
        assert_eq!(
            got,
            vec![Some("Describe pebbles"), Some("Source title"), Some("Kept title"), None, Some("Terminal five")]
        );
    }

    #[test]
    fn manual_titles_win_over_default_ones() {
        assert_eq!(manual_title(Some("review"), "docs").as_deref(), Some("review · docs"));
        assert_eq!(manual_title(Some("review"), "2").as_deref(), Some("review"));
        assert_eq!(manual_title(None, "docs").as_deref(), Some("docs"));
        assert_eq!(manual_title(Some("  "), "docs").as_deref(), Some("docs"));
        assert_eq!(manual_title(None, "3"), None);
        assert_eq!(manual_title(Some(""), ""), None);
    }

    fn ids(nodes: &[SidebarNode]) -> Vec<&str> {
        nodes.iter().map(|n| n.id.as_str()).collect()
    }

    /// A row's own status (what it shows expanded) leaves out its children's;
    /// its status (what it shows collapsed) has them.
    #[test]
    fn own_status_leaves_out_children() {
        let a = MachineId::from("A");
        let ca = catalog(
            "A",
            &[],
            vec![
                ("w-main", "repo", 0, Some(("k", false)), vec![("t1", true, Some("working"))]),
                ("w-feat", "feat", 1, Some(("k", true)), vec![("t2", true, Some("blocked"))]),
            ],
        );
        let s = project(&[src(&a, "A", Some(&ca))], &SidebarPrefs::default());
        let m = &s.machines[0];
        let main = &m.children[0];
        assert_eq!(ids(&main.children), ["workspace:w-feat"]);
        assert_eq!(main.status.as_ref().unwrap().state, "blocked", "collapsed: the worktree's blocked");
        assert_eq!(main.counts.attention, 1);
        assert_eq!(main.own_status.as_ref().unwrap().state, "working", "expanded: its own only");
        assert_eq!(main.own_attention, 0);
        let feat = &main.children[0];
        assert_eq!(feat.own_status, feat.status);
        assert_eq!(feat.own_attention, 1);
        assert_eq!(m.status.as_ref().unwrap().state, "blocked");
        assert_eq!((m.own_status.as_ref(), m.own_attention), (None, 0), "a machine owns no agent");
        let agent = &s.agents[1];
        assert_eq!((agent.own_status.as_ref(), agent.own_attention), (agent.status.as_ref(), 1));
    }

    #[test]
    fn shared_projects_machine_groups_home_and_worktrees() {
        let (a, b, c) = (
            MachineId::from("A"),
            MachineId::from("B"),
            MachineId::from("C"),
        );
        let caps = [
            "workspace.create",
            "workspace.rename",
            "workspace.close:keep",
            "workspace.close",
            "worktree.remove",
            "terminal.end",
            "pane.split",
        ];
        let ca = catalog(
            "A",
            &caps,
            vec![
                (
                    "a-feat",
                    "feat-x",
                    0,
                    Some(("k1", true)),
                    vec![("ta1", true, Some("working"))],
                ),
                (
                    "a-alpha",
                    "alpha",
                    1,
                    Some(("k1", false)),
                    vec![("ta2", true, Some("blocked"))],
                ),
                ("a-home", "~", 2, None, vec![("ta3", false, None)]),
                ("a-solo", "solo", 3, None, vec![]),
                ("a-orphan", "orphan-wt", 4, Some(("k9", true)), vec![]),
            ],
        );
        let ca = homed(ca, "/home/a", &[("a-home", "/home/a")]);
        let cb = catalog(
            "B",
            &caps,
            vec![
                (
                    "b-alpha",
                    "alpha",
                    0,
                    None,
                    vec![("tb1", true, Some("done"))],
                ),
                ("b-home", "~", 1, None, vec![]),
            ],
        );
        let cb = homed(cb, "/home/b", &[("b-home", "/home/b")]);
        let srcs = [
            src(&a, "Alpha box", Some(&ca)),
            src(&b, "Beta", Some(&cb)),
            src(&c, "Never", None),
        ];
        let s = project(&srcs, &SidebarPrefs::default());

        // "alpha" is on A (the main workspace and its linked worktree, named
        // after the main) and on B: shared. "~" is never shared.
        assert_eq!(ids(&s.shared_projects), ["project:alpha"]);
        let p = &s.shared_projects[0];
        assert_eq!(
            ids(&p.children),
            ["project:alpha/machine:A", "project:alpha/machine:B"]
        );
        let pa = &p.children[0];
        // project → machine → worktree: the main repository first,
        // its linked worktree beside it (not under it).
        assert_eq!(ids(&pa.children), ["workspace:a-alpha", "workspace:a-feat"]);
        assert!(pa.children[0].children.is_empty());
        assert!(!pa.children[0].linked_worktree && pa.children[1].linked_worktree);
        assert_eq!(pa.children[0].counts.workspaces, 1, "the main's own counts");
        // Status: the most urgent below; counts summed.
        assert_eq!(p.status.as_ref().unwrap().state, "blocked");
        assert_eq!(p.counts.workspaces, 3);
        assert_eq!(p.counts.agents, 3);
        assert_eq!(p.counts.attention, 2, "blocked and done");
        assert!(p.actions.is_empty() && pa.actions.is_empty());

        // Machine groups: Home first (its first workspace comes before solo),
        // then solo, then the linked worktree without a main workspace.
        assert_eq!(ids(&s.machines), ["machine:A", "machine:B", "machine:C"]);
        let ma = &s.machines[0];
        assert_eq!(
            ids(&ma.children),
            ["machine:A/home/rt-A", "workspace:a-solo", "workspace:a-orphan"]
        );
        // Rule 10: the home workspace "~" is the Home row; alone, it has no children.
        assert_eq!(ma.children[0].kind, NodeKind::Workspace);
        assert!(ma.children[0].home);
        assert_eq!(ma.children[0].workspace_id.as_ref().map(|w| w.as_str()), Some("a-home"));
        assert!(ma.children[0].children.is_empty());
        assert_eq!(ma.title, "Alpha box");
        assert_eq!(ma.actions.len(), 1);
        assert_eq!(ma.actions[0].kind, "workspace.create");
        let orphan = &ma.children[2];
        assert_eq!(
            orphan
                .actions
                .iter()
                .map(|a| a.kind.as_str())
                .collect::<Vec<_>>(),
            [
                "workspace.rename",
                "workspace.close:keep",
                "workspace.close",
                "worktree.remove"
            ]
        );
        // A machine never snapshotted: a row only, stale.
        let mc = &s.machines[2];
        assert!(mc.children.is_empty() && mc.stale && mc.actions.is_empty());

        // Agents: machine order, workspace order; status verbatim.
        assert_eq!(
            s.agents.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["agent:ta1", "agent:ta2", "agent:tb1"]
        );
        // The tab "t" was named by hand (not a number): its name is the row's title.
        assert_eq!(s.agents[0].title, "t");
        assert_eq!(s.agents[0].subtitle.as_deref(), Some("feat-x / t"));
        assert_eq!(s.agents[0].actions[0].kind, "terminal.end");
    }

    /// A machine section and a shared project's machine row are titled by
    /// the machine's name, not by the hub's label of the link.
    #[test]
    fn the_sidebar_titles_machines_by_name() {
        let view = |id: &str, label: &str, herdr: &str, name: &str| MachineView {
            id: id.into(),
            label: label.into(),
            herdr_name: Some(herdr.into()),
            name: name.into(),
            reachable: true,
            selected_hub: None,
            route: None,
            routes: Vec::new(),
        };
        let machines = [
            view("A", "me@build", "devbox", "devbox"),
            view("B", "me@lab", "devbox", "devbox (2)"),
        ];
        let kept = |c: CatalogState| Some(CatalogView { state: c, hub: 0, stale: false, held: false });
        let catalogs = [
            kept(catalog("A", &[], vec![("a1", "alpha", 0, None, term("ta1"))])),
            kept(catalog("B", &[], vec![("b1", "alpha", 0, None, term("tb1"))])),
        ];
        let s = project(&sources_of(&machines, &catalogs), &SidebarPrefs::default());
        let titles = |nodes: &[SidebarNode]| nodes.iter().map(|n| n.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&s.machines), ["devbox", "devbox (2)"]);
        assert_eq!(ids(&s.shared_projects), ["project:alpha"]);
        assert_eq!(titles(&s.shared_projects[0].children), ["devbox", "devbox (2)"]);
    }

    /// A terminal an agent is being started in is an Agents row from the
    /// start, under its launcher's name until the agent itself is known
    /// (the launcher's agent word when the runtime lists no such launcher).
    #[test]
    fn a_launching_terminal_is_an_agent_row_under_its_launchers_name() {
        let m = MachineId::from("A");
        let c = catalog("A", &[], vec![("w", "proj", 0, None, vec![("t1", false, None), ("t2", false, None)])]);
        let mut snap = c.to_snapshot();
        for t in &mut snap.tabs {
            t.label = "1".into();
        }
        snap.runtimes[0].launchers =
            vec![serde_json::from_value(json!({"agent": "claude", "name": "Claude Code"})).unwrap()];
        let launch = |agent: &str| {
            serde_json::from_value(json!({"id": "ln-1", "agent": agent, "state": "starting"})).unwrap()
        };
        let without = CatalogState::from_snapshot(snap.clone()).unwrap();
        let s = project(&[src(&m, "A", Some(&without))], &SidebarPrefs::default());
        assert!(s.agents.is_empty(), "plain shells are no agents");

        for t in &mut snap.terminals {
            t.launch = Some(launch(if t.id.as_str() == "t1" { "claude" } else { "pi" }));
        }
        let with = CatalogState::from_snapshot(snap).unwrap();
        let s = project(&[src(&m, "A", Some(&with))], &SidebarPrefs::default());
        let rows: Vec<(&str, &str)> = s.agents.iter().map(|n| (n.id.as_str(), n.title.as_str())).collect();
        assert_eq!(rows, [("agent:t1", "Claude Code"), ("agent:t2", "pi")]);
        assert_eq!(s.machines[0].children[0].counts.agents, 1, "the placed one counts in its workspace");
    }

    /// `c` with the machine's `home` and the workspaces' published roots.
    fn homed(c: CatalogState, home: &str, roots: &[(&str, &str)]) -> CatalogState {
        let mut snap = c.to_snapshot();
        snap.home = Some(home.to_owned());
        for w in &mut snap.workspaces {
            if let Some((_, d)) = roots.iter().find(|(id, _)| w.id.as_str() == *id) {
                w.root = Some((*d).to_owned());
            }
        }
        CatalogState::from_snapshot(snap).unwrap()
    }

    fn term(id: &str) -> Vec<(&str, bool, Option<&str>)> {
        vec![(id, false, None)]
    }

    /// `c` with the hues of `hues` (workspace id, hue).
    fn hued(c: CatalogState, hues: &[(&str, u16)]) -> CatalogState {
        let mut snap = c.to_snapshot();
        for w in &mut snap.workspaces {
            w.hue = hues.iter().find(|(id, _)| w.id.as_str() == *id).map(|(_, h)| *h);
        }
        CatalogState::from_snapshot(snap).unwrap()
    }

    /// Each workspace row carries its own workspace's hue, a linked
    /// worktree's its own too; other rows and a workspace from an older
    /// source have none; a changed hue is a changed row.
    #[test]
    fn a_workspace_row_carries_its_own_hue() {
        let a = MachineId::from("A");
        let plain = catalog(
            "A",
            &[],
            vec![
                ("w-main", "repo", 0, Some(("k", false)), term("t1")),
                ("w-feat", "feat", 1, Some(("k", true)), term("t2")),
                ("w-old", "old", 2, None, term("t3")),
            ],
        );
        let c = hued(plain.clone(), &[("w-main", 15), ("w-feat", 195)]);
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let m = &s.machines[0];
        let main = m.children.iter().find(|n| n.id == "workspace:w-main").unwrap();
        assert_eq!(main.hue, Some(15));
        assert_eq!(ids(&main.children), ["workspace:w-feat"]);
        assert_eq!(main.children[0].hue, Some(195), "the worktree's own, not its parent's");
        assert_eq!(m.children.iter().find(|n| n.id == "workspace:w-old").unwrap().hue, None);
        assert_eq!(m.hue, None);

        let recoloured = hued(plain, &[("w-main", 15), ("w-feat", 225)]);
        let t = project(&[src(&a, "A", Some(&recoloured))], &SidebarPrefs::default());
        assert_eq!(changes(&s, &t).changed, ["workspace:w-feat"]);
    }

    /// `c` with the remotes of `remotes` (workspace id, origin).
    fn remoted(c: CatalogState, remotes: &[(&str, &str)]) -> CatalogState {
        let mut snap = c.to_snapshot();
        for w in &mut snap.workspaces {
            w.remote_url = remotes.iter().find(|(id, _)| w.id.as_str() == *id).map(|(_, r)| (*r).to_owned());
        }
        CatalogState::from_snapshot(snap).unwrap()
    }

    /// Rule 9: a project on several machines carries the mark of its first
    /// main workspace (machines in order, then the workspace order): its hue
    /// and remote, not a linked worktree's and not a later workspace's;
    /// none when that workspace has none. A main workspace's row carries its
    /// remote, a linked worktree's none.
    #[test]
    fn a_project_carries_its_first_main_workspaces_mark() {
        let (a, b) = (MachineId::from("A"), MachineId::from("B"));
        let ca = catalog(
            "A",
            &[],
            vec![
                ("a-feat", "feat", 0, Some(("k", true)), term("t1")),
                ("a-main", "app", 1, Some(("k", false)), term("t2")),
            ],
        );
        let ca = remoted(hued(ca, &[("a-feat", 300), ("a-main", 40)]), &[("a-feat", "git@host:wt/app"), ("a-main", "git@host:org/app")]);
        let cb = hued(catalog("B", &[], vec![("b-app", "app", 0, None, term("t3"))]), &[("b-app", 200)]);
        let cb = remoted(cb, &[("b-app", "git@host:other/app")]);
        let s = project(&[src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))], &SidebarPrefs::default());
        let p = &s.shared_projects[0];
        assert_eq!((p.hue, p.remote_url.as_deref()), (Some(40), Some("git@host:org/app")), "A's main, not its worktree, not B's");
        let pa = &p.children[0];
        assert_eq!(ids(&pa.children), ["workspace:a-main", "workspace:a-feat"]);
        assert_eq!(pa.children[0].remote_url.as_deref(), Some("git@host:org/app"));
        assert_eq!(pa.children[1].remote_url, None, "a linked worktree has no picture");
        // B first: B's main.
        let ba = SidebarPrefs { machine_order: vec!["B".into()], ..SidebarPrefs::default() };
        let t = project(&[src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))], &ba);
        assert_eq!((t.shared_projects[0].hue, t.shared_projects[0].remote_url.as_deref()), (Some(200), Some("git@host:other/app")));
        // The first main without a mark: none, though a later one has one.
        let plain = catalog("A", &[], vec![("a-main", "app", 0, Some(("k", false)), term("t2"))]);
        let u = project(&[src(&a, "A", Some(&plain)), src(&b, "B", Some(&cb))], &SidebarPrefs::default());
        assert_eq!((u.shared_projects[0].hue, u.shared_projects[0].remote_url.as_deref()), (None, None));
        // Only linked worktrees on every machine: no main, no mark.
        let cbw = hued(catalog("B", &[], vec![("b-wt", "app-wt", 0, Some(("k", true)), term("t3"))]), &[("b-wt", 10)]);
        let wt = hued(catalog("A", &[], vec![("a-wt", "app-wt", 0, Some(("k", true)), term("t1"))]), &[("a-wt", 20)]);
        let v = project(&[src(&a, "A", Some(&wt)), src(&b, "B", Some(&cbw))], &SidebarPrefs::default());
        assert_eq!(ids(&v.shared_projects), ["project:repo-k"]);
        assert_eq!(v.shared_projects[0].hue, None);
        // A change of the mark is a change of the project's row.
        let recoloured = hued(ca.clone(), &[("a-feat", 300), ("a-main", 90)]);
        let w = project(&[src(&a, "A", Some(&recoloured)), src(&b, "B", Some(&cb))], &SidebarPrefs::default());
        assert!(changes(&s, &w).changed.contains(&"project:app".to_owned()));
    }

    /// Rule 10: the first workspace of a Home group still named `~` is the
    /// Home row (its id kept, titled Home), with its mark, status, agents and
    /// actions and the group's rollup; the others are its children. Alone,
    /// it has none; renamed, it is a child and the next `~` takes the row;
    /// with none, the row is of kind Home.
    #[test]
    fn the_home_workspace_is_the_home_row() {
        let a = MachineId::from("A");
        let home = "/Users/example";
        let at = |ws: Vec<Ws>, prefs: &SidebarPrefs| {
            let roots: Vec<(&str, &str)> = ws.iter().map(|w| (w.0, home)).collect();
            let c = homed(catalog("A", &["workspace.rename", "workspace.close", "tab.create"], ws.clone()), home, &roots);
            let c = hued(c, &[("h1", 120), ("h2", 30), ("h3", 250)]);
            project(&[src(&a, "A", Some(&c))], prefs)
        };
        let three = || {
            vec![
                ("h2", "notes", 0, None, vec![("t2", true, Some("blocked"))]),
                ("h1", "~", 1, None, vec![("t1", true, Some("working"))]),
                ("h3", "~", 2, None, vec![]),
            ]
        };
        let prefs = SidebarPrefs { collapsed: ["machine:A/home/rt-A".to_owned()].into(), ..SidebarPrefs::default() };
        let s = at(three(), &prefs);
        let m = &s.machines[0];
        assert_eq!(ids(&m.children), ["machine:A/home/rt-A"]);
        let row = &m.children[0];
        assert_eq!((row.kind, row.home, row.title.as_str()), (NodeKind::Workspace, true, "Home"));
        assert_eq!(row.workspace_id.as_ref().map(|w| w.as_str()), Some("h1"), "the first named ~");
        assert_eq!(row.hue, Some(120));
        assert!(row.collapsed, "folded by the Home row's id");
        assert_eq!(ids(&row.children), ["workspace:h2", "workspace:h3"], "the home workspace is not listed again");
        assert_eq!(
            row.actions.iter().map(|x| x.kind.as_str()).collect::<Vec<_>>(),
            ["workspace.rename", "workspace.close", "tab.create"]
        );
        let state = |s: &Option<StatusMark>| s.as_ref().map(|s| s.state.clone());
        assert_eq!((state(&row.own_status).as_deref(), state(&row.status).as_deref()), (Some("working"), Some("blocked")));
        assert_eq!(marked(&row.own_marks), [("t1", "working")]);
        assert_eq!(marked(&row.marks), [("t2", "blocked"), ("t1", "working")]);
        assert_eq!((row.counts.workspaces, row.counts.agents, row.counts.attention, row.own_attention), (3, 2, 1, 0));

        // Alone: one row, no children.
        let alone = at(vec![("h1", "~", 0, None, vec![])], &SidebarPrefs::default());
        let row = &alone.machines[0].children[0];
        assert_eq!((row.kind, row.home, row.children.len()), (NodeKind::Workspace, true, 0));

        // Renamed: the next "~" is the row, the renamed one a child.
        let mut renamed = three();
        renamed[1].1 = "work";
        let r = at(renamed, &SidebarPrefs::default());
        let row = &r.machines[0].children[0];
        assert_eq!(row.id, "machine:A/home/rt-A");
        assert_eq!(row.workspace_id.as_ref().map(|w| w.as_str()), Some("h3"));
        assert_eq!(ids(&row.children), ["workspace:h2", "workspace:h1"]);
        assert!(changes(&s, &r).changed.contains(&"machine:A/home/rt-A".to_owned()));

        // None named "~": the row of kind Home holding them, no mark.
        let none = at(vec![("h2", "notes", 0, None, vec![]), ("h1", "work", 1, None, vec![])], &SidebarPrefs::default());
        let row = &none.machines[0].children[0];
        assert_eq!((row.kind, row.home, row.title.as_str()), (NodeKind::Home, true, "Home"));
        assert_eq!((row.workspace_id.as_ref(), row.hue, row.actions.len()), (None, None, 0));
        assert_eq!(ids(&row.children), ["workspace:h2", "workspace:h1"]);
        // No other row is a Home row.
        assert!(none.walk().iter().filter(|n| n.home).count() == 1);
    }

    #[test]
    fn home_is_the_home_directory_whatever_the_name() {
        let a = MachineId::from("A");
        let c = catalog(
            "A",
            &[],
            vec![
                ("w-proj", "proj", 0, Some(("k1", false)), term("t-proj")),
                ("w-home", "~", 1, None, term("t-home")),
                ("w-renamed", "notes", 2, None, term("t-renamed")),
                ("w-slash", "scratch", 3, None, term("t-slash")),
                ("w-tilde", "tilde", 4, None, term("t-tilde")),
                // Not the home directory, whatever the name.
                ("w-like", "~", 5, None, term("t-like")),
                ("w-sub", "example", 6, None, term("t-sub")),
            ],
        );
        let c = homed(
            c,
            "/Users/example",
            &[
                ("w-proj", "/Users/example/src/proj"),
                ("w-home", "/Users/example"),
                ("w-renamed", "/Users/example"),
                ("w-slash", "/Users/example/"),
                ("w-tilde", "~"),
                ("w-like", "/Users/examples"),
                ("w-sub", "/Users/example/example"),
            ],
        );
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let m = &s.machines[0];
        assert_eq!(
            ids(&m.children),
            [
                "machine:A/home/rt-A",
                "workspace:w-proj",
                "workspace:w-like",
                "workspace:w-sub"
            ]
        );
        let home = &m.children[0];
        // The home workspace "~" is the row (rule 10).
        assert_eq!((home.kind, home.home), (NodeKind::Workspace, true));
        assert_eq!(home.workspace_id.as_ref().map(|w| w.as_str()), Some("w-home"));
        // One runtime: one Home, in it.
        assert_eq!(home.runtime_id.as_ref().map(|r| r.as_str()), Some("rt-A"));
        assert_eq!(home.backend.as_deref(), Some("herdr"));
        // Workspace order kept; each child shows its own (renamed) name.
        assert_eq!(
            ids(&home.children),
            ["workspace:w-renamed", "workspace:w-slash", "workspace:w-tilde"]
        );
        assert_eq!(home.children[0].title, "notes");
        assert_eq!(home.counts.workspaces, 4);
    }

    /// Rule 5 reads only the directory the backend reports (`root`, which
    /// follows Herdr's root pane): a `cd` away takes a workspace made in the
    /// home directory out of Home, `cd ~` brings it back.
    /// Neither the label `~` nor another terminal's directory counts, and a
    /// workspace without a reported directory is not Home.
    #[test]
    fn home_follows_the_reported_directory_only() {
        let a = MachineId::from("A");
        let at = |root: &str| {
            let c = catalog(
                "A",
                &[],
                vec![
                    ("w-made-home", "~", 0, None, term("t1")),
                    ("w-label", "~", 1, None, term("t2")),
                    ("w-none", "~", 2, None, term("t3")),
                ],
            );
            let roots = [("w-made-home", root), ("w-label", "/home/example/src/proj")];
            let mut snap = homed(c, "/home/example", &roots).to_snapshot();
            for t in &mut snap.terminals {
                t.cwd = Some("/home/example".into());
            }
            let c = CatalogState::from_snapshot(snap).unwrap();
            let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
            let m = &s.machines[0];
            let home: Vec<String> = m
                .children
                .iter()
                .filter(|n| n.home)
                .flat_map(|n| n.workspace_id.iter().map(|w| format!("workspace:{w}")).chain(ids(&n.children).into_iter().map(str::to_owned)))
                .collect();
            (ids(&m.children).join(" "), home)
        };
        let in_home = (
            "machine:A/home/rt-A workspace:w-label workspace:w-none".to_owned(),
            vec!["workspace:w-made-home".to_owned()],
        );
        assert_eq!(at("/home/example"), in_home);
        assert_eq!(
            at("/home/example/src/app"),
            (
                "workspace:w-made-home workspace:w-label workspace:w-none".to_owned(),
                vec![]
            )
        );
        assert_eq!(at("/home/example/"), in_home);
    }

    /// `c` with a second runtime, `rt-core` (herdr-core), holding the
    /// workspaces `moved` with their tabs, panes and terminals.
    fn with_second_runtime(c: CatalogState, moved: &[&str]) -> CatalogState {
        let mut v = serde_json::to_value(c.to_snapshot()).unwrap();
        let mut rt = v["runtimes"][0].clone();
        rt["id"] = json!("rt-core");
        rt["backend"] = json!("herdr-core");
        v["runtimes"].as_array_mut().unwrap().push(rt);
        let is_moved = |x: &Value| moved.contains(&x.as_str().unwrap_or_default());
        for w in v["workspaces"].as_array_mut().unwrap() {
            if is_moved(&w["id"]) {
                w["runtime_id"] = json!("rt-core");
            }
        }
        let mut terms = Vec::new();
        for p in v["panes"].as_array_mut().unwrap() {
            if is_moved(&p["workspace_id"]) {
                p["runtime_id"] = json!("rt-core");
                terms.push(p["content"]["terminal_id"].clone());
            }
        }
        for t in v["terminals"].as_array_mut().unwrap() {
            if terms.contains(&t["id"]) {
                t["runtime_id"] = json!("rt-core");
            }
        }
        CatalogState::from_snapshot(serde_json::from_value(v).unwrap()).unwrap()
    }

    /// Rule 5 per runtime: a machine with home workspaces in two runtimes has
    /// a Home row for each, carrying its runtime, holding that runtime's
    /// workspaces only, with its status and counts rolled up from them.
    #[test]
    fn each_runtime_has_its_own_home_group() {
        let a = MachineId::from("A");
        let c = catalog(
            "A",
            &[],
            vec![
                ("h1", "~", 0, None, vec![("t1", true, Some("working"))]),
                ("w-proj", "proj", 1, None, term("t2")),
                ("h2", "notes", 2, None, vec![("t3", true, Some("done"))]),
                ("h3", "scratch", 3, None, vec![("t4", true, Some("idle"))]),
            ],
        );
        let home = "/Users/example";
        let c = homed(
            c,
            home,
            &[("h1", home), ("h2", home), ("h3", home), ("w-proj", "/Users/example/proj")],
        );
        let c = with_second_runtime(c, &["h2", "h3"]);
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let m = &s.machines[0];
        assert_eq!(
            ids(&m.children),
            ["machine:A/home/rt-A", "machine:A/home/rt-core", "workspace:w-proj"]
        );
        let homes = &m.children[..2];
        assert!(homes.iter().all(|h| h.home));
        // rt-A's "~" is its Home row; rt-core has none named so: a row of kind Home.
        assert_eq!((homes[0].kind, homes[1].kind), (NodeKind::Workspace, NodeKind::Home));
        assert_eq!(
            homes.iter().map(|h| h.runtime_id.as_ref().map(|r| r.as_str())).collect::<Vec<_>>(),
            [Some("rt-A"), Some("rt-core")]
        );
        assert_eq!(
            homes.iter().map(|h| h.backend.as_deref()).collect::<Vec<_>>(),
            [Some("herdr"), Some("herdr-core")]
        );
        assert_eq!(homes[0].workspace_id.as_ref().map(|w| w.as_str()), Some("h1"));
        assert!(homes[0].children.is_empty());
        assert_eq!(ids(&homes[1].children), ["workspace:h2", "workspace:h3"]);
        let state = |n: &SidebarNode| n.status.as_ref().map(|s| (s.state.clone(), s.terminal_id.to_string()));
        assert_eq!(state(&homes[0]), Some(("working".into(), "t1".into())));
        assert_eq!(state(&homes[1]), Some(("done".into(), "t3".into())));
        assert_eq!(
            homes.iter().map(|h| (h.counts.workspaces, h.counts.attention)).collect::<Vec<_>>(),
            [(1, 0), (2, 1)]
        );
        // Every child is in one runtime, Home rows and project workspaces
        // alike: the runtime rows add up to the machine row.
        assert!(m.children.iter().all(|c| c.runtime_id.is_some()));
        let mut sum = SidebarCounts::default();
        for r in &m.runtimes {
            add(&mut sum, &r.counts);
        }
        assert_eq!(sum, m.counts);

        // Off, each Home takes its place by its first workspace.
        let off = project(
            &[src(&a, "A", Some(&c))],
            &SidebarPrefs {
                home_first: false,
                ..SidebarPrefs::default()
            },
        );
        assert_eq!(
            ids(&off.machines[0].children),
            ["machine:A/home/rt-A", "workspace:w-proj", "machine:A/home/rt-core"]
        );
    }

    /// A machine with two runtimes has a row per runtime, each with the
    /// status, counts, staleness and actions of its own runtime; a machine
    /// with one runtime has none.
    #[test]
    fn each_runtime_has_its_own_rollup() {
        let a = MachineId::from("A");
        let c = catalog(
            "A",
            &["workspace.create"],
            vec![
                ("w1", "one", 0, None, vec![("t1", true, Some("working"))]),
                ("w2", "two", 1, None, vec![("t2", true, Some("blocked"))]),
                ("w3", "three", 2, None, vec![("t3", true, Some("done"))]),
            ],
        );
        let one = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        assert!(one.machines[0].runtimes.is_empty());

        let c = with_second_runtime(c, &["w2", "w3"]);
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let m = &s.machines[0];
        assert_eq!(ids(&m.runtimes), ["machine:A#rt-A", "machine:A#rt-core"]);
        let state = |n: &SidebarNode| n.status.as_ref().map(|s| s.state.clone());
        assert_eq!(state(m).as_deref(), Some("blocked"));
        let (ra, rc) = (&m.runtimes[0], &m.runtimes[1]);
        assert_eq!(state(ra).as_deref(), Some("working"));
        assert_eq!(state(rc).as_deref(), Some("blocked"));
        assert_eq!((ra.counts.workspaces, ra.counts.agents, ra.counts.attention), (1, 1, 0));
        assert_eq!((rc.counts.workspaces, rc.counts.agents, rc.counts.attention), (2, 2, 2));
        assert_eq!(
            m.runtimes.iter().map(|r| (r.kind, r.title.as_str(), r.runtime_id.as_ref().map(|x| x.as_str()))).collect::<Vec<_>>(),
            [(NodeKind::Machine, "A", Some("rt-A")), (NodeKind::Machine, "A", Some("rt-core"))]
        );
        assert!(m.runtimes.iter().all(|r| r.children.is_empty() && !r.stale));
        assert_eq!(rc.actions.iter().map(|x| x.runtime_id.as_str()).collect::<Vec<_>>(), ["rt-core"]);

        // One runtime offline, its sibling live: only its own row is stale.
        let mut v = serde_json::to_value(c.to_snapshot()).unwrap();
        v["runtimes"][1]["freshness"] = json!("stale");
        let c = CatalogState::from_snapshot(serde_json::from_value(v).unwrap()).unwrap();
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let m = &s.machines[0];
        assert_eq!(m.runtimes.iter().map(|r| r.stale).collect::<Vec<_>>(), [false, true]);
        assert!(m.runtimes[1].actions.is_empty() && !m.runtimes[0].actions.is_empty());
        assert!(!m.stale);
        // No runtime live: the machine's row is offline as a whole.
        let mut v = serde_json::to_value(c.to_snapshot()).unwrap();
        v["runtimes"][0]["freshness"] = json!("stale");
        let none = CatalogState::from_snapshot(serde_json::from_value(v).unwrap()).unwrap();
        let s2 = project(&[src(&a, "A", Some(&none))], &SidebarPrefs::default());
        assert!(s2.machines[0].stale && s2.machines[0].runtimes.iter().all(|r| r.stale));
        // A change of a runtime's row alone is a change of its machine's row.
        let mut t = s.clone();
        t.machines[0].runtimes[0].status = None;
        assert_eq!(changes(&s, &t).changed, ["machine:A"]);
    }

    /// A linked worktree goes under its main only in one runtime: a worktree
    /// in one runtime of a main in another is a workspace of its own
    /// runtime, counted in that runtime's row, under the main's project.
    #[test]
    fn a_worktree_stays_in_its_own_runtime() {
        let a = MachineId::from("A");
        let c = catalog(
            "A",
            &[],
            vec![
                ("w-main", "repo", 0, Some(("k", false)), vec![("t1", true, Some("working"))]),
                ("w-feat", "feat", 1, Some(("k", true)), vec![("t2", true, Some("blocked"))]),
            ],
        );
        let c = with_second_runtime(c, &["w-feat"]);
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let m = &s.machines[0];
        assert_eq!(ids(&m.children), ["workspace:w-main", "workspace:w-feat"]);
        let (main, feat) = (&m.children[0], &m.children[1]);
        assert!(main.children.is_empty());
        assert_eq!(main.runtime_id.as_ref().map(|r| r.as_str()), Some("rt-A"));
        assert_eq!(feat.runtime_id.as_ref().map(|r| r.as_str()), Some("rt-core"));
        assert!(feat.linked_worktree);
        let state = |n: &SidebarNode| n.status.as_ref().map(|s| s.state.clone());
        assert_eq!(state(main).as_deref(), Some("working"));
        assert_eq!((main.counts.workspaces, main.counts.agents, main.counts.attention), (1, 1, 0));
        assert_eq!(ids(&m.runtimes), ["machine:A#rt-A", "machine:A#rt-core"]);
        let (ra, rc) = (&m.runtimes[0], &m.runtimes[1]);
        assert_eq!((ra.counts.workspaces, ra.counts.agents, ra.counts.attention), (1, 1, 0));
        assert_eq!((rc.counts.workspaces, rc.counts.agents, rc.counts.attention), (1, 1, 1));
        assert_eq!((state(ra).as_deref(), state(rc).as_deref()), (Some("working"), Some("blocked")));

        // A main of the same repository and name in each runtime: the
        // worktree goes under its own runtime's main.
        let mut v = serde_json::to_value(c.to_snapshot()).unwrap();
        let mut second = v["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["id"] == "w-main")
            .unwrap()
            .clone();
        second["id"] = json!("w-main2");
        second["runtime_id"] = json!("rt-core");
        v["workspaces"].as_array_mut().unwrap().push(second);
        let c2 = CatalogState::from_snapshot(serde_json::from_value(v).unwrap()).unwrap();
        let s2 = project(&[src(&a, "A", Some(&c2))], &SidebarPrefs::default());
        let m2 = &s2.machines[0];
        assert_eq!(ids(&m2.children), ["workspace:w-main", "workspace:w-main2"]);
        assert!(m2.children[0].children.is_empty());
        assert_eq!(ids(&m2.children[1].children), ["workspace:w-feat"]);
        assert_eq!(m2.runtimes[1].counts.workspaces, 2);

        // The project on a second machine: the Projects section groups the
        // worktree with its main's project, each under its own runtime.
        let b = MachineId::from("B");
        let cb = catalog("B", &[], vec![("w-b", "repo", 0, None, term("t9"))]);
        let s3 = project(&[src(&a, "A", Some(&c)), src(&b, "B", Some(&cb))], &SidebarPrefs::default());
        assert_eq!(ids(&s3.shared_projects), ["project:repo"]);
        let pa = &s3.shared_projects[0].children[0];
        assert_eq!(ids(&pa.children), ["workspace:w-main", "workspace:w-feat"]);
        assert_eq!(
            pa.runtimes.iter().map(|r| r.counts.workspaces).collect::<Vec<_>>(),
            [1, 1]
        );
        assert!(s3.machines[0].children.is_empty());
    }

    #[test]
    fn a_single_home_workspace_is_still_a_group() {
        let a = MachineId::from("A");
        let c = homed(
            catalog("A", &[], vec![("w-renamed", "notes", 0, None, term("t1"))]),
            "/home/example",
            &[("w-renamed", "/home/example")],
        );
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        assert_eq!(ids(&s.machines[0].children), ["machine:A/home/rt-A"]);
        assert_eq!(ids(&s.machines[0].children[0].children), ["workspace:w-renamed"]);
    }

    #[test]
    fn each_machine_keeps_its_own_home_group() {
        let (a, b) = (MachineId::from("A"), MachineId::from("B"));
        // The same renamed name on both machines: still not a shared project.
        let ca = homed(
            catalog("A", &[], vec![("a-notes", "notes", 0, None, term("ta"))]),
            "/Users/example",
            &[("a-notes", "/Users/example")],
        );
        // B's home is its own: A's home path there is an ordinary folder.
        let cb = homed(
            catalog(
                "B",
                &[],
                vec![
                    ("b-notes", "notes", 0, None, term("tb")),
                    ("b-other", "other", 1, None, term("tb2")),
                ],
            ),
            "/home/example",
            &[("b-notes", "/home/example"), ("b-other", "/Users/example")],
        );
        let s = project(
            &[src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))],
            &SidebarPrefs::default(),
        );
        assert!(s.shared_projects.is_empty(), "{:?}", ids(&s.shared_projects));
        assert_eq!(ids(&s.machines[0].children), ["machine:A/home/rt-A"]);
        assert_eq!(
            ids(&s.machines[1].children),
            ["machine:B/home/rt-B", "workspace:b-other"]
        );
        assert_eq!(ids(&s.machines[1].children[0].children), ["workspace:b-notes"]);
    }

    #[test]
    fn home_first_is_a_preference() {
        let a = MachineId::from("A");
        let c = homed(
            catalog(
                "A",
                &[],
                vec![
                    ("w-proj", "proj", 0, None, term("t1")),
                    ("w-home", "home-renamed", 1, None, term("t2")),
                    ("w-solo", "solo", 2, None, term("t3")),
                ],
            ),
            "/Users/example",
            &[
                ("w-proj", "/Users/example/proj"),
                ("w-home", "/Users/example"),
                ("w-solo", "/tmp/solo"),
            ],
        );
        let srcs = [src(&a, "A", Some(&c))];
        let on = project(&srcs, &SidebarPrefs::default());
        assert_eq!(
            ids(&on.machines[0].children),
            ["machine:A/home/rt-A", "workspace:w-proj", "workspace:w-solo"]
        );
        let off = project(
            &srcs,
            &SidebarPrefs {
                home_first: false,
                ..SidebarPrefs::default()
            },
        );
        assert_eq!(
            ids(&off.machines[0].children),
            ["workspace:w-proj", "machine:A/home/rt-A", "workspace:w-solo"]
        );
    }

    #[test]
    fn group_projects_off_keeps_every_workspace_under_its_machine() {
        let (a, b) = (MachineId::from("A"), MachineId::from("B"));
        let ca = catalog(
            "A",
            &[],
            vec![
                ("a-alpha", "alpha", 0, None, term("t1")),
                ("a-solo", "solo", 1, None, term("t2")),
            ],
        );
        let cb = catalog("B", &[], vec![("b-alpha", "alpha", 0, None, term("t3"))]);
        let srcs = [src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        let on = project(&srcs, &SidebarPrefs::default());
        assert_eq!(ids(&on.shared_projects), ["project:alpha"]);
        assert_eq!(ids(&on.machines[0].children), ["workspace:a-solo"]);
        let off = project(
            &srcs,
            &SidebarPrefs {
                group_projects: false,
                ..SidebarPrefs::default()
            },
        );
        assert!(off.shared_projects.is_empty());
        assert_eq!(
            ids(&off.machines[0].children),
            ["workspace:a-alpha", "workspace:a-solo"]
        );
        assert_eq!(ids(&off.machines[1].children), ["workspace:b-alpha"]);
    }

    #[test]
    fn home_paths_compare_in_one_form() {
        let h = "/Users/example";
        assert_eq!(normal_path("~", h), h);
        assert_eq!(normal_path("~/", h), h);
        assert_eq!(normal_path("/Users/example///", h), h);
        assert_eq!(normal_path("~/src", h), "/Users/example/src");
        assert_eq!(normal_path("/private/var/home/example", h), "/var/home/example");
        assert_eq!(normal_path("/private/varnish", h), "/private/varnish");
        assert_eq!(normal_path("/", h), "/");
    }

    // -- Muted status alerts -------------------------------------------------

    /// An agent: (terminal id, status, its own mute).
    type Muting<'a> = (&'a str, Option<&'a str>, bool);

    /// Machine `m` with one workspace `{m}-w` ("proj") whose tabs are (tab
    /// id, the tab's mute, the agents its panes show, one pane each), and
    /// agents no pane shows.
    fn with_mutes(m: &str, tabs: Vec<(&str, bool, Vec<Muting>)>, unplaced: Vec<Muting>) -> CatalogState {
        let rt = format!("rt-{m}");
        let w = format!("{m}-w");
        let agent = |(id, status, muted): Muting| {
            let status = status.map(|s| {
                json!({"state": s, "reason": null, "source": "backend_detected",
                       "observed_at": "2026-01-01T00:00:00Z"})
            });
            json!({"id": id, "runtime_id": rt, "lifecycle": "live", "parent_terminal_id": null,
                "cwd": null, "title": null, "status": status,
                "agent": {"kind": "claude", "name": null, "identified_by": "backend"},
                "active_conversation_id": null,
                "chat_binding": {"state": "unavailable", "revision": "0", "reason": "x"},
                "write_gate": "free", "transcript_state": "unsupported", "capabilities": [],
                "muted": muted, "revision": "1"})
        };
        let (mut tab_rows, mut panes, mut terminals) = (Vec::new(), Vec::new(), Vec::new());
        for (order, (tab, muted, agents)) in tabs.into_iter().enumerate() {
            let pids: Vec<String> = agents.iter().map(|(t, _, _)| format!("{t}-pane")).collect();
            // Depth-first leaves in `pids` order.
            let layout = pids.iter().rev().fold(Value::Null, |rest, p| {
                let leaf = json!({"kind": "pane", "pane_id": p});
                if rest.is_null() {
                    leaf
                } else {
                    json!({"kind": "split", "axis": "horizontal", "ratio": 0.5, "first": leaf, "second": rest})
                }
            });
            tab_rows.push(json!({"id": tab, "workspace_id": w, "label": tab, "order": order,
                "pane_ids": pids, "layout": layout, "muted": muted, "revision": "1"}));
            for (p, a) in pids.iter().zip(agents) {
                panes.push(json!({"id": p, "runtime_id": rt, "workspace_id": w, "tab_id": tab,
                    "title": null, "content": {"kind": "terminal", "terminal_id": a.0}, "revision": "1"}));
                terminals.push(agent(a));
            }
        }
        terminals.extend(unplaced.into_iter().map(agent));
        let mut snap = catalog(m, &[], vec![]).to_snapshot();
        snap.workspaces = serde_json::from_value(json!([{"id": w, "runtime_id": rt, "label": "proj",
            "order": 0, "active_tab_id": null, "worktree": null, "branch": null, "revision": "1"}]))
        .unwrap();
        snap.tabs = serde_json::from_value(Value::Array(tab_rows)).unwrap();
        snap.panes = serde_json::from_value(Value::Array(panes)).unwrap();
        snap.terminals = serde_json::from_value(Value::Array(terminals)).unwrap();
        CatalogState::from_snapshot(snap).unwrap()
    }

    fn state(n: &SidebarNode) -> Option<(&str, &str)> {
        n.status.as_ref().map(|m| (m.state.as_str(), m.terminal_id.as_str()))
    }

    /// A muted agent gives no status and no attention to its workspace,
    /// project and machine rows, while its unmuted sibling in the same tab
    /// still does; it still counts as a terminal and an agent.
    #[test]
    fn a_muted_agent_is_left_out_of_the_rows_above_it() {
        let (a, b) = (MachineId::from("A"), MachineId::from("B"));
        let ca = with_mutes(
            "A",
            vec![("tab-1", false, vec![("t1", Some("blocked"), true), ("t2", Some("done"), false)])],
            vec![],
        );
        let cb = with_mutes("B", vec![("tab-b", false, vec![("t3", Some("idle"), false)])], vec![]);
        let srcs = [src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        // "proj" is on both machines: project → machine → workspace.
        let s = project(&srcs, &SidebarPrefs::default());
        assert_eq!(ids(&s.shared_projects), ["project:proj"]);
        let p = &s.shared_projects[0];
        let w = s.find("workspace:A-w").unwrap();
        // Not shared: machine → workspace.
        let off = project(&srcs, &SidebarPrefs { group_projects: false, ..SidebarPrefs::default() });
        let machine = &off.machines[0];
        assert_eq!(ids(&machine.children), ["workspace:A-w"]);
        for (row, n) in [("project", p), ("project's machine", &p.children[0]), ("workspace", w), ("machine", machine)] {
            assert_eq!(state(n), Some(("done", "t2")), "{row}");
            assert_eq!(n.counts.attention, 1, "{row}");
            assert!(!n.muted, "{row}: only Agents rows are marked");
        }
        assert_eq!((w.counts.terminals, w.counts.agents), (2, 2), "a muted agent still counts");
        assert_eq!((w.own_status.as_ref().map(|m| m.state.as_str()), w.own_attention), (Some("done"), 1));
    }

    /// A muted tab mutes every agent its panes show: both are out of the
    /// workspace's and the machine's status, the other tab's agent is in.
    /// Agents rows of muted agents (an unplaced one muted by its own flag
    /// too) are `muted`, without status or attention.
    #[test]
    fn a_muted_tab_leaves_out_all_its_agents() {
        let a = MachineId::from("A");
        let c = with_mutes(
            "A",
            vec![
                ("tab-1", true, vec![("t1", Some("blocked"), false), ("t2", Some("error"), false)]),
                ("tab-2", false, vec![("t3", Some("working"), false)]),
            ],
            vec![("t4", Some("done"), true), ("t5", Some("blocked"), false)],
        );
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let w = s.find("workspace:A-w").unwrap();
        assert_eq!(state(w), Some(("working", "t3")));
        assert_eq!((w.counts.tabs, w.counts.terminals, w.counts.agents, w.counts.attention), (2, 3, 3, 0));
        assert_eq!(state(&s.machines[0]), Some(("working", "t3")));
        assert_eq!(s.machines[0].counts.attention, 0);
        let rows: Vec<_> = s
            .agents
            .iter()
            .map(|n| (n.id.as_str(), n.muted, state(n), n.own_status.is_some(), n.counts.attention, n.own_attention))
            .collect();
        assert_eq!(
            rows,
            [
                ("agent:t1", true, None, false, 0, 0),
                ("agent:t2", true, None, false, 0, 0),
                ("agent:t3", false, Some(("working", "t3")), true, 0, 0),
                ("agent:t4", true, None, false, 0, 0),
                ("agent:t5", false, Some(("blocked", "t5")), true, 1, 1),
            ]
        );
    }

    /// A Workspace Group's member row is the workspace's row: a muted agent
    /// is out of its status and attention too.
    #[test]
    fn a_group_member_leaves_out_muted_agents() {
        let a = MachineId::from("A");
        let c = with_mutes(
            "A",
            vec![("tab-1", false, vec![("t1", Some("blocked"), true), ("t2", Some("idle"), false)])],
            vec![],
        );
        let stores = [store("A", StoreState::Live, &[("grp_1", "R", &[("A", "A-w")])])];
        let s = project_with_groups(&[src(&a, "A", Some(&c))], &stores, &SidebarPrefs::default());
        let m = &s.groups[0].members[0];
        assert_eq!(m.id, "workspace:A-w");
        assert_eq!(state(m), Some(("idle", "t2")));
        assert_eq!((m.counts.attention, m.own_attention, m.counts.agents), (0, 0, 2));
    }

    /// Muting and unmuting change the agent's row (also one without a
    /// status, whose only difference is `muted`) and the rows whose status
    /// leaves it out.
    #[test]
    fn changes_report_a_mute_flip() {
        let a = MachineId::from("A");
        let at = |tab_muted: bool, t1_muted: bool, t2_muted: bool| {
            let c = with_mutes(
                "A",
                vec![("tab-1", tab_muted, vec![("t1", Some("blocked"), t1_muted), ("t2", None, t2_muted)])],
                vec![],
            );
            project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default())
        };
        let plain = at(false, false, false);
        let c = changes(&plain, &at(false, true, false));
        assert_eq!(c.changed, ["machine:A", "workspace:A-w", "agent:t1"]);
        assert!(c.added.is_empty() && c.removed.is_empty() && !c.reordered);
        assert_eq!(changes(&at(false, true, false), &plain).changed, ["machine:A", "workspace:A-w", "agent:t1"]);
        assert_eq!(changes(&plain, &at(false, false, true)).changed, ["agent:t2"], "only `muted` differs");
        assert_eq!(
            changes(&plain, &at(true, false, false)).changed,
            ["machine:A", "workspace:A-w", "agent:t1", "agent:t2"]
        );
        // Unmuting the pane in a muted tab changes nothing: the tab still mutes it.
        assert!(changes(&at(true, true, false), &at(true, false, false)).is_empty());
    }

    // -- Agent marks ---------------------------------------------------------

    fn marked(n: &[AgentMark]) -> Vec<(&str, &str)> {
        n.iter().map(|m| (m.terminal_id.as_str(), m.state.as_str())).collect()
    }

    /// "proj" on A and B. A's workspace: t1 working (no names but its agent's
    /// kind), t2 done in a pane titled "review", t3 idle, t6 working but
    /// muted. B's: t4 blocked (a terminal titled "make test", agent codex),
    /// t5 working while pi is being started by the launcher "Pi".
    fn marks_catalogs() -> (CatalogState, CatalogState) {
        let ca = with_mutes(
            "A",
            vec![
                ("tab-1", false, vec![("t1", Some("working"), false), ("t2", Some("done"), false)]),
                ("tab-2", false, vec![("t3", Some("idle"), false), ("t6", Some("working"), true)]),
            ],
            vec![],
        );
        let mut snap = ca.to_snapshot();
        for p in &mut snap.panes {
            if p.id.as_str() == "t2-pane" {
                p.title = Some("review".into());
            }
        }
        let ca = CatalogState::from_snapshot(snap).unwrap();
        let cb = with_mutes(
            "B",
            vec![("tab-b", false, vec![("t4", Some("blocked"), false), ("t5", Some("working"), false)])],
            vec![],
        );
        let mut v = serde_json::to_value(cb.to_snapshot()).unwrap();
        v["runtimes"][0]["launchers"] = json!([{"agent": "pi", "name": "Pi"}]);
        for t in v["terminals"].as_array_mut().unwrap() {
            match t["id"].as_str() {
                Some("t4") => {
                    t["title"] = json!("make test");
                    t["agent"]["kind"] = json!("codex");
                }
                Some("t5") => {
                    t["agent"] = Value::Null;
                    t["launch"] = json!({"id": "ln-1", "agent": "pi", "state": "starting"});
                }
                _ => {}
            }
        }
        let cb = CatalogState::from_snapshot(serde_json::from_value(v).unwrap()).unwrap();
        (ca, cb)
    }

    /// A row's marks: the terminals whose status gives a mark (not idle, not
    /// muted), asking before done before working, the tree's order within a
    /// state, at most three; each with its agent's kind and its pane's name.
    #[test]
    fn marks_list_the_agents_to_show_in_order() {
        let (a, b) = (MachineId::from("A"), MachineId::from("B"));
        let (ca, cb) = marks_catalogs();
        let s = project(&[src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))], &SidebarPrefs::default());
        let wa = s.find("workspace:A-w").unwrap();
        assert_eq!(marked(&wa.own_marks), [("t2", "done"), ("t1", "working")], "done before working; idle and muted out");
        assert_eq!(wa.marks, wa.own_marks);
        let wb = s.find("workspace:B-w").unwrap();
        assert_eq!(marked(&wb.marks), [("t4", "blocked"), ("t5", "working")]);

        // The pane's name as the tab strip has it: the pane's title, else the
        // launcher's while an agent is being started, else the terminal's
        // label (its title, its agent's name or kind).
        let names: Vec<(&str, Option<&str>, &str)> = wa
            .marks
            .iter()
            .chain(&wb.marks)
            .map(|m| (m.terminal_id.as_str(), m.kind.as_deref(), m.title.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("t2", Some("claude"), "review"),
                ("t1", Some("claude"), "claude"),
                ("t4", Some("codex"), "make test"),
                ("t5", Some("pi"), "Pi"),
            ]
        );

        // The project rolls up both machines' rows: blocked, then done, then
        // the working ones in the tree's order, cut to three (B's t5 goes).
        let p = &s.shared_projects[0];
        assert_eq!(marked(&p.marks), [("t4", "blocked"), ("t2", "done"), ("t1", "working")]);
        assert!(p.own_marks.is_empty(), "a project owns no agent");
        assert_eq!(marked(&p.children[0].marks), [("t2", "done"), ("t1", "working")]);
        assert!(p.children[0].own_marks.is_empty());

        // The Agents rows: their own agent's mark, or none.
        let agent = |id: &str| s.agents.iter().find(|n| n.id == id).unwrap();
        assert_eq!(marked(&agent("agent:t4").marks), [("t4", "blocked")]);
        assert!(agent("agent:t3").marks.is_empty() && agent("agent:t6").marks.is_empty());
    }

    /// A folded row shows its children's marks with its own (by the same
    /// order and limit); expanded, its own. Machines, Home and a runtime's
    /// row roll up theirs; their own are none.
    #[test]
    fn marks_roll_up_to_the_rows_above() {
        let a = MachineId::from("A");
        let c = catalog(
            "A",
            &[],
            vec![
                ("w-main", "repo", 0, Some(("k", false)), vec![("t1", true, Some("working"))]),
                ("w-feat", "feat", 1, Some(("k", true)), vec![("t2", true, Some("blocked"))]),
                ("w-x", "x", 2, None, vec![("t3", true, Some("done"))]),
                ("w-y", "y", 3, None, vec![("t4", true, Some("error"))]),
            ],
        );
        let s = project(&[src(&a, "A", Some(&c))], &SidebarPrefs::default());
        let main = s.find("workspace:w-main").unwrap();
        assert_eq!(marked(&main.marks), [("t2", "blocked"), ("t1", "working")], "folded: its worktree's too");
        assert_eq!(marked(&main.own_marks), [("t1", "working")], "expanded: its own");
        let m = &s.machines[0];
        assert_eq!(marked(&m.marks), [("t2", "blocked"), ("t4", "error"), ("t3", "done")]);
        assert!(m.own_marks.is_empty());

        // Two runtimes: each runtime's row rolls up its own rows.
        let c2 = with_second_runtime(c, &["w-x", "w-y"]);
        let s2 = project(&[src(&a, "A", Some(&c2))], &SidebarPrefs::default());
        let rows: Vec<Vec<(&str, &str)>> = s2.machines[0].runtimes.iter().map(|r| marked(&r.marks)).collect();
        assert_eq!(rows, [vec![("t2", "blocked"), ("t1", "working")], vec![("t4", "error"), ("t3", "done")]]);

        // A change of a row's marks alone is a change of that row.
        let mut t = s.clone();
        t.machines[0].marks.pop();
        assert_eq!(changes(&s, &t).changed, ["machine:A"]);
    }

    // -- Workspace Groups (rule 7) ------------------------------------------

    fn member(m: &str, w: &str) -> GroupMember {
        GroupMember {
            machine_id: m.into(),
            workspace_id: w.into(),
        }
    }

    fn store(m: &str, state: StoreState, groups: &[(&str, &str, &[(&str, &str)])]) -> GroupStore {
        GroupStore {
            machine_id: m.into(),
            cache_epoch: "c1".into(),
            revision: yahui_protocol::Revision::from(1u64),
            groups: groups
                .iter()
                .map(|(id, name, ms)| yahui_protocol::groups::WorkspaceGroup {
                    id: (*id).into(),
                    name: (*name).into(),
                    members: ms.iter().map(|(m, w)| member(m, w)).collect(),
                })
                .collect(),
            state,
        }
    }

    fn group_ids(s: &Sidebar) -> Vec<&str> {
        s.groups.iter().map(|g| g.id.as_str()).collect()
    }

    /// Two machines A and B with two workspaces each.
    fn two_machines() -> (MachineId, MachineId, CatalogState, CatalogState) {
        let ca = catalog(
            "A",
            &[],
            vec![("a1", "api", 0, None, term("ta1")), ("a2", "web", 1, None, term("ta2"))],
        );
        let cb = catalog(
            "B",
            &[],
            vec![("b1", "docs", 0, None, term("tb1")), ("b2", "ops", 1, None, term("tb2"))],
        );
        (MachineId::from("A"), MachineId::from("B"), ca, cb)
    }

    /// The union of two stores: stores in the sidebar's machine order (not
    /// the order they were heard from), groups in their store's order; a
    /// store of a machine not listed comes last, offline.
    #[test]
    fn groups_of_two_stores_in_machine_order() {
        let (a, b, ca, cb) = two_machines();
        let stores = [
            store("B", StoreState::Live, &[("grp_b1", "Ops", &[]), ("grp_b2", "Docs", &[])]),
            store("Z", StoreState::Cached, &[("grp_z", "Far", &[])]),
            store("A", StoreState::Live, &[("grp_a", "Release", &[])]),
        ];
        let srcs = [src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        let s = project_with_groups(&srcs, &stores, &SidebarPrefs::default());
        assert_eq!(group_ids(&s), ["group:A/grp_a", "group:B/grp_b1", "group:B/grp_b2", "group:Z/grp_z"]);
        let g = &s.groups[1];
        assert_eq!((g.group_id.as_str(), g.store_machine_id.as_str(), g.name.as_str()), ("grp_b1", "B", "Ops"));
        assert!(!g.offline && g.editable);
        let z = &s.groups[3];
        assert!(z.offline && !z.editable, "a store of a machine not listed");
        // The machine order is a preference: the stores follow it.
        let prefs = SidebarPrefs {
            machine_order: vec!["B".into()],
            ..SidebarPrefs::default()
        };
        let s = project_with_groups(&srcs, &stores, &prefs);
        assert_eq!(group_ids(&s), ["group:B/grp_b1", "group:B/grp_b2", "group:A/grp_a", "group:Z/grp_z"]);
    }

    /// Members are shown in the sidebar's order (machine order, then the
    /// machine's workspace order), not in the order of adding; each is the
    /// workspace's row as under the machine, without children.
    #[test]
    fn group_members_in_sidebar_order() {
        let (a, b, ca, cb) = two_machines();
        let wt = catalog(
            "A",
            &[],
            vec![
                ("a1", "api", 0, Some(("k", false)), term("ta1")),
                ("a-wt", "feat", 1, Some(("k", true)), term("ta3")),
                ("a2", "web", 2, None, term("ta2")),
            ],
        );
        let stores = [store(
            "A",
            StoreState::Live,
            &[("grp_1", "Mixed", &[("B", "b2"), ("A", "a2"), ("B", "b1"), ("A", "a1")])],
        )];
        for ca in [&ca, &wt] {
            let srcs = [src(&a, "A", Some(ca)), src(&b, "B", Some(&cb))];
            let s = project_with_groups(&srcs, &stores, &SidebarPrefs::default());
            let g = &s.groups[0];
            assert_eq!(ids(&g.members), ["workspace:a1", "workspace:a2", "workspace:b1", "workspace:b2"]);
            assert!(g.members.iter().all(|n| n.children.is_empty()), "without children");
            assert_eq!(g.members[2].machine_id.as_ref(), Some(&b));
            assert_eq!(g.members[0].title, "api");
        }
        let prefs = SidebarPrefs {
            machine_order: vec!["B".into()],
            ..SidebarPrefs::default()
        };
        let srcs = [src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        let s = project_with_groups(&srcs, &stores, &prefs);
        assert_eq!(ids(&s.groups[0].members), ["workspace:b1", "workspace:b2", "workspace:a1", "workspace:a2"]);
    }

    /// Shown: the machine's catalog has it. Closed: the machine's catalog
    /// is current and lacks it. Unavailable: the machine is not listed, has
    /// never sent a catalog, or its catalog is behind and lacks it. A stale
    /// machine's members stay shown, marked stale.
    #[test]
    fn group_members_shown_closed_unavailable() {
        let (a, b, ca, cb) = two_machines();
        let c = MachineId::from("C");
        let stores = [store(
            "A",
            StoreState::Live,
            &[(
                "grp_1",
                "R",
                &[
                    ("A", "a1"),
                    ("A", "a-gone"),
                    ("B", "b1"),
                    ("B", "b-gone"),
                    ("C", "c1"),
                    ("X", "x1"),
                ],
            )],
        )];
        let mut srcs = vec![src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb)), src(&c, "C", None)];
        let s = project_with_groups(&srcs, &stores, &SidebarPrefs::default());
        let g = &s.groups[0];
        assert_eq!(ids(&g.members), ["workspace:a1", "workspace:b1"]);
        assert_eq!(g.closed, [member("A", "a-gone"), member("B", "b-gone")]);
        assert_eq!(g.unavailable, 2, "C never sent a catalog; X is not listed");

        // B unreachable: its kept catalog still shows b1 (stale); b-gone
        // can no longer be judged closed.
        srcs[1].reachable = false;
        let s = project_with_groups(&srcs, &stores, &SidebarPrefs::default());
        let g = &s.groups[0];
        assert_eq!(ids(&g.members), ["workspace:a1", "workspace:b1"]);
        assert!(g.members[1].stale && !g.members[1].reachable);
        assert!(!g.members[0].stale);
        assert_eq!(g.closed, [member("A", "a-gone")]);
        assert_eq!(g.unavailable, 3);
        // A catalog being resynced is behind too.
        srcs[1].reachable = true;
        srcs[1].catalog_stale = true;
        let s = project_with_groups(&srcs, &stores, &SidebarPrefs::default());
        assert_eq!(s.groups[0].closed, [member("A", "a-gone")]);
        assert!(s.groups[0].members[1].stale);
    }

    /// An offline store's groups (cached, offline, or its machine not
    /// reachable over a route that speaks `groups`) are offline and not
    /// editable; a live store reached through a read-only hub is not
    /// editable. Members still show through their own machines.
    #[test]
    fn offline_stores_and_read_only_hubs_are_not_editable() {
        let (a, b, ca, cb) = two_machines();
        let one = |state| [store("A", state, &[("grp_1", "R", &[("B", "b1")])])];
        let srcs = [src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        for state in [StoreState::Cached, StoreState::Offline] {
            let s = project_with_groups(&srcs, &one(state), &SidebarPrefs::default());
            let g = &s.groups[0];
            assert!(g.offline && !g.editable, "{state:?}");
            assert_eq!(ids(&g.members), ["workspace:b1"], "the store being offline hides no member");
        }
        let mut srcs2 = srcs;
        srcs2[0].reachable = false;
        let g = &project_with_groups(&srcs2, &one(StoreState::Live), &SidebarPrefs::default()).groups[0];
        assert!(g.offline && !g.editable, "store machine unreachable");
        let mut srcs2 = srcs;
        srcs2[0].speaks_groups = false;
        let g = &project_with_groups(&srcs2, &one(StoreState::Live), &SidebarPrefs::default()).groups[0];
        assert!(g.offline && !g.editable, "its route does not speak groups");
        let mut srcs2 = srcs;
        srcs2[0].group_writes = false;
        let g = &project_with_groups(&srcs2, &one(StoreState::Live), &SidebarPrefs::default()).groups[0];
        assert!(!g.offline && !g.editable, "a read-only hub");
        let g = &project_with_groups(&srcs, &one(StoreState::Live), &SidebarPrefs::default()).groups[0];
        assert!(!g.offline && g.editable);
    }

    /// Automatic: the reachable machine speaking `groups` that holds the
    /// most groups, ties by machine order; with none holding any, the first
    /// hub's local machine; an explicit choice wins only while it can take
    /// groups.
    #[test]
    fn group_home_automatic_and_chosen() {
        let (a, b, ca, cb) = two_machines();
        let c = MachineId::from("C");
        let mut srcs = vec![src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb)), src(&c, "C", None)];
        srcs[2].first_hub_local = true;
        let auto = SidebarPrefs::default();
        let home = |srcs: &[SidebarSource], stores: &[GroupStore], prefs: &SidebarPrefs| {
            project_with_groups(srcs, stores, prefs).group_home.map(|m| m.to_string())
        };
        // No group anywhere: the first hub's local machine.
        assert_eq!(home(&srcs, &[], &auto).as_deref(), Some("C"));
        // Empty stores count as none.
        assert_eq!(home(&srcs, &[store("B", StoreState::Live, &[])], &auto).as_deref(), Some("C"));
        // Most groups.
        let stores = [
            store("A", StoreState::Live, &[("g1", "1", &[])]),
            store("B", StoreState::Live, &[("g2", "2", &[]), ("g3", "3", &[])]),
        ];
        assert_eq!(home(&srcs, &stores, &auto).as_deref(), Some("B"));
        // Ties: machine order.
        let tie = [
            store("B", StoreState::Live, &[("g2", "2", &[])]),
            store("A", StoreState::Live, &[("g1", "1", &[])]),
        ];
        assert_eq!(home(&srcs, &tie, &auto).as_deref(), Some("A"));
        let b_first = SidebarPrefs {
            machine_order: vec!["B".into()],
            ..SidebarPrefs::default()
        };
        assert_eq!(home(&srcs, &tie, &b_first).as_deref(), Some("B"));
        // The machine with the most groups is not reachable: not a candidate.
        srcs[1].reachable = false;
        assert_eq!(home(&srcs, &stores, &auto).as_deref(), Some("A"));
        srcs[1].reachable = true;
        // A chosen machine that can take groups wins.
        let chose = |m: &str| SidebarPrefs {
            group_home: Some(m.into()),
            ..SidebarPrefs::default()
        };
        assert_eq!(home(&srcs, &stores, &chose("A")).as_deref(), Some("A"));
        // One that cannot (unreachable, no `groups`, unknown): Automatic.
        srcs[0].speaks_groups = false;
        assert_eq!(home(&srcs, &stores, &chose("A")).as_deref(), Some("B"));
        assert_eq!(home(&srcs, &stores, &chose("nope")).as_deref(), Some("B"));
        // No first-hub local machine that speaks groups: the first one that does.
        srcs[2].speaks_groups = false;
        assert_eq!(home(&srcs, &[], &auto).as_deref(), Some("B"));
        // None speaks groups: nowhere.
        srcs[1].speaks_groups = false;
        assert_eq!(home(&srcs, &stores, &auto), None);
    }

    /// `changes` reports groups by id, a group's members as its own
    /// values, their order, and a new `group_home`.
    #[test]
    fn changes_cover_groups() {
        let (a, b, ca, cb) = two_machines();
        let mut srcs = [src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        srcs[1].first_hub_local = true;
        let p = SidebarPrefs::default();
        let one = [store("A", StoreState::Live, &[("g1", "R", &[("B", "b1")]), ("g2", "S", &[])])];
        let s1 = project_with_groups(&srcs, &one, &p);
        assert!(changes(&s1, &s1).is_empty());
        let none = project(&srcs, &p);
        let c = changes(&none, &s1);
        assert_eq!(c.added, ["group:A/g1", "group:A/g2"]);
        assert!(c.group_home, "from B (no group anywhere) to A (holds the most)");
        assert_eq!(changes(&s1, &none).removed, ["group:A/g1", "group:A/g2"]);
        // A member added: the group changed, nothing else.
        let two = [store("A", StoreState::Live, &[("g1", "R", &[("B", "b1"), ("A", "a2")]), ("g2", "S", &[])])];
        let s2 = project_with_groups(&srcs, &two, &p);
        let c = changes(&s1, &s2);
        assert_eq!(c.changed, ["group:A/g1"]);
        assert!(c.added.is_empty() && c.removed.is_empty() && !c.reordered && !c.group_home);
        // The store goes offline: every group of it changed.
        let off = [store("A", StoreState::Offline, &[("g1", "R", &[("B", "b1")]), ("g2", "S", &[])])];
        let c = changes(&s1, &project_with_groups(&srcs, &off, &p));
        assert_eq!(c.changed, ["group:A/g1", "group:A/g2"]);
        // Order.
        let swapped = [store("A", StoreState::Live, &[("g2", "S", &[]), ("g1", "R", &[("B", "b1")])])];
        let c = changes(&s1, &project_with_groups(&srcs, &swapped, &p));
        assert!(c.reordered && c.changed.is_empty());
    }

    #[test]
    fn order_collapse_staleness_and_changes() {
        let (a, b) = (MachineId::from("A"), MachineId::from("B"));
        let ca = catalog(
            "A",
            &["workspace.rename"],
            vec![("w1", "p", 0, None, vec![("t1", true, Some("idle"))])],
        );
        let cb = catalog(
            "B",
            &["workspace.rename"],
            vec![("w2", "p", 0, None, vec![("t2", true, Some("vibing"))])],
        );
        let prefs = SidebarPrefs {
            machine_order: vec!["B".into()],
            collapsed: ["machine:A".to_owned()].into_iter().collect(),
            ..SidebarPrefs::default()
        };
        let mut srcs = vec![src(&a, "A", Some(&ca)), src(&b, "B", Some(&cb))];
        let s1 = project(&srcs, &prefs);
        assert_eq!(ids(&s1.machines), ["machine:B", "machine:A"]);
        assert!(s1.machines[1].collapsed && !s1.machines[0].collapsed);
        // An unknown status word ranks above idle and is kept verbatim.
        let st = s1.shared_projects[0].status.as_ref().unwrap();
        assert_eq!(st.state, "vibing");
        assert!(!st.attention);

        // A unreachable: still shared (its last catalog), marked stale, no
        // actions.
        srcs[0].reachable = false;
        let s2 = project(&srcs, &prefs);
        assert_eq!(ids(&s2.shared_projects), ["project:p"]);
        let w1 = s2.find("workspace:w1").unwrap();
        assert!(w1.stale && w1.actions.is_empty() && !w1.reachable);
        assert!(!s2.find("workspace:w2").unwrap().stale);
        let c = changes(&s1, &s2);
        assert!(c.added.is_empty() && c.removed.is_empty() && !c.reordered);
        assert!(c.changed.contains(&"workspace:w1".to_owned()));
        assert!(c.changed.contains(&"machine:A".to_owned()));
        assert!(!c.changed.contains(&"workspace:w2".to_owned()));
        assert!(changes(&s2, &s2).is_empty());

        // Order is a preference: only `reordered` changes.
        let s3 = project(
            &srcs,
            &SidebarPrefs {
                machine_order: vec![],
                ..prefs.clone()
            },
        );
        let c = changes(&s2, &s3);
        assert!(c.reordered && c.added.is_empty() && c.removed.is_empty());
    }
}
