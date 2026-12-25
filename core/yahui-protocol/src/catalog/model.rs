//! Catalog entities (architecture §3.2, docs/02-gateway/02.05-catalog.md).
//!
//! Every entity keeps fields it does not know in `extra` so that a decoded
//! object re-encodes without loss (a newer source may add optional fields
//! without a version bump, §5.6, and complete-object upserts replace the whole
//! object). Open vocabularies decode unknown words to `Unknown(String)`.

use crate::ids::{
    ConversationId, MachineId, PaneId, Revision, RuntimeId, TabId, TerminalId, WorkspaceId,
};
use crate::macros::open_enum;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

type Extra = Map<String, Value>;

open_enum! {
    /// Backend kind of a runtime. Clients must not branch on it; use capabilities.
    pub enum Backend {
        Herdr => "herdr",
        HerdrCore => "herdr-core",
    }
}

open_enum! {
    pub enum Freshness {
        Live => "live",
        Stale => "stale",
    }
}

/// One backend instance on a machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Runtime {
    pub id: RuntimeId,
    pub machine_id: MachineId,
    pub backend: Backend,
    pub session_name: String,
    /// Opaque runtime epoch; a precondition for commands and input, never part of IDs.
    pub epoch: String,
    pub revision: Revision,
    pub freshness: Freshness,
    pub observed_at: String,
    /// Supported command kinds, optionally with `:option` suffix (02.06).
    pub capabilities: Vec<String>,
    /// The agents `agent.launch` can start here: those installed on the
    /// machine, found by its source. Left out when none (02.06 "Agent 启动").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launchers: Vec<Launcher>,
    /// The ratios the runtime keeps for `layout.set_ratio` and `pane.split`'s
    /// `ratio` when they are fewer than the protocol's (0, 1); a ratio
    /// outside is `invalid_input`. Left out when the runtime keeps any ratio
    /// in (0, 1). Control: the GUI's drag range of a divider (02.06).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio_range: Option<RatioRange>,
    /// The version the backend reports of itself (Herdr: `ping` → `version`;
    /// herdr-core: `hello` → `version`), e.g. `0.9.5`. While the runtime is
    /// stale, the last one it reported. Left out until it has reported one.
    /// Display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_version: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// An agent a runtime can start (`Runtime.launchers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Launcher {
    /// The agent kind (`Terminal.agent.kind` once it runs); `agent.launch`
    /// names it.
    pub agent: String,
    /// The agent's display name.
    pub name: String,
    /// What `yolo: true` adds to the command line, as typed. Empty (left
    /// out): the agent has no such mode for one launch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub yolo_args: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The ratios a runtime keeps (`Runtime.ratio_range`), both ends included.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RatioRange {
    pub min: f64,
    pub max: f64,
    #[serde(flatten)]
    pub extra: Extra,
}

impl RatioRange {
    pub fn new(min: f64, max: f64) -> Self {
        RatioRange { min, max, extra: Extra::new() }
    }

    pub fn contains(&self, ratio: f64) -> bool {
        ratio >= self.min && ratio <= self.max
    }
}

/// Repository information of a workspace. Worktrees are not entities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub repo_key: String,
    pub repo_name: String,
    pub checkout_path: String,
    pub is_linked_worktree: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub runtime_id: RuntimeId,
    pub label: String,
    pub order: i64,
    /// Source focus; display information only.
    pub active_tab_id: Option<TabId>,
    pub worktree: Option<WorktreeInfo>,
    pub branch: Option<String>,
    /// The linked-worktree group this workspace leads or belongs to;
    /// absent when it is in none. Computed by the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_group: Option<WorktreeGroup>,
    /// The `origin` fetch URL of the repository the workspace is in (its
    /// checkout, else its first terminal's directory) with any user and
    /// password removed (`https://host/path`, `ssh://host/path`,
    /// `host:path`); absent without one. Computed by the source; clients
    /// derive a project icon from it (02.05).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    /// The workspace's directory as its backend determines it now (absolute,
    /// as the backend reports it): the directory its automatic name follows.
    /// Herdr: the current directory of the first tab's root pane; herdr-core:
    /// its first terminal's live folder, else the folder it was made in
    /// (02.05). It changes when that terminal changes directory. Clients
    /// compare it with the snapshot's `home` for the Home group. Absent when
    /// the backend reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// When a device last showed the workspace (RFC 3339, the source's
    /// clock; `workspace.shown`). Kept by the source in its state store,
    /// not the backend; at most one new time a minute; absent until it is
    /// shown. Clients' Recent reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_at: Option<String>,
    /// The workspace's own hue, in degrees (0–359): chosen by the source
    /// the first time it sees the workspace and kept in its state store,
    /// never changed by an action. Clients draw the workspace's colour from
    /// it. Absent from an older source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<u16>,
    pub revision: Revision,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A linked-worktree group of one runtime: the only open main checkout of a
/// repository and the open linked worktrees of that repository (Herdr's
/// `workspace_close_is_group`). Carried by the parent and by every member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeGroup {
    /// The main-checkout workspace.
    pub parent_workspace_id: WorkspaceId,
    /// The linked-worktree workspaces, catalog order; the parent is not included.
    pub member_workspace_ids: Vec<WorkspaceId>,
    /// `workspace.close` of the parent without `group` closes the members too.
    pub close_closes_group: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub workspace_id: WorkspaceId,
    pub label: String,
    pub order: i64,
    /// Layout leaves in depth-first order; exactly the layout's pane set.
    pub pane_ids: Vec<PaneId>,
    /// `None` (JSON `null`) is an empty tab; its `pane_ids` must then be empty
    /// (02.05 "Tab 可以是空的"). Always encoded, as `null` when empty.
    pub layout: Option<PaneLayout>,
    /// The pane the backend shows alone (Herdr's zoom, shared by every
    /// client of the runtime): one of `pane_ids`, which then has at least
    /// two. Absent when the tab is not zoomed or the backend has no zoom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoomed_pane_id: Option<PaneId>,
    /// The user muted this tab's status alerts: every terminal shown in the
    /// tab's panes is muted, also panes added later. Kept by the source, not
    /// the backend. Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    pub revision: Revision,
    #[serde(flatten)]
    pub extra: Extra,
}

open_enum! {
    /// `horizontal` = left/right split, `vertical` = top/bottom split.
    pub enum Axis {
        Horizontal => "horizontal",
        Vertical => "vertical",
    }
}

/// Layout tree of a tab. This is a closed type: a node kind this version does
/// not know makes the tab undecodable, because leaf integrity cannot be checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaneLayout {
    Pane {
        pane_id: PaneId,
    },
    Split {
        axis: Axis,
        /// Share of `first`, in (0, 1).
        ratio: f64,
        first: Box<PaneLayout>,
        second: Box<PaneLayout>,
        /// This split is the rest of its parent's row or column: in the
        /// backend the parent and this split are one line of three or more
        /// parts (shown as the first part split from the rest). Moving the
        /// parent's divider (`layout.set_ratio` at the parent's path) changes
        /// only the parent's `first` and this split's `first`; the parts after
        /// them keep their sizes. Only on the `second` of a split along the
        /// same axis. Absent: false.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        continues: bool,
    },
}

impl PaneLayout {
    pub fn leaf(pane_id: impl Into<PaneId>) -> Self {
        PaneLayout::Pane {
            pane_id: pane_id.into(),
        }
    }

    pub fn split(axis: Axis, ratio: f64, first: PaneLayout, second: PaneLayout) -> Self {
        PaneLayout::Split {
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
            continues: false,
        }
    }

    /// The same split, marked as the rest of its parent's line (`continues`).
    pub fn continuing(mut self, yes: bool) -> Self {
        if let PaneLayout::Split { continues, .. } = &mut self {
            *continues = yes;
        }
        self
    }

    /// Leaf pane IDs in depth-first (first before second) order.
    pub fn leaves(&self) -> Vec<&PaneId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a PaneId>) {
        match self {
            PaneLayout::Pane { pane_id } => out.push(pane_id),
            PaneLayout::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }

    /// Visits every split ratio.
    pub fn ratios(&self) -> Vec<f64> {
        match self {
            PaneLayout::Pane { .. } => Vec::new(),
            PaneLayout::Split {
                ratio,
                first,
                second,
                ..
            } => {
                let mut v = vec![*ratio];
                v.extend(first.ratios());
                v.extend(second.ratios());
                v
            }
        }
    }
}

/// What a pane shows.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneContent {
    Terminal {
        terminal_id: TerminalId,
    },
    /// A non-terminal panel (file, diff, preview, mod panel); unknown types render a placeholder.
    Other {
        r#type: String,
    },
    /// A content `kind` this version does not know; kept verbatim, rendered as a placeholder.
    Unknown(Value),
}

impl PaneContent {
    pub fn terminal_id(&self) -> Option<&TerminalId> {
        match self {
            PaneContent::Terminal { terminal_id } => Some(terminal_id),
            _ => None,
        }
    }
}

impl Serialize for PaneContent {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PaneContent::Terminal { terminal_id } => {
                serde_json::json!({"kind": "terminal", "terminal_id": terminal_id}).serialize(s)
            }
            PaneContent::Other { r#type } => {
                serde_json::json!({"kind": "other", "type": r#type}).serialize(s)
            }
            PaneContent::Unknown(v) => v.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for PaneContent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let kind = v
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| D::Error::custom("pane content needs a string kind"))?;
        match kind {
            "terminal" => {
                let id = v
                    .get("terminal_id")
                    .ok_or_else(|| D::Error::missing_field("terminal_id"))?;
                Ok(PaneContent::Terminal {
                    terminal_id: TerminalId::deserialize(id).map_err(D::Error::custom)?,
                })
            }
            "other" => {
                let t = v
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or_else(|| D::Error::missing_field("type"))?;
                Ok(PaneContent::Other {
                    r#type: t.to_owned(),
                })
            }
            _ => Ok(PaneContent::Unknown(v)),
        }
    }
}

/// A position in a tab's layout that references its content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    pub id: PaneId,
    pub runtime_id: RuntimeId,
    pub workspace_id: WorkspaceId,
    pub tab_id: TabId,
    pub title: Option<String>,
    pub content: PaneContent,
    pub revision: Revision,
    #[serde(flatten)]
    pub extra: Extra,
}

open_enum! {
    pub enum Lifecycle {
        Live => "live",
        Finished => "finished",
    }
}

open_enum! {
    /// How a terminal's agent was identified.
    pub enum IdentifiedBy {
        Backend => "backend",
        SelfReported => "self_reported",
        ProcessProof => "process_proof",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub kind: String,
    pub name: Option<String>,
    pub identified_by: IdentifiedBy,
    #[serde(flatten)]
    pub extra: Extra,
}

open_enum! {
    /// Projection of the source write gate (Yahui commands only).
    pub enum WriteGate {
        Free => "free",
        Command => "command",
        Cleaning => "cleaning",
    }
}

open_enum! {
    pub enum TranscriptState {
        Ready => "ready",
        Locating => "locating",
        Missing => "missing",
        PermissionDenied => "permission_denied",
        Unsupported => "unsupported",
    }
}

open_enum! {
    /// Where a terminal status came from.
    pub enum StatusSource {
        BackendDetected => "backend_detected",
        ProgramReported => "program_reported",
        Derived => "derived",
    }
}

/// Known terminal status words. `state` is an open vocabulary; see [`TerminalStatus::known_state`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownState {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
    /// The word `unknown`, or any word this version does not know.
    Unknown,
}

/// Known reasons for `blocked`. `reason` is an open vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownReason {
    Permission,
    Question,
    Auth,
    /// A word this version does not know.
    Other,
}

/// Terminal status (02.05 "Terminal 的状态"). `state` and `reason` are kept
/// verbatim; helpers map them to known values for display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalStatus {
    pub state: String,
    pub reason: Option<String>,
    pub source: StatusSource,
    pub observed_at: String,
    #[serde(flatten)]
    pub extra: Extra,
}

impl TerminalStatus {
    /// Maps `state` to a known value; unrecognized words display as `Unknown`.
    pub fn known_state(&self) -> KnownState {
        match self.state.as_str() {
            "idle" => KnownState::Idle,
            "working" => KnownState::Working,
            "blocked" => KnownState::Blocked,
            "done" => KnownState::Done,
            "error" => KnownState::Error,
            _ => KnownState::Unknown,
        }
    }

    /// Maps `reason` to a known value, if present.
    pub fn known_reason(&self) -> Option<KnownReason> {
        self.reason.as_deref().map(|r| match r {
            "permission" => KnownReason::Permission,
            "question" => KnownReason::Question,
            "auth" => KnownReason::Auth,
            _ => KnownReason::Other,
        })
    }
}

/// A terminal: an entity that runs a program; may be in no pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Terminal {
    pub id: TerminalId,
    pub runtime_id: RuntimeId,
    pub lifecycle: Lifecycle,
    /// Who started it; may reference a terminal on another machine.
    pub parent_terminal_id: Option<TerminalId>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    /// The name the backend gives the terminal (herdr-core's terminal name);
    /// absent when it gives none. A terminal's label is its title, else this
    /// name, else its agent's name, else the last component of its `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub status: Option<TerminalStatus>,
    pub agent: Option<AgentInfo>,
    pub active_conversation_id: Option<ConversationId>,
    /// Which conversation the terminal's agent process is bound to.
    pub chat_binding: crate::agent::ChatBinding,
    /// The title of the conversation `chat_binding` is bound to (its
    /// session's `info.title`), as the source knows it for every agent
    /// terminal, watched or not. Absent when none is bound, when the
    /// session has no title (yet, or none the source reads without its
    /// whole record), and from an older source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_title: Option<String>,
    pub write_gate: WriteGate,
    pub transcript_state: TranscriptState,
    pub capabilities: Vec<String>,
    /// A process other than the terminal's own (the shell) is in the
    /// foreground; absent when the backend cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<bool>,
    /// An agent Yahui is starting in this terminal, until its session is
    /// bound (03.03 §2.2). Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<crate::agent::TerminalLaunch>,
    /// The user muted this terminal's status alerts (the pane control). It
    /// follows the terminal from pane to pane. Kept by the source, not the
    /// backend. Absent when false. Whether alerts are muted is
    /// [`CatalogState::alerts_muted`](super::CatalogState::alerts_muted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    pub revision: Revision,
    #[serde(flatten)]
    pub extra: Extra,
}
