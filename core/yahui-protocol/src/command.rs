//! Commands: `command.submit`, `command.get`, the `Command` record (architecture
//! §8.1) and the typed management commands of docs/02-gateway/02.06.
//!
//! On the wire `kind` and `input` stay generic so that commands of other
//! protocols (e.g. agent `prompt.submit`) pass through unchanged; the typed
//! [`ManagementCommand`] is parsed from / rendered to that pair.

use crate::agent::{AnswerResult, LaunchId, OptionId, RequestId};
use crate::error::ApiError;
use crate::ids::{CommandId, MachineId, PaneId, RuntimeId, TabId, TerminalId, WorkspaceId};
use crate::macros::open_enum;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

open_enum! {
    /// Lifecycle state of a command record.
    pub enum CommandState {
        Accepted => "accepted",
        Dispatching => "dispatching",
        Submitted => "submitted",
        Failed => "failed",
        OutcomeUnknown => "outcome_unknown",
    }
}

open_enum! {
    /// Command kinds of the management command set (02.06). Kinds of other
    /// protocols (agent session) decode as `Unknown`.
    pub enum CommandKind {
        WorkspaceCreate => "workspace.create",
        WorkspaceRename => "workspace.rename",
        WorkspaceMove => "workspace.move",
        WorkspaceClose => "workspace.close",
        TabCreate => "tab.create",
        TabRename => "tab.rename",
        TabMove => "tab.move",
        TabClose => "tab.close",
        PaneSplit => "pane.split",
        PaneClose => "pane.close",
        PaneRename => "pane.rename",
        PaneMove => "pane.move",
        PaneSwap => "pane.swap",
        PaneZoom => "pane.zoom",
        LayoutSetRatio => "layout.set_ratio",
        TerminalCreate => "terminal.create",
        TerminalEnd => "terminal.end",
        TerminalRemove => "terminal.remove",
        TerminalUnplace => "terminal.unplace",
        WorktreeCreate => "worktree.create",
        WorktreeOpen => "worktree.open",
        WorktreeRemove => "worktree.remove",
        AgentLaunch => "agent.launch",
        LaunchAnswer => "launch.answer",
        LaunchSend => "launch.send",
        TabMute => "tab.mute",
        TerminalMute => "terminal.mute",
        TerminalSeen => "terminal.seen",
    }
}

/// Command target. Management commands carry `runtime_id`; the objects they
/// act on are named in `input`. Agent commands use `terminal_id` (§8.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_id: Option<RuntimeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_id: Option<PaneId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<TabId>,
}

/// Preconditions. `runtime_epoch` is required for management commands; other
/// keys (agent-session preconditions) are preserved verbatim.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preconditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_epoch: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `command.submit` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandSubmitParams {
    /// Routing key for the hub (the journal lives on this machine's source).
    pub machine_id: MachineId,
    pub command_id: CommandId,
    pub kind: String,
    pub target: CommandTarget,
    #[serde(default)]
    pub preconditions: Preconditions,
    pub input: Value,
}

/// `command.get` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandGetParams {
    pub machine_id: MachineId,
    pub command_id: CommandId,
}

/// `command.resolve` params: the user has dealt with a command whose
/// outcome is unknown (looked at the agent's terminal). The record keeps
/// `outcome_unknown`; it gains `resolved_at`, and the terminal it held is
/// free for new input again. The result is the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandResolveParams {
    pub machine_id: MachineId,
    pub command_id: CommandId,
}

/// The journal record; the result of `command.submit`, `command.get` and
/// `command.resolve`, and the params of the non-persistent `command.updated`
/// notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub id: CommandId,
    pub kind: String,
    pub state: CommandState,
    pub created_at: String,
    pub dispatch_deadline: String,
    pub updated_at: String,
    pub target: CommandTarget,
    pub result: Option<Value>,
    pub error: Option<ApiError>,
    /// When the user resolved an `outcome_unknown` record
    /// (`command.resolve`); the state itself never changes after that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

impl Command {
    /// Typed result of a management command, when `kind` is one and a result is present.
    pub fn management_result(&self) -> Option<Result<ManagementResult, serde_json::Error>> {
        let kind = CommandKind::from(self.kind.as_str());
        if !kind.is_known() {
            return None;
        }
        self.result
            .as_ref()
            .map(|r| ManagementResult::parse(&kind, r))
    }
}

// ---------------------------------------------------------------------------
// Inputs

open_enum! {
    /// What happens to terminals when their container closes.
    pub enum TerminalDisposition {
        End => "end",
        Keep => "keep",
    }
}

open_enum! {
    /// Direction of a new or moved pane relative to its neighbour. `pane.move`
    /// accepts all four (the pane lands on that side of `beside_pane_id`);
    /// `pane.split` only `right` and `down` (`left`/`up` are invalid input).
    pub enum PaneDirection {
        Right => "right",
        Down => "down",
        Left => "left",
        Up => "up",
    }
}

open_enum! {
    /// One step of a layout path from the root to a split.
    pub enum SplitBranch {
        First => "first",
        Second => "second",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCreate {
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRename {
    pub workspace_id: WorkspaceId,
    /// Empty string restores automatic naming.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMove {
    pub workspace_id: WorkspaceId,
    /// Omitted: move to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_workspace_id: Option<WorkspaceId>,
    /// `true`: move the worktree group this workspace leads as one block
    /// (option `group`). Omitted or `false`: this workspace alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceClose {
    pub workspace_id: WorkspaceId,
    pub terminals: TerminalDisposition,
    /// `true`: close the worktree group this workspace leads (option
    /// `group`); `false`: this workspace only; omitted: the backend's rule
    /// (`Workspace.worktree_group.close_closes_group`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabCreate {
    pub workspace_id: WorkspaceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// An existing unplaced terminal for the new tab's first pane (option
    /// `existing`) instead of a new one; `folder` does not apply then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabRename {
    pub tab_id: TabId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabMove {
    pub tab_id: TabId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_tab_id: Option<TabId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabClose {
    pub tab_id: TabId,
    pub terminals: TerminalDisposition,
}

/// The terminal of a new split pane: an existing unplaced terminal, or a new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SplitTerminal {
    Existing {
        terminal_id: TerminalId,
    },
    New {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        argv: Option<Vec<String>>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneSplit {
    pub pane_id: PaneId,
    pub direction: PaneDirection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    pub terminal: SplitTerminal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneClose {
    pub pane_id: PaneId,
    pub terminal: TerminalDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneRename {
    pub pane_id: PaneId,
    /// Empty string clears the title.
    pub title: String,
}

/// Where `pane.move` puts the pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PaneDestination {
    Tab {
        tab_id: TabId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beside_pane_id: Option<PaneId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<PaneDirection>,
    },
    NewTab {
        new_tab_in: WorkspaceId,
    },
    NewWorkspace {
        /// Always `true` on the wire.
        new_workspace: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneMove {
    pub pane_id: PaneId,
    pub destination: PaneDestination,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneSwap {
    pub pane_id: PaneId,
    pub with_pane_id: PaneId,
}

/// `pane.zoom`: the backend's shared zoom, seen by every client of the
/// runtime (catalog `Tab.zoomed_pane_id`). `zoomed: true` shows `pane_id`
/// alone in its tab and makes it the tab's focused pane; `false` shows the
/// whole layout of the pane's tab again. Already in that state is a success.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneZoom {
    pub pane_id: PaneId,
    pub zoomed: bool,
}

/// `layout.set_ratio`: moves one divider. Afterwards the catalog shows
/// `ratio` at `path`. When the split's `second` `continues` its line, only
/// the two parts beside the divider change (`first` and the `first` of
/// `second`, their sum kept); otherwise `second` changes as a whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutSetRatio {
    pub tab_id: TabId,
    /// From the root to the target split; empty means the root split.
    pub path: Vec<SplitBranch>,
    /// The new share of the split's `first`, in (0, 1).
    pub ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub workspace_id: WorkspaceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<TabId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCreate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Omitted: an unplaced terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
}

/// Input of `terminal.end`, `terminal.remove`, `terminal.unplace` and
/// `terminal.seen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRef {
    pub terminal_id: TerminalId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCreate {
    /// Source checkout.
    pub workspace_id: WorkspaceId,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `worktree.open`: exactly one of `path` or `branch` (see [`WorktreeOpen::is_valid`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeOpen {
    pub workspace_id: WorkspaceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl WorktreeOpen {
    pub fn is_valid(&self) -> bool {
        self.path.is_some() != self.branch.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRemove {
    /// The workspace to remove; with `path`, any workspace of the repository.
    pub workspace_id: WorkspaceId,
    pub force: bool,
    /// The checkout to remove, open as a workspace or not (option `path`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `agent.launch`: type the agent's own command line into the terminal's
/// idle shell, as the user would (03.03 §2.2). The terminal shows the
/// launch (`Terminal.launch`) from acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLaunch {
    pub terminal_id: TerminalId,
    /// A launcher's `agent` (`Runtime.launchers`).
    pub agent: String,
    /// Add the launcher's `yolo_args` (the agent's mode that asks no
    /// approvals). Left out when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub yolo: bool,
}

/// `launch.answer`: choose an option of the launch's `ask`, by keys, as
/// `request.answer` does for one option without text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchAnswer {
    pub terminal_id: TerminalId,
    pub launch_id: LaunchId,
    pub request_id: RequestId,
    pub option_id: OptionId,
}

/// `launch.send`: type a message into a `ready` launch's input box, as
/// `prompt.submit` does for text without attachments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSend {
    pub terminal_id: TerminalId,
    pub launch_id: LaunchId,
    pub text: String,
    /// Send anyway (as `prompt.submit`'s `force`): also to a launch that is
    /// `needs_terminal` with `overridable`, and past the screen check; the
    /// text pasted and the submit key pressed. Left out when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub force: bool,
}

/// `tab.mute`: set the tab's `muted` (catalog `Tab.muted`): the status alerts
/// of every terminal its panes show. The source keeps it; no backend is
/// involved. Already in that state is a success.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabMute {
    pub tab_id: TabId,
    pub muted: bool,
}

/// `terminal.mute`: set the terminal's own `muted` (catalog
/// `Terminal.muted`), what a pane's control mutes. The source keeps it; no
/// backend is involved and the terminal's write gate is not taken. Already in
/// that state is a success.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalMute {
    pub terminal_id: TerminalId,
    pub muted: bool,
}

/// Every management command of 02.06, with its typed input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "input")]
pub enum ManagementCommand {
    #[serde(rename = "workspace.create")]
    WorkspaceCreate(WorkspaceCreate),
    #[serde(rename = "workspace.rename")]
    WorkspaceRename(WorkspaceRename),
    #[serde(rename = "workspace.move")]
    WorkspaceMove(WorkspaceMove),
    #[serde(rename = "workspace.close")]
    WorkspaceClose(WorkspaceClose),
    #[serde(rename = "tab.create")]
    TabCreate(TabCreate),
    #[serde(rename = "tab.rename")]
    TabRename(TabRename),
    #[serde(rename = "tab.move")]
    TabMove(TabMove),
    #[serde(rename = "tab.close")]
    TabClose(TabClose),
    #[serde(rename = "pane.split")]
    PaneSplit(PaneSplit),
    #[serde(rename = "pane.close")]
    PaneClose(PaneClose),
    #[serde(rename = "pane.rename")]
    PaneRename(PaneRename),
    #[serde(rename = "pane.move")]
    PaneMove(PaneMove),
    #[serde(rename = "pane.swap")]
    PaneSwap(PaneSwap),
    #[serde(rename = "pane.zoom")]
    PaneZoom(PaneZoom),
    #[serde(rename = "layout.set_ratio")]
    LayoutSetRatio(LayoutSetRatio),
    #[serde(rename = "terminal.create")]
    TerminalCreate(TerminalCreate),
    #[serde(rename = "terminal.end")]
    TerminalEnd(TerminalRef),
    #[serde(rename = "terminal.remove")]
    TerminalRemove(TerminalRef),
    #[serde(rename = "terminal.unplace")]
    TerminalUnplace(TerminalRef),
    #[serde(rename = "worktree.create")]
    WorktreeCreate(WorktreeCreate),
    #[serde(rename = "worktree.open")]
    WorktreeOpen(WorktreeOpen),
    #[serde(rename = "worktree.remove")]
    WorktreeRemove(WorktreeRemove),
    #[serde(rename = "agent.launch")]
    AgentLaunch(AgentLaunch),
    #[serde(rename = "launch.answer")]
    LaunchAnswer(LaunchAnswer),
    #[serde(rename = "launch.send")]
    LaunchSend(LaunchSend),
    #[serde(rename = "tab.mute")]
    TabMute(TabMute),
    #[serde(rename = "terminal.mute")]
    TerminalMute(TerminalMute),
    /// The user looked at the terminal (its pane is on screen in a
    /// client): its `done` status (catalog `Terminal.status`) is published
    /// as `idle` until the status changes. The source keeps the mark; no
    /// backend is involved and the write gate is not taken. A terminal whose
    /// status is not `done` is a success that changes nothing.
    #[serde(rename = "terminal.seen")]
    TerminalSeen(TerminalRef),
}

impl ManagementCommand {
    pub fn kind(&self) -> CommandKind {
        use ManagementCommand as M;
        match self {
            M::WorkspaceCreate(_) => CommandKind::WorkspaceCreate,
            M::WorkspaceRename(_) => CommandKind::WorkspaceRename,
            M::WorkspaceMove(_) => CommandKind::WorkspaceMove,
            M::WorkspaceClose(_) => CommandKind::WorkspaceClose,
            M::TabCreate(_) => CommandKind::TabCreate,
            M::TabRename(_) => CommandKind::TabRename,
            M::TabMove(_) => CommandKind::TabMove,
            M::TabClose(_) => CommandKind::TabClose,
            M::PaneSplit(_) => CommandKind::PaneSplit,
            M::PaneClose(_) => CommandKind::PaneClose,
            M::PaneRename(_) => CommandKind::PaneRename,
            M::PaneMove(_) => CommandKind::PaneMove,
            M::PaneSwap(_) => CommandKind::PaneSwap,
            M::PaneZoom(_) => CommandKind::PaneZoom,
            M::LayoutSetRatio(_) => CommandKind::LayoutSetRatio,
            M::TerminalCreate(_) => CommandKind::TerminalCreate,
            M::TerminalEnd(_) => CommandKind::TerminalEnd,
            M::TerminalRemove(_) => CommandKind::TerminalRemove,
            M::TerminalUnplace(_) => CommandKind::TerminalUnplace,
            M::WorktreeCreate(_) => CommandKind::WorktreeCreate,
            M::WorktreeOpen(_) => CommandKind::WorktreeOpen,
            M::WorktreeRemove(_) => CommandKind::WorktreeRemove,
            M::AgentLaunch(_) => CommandKind::AgentLaunch,
            M::LaunchAnswer(_) => CommandKind::LaunchAnswer,
            M::LaunchSend(_) => CommandKind::LaunchSend,
            M::TabMute(_) => CommandKind::TabMute,
            M::TerminalMute(_) => CommandKind::TerminalMute,
            M::TerminalSeen(_) => CommandKind::TerminalSeen,
        }
    }

    /// The `input` object.
    pub fn input(&self) -> Value {
        let mut v = serde_json::to_value(self).expect("management commands serialize");
        v.as_object_mut()
            .and_then(|o| o.remove("input"))
            .unwrap_or(Value::Object(Map::new()))
    }

    /// Parses a `(kind, input)` pair. `Ok(None)` when `kind` is not a management command.
    pub fn parse(kind: &str, input: &Value) -> Result<Option<Self>, serde_json::Error> {
        if !CommandKind::from(kind).is_known() {
            return Ok(None);
        }
        let pair = serde_json::json!({"kind": kind, "input": input});
        ManagementCommand::deserialize(pair).map(Some)
    }

    /// Option suffix this command value needs beyond its bare kind (02.06
    /// "能力清单的条目是命令种类，必要时带选项后缀").
    pub fn required_option(&self) -> Option<&'static str> {
        use ManagementCommand as M;
        match self {
            M::WorkspaceClose(WorkspaceClose {
                terminals: TerminalDisposition::Keep,
                ..
            })
            | M::TabClose(TabClose {
                terminals: TerminalDisposition::Keep,
                ..
            })
            | M::PaneClose(PaneClose {
                terminal: TerminalDisposition::Keep,
                ..
            }) => Some("keep"),
            M::TerminalCreate(TerminalCreate {
                placement: None, ..
            }) => Some("unplaced"),
            M::PaneSplit(PaneSplit {
                terminal: SplitTerminal::Existing { .. },
                ..
            })
            | M::TabCreate(TabCreate {
                terminal_id: Some(_),
                ..
            }) => Some("existing"),
            M::WorkspaceClose(WorkspaceClose {
                group: Some(true),
                ..
            })
            | M::WorkspaceMove(WorkspaceMove {
                group: Some(true),
                ..
            }) => Some("group"),
            M::WorktreeRemove(WorktreeRemove { path: Some(_), .. }) => Some("path"),
            _ => None,
        }
    }

    /// Capability entries a runtime must list to accept this command value.
    pub fn required_capabilities(&self) -> Vec<String> {
        let kind = self.kind().as_str().to_owned();
        match self.required_option() {
            Some(opt) => vec![format!("{kind}:{opt}"), kind],
            None => vec![kind],
        }
    }

    /// The objects this command acts on, as a command record's `target`
    /// (besides `runtime_id`): what a client marks pending. Creates name
    /// their container; `pane.swap` its first pane.
    pub fn target(&self) -> CommandTarget {
        use ManagementCommand as M;
        let mut t = CommandTarget::default();
        match self {
            M::WorkspaceCreate(_) => {}
            M::WorkspaceRename(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::WorkspaceMove(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::WorkspaceClose(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::TabCreate(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::TabRename(c) => t.tab_id = Some(c.tab_id.clone()),
            M::TabMove(c) => t.tab_id = Some(c.tab_id.clone()),
            M::TabClose(c) => t.tab_id = Some(c.tab_id.clone()),
            M::LayoutSetRatio(c) => t.tab_id = Some(c.tab_id.clone()),
            M::PaneSplit(c) => t.pane_id = Some(c.pane_id.clone()),
            M::PaneClose(c) => t.pane_id = Some(c.pane_id.clone()),
            M::PaneRename(c) => t.pane_id = Some(c.pane_id.clone()),
            M::PaneMove(c) => t.pane_id = Some(c.pane_id.clone()),
            M::PaneSwap(c) => t.pane_id = Some(c.pane_id.clone()),
            M::PaneZoom(c) => t.pane_id = Some(c.pane_id.clone()),
            M::TerminalCreate(c) => {
                if let Some(p) = &c.placement {
                    t.workspace_id = Some(p.workspace_id.clone());
                    t.tab_id = p.tab_id.clone();
                }
            }
            M::TerminalEnd(c) | M::TerminalRemove(c) | M::TerminalUnplace(c) => {
                t.terminal_id = Some(c.terminal_id.clone())
            }
            M::WorktreeCreate(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::WorktreeOpen(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::WorktreeRemove(c) => t.workspace_id = Some(c.workspace_id.clone()),
            M::AgentLaunch(c) => t.terminal_id = Some(c.terminal_id.clone()),
            M::LaunchAnswer(c) => t.terminal_id = Some(c.terminal_id.clone()),
            M::LaunchSend(c) => t.terminal_id = Some(c.terminal_id.clone()),
            M::TabMute(c) => t.tab_id = Some(c.tab_id.clone()),
            M::TerminalMute(c) => t.terminal_id = Some(c.terminal_id.clone()),
            M::TerminalSeen(c) => t.terminal_id = Some(c.terminal_id.clone()),
        }
        t
    }

    /// Whether a runtime with `capabilities` supports this command value.
    pub fn supported_by<S: AsRef<str>>(&self, capabilities: &[S]) -> bool {
        self.required_capabilities()
            .iter()
            .all(|need| capabilities.iter().any(|c| c.as_ref() == need))
    }
}

/// Splits a capability entry into its kind and optional `:option` suffix.
pub fn split_capability(entry: &str) -> (&str, Option<&str>) {
    match entry.split_once(':') {
        Some((kind, opt)) => (kind, Some(opt)),
        None => (entry, None),
    }
}

/// A management command addressed to one runtime.
#[derive(Debug, Clone, PartialEq)]
pub struct ManagementSubmission {
    pub machine_id: MachineId,
    pub command_id: CommandId,
    pub runtime_id: RuntimeId,
    pub runtime_epoch: String,
    pub command: ManagementCommand,
}

impl ManagementSubmission {
    pub fn to_params(&self) -> CommandSubmitParams {
        CommandSubmitParams {
            machine_id: self.machine_id.clone(),
            command_id: self.command_id.clone(),
            kind: self.command.kind().as_str().to_owned(),
            target: CommandTarget {
                runtime_id: Some(self.runtime_id.clone()),
                ..Default::default()
            },
            preconditions: Preconditions {
                runtime_epoch: Some(self.runtime_epoch.clone()),
                extra: Map::new(),
            },
            input: self.command.input(),
        }
    }
}

/// Why submit params are not a well-formed management command.
#[derive(Debug, thiserror::Error)]
pub enum ManagementParseError {
    #[error("management command needs target.runtime_id")]
    MissingRuntime,
    #[error("management command needs preconditions.runtime_epoch")]
    MissingEpoch,
    #[error("invalid input: {0}")]
    Input(#[from] serde_json::Error),
}

impl CommandSubmitParams {
    /// Typed view of a management command. `Ok(None)` for other kinds.
    pub fn management(&self) -> Result<Option<ManagementSubmission>, ManagementParseError> {
        let Some(command) = ManagementCommand::parse(&self.kind, &self.input)? else {
            return Ok(None);
        };
        let runtime_id = self
            .target
            .runtime_id
            .clone()
            .ok_or(ManagementParseError::MissingRuntime)?;
        let runtime_epoch = self
            .preconditions
            .runtime_epoch
            .clone()
            .ok_or(ManagementParseError::MissingEpoch)?;
        Ok(Some(ManagementSubmission {
            machine_id: self.machine_id.clone(),
            command_id: self.command_id.clone(),
            runtime_id,
            runtime_epoch,
            command,
        }))
    }
}

// ---------------------------------------------------------------------------
// Results

/// Result of `workspace.create` and `worktree.create`: the workspace and its first tab/pane/terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCreated {
    pub workspace_id: WorkspaceId,
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub terminal_id: TerminalId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabCreated {
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub terminal_id: TerminalId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneSplitResult {
    pub pane_id: PaneId,
    pub terminal_id: TerminalId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneMoved {
    /// May differ from the original pane ID.
    pub pane_id: PaneId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCreated {
    pub terminal_id: TerminalId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeOpened {
    pub workspace_id: WorkspaceId,
    pub already_open: bool,
}

/// Typed result of a management command. Results only report acceptance and
/// new IDs; catalog changes arrive through the catalog watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagementResult {
    WorkspaceCreated(WorkspaceCreated),
    TabCreated(TabCreated),
    PaneSplit(PaneSplitResult),
    PaneMoved(PaneMoved),
    TerminalCreated(TerminalCreated),
    WorktreeCreated(WorkspaceCreated),
    WorktreeOpened(WorktreeOpened),
    /// `launch.answer`: as `request.answer`'s (`{outcome: sent, confirmed}`).
    LaunchAnswered(AnswerResult),
    /// Kinds without result fields (`{}` on the wire).
    Empty,
}

impl ManagementResult {
    /// Parses a result for `kind`. Kinds without result fields accept any object or null.
    pub fn parse(kind: &CommandKind, v: &Value) -> Result<Self, serde_json::Error> {
        use CommandKind as K;
        Ok(match kind {
            K::WorkspaceCreate => {
                ManagementResult::WorkspaceCreated(WorkspaceCreated::deserialize(v)?)
            }
            K::TabCreate => ManagementResult::TabCreated(TabCreated::deserialize(v)?),
            K::PaneSplit => ManagementResult::PaneSplit(PaneSplitResult::deserialize(v)?),
            K::PaneMove => ManagementResult::PaneMoved(PaneMoved::deserialize(v)?),
            K::TerminalCreate => {
                ManagementResult::TerminalCreated(TerminalCreated::deserialize(v)?)
            }
            K::WorktreeCreate => {
                ManagementResult::WorktreeCreated(WorkspaceCreated::deserialize(v)?)
            }
            K::WorktreeOpen => ManagementResult::WorktreeOpened(WorktreeOpened::deserialize(v)?),
            K::LaunchAnswer => ManagementResult::LaunchAnswered(AnswerResult::deserialize(v)?),
            _ => ManagementResult::Empty,
        })
    }

    pub fn to_value(&self) -> Value {
        use ManagementResult as R;
        match self {
            R::WorkspaceCreated(r) | R::WorktreeCreated(r) => serde_json::to_value(r),
            R::TabCreated(r) => serde_json::to_value(r),
            R::PaneSplit(r) => serde_json::to_value(r),
            R::PaneMoved(r) => serde_json::to_value(r),
            R::TerminalCreated(r) => serde_json::to_value(r),
            R::WorktreeOpened(r) => serde_json::to_value(r),
            R::LaunchAnswered(r) => serde_json::to_value(r),
            R::Empty => Ok(Value::Object(Map::new())),
        }
        .expect("results serialize")
    }
}

// ---------------------------------------------------------------------------
// worktree.list (a read, not a command)

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeListParams {
    pub machine_id: MachineId,
    pub runtime_id: RuntimeId,
    pub workspace_id: WorkspaceId,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeEntry {
    pub path: String,
    /// `null` for a detached checkout.
    pub branch: Option<String>,
    /// The workspace already open on this checkout, if any.
    pub workspace_id: Option<WorkspaceId>,
    /// The repository's main checkout (the first entry of `git worktree list`).
    /// Flags are omitted on the wire when false (older sources send none).
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_main: bool,
    /// A linked worktree; exactly one of `is_main` and `is_linked` is true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_linked: bool,
    /// HEAD is detached.
    #[serde(default, skip_serializing_if = "is_false")]
    pub detached: bool,
    /// The bare repository itself: not a checkout, cannot be opened.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bare: bool,
    /// Git marks it prunable (its folder is gone): cannot be opened.
    #[serde(default, skip_serializing_if = "is_false")]
    pub prunable: bool,
    /// Uncommitted changes or untracked files; absent or `null`: unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
    /// Entries `git status --porcelain` lists; absent or `null`: unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<u32>,
    /// Committer date of the checkout's HEAD commit (RFC 3339, UTC); absent or `null`: unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeListResult {
    pub worktrees: Vec<WorktreeEntry>,
}

// ---------------------------------------------------------------------------
// workspace.shown (not a command: no journal, read permission)

/// `workspace.shown` params: this device shows the workspace now. The
/// result is `{}`; the time arrives as the workspace's `shown_at`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceShownParams {
    pub machine_id: MachineId,
    pub runtime_id: RuntimeId,
    pub workspace_id: WorkspaceId,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pane_move_directions_roundtrip() {
        for (word, dir) in [
            ("right", PaneDirection::Right),
            ("down", PaneDirection::Down),
            ("left", PaneDirection::Left),
            ("up", PaneDirection::Up),
        ] {
            let input = json!({"pane_id": "p", "destination":
                {"tab_id": "t", "beside_pane_id": "q", "direction": word}});
            let cmd = ManagementCommand::parse("pane.move", &input)
                .unwrap()
                .unwrap();
            let ManagementCommand::PaneMove(PaneMove {
                destination: PaneDestination::Tab { direction, .. },
                ..
            }) = &cmd
            else {
                panic!("{word}: not a move into a tab")
            };
            assert_eq!(direction.as_ref(), Some(&dir), "{word}");
            assert_eq!(cmd.input(), input, "{word} re-encodes exactly");
        }
        // Words this version does not know are kept verbatim.
        assert_eq!(
            PaneDirection::from("diagonal"),
            PaneDirection::Unknown("diagonal".into())
        );
    }

    #[test]
    fn workspace_shown_and_the_workspace_s_shown_at_serialize() {
        let p = json!({"machine_id": "machine-a", "runtime_id": "rt-1", "workspace_id": "ws-1"});
        let shown: WorkspaceShownParams = serde_json::from_value(p.clone()).unwrap();
        assert_eq!(shown.workspace_id.as_str(), "ws-1");
        assert_eq!(serde_json::to_value(&shown).unwrap(), p);
        assert!(serde_json::from_value::<WorkspaceShownParams>(json!({"machine_id": "machine-a"})).is_err());

        let ws = json!({"id": "ws-1", "runtime_id": "rt-1", "label": "app", "order": 0, "active_tab_id": null,
                        "worktree": null, "branch": null, "shown_at": "2026-12-01T09:05:00.000Z", "revision": "4"});
        let w: crate::catalog::Workspace = serde_json::from_value(ws.clone()).unwrap();
        assert_eq!(w.shown_at.as_deref(), Some("2026-12-01T09:05:00.000Z"));
        assert!(!w.extra.contains_key("shown_at"));
        assert_eq!(serde_json::to_value(&w).unwrap(), ws);
        // Never shown: no key at all.
        let mut never = w.clone();
        never.shown_at = None;
        assert!(serde_json::to_value(&never).unwrap().get("shown_at").is_none());
    }

    #[test]
    fn a_workspace_s_hue_serializes_and_an_older_source_has_none() {
        let ws = json!({"id": "ws-1", "runtime_id": "rt-1", "label": "app", "order": 0, "active_tab_id": null,
                        "worktree": null, "branch": null, "hue": 195, "revision": "4"});
        let w: crate::catalog::Workspace = serde_json::from_value(ws.clone()).unwrap();
        assert_eq!(w.hue, Some(195));
        assert!(!w.extra.contains_key("hue"));
        assert_eq!(serde_json::to_value(&w).unwrap(), ws);
        // An older source: no key, no hue; none is written back.
        let mut old = ws.clone();
        old.as_object_mut().unwrap().remove("hue");
        let w: crate::catalog::Workspace = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(w.hue, None);
        assert_eq!(serde_json::to_value(&w).unwrap(), old);
    }

    #[test]
    fn a_terminal_s_conversation_title_serializes_and_an_older_source_has_none() {
        let term = json!({"id": "term-1", "runtime_id": "rt-1", "lifecycle": "live", "parent_terminal_id": null,
                          "cwd": null, "title": null, "status": null, "agent": null, "active_conversation_id": "conv-1",
                          "chat_binding": {"state": "bound", "revision": "1", "token": "bt-1", "conversation_id": "conv-1",
                            "agent": {"kind": "claude"}, "follow": "launch_session"},
                          "conversation_title": "Fix the parser",
                          "write_gate": "free", "transcript_state": "ready", "capabilities": [], "revision": "2"});
        let t: crate::catalog::Terminal = serde_json::from_value(term.clone()).unwrap();
        assert_eq!(t.conversation_title.as_deref(), Some("Fix the parser"));
        assert!(!t.extra.contains_key("conversation_title"));
        assert_eq!(serde_json::to_value(&t).unwrap(), term);
        // An older source, or no title: no key, none written back.
        let mut old = term.clone();
        old.as_object_mut().unwrap().remove("conversation_title");
        let t: crate::catalog::Terminal = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(t.conversation_title, None);
        assert_eq!(serde_json::to_value(&t).unwrap(), old);
    }

    #[test]
    fn pane_move_capability_entries_are_not_required_by_the_command() {
        // Whether a runtime takes left/up or a same-tab destination depends on
        // where the panes are; the backend decides, the bare kind admits it.
        let mv = ManagementCommand::parse(
            "pane.move",
            &json!({"pane_id": "p", "destination":
                {"tab_id": "t", "beside_pane_id": "q", "direction": "left"}}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(mv.required_capabilities(), ["pane.move"]);
        assert!(mv.supported_by(&["pane.move"]));
    }
}
