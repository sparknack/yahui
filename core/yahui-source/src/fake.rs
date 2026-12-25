//! An in-memory backend for tests (`--backend fake`).
//!
//! The world has two sessions:
//! - `main`: herdr-core-like; every management command and option of 02.06
//!   (`*.close:keep`, `pane.split:existing`, `tab.create:existing`,
//!   `terminal.create:unplaced`),
//!   non-terminal panes, unplaced and parent/child terminals, a git repo with
//!   linked worktrees.
//! - `lite`: Herdr-like capabilities (no options, no `terminal.unplace`/`remove`).
//!
//! Every command of 02.06 is implemented with its documented semantics. The
//! world can be changed "externally" (as another client would), go stale,
//! restart with a new epoch keeping native IDs, produce an invalid snapshot,
//! and hold a command in execution. With `--fake-world PATH` it is persisted
//! (atomically, before a change is acknowledged) so it survives a daemon
//! restart, like a real backend that outlives its source.
//!
//! The test-only control channel is the `fake.*` JSON-RPC namespace, served
//! only with `--backend fake` (see [`FakeBackend::control`]).
//!
//! With `--testrun-home DIR` the world is Test Run's instead (one session,
//! one agent terminal a recording plays into; see [`testrun`]).

pub mod testrun;
mod views;
#[cfg(test)]
pub mod app_server;

use crate::backend::{
    AgentInput, Backend, BackendError, BoxFuture, EventSink, LaunchLine, Liveness, NativeSnapshot,
    RuntimeInfo, AGENT_INPUT_CAPABILITY, AGENT_PASTE_CAPABILITY, LAUNCH_CAPABILITIES,
    TERMINAL_VIEW_CAPABILITY,
};
use crate::store::write_atomic;
use crate::view::{ViewHandle, ViewRequest, ViewSender};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};
use tokio::sync::Notify;
pub use testrun::TestRun;
pub use views::FakeViews;
use yahui_protocol::catalog::{
    Axis, Backend as BackendKind, Lifecycle, Pane, PaneContent, PaneLayout, StatusSource, Tab,
    Terminal, TerminalStatus, TranscriptState, Workspace, WorktreeInfo, WriteGate,
};
use yahui_protocol::command::{
    ManagementCommand as M, ManagementResult as R, PaneDestination, PaneDirection, PaneMoved,
    PaneSplitResult, SplitBranch, SplitTerminal, TabCreated, TerminalCreated, TerminalDisposition,
    WorkspaceCreated, WorktreeEntry, WorktreeOpened,
};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};

/// Backend kind reported by the fake.
pub const FAKE_BACKEND: &str = "fake";

/// Every kind and option of 02.06, plus the `worktree.list` read and
/// starting agents (the fake types the command line and shows a program in
/// the terminal's foreground; the test draws the agent's screens).
pub const FULL_CAPS: &[&str] = &[
    "workspace.create",
    "workspace.rename",
    "workspace.move",
    "workspace.close",
    "workspace.close:keep",
    "workspace.close:group",
    "workspace.move:group",
    "workspace.rename:auto",
    "tab.rename:auto",
    "worktree.remove:path",
    "tab.create",
    "tab.create:existing",
    "tab.rename",
    "tab.move",
    "tab.close",
    "tab.close:keep",
    "pane.split",
    "pane.split:existing",
    "pane.close",
    "pane.close:keep",
    "pane.rename",
    "pane.move",
    "pane.move:other_workspace",
    "pane.move:same_tab",
    "pane.move:left_up",
    "pane.swap",
    "pane.swap:cross_tab",
    "layout.set_ratio",
    "terminal.create",
    "terminal.create:unplaced",
    "terminal.end",
    "terminal.remove",
    "terminal.unplace",
    "worktree.create",
    "worktree.open",
    "worktree.remove",
    "worktree.list",
    TERMINAL_VIEW_CAPABILITY,
    AGENT_INPUT_CAPABILITY,
    AGENT_PASTE_CAPABILITY,
    LAUNCH_CAPABILITIES[0],
    LAUNCH_CAPABILITIES[1],
    LAUNCH_CAPABILITIES[2],
];

/// What Herdr supports (02.06 "后端映射"): no options, no unplace/remove;
/// moves beside a pane of the own tab, and left of or above a pane, only
/// composed of several runtime commands (the fake carries them out in one
/// step); swaps within one tab only.
pub const LITE_CAPS: &[&str] = &[
    "workspace.create",
    "workspace.rename",
    "workspace.move",
    "workspace.close",
    "workspace.close:group",
    "workspace.move:group",
    "tab.create",
    "tab.rename",
    "tab.move",
    "tab.close",
    "pane.split",
    "pane.close",
    "pane.rename",
    "pane.move",
    "pane.move:other_workspace",
    "pane.move:composed_left_up",
    "pane.move:composed_same_tab",
    "pane.move:composed_same_tab_left_up",
    "pane.swap",
    "pane.zoom",
    "layout.set_ratio",
    "terminal.create",
    "terminal.end",
    "worktree.create",
    "worktree.open",
    "worktree.remove",
    "worktree.list",
    TERMINAL_VIEW_CAPABILITY,
    AGENT_INPUT_CAPABILITY,
    AGENT_PASTE_CAPABILITY,
    LAUNCH_CAPABILITIES[0],
    LAUNCH_CAPABILITIES[1],
    LAUNCH_CAPABILITIES[2],
];

// ---------------------------------------------------------------------------
// World model (native IDs)

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FakeWorld {
    pub next_id: u64,
    pub sessions: BTreeMap<String, SessionWorld>,
    /// Commands executed on behalf of the source (not external mutations).
    pub exec_log: Vec<ExecEntry>,
    /// What the source typed into terminals (`agent_input`).
    #[serde(default)]
    pub input_log: Vec<InputEntry>,
}

/// One delivery typed into a fake terminal: the bytes a terminal with
/// bracketed paste on would have received (`yahui_agents::input`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputEntry {
    pub session: String,
    pub terminal: String,
    /// `prompt`, `paste` (no submit key), `text` (literal characters, no
    /// paste brackets) or `key`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub key: String,
    /// The bytes, as UTF-8 (escape sequences included).
    pub bytes: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecEntry {
    pub session: String,
    pub epoch: String,
    pub kind: String,
    pub input: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionWorld {
    pub epoch: u64,
    pub stale: bool,
    /// Produce snapshots with a dangling pane → terminal reference.
    pub corrupt: bool,
    pub capabilities: Vec<String>,
    pub workspaces: Vec<FWorkspace>,
    pub terminals: Vec<FTerminal>,
    pub repos: Vec<FRepo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FWorkspace {
    pub id: String,
    /// `None`: automatic name (the folder's base name).
    pub label: Option<String>,
    pub folder: String,
    pub tabs: Vec<FTab>,
    pub active_tab: Option<String>,
    /// Repo key and checkout path, when the folder is a git checkout.
    pub repo: Option<String>,
    pub checkout: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FTab {
    pub id: String,
    pub label: String,
    pub layout: Option<FLayout>,
    /// The zoomed pane (`pane.zoom`, Herdr-like worlds only); shown in the
    /// catalog while it is one of several panes of this tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoomed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FLayout {
    Pane(FPane),
    Split {
        /// `horizontal` (left/right) or `vertical` (top/bottom).
        axis: String,
        ratio: f64,
        first: Box<FLayout>,
        second: Box<FLayout>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FPane {
    pub id: String,
    pub title: Option<String>,
    /// A terminal ID, or `None` for a non-terminal panel of `panel` type.
    pub terminal: Option<String>,
    pub panel: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FTerminal {
    pub id: String,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub argv: Vec<String>,
    pub finished: bool,
    pub parent: Option<String>,
    pub status: Option<FStatus>,
    /// Agent kind (`fake.set_terminal {agent}`), shown as a self-reported agent.
    #[serde(default)]
    pub agent: Option<String>,
    /// The program's pid (`fake.set_terminal {pid}`): the root process of
    /// the terminal's process facts.
    #[serde(default)]
    pub pid: Option<u32>,
    /// The visible screen (`fake.set_screen {text}`); arrow keys move a
    /// dialog's selection mark in it and Enter answers it (see
    /// [`sim_key`]).
    #[serde(default)]
    pub screen: Option<String>,
    /// What the screen shows once its dialog is answered, or once a prompt
    /// is typed (`fake.set_screen {after}`).
    #[serde(default)]
    pub screen_after: Option<String>,
    /// What the screen shows once a key is pressed (`fake.set_screen
    /// {on_key: {key, text}}`: Codex's collapsed question opened by ⇧←), or
    /// a list of them, each taken in turn when its key is pressed
    /// (`on_key: [{key, text}, …]`: a take-back, then the box emptied; the
    /// pages of Codex's queued questions, one per Enter). The first entry
    /// wins over the simulated move ([`sim_key`]) when its key is pressed.
    #[serde(default)]
    pub screen_on_key: Vec<(String, String)>,
    /// What the screen shows once a paste is typed (`fake.set_screen
    /// {on_paste}`: a dialog that opens between a paste and its submit key).
    #[serde(default)]
    pub screen_on_paste: Option<String>,
    /// A session the agent reports through the backend (`fake.set_terminal
    /// {reported: {agent, kind, value}}`, as Herdr's integrations do).
    #[serde(default)]
    pub reported: Option<(String, String, String)>,
    /// A program other than the shell is in the foreground
    /// (`Terminal.busy`): set when an agent is started in it, and by
    /// `fake.set_terminal {busy}` (`null`: the fake cannot tell).
    #[serde(default)]
    pub busy: Option<bool>,
    /// The processes of the terminal's foreground, as Herdr's
    /// `pane.process_info` lists them (`fake.set_terminal {foreground:
    /// [{pid, name, argv0?}]}`); `None`: none listed (as herdr-core without
    /// a foreground).
    #[serde(default)]
    pub foreground: Option<Vec<FProc>>,
}

/// One foreground process of a fake terminal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FProc {
    pub pid: u32,
    pub name: String,
    #[serde(default)]
    pub argv0: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FStatus {
    pub state: String,
    pub reason: Option<String>,
    pub observed_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FRepo {
    pub key: String,
    pub name: String,
    /// The main checkout.
    pub root: String,
    pub checkouts: Vec<FCheckout>,
    /// The `origin` URL its workspaces report (already without credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FCheckout {
    pub path: String,
    pub branch: Option<String>,
    pub dirty: bool,
}

// ---------------------------------------------------------------------------
// Layout helpers

impl FLayout {
    fn leaves<'a>(&'a self, out: &mut Vec<&'a FPane>) {
        match self {
            FLayout::Pane(p) => out.push(p),
            FLayout::Split { first, second, .. } => {
                first.leaves(out);
                second.leaves(out);
            }
        }
    }
    fn leaves_mut<'a>(&'a mut self, out: &mut Vec<&'a mut FPane>) {
        match self {
            FLayout::Pane(p) => out.push(p),
            FLayout::Split { first, second, .. } => {
                first.leaves_mut(out);
                second.leaves_mut(out);
            }
        }
    }
    fn to_protocol(&self) -> PaneLayout {
        match self {
            FLayout::Pane(p) => PaneLayout::leaf(p.id.as_str()),
            FLayout::Split {
                axis,
                ratio,
                first,
                second,
            } => PaneLayout::split(
                Axis::from(axis.as_str()),
                *ratio,
                first.to_protocol(),
                second.to_protocol(),
            ),
        }
    }
}

fn leaves(l: &Option<FLayout>) -> Vec<&FPane> {
    let mut v = Vec::new();
    if let Some(l) = l {
        l.leaves(&mut v);
    }
    v
}

/// Removes leaf `pane` from a layout; its sibling takes the parent's place.
fn take_leaf(layout: Option<FLayout>, pane: &str) -> (Option<FLayout>, Option<FPane>) {
    match layout {
        None => (None, None),
        Some(FLayout::Pane(p)) => {
            if p.id == pane {
                (None, Some(p))
            } else {
                (Some(FLayout::Pane(p)), None)
            }
        }
        Some(FLayout::Split {
            axis,
            ratio,
            first,
            second,
        }) => {
            let (f, got) = take_leaf(Some(*first), pane);
            if got.is_some() {
                let rest = match f {
                    None => *second,
                    Some(f) => FLayout::Split {
                        axis,
                        ratio,
                        first: Box::new(f),
                        second,
                    },
                };
                return (Some(rest), got);
            }
            let f = f.expect("a subtree without the leaf is unchanged");
            let (s, got) = take_leaf(Some(*second), pane);
            let rest = match s {
                None => f,
                Some(s) => FLayout::Split {
                    axis,
                    ratio,
                    first: Box::new(f),
                    second: Box::new(s),
                },
            };
            (Some(rest), got)
        }
    }
}

/// The split of `old` and `new` along `axis`, `new` first when `before`.
fn pair(axis: &str, ratio: f64, old: FLayout, new: FPane, before: bool) -> FLayout {
    let new = FLayout::Pane(new);
    let (first, second) = if before { (new, old) } else { (old, new) };
    FLayout::Split {
        axis: axis.to_owned(),
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// Splits leaf `target`, putting `new` second (first when `before`).
/// Returns false if `target` is absent.
fn insert_beside(
    l: &mut FLayout,
    target: &str,
    new: &mut Option<FPane>,
    axis: &str,
    ratio: f64,
    before: bool,
) -> bool {
    match l {
        FLayout::Pane(p) if p.id == target => {
            let old = std::mem::replace(
                l,
                FLayout::Pane(FPane {
                    id: String::new(),
                    title: None,
                    terminal: None,
                    panel: None,
                }),
            );
            *l = pair(axis, ratio, old, new.take().expect("inserted once"), before);
            true
        }
        FLayout::Pane(_) => false,
        FLayout::Split { first, second, .. } => {
            insert_beside(first, target, new, axis, ratio, before)
                || insert_beside(second, target, new, axis, ratio, before)
        }
    }
}

/// Adds `new` to a tab: as the root of an empty tab, else split off the
/// root (first when `before`).
fn insert_root(layout: &mut Option<FLayout>, new: FPane, axis: &str, before: bool) {
    *layout = Some(match layout.take() {
        None => FLayout::Pane(new),
        Some(l) => pair(axis, 0.5, l, new, before),
    });
}

/// `pane.split` puts the new pane right of or below its pane only.
fn split_axis(d: &PaneDirection) -> Result<&'static str, ApiError> {
    match d {
        PaneDirection::Right => Ok("horizontal"),
        PaneDirection::Down => Ok("vertical"),
        PaneDirection::Left | PaneDirection::Up => {
            Err(invalid(format!("pane.split takes right or down, not {d}")))
        }
        PaneDirection::Unknown(w) => Err(invalid(format!("unknown direction {w:?}"))),
    }
}

/// `pane.move`: the axis, and whether the moved pane comes first (left of
/// or above the pane it is moved beside).
fn move_side(d: &PaneDirection) -> Result<(&'static str, bool), ApiError> {
    match d {
        PaneDirection::Right => Ok(("horizontal", false)),
        PaneDirection::Down => Ok(("vertical", false)),
        PaneDirection::Left => Ok(("horizontal", true)),
        PaneDirection::Up => Ok(("vertical", true)),
        PaneDirection::Unknown(w) => Err(invalid(format!("unknown direction {w:?}"))),
    }
}

fn not_supported(msg: impl Into<String>) -> ApiError {
    ApiError::new(ApiErrorCode::CommandNotSupported, msg, Retry::Never)
}

fn basename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

// ---------------------------------------------------------------------------
// Errors

fn invalid(msg: impl Into<String>) -> ApiError {
    ApiError::new(
        ApiErrorCode::Unknown("invalid_input".into()),
        msg,
        Retry::UserAction,
    )
}

fn gone(what: &str, id: &str) -> ApiError {
    ApiError::new(
        ApiErrorCode::TargetStale,
        format!("no {what} {id}"),
        Retry::AfterResync,
    )
}

// ---------------------------------------------------------------------------
// Commands

pub(crate) struct Ids<'a>(&'a mut u64);

impl Ids<'_> {
    fn next(&mut self, prefix: &str) -> String {
        *self.0 += 1;
        format!("{prefix}-{}", self.0)
    }
}

impl SessionWorld {
    fn ws_idx(&self, id: &str) -> Result<usize, ApiError> {
        self.workspaces
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| gone("workspace", id))
    }

    fn tab_pos(&self, id: &str) -> Result<(usize, usize), ApiError> {
        for (wi, w) in self.workspaces.iter().enumerate() {
            if let Some(ti) = w.tabs.iter().position(|t| t.id == id) {
                return Ok((wi, ti));
            }
        }
        Err(gone("tab", id))
    }

    fn pane_pos(&self, id: &str) -> Result<(usize, usize), ApiError> {
        for (wi, w) in self.workspaces.iter().enumerate() {
            for (ti, t) in w.tabs.iter().enumerate() {
                if leaves(&t.layout).iter().any(|p| p.id == id) {
                    return Ok((wi, ti));
                }
            }
        }
        Err(gone("pane", id))
    }

    fn term_idx(&self, id: &str) -> Result<usize, ApiError> {
        self.terminals
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| gone("terminal", id))
    }

    fn is_placed(&self, term: &str) -> bool {
        self.workspaces.iter().any(|w| {
            w.tabs.iter().any(|t| {
                leaves(&t.layout)
                    .iter()
                    .any(|p| p.terminal.as_deref() == Some(term))
            })
        })
    }

    fn finish(&mut self, term: &str) {
        if let Some(t) = self.terminals.iter_mut().find(|t| t.id == term) {
            t.finished = true;
        }
        // The reconcile: a pane whose terminal ended is removed.
        self.remove_panes_of(term);
    }

    fn remove_panes_of(&mut self, term: &str) {
        for w in &mut self.workspaces {
            for t in &mut w.tabs {
                let ids: Vec<String> = leaves(&t.layout)
                    .iter()
                    .filter(|p| p.terminal.as_deref() == Some(term))
                    .map(|p| p.id.clone())
                    .collect();
                for id in ids {
                    t.layout = take_leaf(t.layout.take(), &id).0;
                }
            }
        }
    }

    fn dispose(&mut self, terms: Vec<String>, disp: &TerminalDisposition) -> Result<(), ApiError> {
        match disp {
            TerminalDisposition::End => {
                for t in terms {
                    self.finish(&t);
                }
                Ok(())
            }
            // Kept terminals stay live; they are now unplaced (or under their parent).
            TerminalDisposition::Keep => Ok(()),
            TerminalDisposition::Unknown(w) => Err(invalid(format!("unknown disposition {w:?}"))),
        }
    }

    fn new_terminal(
        &mut self,
        ids: &mut Ids,
        cwd: Option<String>,
        argv: Option<Vec<String>>,
        title: Option<String>,
    ) -> String {
        let id = ids.next("term");
        self.terminals.push(FTerminal {
            id: id.clone(),
            cwd,
            title,
            argv: argv.unwrap_or_else(|| vec!["sh".into()]),
            finished: false,
            parent: None,
            status: None,
            agent: None,
            pid: None,
            screen: None,
            screen_after: None,
            screen_on_key: Vec::new(),
            screen_on_paste: None,
            reported: None,
            busy: None,
            foreground: None,
        });
        id
    }

    fn pane_for(ids: &mut Ids, term: &str) -> FPane {
        FPane {
            id: ids.next("pane"),
            title: None,
            terminal: Some(term.to_owned()),
            panel: None,
        }
    }

    /// A new tab with one pane and a new terminal in `folder`.
    fn new_tab(
        &mut self,
        ids: &mut Ids,
        wi: usize,
        label: Option<String>,
        folder: String,
    ) -> (String, String, String) {
        let term = self.new_terminal(ids, Some(folder), None, None);
        self.tab_with(ids, wi, label, term)
    }

    /// A new tab at the end of workspace `wi` showing terminal `term`.
    fn tab_with(
        &mut self,
        ids: &mut Ids,
        wi: usize,
        label: Option<String>,
        term: String,
    ) -> (String, String, String) {
        let pane = Self::pane_for(ids, &term);
        let pane_id = pane.id.clone();
        let w = &mut self.workspaces[wi];
        let tab_id = ids.next("tab");
        let label = label.unwrap_or_else(|| (w.tabs.len() + 1).to_string());
        w.tabs.push(FTab {
            zoomed: None,
            id: tab_id.clone(),
            label,
            layout: Some(FLayout::Pane(pane)),
        });
        if w.active_tab.is_none() {
            w.active_tab = Some(tab_id.clone());
        }
        (tab_id, pane_id, term)
    }

    fn new_workspace(
        &mut self,
        ids: &mut Ids,
        folder: &str,
        label: Option<String>,
        repo: Option<(String, String, Option<String>)>,
    ) -> WorkspaceCreated {
        let id = ids.next("ws");
        let (repo, checkout, branch) = match repo {
            Some((k, c, b)) => (Some(k), Some(c), b),
            None => (None, None, None),
        };
        self.workspaces.push(FWorkspace {
            id: id.clone(),
            label,
            folder: folder.to_owned(),
            tabs: Vec::new(),
            active_tab: None,
            repo,
            checkout,
            branch,
        });
        let wi = self.workspaces.len() - 1;
        let (tab, pane, term) = self.new_tab(ids, wi, None, folder.to_owned());
        WorkspaceCreated {
            workspace_id: id.into(),
            tab_id: tab.into(),
            pane_id: pane.into(),
            terminal_id: term.into(),
        }
    }

    fn fix_active(w: &mut FWorkspace) {
        if !w
            .active_tab
            .as_ref()
            .is_some_and(|a| w.tabs.iter().any(|t| &t.id == a))
        {
            w.active_tab = w.tabs.first().map(|t| t.id.clone());
        }
    }

    fn close_workspace(&mut self, wi: usize, disp: &TerminalDisposition) -> Result<(), ApiError> {
        let w = self.workspaces.remove(wi);
        let terms = w
            .tabs
            .iter()
            .flat_map(|t| {
                leaves(&t.layout)
                    .into_iter()
                    .filter_map(|p| p.terminal.clone())
            })
            .collect();
        self.dispose(terms, disp)
    }

    /// Herdr-like sessions (no `terminal.unplace`) close a group parent's
    /// members with it, as Herdr does.
    fn closes_groups(&self) -> bool {
        !self.capabilities.iter().any(|c| c == "terminal.unplace")
    }

    /// The group `ws` leads: parent first, then its members (native IDs).
    fn group_block(&self, ws: &str) -> Option<Vec<String>> {
        let rendered = self.render().workspaces;
        crate::worktrees::group_block(&rendered, ws)
            .map(|v| v.into_iter().map(|w| w.as_str().to_owned()).collect())
    }

    fn repo_of(&self, wi: usize) -> Result<usize, ApiError> {
        let key = self.workspaces[wi]
            .repo
            .as_ref()
            .ok_or_else(|| invalid("workspace is not in a git checkout"))?;
        self.repos
            .iter()
            .position(|r| &r.key == key)
            .ok_or_else(|| invalid("repository is gone"))
    }

    fn open_checkout(
        &mut self,
        ids: &mut Ids,
        ri: usize,
        ci: usize,
        label: Option<String>,
    ) -> WorkspaceCreated {
        let r = &self.repos[ri];
        let c = &r.checkouts[ci];
        let info = (r.key.clone(), c.path.clone(), c.branch.clone());
        let path = c.path.clone();
        self.new_workspace(ids, &path, label, Some(info))
    }

    /// Applies one management command. On error the caller discards the copy.
    pub(crate) fn apply(&mut self, ids: &mut Ids, cmd: &M) -> Result<R, ApiError> {
        match cmd {
            M::WorkspaceCreate(c) => Ok(R::WorkspaceCreated(self.new_workspace(
                ids,
                &c.folder,
                c.label.clone().filter(|l| !l.is_empty()),
                None,
            ))),
            M::WorkspaceRename(c) => {
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                self.workspaces[wi].label = (!c.label.is_empty()).then(|| c.label.clone());
                Ok(R::Empty)
            }
            M::WorkspaceMove(c) => {
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                if c.before_workspace_id.as_ref() == Some(&c.workspace_id) {
                    return Ok(R::Empty);
                }
                if let Some(b) = &c.before_workspace_id {
                    self.ws_idx(b.as_str())?;
                }
                let block = match c.group {
                    Some(true) => self.group_block(c.workspace_id.as_str()),
                    _ => None,
                };
                let ids = block.unwrap_or_else(|| vec![c.workspace_id.as_str().to_owned()]);
                if c
                    .before_workspace_id
                    .as_ref()
                    .is_some_and(|b| ids.iter().any(|i| i == b.as_str()))
                {
                    return Err(invalid("before_workspace_id is a member of the moved group"));
                }
                let _ = wi;
                let mut moved = Vec::new();
                for id in &ids {
                    let i = self.ws_idx(id)?;
                    moved.push(self.workspaces.remove(i));
                }
                let at = match &c.before_workspace_id {
                    Some(b) => self.ws_idx(b.as_str())?,
                    None => self.workspaces.len(),
                };
                for (k, w) in moved.into_iter().enumerate() {
                    self.workspaces.insert(at + k, w);
                }
                Ok(R::Empty)
            }
            M::WorkspaceClose(c) => {
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                let block = self.group_block(c.workspace_id.as_str());
                let whole = match (c.group, &block) {
                    (_, None) => false,
                    (Some(g), Some(_)) => g,
                    (None, Some(_)) => self.closes_groups(),
                };
                if block.is_some() && !whole && self.closes_groups() {
                    return Err(ApiError::new(
                        ApiErrorCode::GroupCloseRequired,
                        "this backend closes a worktree group's main workspace only with its linked worktrees",
                        Retry::Never,
                    ));
                }
                match block.filter(|_| whole) {
                    Some(ids) => {
                        for id in ids {
                            let i = self.ws_idx(&id)?;
                            self.close_workspace(i, &c.terminals)?;
                        }
                    }
                    None => self.close_workspace(wi, &c.terminals)?,
                }
                Ok(R::Empty)
            }
            M::TabCreate(c) => {
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                let (tab, pane, term) = match &c.terminal_id {
                    Some(t) => {
                        let i = self.term_idx(t.as_str())?;
                        if self.terminals[i].finished {
                            return Err(invalid("terminal has finished"));
                        }
                        if self.is_placed(t.as_str()) {
                            return Err(invalid("terminal is already placed in a pane"));
                        }
                        self.tab_with(ids, wi, c.label.clone(), t.as_str().to_owned())
                    }
                    None => {
                        let folder = c
                            .folder
                            .clone()
                            .unwrap_or_else(|| self.workspaces[wi].folder.clone());
                        self.new_tab(ids, wi, c.label.clone(), folder)
                    }
                };
                Ok(R::TabCreated(TabCreated {
                    tab_id: tab.into(),
                    pane_id: pane.into(),
                    terminal_id: term.into(),
                }))
            }
            M::TabRename(c) => {
                let (wi, ti) = self.tab_pos(c.tab_id.as_str())?;
                self.workspaces[wi].tabs[ti].label = c.label.clone();
                Ok(R::Empty)
            }
            M::TabMove(c) => {
                let (wi, ti) = self.tab_pos(c.tab_id.as_str())?;
                if c.before_tab_id.as_ref() == Some(&c.tab_id) {
                    return Ok(R::Empty);
                }
                if let Some(b) = &c.before_tab_id {
                    let (bw, _) = self.tab_pos(b.as_str())?;
                    if bw != wi {
                        return Err(invalid("tab.move cannot move a tab to another workspace"));
                    }
                }
                let w = &mut self.workspaces[wi];
                let t = w.tabs.remove(ti);
                let at = match &c.before_tab_id {
                    Some(b) => w
                        .tabs
                        .iter()
                        .position(|t| t.id == b.as_str())
                        .expect("checked"),
                    None => w.tabs.len(),
                };
                w.tabs.insert(at, t);
                Ok(R::Empty)
            }
            M::TabClose(c) => {
                let (wi, ti) = self.tab_pos(c.tab_id.as_str())?;
                let t = self.workspaces[wi].tabs.remove(ti);
                Self::fix_active(&mut self.workspaces[wi]);
                let terms = leaves(&t.layout)
                    .into_iter()
                    .filter_map(|p| p.terminal.clone())
                    .collect();
                self.dispose(terms, &c.terminals)?;
                Ok(R::Empty)
            }
            M::PaneSplit(c) => {
                let (wi, ti) = self.pane_pos(c.pane_id.as_str())?;
                let axis = split_axis(&c.direction)?;
                let ratio = c.ratio.unwrap_or(0.5);
                if !(ratio > 0.0 && ratio < 1.0) {
                    return Err(invalid("ratio must be in (0, 1)"));
                }
                let term = match &c.terminal {
                    SplitTerminal::Existing { terminal_id } => {
                        let i = self.term_idx(terminal_id.as_str())?;
                        if self.terminals[i].finished {
                            return Err(invalid("terminal has finished"));
                        }
                        if self.is_placed(terminal_id.as_str()) {
                            return Err(invalid("terminal is already placed in a pane"));
                        }
                        terminal_id.as_str().to_owned()
                    }
                    SplitTerminal::New { folder, argv } => {
                        let cwd = folder.clone().or_else(|| {
                            let src = leaves(&self.workspaces[wi].tabs[ti].layout)
                                .into_iter()
                                .find(|p| p.id == c.pane_id.as_str())
                                .and_then(|p| p.terminal.clone());
                            src.and_then(|t| {
                                self.terminals
                                    .iter()
                                    .find(|x| x.id == t)
                                    .and_then(|x| x.cwd.clone())
                            })
                        });
                        self.new_terminal(ids, cwd, argv.clone(), None)
                    }
                };
                let mut pane = Some(Self::pane_for(ids, &term));
                let pane_id = pane.as_ref().unwrap().id.clone();
                let layout = self.workspaces[wi].tabs[ti]
                    .layout
                    .as_mut()
                    .expect("pane_pos found a leaf");
                insert_beside(layout, c.pane_id.as_str(), &mut pane, axis, ratio, false);
                Ok(R::PaneSplit(PaneSplitResult {
                    pane_id: pane_id.into(),
                    terminal_id: term.into(),
                }))
            }
            M::PaneClose(c) => {
                let (wi, ti) = self.pane_pos(c.pane_id.as_str())?;
                let t = &mut self.workspaces[wi].tabs[ti];
                let (rest, p) = take_leaf(t.layout.take(), c.pane_id.as_str());
                t.layout = rest;
                let terms = p.and_then(|p| p.terminal).into_iter().collect();
                self.dispose(terms, &c.terminal)?;
                Ok(R::Empty)
            }
            M::PaneRename(c) => {
                let (wi, ti) = self.pane_pos(c.pane_id.as_str())?;
                let mut ls = Vec::new();
                if let Some(l) = self.workspaces[wi].tabs[ti].layout.as_mut() {
                    l.leaves_mut(&mut ls);
                }
                for p in ls {
                    if p.id == c.pane_id.as_str() {
                        p.title = (!c.title.is_empty()).then(|| c.title.clone());
                    }
                }
                Ok(R::Empty)
            }
            M::PaneMove(c) => self.pane_move(ids, c),
            M::PaneZoom(c) => {
                let (wi, ti) = self.pane_pos(c.pane_id.as_str())?;
                let tab = &mut self.workspaces[wi].tabs[ti];
                if leaves(&tab.layout).len() < 2 {
                    return Err(ApiError::new(
                        ApiErrorCode::LayoutConflict,
                        "a tab with one pane is not zoomed",
                        Retry::AfterResync,
                    ));
                }
                tab.zoomed = c.zoomed.then(|| c.pane_id.as_str().to_owned());
                Ok(R::Empty)
            }
            M::PaneSwap(c) => {
                let a = c.pane_id.as_str();
                let b = c.with_pane_id.as_str();
                let at_a = self.pane_pos(a)?;
                let at_b = self.pane_pos(b)?;
                if a == b {
                    return Ok(R::Empty);
                }
                if at_a != at_b && !self.has("pane.swap:cross_tab") {
                    return Err(not_supported(
                        "this runtime swaps panes only within one tab (cross_tab)",
                    ));
                }
                let find = |w: &SessionWorld, id: &str| -> FPane {
                    w.workspaces
                        .iter()
                        .flat_map(|w| w.tabs.iter())
                        .flat_map(|t| leaves(&t.layout).into_iter().cloned().collect::<Vec<_>>())
                        .find(|p| p.id == id)
                        .expect("checked")
                };
                let (pa, pb) = (find(self, a), find(self, b));
                for w in &mut self.workspaces {
                    for t in &mut w.tabs {
                        let mut ls = Vec::new();
                        if let Some(l) = t.layout.as_mut() {
                            l.leaves_mut(&mut ls);
                        }
                        for p in ls {
                            if p.id == a {
                                *p = pb.clone();
                            } else if p.id == b {
                                *p = pa.clone();
                            }
                        }
                    }
                }
                Ok(R::Empty)
            }
            M::LayoutSetRatio(c) => {
                let (wi, ti) = self.tab_pos(c.tab_id.as_str())?;
                if !(c.ratio > 0.0 && c.ratio < 1.0) {
                    return Err(invalid("ratio must be in (0, 1)"));
                }
                let mut node = self.workspaces[wi].tabs[ti]
                    .layout
                    .as_mut()
                    .ok_or_else(|| invalid("tab is empty"))?;
                for step in &c.path {
                    node = match (node, step) {
                        (FLayout::Split { first, .. }, SplitBranch::First) => first,
                        (FLayout::Split { second, .. }, SplitBranch::Second) => second,
                        _ => return Err(invalid("path does not lead to a split")),
                    };
                }
                match node {
                    FLayout::Split { ratio, .. } => {
                        *ratio = c.ratio;
                        Ok(R::Empty)
                    }
                    FLayout::Pane(_) => Err(invalid("path does not lead to a split")),
                }
            }
            M::TerminalCreate(c) => {
                let placement = match &c.placement {
                    Some(pl) => {
                        let wi = self.ws_idx(pl.workspace_id.as_str())?;
                        let ti = match &pl.tab_id {
                            Some(t) => {
                                let (tw, ti) = self.tab_pos(t.as_str())?;
                                if tw != wi {
                                    return Err(invalid("tab is not in that workspace"));
                                }
                                Some(ti)
                            }
                            None => None,
                        };
                        Some((wi, ti))
                    }
                    None => None,
                };
                let term = self.new_terminal(ids, c.folder.clone(), c.argv.clone(), c.name.clone());
                match placement {
                    None => {}
                    Some((wi, Some(ti))) => {
                        let pane = Self::pane_for(ids, &term);
                        insert_root(
                            &mut self.workspaces[wi].tabs[ti].layout,
                            pane,
                            "horizontal",
                            false,
                        );
                    }
                    Some((wi, None)) => {
                        let pane = Self::pane_for(ids, &term);
                        let w = &mut self.workspaces[wi];
                        let label = (w.tabs.len() + 1).to_string();
                        w.tabs.push(FTab {
                            zoomed: None,
                            id: ids.next("tab"),
                            label,
                            layout: Some(FLayout::Pane(pane)),
                        });
                        Self::fix_active(w);
                    }
                }
                Ok(R::TerminalCreated(TerminalCreated {
                    terminal_id: term.into(),
                }))
            }
            M::TerminalEnd(c) => {
                self.term_idx(c.terminal_id.as_str())?;
                self.finish(c.terminal_id.as_str());
                Ok(R::Empty)
            }
            M::TerminalRemove(c) => {
                let i = self.term_idx(c.terminal_id.as_str())?;
                if !self.terminals[i].finished {
                    return Err(invalid("only a finished terminal can be removed"));
                }
                self.terminals.remove(i);
                Ok(R::Empty)
            }
            M::TerminalUnplace(c) => {
                self.term_idx(c.terminal_id.as_str())?;
                self.remove_panes_of(c.terminal_id.as_str());
                Ok(R::Empty)
            }
            M::WorktreeCreate(c) => {
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                let ri = self.repo_of(wi)?;
                let repo = &self.repos[ri];
                if repo
                    .checkouts
                    .iter()
                    .any(|k| k.branch.as_deref() == Some(c.branch.as_str()))
                {
                    return Err(ApiError::new(
                        ApiErrorCode::NameTaken,
                        format!("branch {} is already checked out", c.branch),
                        Retry::UserAction,
                    ));
                }
                let path = c
                    .path
                    .clone()
                    .unwrap_or_else(|| format!("{}-wt/{}", repo.root, c.branch));
                if repo.checkouts.iter().any(|k| k.path == path) {
                    return Err(ApiError::new(
                        ApiErrorCode::NameTaken,
                        format!("{path} already exists"),
                        Retry::UserAction,
                    ));
                }
                self.repos[ri].checkouts.push(FCheckout {
                    path,
                    branch: Some(c.branch.clone()),
                    dirty: false,
                });
                let ci = self.repos[ri].checkouts.len() - 1;
                Ok(R::WorktreeCreated(self.open_checkout(
                    ids,
                    ri,
                    ci,
                    c.label.clone(),
                )))
            }
            M::WorktreeOpen(c) => {
                if !c.is_valid() {
                    return Err(invalid("give exactly one of path or branch"));
                }
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                let ri = self.repo_of(wi)?;
                let ci = self.repos[ri]
                    .checkouts
                    .iter()
                    .position(|k| match (&c.path, &c.branch) {
                        (Some(p), _) => &k.path == p,
                        (_, Some(b)) => k.branch.as_ref() == Some(b),
                        _ => false,
                    })
                    .ok_or_else(|| invalid("no such worktree"))?;
                let path = self.repos[ri].checkouts[ci].path.clone();
                if let Some(w) = self
                    .workspaces
                    .iter()
                    .find(|w| w.checkout.as_deref() == Some(path.as_str()))
                {
                    return Ok(R::WorktreeOpened(WorktreeOpened {
                        workspace_id: w.id.clone().into(),
                        already_open: true,
                    }));
                }
                let created = self.open_checkout(ids, ri, ci, None);
                Ok(R::WorktreeOpened(WorktreeOpened {
                    workspace_id: created.workspace_id,
                    already_open: false,
                }))
            }
            M::WorktreeRemove(c) => {
                let wi = self.ws_idx(c.workspace_id.as_str())?;
                let ri = self.repo_of(wi)?;
                let checkout = match &c.path {
                    Some(p) => p.trim_end_matches('/').to_owned(),
                    None => self.workspaces[wi].checkout.clone().unwrap_or_default(),
                };
                if checkout == self.repos[ri].root {
                    return Err(invalid("the main checkout is not a linked worktree"));
                }
                let ci = self.repos[ri]
                    .checkouts
                    .iter()
                    .position(|k| k.path == checkout)
                    .ok_or_else(|| invalid("no such worktree"))?;
                if self.repos[ri].checkouts[ci].dirty && !c.force {
                    return Err(ApiError::new(
                        ApiErrorCode::WorktreeDirty,
                        format!("{checkout} has uncommitted changes"),
                        Retry::UserAction,
                    ));
                }
                // The workspace showing the checkout, if any, closes with it.
                if let Some(si) = self
                    .workspaces
                    .iter()
                    .position(|w| w.checkout.as_deref() == Some(checkout.as_str()))
                {
                    self.close_workspace(si, &TerminalDisposition::End)?;
                }
                self.repos[ri].checkouts.remove(ci);
                Ok(R::Empty)
            }
            // The source runs these itself: `Backend::launch_agent` types the
            // command line, answers and messages are agent input.
            M::AgentLaunch(_) | M::LaunchAnswer(_) | M::LaunchSend(_) => Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                "agent launches are run by the source, not executed as commands",
                Retry::Never,
            )),
            // The source keeps mutes and seen marks in its own state store.
            M::TabMute(_) | M::TerminalMute(_) | M::TerminalSeen(_) => Err(ApiError::new(
                ApiErrorCode::CommandNotSupported,
                "mutes and seen marks are kept by the source, not executed as commands",
                Retry::Never,
            )),
        }
    }

    fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    /// Refuses a move from workspace `from` into another one (`to`) without
    /// `pane.move:other_workspace`, as the real backends would.
    fn check_workspace(&self, from: usize, to: usize) -> Result<(), ApiError> {
        if from == to || self.has("pane.move:other_workspace") {
            return Ok(());
        }
        Err(not_supported(
            "this runtime cannot move a pane into another workspace (other_workspace)",
        ))
    }

    /// Refuses a move into a tab the capability list does not cover, as the
    /// real backends do. A composed entry covers a move beside a pane; the
    /// fake carries it out in one step.
    fn check_move(&self, same_tab: bool, left_up: bool, beside: bool) -> Result<(), ApiError> {
        let direct_left_up = self.has("pane.move:left_up");
        let ok = match (same_tab, left_up) {
            (false, false) => true,
            (false, true) => direct_left_up || (beside && self.has("pane.move:composed_left_up")),
            (true, false) => {
                self.has("pane.move:same_tab")
                    || (beside && self.has("pane.move:composed_same_tab"))
            }
            (true, true) => {
                (self.has("pane.move:same_tab") && direct_left_up)
                    || (beside && self.has("pane.move:composed_same_tab_left_up"))
            }
        };
        match (ok, same_tab) {
            (true, _) => Ok(()),
            (false, true) => Err(not_supported(
                "this runtime cannot move a pane within its own tab (same_tab)",
            )),
            (false, false) => Err(not_supported(
                "this runtime places a moved pane only right of or below another",
            )),
        }
    }

    fn pane_move(
        &mut self,
        ids: &mut Ids,
        c: &yahui_protocol::command::PaneMove,
    ) -> Result<R, ApiError> {
        let id = c.pane_id.as_str();
        let (swi, sti) = self.pane_pos(id)?;
        // Validate the destination before changing anything.
        enum Dest {
            Tab(Option<String>, &'static str, bool),
            NewTab(usize),
            NewWorkspace,
        }
        let dest = match &c.destination {
            PaneDestination::Tab {
                tab_id,
                beside_pane_id,
                direction,
            } => {
                let (dwi, _) = self.tab_pos(tab_id.as_str())?;
                self.check_workspace(swi, dwi)?;
                if let Some(b) = beside_pane_id {
                    if b.as_str() == id {
                        return Err(invalid("cannot move a pane beside itself"));
                    }
                    let (bw, bt) = self.pane_pos(b.as_str())?;
                    if self.workspaces[bw].tabs[bt].id != tab_id.as_str() {
                        return Err(invalid("beside_pane_id is not in the destination tab"));
                    }
                }
                let (axis, before) = match direction {
                    Some(d) => move_side(d)?,
                    None => ("horizontal", false),
                };
                let same_tab = self.workspaces[swi].tabs[sti].id == tab_id.as_str();
                self.check_move(same_tab, before, beside_pane_id.is_some())?;
                Dest::Tab(
                    beside_pane_id.as_ref().map(|b| b.as_str().to_owned()),
                    axis,
                    before,
                )
            }
            PaneDestination::NewTab { new_tab_in } => {
                let dwi = self.ws_idx(new_tab_in.as_str())?;
                self.check_workspace(swi, dwi)?;
                Dest::NewTab(dwi)
            }
            PaneDestination::NewWorkspace { new_workspace } => {
                if !new_workspace {
                    return Err(invalid("new_workspace must be true"));
                }
                Dest::NewWorkspace
            }
        };
        let src_ws = self.workspaces[swi].id.clone();
        let t = &mut self.workspaces[swi].tabs[sti];
        let (rest, pane) = take_leaf(t.layout.take(), id);
        t.layout = rest;
        let mut pane = pane.expect("pane_pos found it");
        // Like Herdr: a pane moved to another workspace gets a new ID; its
        // terminal keeps its identity.
        let mut renumber = |pane: &mut FPane, dest_ws: &str| {
            if dest_ws != src_ws {
                pane.id = ids.next("pane");
            }
        };
        match dest {
            Dest::Tab(beside, axis, before) => {
                let PaneDestination::Tab { tab_id, .. } = &c.destination else {
                    unreachable!()
                };
                let (dwi, dti) = self.tab_pos(tab_id.as_str())?;
                renumber(&mut pane, &self.workspaces[dwi].id.clone());
                let new_id = pane.id.clone();
                let layout = &mut self.workspaces[dwi].tabs[dti].layout;
                match (beside, layout.as_mut()) {
                    (Some(b), Some(l)) => {
                        let mut p = Some(pane);
                        if !insert_beside(l, &b, &mut p, axis, 0.5, before) {
                            return Err(invalid("beside_pane_id is not in the destination tab"));
                        }
                    }
                    _ => insert_root(layout, pane, axis, before),
                }
                Ok(R::PaneMoved(PaneMoved {
                    pane_id: new_id.into(),
                }))
            }
            Dest::NewTab(dwi) => {
                renumber(&mut pane, &self.workspaces[dwi].id.clone());
                let new_id = pane.id.clone();
                let w = &mut self.workspaces[dwi];
                let label = (w.tabs.len() + 1).to_string();
                w.tabs.push(FTab {
                    zoomed: None,
                    id: ids.next("tab"),
                    label,
                    layout: Some(FLayout::Pane(pane)),
                });
                Self::fix_active(w);
                Ok(R::PaneMoved(PaneMoved {
                    pane_id: new_id.into(),
                }))
            }
            Dest::NewWorkspace => {
                let folder = pane
                    .terminal
                    .as_ref()
                    .and_then(|t| self.terminals.iter().find(|x| &x.id == t))
                    .and_then(|t| t.cwd.clone())
                    .unwrap_or_else(|| self.workspaces[swi].folder.clone());
                pane.id = ids.next("pane");
                let new_id = pane.id.clone();
                let ws = ids.next("ws");
                let tab = ids.next("tab");
                self.workspaces.push(FWorkspace {
                    id: ws,
                    label: None,
                    folder,
                    tabs: vec![FTab {
                        zoomed: None,
                        id: tab.clone(),
                        label: "1".into(),
                        layout: Some(FLayout::Pane(pane)),
                    }],
                    active_tab: Some(tab),
                    repo: None,
                    checkout: None,
                    branch: None,
                });
                Ok(R::PaneMoved(PaneMoved {
                    pane_id: new_id.into(),
                }))
            }
        }
    }

    fn worktree_list(&self, ws: &str) -> Result<Vec<WorktreeEntry>, ApiError> {
        let wi = self.ws_idx(ws)?;
        let ri = self.repo_of(wi)?;
        Ok(self.repos[ri]
            .checkouts
            .iter()
            .map(|k| WorktreeEntry {
                path: k.path.clone(),
                branch: k.branch.clone(),
                workspace_id: self
                    .workspaces
                    .iter()
                    .find(|w| w.checkout.as_deref() == Some(k.path.as_str()))
                    .map(|w| w.id.clone().into()),
                is_main: k.path == self.repos[ri].root,
                is_linked: k.path != self.repos[ri].root,
                detached: k.branch.is_none(),
                // The fake knows its dirtiness; the source keeps it.
                dirty: Some(k.dirty),
                changes: Some(u32::from(k.dirty)),
                ..Default::default()
            })
            .collect())
    }

    /// The runtime's catalog with native IDs.
    pub fn render(&self) -> NativeSnapshot {
        let mut s = NativeSnapshot::default();
        for (wi, w) in self.workspaces.iter().enumerate() {
            let repo = w
                .repo
                .as_ref()
                .and_then(|k| self.repos.iter().find(|r| &r.key == k));
            s.workspaces.push(Workspace {
                id: w.id.clone().into(),
                runtime_id: "".into(),
                label: w.label.clone().unwrap_or_else(|| basename(&w.folder)),
                order: wi as i64,
                active_tab_id: w.active_tab.clone().map(Into::into),
                worktree: repo.map(|r| WorktreeInfo {
                    repo_key: r.key.clone(),
                    repo_name: r.name.clone(),
                    checkout_path: w.checkout.clone().unwrap_or_else(|| w.folder.clone()),
                    is_linked_worktree: w.checkout.as_deref() != Some(r.root.as_str()),
                    extra: Default::default(),
                }),
                branch: w.branch.clone(),
                worktree_group: None,
                remote_url: repo.and_then(|r| r.remote.clone()),
                shown_at: None,
                hue: None,
                // Like a backend: its first tab's first terminal's directory,
                // else the folder it was made in.
                root: w
                    .tabs
                    .first()
                    .and_then(|t| leaves(&t.layout).first().and_then(|p| p.terminal.clone()))
                    .and_then(|id| self.terminals.iter().find(|x| x.id == id))
                    .and_then(|t| t.cwd.clone())
                    .or_else(|| Some(w.folder.clone())),
                revision: 0.into(),
                extra: Default::default(),
            });
            for (ti, t) in w.tabs.iter().enumerate() {
                let ls = leaves(&t.layout);
                s.tabs.push(Tab {
                    id: t.id.clone().into(),
                    workspace_id: w.id.clone().into(),
                    label: t.label.clone(),
                    order: ti as i64,
                    pane_ids: ls.iter().map(|p| p.id.clone().into()).collect(),
                    layout: t.layout.as_ref().map(FLayout::to_protocol),
                    // Like Herdr: the zoom of a tab left with one pane is not shown.
                    zoomed_pane_id: t
                        .zoomed
                        .as_ref()
                        .filter(|z| ls.len() > 1 && ls.iter().any(|p| &&p.id == z))
                        .map(|z| z.clone().into()),
                    muted: false,
                    revision: 0.into(),
                    extra: Default::default(),
                });
                for p in ls {
                    s.panes.push(Pane {
                        id: p.id.clone().into(),
                        runtime_id: "".into(),
                        workspace_id: w.id.clone().into(),
                        tab_id: t.id.clone().into(),
                        title: p.title.clone(),
                        content: match (&p.terminal, &p.panel) {
                            (Some(t), _) => PaneContent::Terminal {
                                terminal_id: t.clone().into(),
                            },
                            (None, panel) => PaneContent::Other {
                                r#type: panel.clone().unwrap_or_else(|| "unknown".into()),
                            },
                        },
                        revision: 0.into(),
                        extra: Default::default(),
                    });
                }
            }
        }
        for t in &self.terminals {
            s.terminals.push(Terminal {
                id: t.id.clone().into(),
                runtime_id: "".into(),
                lifecycle: if t.finished {
                    Lifecycle::Finished
                } else {
                    Lifecycle::Live
                },
                parent_terminal_id: t.parent.clone().map(Into::into),
                cwd: t.cwd.clone(),
                title: t.title.clone(),
                name: None,
                status: t.status.as_ref().map(|st| TerminalStatus {
                    state: st.state.clone(),
                    reason: st.reason.clone(),
                    source: StatusSource::ProgramReported,
                    observed_at: st.observed_at.clone(),
                    extra: Default::default(),
                }),
                agent: t.agent.as_ref().map(|kind| yahui_protocol::catalog::AgentInfo {
                    kind: kind.clone(),
                    name: None,
                    identified_by: yahui_protocol::catalog::IdentifiedBy::SelfReported,
                    extra: Default::default(),
                }),
                active_conversation_id: None,
                chat_binding: yahui_protocol::agent::ChatBinding::unavailable(0.into(), "no_agent"),
                write_gate: WriteGate::Free,
                conversation_title: None,
                transcript_state: TranscriptState::Unsupported,
                capabilities: Vec::new(),
                busy: t.busy,
                launch: None,
                muted: false,
                revision: 0.into(),
                extra: Default::default(),
            });
        }
        crate::worktrees::annotate_groups(&mut s.workspaces, self.closes_groups());
        if self.corrupt {
            // A pane that references a terminal that does not exist.
            if let Some(tab) = s.tabs.first_mut() {
                let dangling = Pane {
                    id: "pane-dangling".into(),
                    runtime_id: "".into(),
                    workspace_id: tab.workspace_id.clone(),
                    tab_id: tab.id.clone(),
                    title: None,
                    content: PaneContent::Terminal {
                        terminal_id: "term-dangling".into(),
                    },
                    revision: 0.into(),
                    extra: Default::default(),
                };
                tab.pane_ids.push(dangling.id.clone());
                tab.layout = Some(match tab.layout.take() {
                    None => PaneLayout::leaf("pane-dangling"),
                    Some(l) => PaneLayout::split(
                        Axis::Horizontal,
                        0.5,
                        l,
                        PaneLayout::leaf("pane-dangling"),
                    ),
                });
                s.panes.push(dangling);
            }
        }
        s
    }
}

impl FakeWorld {
    /// The deterministic initial world.
    pub fn seed() -> FakeWorld {
        let leaf = |id: &str, term: Option<&str>, panel: Option<&str>| {
            FLayout::Pane(FPane {
                id: id.into(),
                title: None,
                terminal: term.map(Into::into),
                panel: panel.map(Into::into),
            })
        };
        let term = |id: &str, cwd: &str, parent: Option<&str>, finished: bool| FTerminal {
            id: id.into(),
            cwd: Some(cwd.into()),
            title: None,
            argv: vec!["sh".into()],
            finished,
            parent: parent.map(Into::into),
            status: None,
            agent: None,
            pid: None,
            screen: None,
            screen_after: None,
            screen_on_key: Vec::new(),
            screen_on_paste: None,
            reported: None,
            busy: None,
            foreground: None,
        };
        let main = SessionWorld {
            epoch: 1,
            stale: false,
            corrupt: false,
            capabilities: FULL_CAPS.iter().map(|s| s.to_string()).collect(),
            workspaces: vec![
                FWorkspace {
                    id: "ws-1".into(),
                    label: None,
                    folder: "/home/u/alpha".into(),
                    tabs: vec![
                        FTab {
                            zoomed: None,
                            id: "tab-1".into(),
                            label: "edit".into(),
                            layout: Some(FLayout::Split {
                                axis: "horizontal".into(),
                                ratio: 0.5,
                                first: Box::new(leaf("pane-1", Some("term-1"), None)),
                                second: Box::new(leaf("pane-2", Some("term-2"), None)),
                            }),
                        },
                        FTab {
                            zoomed: None,
                            id: "tab-2".into(),
                            label: "run".into(),
                            layout: Some(leaf("pane-3", Some("term-3"), None)),
                        },
                    ],
                    active_tab: Some("tab-1".into()),
                    repo: Some("repo-alpha".into()),
                    checkout: Some("/home/u/alpha".into()),
                    branch: Some("main".into()),
                },
                FWorkspace {
                    id: "ws-2".into(),
                    label: Some("Beta".into()),
                    folder: "/home/u/beta".into(),
                    tabs: vec![FTab {
                        zoomed: None,
                        id: "tab-3".into(),
                        label: "1".into(),
                        layout: Some(FLayout::Split {
                            axis: "vertical".into(),
                            ratio: 0.6,
                            first: Box::new(leaf("pane-4", Some("term-4"), None)),
                            second: Box::new(leaf("pane-5", None, Some("diff"))),
                        }),
                    }],
                    active_tab: Some("tab-3".into()),
                    repo: None,
                    checkout: None,
                    branch: None,
                },
            ],
            terminals: vec![
                term("term-1", "/home/u/alpha", None, false),
                term("term-2", "/home/u/alpha", None, false),
                term("term-3", "/home/u/alpha", None, false),
                term("term-4", "/home/u/beta", None, false),
                // Unplaced, without a parent.
                term("term-5", "/home/u", None, false),
                // A child of term-1 (a sub-agent), not in any pane.
                term("term-6", "/home/u/alpha", Some("term-1"), false),
                // Finished and unplaced.
                term("term-7", "/home/u", None, true),
            ],
            repos: vec![FRepo {
                key: "repo-alpha".into(),
                name: "alpha".into(),
                root: "/home/u/alpha".into(),
                remote: None,
                checkouts: vec![
                    FCheckout {
                        path: "/home/u/alpha".into(),
                        branch: Some("main".into()),
                        dirty: false,
                    },
                    FCheckout {
                        path: "/home/u/alpha-wt/feature".into(),
                        branch: Some("feature".into()),
                        dirty: false,
                    },
                    FCheckout {
                        path: "/home/u/alpha-wt/dirty".into(),
                        branch: Some("dirty-work".into()),
                        dirty: true,
                    },
                ],
            }],
        };
        let lite = SessionWorld {
            epoch: 1,
            stale: false,
            corrupt: false,
            capabilities: LITE_CAPS.iter().map(|s| s.to_string()).collect(),
            workspaces: vec![FWorkspace {
                id: "ws-1".into(),
                label: None,
                folder: "/home/u/gamma".into(),
                tabs: vec![FTab {
                    zoomed: None,
                    id: "tab-1".into(),
                    label: "1".into(),
                    layout: Some(leaf("pane-1", Some("term-1"), None)),
                }],
                active_tab: Some("tab-1".into()),
                repo: None,
                checkout: None,
                branch: None,
            }],
            terminals: vec![term("term-1", "/home/u/gamma", None, false)],
            repos: Vec::new(),
        };
        FakeWorld {
            next_id: 100,
            sessions: BTreeMap::from([("main".into(), main), ("lite".into(), lite)]),
            exec_log: Vec::new(),
            input_log: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// The backend

struct FakeState {
    world: FakeWorld,
    /// Command kind whose next execution is applied, logged and then held
    /// (`agent.input` for terminal input).
    hold: Option<String>,
    /// A terminal input fails with this error (`fake.input_fault`):
    /// `outcome_unknown` after logging it, any other code before; the
    /// count is how many inputs still go through first.
    input_fault: Option<(u32, ApiError)>,
    /// How long `terminal_process` takes per (session, terminal)
    /// (`fake.process_delay`): a slow process lookup.
    process_delay: HashMap<(String, String), std::time::Duration>,
    /// How long a screen read takes per (session, terminal)
    /// (`fake.screen_delay`): the screen is taken when the read starts and
    /// returned this much later.
    screen_delay: HashMap<(String, String), std::time::Duration>,
    /// Sessions that keep "seen" themselves ([`FakeBackend::set_owns_seen`]).
    owns_seen: std::collections::HashSet<String>,
}

/// The fake backend. See the module docs.
pub struct FakeBackend {
    state: Mutex<FakeState>,
    path: Option<PathBuf>,
    sink: OnceLock<EventSink>,
    release: Notify,
    views: Arc<FakeViews>,
    /// The backend kind its runtimes report (default [`FAKE_BACKEND`]).
    kind: String,
    /// Test Run's player ([`FakeBackend::open_testrun`]).
    testrun: Option<Arc<TestRun>>,
}

fn epoch_str(w: &SessionWorld) -> String {
    format!("e{}", w.epoch)
}

impl FakeBackend {
    /// Opens the world at `path` (created from the seed when missing), or an
    /// in-memory seed world.
    pub fn open(path: Option<&Path>) -> Result<FakeBackend, String> {
        let world = match path {
            Some(p) if p.exists() => {
                let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
                serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", p.display()))?
            }
            _ => FakeWorld::seed(),
        };
        let fb = FakeBackend {
            state: Mutex::new(FakeState { world, hold: None, input_fault: None, process_delay: HashMap::new(), screen_delay: HashMap::new(), owns_seen: Default::default() }),
            path: path.map(Path::to_owned),
            sink: OnceLock::new(),
            release: Notify::new(),
            views: FakeViews::new_shared(),
            kind: FAKE_BACKEND.to_owned(),
            testrun: None,
        };
        if path.is_some() {
            let w = fb.state.lock().unwrap().world.clone();
            fb.persist(&w).map_err(|e| e.message)?;
        }
        Ok(fb)
    }

    /// Test Run's backend: its world ([`testrun::world`]) in memory, a
    /// recording played into its agent terminal, the agents' files under
    /// `home` (which must carry `yahui_testrun::sink::MARKER`).
    pub fn open_testrun(home: &Path) -> Result<Arc<FakeBackend>, String> {
        let home = std::fs::canonicalize(home).map_err(|e| format!("{}: {e}", home.display()))?;
        yahui_testrun::FsSink::new(&home)?;
        let fb = Arc::new_cyclic(|me| FakeBackend {
            state: Mutex::new(FakeState { world: testrun::world(&home), hold: None, input_fault: None, process_delay: HashMap::new(), screen_delay: HashMap::new(), owns_seen: Default::default() }),
            path: None,
            sink: OnceLock::new(),
            release: Notify::new(),
            views: FakeViews::new_shared(),
            kind: FAKE_BACKEND.to_owned(),
            testrun: Some(TestRun::new(home.clone(), me.clone())),
        });
        if let Some(t) = &fb.testrun {
            t.start();
        }
        Ok(fb)
    }

    /// Test Run's controller, when this is Test Run's backend.
    pub fn testrun(&self) -> Option<&Arc<TestRun>> {
        self.testrun.as_ref()
    }

    fn persist(&self, w: &FakeWorld) -> Result<(), ApiError> {
        if let Some(p) = &self.path {
            let bytes = serde_json::to_vec_pretty(w).expect("world serializes");
            write_atomic(p, &bytes).map_err(|e| {
                ApiError::new(ApiErrorCode::RuntimeOffline, e.to_string(), Retry::Safe)
            })?;
        }
        Ok(())
    }

    /// Applies `f` to a copy of the world; on success persists and commits it.
    fn mutate<T>(
        &self,
        f: impl FnOnce(&mut FakeWorld) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut st = self.state.lock().unwrap();
        let mut w = st.world.clone();
        let out = f(&mut w)?;
        self.persist(&w)?;
        // Open views follow the world (membership, or closed when gone).
        self.views.refresh(&w);
        st.world = w;
        Ok(out)
    }

    /// The same fake reporting its runtimes as backend `kind` (tests that
    /// put two fakes behind one [`crate::composite::CompositeBackend`]).
    pub fn with_kind(mut self, kind: &str) -> FakeBackend {
        self.kind = kind.to_owned();
        self
    }

    /// The runtime `session` keeps "seen" itself, as herdr-core does with
    /// its `herdr.seen` label (for tests): `terminal_seen` then turns the
    /// terminal's `done` into `idle` in the world and says so.
    pub fn set_owns_seen(&self, session: &str, on: bool) {
        let mut st = self.state.lock().unwrap();
        if on {
            st.owns_seen.insert(session.to_owned());
        } else {
            st.owns_seen.remove(session);
        }
    }

    /// The fake's terminal views (for tests).
    pub fn views(&self) -> &Arc<FakeViews> {
        &self.views
    }

    fn sink(&self) -> Option<&EventSink> {
        self.sink.get()
    }

    fn invalidate(&self, session: &str) {
        if let Some(s) = self.sink() {
            s.invalidate(session);
        }
    }

    fn runtimes_changed(&self, session: &str) {
        if let Some(s) = self.sink() {
            s.runtimes_changed();
            s.invalidate(session);
        }
    }

    /// The current world (for tests and `fake.world`).
    pub fn world(&self) -> FakeWorld {
        self.state.lock().unwrap().world.clone()
    }

    fn session_mut<'a>(w: &'a mut FakeWorld, s: &str) -> Result<&'a mut SessionWorld, ApiError> {
        w.sessions
            .get_mut(s)
            .ok_or_else(|| invalid(format!("no session {s}")))
    }

    /// Applies a command as another client would (no journal, not logged).
    pub fn external(&self, session: &str, cmd: &M) -> Result<R, ApiError> {
        let r = self.mutate(|w| {
            let mut next = w.next_id;
            let sw = Self::session_mut(w, session)?;
            let r = sw.apply(&mut Ids(&mut next), cmd)?;
            w.next_id = next;
            Ok(r)
        })?;
        self.invalidate(session);
        Ok(r)
    }

    /// The `fake.*` control methods. `None` for any other method.
    ///
    /// - `fake.world` → the world (native IDs).
    /// - `fake.apply {session, kind, input}` → applies a management command
    ///   with native IDs as an external client; returns its native result.
    /// - `fake.set_terminal {session, terminal_id, title?, status?, agent?,
    ///   cwd?, pid?, reported?, busy?, foreground?}`.
    /// - `fake.liveness {session, state: "online"|"stale"}`.
    /// - `fake.restart {session}` → new epoch, same native IDs, online.
    /// - `fake.corrupt {session, on}` → snapshots carry a dangling reference.
    /// - `fake.hold {kind}` → the next execution of `kind` is applied,
    ///   logged and persisted, then blocks until `fake.release` (or forever);
    ///   `agent.launch`: the next launch, typed and logged.
    /// - `fake.release`, `fake.exec_log`.
    /// - `fake.input_log`: what was typed into terminals.
    /// - `fake.set_screen {session, terminal_id, text?, after?, on_key?, on_paste?}`:
    ///   the terminal's visible screen, what it shows once a dialog on it
    ///   is answered with Enter, what it shows once `on_key.key` is pressed
    ///   (`on_key.text`, before any simulated move), and what it shows once
    ///   a paste is typed (`on_paste`).
    /// - `fake.input_fault {code, reason?, after?}`: the next terminal input
    ///   (or the one after `after` inputs that go through) fails
    ///   with `code` (`outcome_unknown`: after it was logged, as if the
    ///   answer was lost; any other code: before anything was typed). With
    ///   `fake.hold {kind: "agent.input"}` the next input is logged and then
    ///   never answered until `fake.release`.
    /// - `fake.process_delay {session, terminal_id, ms}`: the terminal's
    ///   process lookup (`terminal_process`) takes `ms` from now on (0: at
    ///   once).
    /// - `fake.screen_delay {session, terminal_id, ms}`: the terminal's
    ///   screen reads return `ms` after they took the screen (0: at once).
    /// - `fake.testrun.*`: Test Run's player ([`TestRun::control`]).
    pub fn control(&self, method: &str, p: &Value) -> Option<Result<Value, ApiError>> {
        if FakeViews::is_control_method(method) {
            return self.views.control(method, p);
        }
        if method.starts_with("fake.testrun.") {
            return Some(match &self.testrun {
                Some(t) => t.control(self, method, p),
                None => Err(invalid("not a Test Run source (--testrun-home)")),
            });
        }
        let session = || -> Result<String, ApiError> {
            p.get("session")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| invalid("missing session"))
        };
        let res = (|| -> Result<Value, ApiError> {
            match method {
                "fake.world" => Ok(serde_json::to_value(self.world()).unwrap()),
                "fake.exec_log" => Ok(serde_json::to_value(&self.world().exec_log).unwrap()),
                "fake.apply" => {
                    let s = session()?;
                    let kind = p.get("kind").and_then(Value::as_str).unwrap_or_default();
                    let input = p.get("input").cloned().unwrap_or(json!({}));
                    let cmd = M::parse(kind, &input)
                        .map_err(|e| invalid(e.to_string()))?
                        .ok_or_else(|| invalid(format!("unknown kind {kind}")))?;
                    Ok(self.external(&s, &cmd)?.to_value())
                }
                "fake.set_terminal" => {
                    let s = session()?;
                    let id = p
                        .get("terminal_id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("missing terminal_id"))?
                        .to_owned();
                    self.mutate(|w| {
                        let sw = Self::session_mut(w, &s)?;
                        let i = sw.term_idx(&id)?;
                        let t = &mut sw.terminals[i];
                        if let Some(title) = p.get("title") {
                            t.title = title.as_str().map(str::to_owned);
                        }
                        if let Some(st) = p.get("status") {
                            t.status = st.as_str().map(|state| FStatus {
                                state: state.to_owned(),
                                reason: None,
                                observed_at: crate::time::now_rfc3339(),
                            });
                        }
                        if let Some(a) = p.get("agent") {
                            t.agent = a.as_str().map(str::to_owned);
                        }
                        if let Some(pid) = p.get("pid") {
                            t.pid = pid.as_u64().map(|v| v as u32);
                        }
                        if let Some(cwd) = p.get("cwd") {
                            t.cwd = cwd.as_str().map(str::to_owned);
                        }
                        if let Some(b) = p.get("busy") {
                            t.busy = b.as_bool();
                        }
                        if let Some(f) = p.get("foreground") {
                            t.foreground = serde_json::from_value(f.clone()).map_err(|e| invalid(format!("foreground: {e}")))?;
                        }
                        if let Some(r) = p.get("reported") {
                            let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_owned);
                            t.reported = match (s("agent"), s("kind"), s("value")) {
                                (Some(a), Some(k), Some(v)) => Some((a, k, v)),
                                _ => None,
                            };
                        }
                        Ok(())
                    })?;
                    self.invalidate(&s);
                    Ok(json!({}))
                }
                "fake.liveness" => {
                    let s = session()?;
                    let stale = match p.get("state").and_then(Value::as_str) {
                        Some("stale") => true,
                        Some("online") => false,
                        other => return Err(invalid(format!("bad state {other:?}"))),
                    };
                    self.mutate(|w| {
                        Self::session_mut(w, &s)?.stale = stale;
                        Ok(())
                    })?;
                    self.runtimes_changed(&s);
                    Ok(json!({}))
                }
                "fake.restart" => {
                    let s = session()?;
                    let epoch = self.mutate(|w| {
                        let sw = Self::session_mut(w, &s)?;
                        sw.epoch += 1;
                        sw.stale = false;
                        Ok(epoch_str(sw))
                    })?;
                    self.runtimes_changed(&s);
                    // Each view's native connection is re-established.
                    self.views.restart(&s);
                    Ok(json!({"epoch": epoch}))
                }
                "fake.corrupt" => {
                    let s = session()?;
                    let on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
                    self.mutate(|w| {
                        Self::session_mut(w, &s)?.corrupt = on;
                        Ok(())
                    })?;
                    self.invalidate(&s);
                    Ok(json!({}))
                }
                "fake.capability" => {
                    let s = session()?;
                    let name = p
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("missing name"))?
                        .to_owned();
                    let on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
                    self.mutate(|w| {
                        let sw = Self::session_mut(w, &s)?;
                        sw.capabilities.retain(|c| c != &name);
                        if on {
                            sw.capabilities.push(name);
                        }
                        Ok(())
                    })?;
                    self.runtimes_changed(&s);
                    Ok(json!({}))
                }
                "fake.hold" => {
                    let kind = p
                        .get("kind")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("missing kind"))?;
                    self.state.lock().unwrap().hold = Some(kind.to_owned());
                    Ok(json!({}))
                }
                "fake.release" => {
                    self.release.notify_one();
                    Ok(json!({}))
                }
                "fake.input_log" => Ok(serde_json::to_value(&self.world().input_log).unwrap()),
                "fake.set_screen" => {
                    let s = session()?;
                    let id = p
                        .get("terminal_id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("missing terminal_id"))?
                        .to_owned();
                    self.mutate(|w| {
                        let sw = Self::session_mut(w, &s)?;
                        let i = sw.term_idx(&id)?;
                        let t = &mut sw.terminals[i];
                        if let Some(v) = p.get("text") {
                            t.screen = v.as_str().map(str::to_owned);
                        }
                        if let Some(v) = p.get("after") {
                            t.screen_after = v.as_str().map(str::to_owned);
                        }
                        if let Some(v) = p.get("on_paste") {
                            t.screen_on_paste = v.as_str().map(str::to_owned);
                        }
                        if let Some(v) = p.get("on_key") {
                            let one = |v: &Value| v["key"].as_str().zip(v["text"].as_str()).map(|(k, x)| (k.to_owned(), x.to_owned()));
                            t.screen_on_key = match v.as_array() {
                                Some(list) => list.iter().filter_map(one).collect(),
                                None => one(v).into_iter().collect(),
                            };
                        }
                        Ok(())
                    })?;
                    Ok(json!({}))
                }
                "fake.process_delay" | "fake.screen_delay" => {
                    let s = session()?;
                    let id = p
                        .get("terminal_id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("missing terminal_id"))?
                        .to_owned();
                    let ms = p.get("ms").and_then(Value::as_u64).unwrap_or(0);
                    let mut st = self.state.lock().unwrap();
                    let delays = if method == "fake.process_delay" { &mut st.process_delay } else { &mut st.screen_delay };
                    if ms == 0 {
                        delays.remove(&(s, id));
                    } else {
                        delays.insert((s, id), std::time::Duration::from_millis(ms));
                    }
                    Ok(json!({}))
                }
                "fake.input_fault" => {
                    let code = p
                        .get("code")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("missing code"))?;
                    let mut e = ApiError::new(ApiErrorCode::from(code), "injected by fake.input_fault", Retry::Never);
                    if let Some(r) = p.get("reason").and_then(Value::as_str) {
                        let mut d = serde_json::Map::new();
                        d.insert("reason".into(), json!(r));
                        e = e.with_details(d);
                    }
                    let after = p.get("after").and_then(Value::as_u64).unwrap_or(0) as u32;
                    self.state.lock().unwrap().input_fault = Some((after, e));
                    Ok(json!({}))
                }
                _ => Err(ApiError::new(
                    ApiErrorCode::Unknown("method_not_found".into()),
                    method,
                    Retry::Never,
                )),
            }
        })();
        if method.starts_with("fake.") {
            Some(res)
        } else {
            None
        }
    }

    /// Whether `method` is a control method this backend serves.
    pub fn is_control_method(method: &str) -> bool {
        FakeViews::is_control_method(method)
            || matches!(
                method,
                "fake.world"
                    | "fake.capability"
                    | "fake.exec_log"
                    | "fake.apply"
                    | "fake.set_terminal"
                    | "fake.liveness"
                    | "fake.restart"
                    | "fake.corrupt"
                    | "fake.hold"
                    | "fake.release"
                    | "fake.input_log"
                    | "fake.set_screen"
                    | "fake.input_fault"
                    | "fake.process_delay"
                    | "fake.screen_delay"
                    | "fake.testrun.catalog"
                    | "fake.testrun.load"
                    | "fake.testrun.play"
                    | "fake.testrun.pause"
                    | "fake.testrun.step"
                    | "fake.testrun.back"
                    | "fake.testrun.seek"
                    | "fake.testrun.take"
                    | "fake.testrun.restart"
                    | "fake.testrun.speed"
                    | "fake.testrun.state"
                    | "fake.testrun.input"
                    | "fake.testrun.wait"
            )
    }
}

impl Drop for FakeBackend {
    fn drop(&mut self) {
        if let Some(t) = &self.testrun {
            t.shutdown();
        }
    }
}

impl Backend for FakeBackend {
    fn start(&self, sink: EventSink) {
        let _ = self.sink.set(sink);
    }

    fn runtimes(&self) -> BoxFuture<'_, Result<Vec<RuntimeInfo>, BackendError>> {
        let w = self.world();
        Box::pin(async move {
            Ok(w.sessions
                .iter()
                .map(|(name, s)| RuntimeInfo {
                    backend: BackendKind::from(self.kind.as_str()),
                    session_name: name.clone(),
                    epoch: epoch_str(s),
                    capabilities: s.capabilities.clone(),
                    ratio_range: None,
                    liveness: if s.stale {
                        Liveness::Stale
                    } else {
                        Liveness::Online
                    },
                    backend_version: None,
                })
                .collect())
        })
    }

    fn snapshot<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<NativeSnapshot, BackendError>> {
        Box::pin(async move {
            let st = self.state.lock().unwrap();
            let s = st
                .world
                .sessions
                .get(session)
                .ok_or_else(|| BackendError(format!("no session {session}")))?;
            if s.stale {
                return Err(BackendError(format!("session {session} is not reachable")));
            }
            Ok(s.render())
        })
    }

    fn execute<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        command: M,
    ) -> BoxFuture<'a, Result<R, ApiError>> {
        Box::pin(async move {
            let kind = command.kind().as_str().to_owned();
            let held = {
                let mut st = self.state.lock().unwrap();
                let held = st.hold.as_deref() == Some(kind.as_str());
                if held {
                    st.hold = None;
                }
                held
            };
            let r = self.mutate(|w| {
                let mut next = w.next_id;
                let sw = Self::session_mut(w, session)?;
                if sw.stale {
                    return Err(ApiError::new(
                        ApiErrorCode::RuntimeOffline,
                        "runtime is not reachable",
                        Retry::Safe,
                    ));
                }
                if epoch_str(sw) != epoch {
                    return Err(ApiError::new(
                        ApiErrorCode::TargetStale,
                        "runtime epoch changed",
                        Retry::AfterResync,
                    ));
                }
                let epoch = epoch_str(sw);
                let r = sw.apply(&mut Ids(&mut next), &command)?;
                w.next_id = next;
                w.exec_log.push(ExecEntry {
                    session: session.to_owned(),
                    epoch,
                    kind: kind.clone(),
                    input: command.input(),
                });
                Ok(r)
            });
            if r.is_ok() {
                self.invalidate(session);
            }
            if held {
                // Applied and persisted; the "upstream acknowledgement" never
                // comes until released (or the process dies).
                self.release.notified().await;
            }
            r
        })
    }

    fn worktree_list<'a>(
        &'a self,
        session: &'a str,
        workspace: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorktreeEntry>, ApiError>> {
        Box::pin(async move {
            let st = self.state.lock().unwrap();
            let s = st
                .world
                .sessions
                .get(session)
                .ok_or_else(|| invalid(format!("no session {session}")))?;
            s.worktree_list(workspace)
        })
    }

    fn open_view<'a>(
        &'a self,
        req: ViewRequest,
        events: ViewSender,
    ) -> BoxFuture<'a, Result<ViewHandle, ApiError>> {
        let world = self.world();
        let r = self.views.open(&world, req, events);
        Box::pin(async move { r })
    }

    /// Where the session keeps "seen" ([`FakeBackend::set_owns_seen`]): a
    /// `done` terminal becomes `idle` in the world; else none is kept.
    fn terminal_seen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<bool, ApiError>> {
        let r = (|| {
            if !self.state.lock().unwrap().owns_seen.contains(session) {
                return Ok(false);
            }
            self.mutate(|w| {
                let sw = Self::session_mut(w, session)?;
                let i = sw.term_idx(terminal)?;
                if let Some(st) = sw.terminals[i].status.as_mut().filter(|st| st.state == "done") {
                    st.state = "idle".into();
                }
                Ok(())
            })?;
            self.invalidate(session);
            Ok(true)
        })();
        Box::pin(async move { r })
    }

    /// The terminal's `pid` as the root process, its agent kind, the
    /// session it reports and its `foreground` list (as Herdr's
    /// `pane.process_info`; none: as herdr-core without a foreground),
    /// after the terminal's `fake.process_delay`.
    fn terminal_process<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Option<yahui_agents::binding::ProcessFacts>> {
        let delay = self.state.lock().unwrap().process_delay.get(&(session.to_owned(), terminal.to_owned())).copied();
        Box::pin(async move {
            if let Some(d) = delay {
                tokio::time::sleep(d).await;
            }
            let world = self.world();
            let s = world.sessions.get(session)?;
            let t = s.terminals.iter().find(|t| t.id == terminal)?;
            let fg = t.foreground.clone().unwrap_or_default();
            Some(yahui_agents::binding::ProcessFacts {
                agent: t.agent.clone(),
                root_pid: t.pid,
                candidates: fg.iter().map(|p| p.pid).collect(),
                tty: None,
                reported: t.reported.as_ref().map(|(agent, kind, value)| yahui_agents::binding::ReportedSession { agent: agent.clone(), kind: kind.clone(), value: value.clone() }),
                procs: fg.into_iter().map(|p| yahui_agents::binding::FgProc { pid: p.pid, name: Some(p.name), argv0: p.argv0, cwd: None }).collect(),
            })
        })
    }

    /// The screen `fake.set_screen` gave the terminal (plain text, or ANSI
    /// when it holds an escape), taken at once and returned after the
    /// terminal's `fake.screen_delay`.
    fn terminal_screen<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<crate::backend::ScreenText, ApiError>> {
        let world = self.world();
        let r = world
            .sessions
            .get(session)
            .and_then(|s| s.terminals.iter().find(|t| t.id == terminal))
            .map(|t| t.screen.clone().unwrap_or_default());
        let delay = self.state.lock().unwrap().screen_delay.get(&(session.to_owned(), terminal.to_owned())).copied();
        Box::pin(async move {
            if let Some(d) = delay {
                tokio::time::sleep(d).await;
            }
            match r {
                Some(text) => Ok(crate::backend::ScreenText { ansi: text.contains('\x1b'), text }),
                None => Err(gone("terminal", terminal)),
            }
        })
    }

    /// Starts a fake agent: refused `terminal_busy` while a program is in
    /// the terminal's foreground (`busy`); else the command line is typed
    /// after the screen's last row (the shell's echo), logged
    /// (`fake.exec_log`, kind `agent.launch`: `terminal_id`, `agent`,
    /// `args`, `command`), and a program is in the foreground (`busy`). The
    /// test draws what the agent shows (`fake.set_screen`) and brings the
    /// shell back (`fake.set_terminal {busy: false}`). With `fake.hold
    /// {kind: "agent.launch"}` it is typed, then never answered until
    /// `fake.release`.
    fn launch_agent<'a>(
        &'a self,
        session: &'a str,
        epoch: &'a str,
        terminal: &'a str,
        line: &'a LaunchLine,
        _deadline: std::time::Instant,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            let held = {
                let mut st = self.state.lock().unwrap();
                let held = st.hold.as_deref() == Some("agent.launch");
                if held {
                    st.hold = None;
                }
                held
            };
            let r = self.mutate(|w| {
                let sw = Self::session_mut(w, session)?;
                if sw.stale {
                    return Err(ApiError::new(ApiErrorCode::RuntimeOffline, "runtime is not reachable", Retry::Safe));
                }
                if epoch_str(sw) != epoch {
                    return Err(ApiError::new(ApiErrorCode::TargetStale, "runtime epoch changed", Retry::AfterResync));
                }
                let epoch = epoch_str(sw);
                let i = sw.term_idx(terminal)?;
                let t = &mut sw.terminals[i];
                if t.finished {
                    return Err(gone("terminal", terminal));
                }
                if t.busy == Some(true) {
                    let busy = yahui_protocol::agent::LaunchRefusal::TerminalBusy;
                    let mut d = serde_json::Map::new();
                    d.insert("reason".into(), json!(busy.word()));
                    return Err(ApiError::new(busy.code(), "a program is in the terminal's foreground", Retry::UserAction).with_details(d));
                }
                let screen = t.screen.take().unwrap_or_default();
                let mut rows: Vec<String> = screen.split('\n').map(str::to_owned).collect();
                while rows.last().is_some_and(|r| r.trim().is_empty()) {
                    rows.pop();
                }
                match rows.last_mut() {
                    Some(last) => *last = format!("{} {}", last.trim_end(), line.command),
                    None => rows.push(line.command.clone()),
                }
                t.screen = Some(rows.join("\n"));
                t.busy = Some(true);
                w.exec_log.push(ExecEntry {
                    session: session.to_owned(),
                    epoch,
                    kind: "agent.launch".into(),
                    input: json!({"terminal_id": terminal, "agent": line.agent, "args": line.args, "command": line.command}),
                });
                Ok(())
            });
            if r.is_ok() {
                self.invalidate(session);
                if held {
                    self.release.notified().await;
                }
            }
            r
        })
    }

    /// Logs what a terminal with bracketed paste on would receive. A
    /// `blocked` terminal refuses a prompt, as Herdr and herdr-core do
    /// (keys go through: they answer dialogs). Test Run's agent terminal
    /// passes the input to its player, which draws the screens.
    fn agent_input<'a>(
        &'a self,
        session: &'a str,
        terminal: &'a str,
        input: AgentInput,
    ) -> BoxFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            let (held, fault) = {
                let mut st = self.state.lock().unwrap();
                let held = st.hold.as_deref() == Some("agent.input");
                if held {
                    st.hold = None;
                }
                let fault = match st.input_fault.take() {
                    Some((0, e)) => Some(e),
                    Some((n, e)) => {
                        st.input_fault = Some((n - 1, e));
                        None
                    }
                    None => None,
                };
                (held, fault)
            };
            if let Some(e) = &fault {
                if e.code != ApiErrorCode::OutcomeUnknown {
                    return Err(e.clone());
                }
            }
            let played = self.testrun.as_ref().filter(|_| session == testrun::SESSION && terminal == testrun::AGENT_TERM);
            let (kind, text, key, bytes) = match &input {
                AgentInput::Prompt { text, submit_key } => {
                    let mut b = yahui_agents::input::encode_paste(text, true);
                    b.extend(yahui_agents::input::encode_key(submit_key).unwrap_or_default());
                    ("prompt", Some(text.clone()), *submit_key, b)
                }
                AgentInput::Paste { text } => ("paste", Some(text.clone()), "", yahui_agents::input::encode_paste(text, true)),
                AgentInput::Text { text } => ("text", Some(text.clone()), "", text.as_bytes().to_vec()),
                AgentInput::Key { key } => ("key", None, *key, yahui_agents::input::encode_key(key).unwrap_or_default()),
            };
            self.mutate(|w| {
                let sw = Self::session_mut(w, session)?;
                if sw.stale {
                    return Err(ApiError::new(ApiErrorCode::RuntimeOffline, "runtime is not reachable", Retry::Safe));
                }
                let i = sw.term_idx(terminal)?;
                let t = &sw.terminals[i];
                if t.finished {
                    return Err(gone("terminal", terminal));
                }
                if kind == "prompt" && t.status.as_ref().is_some_and(|s| s.state == "blocked") {
                    let mut d = serde_json::Map::new();
                    d.insert("reason".into(), json!("at_terminal_prompt"));
                    return Err(ApiError::new(ApiErrorCode::AgentBlocked, "the agent waits in a dialog", Retry::UserAction)
                        .with_details(d));
                }
                if kind == "prompt" && played.is_none() {
                    // A typed command changes what the TUI shows (`after`).
                    let t = &mut sw.terminals[i];
                    if let Some(a) = t.screen_after.take() {
                        t.screen = Some(a);
                    }
                }
                if kind == "paste" && played.is_none() {
                    let t = &mut sw.terminals[i];
                    if let Some(a) = t.screen_on_paste.take() {
                        t.screen = Some(a);
                    }
                }
                if kind == "key" && played.is_none() {
                    let t = &mut sw.terminals[i];
                    // The next scripted screen for this key wins over the
                    // simulated move (a page of a walk that Enter turns).
                    if t.screen_on_key.first().is_some_and(|(k, _)| k == key) {
                        t.screen = Some(t.screen_on_key.remove(0).1);
                    } else if let Some(scr) = t.screen.clone() {
                        match sim_key(&scr, key) {
                            Sim::Moved(next) => t.screen = Some(next),
                            Sim::Answered => t.screen = t.screen_after.take().or(Some(String::new())),
                            Sim::Nothing => {}
                        }
                    }
                }
                w.input_log.push(InputEntry {
                    session: session.to_owned(),
                    terminal: terminal.to_owned(),
                    kind: kind.to_owned(),
                    text,
                    key: key.to_owned(),
                    bytes: String::from_utf8_lossy(&bytes).into_owned(),
                });
                Ok(())
            })?;
            if let Some(t) = played {
                t.typed(self, &input);
            }
            if let Some(e) = fault {
                return Err(e);
            }
            if held {
                // Typed; the acknowledgement never comes until released.
                self.release.notified().await;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yahui_protocol::catalog::{CatalogSnapshot, CatalogState, Runtime};

    fn cmd(kind: &str, input: Value) -> M {
        M::parse(kind, &input).unwrap().unwrap()
    }

    /// The native snapshot is a valid catalog on its own.
    fn check(sw: &SessionWorld) {
        let n = sw.render();
        let rt = Runtime {
            id: "".into(),
            machine_id: "m".into(),
            backend: BackendKind::from("fake"),
            session_name: "s".into(),
            epoch: "e".into(),
            revision: 0.into(),
            freshness: yahui_protocol::catalog::Freshness::Live,
            observed_at: "x".into(),
            capabilities: vec![],
            launchers: vec![],
            ratio_range: None,
            backend_version: None,
            extra: Default::default(),
        };
        CatalogState::from_snapshot(CatalogSnapshot {
            machine_id: "m".into(),
            revision: 0.into(),
            home: None,
            runtimes: vec![rt],
            workspaces: n.workspaces,
            tabs: n.tabs,
            panes: n.panes,
            terminals: n.terminals,
        })
        .unwrap_or_else(|e| panic!("invalid fake snapshot: {e}"));
    }

    #[test]
    fn seed_is_valid_and_corrupt_is_not() {
        let w = FakeWorld::seed();
        for s in w.sessions.values() {
            check(s);
        }
        let mut s = w.sessions["main"].clone();
        s.corrupt = true;
        let r = std::panic::catch_unwind(|| check(&s));
        assert!(r.is_err());
    }

    #[test]
    fn every_command_keeps_the_world_valid() {
        let mut w = FakeWorld::seed();
        let mut next = w.next_id;
        let s = w.sessions.get_mut("main").unwrap();
        fn exec(s: &mut SessionWorld, next: &mut u64, k: &str, v: Value) -> Result<R, ApiError> {
            let r = s.apply(&mut Ids(next), &cmd(k, v));
            check(s);
            r
        }
        let mut run = |s: &mut SessionWorld, k: &str, v: Value| {
            exec(s, &mut next, k, v).unwrap_or_else(|e| panic!("{k}: {e}"))
        };
        run(s, "workspace.create", json!({"folder": "/tmp/x"}));
        run(
            s,
            "workspace.rename",
            json!({"workspace_id": "ws-1", "label": "A"}),
        );
        run(
            s,
            "workspace.move",
            json!({"workspace_id": "ws-2", "before_workspace_id": "ws-1"}),
        );
        assert_eq!(s.workspaces[0].id, "ws-2");
        run(
            s,
            "tab.create",
            json!({"workspace_id": "ws-1", "label": "new"}),
        );
        run(s, "tab.move", json!({"tab_id": "tab-2"}));
        run(s, "tab.rename", json!({"tab_id": "tab-2", "label": "R"}));
        run(
            s,
            "pane.split",
            json!({"pane_id": "pane-1", "direction": "down", "terminal": {"terminal_id": "term-5"}}),
        );
        run(
            s,
            "pane.swap",
            json!({"pane_id": "pane-1", "with_pane_id": "pane-3"}),
        );
        run(
            s,
            "pane.move",
            json!({"pane_id": "pane-4", "destination": {"tab_id": "tab-1"}}),
        );
        run(
            s,
            "pane.move",
            json!({"pane_id": "pane-2", "destination": {"new_workspace": true}}),
        );
        run(
            s,
            "layout.set_ratio",
            json!({"tab_id": "tab-1", "path": [], "ratio": 0.3}),
        );
        run(
            s,
            "pane.close",
            json!({"pane_id": "pane-1", "terminal": "keep"}),
        );
        run(s, "terminal.create", json!({"name": "loose"}));
        run(s, "terminal.end", json!({"terminal_id": "term-3"}));
        run(s, "terminal.remove", json!({"terminal_id": "term-3"}));
        run(s, "terminal.unplace", json!({"terminal_id": "term-5"}));
        run(
            s,
            "worktree.create",
            json!({"workspace_id": "ws-1", "branch": "b2"}),
        );
        run(
            s,
            "worktree.open",
            json!({"workspace_id": "ws-1", "branch": "feature"}),
        );
        let e = run(
            s,
            "worktree.open",
            json!({"workspace_id": "ws-1", "branch": "dirty-work"}),
        );
        let R::WorktreeOpened(o) = e else { panic!() };
        assert!(!o.already_open);
        let again = run(
            s,
            "worktree.open",
            json!({"workspace_id": "ws-1", "branch": "dirty-work"}),
        );
        assert_eq!(
            again,
            R::WorktreeOpened(WorktreeOpened {
                workspace_id: o.workspace_id.clone(),
                already_open: true
            })
        );
        let mut n2 = 10_000;
        let err = exec(
            s,
            &mut n2,
            "worktree.remove",
            json!({"workspace_id": o.workspace_id.as_str(), "force": false}),
        )
        .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::WorktreeDirty);
        run(
            s,
            "worktree.remove",
            json!({"workspace_id": o.workspace_id.as_str(), "force": true}),
        );
        run(
            s,
            "tab.close",
            json!({"tab_id": "tab-2", "terminals": "end"}),
        );
        run(
            s,
            "workspace.close",
            json!({"workspace_id": "ws-2", "terminals": "keep"}),
        );
    }

    /// A tab's layout: `h(a, b)` side by side, `v(a, b)` stacked.
    fn shape(l: &Option<FLayout>) -> String {
        fn one(l: &FLayout) -> String {
            match l {
                FLayout::Pane(p) => p.id.clone(),
                FLayout::Split {
                    axis,
                    first,
                    second,
                    ..
                } => format!("{}({}, {})", &axis[..1], one(first), one(second)),
            }
        }
        l.as_ref().map(one).unwrap_or_default()
    }

    fn tab_shape(s: &SessionWorld, tab: &str) -> String {
        let (wi, ti) = s.tab_pos(tab).unwrap();
        shape(&s.workspaces[wi].tabs[ti].layout)
    }

    fn apply_with(s: &mut SessionWorld, next: &mut u64, k: &str, v: Value) -> Result<R, ApiError> {
        let r = s.apply(&mut Ids(next), &cmd(k, v));
        check(s);
        r
    }

    /// One command on a world built by the test (new IDs from 500 on).
    fn apply(s: &mut SessionWorld, k: &str, v: Value) -> Result<R, ApiError> {
        apply_with(s, &mut 500, k, v)
    }

    fn mv(s: &mut SessionWorld, pane: &str, tab: &str, beside: &str, dir: &str) -> Result<R, ApiError> {
        apply(
            s,
            "pane.move",
            json!({"pane_id": pane, "destination":
                {"tab_id": tab, "beside_pane_id": beside, "direction": dir}}),
        )
    }

    fn code(r: Result<R, ApiError>) -> String {
        r.err().map(|e| e.code.as_str().to_owned()).unwrap_or_default()
    }

    /// `tab.create` with an unplaced terminal: a new tab whose one pane shows
    /// it; a placed, finished or unknown terminal is refused.
    #[test]
    fn a_new_tab_shows_an_existing_unplaced_terminal() {
        let mut s = FakeWorld::seed().sessions["main"].clone();
        let Ok(R::TabCreated(t)) = apply(
            &mut s,
            "tab.create",
            json!({"workspace_id": "ws-1", "terminal_id": "term-5", "label": "loose"}),
        ) else {
            panic!()
        };
        assert_eq!(t.terminal_id.as_str(), "term-5");
        assert_eq!(tab_shape(&s, t.tab_id.as_str()), t.pane_id.as_str());
        assert!(s.is_placed("term-5"));
        let (wi, ti) = s.tab_pos(t.tab_id.as_str()).unwrap();
        assert_eq!(s.workspaces[wi].tabs[ti].label, "loose");
        for (term, want) in [("term-5", "invalid_input"), ("term-1", "invalid_input"), ("term-7", "invalid_input")] {
            let r = apply(&mut s, "tab.create", json!({"workspace_id": "ws-1", "terminal_id": term}));
            assert_eq!(code(r), want, "{term}");
        }
        let r = apply(&mut s, "tab.create", json!({"workspace_id": "ws-1", "terminal_id": "term-99"}));
        assert!(!code(r).is_empty(), "an unknown terminal");
    }

    /// The full list: every side, in the pane's own tab and in another;
    /// swaps across tabs.
    #[test]
    fn full_capabilities_move_to_every_side_and_swap_across_tabs() {
        let main = || FakeWorld::seed().sessions["main"].clone();
        // tab-1: h(pane-1, pane-2); tab-2: pane-3; tab-3 (ws-2): v(pane-4, pane-5).
        let mut s = main();
        mv(&mut s, "pane-3", "tab-1", "pane-1", "left").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), "h(h(pane-3, pane-1), pane-2)");
        let mut s = main();
        let R::PaneMoved(m) = mv(&mut s, "pane-4", "tab-1", "pane-2", "up").unwrap() else {
            panic!()
        };
        assert_ne!(m.pane_id.as_str(), "pane-4", "another workspace: a new pane ID");
        assert_eq!(
            tab_shape(&s, "tab-1"),
            format!("h(pane-1, v({}, pane-2))", m.pane_id.as_str())
        );
        let mut s = main();
        mv(&mut s, "pane-2", "tab-1", "pane-1", "left").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), "h(pane-2, pane-1)");
        let mut s = main();
        mv(&mut s, "pane-1", "tab-1", "pane-2", "down").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), "v(pane-2, pane-1)");
        let mut s = main();
        mv(&mut s, "pane-5", "tab-3", "pane-4", "up").unwrap();
        assert_eq!(tab_shape(&s, "tab-3"), "v(pane-5, pane-4)");
        let mut s = main();
        apply(
            &mut s,
            "pane.swap",
            json!({"pane_id": "pane-1", "with_pane_id": "pane-3"}),
        )
        .unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), "h(pane-3, pane-2)");
        assert_eq!(tab_shape(&s, "tab-2"), "pane-1");
        // pane.split stays right and down.
        for d in ["left", "up"] {
            let r = apply(
                &mut s,
                "pane.split",
                json!({"pane_id": "pane-1", "direction": d, "terminal": {}}),
            );
            assert_eq!(code(r), "invalid_input", "split {d}");
        }
    }

    /// The lite list (Herdr's): composed moves land in one step; what no
    /// entry covers is refused as Herdr's backend refuses it.
    #[test]
    fn lite_capabilities_compose_moves_and_refuse_the_rest() {
        // tab-1: h(pane-1, p2); another tab of the workspace: other.
        let (seed, p2, tab, other) = {
            let mut s = FakeWorld::seed().sessions["lite"].clone();
            let mut next = 100;
            let Ok(R::PaneSplit(p2)) = apply_with(
                &mut s,
                &mut next,
                "pane.split",
                json!({"pane_id": "pane-1", "direction": "right", "terminal": {}}),
            ) else {
                panic!()
            };
            let Ok(R::TabCreated(t)) =
                apply_with(&mut s, &mut next, "tab.create", json!({"workspace_id": "ws-1"}))
            else {
                panic!()
            };
            let ids = (p2.pane_id.to_string(), t.tab_id.to_string(), t.pane_id.to_string());
            (s, ids.0, ids.1, ids.2)
        };
        let lite = || seed.clone();
        let p2 = p2.as_str();
        // Composed: own tab right/down and left/up, other tab left/up.
        let mut s = lite();
        mv(&mut s, "pane-1", "tab-1", p2, "right").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), format!("h({p2}, pane-1)"));
        let mut s = lite();
        mv(&mut s, p2, "tab-1", "pane-1", "up").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), format!("v({p2}, pane-1)"));
        let mut s = lite();
        mv(&mut s, &other, "tab-1", p2, "left").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), format!("h(pane-1, h({other}, {p2}))"));
        assert_eq!(tab_shape(&s, &tab), "");
        // Direct: other tab right/down.
        let mut s = lite();
        mv(&mut s, &other, "tab-1", "pane-1", "down").unwrap();
        assert_eq!(tab_shape(&s, "tab-1"), format!("h(v(pane-1, {other}), {p2})"));
        // Not covered.
        let mut s = lite();
        let r = apply(
            &mut s,
            "pane.swap",
            json!({"pane_id": "pane-1", "with_pane_id": other}),
        );
        assert_eq!(code(r), "command_not_supported", "swap across tabs");
        let r = apply(
            &mut s,
            "pane.move",
            json!({"pane_id": "pane-1", "destination": {"tab_id": "tab-1"}}),
        );
        assert_eq!(code(r), "command_not_supported", "own tab, beside no pane");
        assert_eq!(
            code(mv(&mut s, "pane-1", "tab-1", p2, "diagonal")),
            "invalid_input"
        );
        assert_eq!(
            code(apply(
                &mut s,
                "pane.split",
                json!({"pane_id": "pane-1", "direction": "left", "terminal": {}}),
            )),
            "invalid_input"
        );
        assert_eq!(s, lite(), "refusals change nothing");
        // Without the composed entries only Herdr's direct moves remain.
        s.capabilities.retain(|c| !c.contains(":composed_"));
        for (pane, beside, dir) in [
            ("pane-1", p2, "right"),
            ("pane-1", p2, "left"),
            (other.as_str(), p2, "up"),
        ] {
            let r = mv(&mut s, pane, "tab-1", beside, dir);
            assert_eq!(code(r), "command_not_supported", "{pane} {dir} of {beside}");
        }
        mv(&mut s, &other, "tab-1", p2, "right").unwrap();
    }

    /// A pane moved into another workspace of the runtime gets a new ID there
    /// (its terminal stays); without `pane.move:other_workspace` every such
    /// destination is refused and nothing changes.
    #[test]
    fn a_move_into_another_workspace_needs_its_entry() {
        let mut s = FakeWorld::seed().sessions["main"].clone();
        assert!(s.has("pane.move:other_workspace"));
        s.capabilities.retain(|c| c != "pane.move:other_workspace");
        let kept = s.clone();
        for dest in [
            json!({"new_tab_in": "ws-2"}),
            json!({"tab_id": "tab-3"}),
            json!({"tab_id": "tab-3", "beside_pane_id": "pane-4", "direction": "down"}),
        ] {
            let r = apply(&mut s, "pane.move", json!({"pane_id": "pane-3", "destination": dest}));
            assert_eq!(code(r), "command_not_supported", "{dest}");
            assert_eq!(s, kept, "a refusal changes nothing");
        }
        // Inside its own workspace the entry is not needed.
        apply(&mut s, "pane.move", json!({"pane_id": "pane-3", "destination": {"new_tab_in": "ws-1"}})).unwrap();

        let mut s = FakeWorld::seed().sessions["main"].clone();
        let Ok(R::PaneMoved(m)) = apply(
            &mut s,
            "pane.move",
            json!({"pane_id": "pane-3", "destination":
                {"tab_id": "tab-3", "beside_pane_id": "pane-4", "direction": "down"}}),
        ) else {
            panic!()
        };
        assert_ne!(m.pane_id.as_str(), "pane-3", "a new ID in the other workspace");
        let (wi, _) = s.pane_pos(m.pane_id.as_str()).unwrap();
        assert_eq!(s.workspaces[wi].id, "ws-2");
        assert!(s.pane_pos("pane-3").is_err());
    }
}

/// What a key did to a simulated dialog screen.
#[derive(Debug, PartialEq, Eq)]
pub enum Sim {
    Moved(String),
    Answered,
    Nothing,
}

/// A dialog on a fake screen, the way Codex, omp and Claude Code draw them:
/// option rows with a selection mark (`›` before `N.`, `❯` in a `│` box, or
/// `❯` before unnumbered rows). Up/down
/// move the mark; Enter on a radio option (`○`/`◉`) chooses it, on `Submit`
/// or any other option answers the dialog.
pub fn sim_key(screen: &str, key: &str) -> Sim {
    let lines: Vec<String> = screen.split('\n').map(str::to_owned).collect();
    // (line, char column of the mark slot, marked, the mark)
    let mut opts: Vec<(usize, usize, bool, char)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let chars: Vec<char> = l.chars().collect();
        // Codex: spaces, then `›` or a space, a space, digits and ". ".
        let lead = chars.iter().take_while(|c| **c == ' ').count();
        let codex = |col: usize, marked: bool| {
            let rest: String = chars.iter().skip(col + 1).collect();
            let rest = rest.trim_start();
            let d = rest.find(". ").unwrap_or(0);
            let _ = marked;
            d > 0 && rest[..d].chars().all(|c| c.is_ascii_digit())
        };
        if chars.get(lead) == Some(&'›') && codex(lead, true) {
            opts.push((i, lead, true, '›'));
            continue;
        }
        if lead >= 1 && chars.get(lead).is_some_and(|c| c.is_ascii_digit()) && codex(lead - 1, false) {
            opts.push((i, lead.saturating_sub(2), false, '›'));
            continue;
        }
        // omp: `│ ❯ x` / `│   x` (x not blank).
        if chars.first() == Some(&'│') && chars.get(1) == Some(&' ') {
            match chars.get(2) {
                Some('❯') => opts.push((i, 2, true, '❯')),
                Some(' ') if chars.get(3) == Some(&' ') && chars.get(4).is_some_and(|c| !c.is_whitespace()) => opts.push((i, 2, false, '❯')),
                _ => {}
            }
        }
    }
    // Claude Code's unnumbered options: ` ❯ x` and the `   x` rows next to
    // it (x not blank), one block.
    if opts.is_empty() {
        let row = |l: &str, mark: char| {
            let c: Vec<char> = l.chars().collect();
            c.first() == Some(&' ') && c.get(1) == Some(&mark) && c.get(2) == Some(&' ') && c.get(3).is_some_and(|c| !c.is_whitespace())
        };
        if let Some(m) = lines.iter().position(|l| row(l, '❯')) {
            let (mut top, mut end) = (m, m);
            while top > 0 && row(&lines[top - 1], ' ') {
                top -= 1;
            }
            while end + 1 < lines.len() && row(&lines[end + 1], ' ') {
                end += 1;
            }
            opts.extend((top..=end).map(|i| (i, 1, i == m, '❯')));
        }
    }
    let Some(cur) = opts.iter().position(|o| o.2) else { return Sim::Nothing };
    let set = |lines: &mut Vec<String>, k: usize, on: bool| {
        let (li, col, _, mark) = opts[k];
        let mut chars: Vec<char> = lines[li].chars().collect();
        if col < chars.len() {
            chars[col] = if on { mark } else { ' ' };
        }
        lines[li] = chars.into_iter().collect();
    };
    match key {
        "up" | "down" => {
            let next = if key == "up" { cur.saturating_sub(1) } else { (cur + 1).min(opts.len() - 1) };
            let mut l = lines.clone();
            set(&mut l, cur, false);
            set(&mut l, next, true);
            Sim::Moved(l.join("\n"))
        }
        "enter" => {
            let row = &lines[opts[cur].0];
            if row.contains('○') || row.contains('◉') {
                let mut l = lines.clone();
                for o in &opts {
                    let r = l[o.0].replacen('◉', "○", 1);
                    l[o.0] = r;
                }
                l[opts[cur].0] = l[opts[cur].0].replacen('○', "◉", 1);
                Sim::Moved(l.join("\n"))
            } else {
                Sim::Answered
            }
        }
        _ => Sim::Nothing,
    }
}

#[cfg(test)]
mod sim_tests {
    use super::*;

    #[test]
    fn arrows_move_the_mark_and_enter_answers() {
        let s = "  Implement this plan?\n\n› 1. Yes   a\n  2. Maybe  b\n  3. No     c\n\n  enter select · esc back\n";
        let Sim::Moved(a) = sim_key(s, "down") else { panic!() };
        assert!(a.contains("› 2. Maybe") && a.contains("  1. Yes"), "{a}");
        let Sim::Moved(b) = sim_key(&a, "down") else { panic!() };
        assert!(b.contains("› 3. No"), "{b}");
        assert_eq!(sim_key(&b, "enter"), Sim::Answered);
        let q = "│ Which?   │\n│ ❯ ◉ Red  │\n│   ○ Blue │\n│          │\n│   Submit │";
        let Sim::Moved(c) = sim_key(q, "down") else { panic!() };
        let Sim::Moved(d) = sim_key(&c, "enter") else { panic!() };
        assert!(d.contains("│ ❯ ◉ Blue") && d.contains("○ Red"), "{d}");
        let Sim::Moved(e) = sim_key(&d, "down") else { panic!() };
        assert_eq!(sim_key(&e, "enter"), Sim::Answered, "{e}");
    }

    /// Claude Code's folder trust: unnumbered rows under ` ❯ `.
    #[test]
    fn unnumbered_rows_under_a_pointer() {
        let s = " Accessing workspace:\n\n /Users/example/app\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel";
        let Sim::Moved(a) = sim_key(s, "down") else { panic!() };
        assert!(a.contains("\n   No, exit\n ❯ Yes, I trust this folder\n"), "{a}");
        assert_eq!(sim_key(&a, "down"), Sim::Moved(a.clone()), "no row below");
        assert_eq!(sim_key(&a, "enter"), Sim::Answered);
        assert_eq!(sim_key(" Accessing workspace:\n   No pointer here", "enter"), Sim::Nothing);
    }
}
