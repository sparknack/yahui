//! The sidebar projection (`yahui_client::sidebar`) as plain records, and a
//! small stateful model that also says what changed since its last update.

use crate::groups::GroupMemberRecord;
use crate::rt::Rt;
use std::sync::{Arc, Mutex};
use yahui_client::sidebar as sb;
use yahui_client::Client;

/// Client preferences that shape the sidebar; the app stores them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarPrefs {
    /// Machine ids in the preferred order; the others follow in hub order.
    pub machine_order: Vec<String>,
    /// Ids of collapsed nodes (reflected as `collapsed` on the rows).
    pub collapsed: Vec<String>,
    /// A machine's Home group first among its groups ("Show Home first").
    #[uniffi(default = true)]
    pub home_first: bool,
    /// Settings › Sidebar › Keep New Groups On: the machine new Workspace
    /// Groups go to; none: Automatic (`Sidebar.group_home` is the effective one).
    #[uniffi(default = None)]
    pub group_home: Option<String>,
    /// "Group matching projects across machines": projects on several
    /// machines are lifted to `shared_projects`; off, they stay under their machines.
    #[uniffi(default = true)]
    pub group_projects: bool,
}

impl Default for SidebarPrefs {
    fn default() -> Self {
        SidebarPrefs {
            machine_order: Vec::new(),
            collapsed: Vec::new(),
            home_first: true,
            group_home: None,
            group_projects: true,
        }
    }
}

impl From<SidebarPrefs> for sb::SidebarPrefs {
    fn from(p: SidebarPrefs) -> Self {
        sb::SidebarPrefs {
            machine_order: p.machine_order,
            collapsed: p.collapsed.into_iter().collect(),
            home_first: p.home_first,
            group_home: p.group_home,
            group_projects: p.group_projects,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum SidebarKind {
    Project,
    Machine,
    Home,
    Workspace,
    Agent,
}

impl From<sb::NodeKind> for SidebarKind {
    fn from(k: sb::NodeKind) -> Self {
        match k {
            sb::NodeKind::Project => SidebarKind::Project,
            sb::NodeKind::Machine => SidebarKind::Machine,
            sb::NodeKind::Home => SidebarKind::Home,
            sb::NodeKind::Workspace => SidebarKind::Workspace,
            sb::NodeKind::Agent => SidebarKind::Agent,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct SidebarCounts {
    pub workspaces: u32,
    pub tabs: u32,
    pub terminals: u32,
    pub agents: u32,
    /// Terminals whose status asks for attention (`blocked`, `error`, `done`).
    pub attention: u32,
}

/// The most urgent terminal status below a row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarStatus {
    /// The state word as sent (open vocabulary: compare as a string).
    pub state: String,
    pub reason: Option<String>,
    /// Show an attention mark.
    pub attention: bool,
    pub terminal_id: String,
}

impl From<sb::StatusMark> for SidebarStatus {
    fn from(s: sb::StatusMark) -> Self {
        SidebarStatus {
            state: s.state,
            reason: s.reason,
            attention: s.attention,
            terminal_id: s.terminal_id.0,
        }
    }
}

/// An agent a row shows by its mark (the Mac sidebar draws its round mark).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarAgentMark {
    pub terminal_id: String,
    /// The agent's kind (a terminal an agent is being started in: the
    /// launcher's agent): the key of its brand mark; none without an agent.
    pub kind: Option<String>,
    /// `blocked`, `error`, `done` or `working`.
    pub state: String,
    /// The pane's name as its tab strip shows it; empty: Untitled.
    pub title: String,
}

impl From<sb::AgentMark> for SidebarAgentMark {
    fn from(m: sb::AgentMark) -> Self {
        SidebarAgentMark {
            terminal_id: m.terminal_id.0,
            kind: m.kind,
            state: m.state,
            title: m.title,
        }
    }
}

fn marks(m: Vec<sb::AgentMark>) -> Vec<SidebarAgentMark> {
    m.into_iter().map(Into::into).collect()
}

/// A management command the row allows (capability entry, e.g.
/// `workspace.close:keep`), and the runtime to submit it to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarAction {
    pub kind: String,
    pub runtime_id: String,
}

/// One row of the sidebar tree.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarNode {
    /// Stable across updates (selection and collapsed state key on it).
    pub id: String,
    pub kind: SidebarKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub machine_id: Option<String>,
    pub runtime_id: Option<String>,
    pub workspace_id: Option<String>,
    pub terminal_id: Option<String>,
    /// Display only; enable actions from `actions`.
    pub backend: Option<String>,
    pub reachable: bool,
    pub stale: bool,
    pub upgrade_required: bool,
    pub linked_worktree: bool,
    /// Workspace rows: the workspace's own hue in degrees (catalog
    /// `Workspace.hue`); `None` from an older source and on other rows.
    /// Display: the row's colour block. A project on several machines: its
    /// first main workspace's.
    pub hue: Option<u16>,
    /// A main workspace's row (not a linked worktree): its repository's
    /// remote; a project on several machines: its first main workspace's;
    /// none on other rows. Display: the project icon (the remote owner's
    /// picture).
    pub remote_url: Option<String>,
    /// A runtime's Home row: the home workspace's own row (kind
    /// `Workspace`, titled Home, its children the other workspaces in the
    /// home folder), or the row of kind `Home` holding them when there is
    /// no home workspace. Display: the house glyph where the row has no mark
    /// of its own. Control: the touch lists' and the Mac's Home row rules.
    pub home: bool,
    pub counts: SidebarCounts,
    /// The most urgent status below and including the row (shown collapsed).
    pub status: Option<SidebarStatus>,
    /// The row's own agents' status, without its children's (shown
    /// expanded); none for projects, machines and Home.
    pub own_status: Option<SidebarStatus>,
    /// Of the row's own terminals, the ones asking for attention.
    pub own_attention: u32,
    /// The agents below and including the row to show by their marks
    /// (shown collapsed): asking for the user first, then done, then
    /// working, at most three.
    pub marks: Vec<SidebarAgentMark>,
    /// The same of the row's own agents (shown expanded); none for
    /// projects, machines and Home.
    pub own_marks: Vec<SidebarAgentMark>,
    /// Agents rows: the agent's status alerts are muted (its own mute or
    /// its tab's): no status and no attention; draw the muted glyph. False
    /// on other rows, whose status and counts leave muted agents out.
    pub muted: bool,
    /// Agents rows: the title of the agent's conversation (its session's
    /// `info.title`) when the client knows it. Display: the Mac's Agents
    /// row's title (else `title`).
    pub conversation_title: Option<String>,
    pub actions: Vec<SidebarAction>,
    pub collapsed: bool,
    pub children: Vec<SidebarNode>,
    /// Machine rows of a machine with more than one runtime: one row per
    /// runtime (id `<machine row id>#<runtime id>`, no children) with that
    /// runtime's status, counts, staleness and actions; empty otherwise.
    /// Control and display: the Mac draws them as the machine's runtime rows
    /// ("Show backends"), their marks and dimming from these fields.
    pub runtimes: Vec<SidebarNode>,
}

impl From<sb::SidebarNode> for SidebarNode {
    fn from(n: sb::SidebarNode) -> Self {
        SidebarNode {
            id: n.id,
            kind: n.kind.into(),
            title: n.title,
            subtitle: n.subtitle,
            machine_id: n.machine_id.map(|x| x.0),
            runtime_id: n.runtime_id.map(|x| x.0),
            workspace_id: n.workspace_id.map(|x| x.0),
            terminal_id: n.terminal_id.map(|x| x.0),
            backend: n.backend,
            reachable: n.reachable,
            stale: n.stale,
            upgrade_required: n.upgrade_required,
            linked_worktree: n.linked_worktree,
            hue: n.hue,
            remote_url: n.remote_url,
            home: n.home,
            counts: SidebarCounts {
                workspaces: n.counts.workspaces,
                tabs: n.counts.tabs,
                terminals: n.counts.terminals,
                agents: n.counts.agents,
                attention: n.counts.attention,
            },
            status: n.status.map(SidebarStatus::from),
            own_status: n.own_status.map(SidebarStatus::from),
            own_attention: n.own_attention,
            marks: marks(n.marks),
            own_marks: marks(n.own_marks),
            muted: n.muted,
            conversation_title: n.conversation_title,
            actions: n
                .actions
                .into_iter()
                .map(|a| SidebarAction {
                    kind: a.kind,
                    runtime_id: a.runtime_id.0,
                })
                .collect(),
            collapsed: n.collapsed,
            children: n.children.into_iter().map(Into::into).collect(),
            runtimes: n.runtimes.into_iter().map(Into::into).collect(),
        }
    }
}

/// One Workspace Group as the projection shows it
/// (docs/01-overview/01.08-workspace-groups.md).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarGroup {
    /// `group:<store machine>/<group id>`: the filter button's identity.
    pub id: String,
    /// The target of writes, with `store_machine_id`.
    pub group_id: String,
    /// The machine whose source keeps the group.
    pub store_machine_id: String,
    pub name: String,
    /// The store is live and this device may write it: Rename, Delete,
    /// Add/Remove and Remove Closed are on.
    pub editable: bool,
    /// The store is not reachable now: the last snapshot this client has.
    pub offline: bool,
    /// The shown members: workspace rows as under the machines (without
    /// children), in machine order, then the machine's workspace order.
    pub members: Vec<SidebarNode>,
    /// Members whose machine's current catalog has no such workspace (what
    /// Remove Closed Workspaces removes).
    pub closed: Vec<GroupMemberRecord>,
    /// Members that cannot be shown or judged now.
    pub unavailable: u32,
}

impl From<sb::SidebarGroup> for SidebarGroup {
    fn from(g: sb::SidebarGroup) -> Self {
        SidebarGroup {
            id: g.id,
            group_id: g.group_id.0,
            store_machine_id: g.store_machine_id.0,
            name: g.name,
            editable: g.editable,
            offline: g.offline,
            members: g.members.into_iter().map(Into::into).collect(),
            closed: g.closed.into_iter().map(Into::into).collect(),
            unavailable: g.unavailable,
        }
    }
}

/// An Agents group: Active (in a turn or waiting for the user), Done (the
/// turn ended, nobody has seen it), Idle (the others).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SidebarAgentGroupKind {
    Active,
    Done,
    Idle,
}

/// One Agents group and its rows in order. Control: the Mac's Agents
/// section draws its groups from these.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarAgentGroup {
    pub group: SidebarAgentGroupKind,
    /// Ids of rows of `Sidebar.agents`.
    pub agents: Vec<String>,
}

impl From<sb::SidebarAgentGroup> for SidebarAgentGroup {
    fn from(g: sb::SidebarAgentGroup) -> Self {
        SidebarAgentGroup {
            group: match g.group {
                sb::AgentGroup::Active => SidebarAgentGroupKind::Active,
                sb::AgentGroup::Done => SidebarAgentGroupKind::Done,
                sb::AgentGroup::Idle => SidebarAgentGroupKind::Idle,
            },
            agents: g.agents,
        }
    }
}

/// The sidebar: shared projects (top), machines, the agents list, and the
/// Workspace Groups.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct Sidebar {
    pub shared_projects: Vec<SidebarNode>,
    pub machines: Vec<SidebarNode>,
    pub agents: Vec<SidebarNode>,
    /// The agents in groups (Active, Done, Idle; each only with agents).
    pub agent_groups: Vec<SidebarAgentGroup>,
    /// Every store's groups: stores in the machine order, groups in their
    /// store's order.
    pub groups: Vec<SidebarGroup>,
    /// Where a new group goes (the setting when reachable, else Automatic);
    /// none when no reachable machine speaks `groups`.
    pub group_home: Option<String>,
}

impl From<sb::Sidebar> for Sidebar {
    fn from(s: sb::Sidebar) -> Self {
        Sidebar {
            shared_projects: s.shared_projects.into_iter().map(Into::into).collect(),
            machines: s.machines.into_iter().map(Into::into).collect(),
            agents: s.agents.into_iter().map(Into::into).collect(),
            agent_groups: s.agent_groups.into_iter().map(Into::into).collect(),
            groups: s.groups.into_iter().map(Into::into).collect(),
            group_home: s.group_home.map(|m| m.0),
        }
    }
}

/// Node ids that differ from the previous update.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct SidebarChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Rows whose own values changed (title, status, counts, actions, …).
    pub changed: Vec<String>,
    /// The order of the rows (or groups) present before and after differs.
    pub reordered: bool,
    /// `Sidebar.group_home` changed.
    pub group_home: bool,
}

impl From<sb::SidebarChanges> for SidebarChanges {
    fn from(c: sb::SidebarChanges) -> Self {
        SidebarChanges {
            added: c.added,
            removed: c.removed,
            changed: c.changed,
            reordered: c.reordered,
            group_home: c.group_home,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarUpdate {
    pub sidebar: Sidebar,
    pub changes: SidebarChanges,
}

/// One display-only update. Positions distinguish the same workspace in
/// the tree and in several groups (whose members have no children).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarMark {
    pub index: u64,
    pub status: Option<SidebarStatus>,
    pub own_status: Option<SidebarStatus>,
    pub attention: u32,
    pub own_attention: u32,
    pub marks: Vec<SidebarAgentMark>,
    pub own_marks: Vec<SidebarAgentMark>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SidebarRefresh {
    Snapshot { tree: Sidebar },
    Marks { rows: Vec<SidebarMark> },
}

/// Advance the cached projection in place. After copying the mark
/// fields (status, attention and agent marks, each with its own), full equality checks *all* structural fields, including future
/// ones. A different shape always replaces the entire baseline.
fn refresh(last: &mut sb::Sidebar, now: sb::Sidebar, force: bool) -> SidebarRefresh {
    let mut rows = Vec::new();
    if !force {
        if *last == now {
            return SidebarRefresh::Marks { rows };
        }
        fn visit(
            old: &mut [sb::SidebarNode],
            new: &[sb::SidebarNode],
            index: &mut u64,
            rows: &mut Vec<SidebarMark>,
        ) {
            for (a, b) in old.iter_mut().zip(new) {
                if a.status != b.status
                    || a.own_status != b.own_status
                    || a.counts.attention != b.counts.attention
                    || a.own_attention != b.own_attention
                    || a.marks != b.marks
                    || a.own_marks != b.own_marks
                {
                    a.status.clone_from(&b.status);
                    a.own_status.clone_from(&b.own_status);
                    a.counts.attention = b.counts.attention;
                    a.own_attention = b.own_attention;
                    a.marks.clone_from(&b.marks);
                    a.own_marks.clone_from(&b.own_marks);
                    rows.push(SidebarMark {
                        index: *index,
                        status: b.status.clone().map(Into::into),
                        own_status: b.own_status.clone().map(Into::into),
                        attention: b.counts.attention,
                        own_attention: b.own_attention,
                        marks: marks(b.marks.clone()),
                        own_marks: marks(b.own_marks.clone()),
                    });
                }
                *index += 1;
                visit(&mut a.runtimes, &b.runtimes, index, rows);
                visit(&mut a.children, &b.children, index, rows);
            }
        }
        let mut index = 0;
        visit(
            &mut last.shared_projects,
            &now.shared_projects,
            &mut index,
            &mut rows,
        );
        visit(&mut last.machines, &now.machines, &mut index, &mut rows);
        visit(&mut last.agents, &now.agents, &mut index, &mut rows);
        for (a, b) in last.groups.iter_mut().zip(&now.groups) {
            visit(&mut a.members, &b.members, &mut index, &mut rows);
        }
        if *last == now {
            return SidebarRefresh::Marks { rows };
        }
    }
    *last = now.clone();
    SidebarRefresh::Snapshot { tree: now.into() }
}

/// Keeps the last projection so that each update also says what changed.
/// Call `update` after client or catalog events (it is cheap: a pure
/// function of the kept catalogs). It watches the catalog of every machine
/// it sees (the sidebar needs all of them), and the Workspace Groups of
/// every machine that speaks `groups`.
#[derive(uniffi::Object)]
pub struct SidebarModel {
    pub(crate) rt: Arc<Rt>,
    pub(crate) client: Client,
    pub(crate) last: Mutex<sb::Sidebar>,
}

#[uniffi::export]
impl SidebarModel {
    /// The projection now under `prefs`, and what changed since the
    /// previous call (everything is `added` the first time).
    pub fn update(&self, prefs: SidebarPrefs) -> SidebarUpdate {
        let now = self.projection(prefs);
        let mut last = self.last.lock().unwrap();
        let changes = sb::changes(&last, &now);
        *last = now.clone();
        SidebarUpdate {
            sidebar: now.into(),
            changes: changes.into(),
        }
    }

    /// One model per reader. Ask for a snapshot on first use and on reset.
    pub fn refresh(&self, prefs: SidebarPrefs, force: bool) -> SidebarRefresh {
        let now = self.projection(prefs);
        refresh(&mut self.last.lock().unwrap(), now, force)
    }
}

impl SidebarModel {
    fn projection(&self, prefs: SidebarPrefs) -> sb::Sidebar {
        {
            let _g = self.rt.handle().enter();
            self.client.watch_groups();
            for m in self.client.machines() {
                if self.client.catalog_shared(&m.id).is_none() {
                    self.client.watch_catalog(&m.id);
                }
            }
        }
        self.client.sidebar(&prefs.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::groups::GroupMember;
    use yahui_protocol::{MachineId, WorkspaceId};

    fn ws(machine: &str, id: &str) -> sb::SidebarNode {
        sb::SidebarNode {
            id: format!("workspace:{id}"),
            kind: sb::NodeKind::Workspace,
            title: id.into(),
            subtitle: None,
            machine_id: Some(MachineId::from(machine)),
            runtime_id: None,
            workspace_id: Some(WorkspaceId::from(id)),
            terminal_id: None,
            backend: None,
            reachable: true,
            stale: false,
            upgrade_required: false,
            linked_worktree: false,
            hue: None,
            remote_url: None,
            home: false,
            counts: sb::SidebarCounts::default(),
            status: None,
            own_status: None,
            own_attention: 0,
            marks: Vec::new(),
            own_marks: Vec::new(),
            muted: false,
            conversation_title: None,
            actions: Vec::new(),
            collapsed: false,
            children: Vec::new(),
            runtimes: Vec::new(),
        }
    }

    #[test]
    fn agent_groups_and_conversation_titles_cross_the_boundary() {
        let mut a = ws("A", "x");
        a.id = "agent:t1".into();
        a.kind = sb::NodeKind::Agent;
        a.conversation_title = Some("Fix the parser".into());
        let mut now = sb::Sidebar {
            agents: vec![a],
            agent_groups: vec![sb::SidebarAgentGroup { group: sb::AgentGroup::Done, agents: vec!["agent:t1".into()] }],
            ..sb::Sidebar::default()
        };
        let mut last = sb::Sidebar::default();
        let SidebarRefresh::Snapshot { tree } = refresh(&mut last, now.clone(), false) else { panic!("a snapshot") };
        assert_eq!(tree.agents[0].conversation_title.as_deref(), Some("Fix the parser"));
        assert_eq!(
            tree.agent_groups,
            vec![SidebarAgentGroup { group: SidebarAgentGroupKind::Done, agents: vec!["agent:t1".into()] }]
        );
        // A row moving to another group is a new shape, not a marks update.
        now.agent_groups[0].group = sb::AgentGroup::Idle;
        let SidebarRefresh::Snapshot { tree } = refresh(&mut last, now, false) else { panic!("a snapshot") };
        assert_eq!(tree.agent_groups[0].group, SidebarAgentGroupKind::Idle);
    }

    #[test]
    fn a_workspace_row_s_hue_reaches_the_record() {
        let mut machine = ws("machine", "machine");
        let mut child = ws("machine", "child");
        child.hue = Some(285);
        machine.children.push(child);
        let n = SidebarNode::from(machine);
        assert_eq!((n.hue, n.children[0].hue), (None, Some(285)));
    }

    #[test]
    fn a_row_s_remote_and_home_reach_the_record() {
        let mut row = ws("machine", "home");
        row.remote_url = Some("https://github.example/org/repo".into());
        row.home = true;
        let n = SidebarNode::from(row);
        assert_eq!((n.remote_url.as_deref(), n.home), (Some("https://github.example/org/repo"), true));
    }

    #[test]
    fn sidebar_refresh_skips_equal_trees_and_only_sends_changed_marks() {
        let mut machine = ws("machine", "machine");
        machine.runtimes.push(ws("runtime", "runtime"));
        machine.children.push(ws("child", "child"));
        let mut last = sb::Sidebar {
            machines: vec![machine],
            ..Default::default()
        };
        let mut now = last.clone();
        assert_eq!(
            refresh(&mut last, now.clone(), false),
            SidebarRefresh::Marks { rows: vec![] }
        );
        now.machines[0].runtimes[0].own_attention = 1;
        now.machines[0].children[0].counts.attention = 2;
        let SidebarRefresh::Marks { rows } = refresh(&mut last, now.clone(), false) else {
            panic!()
        };
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].index, rows[0].own_attention), (1, 1));
        assert_eq!((rows[1].index, rows[1].attention), (2, 2));
        assert_eq!(last, now);
        now.machines[0].children[0].title.push('!');
        assert!(matches!(
            refresh(&mut last, now.clone(), false),
            SidebarRefresh::Snapshot { .. }
        ));
        assert_eq!(last, now);
        assert!(matches!(
            refresh(&mut last, now, true),
            SidebarRefresh::Snapshot { .. }
        ));
        assert!(matches!(
            refresh(&mut last, sb::Sidebar::default(), false),
            SidebarRefresh::Snapshot { .. }
        ));
    }

    fn mark(t: &str, state: &str) -> sb::AgentMark {
        sb::AgentMark {
            terminal_id: t.into(),
            kind: Some("claude".into()),
            state: state.into(),
            title: format!("pane {t}"),
        }
    }

    /// A row's agent marks cross the boundary, and a change of them alone is
    /// a display-only update of that row (no new snapshot).
    #[test]
    fn agent_marks_cross_the_boundary_as_display_updates() {
        let mut row = ws("mach_a", "w");
        row.marks = vec![mark("t2", "done"), mark("t1", "working")];
        row.own_marks = vec![mark("t1", "working")];
        let n = SidebarNode::from(row.clone());
        assert_eq!(
            n.marks.iter().map(|m| (m.terminal_id.as_str(), m.state.as_str(), m.title.as_str())).collect::<Vec<_>>(),
            [("t2", "done", "pane t2"), ("t1", "working", "pane t1")]
        );
        assert_eq!(n.own_marks.len(), 1);
        assert_eq!(n.marks[0].kind.as_deref(), Some("claude"));

        let mut last = sb::Sidebar {
            machines: vec![row],
            ..Default::default()
        };
        let mut now = last.clone();
        now.machines[0].marks.insert(0, mark("t3", "blocked"));
        let SidebarRefresh::Marks { rows } = refresh(&mut last, now.clone(), false) else {
            panic!("a change of marks alone is no new snapshot")
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].marks.len(), 3);
        assert_eq!(rows[0].own_marks.len(), 1);
        assert_eq!(last, now);
    }

    /// An Agents row's mute crosses the boundary (the row's muted glyph).
    #[test]
    fn a_muted_agents_row_crosses_the_boundary() {
        let mut row = ws("mach_a", "w");
        row.kind = sb::NodeKind::Agent;
        row.muted = true;
        assert!(SidebarNode::from(row.clone()).muted);
        row.muted = false;
        assert!(!SidebarNode::from(row).muted);
    }

    /// Every field of a group and the effective group home cross the
    /// boundary as the projection made them.
    #[test]
    fn groups_and_group_home_cross_the_boundary() {
        let s = sb::Sidebar {
            groups: vec![sb::SidebarGroup {
                id: "group:mach_a/grp_1".into(),
                group_id: "grp_1".into(),
                store_machine_id: MachineId::from("mach_a"),
                name: "Release".into(),
                editable: false,
                offline: true,
                members: vec![ws("mach_b", "ws_91c")],
                closed: vec![GroupMember {
                    machine_id: MachineId::from("mach_a"),
                    workspace_id: WorkspaceId::from("ws_7k2"),
                }],
                unavailable: 2,
            }],
            group_home: Some(MachineId::from("mach_a")),
            ..sb::Sidebar::default()
        };
        let f = Sidebar::from(s);
        assert_eq!(f.group_home.as_deref(), Some("mach_a"));
        let g = &f.groups[0];
        assert_eq!(g.id, "group:mach_a/grp_1");
        assert_eq!(g.group_id, "grp_1");
        assert_eq!(g.store_machine_id, "mach_a");
        assert_eq!(g.name, "Release");
        assert!(!g.editable);
        assert!(g.offline);
        assert_eq!(g.members.len(), 1);
        assert_eq!(g.members[0].machine_id.as_deref(), Some("mach_b"));
        assert_eq!(g.members[0].workspace_id.as_deref(), Some("ws_91c"));
        assert_eq!(
            g.closed,
            vec![GroupMemberRecord {
                machine_id: "mach_a".into(),
                workspace_id: "ws_7k2".into()
            }]
        );
        assert_eq!(g.unavailable, 2);
        assert_eq!(Sidebar::from(sb::Sidebar::default()).group_home, None);
    }

    /// The user's Keep New Groups On reaches the projection; the default is
    /// Automatic.
    #[test]
    fn group_home_preference_crosses_the_boundary() {
        assert_eq!(SidebarPrefs::default().group_home, None);
        let p = sb::SidebarPrefs::from(SidebarPrefs {
            group_home: Some("mach_b".into()),
            ..SidebarPrefs::default()
        });
        assert_eq!(p.group_home.as_deref(), Some("mach_b"));
        assert!(p.home_first);
    }

    #[test]
    fn group_home_change_crosses_the_boundary() {
        let c = SidebarChanges::from(sb::SidebarChanges {
            group_home: true,
            ..sb::SidebarChanges::default()
        });
        assert!(c.group_home);
        assert!(c.added.is_empty());
    }
}
